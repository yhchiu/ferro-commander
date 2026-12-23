//! Asks what a new archive shall be like.

use super::{
    complaint,
    dialogs::{Choice, describe, field, field_with, footer_with, window},
    dropdown,
    question::input,
};
use crate::{
    app::{Act, parse_location},
    archives::Creatable,
    background::Task,
    format,
    i18n::{fill, t},
    settings::Packing,
};
use egui::{Context, Id};
use ferro_core::Location;
use ferro_plugin::{Field, FieldKind};
use ferro_vfs::{Entry, ErrorKind, VPath, VfsError};

/// Everything about an archive that shall be made.
pub struct Order {
    pub file: Location,
    pub creatable: Creatable,
    /// Values for all types of archives, including the password.
    pub choices: Packing,
    pub how: How,
    pub from: Location,
    pub items: Vec<VPath>,
    /// Whether the originals are deleted.
    pub moves: bool,
}

/// What happens to an archive that is there already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// There was none.
    New,
    Add,
    Replace,
}

pub struct PackForm {
    from: Location,
    items: Vec<VPath>,
    /// The folder that the text is relative to.
    folder: Location,
    path: String,
    types: Vec<Creatable>,
    chosen: usize,
    choices: Packing,
    repeated: String,
    moves: bool,
    /// Looks whether there is such a file already.
    looking: Option<(Location, Task<Option<Entry>>)>,
    /// There is one, which the user may want to add something to, or to replace.
    existing: Option<Location>,
    error: Option<VfsError>,
}

/// The password, if there is one to choose.
fn password(field: &Field) -> bool {
    field.kind == FieldKind::Password
}

impl PackForm {
    /// `name` is for the new archive, without an ending. There has to be a type.
    pub fn new(
        from: Location,
        items: Vec<VPath>,
        folder: Location,
        name: &str,
        types: Vec<Creatable>,
        choices: Packing,
    ) -> Self {
        let wanted = |creatable: &Creatable| creatable.file_type.id == choices.file_type;
        let chosen = types.iter().position(wanted).unwrap_or(0);
        let file = folder.child(&format!("{name}.{}", types[chosen].ending()));
        Self {
            from,
            items,
            path: format::location(&file),
            folder,
            types,
            chosen,
            choices,
            repeated: String::new(),
            moves: false,
            looking: None,
            existing: None,
            error: None,
        }
    }

    pub fn is_idle(&self) -> bool {
        self.looking.is_none()
    }

    /// The type that a name stands for, and how long its ending is.
    fn type_of(&self, name: &str) -> Option<(usize, usize)> {
        let endings = self.types.iter().enumerate();
        let endings =
            endings.filter_map(|(index, kind)| Some((index, kind.file_type.ending_of(name)?)));
        endings.max_by_key(|(_, length)| *length)
    }

    /// Changes the ending to what was chosen.
    fn rename(&mut self) {
        if let Some((_, length)) = self.type_of(&self.path) {
            self.path.truncate(self.path.len() - length - 1);
        }
        self.path = format!("{}.{}", self.path, self.types[self.chosen].ending());
    }

    /// What the user typed as a file.
    fn file(&self) -> Location {
        let mut file = parse_location(&self.path, &self.folder);
        if let Some(name) = file.path.name()
            && !name.contains('.')
            && let Some(folder) = file.path.parent()
        {
            let name = format!("{name}.{}", self.types[self.chosen].ending());
            file.path = folder.child(&name);
        }
        file
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        if let Some((file, result)) = self.found() {
            match result {
                Ok(None) => {
                    acts.push(self.order(file, How::New));
                    return false;
                }
                Ok(Some(entry)) if entry.kind.is_dir_like() => {
                    self.error = Some(ErrorKind::IsADirectory.into());
                }
                Ok(Some(_)) => self.existing = Some(file),
                Err(error) => self.error = Some(error),
            }
            // The field lost it while it could not be used.
            context.memory_mut(|memory| memory.request_focus(id.with("path")));
        }
        let names = self.items.iter().map(|path| path.name().unwrap_or("/"));
        let names = names.map(|name| ferro_vfs::names::display(name).into_owned());
        let title = fill(t().pack_title, &[&describe(&names.collect::<Vec<_>>())]);
        let mut replaces = false;
        let choice = window(context, id, 520.0, &title, |ui| {
            let is_busy = self.looking.is_some();
            let submitted = ui.add_enabled_ui(!is_busy, |ui| self.fields(ui, id, is_new));
            let is_valid = self.warnings(ui);
            let can_add = self.existing.is_some() && self.can_add();
            let (label, is_risky) = match self.existing {
                Some(_) if can_add => (t().add_to_archive, false),
                Some(_) => (t().replace, true),
                None => (t().pack, false),
            };
            let is_ready = is_valid && !is_busy;
            // Nothing is replaced by pressing Enter once too often.
            let submitted = submitted.inner && !is_risky;
            footer_with(ui, label, is_risky, is_ready, false, submitted, |ui| {
                let replace = egui::Button::new(t().replace);
                replaces = can_add && ui.add_enabled(is_ready, replace).clicked();
            })
        });
        if choice != Some(Choice::Go) && !replaces {
            return choice.is_none();
        }
        let Some(file) = self.existing.take() else {
            self.look(context);
            return true;
        };
        let how = if self.can_add() && !replaces {
            How::Add
        } else {
            How::Replace
        };
        acts.push(self.order(file, how));
        false
    }

    fn can_add(&self) -> bool {
        self.types[self.chosen].file_type.can_change
    }

    /// Draws what can be filled in. Returns whether Enter was pressed.
    fn fields(&mut self, ui: &mut egui::Ui, id: Id, is_new: bool) -> bool {
        let before = self.path.clone();
        let path = id.with("path");
        let mut submitted = field(ui, path, t().new_archive, &mut self.path, is_new, None);
        if self.path != before
            && let Some((index, _)) = self.type_of(&self.path)
        {
            self.chosen = index;
        }
        let mut chosen = self.chosen;
        let types = self.types.iter().enumerate();
        let types = types.map(|(index, kind)| (index, kind.file_type.name.get(t().code)));
        dropdown(ui, id.with("type"), t().archive_type, &mut chosen, types);
        if chosen != self.chosen {
            self.chosen = chosen;
            self.rename();
        }
        if self.path != before {
            (self.existing, self.error) = (None, None);
        }
        for field in &self.types[self.chosen].file_type.create_fields {
            let value = self.choices.value(field);
            submitted |= input(ui, id.with(&field.key), field, value, "", false);
            if password(field) && !value.is_empty() {
                let id = id.with("repeated");
                let (text, label) = (&mut self.repeated, t().repeat_password);
                submitted |=
                    field_with(ui, id, label, text, false, None, |edit| edit.password(true));
            }
        }
        let can_move = self.from.fs.caps().has(ferro_vfs::Caps::WRITE);
        ui.add_enabled(
            can_move,
            egui::Checkbox::new(&mut self.moves, t().delete_packed),
        );
        submitted
    }

    /// Tells what is wrong. Returns whether the archive can be made.
    fn warnings(&mut self, ui: &mut egui::Ui) -> bool {
        let fields = &self.types[self.chosen].file_type.create_fields;
        let password = fields.iter().find(|field| password(field));
        let password = password.map(|field| self.choices.value(field).as_str());
        let password = password.unwrap_or_default();
        let is_same = password.is_empty() || password == self.repeated;
        let file = self.file();
        let is_itself = |path: &VPath| file == Location::new(self.from.fs.clone(), path.clone());
        let complaints = [
            (!is_same && !self.repeated.is_empty()).then(|| t().passwords_differ.to_owned()),
            self.items
                .iter()
                .any(is_itself)
                .then(|| t().packs_itself.to_owned()),
            self.error.as_ref().map(format::error),
            self.existing.as_ref().map(|file| {
                let name = ferro_vfs::names::display(file.path.name().unwrap_or_default());
                let text = match self.can_add() {
                    true => t().archive_grows,
                    false => t().archive_exists,
                };
                fill(text, &[&name])
            }),
        ];
        if let Some(text) = complaints.iter().flatten().next() {
            complaint(ui, text);
        }
        let has_name = file.path.name().is_some() && !self.path.trim().is_empty();
        is_same && has_name && complaints[1].is_none()
    }

    fn look(&mut self, context: &Context) {
        self.error = None;
        let file = self.file();
        let place = file.clone();
        let work = move || match place.fs.stat(&place.path) {
            Ok(entry) => Ok(Some(entry)),
            Err(error) if error.kind == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        };
        self.looking = Some((file, Task::start(context, work)));
    }

    fn found(&mut self) -> Option<(Location, ferro_vfs::Result<Option<Entry>>)> {
        let result = self.looking.as_ref()?.1.poll()?;
        self.looking.take().map(|(file, _)| (file, result))
    }

    fn order(&mut self, file: Location, how: How) -> Act {
        let creatable = self.types.swap_remove(self.chosen);
        let mut choices = std::mem::take(&mut self.choices);
        choices.file_type = creatable.file_type.id.clone();
        Act::Pack(Box::new(Order {
            file,
            creatable,
            choices,
            how,
            from: self.from.clone(),
            items: std::mem::take(&mut self.items),
            moves: self.moves,
        }))
    }
}
