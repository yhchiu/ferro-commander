//! The local files as if they were on a server.

use super::Window;
use ferro_core::Location;
use ferro_vfs::*;
use std::{
    io::{self, Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

#[derive(Default)]
pub struct Server {
    /// How often somebody began to read a file.
    pub reads: AtomicU64,
    /// Bytes that were read.
    pub read: AtomicU64,
    /// Bytes that were written.
    pub written: AtomicU64,
    /// Nothing works anymore.
    pub is_broken: AtomicBool,
    /// The connection breaks as soon as so many bytes were read, one after the other.
    pub breaks: Mutex<Vec<u64>>,
    /// Breaks as soon as somebody has written a megabyte.
    pub is_weak: AtomicBool,
    /// Whoever wants to read a file has to wait.
    pub is_slow: AtomicBool,
    /// Files can only be read from their beginning.
    pub is_one_way: AtomicBool,
    pub is_read_only: AtomicBool,
}

impl Server {
    /// Shows the files of the left folder as those of a new server in the left pane.
    pub fn show(window: &mut Window) -> Arc<Self> {
        let server = Arc::<Self>::default();
        let folder = LocalFs::from_native(&window.path("left"));
        let place = Location::new(Arc::new(Remote(server.clone())), folder);
        let context = egui::Context::default();
        window.app().panes[0].tab_mut().go(place, None, &context);
        window.settle();
        server
    }

    fn check(&self) -> Result<()> {
        match self.is_broken.load(Relaxed) {
            true => Err(ErrorKind::ConnectionFailed.into()),
            false => Ok(()),
        }
    }
}

struct Writer(Box<dyn WriteStream>, Arc<Server>);

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.1.is_weak.load(Relaxed) && self.1.written.load(Relaxed) > 1 << 20 {
            self.1.is_broken.store(true, Relaxed);
        }
        self.1.check()?;
        let count = self.0.write(data)?;
        self.1.written.fetch_add(count as u64, Relaxed);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl WriteStream for Writer {
    fn finish(self: Box<Self>) -> Result<()> {
        self.1.check()?;
        self.0.finish()
    }
}

struct Reader(ReadStream, Arc<Server>);

impl Read for Reader {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.1.check()?;
        let mut breaks = self.1.breaks.lock().unwrap();
        if breaks
            .pop_if(|at| self.1.read.load(Relaxed) >= *at)
            .is_some()
        {
            return Err(VfsError::from(ErrorKind::ConnectionFailed).into());
        }
        drop(breaks);
        let count = self.0.read(data)?;
        self.1.read.fetch_add(count as u64, Relaxed);
        Ok(count)
    }
}

struct Remote(Arc<Server>);

impl Vfs for Remote {
    fn label(&self) -> String {
        "server.example".into()
    }
    fn caps(&self) -> Caps {
        match self.0.is_read_only.load(Relaxed) {
            true => Caps::default(),
            false => Caps::WRITE | Caps::RENAME | Caps::SET_MODIFIED,
        }
    }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.0.check()?;
        LocalFs.list(dir)
    }
    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.0.check()?;
        LocalFs.stat(path)
    }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        while self.0.is_slow.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.0.check()?;
        if offset > 0 && self.0.is_one_way.load(Relaxed) {
            return Err(ErrorKind::Unsupported.into());
        }
        self.0.reads.fetch_add(1, Relaxed);
        let stream = LocalFs.open_read(path, offset)?;
        Ok(Box::new(Reader(stream, self.0.clone())))
    }
    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        self.0.check()?;
        let stream = LocalFs.open_write(path, options)?;
        Ok(Box::new(Writer(stream, self.0.clone())))
    }
    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.0.check()?;
        LocalFs.create_dir(path)
    }
    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.0.check()?;
        LocalFs.remove_file(path)
    }
    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.0.check()?;
        LocalFs.remove_dir(path)
    }
    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        self.0.check()?;
        LocalFs.rename(from, to, overwrite)
    }
    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        self.0.check()?;
        LocalFs.set_meta(path, change)
    }
}
