//! The menu that the system has for files, with the commands of other programs.

#[cfg(windows)]
mod windows;

use std::{io, path::PathBuf};

pub trait SystemMenu: Send + Sync {
    /// Shows the menu for these files next to the pointer, and does what the user chooses.
    /// The window stands still until then.
    fn show(&self, files: &[PathBuf]) -> io::Result<()>;
}

/// The one of this system. On Linux, every file manager has only its own one.
pub fn of_the_system() -> Option<Box<dyn SystemMenu>> {
    #[cfg(windows)]
    return Some(Box::new(windows::System));
    #[cfg(not(windows))]
    None
}
