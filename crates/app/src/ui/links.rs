//! Asks where to create links, and which kind.

use super::{
    complaint,
    dialogs::{Choice, describe, field, footer, window},
    note,
};
use crate::{
    app::{Act, parse_location},
    format,
    i18n::{fill, t},
};
use egui::{Context, Id};
use ferro_core::{
    Location,
    jobs::{Action, LinkKind},
    rename,
};
use ferro_vfs::{Caps, VPath, names::display};

pub struct LinkForm {
    from: Location,
    items: Vec<VPath>,
    /// The folder that the text is relative to.
    to: Location,
    folder: String,
    name: String,
    is_hard: bool,
    /// A folder cannot have several names.
    has_folder: bool,
    is_relative: bool,
}

impl LinkForm {
    /// `items` come with whether they are folders.
    pub fn new(from: Location, items: Vec<(VPath, bool)>, to: Location) -> Self {
        let has_folder = items.iter().any(|(_, is_folder)| *is_folder);
        let items: Vec<_> = items.into_iter().map(|(path, _)| path).collect();
        let name = items[0].name().unwrap_or_default().to_owned();
        Self {
            folder: format::location(&to),
            to,
            name,
            is_hard: false,
            has_folder,
            // On a server, others may see the same folder in another place.
            is_relative: !from.fs.caps().has(Caps::LOCAL),
            from,
            items,
        }
    }

    fn kind(&self) -> LinkKind {
        if self.is_hard {
            LinkKind::Hard
        } else {
            LinkKind::Symbolic {
                is_relative: self.is_relative,
            }
        }
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let names = self.items.iter().map(|path| path.name().unwrap_or("/"));
        let names: Vec<_> = names.map(|name| display(name).into_owned()).collect();
        let title = fill(t().link_title, &[&describe(&names)]);
        let is_single = self.items.len() == 1;
        let to = parse_location(&self.folder, &self.to);
        let choice = window(context, id, 520.0, &title, |ui| {
            let folder = &mut self.folder;
            let mut submitted = field(ui, id.with("folder"), t().to_folder, folder, is_new, None);
            let mut is_valid = true;
            if is_single {
                submitted |= field(ui, id.with("name"), t().name, &mut self.name, false, None);
                is_valid = rename::is_valid(&self.name);
                if !is_valid {
                    complaint(ui, t().invalid_name);
                }
            }
            ui.radio_value(&mut self.is_hard, false, t().symbolic_link);
            ui.indent("symbolic", |ui| {
                note(ui, t().symbolic_link_note);
                let is_relative = egui::Checkbox::new(&mut self.is_relative, t().relative_link);
                ui.add_enabled(!self.is_hard, is_relative);
            });
            let has_hard = self.from.fs.caps().has(Caps::LOCAL) && !self.has_folder;
            ui.add_enabled_ui(has_hard, |ui| {
                ui.radio_value(&mut self.is_hard, true, t().hard_link);
            });
            ui.indent("hard", |ui| note(ui, t().hard_link_note));
            if !self.kind().is_possible(&self.from.fs, &to.fs) {
                is_valid = false;
                complaint(ui, t().no_link_there);
            }
            footer(ui, t().create, false, is_valid, false, submitted)
        });
        if choice == Some(Choice::Go) {
            let old_name = self.items[0].name().unwrap_or_default();
            acts.push(Act::Start(Action::Link {
                fs: self.from.fs.clone(),
                new_name: (is_single && self.name != old_name).then(|| self.name.clone()),
                items: std::mem::take(&mut self.items),
                to,
                kind: self.kind(),
            }));
        }
        choice.is_none()
    }
}
