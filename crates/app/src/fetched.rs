//! Copies of files that other programs open.
//!
//! Other programs cannot read from servers or archives, so a job copies such a file to a
//! folder for it alone. These copies are temporary files, so they count like all others.

use ferro_temporary::{Counted, Folder, Store};
use ferro_vfs::*;
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

/// The folder for one file, as the job that copies it sees it. It goes away when this is
/// dropped.
pub struct Fetched {
    folder: Folder,
    store: Arc<Store>,
}

impl Fetched {
    pub fn new(store: Arc<Store>) -> Result<Self> {
        let folder = Folder::new()?;
        Ok(Self { folder, store })
    }

    pub fn path(&self) -> &Path {
        self.folder.path()
    }
}

struct Stream(Counted<Box<dyn WriteStream>>);

impl Write for Stream {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl WriteStream for Stream {
    fn finish(self: Box<Self>) -> Result<()> {
        self.0.into_inner().finish()
    }
}

impl Vfs for Fetched {
    fn label(&self) -> String {
        LocalFs.label()
    }

    fn caps(&self) -> Caps {
        LocalFs.caps()
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        LocalFs.list(dir)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        LocalFs.stat(path)
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        LocalFs.open_read(path, offset)
    }

    fn open_check(&self, path: &VPath) -> Result<ReadStream> {
        LocalFs.open_check(path)
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        let stream = LocalFs.open_write(path, options)?;
        if options.mode != WriteMode::Append {
            // Only one file is ever here, and it begins again.
            self.folder.forget();
        }
        Ok(Box::new(Stream(self.folder.counted(stream))))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        LocalFs.create_dir(path)
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        LocalFs.remove_file(path)
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        LocalFs.remove_dir(path)
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        LocalFs.rename(from, to, overwrite)
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        LocalFs.set_meta(path, change)
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        LocalFs.create_symlink(path, target)
    }

    /// What temporary files can take, so that the job asks before it copies too much.
    fn space(&self, path: &VPath) -> Result<Space> {
        Ok(Space {
            free: self.store.state()?.left(),
            ..LocalFs.space(path)?
        })
    }

    fn sync(&self, path: &VPath) -> Result<()> {
        LocalFs.sync(path)
    }

    fn native_path(&self, path: &VPath) -> Option<PathBuf> {
        LocalFs.native_path(path)
    }
}
