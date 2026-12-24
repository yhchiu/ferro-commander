//! Asks which checksums to calculate, and what a file is compared with.

use super::{
    complaint,
    dialogs::{Choice, describe, field, footer, footer_with, window},
    dropdown, note,
    report::name_of_kind,
};
use crate::{
    app::{Act, parse_location},
    format,
    i18n::{fill, t},
};
use egui::{Context, Id};
use ferro_core::{
    Location,
    checksum::Kind,
    jobs::{Action, Proof, Save},
};
use ferro_vfs::{Caps, VPath, names::display};

pub struct SumForm {
    folder: Location,
    items: Vec<VPath>,
    has_folder: bool,
    kind: Kind,
    is_saved: bool,
    is_apart: bool,
    path: String,
}

impl SumForm {
    /// `name` is for the list, without an ending. `has_folder` tells whether one of the
    /// items is a folder.
    pub fn new(folder: Location, items: Vec<VPath>, has_folder: bool, name: &str) -> Self {
        let kind = Kind::ALL[0];
        let list = folder.child(&format!("{name}.{}", kind.ending()));
        Self {
            is_saved: folder.fs.caps().has(Caps::WRITE),
            path: format::location(&list),
            folder,
            items,
            has_folder,
            kind,
            is_apart: false,
        }
    }

    /// Changes the ending to what was chosen.
    fn rename(&mut self, before: Kind) {
        let ending = format!(".{}", before.ending());
        if let Some(path) = self.path.strip_suffix(&ending) {
            self.path = format!("{path}.{}", self.kind.ending());
        }
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let names = self.items.iter().map(|path| path.name().unwrap_or("/"));
        let names: Vec<_> = names.map(|name| display(name).into_owned()).collect();
        let title = fill(t().sum_title, &[&describe(&names)]);
        let choice = window(context, id, 520.0, &title, |ui| {
            let before = self.kind;
            let kinds = Kind::ALL.map(|kind| (kind, name_of_kind(kind)));
            dropdown(ui, id.with("kind"), t().sum_kind, &mut self.kind, kinds);
            if self.kind != before {
                self.rename(before);
            }
            ui.checkbox(&mut self.is_saved, t().save_sums);
            let mut submitted = false;
            if self.is_saved {
                if self.items.len() > 1 || self.has_folder {
                    ui.checkbox(&mut self.is_apart, t().sums_apart);
                }
                if !self.is_apart {
                    let path = &mut self.path;
                    submitted = field(ui, id.with("path"), t().sums_file, path, false, None);
                }
            }
            let is_ready = !self.is_saved || self.is_apart || !self.path.trim().is_empty();
            footer(ui, t().calculate, false, is_ready, is_new, submitted)
        });
        if choice == Some(Choice::Go) {
            let save = match (self.is_saved, self.is_apart) {
                (false, _) => Save::Nowhere,
                (true, true) => Save::Apart,
                (true, false) => Save::Together(parse_location(&self.path, &self.folder)),
            };
            acts.push(Act::Start(Action::Sum {
                fs: self.folder.fs.clone(),
                items: std::mem::take(&mut self.items),
                kind: self.kind,
                save,
            }));
        }
        choice.is_none()
    }
}

/// Asks for the checksum that a file should have.
pub struct ProofForm {
    file: Location,
    value: String,
}

impl ProofForm {
    pub fn new(file: Location) -> Self {
        Self {
            file,
            value: String::new(),
        }
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let name = display(self.file.path.name().unwrap_or_default()).into_owned();
        let title = fill(t().proof_title, &[&name]);
        let mut is_list = false;
        let choice = window(context, id, 620.0, &title, |ui| {
            let path = id.with("value");
            let submitted = field(ui, path, t().expected_sum, &mut self.value, is_new, None);
            let value = self.value.trim();
            let kinds = Kind::of_value(value);
            if value.is_empty() {
                note(ui, t().expected_sum_note);
            } else if kinds.is_empty() {
                complaint(ui, t().no_checksum);
            } else {
                let names: Vec<_> = kinds.iter().map(|kind| name_of_kind(*kind)).collect();
                note(ui, names.join(" / "));
            }
            let is_ready = !kinds.is_empty();
            footer_with(ui, t().verify, false, is_ready, false, submitted, |ui| {
                is_list = ui.button(t().file_is_list).clicked();
            })
        });
        let file = self.file.clone();
        let proof = if is_list {
            Proof::List(file)
        } else if choice == Some(Choice::Go) {
            let value = self.value.trim().to_owned();
            Proof::Value { file, value }
        } else {
            return choice.is_none();
        };
        acts.push(Act::Start(Action::Verify(vec![proof])));
        false
    }
}
