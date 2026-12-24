//! Cutting the chosen files into parts, and putting them together again.

use super::*;
use crate::ui::parts::{CombineForm, SplitForm};
use ferro_core::parts::whole_name;

impl App {
    /// Asks how to cut the chosen files into parts.
    pub(super) fn ask_split(&mut self, side: usize) {
        let tab = self.panes[side].tab();
        let files = tab.chosen().into_iter();
        let files = files.filter(|item| !item.kind.is_dir_like());
        let files: Vec<_> = files
            .map(|item| (tab.place(item).path, item.size))
            .collect();
        if files.is_empty() {
            let title = t().no_file_chosen.to_owned();
            return self.toasts.bad(title, String::new());
        }
        let form = SplitForm::new(tab.location.clone(), files, self.place_for_new(side));
        self.open_dialog(Dialog::Split(form));
    }

    /// Asks where to put the files together that the chosen parts belong to.
    pub(super) fn ask_combine(&mut self, side: usize) {
        let tab = self.panes[side].tab();
        let (mut items, mut names) = (Vec::new(), Vec::new());
        let mut known = HashSet::new();
        for item in tab.chosen() {
            let path = tab.place(item).path;
            let whole = path.name().and_then(whole_name).map(str::to_owned);
            if let Some(whole) = whole.filter(|_| !item.kind.is_dir_like())
                && known.insert((path.parent(), whole.clone()))
            {
                items.push(path);
                names.push(whole);
            }
        }
        if items.is_empty() {
            let title = t().no_part_chosen.to_owned();
            return self.toasts.bad(title, t().no_part_chosen_note.to_owned());
        }
        let form = CombineForm::new(tab.location.clone(), items, names, self.place_for_new(side));
        self.open_dialog(Dialog::Combine(form));
    }

    /// The folder that new files go to if the user says nothing else. The other side is
    /// right, unless there is an archive.
    pub(super) fn place_for_new(&self, side: usize) -> Location {
        let from = self.panes[side].tab().location.clone();
        let other = self.panes[1 - side].tab().location.clone();
        if other.file().is_none() && other.fs.caps().has(Caps::WRITE) {
            return other;
        }
        let own = from.file().and_then(|_| from.outermost().above());
        own.map_or(from, |(folder, _)| folder)
    }
}
