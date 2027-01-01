//! Reading a file of a server for hours.
//!
//! Servers close connections that nobody uses for a while, and networks fail for a moment.
//! Whoever watches a film and takes a break must not notice.

use crate::Location;
use ferro_vfs::{Entry, ErrorKind, ReadStream, Result, VfsError};
use std::{
    io::{self, Read},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};

/// How long to wait before each new try. The first one is for connections that the server has
/// closed, the last one for servers that start again.
pub const WAITS: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_secs(5),
    Duration::from_secs(20),
];
/// After that, trouble is forgotten, and it is time to see whether the file is still the same.
const WHILE: Duration = Duration::from_secs(30);

/// A file that can be read from many places for a long time. Nobody can read it any longer when
/// this is dropped.
pub struct Steady(Arc<Source>);

struct Source {
    place: Location,
    /// The file as it has to stay.
    size: u64,
    modified: Option<i64>,
    waits: [Duration; 3],
    last_look: Mutex<Instant>,
    has_changed: AtomicBool,
    is_over: AtomicBool,
}

impl Steady {
    /// `entry` is what the file system says about the file now.
    pub fn new(place: Location, entry: &Entry, waits: [Duration; 3]) -> Self {
        Self(Arc::new(Source {
            place,
            size: entry.size,
            modified: entry.modified,
            waits,
            last_look: Mutex::new(Instant::now()),
            has_changed: AtomicBool::new(false),
            is_over: AtomicBool::new(false),
        }))
    }

    /// Reads from a place on. Works as long as this exists.
    pub fn opener(&self) -> impl Fn(u64) -> Result<ReadStream> + Send + Sync + use<> {
        let source = self.0.clone();
        move |at| {
            let mut reader = Reader::new(source.clone(), at);
            while let Err(error) = reader.connect() {
                reader.wait(error)?;
            }
            Ok(Box::new(reader))
        }
    }

    /// Whether another file is in its place now, so that nobody can read on.
    pub fn has_changed(&self) -> bool {
        self.0.has_changed.load(SeqCst)
    }
}

impl Drop for Steady {
    fn drop(&mut self) {
        self.0.is_over.store(true, SeqCst);
    }
}

impl Source {
    fn check_time(&self) -> Result<()> {
        match self.is_over.load(SeqCst) {
            true => Err(ErrorKind::Cancelled.into()),
            false => Ok(()),
        }
    }

    /// Sees whether this is still the same file.
    fn check_file(&self) -> Result<()> {
        let entry = self.place.fs.stat(&self.place.path)?;
        let has_changed = (entry.size, entry.modified) != (self.size, self.modified);
        self.has_changed.store(has_changed, SeqCst);
        if has_changed {
            return Err(VfsError::other("there is another file now"));
        }
        *self
            .last_look
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Instant::now();
        Ok(())
    }
}

struct Reader {
    source: Arc<Source>,
    at: u64,
    stream: Option<ReadStream>,
    /// How often this had to begin again since the trouble started.
    tries: usize,
    trouble: Instant,
}

impl Reader {
    fn new(source: Arc<Source>, at: u64) -> Self {
        Self {
            source,
            at,
            stream: None,
            tries: 0,
            trouble: Instant::now(),
        }
    }

    fn connect(&mut self) -> Result<&mut ReadStream> {
        let source = &self.source;
        source.check_time()?;
        let last_look = *(source.last_look.lock()).unwrap_or_else(PoisonError::into_inner);
        if self.tries > 0 || source.has_changed.load(SeqCst) || last_look.elapsed() > WHILE {
            source.check_file()?;
        }
        let stream = source.place.fs.open_read(&source.place.path, self.at)?;
        Ok(self.stream.insert(stream))
    }

    fn read_once(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let stream = match &mut self.stream {
            Some(stream) => stream,
            None => self.connect()?,
        };
        match stream.read(data)? {
            0 => Err(io::ErrorKind::UnexpectedEof.into()),
            len => Ok(len),
        }
    }

    /// Waits until it is time for another try, or returns the error if that makes no sense.
    fn wait(&mut self, error: VfsError) -> Result<()> {
        self.stream = None;
        if self.source.has_changed.load(SeqCst) || is_final(error.kind) {
            return Err(error);
        }
        if self.tries == 0 {
            self.trouble = Instant::now();
        }
        let Some(wait) = self.source.waits.get(self.tries) else {
            return Err(error);
        };
        self.tries += 1;
        log::info!("reading {} again: {error}", self.source.place.path);
        let start = Instant::now();
        while let Some(rest) = wait.checked_sub(start.elapsed()).filter(|t| !t.is_zero()) {
            self.source.check_time()?;
            thread::sleep(rest.min(Duration::from_millis(50)));
        }
        Ok(())
    }
}

/// Whether the same will happen again.
fn is_final(kind: ErrorKind) -> bool {
    use ErrorKind::*;
    matches!(
        kind,
        NotFound
            | PermissionDenied
            | IsADirectory
            | Unsupported
            | AuthFailed
            | UntrustedCertificate
            | Cancelled
            | Damaged
    )
}

impl Read for Reader {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let left = self.source.size.saturating_sub(self.at);
        let most = data.len().min(left.try_into().unwrap_or(usize::MAX));
        if most == 0 {
            return Ok(0);
        }
        loop {
            self.source.check_time()?;
            match self.read_once(&mut data[..most]) {
                Ok(len) => {
                    self.at += len as u64;
                    if self.trouble.elapsed() > WHILE {
                        self.tries = 0;
                    }
                    return Ok(len);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => return Err(error),
                Err(error) => self.wait(error.into())?,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::{Caps, LocalFs, VPath, Vfs, WriteOptions, WriteStream};
    use std::{fs, path::PathBuf, sync::atomic::AtomicUsize};
    use tempfile::TempDir;

    /// A server that closes connections after so many bytes.
    #[derive(Default)]
    struct Server {
        breaks: Mutex<Vec<(usize, ErrorKind)>>,
        opened: AtomicUsize,
        looked: AtomicUsize,
    }

    struct Short {
        stream: ReadStream,
        left: usize,
        end: Option<ErrorKind>,
    }

    impl Read for Short {
        fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
            let most = data.len().min(self.left);
            if most == 0 {
                // Some just end, and others say why.
                return match self.end {
                    Some(ErrorKind::Other) | None => Ok(0),
                    Some(kind) => Err(VfsError::from(kind).into()),
                };
            }
            let len = self.stream.read(&mut data[..most])?;
            self.left -= len;
            Ok(len)
        }
    }

    impl Vfs for Server {
        fn label(&self) -> String {
            "server.example".into()
        }
        fn caps(&self) -> Caps {
            Caps::default()
        }
        fn list(&self, _: &VPath) -> Result<Vec<Entry>> {
            unreachable!()
        }
        fn stat(&self, path: &VPath) -> Result<Entry> {
            self.looked.fetch_add(1, SeqCst);
            LocalFs.stat(path)
        }
        fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
            self.opened.fetch_add(1, SeqCst);
            let (left, end) = match self.breaks.lock().unwrap().pop() {
                Some((0, kind)) => return Err(kind.into()),
                Some((left, kind)) => (left, Some(kind)),
                None => (usize::MAX, None),
            };
            let stream = LocalFs.open_read(path, offset)?;
            Ok(Box::new(Short { stream, left, end }))
        }
        fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
            unreachable!()
        }
        fn create_dir(&self, _: &VPath) -> Result<()> {
            unreachable!()
        }
        fn remove_file(&self, _: &VPath) -> Result<()> {
            unreachable!()
        }
        fn remove_dir(&self, _: &VPath) -> Result<()> {
            unreachable!()
        }
        fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
            unreachable!()
        }
    }

    struct Film {
        _folder: TempDir,
        path: PathBuf,
        data: Vec<u8>,
        server: Arc<Server>,
        steady: Steady,
    }

    const SIZE: usize = 300_000;

    /// `breaks` is when the server closes its connections, one after the other.
    fn film(breaks: &[(usize, ErrorKind)]) -> Film {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("film.mkv");
        let data: Vec<u8> = (0..SIZE as u32)
            .map(|n| (n.wrapping_mul(31) >> 3) as u8)
            .collect();
        fs::write(&path, &data).unwrap();
        let server = Arc::new(Server::default());
        *server.breaks.lock().unwrap() = breaks.iter().rev().copied().collect();
        let place = Location::new(server.clone(), LocalFs::from_native(&path));
        let entry = server.stat(&place.path).unwrap();
        server.looked.store(0, SeqCst);
        let steady = Steady::new(place, &entry, [Duration::ZERO; 3]);
        Film {
            _folder: folder,
            path,
            data,
            server,
            steady,
        }
    }

    fn kind_of(result: io::Result<usize>) -> ErrorKind {
        VfsError::from(result.unwrap_err()).kind
    }

    use ErrorKind::{ConnectionFailed, Other, PermissionDenied};

    #[test]
    fn nobody_notices_a_connection_that_broke() {
        let film = film(&[
            (70_001, ConnectionFailed),
            (0, ConnectionFailed),
            (5, Other),
        ]);
        for from in [0, 1234] {
            let mut read = Vec::new();
            let mut stream = film.steady.opener()(from as u64).unwrap();
            stream.read_to_end(&mut read).unwrap();
            assert!(read == film.data[from..], "{} bytes", read.len());
        }
        let count = |number: &AtomicUsize| number.load(SeqCst);
        assert_eq!(count(&film.server.opened), 4 + 1);
        // Once before every new try, and never when nothing happened.
        assert_eq!(count(&film.server.looked), 3);
    }

    #[test]
    fn it_gives_up_after_a_while() {
        let film = film(&[(1000, ConnectionFailed); 9]);
        let mut read = Vec::new();
        let mut stream = film.steady.opener()(0).unwrap();
        let error = stream.read_to_end(&mut read).unwrap_err();
        assert_eq!(VfsError::from(error).kind, ConnectionFailed);
        assert!(read == film.data[..4000], "{} bytes", read.len());
        assert!(!film.steady.has_changed());

        // The same before there is anything.
        *film.server.breaks.lock().unwrap() = vec![(0, ConnectionFailed); 9];
        film.server.opened.store(0, SeqCst);
        assert!(film.steady.opener()(0).is_err());
        assert_eq!(film.server.opened.load(SeqCst), 4);
    }

    #[test]
    fn it_does_not_try_what_cannot_work() {
        let film = film(&[(1000, PermissionDenied), (0, PermissionDenied)]);
        let mut stream = film.steady.opener()(0).unwrap();
        let mut data = [0; 1000];
        stream.read_exact(&mut data).unwrap();
        assert_eq!(kind_of(stream.read(&mut data)), PermissionDenied);
        assert!(film.steady.opener()(0).is_err());
        assert_eq!(film.server.opened.load(SeqCst), 2);
    }

    #[test]
    fn two_films_do_not_become_one() {
        let film = film(&[(1000, ConnectionFailed)]);
        let mut stream = film.steady.opener()(0).unwrap();
        let mut data = [0; 1000];
        stream.read_exact(&mut data).unwrap();
        fs::write(&film.path, vec![1; SIZE + 1]).unwrap();
        assert_eq!(kind_of(stream.read(&mut data)), Other);
        assert!(film.steady.has_changed());
        // Also for whoever comes later.
        assert!(film.steady.opener()(0).is_err());
        assert_eq!(film.server.opened.load(SeqCst), 1);

        // It is also noticed some time later, when the player comes back.
        let film = self::film(&[]);
        fs::write(&film.path, vec![1; SIZE - 1]).unwrap();
        let long_ago = Instant::now().checked_sub(WHILE * 2);
        *film.steady.0.last_look.lock().unwrap() = long_ago.unwrap();
        assert!(film.steady.opener()(0).is_err());
        assert!(film.steady.has_changed());
    }

    #[test]
    fn it_ends_at_once() {
        let mut film = film(&[(1000, ConnectionFailed); 2]);
        Arc::get_mut(&mut film.steady.0).unwrap().waits = [Duration::from_secs(60); 3];
        let opener = film.steady.opener();
        let mut stream = opener(0).unwrap();
        let mut data = [0; 1000];
        stream.read_exact(&mut data).unwrap();
        let start = Instant::now();
        let waiting = thread::spawn(move || kind_of(stream.read(&mut data)));
        thread::sleep(Duration::from_millis(100));
        drop(film.steady);
        assert_eq!(waiting.join().unwrap(), ErrorKind::Cancelled);
        assert!(opener(0).is_err());
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
