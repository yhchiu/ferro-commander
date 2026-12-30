//! Tells somebody about files that are not complete yet, so that they can be found if the
//! program ends suddenly.

pub use crate::new_file::is_part;
use crate::{ErrorKind, Result, VPath, Vfs, VfsError, WriteOptions};
use std::sync::{Arc, PoisonError, RwLock};

pub trait Unfinished: Send + Sync {
    /// A file begins that is going to be `options.part_of`. It does not exist yet.
    fn begins(&self, fs: &dyn Vfs, place: &VPath, options: &WriteOptions);

    /// Nothing is there anymore, because it was removed or has its real name.
    fn ends(&self, fs: &dyn Vfs, place: &VPath);
}

static WATCHER: RwLock<Option<Arc<dyn Unfinished>>> = RwLock::new(None);

/// Says who wants to know. Plugins have a list of their own, but everything that they write
/// next to an archive goes through the program.
pub fn watch_unfinished(watcher: Arc<dyn Unfinished>) {
    *WATCHER.write().unwrap_or_else(PoisonError::into_inner) = Some(watcher);
}

fn watcher() -> Option<Arc<dyn Unfinished>> {
    let watcher = WATCHER.read().unwrap_or_else(PoisonError::into_inner);
    watcher.clone()
}

/// For file systems, before they begin a file.
pub fn begins(fs: &dyn Vfs, place: &VPath, options: &WriteOptions) {
    if options.part_of.is_some()
        && let Some(watcher) = watcher()
    {
        watcher.begins(fs, place, options);
    }
}

/// For file systems, after they have tried to remove a file.
pub fn removed(fs: &dyn Vfs, place: &VPath, result: Result<()>) -> Result<()> {
    let is_gone = |error: &VfsError| error.kind == ErrorKind::NotFound;
    if result.as_ref().err().is_none_or(is_gone) {
        ends(fs, place);
    }
    result
}

/// For file systems, after they have renamed a file or not even begun it.
pub fn ends(fs: &dyn Vfs, place: &VPath) {
    if is_part(place)
        && let Some(watcher) = watcher()
    {
        watcher.ends(fs, place);
    }
}
