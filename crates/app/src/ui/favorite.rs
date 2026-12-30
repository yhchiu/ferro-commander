//! Changes the name of a favourite and where it leads to.

use super::{
    complaint,
    dialogs::{Choice, field, field_with_hint, footer, window},
    note,
    settings::Sources,
};
use crate::{
    app::Act,
    background::Task,
    favorites::{Favorite, Way},
    i18n::{fill, t},
    network::Network,
};
use egui::{Context, Id, Ui};
use ferro_core::Location;

/// What is at the place that the user has typed.
enum Found {
    Folder,
    /// A file with this name, or something in it if it is an archive.
    File(String),
    Nothing,
}

impl Found {
    fn at(place: &Location) -> Self {
        let mut path = Some(place.path.clone());
        let mut is_there = true;
        while let Some(one) = path {
            match place.fs.stat(&one) {
                Ok(entry) if entry.kind.is_dir_like() && is_there => return Self::Folder,
                Ok(entry) if entry.kind.is_dir_like() => return Self::Nothing,
                Ok(_) => return Self::File(one.name().unwrap_or_default().to_owned()),
                Err(_) => is_there = false,
            }
            path = one.parent();
        }
        Self::Nothing
    }
}

pub struct FavoriteForm {
    old: Favorite,
    name: String,
    folder: String,
    /// The text that was looked for last, and what is there.
    found: Option<(String, Found)>,
    search: Option<(String, Task<Found>)>,
}

impl FavoriteForm {
    pub fn new(old: Favorite) -> Self {
        Self {
            name: old.name.clone(),
            folder: old.text().unwrap_or_default(),
            old,
            found: None,
            search: None,
        }
    }

    pub fn is_idle(&self) -> bool {
        self.search.is_none()
    }

    pub fn show(
        &mut self,
        context: &Context,
        id: Id,
        is_new: bool,
        sources: Sources,
        acts: &mut Vec<Act>,
    ) -> bool {
        self.look(context, sources.network);
        let mut result = None;
        let choice = window(context, id, 460.0, t().edit_favorite, |ui| {
            let mut submitted = false;
            result = self.fields(ui, id, is_new, sources, &mut submitted);
            footer(ui, t().ok, false, result.is_some(), false, submitted)
        });
        match choice {
            None => return true,
            Some(Choice::Leave) => {}
            Some(Choice::Go) => {
                if let Some(new) = result
                    && new != self.old
                {
                    acts.push(Act::ChangeFavorite(self.old.clone(), new));
                }
            }
        }
        false
    }

    /// Returns the new favourite if it can be used like that.
    fn fields(
        &mut self,
        ui: &mut Ui,
        id: Id,
        is_new: bool,
        sources: Sources,
        submitted: &mut bool,
    ) -> Option<Favorite> {
        let new = self.result(sources.network);
        // The name that it has without one of its own.
        let usual = Favorite {
            name: String::new(),
            ..new.as_ref().unwrap_or(&self.old).clone()
        };
        let usual = usual.words(sources.network);
        let usual = usual.map(|words| words.name).unwrap_or_default();
        *submitted |= field_with_hint(ui, id.with("name"), t().name, &mut self.name, &usual);
        if is_new {
            ui.memory_mut(|memory| memory.request_focus(id.with("name")));
        }
        let Way::Folder(old) = &self.old.way else {
            note(ui, t().favorite_connection_note);
            return new;
        };
        let label = match old.server.is_empty() {
            true => t().folder.to_owned(),
            false => fill(t().folder_on, &[&old.server]),
        };
        let folder = &mut self.folder;
        *submitted |= field(ui, id.with("folder"), &label, folder, false, None);
        let Some(new) = self.result(sources.network) else {
            if !self.folder.trim().is_empty() {
                let text = match old.server.is_empty() {
                    true => t().only_on_this_computer,
                    false => t().only_on_this_server,
                };
                complaint(ui, text);
            }
            return None;
        };
        let Way::Folder(visit) = &new.way else {
            return None;
        };
        let others = sources.settings.favorites.iter();
        let mut others = others.filter(|one| **one != self.old);
        if others.any(|one| one.leads_to(visit, sources.network)) {
            complaint(ui, t().favorite_already);
            return None;
        }
        // A drive may be away for now.
        if self.is_in_archive(sources.network) == Some(None) {
            note(ui, t().no_folder_now);
        }
        Some(new)
    }

    /// What the user has typed. `None` if that is nothing that a favourite like this can
    /// lead to.
    fn result(&self, network: &Network) -> Option<Favorite> {
        let is_in_archive = self.is_in_archive(network).flatten();
        let is_in_archive = is_in_archive.unwrap_or_default();
        self.old.changed(&self.name, &self.folder, is_in_archive)
    }

    /// Whether the folder is in an archive, `Some(None)` if there is no folder at all, and
    /// `None` as long as nobody knows.
    fn is_in_archive(&self, network: &Network) -> Option<Option<bool>> {
        let (text, found) = self.found.as_ref()?;
        let plugins = network.files.loaded();
        let mut types = plugins.iter().flat_map(|plugin| &plugin.manifest.files);
        (*text == self.folder).then(|| match found {
            Found::Folder => Some(false),
            Found::File(name) => types
                .any(|kind| kind.ending_of(name).is_some())
                .then_some(true),
            Found::Nothing => None,
        })
    }

    /// Looks in the background whether there is a folder. One look at a time is enough, even
    /// if it takes long.
    fn look(&mut self, context: &Context, network: &Network) {
        if let Some(found) = self.search.as_ref().and_then(|(_, search)| search.poll()) {
            let text = self.search.take().map(|(text, _)| text);
            self.found = text.zip(found.ok());
        }
        let is_known = |(text, _): &(String, Found)| *text == self.folder;
        if self.search.is_some() || self.found.as_ref().is_some_and(is_known) {
            return;
        }
        let new = self.old.changed("", &self.folder, false);
        if let Some(place) = new.and_then(|new| new.location(network)) {
            let search = Task::start(context, move || Ok(Found::at(&place)));
            self.search = Some((self.folder.clone(), search));
        }
    }
}
