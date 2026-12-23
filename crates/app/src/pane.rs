//! One half of the window: a row of tabs.

use crate::{settings::Tabs, tab::Tab};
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
}

impl Pane {
    /// Restores the tabs of the last run.
    pub fn new(saved: &Tabs, show_hidden: bool, context: &Context) -> Self {
        let mut folders = saved.folders.clone();
        if folders.is_empty() {
            folders.push(home());
        }
        let tabs: Vec<_> = folders
            .into_iter()
            .map(|path| Tab::new(local(path), show_hidden, context))
            .collect();
        Self {
            active: saved.active.min(tabs.len() - 1),
            tabs,
            path_edit: None,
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

    /// Adds a tab next to the active one and shows it.
    pub fn add(&mut self, tab: Tab) {
        self.tabs.insert(self.active + 1, tab);
        self.select(self.active + 1);
    }

    /// The last tab always stays.
    pub fn close(&mut self, index: usize) {
        if self.tabs.len() > 1 && index < self.tabs.len() {
            self.tabs.remove(index);
            let active = if index < self.active {
                self.active - 1
            } else {
                self.active
            };
            self.select(active);
        }
    }

    pub fn cycle(&mut self, forward: bool) {
        let count = self.tabs.len();
        let step = if forward { 1 } else { count - 1 };
        self.select((self.active + step) % count);
    }

    pub fn saved(&self) -> Tabs {
        let is_local = |tab: &&Tab| tab.location.fs.caps().has(Caps::LOCAL);
        let before = self.tabs[..self.active].iter().filter(is_local).count();
        Tabs {
            folders: self
                .tabs
                .iter()
                .filter(is_local)
                .map(|tab| tab.location.path.clone())
                .collect(),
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
