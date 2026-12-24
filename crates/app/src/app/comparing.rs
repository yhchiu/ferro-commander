//! Choosing the files that are compared.

use super::App;
use crate::{
    i18n::t,
    source::Item,
    tab::Tab,
    toolbar::{self, Places},
    ui::compare::{ComparePage, File},
};
use egui::Context;
use ferro_core::sync::{Pair, Side};
use ferro_vfs::{Entry, Kind};
use std::path::PathBuf;

impl App {
    /// The files that the user means: two marked ones, or one from each pane. The file from
    /// the other pane is the marked one, the one with the same name, or the one under the
    /// cursor.
    pub(super) fn files_to_compare(&self) -> Option<Pair<File>> {
        let is_file = |item: &Item| matches!(item.kind, Kind::File | Kind::LinkToFile);
        let file = |tab: &Tab, item: &Item| {
            let place = tab.place(item);
            is_file(item).then(|| File {
                place,
                entry: Entry::clone(item),
            })
        };
        let here = self.tab_of(self.active);
        let there = self.tab_of(1 - self.active);
        if let [first, second] = here.chosen()[..] {
            return Some(Pair::new(file(here, first)?, file(here, second)?));
        }
        let [item] = here.chosen()[..] else {
            return None;
        };
        let first = file(here, item)?;
        let same_name = || there.shown().find(|other| other.name == item.name);
        let second = match there.marked_count() {
            0 => same_name().or(there.current())?,
            1 => there.chosen().first().copied()?,
            _ => return None,
        };
        let second = file(there, second)?;
        if first.place == second.place {
            return None;
        }
        Some(match self.active {
            0 => Pair::new(first, second),
            _ => Pair::new(second, first),
        })
    }

    fn tab_of(&self, pane: usize) -> &Tab {
        self.panes[pane].tab()
    }

    /// Compares files with the program that the user wants to have for it. Other programs
    /// can only read files on this computer.
    pub(super) fn compare_files(&mut self, files: Option<Pair<File>>, context: &Context) {
        let Some(files) = files else {
            let (title, text) = (t().nothing_to_compare, t().what_to_compare);
            return self.toasts.bad(title.to_owned(), text.to_owned());
        };
        let line = self.settings.comparer.trim().to_owned();
        let paths = Side::BOTH.map(|side| {
            let place = &files[side].place;
            place.fs.native_path(&place.path)
        });
        if let ([Some(left), Some(right)], false) = (paths, line.is_empty()) {
            let folder = left.parent().map(PathBuf::from);
            let places = Places {
                folder: folder.clone(),
                other: right.parent().map(PathBuf::from),
                file: Some(left.clone()),
                files: vec![left, right],
            };
            return self.start_words(&line, toolbar::with_files(&line, &places), folder);
        }
        self.pages.push(Box::new(ComparePage::new(files, context)));
    }
}
