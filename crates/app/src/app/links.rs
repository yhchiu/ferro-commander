//! Creating links to the chosen items.

use super::*;
use crate::ui::links::LinkForm;
use ferro_core::jobs::LinkKind;
use ferro_vfs::Kind;

impl App {
    /// Asks where to put links to the chosen items.
    pub(super) fn ask_link(&mut self, side: usize) {
        let tab = self.panes[side].tab();
        let items = tab.chosen().into_iter();
        let items: Vec<_> = items
            .map(|item| (tab.place(item).path, item.kind == Kind::Dir))
            .collect();
        if items.is_empty() {
            return;
        }
        let from = tab.location.clone();
        let is_possible = |to: &Location| {
            let kind = LinkKind::Symbolic { is_relative: true };
            kind.is_possible(&from.fs, &to.fs) && to.fs.caps().has(Caps::WRITE)
        };
        if !is_possible(&from) {
            let title = t().no_links_here.to_owned();
            return self.toasts.bad(title, String::new());
        }
        let other = self.panes[1 - side].tab().location.clone();
        let to = if is_possible(&other) {
            other
        } else {
            from.clone()
        };
        self.open_dialog(Dialog::Link(LinkForm::new(from, items, to)));
    }
}
