//! What can be chosen for an archive that is open.

use super::{
    dialogs::{Choice, footer, window},
    question::input,
};
use crate::{app::Act, archives::Archive, i18n::t};
use egui::{Context, Id};
use ferro_core::Location;
use ferro_plugin::Field;
use std::collections::BTreeMap;

pub struct ArchiveOptions {
    /// Somewhere in the archive.
    at: Location,
    fields: Vec<Field>,
    values: BTreeMap<String, String>,
}

impl ArchiveOptions {
    pub fn new(at: Location, archive: &Archive) -> Self {
        let fields = archive.file_type.iter().flat_map(|kind| &kind.fields);
        let fields: Vec<_> = fields.cloned().collect();
        let known = archive.values();
        let value = |field: &Field| {
            let value = known.get(&field.key).unwrap_or(&field.default);
            (field.key.clone(), value.clone())
        };
        Self {
            at,
            values: fields.iter().map(value).collect(),
            fields,
        }
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let choice = window(context, id, 420.0, t().cmd_archive_options, |ui| {
            let mut submitted = false;
            for field in &self.fields {
                let value = self.values.entry(field.key.clone()).or_default();
                submitted |= input(ui, id.with(&field.key), field, value, "", false);
            }
            footer(ui, t().ok, false, true, is_new, submitted)
        });
        if choice == Some(Choice::Go) {
            let values = std::mem::take(&mut self.values);
            acts.push(Act::ChooseForArchive(self.at.clone(), values));
        }
        choice.is_none()
    }
}
