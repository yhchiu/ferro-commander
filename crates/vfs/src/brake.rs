use crate::*;
use std::{
    io,
    sync::{Mutex, PoisonError, atomic::Ordering},
};

/// Stops work that somebody else does with a [`Braked`] file system, such as a plugin that
/// writes a large archive.
#[derive(Clone, Default)]
pub struct Brake(Arc<Mutex<Option<Arc<AtomicBool>>>>);

impl Brake {
    /// Reading and writing fails as soon as `stop` is set.
    pub fn set(&self, stop: Arc<AtomicBool>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(stop);
    }

    /// Nobody can stop it anymore.
    pub fn release(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// What was set.
    pub fn stop(&self) -> Option<Arc<AtomicBool>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn check(&self) -> Result<()> {
        if self.stop().is_some_and(|stop| stop.load(Ordering::Relaxed)) {
            return Err(ErrorKind::Cancelled.into());
        }
        Ok(())
    }
}

/// A file system in which reading and writing can be stopped. What removes unfinished files
/// works in any case.
pub struct Braked {
    pub fs: Arc<dyn Vfs>,
    pub brake: Brake,
    /// Is called before one file takes the place of another. Not every system does that
    /// while somebody has the old one open.
    pub before_replacing: Option<Announcement>,
}

pub type Announcement = Box<dyn Fn() + Send + Sync>;

struct Stream<S>(S, Brake);

impl Read for Stream<ReadStream> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.1.check()?;
        self.0.read(data)
    }
}

impl Write for Stream<Box<dyn WriteStream>> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.1.check()?;
        self.0.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl WriteStream for Stream<Box<dyn WriteStream>> {
    fn finish(self: Box<Self>) -> Result<()> {
        self.1.check()?;
        self.0.finish()
    }
}

impl Vfs for Braked {
    fn label(&self) -> String {
        self.fs.label()
    }

    fn home(&self) -> VPath {
        self.fs.home()
    }

    fn caps(&self) -> Caps {
        self.fs.caps()
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.fs.list(dir)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.fs.stat(path)
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        self.brake.check()?;
        let stream = self.fs.open_read(path, offset)?;
        Ok(Box::new(Stream(stream, self.brake.clone())))
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        self.brake.check()?;
        let stream = self.fs.open_write(path, options)?;
        Ok(Box::new(Stream(stream, self.brake.clone())))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.fs.create_dir(path)
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.fs.remove_file(path)
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.fs.remove_dir(path)
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        if let Some(tell) = self.before_replacing.as_ref().filter(|_| overwrite) {
            tell();
        }
        self.fs.rename(from, to, overwrite)
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        self.fs.set_meta(path, change)
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        self.fs.create_symlink(path, target)
    }

    fn space(&self, path: &VPath) -> Result<Space> {
        self.fs.space(path)
    }

    fn sync(&self, path: &VPath) -> Result<()> {
        self.fs.sync(path)
    }

    fn open_check(&self, path: &VPath) -> Result<ReadStream> {
        self.fs.open_check(path)
    }

    fn native_path(&self, path: &VPath) -> Option<PathBuf> {
        self.fs.native_path(path)
    }

    fn origin(&self) -> Option<(Arc<dyn Vfs>, VPath)> {
        self.fs.origin()
    }
}
