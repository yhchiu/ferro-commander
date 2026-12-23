//! Random access to a file in any file system.

use crate::idle::Idle;
use ferro_plugin::vfs::{ErrorKind, ReadStream, Result, VPath, Vfs, VfsError};
use std::{
    collections::VecDeque,
    io::{self, Read, Seek, SeekFrom},
    sync::Arc,
};

/// Bytes that are read at once.
const BLOCK: u64 = 64 << 10;
/// How many blocks are remembered.
const KEPT: usize = 8;
/// Reading this many bytes for nothing is faster than asking a server for something
/// else.
const SKIPPED: u64 = 256 << 10;

/// A file that is read from wherever it is needed.
#[derive(Clone)]
pub struct File(Arc<Inner>);

struct Inner {
    fs: Arc<dyn Vfs>,
    path: VPath,
    len: u64,
    modified: Option<i64>,
    idle: Idle<Source>,
}

impl File {
    pub fn new(fs: Arc<dyn Vfs>, path: VPath) -> Result<Self> {
        let entry = fs.stat(&path)?;
        Ok(Self(Arc::new(Inner {
            fs,
            path,
            len: entry.size,
            modified: entry.modified,
            idle: Idle::new(),
        })))
    }

    pub fn len(&self) -> u64 {
        self.0.len
    }

    /// Milliseconds since the Unix epoch.
    pub fn modified(&self) -> Option<i64> {
        self.0.modified
    }

    /// Begins to read at `position`.
    pub fn read_at(&self, position: u64) -> Source {
        let source = self.0.idle.take(|_| true);
        let mut source = source.unwrap_or_else(|| Source {
            file: Arc::downgrade(&self.0),
            fs: self.0.fs.clone(),
            path: self.0.path.clone(),
            len: self.0.len,
            position: 0,
            stream: None,
            blocks: VecDeque::new(),
        });
        source.position = position;
        source
    }

    /// Reads from `start` to `end`. It is an error if the file ends before.
    pub fn slice(&self, start: u64, end: u64) -> impl Read + Send + use<> {
        Slice {
            source: Some(self.read_at(start)),
            left: end.saturating_sub(start),
        }
    }
}

/// Some bytes of a file.
struct Slice {
    source: Option<Source>,
    left: u64,
}

impl Read for Slice {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let len = data.len().min(self.left.try_into().unwrap_or(usize::MAX));
        let Some(source) = self.source.as_mut().filter(|_| len > 0) else {
            return Ok(0);
        };
        let count = source.read(&mut data[..len])?;
        if count == 0 {
            return Err(VfsError::new(ErrorKind::Damaged, "the end of the file is missing").into());
        }
        self.left -= count as u64;
        Ok(count)
    }
}

impl Drop for Slice {
    fn drop(&mut self) {
        if let Some(source) = self.source.take() {
            source.rest();
        }
    }
}

/// One place in a [`File`]. When it is no longer needed, [`Source::rest`] lets the next
/// one go on with the same stream.
pub struct Source {
    file: std::sync::Weak<Inner>,
    fs: Arc<dyn Vfs>,
    path: VPath,
    len: u64,
    position: u64,
    /// An open file, and where it is.
    stream: Option<(u64, ReadStream)>,
    /// What was read last, by the number of the block.
    blocks: VecDeque<(u64, Vec<u8>)>,
}

impl Source {
    pub fn rest(self) {
        if let Some(file) = self.file.upgrade() {
            file.idle.put(self);
        }
    }

    /// How much there is until the end of the file.
    pub fn left(&self) -> u64 {
        self.len.saturating_sub(self.position)
    }

    /// Reads one block with a stream that is open already, if possible.
    fn load(&mut self, start: u64, block: &mut [u8]) -> Result<()> {
        if let Some((position, mut stream)) = self.stream.take()
            && (position..=position + SKIPPED).contains(&start)
        {
            // The server may have given up on the connection.
            let skipped = io::copy(&mut stream.by_ref().take(start - position), &mut io::sink());
            if skipped.is_ok_and(|count| count == start - position)
                && stream.read_exact(block).is_ok()
            {
                self.stream = Some((start + block.len() as u64, stream));
                return Ok(());
            }
        }
        let mut stream = self.fs.open_read(&self.path, start)?;
        stream.read_exact(block).map_err(|error| {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                VfsError::new(ErrorKind::Damaged, "the file has become shorter")
            } else {
                error.into()
            }
        })?;
        self.stream = Some((start + block.len() as u64, stream));
        Ok(())
    }
}

impl Read for Source {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        if self.position >= self.len || data.is_empty() {
            return Ok(0);
        }
        let number = self.position / BLOCK;
        let found = self.blocks.iter().position(|(known, _)| *known == number);
        let index = match found {
            Some(index) => index,
            None => {
                let mut block = if self.blocks.len() < KEPT {
                    Vec::new()
                } else {
                    self.blocks.pop_front().unwrap_or_default().1
                };
                let start = number * BLOCK;
                block.resize(BLOCK.min(self.len - start) as usize, 0);
                self.load(start, &mut block)?;
                self.blocks.push_back((number, block));
                self.blocks.len() - 1
            }
        };
        let block = &self.blocks[index].1[(self.position % BLOCK) as usize..];
        let count = block.len().min(data.len());
        data[..count].copy_from_slice(&block[..count]);
        self.position += count as u64;
        Ok(count)
    }
}

impl Seek for Source {
    fn seek(&mut self, target: SeekFrom) -> io::Result<u64> {
        let position = match target {
            SeekFrom::Start(position) => Some(position),
            SeekFrom::End(offset) => self.len.checked_add_signed(offset),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
        };
        self.position = position.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_plugin::vfs::LocalFs;

    #[test]
    fn every_place_can_be_read_in_any_order() {
        let folder = tempfile::tempdir().unwrap();
        let data: Vec<u8> = (0..1_000_000u32)
            .map(|i| (i.wrapping_mul(7919) >> 7) as u8)
            .collect();
        std::fs::write(folder.path().join("a"), &data).unwrap();
        let path = LocalFs::from_native(folder.path()).child("a");
        let file = File::new(Arc::new(LocalFs), path).unwrap();
        assert_eq!(file.len(), 1_000_000);
        let mut state = 1u64;
        for _ in 0..500 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let start = (state >> 33) as usize % (data.len() + 10);
            let len = (state >> 20) as usize % 200_000;
            let mut found = Vec::new();
            let mut source = file.read_at(start as u64);
            source
                .by_ref()
                .take(len as u64)
                .read_to_end(&mut found)
                .unwrap();
            let expected = data.get(start..).unwrap_or_default();
            assert!(found == expected[..len.min(expected.len())]);
            source.rest();
        }
        let mut end = file.read_at(0);
        assert_eq!(end.seek(SeekFrom::End(-5)).unwrap(), 999_995);
        assert_eq!(end.seek(SeekFrom::Current(-5)).unwrap(), 999_990);
        assert!(end.seek(SeekFrom::Current(-1_000_000)).is_err());
        std::fs::write(folder.path().join("a"), b"short").unwrap();
        let error = file.read_at(500_000).read(&mut [0; 9]).unwrap_err();
        assert_eq!(VfsError::from(error).kind, ErrorKind::Damaged);
    }
}
