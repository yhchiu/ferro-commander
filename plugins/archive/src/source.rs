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

/// A file that is read from wherever it is needed. It may consist of several ones, which
/// end with `.001`, `.002` and so on.
#[derive(Clone)]
pub struct File(Arc<Inner>);

struct Inner {
    fs: Arc<dyn Vfs>,
    parts: Arc<[Part]>,
    modified: Option<i64>,
    idle: Idle<Source>,
}

struct Part {
    path: VPath,
    start: u64,
    end: u64,
}

/// Finds the other parts of a file. A missing one in the middle is an error, but nobody
/// knows whether there should be more at the end.
fn parts(fs: &dyn Vfs, path: &VPath, len: u64) -> Result<Vec<Part>> {
    let mut parts = vec![Part {
        path: path.clone(),
        start: 0,
        end: len,
    }];
    let name = path.name().unwrap_or_default();
    let (Some(name), Some(folder)) = (name.strip_suffix(".001"), path.parent()) else {
        return Ok(parts);
    };
    let mut others: Vec<_> = fs
        .list(&folder)?
        .into_iter()
        .filter_map(|entry| {
            let number = entry.name.strip_prefix(name)?.strip_prefix('.')?;
            let number = number.parse::<usize>().ok().filter(|_| number.len() == 3)?;
            Some((number, entry))
        })
        .collect();
    others.sort_unstable_by_key(|(number, _)| *number);
    let mut start = len;
    for (number, entry) in others {
        if number < 2 {
            continue;
        }
        if number != parts.len() + 1 {
            let text = format!("the part {name}.{:03} is missing", parts.len() + 1);
            return Err(VfsError::new(ErrorKind::NotFound, text));
        }
        let end = start.saturating_add(entry.size);
        let path = folder.child(&entry.name);
        parts.push(Part { path, start, end });
        start = end;
    }
    Ok(parts)
}

impl File {
    pub fn new(fs: Arc<dyn Vfs>, path: VPath) -> Result<Self> {
        let entry = fs.stat(&path)?;
        Ok(Self(Arc::new(Inner {
            parts: parts(&*fs, &path, entry.size)?.into(),
            fs,
            modified: entry.modified,
            idle: Idle::new(),
        })))
    }

    pub fn len(&self) -> u64 {
        self.0.parts.last().map_or(0, |part| part.end)
    }

    /// Whether there are several files.
    pub fn is_split(&self) -> bool {
        self.0.parts.len() > 1
    }

    /// Does not keep it open until somebody reads it again.
    pub fn close(&self) {
        drop(self.0.idle.take(|_| true));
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
            parts: self.0.parts.clone(),
            len: self.len(),
            position: 0,
            stream: None,
            blocks: VecDeque::new(),
        });
        source.position = position;
        source
    }

    /// Like [`File::slice`], but the file is open already when this returns. If another
    /// one takes its place later, this still reads the old one.
    pub fn open_slice(&self, start: u64, end: u64) -> Result<impl Read + Send + use<>> {
        let mut source = self.read_at(start);
        source.hold(end)?;
        Ok(Slice {
            source: Some(source),
            left: end.saturating_sub(start),
        })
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
    parts: Arc<[Part]>,
    len: u64,
    position: u64,
    /// The end of an open part, and where it is.
    stream: Option<(u64, u64, ReadStream)>,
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

    /// Opens the file unless everything until `end` is known. If another one takes its
    /// place later, this still reads the old one.
    pub fn hold(&mut self, end: u64) -> Result<()> {
        let is_known = |number: &u64| self.blocks.iter().any(|(known, _)| known == number);
        let mut numbers = self.position / BLOCK..end.min(self.len).div_ceil(BLOCK);
        let Some(number) = numbers.find(|number| !is_known(number)) else {
            return Ok(());
        };
        let start = number * BLOCK;
        let index = self.parts.partition_point(|part| part.end <= start);
        let part = &self.parts[index];
        let is_there = self.stream.as_ref().is_some_and(|(end, position, _)| {
            *end == part.end && (*position..=position + SKIPPED).contains(&start)
        });
        if !is_there {
            // Some servers allow only one at a time.
            self.stream = None;
            let stream = self.fs.open_read(&part.path, start - part.start)?;
            self.stream = Some((part.end, start, stream));
        }
        Ok(())
    }

    fn load(&mut self, mut start: u64, mut block: &mut [u8]) -> Result<()> {
        while !block.is_empty() {
            let index = self.parts.partition_point(|part| part.end <= start);
            let end = self.parts[index].end;
            let count = block
                .len()
                .min((end - start).try_into().unwrap_or(usize::MAX));
            let (now, later) = block.split_at_mut(count);
            self.load_from(index, start, now)?;
            start += count as u64;
            block = later;
        }
        Ok(())
    }

    /// Reads from one part, with a stream that is open already if possible.
    fn load_from(&mut self, index: usize, start: u64, block: &mut [u8]) -> Result<()> {
        let part = &self.parts[index];
        if let Some((end, position, mut stream)) = self.stream.take()
            && end == part.end
            && (position..=position + SKIPPED).contains(&start)
        {
            // The server may have given up on the connection.
            let skipped = io::copy(&mut stream.by_ref().take(start - position), &mut io::sink());
            if skipped.is_ok_and(|count| count == start - position)
                && stream.read_exact(block).is_ok()
            {
                self.stream = Some((end, start + block.len() as u64, stream));
                return Ok(());
            }
        }
        let mut stream = self.fs.open_read(&part.path, start - part.start)?;
        stream.read_exact(block).map_err(|error| {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                VfsError::new(ErrorKind::Damaged, "the file has become shorter")
            } else {
                error.into()
            }
        })?;
        self.stream = Some((part.end, start + block.len() as u64, stream));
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

    fn data() -> Vec<u8> {
        let numbers = 0..1_000_000u32;
        numbers.map(|i| (i.wrapping_mul(7919) >> 7) as u8).collect()
    }

    #[test]
    fn every_place_can_be_read_in_any_order() {
        let folder = tempfile::tempdir().unwrap();
        let data = data();
        std::fs::write(folder.path().join("a"), &data).unwrap();
        let path = LocalFs::from_native(folder.path()).child("a");
        let file = File::new(Arc::new(LocalFs), path).unwrap();
        check(&file, &data);
        let mut end = file.read_at(0);
        assert_eq!(end.seek(SeekFrom::End(-5)).unwrap(), 999_995);
        assert_eq!(end.seek(SeekFrom::Current(-5)).unwrap(), 999_990);
        assert!(end.seek(SeekFrom::Current(-1_000_000)).is_err());
        std::fs::write(folder.path().join("a"), b"short").unwrap();
        let error = file.read_at(500_000).read(&mut [0; 9]).unwrap_err();
        assert_eq!(VfsError::from(error).kind, ErrorKind::Damaged);
    }

    #[test]
    fn parts_are_put_together() {
        let folder = tempfile::tempdir().unwrap();
        let data = data();
        let write = |number: usize, data: &[u8]| {
            let name = format!("a.b.{number:03}");
            std::fs::write(folder.path().join(name), data).unwrap();
        };
        // An empty one, and one that is smaller than a block.
        let ends = [0, 300_001, 300_001, 310_000, 999_000, 1_000_000];
        for (index, ends) in ends.windows(2).enumerate() {
            write(index + 1, &data[ends[0]..ends[1]]);
        }
        std::fs::write(folder.path().join("a.b.1000"), b"no part").unwrap();
        let path = LocalFs::from_native(folder.path()).child("a.b.001");
        let open = || File::new(Arc::new(LocalFs), path.clone());
        check(&open().unwrap(), &data);
        std::fs::remove_file(folder.path().join("a.b.003")).unwrap();
        let error = open().err().unwrap();
        assert!(error.to_string().contains("a.b.003"), "{error}");
    }

    fn check(file: &File, data: &[u8]) {
        assert_eq!(file.len(), data.len() as u64);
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
    }
}
