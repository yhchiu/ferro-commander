//! Asks how to cut files into parts, and where to put files together again.

use super::{
    complaint,
    dialogs::{Choice, describe, field, footer, window},
    dropdown, note,
};
use crate::{
    app::{Act, parse_location},
    format,
    i18n::{fill, t},
};
use egui::{Context, Id};
use ferro_core::{
    Location,
    jobs::Action,
    parts::{MOST, count},
};
use ferro_vfs::{VPath, names::display};

/// What is often useful.
const SIZES: [(u64, &str); 7] = [
    (10 << 20, "10 MB"),
    (25 << 20, "25 MB"),
    (100 << 20, "100 MB"),
    (700 << 20, "700 MB (CD)"),
    (1 << 30, "1 GB"),
    // A file on it has to be smaller than that.
    ((4 << 30) - 1, "4 GB (FAT32)"),
    (4_700_000_000, "4.7 GB (DVD)"),
];

pub struct SplitForm {
    from: Location,
    items: Vec<VPath>,
    sizes: Vec<u64>,
    to: Location,
    folder: String,
    /// Zero stands for what the user types.
    part: u64,
    typed: String,
    with_notes: bool,
}

impl SplitForm {
    /// `files` are paths with sizes.
    pub fn new(from: Location, files: Vec<(VPath, u64)>, to: Location) -> Self {
        let (items, sizes) = files.into_iter().unzip();
        Self {
            from,
            items,
            sizes,
            folder: format::location(&to),
            to,
            part: 100 << 20,
            typed: String::new(),
            with_notes: true,
        }
    }

    /// Bytes in a part, if they are known.
    fn part(&self) -> Option<u64> {
        let part = match self.part {
            0 => format::parse_size(&self.typed)?,
            part => part,
        };
        (part > 0).then_some(part)
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let title = fill(t().split_title, &[&describe(&names(&self.items))]);
        let choice = window(context, id, 520.0, &title, |ui| {
            let folder = &mut self.folder;
            let mut submitted = field(ui, id.with("folder"), t().to_folder, folder, is_new, None);
            let sizes = SIZES.into_iter().chain([(0, t().other_size)]);
            dropdown(
                ui,
                id.with("size"),
                t().size_of_parts,
                &mut self.part,
                sizes,
            );
            if self.part == 0 {
                let typed = &mut self.typed;
                submitted |= field(ui, id.with("typed"), t().typed_size, typed, false, None);
            }
            let part = self.part();
            let counts = self
                .sizes
                .iter()
                .map(|size| count(*size, part.unwrap_or(1)));
            let (most, all) = (counts.clone().max().unwrap_or(0), counts.sum::<u64>());
            let is_useful = most > 1;
            let is_ready = part.is_some() && is_useful && most <= MOST;
            if part.is_none() {
                note(ui, t().typed_size_note);
            } else if most > MOST {
                complaint(ui, &fill(t().too_many_parts, &[&MOST]));
            } else if is_useful {
                note(ui, fill(t().parts_there_will_be, &[&all]));
            } else {
                note(ui, t().fits_into_a_part);
            }
            ui.checkbox(&mut self.with_notes, t().save_notes);
            footer(ui, t().split, false, is_ready, false, submitted)
        });
        if choice == Some(Choice::Go)
            && let Some(part) = self.part()
        {
            acts.push(Act::Start(Action::Split {
                fs: self.from.fs.clone(),
                items: std::mem::take(&mut self.items),
                to: parse_location(&self.folder, &self.to),
                part,
                with_notes: self.with_notes,
            }));
        }
        choice.is_none()
    }
}

pub struct CombineForm {
    from: Location,
    /// A part of every file.
    items: Vec<VPath>,
    /// What the parts are called without their numbers.
    names: Vec<String>,
    to: Location,
    folder: String,
}

impl CombineForm {
    pub fn new(from: Location, items: Vec<VPath>, names: Vec<String>, to: Location) -> Self {
        let names = names.iter().map(|name| display(name).into_owned());
        Self {
            from,
            items,
            names: names.collect(),
            folder: format::location(&to),
            to,
        }
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let title = fill(t().combine_title, &[&describe(&self.names)]);
        let choice = window(context, id, 520.0, &title, |ui| {
            let folder = &mut self.folder;
            let submitted = field(ui, id.with("folder"), t().to_folder, folder, is_new, None);
            note(ui, t().combine_note);
            footer(ui, t().combine, false, true, false, submitted)
        });
        if choice == Some(Choice::Go) {
            acts.push(Act::Start(Action::Combine {
                fs: self.from.fs.clone(),
                items: std::mem::take(&mut self.items),
                to: parse_location(&self.folder, &self.to),
            }));
        }
        choice.is_none()
    }
}

fn names(paths: &[VPath]) -> Vec<String> {
    let names = paths.iter().map(|path| path.name().unwrap_or("/"));
    names.map(|name| display(name).into_owned()).collect()
}
