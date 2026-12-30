use crate::{
    Caps, ErrorKind, Kind, LocalFs, MetaChange, Result, VPath, Vfs, WriteMode, WriteOptions,
    WriteStream,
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
    folder.child(&format!(".{process:x}-{counter:x}-{number:x}{PART}"))
}

const PART: &str = ".ferro-part";

/// Whether this is such a name.
pub fn is_part(path: &VPath) -> bool {
    path.name().is_some_and(|name| name.ends_with(PART))
}

/// The file that a link leads to, or `path` if that is none or leads to nothing.
fn follow(fs: &dyn Vfs, path: VPath) -> VPath {
    let mut place = path.clone();
    // Links can lead to each other in a circle.
    for _ in 0..40 {
        let Ok(entry) = fs.stat(&place) else {
            break;
        };
        let Some(target) = entry.link_target.filter(|_| entry.kind == Kind::LinkToFile) else {
            return place;
        };
        if let Some(native) = fs.native_path(&place) {
            let found = std::fs::canonicalize(native);
            return found.map_or(path, |found| LocalFs::from_native(&found));
        }
        let folder = place.parent().unwrap_or_else(VPath::root);
        place = folder.resolve(&target);
    }
    path
}

/// A file that gets its name only once it is complete, so that something that is there
/// already is not lost if anything goes wrong. Dropping it removes what was written.
/// Links stay, and what they lead to is replaced.
pub struct NewFile {
    fs: Arc<dyn Vfs>,
    target: VPath,
    /// Where it is meanwhile.
    place: VPath,
    stream: Option<Box<dyn WriteStream>>,
    written: u64,
    is_in_place: bool,
    /// Whether something is there that this would replace.
    has_old: bool,
}

impl NewFile {
    /// `size` is the number of bytes that will be written, if known.
    pub fn create(fs: Arc<dyn Vfs>, target: VPath, size: Option<u64>) -> Result<Self> {
        if !fs.caps().has(Caps::WRITE | Caps::RENAME) {
            return Err(ErrorKind::ReadOnly.into());
        }
        // Some file systems do all of this on their own, and there every change is
        // expensive.
        let appears_complete = fs.caps().has(Caps::APPEARS_COMPLETE);
        let target = follow(&*fs, target);
        let has_old = appears_complete && fs.stat(&target).is_ok();
        let place = if appears_complete {
            target.clone()
        } else {
            part_beside(&target)
        };
        let options = WriteOptions {
            size,
            part_of: (!appears_complete).then(|| target.clone()),
            ..WriteOptions::new(match has_old {
                true => WriteMode::Overwrite,
                false => WriteMode::CreateNew,
            })
        };
        let stream = fs.open_write(&place, &options)?;
        Ok(Self {
            fs,
            target,
            place,
            stream: Some(stream),
            written: 0,
            is_in_place: false,
            has_old,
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
        if self.has_old && !replace {
            return Err(ErrorKind::AlreadyExists.into());
        }
        if let Some(stream) = self.stream.take() {
            stream.finish()?;
        }
        if self.place == self.target {
            self.is_in_place = true;
            return Ok(());
        }
        let caps = self.fs.caps();
        let is_known = caps.has(Caps::SET_MODE) || caps.has(Caps::SET_MARKS);
        if replace
            && is_known
            && let Ok(old) = self.fs.stat(&self.target)
        {
            let change = MetaChange {
                mode: old.mode.filter(|_| caps.has(Caps::SET_MODE)),
                hidden: (old.hidden && caps.has(Caps::SET_MARKS)).then_some(true),
                ..MetaChange::default()
            };
            if change != MetaChange::default() {
                // No reason to give up on a file that is complete.
                let _ = self.fs.set_meta(&self.place, &change);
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
        if !self.is_in_place && self.place != self.target {
            let _ = self.fs.remove_file(&self.place);
        }
    }
}
