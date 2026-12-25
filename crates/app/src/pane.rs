//! One half of the window: a row of tabs.

use crate::{
    columns::Widths, orders::Orders, settings::Tabs, source::Source, tab::Tab, visits::Visit,
};
use egui::Context;
use ferro_core::Location;
use ferro_vfs::{Caps, LocalFs, VPath};
use std::sync::Arc;

pub struct Pane {
    /// Never empty.
    pub tabs: Vec<Tab>,
    pub active: usize,
    /// The path as the user edits it.
    pub path_edit: Option<String>,
    /// Of the columns, until the program ends.
    pub widths: Widths,
}

impl Pane {
    /// Restores the tabs of the last run. Only one of them is read now. If the user wants to
    /// begin with a folder, this is its tab.
    pub fn new(
        saved: &Tabs,
        start: Option<VPath>,
        show_hidden: bool,
        orders: &Orders,
        context: &Context,
    ) -> Self {
        let folders = saved.folders.iter().cloned().enumerate();
        let mut tabs: Vec<_> = folders
            .map(|(index, path)| {
                let mut tab = Tab::waiting(local(path), show_hidden, orders);
                tab.set_view(saved.views.get(index).copied().unwrap_or_default());
                tab.label = saved.names.get(index).cloned().unwrap_or_default();
                tab.is_locked = saved.locked.get(index).copied().unwrap_or_default();
                tab
            })
            .collect();
        let mut active = saved.active.min(tabs.len().saturating_sub(1));
        let place = local(start.clone().unwrap_or_else(home));
        let is_there = |tab: &Tab| Visit::new(&tab.location, false).is_at(&place);
        if start.is_some()
            && let Some(index) = tabs.iter().position(is_there)
        {
            active = index;
        } else if start.is_some() || tabs.is_empty() {
            active = tabs.len().min(active + 1);
            tabs.insert(active, Tab::new(place, show_hidden, orders, context));
        }
        tabs[active].wake(context);
        Self {
            active,
            tabs,
            path_edit: None,
            widths: Widths::default(),
        }
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub fn select(&mut self, index: usize) {
        self.active = index.min(self.tabs.len() - 1);
        self.path_edit = None;
        self.tab_mut().reveal = true;
    }

    /// Shows a folder in the active tab.
    pub fn go(&mut self, to: Location, select: Option<String>, context: &Context) {
        self.show(to, Source::Folder, select, context);
    }

    pub fn go_up(&mut self, context: &Context) {
        if let Some((to, select)) = self.tab().above() {
            self.go(to, select, context);
        }
    }

    /// Shows items in the active tab, or in a new one if that one has to stay in
    /// its folder.
    pub fn show(
        &mut self,
        base: Location,
        source: Source,
        select: Option<String>,
        context: &Context,
    ) {
        if self.tab().is_locked && base != self.tab().location {
            let tab = self.tab().beside(base.clone(), context);
            self.add(tab);
        }
        self.tab_mut().show(base, source, select, context);
    }

    /// Adds a tab next to the active one and shows it.
    pub fn add(&mut self, tab: Tab) {
        self.tabs.insert(self.active + 1, tab);
        self.select(self.active + 1);
    }

    /// The last tab always stays, and so do locked ones.
    pub fn can_close(&self, index: usize) -> bool {
        self.tabs.len() > 1 && self.tabs.get(index).is_some_and(|tab| !tab.is_locked)
    }

    pub fn close(&mut self, index: usize) {
        if self.can_close(index) {
            self.take(index);
        }
    }

    /// Removes a tab to put it elsewhere. The last one stays.
    pub fn take(&mut self, index: usize) -> Option<Tab> {
        (self.tabs.len() > 1 && index < self.tabs.len()).then(|| {
            let tab = self.tabs.remove(index);
            let active = if index < self.active {
                self.active - 1
            } else {
                self.active
            };
            self.select(active);
            tab
        })
    }

    /// Puts a tab in front of another one, or at the end, and shows it.
    pub fn insert(&mut self, index: usize, tab: Tab) {
        let index = index.min(self.tabs.len());
        self.tabs.insert(index, tab);
        self.select(index);
    }

    pub fn cycle(&mut self, forward: bool) {
        let count = self.tabs.len();
        let step = if forward { 1 } else { count - 1 };
        self.select((self.active + step) % count);
    }

    pub fn saved(&self) -> Tabs {
        // What an archive is in comes back, but not the archive, which may ask for a
        // password.
        let folder = |tab: &Tab| {
            let file = tab.location.file().map(|_| tab.location.outermost());
            let folder = match file {
                Some(file) => file.above()?.0,
                None => tab.location.clone(),
            };
            folder.fs.caps().has(Caps::LOCAL).then_some(folder.path)
        };
        let is_local = |tab: &&Tab| folder(tab).is_some();
        let local = self.tabs.iter().filter(is_local);
        let before = self.tabs[..self.active].iter().filter(is_local).count();
        Tabs {
            folders: local.clone().filter_map(folder).collect(),
            views: local.clone().map(Tab::view).collect(),
            names: local.clone().map(|tab| tab.label.clone()).collect(),
            locked: local.map(|tab| tab.is_locked).collect(),
            active: before,
        }
    }
}

pub fn local(path: VPath) -> Location {
    Location::new(Arc::new(LocalFs), path)
}

pub fn home() -> VPath {
    use ferro_vfs::Vfs;
    LocalFs.home()
}
