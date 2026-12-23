//! Asks where to unpack archives.

use super::dialogs::{Choice, describe, field, footer, window};
use crate::{
    app::{Act, parse_location},
    format,
    i18n::{fill, t},
};
use egui::{Context, Id};
use ferro_core::{
    Location,
    jobs::{Action, CopyOptions, Package},
};

/// An archive that was chosen.
pub struct Chosen {
    pub name: String,
    /// The top folder in it.
    pub top: Location,
    /// Its name without the ending.
    pub folder: String,
}

pub struct ExtractForm {
    archives: Vec<Chosen>,
    /// The folder that the text is relative to.
    to: Location,
    folder: String,
    has_folders: bool,
    options: CopyOptions,
}

impl ExtractForm {
    pub fn new(archives: Vec<Chosen>, to: Location, options: CopyOptions) -> Self {
        Self {
            folder: format::location(&to),
            to,
            // The files of several archives should not get mixed up by accident.
            has_folders: archives.len() > 1,
            archives,
            options,
        }
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let names = self.archives.iter().map(|archive| archive.name.clone());
        let title = fill(t().extract_title, &[&describe(&names.collect::<Vec<_>>())]);
        let choice = window(context, id, 520.0, &title, |ui| {
            let folder = id.with("folder");
            let submitted = field(ui, folder, t().to_folder, &mut self.folder, is_new, None);
            let text = match &self.archives[..] {
                [archive] => fill(t().into_folder, &[&archive.folder]),
                _ => t().into_folders.to_owned(),
            };
            ui.checkbox(&mut self.has_folders, text);
            footer(ui, t().extract, false, true, false, submitted)
        });
        if choice == Some(Choice::Go) {
            let package = |archive: &Chosen| Package {
                top: archive.top.clone(),
                folder: self.has_folders.then(|| archive.folder.clone()),
            };
            acts.push(Act::Start(Action::Extract {
                packages: self.archives.iter().map(package).collect(),
                to: parse_location(&self.folder, &self.to),
                options: self.options,
            }));
        }
        choice.is_none()
    }
}
