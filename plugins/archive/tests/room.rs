//! What the plugin does when temporary files have little room.

mod common;

use common::{noise, plugin};
use ferro_plugin::{Answer, FileMode, FileRequest, Nobody, Question, User, host::OpenedFile};
use ferro_temporary::{Choice, Room, Store};
use ferro_vfs::*;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

const MB: usize = 1 << 20;

/// The local files, but like on a server: nobody can go back while writing, and other
/// programs cannot read them.
struct Server;

#[rustfmt::skip]
impl Vfs for Server {
    fn label(&self) -> String { "server".into() }
    fn caps(&self) -> Caps { Caps::WRITE | Caps::RENAME }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> { LocalFs.list(dir) }
    fn stat(&self, path: &VPath) -> Result<Entry> { LocalFs.stat(path) }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> { LocalFs.open_read(path, offset) }
    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> { LocalFs.open_write(path, options) }
    fn create_dir(&self, path: &VPath) -> Result<()> { LocalFs.create_dir(path) }
    fn remove_file(&self, path: &VPath) -> Result<()> { LocalFs.remove_file(path) }
    fn remove_dir(&self, path: &VPath) -> Result<()> { LocalFs.remove_dir(path) }
    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> { LocalFs.rename(from, to, overwrite) }
}

/// Decides like the program, and remembers the most that was in use.
#[derive(Default)]
struct Watched {
    store: Store,
    most: AtomicU64,
}

impl Room for Watched {
    fn folder(&self) -> Result<PathBuf> {
        self.store.folder()
    }

    fn take(&self, folder: &Path, bytes: u64) -> Result<()> {
        self.store.take(folder, bytes)?;
        self.most.fetch_max(self.used(), Relaxed);
        Ok(())
    }

    fn check(&self, folder: &Path, bytes: u64) -> Result<()> {
        self.store.check(folder, bytes)
    }

    fn give_back(&self, bytes: u64) {
        self.store.give_back(bytes);
    }
}

impl Watched {
    fn used(&self) -> u64 {
        self.store.state().unwrap().used
    }
}

/// A folder with archives, and another one for temporary files. The plugin exists once for
/// all tests, so there is one test at a time.
struct Place {
    archives: tempfile::TempDir,
    temporary: tempfile::TempDir,
    room: Arc<Watched>,
    _one: MutexGuard<'static, ()>,
}

impl Place {
    fn new() -> Self {
        static ROOM: LazyLock<Arc<Watched>> = LazyLock::new(|| {
            let room = Arc::<Watched>::default();
            ferro_temporary::install(room.clone());
            room
        });
        static ONE: Mutex<()> = Mutex::new(());
        let one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let folder = || tempfile::tempdir().unwrap();
        let place = Self {
            archives: folder(),
            temporary: folder(),
            room: ROOM.clone(),
            _one: one,
        };
        place.allow(None);
        place
    }

    fn allow(&self, limit: Option<usize>) {
        self.room.store.choose(Choice {
            folder: Some(self.temporary.path().to_owned()),
            limit: limit.map(|limit| limit as u64),
        });
        assert_eq!(self.room.used(), 0, "something was not given back");
        self.room.most.store(0, Relaxed);
    }

    fn most(&self) -> usize {
        self.room.most.load(Relaxed) as usize
    }

    fn open(&self, name: &str, kind: &str, mode: FileMode) -> Result<OpenedFile> {
        self.open_as(name, kind, mode, &Nobody)
    }

    fn open_as(
        &self,
        name: &str,
        kind: &str,
        mode: FileMode,
        user: &dyn User,
    ) -> Result<OpenedFile> {
        let path = LocalFs::from_native(self.archives.path()).child(name);
        let mut request = FileRequest::new(path);
        (request.file_type, request.mode) = (kind.into(), mode);
        OpenedFile::open(plugin(), request, Arc::new(Server), user)
    }

    /// Makes an archive with these files. A file without a size says nothing about it.
    fn pack(&self, name: &str, kind: &str, files: &[(&str, &[u8], bool)]) -> Result<()> {
        self.add(&self.open(name, kind, FileMode::Create)?, files)
    }

    fn add(&self, archive: &OpenedFile, files: &[(&str, &[u8], bool)]) -> Result<()> {
        let view = archive.begin(&Arc::default())?.unwrap();
        for (name, data, has_size) in files {
            let options = WriteOptions {
                size: has_size.then_some(data.len() as u64),
                ..WriteOptions::new(WriteMode::CreateNew)
            };
            let mut stream = view.open_write(&VPath::new(name), &options)?;
            for piece in data.chunks(256 << 10) {
                stream.write_all(piece)?;
            }
            stream.finish()?;
        }
        view.sync(&VPath::root())
    }

    fn names(&self) -> Vec<String> {
        let entries = LocalFs.list(&LocalFs::from_native(self.archives.path()));
        entries.unwrap().into_iter().map(|e| e.name).collect()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.room.store.close();
        if !std::thread::panicking() {
            assert_eq!(self.temporary.path().read_dir().unwrap().count(), 0);
        }
    }
}

fn read(archive: &OpenedFile, name: &str, offset: u64) -> Vec<u8> {
    let mut data = Vec::new();
    let mut stream = archive.open_read(&VPath::new(name), offset).unwrap();
    stream.read_to_end(&mut data).unwrap();
    data
}

/// The limit has to be what the message is about.
fn assert_full<T>(result: Result<T>, limit: usize) {
    let error = result.err().expect("there should be no room");
    assert_eq!(error.kind, ErrorKind::NoSpace, "{error:?}");
    let shortage = error.shortage.expect("nobody knows which place is full");
    assert!(shortage.is_temporary);
    assert_eq!(shortage.limit, Some(limit as u64));
}

#[test]
fn contents_that_do_not_fit_are_unpacked_again() {
    let place = Place::new();
    // Less would stay in memory.
    let data: Vec<u8> = noise(MB).repeat(40);
    let files = [("a", &*data, true), ("b", b"b", true)];
    place.pack("new", "tar.gz", &files).unwrap();
    assert_eq!(place.most(), 0, "this needs no temporary file");
    let look = || {
        let archive = place.open("new", "", FileMode::Open).unwrap();
        // The beginning is unpacked again and again, unless somebody keeps it.
        for part in [39, 38, 37, 36, 1, 20] {
            assert!(read(&archive, "a", part * MB as u64) == data[part as usize * MB..]);
        }
        assert_eq!(read(&archive, "b", 0), b"b");
    };
    look();
    assert!(place.most() >= 40 * MB, "{}", place.most());
    // Nobody begins with what cannot fit.
    place.allow(Some(30 * MB));
    look();
    assert_eq!(place.most(), 0);

    // It does not fit after all, because something else needs room.
    place.allow(None);
    let archive = place.open("new", "", FileMode::Open).unwrap();
    let start = |part: usize| {
        let stream = archive.open_read(&VPath::new("a"), (part * MB) as u64);
        let mut start = vec![0; 1000];
        let mut stream = stream.unwrap();
        stream.read_exact(&mut start).unwrap();
        assert!(start == data[part * MB..][..1000]);
        stream
    };
    for part in [39, 32, 30, 5] {
        start(part);
    }
    assert!(
        (5 * MB..20 * MB).contains(&place.most()),
        "{}",
        place.most()
    );
    let choice = Choice {
        folder: Some(place.temporary.path().to_owned()),
        limit: Some(20 * MB as u64),
    };
    place.room.store.choose(choice);
    let mut stream = start(6);
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).unwrap();
    assert!(rest == data[6 * MB + 1000..]);
    assert!(place.most() <= 20 * MB);
    assert_eq!(place.room.used(), 0, "nobody needs half of it");
}

#[test]
fn files_without_a_size_need_room_in_a_tar() {
    let place = Place::new();
    let data = noise(6 * MB);
    let files = [("a", &*data, false), ("b", &*data, false)];
    // There is only one of them at a time.
    place.allow(Some(7 * MB));
    place.pack("good", "tar", &files).unwrap();
    assert!(place.most() >= 6 * MB);
    let archive = place.open("good", "", FileMode::Open).unwrap();
    assert!(read(&archive, "b", 0) == data);
    drop(archive);
    place.allow(Some(5 * MB));
    assert_full(place.pack("bad", "tar", &files), 5 * MB);
    assert_eq!(place.names(), ["good"]);
}

#[test]
fn a_7z_for_a_server_needs_room() {
    let place = Place::new();
    let data = noise(4 * MB);
    let files = [("a", &*data, true)];
    place.pack("good", "7z", &files).unwrap();
    assert!(place.most() >= 4 * MB);
    place.allow(Some(3 * MB));
    assert_full(place.pack("bad", "7z", &files), 3 * MB);
    assert_eq!(place.names(), ["good"]);
}

#[test]
fn new_files_for_a_zip_on_a_server_need_room() {
    let place = Place::new();
    let data = noise(4 * MB);
    place.pack("new", "zip", &[("old", b"old", true)]).unwrap();
    assert_eq!(place.most(), 0, "a new one needs no temporary file");
    let change = || {
        let archive = place.open("new", "", FileMode::Open)?;
        place.add(&archive, &[("a", &*data, true)])
    };
    place.allow(Some(3 * MB));
    assert_full(change(), 3 * MB);
    let archive = place.open("new", "", FileMode::Open).unwrap();
    assert_eq!(archive.list(&VPath::root()).unwrap().len(), 1);
    drop(archive);
    place.allow(Some(5 * MB));
    change().unwrap();
    assert!(place.most() >= 4 * MB);
    let archive = place.open("new", "", FileMode::Open).unwrap();
    assert!(read(&archive, "a", 0) == data);
    assert_eq!(place.names(), ["new"]);
}

/// Is asked before something is copied.
#[derive(Default)]
struct Careful {
    agrees: bool,
    asked: Mutex<Vec<u64>>,
}

impl User for Careful {
    fn ask(&self, _: &Question) -> Result<Answer> {
        unreachable!("this is not about a password")
    }

    fn may_copy(&self, bytes: u64) -> Result<()> {
        self.asked.lock().unwrap().push(bytes);
        match self.agrees {
            true => Ok(()),
            false => Err(ErrorKind::Cancelled.into()),
        }
    }
}

#[test]
#[ignore = "needs programs"]
fn other_programs_need_a_copy_of_the_archive() {
    let place = Place::new();
    let data = noise(4 * MB);
    let folder = place.archives.path();
    std::fs::write(folder.join("a"), &data).unwrap();
    // The plugin leaves this type to 7-Zip.
    let status = std::process::Command::new("sh")
        .args(["-c", "7z a -mx=0 a.wim a > /dev/null"])
        .current_dir(folder)
        .stderr(std::process::Stdio::null())
        .status();
    assert!(status.unwrap().success());
    let size = std::fs::metadata(folder.join("a.wim")).unwrap().len() as usize;
    for agrees in [false, true] {
        let user = Careful {
            agrees,
            ..Careful::default()
        };
        let archive = place.open_as("a.wim", "", FileMode::Open, &user);
        assert_eq!(archive.is_ok(), agrees);
        assert_eq!(place.most() >= size, agrees);
        assert_eq!(*user.asked.lock().unwrap(), [size as u64]);
    }
    place.allow(Some(5 * MB));
    let archive = place.open("a.wim", "", FileMode::Open).unwrap();
    assert!(read(&archive, "a", 0) == data);
    assert!(place.most() >= size);
    drop(archive);
    place.allow(Some(3 * MB));
    assert_full(place.open("a.wim", "", FileMode::Open), 3 * MB);
}
