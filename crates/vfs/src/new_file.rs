use crate::{
    Caps, ErrorKind, MetaChange, Result, VPath, Vfs, WriteMode, WriteOptions, WriteStream,
};
use std::{
    io::{self, Write},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

/// How long to wait for others who still have the old file open. Those that only keep it
/// in case that they need it again let go of it before.
const PATIENCE: Duration = Duration::from_secs(6);

/// A name next to `target` for a file that is not complete yet. The original name is
/// left out because it may already be as long as names can be.
pub fn part_beside(target: &VPath) -> VPath {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let process = std::process::id();
    // Every plugin has a counter of its own.
    let counter = (&raw const NUMBER).addr();
    let folder = target.parent().unwrap_or_else(VPath::root);
    folder.child(&format!(".{process:x}-{counter:x}-{number:x}.ferro-part"))
}

/// A file that gets its name only once it is complete, so that something that is there
/// already is not lost if anything goes wrong. Dropping it removes what was written.
pub struct NewFile {
    fs: Arc<dyn Vfs>,
    target: VPath,
    /// Where it is meanwhile.
    place: VPath,
    stream: Option<Box<dyn WriteStream>>,
    written: u64,
    is_in_place: bool,
}

impl NewFile {
    /// `size` is the number of bytes that will be written, if known.
    pub fn create(fs: Arc<dyn Vfs>, target: VPath, size: Option<u64>) -> Result<Self> {
        if !fs.caps().has(Caps::WRITE | Caps::RENAME) {
            return Err(ErrorKind::ReadOnly.into());
        }
        let place = part_beside(&target);
        let options = WriteOptions {
            size,
            ..WriteOptions::new(WriteMode::CreateNew)
        };
        let stream = fs.open_write(&place, &options)?;
        Ok(Self {
            fs,
            target,
            place,
            stream: Some(stream),
            written: 0,
            is_in_place: false,
        })
    }

    /// Where it is until it is finished.
    pub fn place(&self) -> &VPath {
        &self.place
    }

    /// Bytes so far.
    pub fn written(&self) -> u64 {
        self.written
    }

    /// Puts the file in its place and waits until the drive has it. Fails with
    /// [`ErrorKind::AlreadyExists`] if something is there, unless it is to be replaced.
    pub fn finish(mut self, replace: bool) -> Result<()> {
        if let Some(stream) = self.stream.take() {
            stream.finish()?;
        }
        let caps = self.fs.caps();
        if replace && caps.has(Caps::SET_MODE) {
            let mode = self.fs.stat(&self.target).ok().and_then(|old| old.mode);
            if mode.is_some() {
                let modified = None;
                // No reason to give up on a file that is complete.
                let _ = self
                    .fs
                    .set_meta(&self.place, &MetaChange { modified, mode });
            }
        }
        self.put_in_place(replace)?;
        self.is_in_place = true;
        let folder = self.target.parent().unwrap_or_else(VPath::root);
        self.fs.sync(&folder)
    }

    fn put_in_place(&self, replace: bool) -> Result<()> {
        let deadline = Instant::now() + PATIENCE;
        // Windows says so if the old file is open.
        let is_denial = |kind| {
            cfg!(windows) && kind == ErrorKind::PermissionDenied && self.fs.caps().has(Caps::LOCAL)
        };
        loop {
            match self.fs.rename(&self.place, &self.target, replace) {
                Err(error)
                    if replace
                        && (error.kind == ErrorKind::InUse || is_denial(error.kind))
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(100));
                }
                result => return result,
            }
        }
    }
}

impl Write for NewFile {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let stream = self.stream.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        let count = stream.write(data)?;
        self.written += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.as_mut().map_or(Ok(()), |stream| stream.flush())
    }
}

impl Drop for NewFile {
    fn drop(&mut self) {
        // It cannot be removed on Windows while it is open.
        self.stream = None;
        if !self.is_in_place {
            let _ = self.fs.remove_file(&self.place);
        }
    }
}
