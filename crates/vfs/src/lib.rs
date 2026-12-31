//! File-system abstraction shared by Ferro Commander and its plugins.
//!
//! Everything the program does with files goes through the [`Vfs`] trait, so a
//! copy between two servers is the same code as a copy between two folders.

mod brake;
#[cfg(feature = "conformance")]
pub mod conformance;
mod error;
mod local;
pub mod names;
mod new_file;
mod path;
mod types;
pub mod unfinished;

pub use brake::{Announcement, Brake, Braked};
pub use error::{ErrorKind, Result, Shortage, VfsError};
pub use local::LocalFs;
pub use new_file::{NewFile, part_beside};
pub use path::VPath;
pub use types::{Caps, Entry, Kind, MetaChange, Need, Space, WriteMode, WriteOptions};
pub use unfinished::{Unfinished, watch_unfinished};

use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};

/// A file being read.
pub type ReadStream = Box<dyn Read + Send>;

/// A file being written.
///
/// Dropping the stream without calling [`WriteStream::finish`] abandons the
/// write; the target may be left incomplete and should be removed.
pub trait WriteStream: Write + Send {
    /// Flushes everything and reports whether the target accepted the file.
    fn finish(self: Box<Self>) -> Result<()>;
}

/// A file system.
///
/// Implementations are shared between threads, and several operations may run
/// at the same time. Calls block, so the user interface never makes them on its
/// own thread.
pub trait Vfs: Send + Sync {
    /// Text that identifies this file system to the user, such as
    /// `ftp://user@files.example`. Empty for the local one.
    fn label(&self) -> String;

    /// The folder to open first.
    fn home(&self) -> VPath {
        VPath::root()
    }

    /// What this file system can do.
    fn caps(&self) -> Caps;

    /// Lists a folder, without `.` and `..`, in no particular order.
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>>;

    /// Describes one item. A symbolic link is described itself, not its target. Some
    /// servers tell the permissions only in the listing of its folder.
    fn stat(&self, path: &VPath) -> Result<Entry>;

    /// Opens a file for reading, starting at `offset`.
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream>;

    /// Opens a file that was just written, to find out whether that worked. The
    /// data comes from the drive or the server if possible, not from memory.
    fn open_check(&self, path: &VPath) -> Result<ReadStream> {
        self.open_read(path, 0)
    }

    /// Opens a file for writing.
    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>>;

    /// Creates one folder. Its parent must exist.
    fn create_dir(&self, path: &VPath) -> Result<()>;

    /// Deletes a file or a symbolic link, never what the link points to.
    fn remove_file(&self, path: &VPath) -> Result<()>;

    /// Deletes an empty folder.
    fn remove_dir(&self, path: &VPath) -> Result<()>;

    /// Moves an item within this file system. Fails with
    /// [`ErrorKind::AlreadyExists`] if the target exists and `overwrite` is off,
    /// and with [`ErrorKind::CrossDevice`] if the data would have to be copied.
    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()>;

    /// Applies a time, permissions or marks. Those of a link are the ones of its target.
    fn set_meta(&self, _path: &VPath, _change: &MetaChange) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }

    /// Creates a symbolic link.
    fn create_symlink(&self, _path: &VPath, _target: &str) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }

    /// Capacity of the volume that holds `path`.
    fn space(&self, _path: &VPath) -> Result<Space> {
        Err(ErrorKind::Unsupported.into())
    }

    /// Makes sure that everything written to the volume of the folder `path` has
    /// reached it. Users unplug drives as soon as a progress bar is gone.
    fn sync(&self, _path: &VPath) -> Result<()> {
        Ok(())
    }

    /// The path in the form the operating system uses, for file systems whose
    /// files other programs can open.
    fn native_path(&self, _path: &VPath) -> Option<PathBuf> {
        None
    }

    /// The file that this file system is the contents of, such as an archive, and the
    /// file system that it is in.
    fn origin(&self) -> Option<(Arc<dyn Vfs>, VPath)> {
        None
    }

    /// Gets ready, which takes long for some file systems: an archive may have to be read
    /// to its end. Whoever reads after that sees changes that others have made before.
    /// Everything works without this too, but only this ends soon after `stop` is set,
    /// with [`ErrorKind::Cancelled`], and only this asks for a password that the user did
    /// not want to give before. It fails with the same error if the user does not want what
    /// this is for.
    fn prepare(&self, _need: Need, _stop: &Arc<AtomicBool>) -> Result<()> {
        Ok(())
    }

    /// Begins several changes that belong together. If every single change is
    /// expensive, this returns a view of the file system to make them in. They all take
    /// effect with [`Vfs::sync`] of the view, and are forgotten if it is dropped before.
    ///
    /// Waits while somebody else has such a view. Until the changes have taken effect,
    /// waiting and everything in the view fail soon after `stop` is set.
    fn begin(&self, _stop: &Arc<AtomicBool>) -> Result<Option<Arc<dyn Vfs>>> {
        Ok(None)
    }
}
