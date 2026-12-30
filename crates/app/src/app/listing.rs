//! Lists of files as text files.

use super::*;
use crate::ui::listing::ListForm;
use ferro_core::jobs::Listing;

impl App {
    /// Asks where to write the names of the marked items to, or of everything in the pane if
    /// nothing is marked.
    pub(super) fn ask_list(&mut self, side: usize) {
        let tab = self.panes[side].tab();
        let items = match tab.marked_count() {
            0 => tab.shown().collect(),
            _ => tab.chosen(),
        };
        if items.is_empty() {
            let title = t().nothing_to_list.to_owned();
            return self.toasts.bad(title, String::new());
        }
        let items: Vec<(VPath, Entry)> = items
            .into_iter()
            .map(|item| (tab.place(item).path, item.clone().into()))
            .collect();
        let name = tab.location.above();
        let name = name.map_or_else(|| t().list_name.to_owned(), |(_, name)| name);
        let folder = self.place_for_list(side);
        let list = Listing {
            fs: tab.location.fs.clone(),
            folder: tab.location.path.clone(),
            items,
            with_subfolders: false,
            with_hidden: self.settings.show_hidden,
            is_detailed: false,
            to: folder.child(&name_for(&name, cfg!(windows))),
        };
        self.open_dialog(Dialog::List(ListForm::new(list, folder)));
    }

    /// The other side, or this one if nothing can be written there.
    fn place_for_list(&self, side: usize) -> Location {
        let is_writable = |place: &Location| {
            let folder = place.fs.native_path(&place.path);
            let is_open = folder.is_none_or(|folder| system::is_writable(&folder));
            place.fs.caps().has(Caps::WRITE) && is_open
        };
        let first = self.place_for_new(side);
        if is_writable(&first) {
            return first;
        }
        let own = self.panes[side].tab().location.outermost();
        let own = match self.panes[side].tab().is_in_archive() {
            true => own.above().map(|(folder, _)| folder),
            false => Some(own),
        };
        let home = || pane::local(pane::home());
        own.filter(is_writable).unwrap_or_else(home)
    }
}

/// The name of the text file about a folder.
fn name_for(folder: &str, is_for_windows: bool) -> String {
    // Such as `C:`
    let mut name = folder.trim_end_matches(':').to_owned();
    if is_for_windows {
        // Servers can have names that are not possible there.
        const FORBIDDEN: &[char] = &['<', '>', ':', '"', '|', '?', '*', '\\'];
        name = name.replace(FORBIDDEN, "_");
    }
    name + ".txt"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_are_named_after_folders() {
        assert_eq!(name_for("Reports", true), "Reports.txt");
        assert_eq!(name_for("C:", true), "C.txt");
        assert_eq!(name_for("報告 1.5", false), "報告 1.5.txt");
        assert_eq!(name_for("what? 1:2", true), "what_ 1_2.txt");
        assert_eq!(name_for("what? 1:2", false), "what? 1:2.txt");
    }
}
