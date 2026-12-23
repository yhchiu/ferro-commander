//! Where a new archive is written.

use ferro_plugin::vfs::{NewFile, Result, VPath, Vfs};
use std::{
    fs::{self, OpenOptions},
    io::{self, BufWriter, Seek, SeekFrom, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const BUFFER: usize = 256 << 10;

/// The file that an archive is going to be. Nothing is there under this name until the
/// archive is complete.
#[derive(Clone)]
pub struct Target {
    pub around: Arc<dyn Vfs>,
    pub path: VPath,
    /// Whether a file that is there already is replaced.
    pub replaces: bool,
}

impl Target {
    /// Writes from the beginning to the end.
    pub fn stream(&self) -> Result<Stream> {
        let file = NewFile::create(self.around.clone(), self.path.clone(), None)?;
        Ok(Stream {
            file: BufWriter::with_capacity(BUFFER, file),
            replaces: self.replaces,
        })
    }

    /// Whether going back while writing needs no temporary file.
    pub fn is_near(&self) -> bool {
        self.around.native_path(&self.path).is_some()
    }

    /// Allows to go back while writing. Files on servers are written to this computer
    /// first.
    pub fn place(&self) -> Result<Place> {
        let mut new = None;
        let file = if self.is_near() {
            let file = NewFile::create(self.around.clone(), self.path.clone(), None)?;
            let native = self.around.native_path(file.place());
            let native = native.ok_or(ferro_plugin::vfs::ErrorKind::Unsupported)?;
            new = Some(file);
            OpenOptions::new().read(true).write(true).open(native)?
        } else {
            tempfile::tempfile()?
        };
        Ok(Place {
            file: BufWriter::with_capacity(BUFFER, file),
            position: 0,
            scissors: Scissors::default(),
            new,
            target: self.clone(),
        })
    }
}

/// An archive that is written from the beginning to the end.
pub struct Stream {
    file: BufWriter<NewFile>,
    replaces: bool,
}

impl Stream {
    pub fn finish(self) -> Result<()> {
        let file = self.file.into_inner().map_err(|error| error.into_error())?;
        file.finish(self.replaces)
    }
}

impl Write for Stream {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.file.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Cuts off what is behind the current position. This reaches a [`Place`] that a writer of
/// archives has taken.
#[derive(Clone, Default)]
pub struct Scissors(Arc<AtomicBool>);

impl Scissors {
    pub fn cut(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// An archive in which the writer can go back.
pub struct Place {
    file: BufWriter<fs::File>,
    position: u64,
    scissors: Scissors,
    /// This is dropped last, and removes the file if it was not finished.
    new: Option<NewFile>,
    target: Target,
}

impl Place {
    pub fn scissors(&self) -> Scissors {
        self.scissors.clone()
    }

    /// Where the next bytes go.
    pub fn position(&self) -> u64 {
        self.position
    }

    /// Goes back, and removes everything behind that.
    pub fn go_back(&mut self, position: u64) -> io::Result<()> {
        self.seek(SeekFrom::Start(position))?;
        self.scissors.cut();
        self.cut()
    }

    /// Everything that was written so far.
    pub fn written(&mut self) -> io::Result<&mut fs::File> {
        self.file.flush()?;
        Ok(self.file.get_mut())
    }

    fn cut(&mut self) -> io::Result<()> {
        if self.scissors.0.swap(false, Ordering::Relaxed) {
            self.file.flush()?;
            self.file.get_ref().set_len(self.position)?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        self.cut()?;
        let mut file = self.file.into_inner().map_err(|error| error.into_error())?;
        if let Some(new) = self.new {
            file.sync_all()?;
            drop(file);
            return new.finish(self.target.replaces);
        }
        let Target { around, path, .. } = self.target;
        let size = file.seek(SeekFrom::End(0))?;
        file.rewind()?;
        let mut new = NewFile::create(around, path, Some(size))?;
        let mut buffer = vec![0; 1 << 20];
        loop {
            match io::Read::read(&mut file, &mut buffer)? {
                0 => break,
                count => new.write_all(&buffer[..count])?,
            }
        }
        new.finish(self.target.replaces)
    }
}

impl Write for Place {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.cut()?;
        let count = self.file.write(data)?;
        self.position += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for Place {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.cut()?;
        // Asking for the position is no reason to write what is in the buffer.
        let is_here = match to {
            SeekFrom::Current(distance) => distance == 0,
            SeekFrom::Start(position) => position == self.position,
            SeekFrom::End(_) => false,
        };
        if !is_here {
            self.position = self.file.seek(to)?;
        }
        Ok(self.position)
    }
}
