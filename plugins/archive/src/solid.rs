//! Data that can only be unpacked from the beginning.
//!
//! As long as it is read in one direction, nothing is kept. If somebody goes back again
//! and again, what was unpacked goes into a temporary file, so that no part has to be
//! unpacked for a third time.

use crate::{error::unpacking_failed, idle::Idle};
use ferro_plugin::{
    temporary::TemporaryFile,
    vfs::{ErrorKind, ReadStream, Result, VfsError},
};
use std::{
    io::{self, Read, Seek, SeekFrom, Write},
    sync::{Arc, Mutex, PoisonError},
};

/// Data up to this size stays in memory.
const IN_MEMORY: usize = 32 << 20;
/// Bytes that may be unpacked again before a temporary file is worth it.
const REPEATED: u64 = 64 << 20;

/// Data to go through for nothing rather than beginning at a better place.
const SKIPPED: u64 = 4 << 20;

pub type Unpacker = Box<dyn Read + Send>;
type Begin = dyn Fn(u64) -> Result<Unpacker> + Send + Sync;
type Enter = dyn Fn(u64) -> u64 + Send + Sync;

pub struct Solid {
    /// Unpacks from such a position on.
    begin: Box<Begin>,
    /// Where to begin in order to get to a position. This may change after an error.
    enter: Box<Enter>,
    state: Mutex<State>,
    idle: Idle<Reached>,
}

/// An unpacker that has come to this position.
struct Reached {
    unpacker: Unpacker,
    position: u64,
}

struct State {
    kept: Kept,
    /// How far anybody has come, and how much had to be unpacked again.
    furthest: u64,
    repeated: u64,
}

enum Kept {
    Nothing,
    /// All of it.
    Memory(Arc<[u8]>),
    /// The beginning, up to where the unpacker is.
    File(TemporaryFile, Option<Reached>),
    /// There is no room.
    Impossible,
}

/// Goes through the data for the first time, and remembers it if it is small.
pub struct FirstPass {
    unpacker: Unpacker,
    pub position: u64,
    memory: Option<Vec<u8>>,
}

impl FirstPass {
    pub fn new(unpacker: Unpacker) -> Self {
        Self {
            unpacker,
            position: 0,
            memory: Some(Vec::new()),
        }
    }
}

impl Read for FirstPass {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let count = self.unpacker.read(data)?;
        self.position += count as u64;
        if let Some(memory) = &mut self.memory {
            if memory.len() + count > IN_MEMORY {
                self.memory = None;
            } else {
                memory.extend_from_slice(&data[..count]);
            }
        }
        Ok(count)
    }
}

impl Solid {
    /// `begin` starts again from the beginning.
    pub fn new(
        begin: impl Fn() -> Result<Unpacker> + Send + Sync + 'static,
        first: Option<FirstPass>,
    ) -> Arc<Self> {
        Self::make(Box::new(move |_| begin()), Box::new(|_| 0), first)
    }

    /// For data that have more than one place to begin at. `enter` finds the best one for
    /// a position, and `begin` starts there.
    pub fn with_entries(
        begin: impl Fn(u64) -> Result<Unpacker> + Send + Sync + 'static,
        enter: impl Fn(u64) -> u64 + Send + Sync + 'static,
    ) -> Arc<Self> {
        Self::make(Box::new(begin), Box::new(enter), None)
    }

    fn make(begin: Box<Begin>, enter: Box<Enter>, first: Option<FirstPass>) -> Arc<Self> {
        let memory = first.and_then(|first| first.memory);
        Arc::new(Self {
            begin,
            enter,
            state: Mutex::new(State {
                kept: memory.map_or(Kept::Nothing, |memory| Kept::Memory(memory.into())),
                furthest: 0,
                repeated: 0,
            }),
            idle: Idle::new(),
        })
    }

    /// Reads from `start` to `end`, or as far as possible if there is none.
    pub fn read(self: &Arc<Self>, start: u64, end: Option<u64>) -> Result<ReadStream> {
        let entry = (self.enter)(start);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let is_kept = match &state.kept {
            Kept::Memory(memory) => {
                let mut cursor = io::Cursor::new(memory.clone());
                cursor.set_position(start);
                let len = end.map_or(u64::MAX, |end| end.saturating_sub(start));
                return Ok(Box::new(cursor.take(len)));
            }
            // What comes before another beginning is never necessary.
            Kept::File(..) => entry == 0,
            Kept::Nothing | Kept::Impossible => false,
        };
        let mut reached = None;
        if !is_kept {
            let is_near =
                |idle: &Reached| idle.position >= entry || start - idle.position <= SKIPPED;
            reached = self
                .idle
                .take(|idle| idle.position <= start && is_near(idle));
            if reached.is_none() {
                state.repeated += start.min(state.furthest).saturating_sub(entry);
            }
            state.furthest = state.furthest.max(end.unwrap_or(u64::MAX));
        }
        if entry == 0 && state.repeated > REPEATED && matches!(state.kept, Kept::Nothing) {
            state.kept = match TemporaryFile::new() {
                Ok(file) => Kept::File(file, Some(self.start(0)?)),
                Err(error) => {
                    log::warn!("no temporary file: {error}");
                    Kept::Impossible
                }
            };
        }
        let is_kept = entry == 0 && matches!(state.kept, Kept::File(..));
        drop(state);
        if !is_kept && reached.is_none() {
            reached = Some(self.start(entry)?);
        }
        Ok(Box::new(Part {
            solid: self.clone(),
            reached: reached.filter(|_| !is_kept),
            position: start,
            end,
        }))
    }

    fn start(&self, position: u64) -> Result<Reached> {
        Ok(Reached {
            unpacker: (self.begin)(position)?,
            position,
        })
    }

    /// Reads from the temporary file, after filling it as far as necessary. Returns
    /// `None` if there is no such file anymore.
    fn read_kept(&self, position: u64, data: &mut [u8]) -> io::Result<Option<usize>> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Kept::File(file, unpacker) = &mut state.kept else {
            return Ok(None);
        };
        let reached = match unpacker.take() {
            Some(reached) => reached,
            None => return Err(io::Error::other("the data could not be unpacked")),
        };
        match fill(file, reached, position + 1) {
            Ok(reached) => {
                let there = reached.position.saturating_sub(position);
                *unpacker = Some(reached);
                let len = data.len().min(there.try_into().unwrap_or(usize::MAX));
                file.read_at(&mut data[..len], position).map(Some)
            }
            Err(Failure::Unpacking(error)) => {
                // The next one starts again, and gets the same error if it is no accident.
                state.kept = Kept::Nothing;
                Err(error)
            }
            Err(Failure::Writing(error)) => {
                log::warn!("cannot keep unpacked data: {error}");
                state.kept = Kept::Impossible;
                Ok(None)
            }
        }
    }
}

enum Failure {
    Unpacking(io::Error),
    Writing(io::Error),
}

/// Unpacks into the file until there is something at `wanted`, or everything is there.
fn fill(file: &mut TemporaryFile, mut reached: Reached, wanted: u64) -> Result<Reached, Failure> {
    if reached.position >= wanted {
        return Ok(reached);
    }
    let end = file.seek(SeekFrom::Start(reached.position));
    end.map_err(Failure::Writing)?;
    let mut buffer = vec![0; 256 << 10];
    while reached.position < wanted {
        let count = reached.unpacker.read(&mut buffer);
        let count = count.map_err(Failure::Unpacking)?;
        if count == 0 {
            break;
        }
        let written = file.write_all(&buffer[..count]);
        written.map_err(Failure::Writing)?;
        reached.position += count as u64;
    }
    Ok(reached)
}

/// Some bytes in the middle.
struct Part {
    solid: Arc<Solid>,
    /// `None` if the data is kept, or nothing was read yet.
    reached: Option<Reached>,
    position: u64,
    end: Option<u64>,
}

impl Part {
    /// Goes through what comes before.
    fn skip(&mut self) -> io::Result<()> {
        if let Some(reached) = &mut self.reached {
            let skipped = self.position - reached.position;
            let mut before = reached.unpacker.by_ref().take(skipped);
            reached.position += io::copy(&mut before, &mut io::sink())?;
        }
        Ok(())
    }

    /// If something before could not be unpacked, there may be a way around it.
    fn start_again(&mut self, error: io::Error) -> io::Result<()> {
        let entry = (self.solid.enter)(self.position);
        if entry == 0 {
            return Err(unpacking_failed(error));
        }
        self.reached = Some(self.solid.start(entry)?);
        Ok(())
    }
}

impl Read for Part {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let end = self.end.unwrap_or(u64::MAX);
        let left = end.saturating_sub(self.position);
        let len = data.len().min(left.try_into().unwrap_or(usize::MAX));
        if len == 0 {
            return Ok(0);
        }
        let mut count = None;
        if self.reached.is_none() {
            count = match self.solid.read_kept(self.position, &mut data[..len]) {
                Ok(count) => count,
                Err(error) => self.start_again(error).map(|()| None)?,
            };
            if count.is_none() && self.reached.is_none() {
                self.reached = Some(self.solid.start((self.solid.enter)(self.position))?);
            }
        }
        if let Err(error) = self.skip() {
            self.start_again(error)?;
            self.skip().map_err(unpacking_failed)?;
        }
        if let Some(reached) = &mut self.reached
            && reached.position == self.position
        {
            let read = reached.unpacker.read(&mut data[..len]);
            let read = read.map_err(unpacking_failed)?;
            reached.position += read as u64;
            count = Some(read);
        }
        match count {
            None | Some(0) if self.end.is_some() => {
                Err(VfsError::new(ErrorKind::Damaged, "the end of the data is missing").into())
            }
            count => {
                let count = count.unwrap_or_default();
                self.position += count as u64;
                Ok(count)
            }
        }
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        // The next file usually comes right after this one.
        if let Some(reached) = self.reached.take()
            && Some(self.position) == self.end
        {
            self.solid.idle.put(reached);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    #[derive(Default)]
    struct Count {
        started: AtomicUsize,
        bytes: AtomicU64,
    }

    /// Makes up data, and counts what it takes.
    struct Fake(Arc<Count>, u64, u64);

    fn byte(position: u64) -> u8 {
        (position.wrapping_mul(0x9E37_79B9) >> 13) as u8
    }

    impl Read for Fake {
        fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
            let count = data.len().min((self.2 - self.1) as usize);
            for (i, place) in data[..count].iter_mut().enumerate() {
                *place = byte(self.1 + i as u64);
            }
            self.1 += count as u64;
            self.0.bytes.fetch_add(count as u64, Ordering::Relaxed);
            Ok(count)
        }
    }

    fn solid(size: u64) -> (Arc<Solid>, Arc<Count>) {
        let count = Arc::new(Count::default());
        let ours = count.clone();
        let begin = move || {
            ours.started.fetch_add(1, Ordering::Relaxed);
            Ok(Box::new(Fake(ours.clone(), 0, size)) as Unpacker)
        };
        (Solid::new(begin, None), count)
    }

    fn check(solid: &Arc<Solid>, start: u64, end: u64) {
        let mut found = Vec::new();
        let mut stream = solid.read(start, Some(end)).unwrap();
        stream.read_to_end(&mut found).unwrap();
        assert_eq!(found.len() as u64, end - start);
        let is_right = found.iter().enumerate();
        let is_right = is_right
            .step_by(97)
            .all(|(i, found)| *found == byte(start + i as u64));
        assert!(is_right, "{start}..{end}");
    }

    const MB: u64 = 1 << 20;

    #[test]
    fn files_in_order_are_unpacked_once() {
        let (solid, count) = solid(50 * MB);
        for i in 0..50 {
            check(&solid, i * MB + 7, (i + 1) * MB);
        }
        assert_eq!(count.started.load(Ordering::Relaxed), 1);
        assert_eq!(count.bytes.load(Ordering::Relaxed), 50 * MB);
    }

    #[test]
    fn going_back_does_not_unpack_everything_again_and_again() {
        let (solid, count) = solid(80 * MB);
        for i in (0..80).rev() {
            check(&solid, i * MB, i * MB + 1000);
        }
        let bytes = count.bytes.load(Ordering::Relaxed);
        assert!(bytes < 80 * MB * 4, "{} MB", bytes / MB);
        // Two at the same time.
        std::thread::scope(|scope| {
            for start in [0, 40] {
                let solid = &solid;
                scope.spawn(move || check(solid, start * MB, (start + 40) * MB));
            }
        });
        assert!(count.started.load(Ordering::Relaxed) <= 4);
    }

    #[test]
    fn small_data_stays_in_memory() {
        let (_, count) = solid(0);
        let size = MB;
        let mut first = FirstPass::new(Box::new(Fake(count.clone(), 0, size)));
        io::copy(&mut first, &mut io::sink()).unwrap();
        assert_eq!(first.position, size);
        let begin = || panic!("everything is there");
        let solid = Solid::new(begin, Some(first));
        for start in [900_000, 5, 900_000] {
            check(&solid, start, size);
        }
        let mut first = FirstPass::new(Box::new(Fake(count, 0, 40 * MB)));
        io::copy(&mut first, &mut io::sink()).unwrap();
        assert!(first.memory.is_none(), "too large");
    }

    #[test]
    fn missing_data_is_an_error() {
        let (solid, _) = solid(1000);
        let mut stream = solid.read(500, Some(1500)).unwrap();
        let mut found = Vec::new();
        let error = stream.read_to_end(&mut found).unwrap_err();
        assert_eq!(VfsError::from(error).kind, ErrorKind::Damaged);
        assert_eq!(found.len(), 500);
        let mut stream = solid.read(2000, Some(2001)).unwrap();
        assert!(stream.read(&mut [0]).is_err());
        let mut stream = solid.read(990, None).unwrap();
        assert_eq!(stream.read_to_end(&mut found).unwrap(), 10);
    }
}
