//! Data that can only be unpacked from the beginning.
//!
//! As long as it is read in one direction, nothing is kept. If somebody goes back again
//! and again, what was unpacked goes into a temporary file, so that no part has to be
//! unpacked for a third time. That file goes away if others need the room, and there is
//! none if it does not fit. Data with places to begin at in the middle do not need it.

use crate::{
    error::unpacking_failed,
    idle::Idle,
    skip::{self, PATIENCE},
};
use ferro_plugin::{
    temporary::{self, Spare, TemporaryFile},
    vfs::{ErrorKind, ReadStream, Result, VfsError},
};
use std::{
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
    sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError, Weak},
    time::Instant,
};

/// Data up to this size stays in memory.
const IN_MEMORY: usize = 32 << 20;
/// Bytes that may be unpacked again before a temporary file is worth it.
const REPEATED: u64 = 64 << 20;

/// Data to go through for nothing rather than beginning at a better place.
const SKIPPED: u64 = 4 << 20;
/// Data to put into the file between two looks at the clock.
const STEP: usize = 256 << 10;

pub type Unpacker = Box<dyn Read + Send>;
type Begin = dyn Fn(u64) -> Result<Unpacker> + Send + Sync;
type Enter = dyn Fn(u64) -> u64 + Send + Sync;

pub struct Solid {
    /// Unpacks from such a position on.
    begin: Box<Begin>,
    /// Where to begin in order to get to a position. This may change after an error.
    enter: Box<Enter>,
    /// Whether going back always takes long.
    is_kept: bool,
    state: Mutex<State>,
    idle: Idle<Reached>,
}

/// An unpacker that has come to this position.
struct Reached {
    unpacker: Unpacker,
    position: u64,
    /// Nobody knows what comes after an error.
    has_failed: bool,
}

impl Reached {
    fn note<T>(&mut self, result: io::Result<T>) -> io::Result<T> {
        let is_failure = |error: &io::Error| error.kind() != io::ErrorKind::Interrupted;
        self.has_failed |= result.as_ref().is_err_and(is_failure);
        result
    }
}

struct State {
    kept: Kept,
    /// How far anybody wanted to go, and how much had to be unpacked again.
    furthest: u64,
    repeated: u64,
    /// How much there is at least. All of that has to fit into a file.
    known: u64,
    /// When somebody used the file for the last time.
    last_use: Instant,
}

enum Kept {
    Nothing,
    /// All of it.
    Memory(Arc<[u8]>),
    /// The beginning, up to where the unpacker is.
    File(TemporaryFile, Option<Reached>),
}

/// What comes from the file.
enum FromFile {
    Data(usize),
    /// There is no file, or not anymore. In that case this has come as far as the file.
    Nothing(Option<Reached>),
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
        Self::make(Box::new(move |_| begin()), Box::new(|_| 0), true, first)
    }

    /// For data that have more than one place to begin at. `enter` finds the best one for
    /// a position, and `begin` starts there.
    pub fn with_entries(
        begin: impl Fn(u64) -> Result<Unpacker> + Send + Sync + 'static,
        enter: impl Fn(u64) -> u64 + Send + Sync + 'static,
    ) -> Arc<Self> {
        Self::make(Box::new(begin), Box::new(enter), true, None)
    }

    /// Like [`Solid::with_entries`], but there are so many of them that nothing has to be
    /// kept.
    pub fn with_places(
        begin: impl Fn(u64) -> Result<Unpacker> + Send + Sync + 'static,
        enter: impl Fn(u64) -> u64 + Send + Sync + 'static,
        first: Option<FirstPass>,
    ) -> Arc<Self> {
        Self::make(Box::new(begin), Box::new(enter), false, first)
    }

    fn make(
        begin: Box<Begin>,
        enter: Box<Enter>,
        is_kept: bool,
        first: Option<FirstPass>,
    ) -> Arc<Self> {
        let memory = first.and_then(|first| first.memory);
        Arc::new(Self {
            begin,
            enter,
            is_kept,
            state: Mutex::new(State {
                kept: memory.map_or(Kept::Nothing, |memory| Kept::Memory(memory.into())),
                furthest: 0,
                repeated: 0,
                known: 0,
                last_use: Instant::now(),
            }),
            idle: Idle::new(),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads from `start` to `end`, or as far as possible if there is none.
    pub fn read(self: &Arc<Self>, start: u64, end: Option<u64>) -> Result<ReadStream> {
        let entry = (self.enter)(start);
        let mut state = self.state();
        let is_kept = match &state.kept {
            Kept::Memory(memory) => {
                let mut cursor = io::Cursor::new(memory.clone());
                cursor.set_position(start);
                let len = end.map_or(u64::MAX, |end| end.saturating_sub(start));
                return Ok(Box::new(cursor.take(len)));
            }
            // What comes before another beginning is never necessary.
            Kept::File(..) => entry == 0,
            Kept::Nothing => false,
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
                // It may have the only connection to a server.
                drop(self.idle.take(|_| true));
            }
            state.furthest = state.furthest.max(end.unwrap_or(u64::MAX));
            state.known = state.known.max(end.unwrap_or(start));
        }
        if self.is_kept
            && entry == 0
            && state.repeated > REPEATED
            && matches!(state.kept, Kept::Nothing)
        {
            // Without room, it is tried again after going through as much once more.
            state.repeated = 0;
            let file = TemporaryFile::new();
            let file = file.and_then(|file| file.expect(state.known).map(|()| file));
            match file {
                Ok(file) => {
                    state.kept = Kept::File(file, Some(self.start(0)?));
                    let spare: Weak<dyn Spare> = Arc::downgrade(self) as _;
                    temporary::offer(spare);
                }
                Err(error) => log::warn!("no temporary file: {error}"),
            }
        }
        state.last_use = Instant::now();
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
            has_failed: false,
        })
    }

    /// Reads from the temporary file, after filling it as far as necessary. If that takes
    /// long, this fails with [`io::ErrorKind::Interrupted`], so that others get their turn
    /// and the caller can stop.
    fn read_kept(&self, position: u64, data: &mut [u8]) -> io::Result<FromFile> {
        let mut state = self.state();
        state.last_use = Instant::now();
        let Kept::File(file, unpacker) = &mut state.kept else {
            return Ok(FromFile::Nothing(None));
        };
        let reached = match unpacker.take() {
            Some(reached) => reached,
            None => return Err(io::Error::other("the data could not be unpacked")),
        };
        match fill(file, reached, position + 1) {
            Ok((reached, is_over)) => {
                let come_to = reached.position;
                let there = come_to.saturating_sub(position);
                *unpacker = Some(reached);
                if there == 0 && !is_over {
                    return Err(VfsError::interrupted(come_to, position + 1).into());
                }
                let len = data.len().min(there.try_into().unwrap_or(usize::MAX));
                file.read_at(&mut data[..len], position).map(FromFile::Data)
            }
            Err(Failure::Unpacking(error)) => {
                // The next one starts again, and gets the same error if it is no accident.
                state.kept = Kept::Nothing;
                Err(error)
            }
            Err(Failure::Writing(error, reached)) => {
                log::warn!("cannot keep unpacked data: {error}");
                state.kept = Kept::Nothing;
                state.repeated = 0;
                // So much was not enough.
                state.known = state.known.max(reached.position + STEP as u64);
                Ok(FromFile::Nothing(Some(reached)))
            }
        }
    }
}

impl Spare for Solid {
    fn last_use(&self) -> Option<Instant> {
        let state = match self.state.try_lock() {
            Ok(state) => state,
            Err(TryLockError::Poisoned(state)) => state.into_inner(),
            // Whoever has the lock uses the file.
            Err(TryLockError::WouldBlock) => return None,
        };
        matches!(state.kept, Kept::File(..)).then_some(state.last_use)
    }

    fn give_up(&self) -> bool {
        let Ok(mut state) = self.state.try_lock() else {
            return false;
        };
        let is_there = matches!(state.kept, Kept::File(..));
        if is_there {
            state.kept = Kept::Nothing;
        }
        is_there
    }
}

enum Failure {
    Unpacking(io::Error),
    /// Together with the unpacker, which can still go on.
    Writing(io::Error, Reached),
}

/// Unpacks into the file until there is something at `wanted`, or everything is there, or it
/// takes long. Returns whether everything is there.
fn fill(
    file: &mut TemporaryFile,
    mut reached: Reached,
    wanted: u64,
) -> Result<(Reached, bool), Failure> {
    if reached.position >= wanted {
        return Ok((reached, false));
    }
    if let Err(error) = file.seek(SeekFrom::Start(reached.position)) {
        return Err(Failure::Writing(error, reached));
    }
    let start = Instant::now();
    let mut buffer = vec![0; STEP];
    while reached.position < wanted && start.elapsed() < PATIENCE {
        let count = match reached.unpacker.read(&mut buffer) {
            Ok(0) => return Ok((reached, true)),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(Failure::Unpacking(error)),
        };
        if let Err(error) = file.write_all(&buffer[..count]) {
            buffer.truncate(count);
            reached.unpacker = Box::new(Cursor::new(buffer).chain(reached.unpacker));
            return Err(Failure::Writing(error, reached));
        }
        reached.position += count as u64;
    }
    Ok((reached, false))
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
    /// Goes through what comes before. This fails with [`io::ErrorKind::Interrupted`] if it
    /// takes long.
    fn skip(&mut self) -> io::Result<()> {
        let Some(at) = &mut self.reached else {
            return Ok(());
        };
        let result = skip::go_to(&mut at.unpacker, &mut at.position, self.position);
        at.note(result)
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
        let is_interrupted = |error: &io::Error| error.kind() == io::ErrorKind::Interrupted;
        let mut count = None;
        if self.reached.is_none() {
            match self.solid.read_kept(self.position, &mut data[..len]) {
                Ok(FromFile::Data(read)) => count = Some(read),
                Ok(FromFile::Nothing(reached)) => {
                    self.reached = Some(match reached {
                        Some(reached) => reached,
                        None => self.solid.start((self.solid.enter)(self.position))?,
                    });
                }
                Err(error) if is_interrupted(&error) => return Err(error),
                Err(error) => self.start_again(error)?,
            }
        }
        match self.skip() {
            Err(error) if is_interrupted(&error) => return Err(error),
            Err(error) => {
                self.start_again(error)?;
                self.skip().map_err(unpacking_failed)?;
            }
            Ok(()) => {}
        }
        if let Some(reached) = &mut self.reached
            && reached.position == self.position
        {
            let read = reached.unpacker.read(&mut data[..len]);
            let read = reached.note(read).map_err(unpacking_failed)?;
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
        // The next file usually comes right after this one, and whoever looks at a file goes
        // on from here.
        if let Some(reached) = self.reached.take_if(|reached| !reached.has_failed) {
            self.solid.idle.put(reached);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicU64, AtomicUsize, Ordering},
        time::Duration,
    };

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
    fn looking_at_a_file_goes_on_where_it_was() {
        let (solid, count) = solid(80 * MB);
        for i in 0..50 {
            // The file goes on after that.
            let mut stream = solid.read(70 * MB + i * 1000, Some(80 * MB)).unwrap();
            let mut found = [0; 1000];
            stream.read_exact(&mut found).unwrap();
            assert_eq!(found[7], byte(70 * MB + i * 1000 + 7));
        }
        assert_eq!(count.started.load(Ordering::Relaxed), 1);
        assert!(solid.last_use().is_none(), "nothing is kept in a file");
    }

    #[test]
    fn nobody_goes_on_after_an_error() {
        /// Has a part in the middle that cannot be read once.
        struct Damaged(u64);
        impl Read for Damaged {
            fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
                self.0 += 1;
                match self.0 {
                    3 => Err(io::Error::other("damaged")),
                    _ => Ok(data.len().min(100)),
                }
            }
        }
        let started = Arc::new(AtomicUsize::new(0));
        let ours = started.clone();
        let solid = Solid::new(
            move || {
                ours.fetch_add(1, Ordering::Relaxed);
                Ok(Box::new(Damaged(0)) as Unpacker)
            },
            None,
        );
        for start in [0, 250] {
            for round in 1..3 {
                let mut stream = solid.read(start, Some(MB)).unwrap();
                assert!(stream.read_to_end(&mut Vec::new()).is_err());
                drop(stream);
                let started = started.swap(0, Ordering::Relaxed);
                assert_eq!(started, 1, "from {start}, {round}");
            }
        }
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

    /// Data that take a while.
    struct Slow(Fake);

    impl Read for Slow {
        fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
            std::thread::sleep(Duration::from_millis(10));
            self.0.read(data)
        }
    }

    #[test]
    fn whoever_waits_can_stop() {
        let count = Arc::new(Count::default());
        let ours = count.clone();
        let begin = move || {
            ours.started.fetch_add(1, Ordering::Relaxed);
            Ok(Box::new(Slow(Fake(ours.clone(), 0, 16 * MB))) as Unpacker)
        };
        let solid = Solid::new(begin, None);
        // Without a file, and while it is being filled.
        for is_kept in [false, true] {
            if is_kept {
                solid.state().repeated = REPEATED + 1;
            }
            let mut patient = solid.read(12 * MB, None).unwrap();
            let mut hasty = solid.read(10 * MB, None).unwrap();
            assert_eq!(solid.last_use().is_some(), is_kept);
            for _ in 0..2 {
                let start = Instant::now();
                let error = hasty.read(&mut [0; 9]).unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::Interrupted);
                let (done, all) = VfsError::progress_of(&error).unwrap();
                assert!(0 < done && done < all && all <= 10 * MB + 1);
                assert!(start.elapsed() < Duration::from_secs(5));
            }
            drop(hasty);
            // Nobody has to start again because of that.
            let started = count.started.load(Ordering::Relaxed);
            let mut found = vec![0; 1000];
            patient.read_exact(&mut found).unwrap();
            let expected: Vec<u8> = (0..1000).map(|i| byte(12 * MB + i)).collect();
            assert!(found == expected);
            let most = started + usize::from(!is_kept);
            assert!(count.started.load(Ordering::Relaxed) <= most);
        }
        // Everything up to there is in the file.
        check(&solid, 11 * MB, 12 * MB);
        assert_eq!(count.started.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn others_can_have_the_room() {
        let (solid, count) = solid(80 * MB);
        assert!(solid.last_use().is_none() && !solid.give_up());
        solid.state().repeated = REPEATED + 1;
        let mut found = Vec::new();
        let mut stream = solid.read(10 * MB, Some(12 * MB)).unwrap();
        stream.by_ref().take(MB).read_to_end(&mut found).unwrap();
        assert!(
            solid
                .last_use()
                .is_some_and(|at| at.elapsed().as_secs() < 5)
        );
        assert!(solid.give_up());
        assert!(solid.last_use().is_none() && !solid.give_up());
        // It goes on, but takes longer.
        stream.read_to_end(&mut found).unwrap();
        assert_eq!(found.len() as u64, 2 * MB);
        let mut all = found.iter().enumerate();
        assert!(all.all(|(i, found)| *found == byte(10 * MB + i as u64)));
        assert_eq!(count.started.load(Ordering::Relaxed), 2);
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
