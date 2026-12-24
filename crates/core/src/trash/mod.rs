//! The trash of the desktop: moving local files there, and getting them back.

#[cfg(unix)]
#[path = "unix.rs"]
mod os;
#[cfg(windows)]
#[path = "windows.rs"]
mod os;

use ferro_vfs::{Entry, LocalFs, Result, VPath, Vfs};
use std::path::{Path, PathBuf};

/// Something in the trash.
#[derive(Debug, Clone)]
pub struct Trashed {
    /// Where it is now.
    pub place: VPath,
    /// Where it was.
    pub original: VPath,
    /// What is known about it. The name is the one that it had.
    pub entry: Entry,
    /// Milliseconds since the Unix epoch.
    pub deleted: Option<i64>,
    /// The file that remembers where it was.
    notes: PathBuf,
}

impl Trashed {
    /// `None` if there is nothing but notes.
    fn new(place: &Path, notes: PathBuf, original: &Path, deleted: Option<i64>) -> Option<Self> {
        let (place, original) = (LocalFs::from_native(place), LocalFs::from_native(original));
        let name = original.name()?.to_owned();
        let entry = LocalFs.stat(&place).ok()?;
        Some(Self {
            entry: Entry {
                // It says something about the name in the trash.
                hidden: false,
                name,
                ..entry
            },
            place,
            original,
            deleted,
            notes,
        })
    }

    /// Ends what the trash knows about something that is no longer there.
    pub(crate) fn forget(&self) {
        if let Err(error) = std::fs::remove_file(&self.notes) {
            log::warn!("cannot remove {}: {error}", self.notes.display());
        }
    }
}

/// Moves a file or folder to the trash.
pub fn trash(path: &Path) -> Result<()> {
    os::trash(path)
}

/// What is in the trash of this user, on all drives.
pub fn list() -> Result<Vec<Trashed>> {
    os::list()
}

/// Tells the desktop that the trash has other contents.
pub(crate) fn has_changed() {
    os::has_changed();
}
