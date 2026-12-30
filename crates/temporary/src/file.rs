//! What is written, and how much of the room it takes.

use crate::{Room, room};
use ferro_vfs::{ErrorKind, Result, Shortage, VfsError};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

/// Whoever writes asks again after so many bytes, and the first time after fewer.
const STEP: u64 = 64 << 20;
const FIRST_STEP: u64 = 1 << 20;

/// A part of the room, which goes back when this is dropped.
struct Share {
    room: Arc<dyn Room>,
    folder: PathBuf,
    taken: u64,
    /// How much of that was really written.
    used: u64,
}

impl Share {
    fn new() -> Result<Self> {
        let room = room();
        Ok(Self {
            folder: room.folder()?,
            room,
            taken: 0,
            used: 0,
        })
    }

    /// Asks whether there is room for so much more, without taking it.
    fn expect(&self, more: u64) -> Result<()> {
        let missing = (self.used + more).saturating_sub(self.taken);
        self.room.check(&self.folder, missing)
    }

    fn take(&mut self, more: u64) -> Result<()> {
        self.room.take(&self.folder, more)?;
        self.taken += more;
        Ok(())
    }

    /// Makes sure that there is room for `total` bytes. Takes more than that if more is
    /// likely to come, because asking for every few bytes would be slow.
    fn reach(&mut self, total: u64) -> Result<()> {
        let missing = total.saturating_sub(self.taken);
        if missing == 0 {
            return Ok(());
        }
        let step = self.taken.clamp(FIRST_STEP, STEP);
        if step > missing && self.take(step).is_ok() {
            return Ok(());
        }
        self.take(missing)
    }

    /// Gives back what was not used after all.
    fn settle(&mut self) {
        let rest = self.taken.saturating_sub(self.used);
        if rest > 0 {
            self.room.give_back(rest);
            self.taken -= rest;
        }
    }

    /// Says which disk is full. Others write to it as well, so that can happen at any time.
    fn explain(&self, error: io::Error) -> io::Error {
        let error = VfsError::from(error);
        if error.kind != ErrorKind::NoSpace || error.shortage.is_some() {
            return error.into();
        }
        let shortage = Shortage {
            place: self.folder.display().to_string(),
            is_temporary: true,
            ..Default::default()
        };
        error.with_shortage(shortage).into()
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        self.used = 0;
        self.settle();
    }
}

/// A file without a name, wherever the system allows that. It is gone as soon as nobody has
/// it open, also if the program ends in any way.
pub struct TemporaryFile {
    /// Closed before the room goes back.
    file: File,
    share: Share,
    position: u64,
}

impl TemporaryFile {
    pub fn new() -> Result<Self> {
        let share = Share::new()?;
        let file = tempfile::tempfile_in(&share.folder);
        Ok(Self {
            file: file.map_err(|error| share.explain(error))?,
            share,
            position: 0,
        })
    }

    /// Asks whether there is room for so much, if that is known before it is written.
    pub fn expect(&self, bytes: u64) -> Result<()> {
        self.share.expect(bytes.saturating_sub(self.len()))
    }

    pub fn len(&self) -> u64 {
        self.share.used
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Cuts off the end.
    pub fn set_len(&mut self, len: u64) -> io::Result<()> {
        self.share.reach(len)?;
        self.file.set_len(len)?;
        self.share.used = len;
        Ok(())
    }

    /// Gives back what was asked for and not written. More can be written nevertheless.
    pub fn settle(&mut self) {
        self.share.settle();
    }

    /// Reads from any place. Several threads can do that at the same time.
    pub fn read_at(&self, data: &mut [u8], position: u64) -> io::Result<usize> {
        #[cfg(unix)]
        return std::os::unix::fs::FileExt::read_at(&self.file, data, position);
        // This moves the position, but only that of the system.
        #[cfg(windows)]
        return std::os::windows::fs::FileExt::seek_read(&self.file, data, position);
    }
}

impl Read for TemporaryFile {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let count = self.read_at(data, self.position)?;
        self.position += count as u64;
        Ok(count)
    }
}

impl Write for TemporaryFile {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.share.reach(self.position + data.len() as u64)?;
        #[cfg(unix)]
        let count = std::os::unix::fs::FileExt::write_at(&self.file, data, self.position);
        #[cfg(windows)]
        let count = std::os::windows::fs::FileExt::seek_write(&self.file, data, self.position);
        let count = count.map_err(|error| self.share.explain(error))?;
        self.position += count as u64;
        self.share.used = self.share.used.max(self.position);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for TemporaryFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let position = match to {
            SeekFrom::Start(position) => Some(position),
            SeekFrom::End(offset) => self.len().checked_add_signed(offset),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
        };
        self.position = position.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}

/// A folder for files that other programs have to find. It goes away with all that is in it
/// when this is dropped, but stays if the program is killed.
pub struct Folder {
    folder: tempfile::TempDir,
    share: Arc<Mutex<Share>>,
}

impl Folder {
    pub fn new() -> Result<Self> {
        let share = Share::new()?;
        #[cfg_attr(windows, expect(unused_mut))]
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
        let folder = builder.tempdir_in(&share.folder);
        Ok(Self {
            folder: folder.map_err(|error| share.explain(error))?,
            share: Arc::new(Mutex::new(share)),
        })
    }

    pub fn path(&self) -> &Path {
        self.folder.path()
    }

    /// Asks whether there is room for so much, if that is known before it is written.
    pub fn expect(&self, bytes: u64) -> Result<()> {
        let share = self.share.lock().unwrap_or_else(PoisonError::into_inner);
        share.expect(bytes)
    }

    /// Gives back what was asked for and not written. More can be written nevertheless.
    pub fn settle(&self) {
        let mut share = self.share.lock().unwrap_or_else(PoisonError::into_inner);
        share.settle();
    }

    /// Nothing of what was counted is there anymore.
    pub fn forget(&self) {
        let mut share = self.share.lock().unwrap_or_else(PoisonError::into_inner);
        share.used = 0;
        share.settle();
    }

    /// Counts what goes to this writer, which writes to a file in this folder.
    pub fn counted<W: Write>(&self, writer: W) -> Counted<W> {
        Counted {
            writer,
            share: self.share.clone(),
        }
    }

    /// Creates a file that only this user can read.
    pub fn create(&self, name: &str) -> Result<Counted<File>> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        Ok(self.counted(options.open(self.path().join(name))?))
    }
}

/// Writes to a file in a [`Folder`], from the beginning to the end.
pub struct Counted<W> {
    writer: W,
    share: Arc<Mutex<Share>>,
}

impl<W> Counted<W> {
    /// For when everything has been written.
    pub fn into_inner(self) -> W {
        let mut share = self.share.lock().unwrap_or_else(PoisonError::into_inner);
        share.settle();
        self.writer
    }
}

impl<W: Write> Write for Counted<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut share = self.share.lock().unwrap_or_else(PoisonError::into_inner);
        let total = share.used + data.len() as u64;
        share.reach(total)?;
        let count = self
            .writer
            .write(data)
            .map_err(|error| share.explain(error))?;
        share.used += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}
