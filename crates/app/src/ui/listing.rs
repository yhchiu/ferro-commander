//! Asks what goes into a list of files, and where to write it.

use super::dialogs::{Choice, describe, field, footer, window};
use crate::{
    app::{Act, parse_location},
    format,
    i18n::{fill, t},
};
use egui::{Context, Id};
use ferro_core::{
    Location,
    jobs::{Action, Listing},
};
use ferro_vfs::names::display;

pub struct ListForm {
    title: String,
    list: Listing,
    /// The folder that the text is relative to.
    folder: Location,
    path: String,
    has_folder: bool,
}

impl ListForm {
    /// Proposes `list.to`, which is in `folder`.
    pub fn new(list: Listing, folder: Location) -> Self {
        let names = list.items.iter().map(|(_, entry)| &entry.name);
        let names: Vec<_> = names.map(|name| display(name).into_owned()).collect();
        Self {
            title: fill(t().list_title, &[&describe(&names)]),
            folder,
            path: format::location(&list.to),
            has_folder: list.items.iter().any(|(_, entry)| entry.kind.is_dir_like()),
            list,
        }
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let list = &mut self.list;
        let choice = window(context, id, 520.0, &self.title, |ui| {
            let path = &mut self.path;
            let submitted = field(ui, id.with("path"), t().list_file, path, is_new, None);
            ui.radio_value(&mut list.is_detailed, false, t().list_brief);
            ui.radio_value(&mut list.is_detailed, true, t().list_detailed);
            if self.has_folder {
                ui.checkbox(&mut list.with_subfolders, t().subfolders);
            }
            let is_ready = !path.trim().is_empty();
            footer(ui, t().list_write, false, is_ready, false, submitted)
        });
        if choice == Some(Choice::Go) {
            let to = parse_location(&self.path, &self.folder);
            acts.push(Act::Start(Action::List(Listing { to, ..list.clone() })));
        }
        choice.is_none()
    }
}
