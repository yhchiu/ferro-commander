//! Notices when other programs change the folders on the screen.

use egui::Context;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

pub struct Watcher {
    watcher: Option<RecommendedWatcher>,
    watched: HashSet<PathBuf>,
    changed: Arc<Mutex<HashSet<PathBuf>>>,
}

impl Watcher {
    pub fn new(context: &Context) -> Self {
        let changed = Arc::new(Mutex::new(HashSet::new()));
        let (shared, context) = (changed.clone(), context.clone());
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            let mut changed = shared.lock().unwrap_or_else(PoisonError::into_inner);
            for path in event.paths {
                // Either something in the folder or the folder itself.
                changed.extend(path.parent().map(PathBuf::from));
                changed.insert(path);
            }
            context.request_repaint();
        });
        Self {
            watcher: watcher
                .inspect_err(|error| log::warn!("cannot watch folders: {error}"))
                .ok(),
            watched: HashSet::new(),
            changed,
        }
    }

    /// Watches these folders and no others.
    pub fn watch(&mut self, folders: HashSet<PathBuf>) {
        let Some(watcher) = &mut self.watcher else {
            return;
        };
        if folders == self.watched {
            return;
        }
        for old in self.watched.difference(&folders) {
            // Fails if the folder does not exist anymore.
            let _ = watcher.unwatch(old);
        }
        for new in folders.difference(&self.watched) {
            if let Err(error) = watcher.watch(new, RecursiveMode::NonRecursive) {
                log::debug!("cannot watch {}: {error}", new.display());
            }
        }
        self.watched = folders;
    }

    /// Whether something happened in this folder since the last question.
    pub fn take_change(&self, folder: &PathBuf) -> bool {
        self.lock().remove(folder)
    }

    pub fn has_changes(&self) -> bool {
        !self.lock().is_empty()
    }

    /// Forgets changes of folders that nobody looks at.
    pub fn forget_others(&self) {
        self.lock().retain(|folder| self.watched.contains(folder));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashSet<PathBuf>> {
        self.changed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
