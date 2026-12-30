//! Files that the program and its plugins write for themselves.
//!
//! All of them are in one place, and there is a limit for all of them together. The
//! program decides about that with a [`Store`]. Plugins are libraries of their own, so
//! their copy of this crate asks the program: [`install`] tells it how.

mod file;
mod left;
mod spare;
mod store;

pub use file::{Counted, Folder, TemporaryFile};
pub use spare::{Spare, make_room, offer};
pub use store::{Answer, Choice, State, Store};

use ferro_vfs::Result;
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, PoisonError, RwLock},
};

/// Who decides where temporary files are, and how large they can become.
pub trait Room: Send + Sync {
    /// A folder that nobody but this user can open.
    fn folder(&self) -> Result<PathBuf>;

    /// Asks before so many bytes are written to such a folder. They count until they are
    /// given back. Fails with [`ferro_vfs::ErrorKind::NoSpace`], if it does not help that
    /// everything goes away that was [`offer`]ed.
    fn take(&self, folder: &Path, bytes: u64) -> Result<()>;

    /// Whether [`Room::take`] would work, for those who know how much it is going to be.
    fn check(&self, folder: &Path, bytes: u64) -> Result<()>;

    fn give_back(&self, bytes: u64);
}

/// The folder of the system without any limit. That is what plugins get in a program that
/// is older than 1.9.4, and what tests get.
struct NoLimit;

impl Room for NoLimit {
    fn folder(&self) -> Result<PathBuf> {
        Ok(std::env::temp_dir())
    }

    fn take(&self, _: &Path, _: u64) -> Result<()> {
        Ok(())
    }

    fn check(&self, _: &Path, _: u64) -> Result<()> {
        Ok(())
    }

    fn give_back(&self, _: u64) {}
}

static ROOM: RwLock<Option<Arc<dyn Room>>> = RwLock::new(None);

/// Says who decides from now on.
pub fn install(room: Arc<dyn Room>) {
    *ROOM.write().unwrap_or_else(PoisonError::into_inner) = Some(room);
}

/// Who decides.
pub fn room() -> Arc<dyn Room> {
    let room = ROOM.read().unwrap_or_else(PoisonError::into_inner);
    room.clone().unwrap_or_else(|| Arc::new(NoLimit))
}

/// Makes another program write its own temporary files here too. This is only for programs
/// that work for this one, not for those that the user starts.
pub fn lend(command: &mut Command) {
    match room().folder() {
        Ok(folder) => {
            let names: &[&str] = if cfg!(windows) {
                &["TMP", "TEMP"]
            } else {
                &["TMPDIR"]
            };
            command.envs(names.iter().map(|name| (name, &folder)));
        }
        Err(error) => log::warn!("no folder for the temporary files of a program: {error}"),
    }
}
