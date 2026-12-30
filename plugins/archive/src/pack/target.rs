//! Where a new archive is written.

use ferro_plugin::{
    temporary::TemporaryFile,
    vfs::{Caps, NewFile, Result, VPath, Vfs, VfsError},
};
use std::{
    fs::{File, OpenOptions},
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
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
        let paper = if self.drafts() {
            Sheet::Draft(TemporaryFile::new()?)
        } else {
            let file = NewFile::create(self.around.clone(), self.path.clone(), None)?;
            Sheet::Final(file)
        };
        Ok(Stream {
            file: BufWriter::with_capacity(BUFFER, paper),
            target: self.clone(),
        })
    }

    /// Whether the size of a file has to be known before it is written there. The archive is
    /// a temporary file first in any case, and here somebody looks whether there is room.
    pub fn drafts(&self) -> bool {
        self.around.caps().has(Caps::DRAFTS)
    }

    /// Copies what is complete to where it belongs.
    fn send(self, mut file: TemporaryFile) -> Result<()> {
        let size = file.seek(SeekFrom::End(0))?;
        file.rewind()?;
        let mut new = NewFile::create(self.around, self.path, Some(size))?;
        let mut buffer = vec![0; 1 << 20];
        loop {
            match file.read(&mut buffer)? {
                0 => break,
                count => new.write_all(&buffer[..count])?,
            }
        }
        new.finish(self.replaces)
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
            let file = OpenOptions::new().read(true).write(true).open(native)?;
            Paper::Final(file)
        } else {
            Paper::Draft(TemporaryFile::new()?)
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
    file: BufWriter<Sheet>,
    target: Target,
}

/// What such an archive is written on.
enum Sheet {
    Final(NewFile),
    /// Copied when it is complete.
    Draft(TemporaryFile),
}

impl Write for Sheet {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match self {
            Self::Final(file) => file.write(data),
            Self::Draft(file) => file.write(data),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Final(file) => file.flush(),
            Self::Draft(file) => file.flush(),
        }
    }
}

impl Stream {
    pub fn finish(self) -> Result<()> {
        let file = self.file.into_inner().map_err(|error| error.into_error())?;
        match file {
            Sheet::Final(file) => file.finish(self.target.replaces),
            Sheet::Draft(file) => self.target.send(file),
        }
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

/// What an archive is written on, if the writer can go back.
pub enum Paper {
    /// Next to where the archive is going to be.
    Final(File),
    /// Copied when it is complete.
    Draft(TemporaryFile),
}

impl Paper {
    fn set_len(&mut self, len: u64) -> io::Result<()> {
        match self {
            Self::Final(file) => file.set_len(len),
            Self::Draft(file) => file.set_len(len),
        }
    }
}

impl Read for Paper {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Final(file) => file.read(data),
            Self::Draft(file) => file.read(data),
        }
    }
}

impl Write for Paper {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match self {
            Self::Final(file) => file.write(data),
            Self::Draft(file) => file.write(data),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for Paper {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match self {
            Self::Final(file) => file.seek(to),
            Self::Draft(file) => file.seek(to),
        }
    }
}

/// An archive in which the writer can go back.
pub struct Place {
    file: BufWriter<Paper>,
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
    pub fn written(&mut self) -> io::Result<&mut Paper> {
        self.file.flush()?;
        Ok(self.file.get_mut())
    }

    fn cut(&mut self) -> io::Result<()> {
        if self.scissors.0.swap(false, Ordering::Relaxed) {
            self.file.flush()?;
            self.file.get_mut().set_len(self.position)?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        self.cut()?;
        let file = self.file.into_inner().map_err(|error| error.into_error())?;
        match (file, self.new) {
            (Paper::Final(file), Some(new)) => {
                file.sync_all()?;
                new.finish(self.target.replaces)
            }
            (Paper::Draft(file), None) => self.target.send(file),
            // They are made together.
            _ => Err(VfsError::other("the archive is not where it should be")),
        }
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
