//! Opens files as file systems, with the example plugin as a real shared library.

use ferro_plugin::{Answer, FileMode, FileRequest, Nobody, Question, User, host::OpenedFile, keys};
use ferro_vfs::*;
use std::{
    io::{Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

mod common;
use common::plugin;

struct Place {
    _folder: tempfile::TempDir,
    folder: VPath,
}

fn place() -> Place {
    let folder = tempfile::tempdir().unwrap();
    Place {
        folder: LocalFs::from_native(folder.path()),
        _folder: folder,
    }
}

impl Place {
    fn file(&self) -> VPath {
        self.folder.child("文件.mem")
    }

    /// What there is to know about the file, except for when it was last read.
    fn look(&self) -> Entry {
        Entry {
            accessed: None,
            ..LocalFs.stat(&self.file()).unwrap()
        }
    }

    fn names(&self) -> Vec<String> {
        let entries = LocalFs.list(&self.folder).unwrap();
        entries.into_iter().map(|entry| entry.name).collect()
    }
}

fn request(path: VPath, mode: FileMode) -> FileRequest {
    FileRequest {
        mode,
        ..FileRequest::new(path)
    }
}

fn open_in(around: Arc<dyn Vfs>, request: FileRequest) -> Result<OpenedFile> {
    OpenedFile::open(plugin(), request, around, &Nobody)
}

fn open(path: VPath, mode: FileMode) -> Result<OpenedFile> {
    open_in(Arc::new(LocalFs), request(path, mode))
}

fn write(fs: &dyn Vfs, path: &str, data: &[u8]) -> Result<()> {
    let options = WriteOptions::new(WriteMode::Overwrite);
    let mut stream = fs.open_write(&VPath::new(path), &options)?;
    stream.write_all(data)?;
    stream.finish()
}

fn read(fs: &dyn Vfs, path: &str) -> Vec<u8> {
    let mut data = Vec::new();
    let mut stream = fs.open_read(&VPath::new(path), 0).unwrap();
    stream.read_to_end(&mut data).unwrap();
    data
}

fn kind<T>(result: Result<T>) -> ErrorKind {
    result.err().expect("the operation should have failed").kind
}

#[test]
fn the_plugin_says_which_files_it_knows() {
    let plugin = plugin();
    let files = &plugin.manifest.files;
    assert_eq!(files.len(), 1);
    assert!(files[0].can_create && files[0].ending_of("a.MEM").is_some());
}

#[test]
fn contents_of_a_file_are_an_ordinary_file_system() {
    let place = place();
    let fs = open(place.file(), FileMode::Create).unwrap();
    assert_eq!(place.names(), [""; 0], "the first change makes the file");
    conformance::check(&fs, &VPath::root());
    assert_eq!(place.names(), ["文件.mem"]);
    write(&fs, "/a", b"hello").unwrap();

    let again = open(place.file(), FileMode::Open).unwrap();
    assert_eq!(read(&again, "/a"), b"hello");
    let label = LocalFs.native_path(&place.file()).unwrap();
    assert_eq!(again.label(), label.display().to_string());
    let (around, path) = again.origin().unwrap();
    assert!(around.caps().has(Caps::LOCAL) && path == place.file());
}

#[test]
fn files_can_be_anywhere_even_inside_each_other() {
    let place = place();
    let outer = open(place.file(), FileMode::Create).unwrap();
    let inner = || request(VPath::new("/inner.mem"), FileMode::Create);
    let outer: Arc<dyn Vfs> = Arc::new(outer);
    let fs = open_in(outer.clone(), inner()).unwrap();
    write(&fs, "/a", b"deep").unwrap();
    assert!(fs.label().ends_with("文件.mem/inner.mem"), "{}", fs.label());

    let outer: Arc<dyn Vfs> = Arc::new(open(place.file(), FileMode::Open).unwrap());
    let request = request(VPath::new("/inner.mem"), FileMode::Open);
    assert_eq!(read(&open_in(outer, request).unwrap(), "/a"), b"deep");
}

#[test]
fn changes_can_take_effect_together() {
    let place = place();
    let fs = open(place.file(), FileMode::Create).unwrap();
    write(&fs, "/old", b"old").unwrap();
    let before = place.look();

    let changes = fs.begin(&Arc::default()).unwrap().unwrap();
    write(&*changes, "/new", b"new").unwrap();
    changes.remove_file(&VPath::new("/old")).unwrap();
    // Nobody else can begin meanwhile, but whoever waits can give up.
    let stop = Arc::<AtomicBool>::default();
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| fs.begin(&stop));
        std::thread::sleep(Duration::from_millis(150));
        assert!(!waiting.is_finished());
        stop.store(true, Ordering::Relaxed);
        assert_eq!(kind(waiting.join().unwrap()), ErrorKind::Cancelled);
    });
    assert_eq!(fs.list(&VPath::root()).unwrap()[0].name, "old");
    assert_eq!(place.look(), before);
    changes.sync(&VPath::root()).unwrap();
    assert_eq!(fs.list(&VPath::root()).unwrap()[0].name, "new");
    drop(changes);

    // Whoever gives up leaves no trace.
    let changes = fs.begin(&Arc::default()).unwrap().unwrap();
    changes.remove_file(&VPath::new("/new")).unwrap();
    drop(changes);
    assert_eq!(read(&fs, "/new"), b"new");
    assert_eq!(place.names(), ["文件.mem"]);
}

#[test]
fn single_changes_wait_for_others() {
    let place = place();
    let fs = Arc::new(open(place.file(), FileMode::Create).unwrap());
    let changes = fs.begin(&Arc::default()).unwrap().unwrap();
    write(&*changes, "/a", b"a").unwrap();
    let other = fs.clone();
    let waiting = std::thread::spawn(move || write(&*other, "/b", b"b"));
    std::thread::sleep(Duration::from_millis(100));
    changes.sync(&VPath::root()).unwrap();
    drop(changes);
    waiting.join().unwrap().unwrap();
    assert_eq!(
        (read(&*fs, "/a"), read(&*fs, "/b")),
        (b"a".into(), b"b".into())
    );
}

/// The local file system, on a drive that is full after some bytes.
struct Full(AtomicU64);

struct FullStream<'a>(Box<dyn WriteStream + 'a>, u64);

impl Write for FullStream<'_> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let len = data.len().min(self.1 as usize);
        self.1 -= len as u64;
        if len == 0 && !data.is_empty() {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        self.0.write(&data[..len])
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl WriteStream for FullStream<'_> {
    fn finish(self: Box<Self>) -> Result<()> {
        self.0.finish()
    }
}

impl Vfs for Full {
    fn label(&self) -> String {
        String::new()
    }
    fn caps(&self) -> Caps {
        LocalFs.caps()
    }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        LocalFs.list(dir)
    }
    fn stat(&self, path: &VPath) -> Result<Entry> {
        LocalFs.stat(path)
    }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        LocalFs.open_read(path, offset)
    }
    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        let stream = LocalFs.open_write(path, options)?;
        Ok(Box::new(FullStream(stream, self.0.load(Ordering::Relaxed))))
    }
    fn create_dir(&self, path: &VPath) -> Result<()> {
        LocalFs.create_dir(path)
    }
    fn remove_file(&self, path: &VPath) -> Result<()> {
        LocalFs.remove_file(path)
    }
    fn remove_dir(&self, path: &VPath) -> Result<()> {
        LocalFs.remove_dir(path)
    }
    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        LocalFs.rename(from, to, overwrite)
    }
}

#[test]
fn a_failed_change_leaves_the_file_as_it_was() {
    let place = place();
    let drive = Arc::new(Full(AtomicU64::new(10_000)));
    let fs = open_in(drive.clone(), request(place.file(), FileMode::Create)).unwrap();
    write(&fs, "/small", b"fits").unwrap();
    let error = kind(write(&fs, "/large", &[7; 10_000]));
    assert_eq!(error, ErrorKind::NoSpace);
    assert_eq!(place.names(), ["文件.mem"], "nothing half-written stays");
    assert_eq!(read(&fs, "/small"), b"fits");
    assert_eq!(kind(fs.stat(&VPath::new("/large"))), ErrorKind::NotFound);

    // The same change works as soon as there is room.
    drive.0.store(1_000_000, Ordering::Relaxed);
    write(&fs, "/large", &[7; 10_000]).unwrap();
    assert_eq!(read(&fs, "/large"), [7; 10_000]);
}

#[test]
fn files_that_exist_are_replaced_only_on_purpose() {
    let place = place();
    write(&LocalFs, place.file().as_str(), b"precious").unwrap();
    let fs = open(place.file(), FileMode::Create).unwrap();
    let error = kind(fs.create_dir(&VPath::new("/a")));
    assert_eq!(error, ErrorKind::AlreadyExists);
    assert_eq!(read(&LocalFs, place.file().as_str()), b"precious");
    let fs = open(place.file(), FileMode::Replace).unwrap();
    fs.create_dir(&VPath::new("/a")).unwrap();
    let fs = open(place.file(), FileMode::Open).unwrap();
    assert_eq!(fs.list(&VPath::root()).unwrap().len(), 1);
}

#[test]
fn other_contents_are_refused() {
    let place = place();
    assert_eq!(
        kind(open(place.file(), FileMode::Open)),
        ErrorKind::NotFound
    );
    write(&LocalFs, place.file().as_str(), b"hello").unwrap();
    let error = kind(open(place.file(), FileMode::Open));
    assert_eq!(error, ErrorKind::Unsupported, "another plugin may know it");
    write(&LocalFs, place.file().as_str(), b"ferro memory\n{\"it").unwrap();
    let error = kind(open(place.file(), FileMode::Open));
    assert_eq!(error, ErrorKind::Damaged);
    let error = kind(open(place.folder.clone(), FileMode::Open));
    assert_eq!(error, ErrorKind::IsADirectory);
}

#[test]
fn new_files_in_an_archive_change_it_only_once() {
    let place = place();
    let outer: Arc<dyn Vfs> = Arc::new(open(place.file(), FileMode::Create).unwrap());
    write(&*outer, "/old", b"old").unwrap();
    let before = place.look();
    let begin = |name| {
        let mut new = NewFile::create(outer.clone(), VPath::new(name), None).unwrap();
        new.write_all(b"data").unwrap();
        new
    };
    // Nothing happens before the end, so nothing has to be cleaned up either.
    drop(begin("/given up"));
    let refused = begin("/old").finish(false);
    assert_eq!(kind(refused), ErrorKind::AlreadyExists);
    assert_eq!(place.look(), before);
    begin("/old").finish(true).unwrap();
    begin("/new").finish(false).unwrap();
    assert_eq!(read(&*outer, "/old"), b"data");
    assert_eq!(outer.list(&VPath::root()).unwrap().len(), 2);
}

#[test]
fn changes_by_others_are_noticed() {
    let place = place();
    let fs = open(place.file(), FileMode::Create).unwrap();
    write(&fs, "/a", b"a").unwrap();
    let other = open(place.file(), FileMode::Open).unwrap();
    write(&other, "/bigger", b"b").unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(fs.list(&VPath::root()).unwrap().len(), 2);
    // Every view for changes begins with what is there now.
    let changes = fs.begin(&Arc::default()).unwrap().unwrap();
    assert_eq!(read(&*changes, "/bigger"), b"b");
    LocalFs.remove_file(&place.file()).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(kind(fs.list(&VPath::root())), ErrorKind::NotFound);
}

/// Knows a password.
struct Someone(&'static str, Mutex<Vec<Question>>);

impl User for Someone {
    fn ask(&self, question: &Question) -> Result<Answer> {
        self.1.lock().unwrap().push(question.clone());
        let values = [(keys::PASSWORD.to_owned(), self.0.to_owned())];
        Ok(Answer {
            values: values.into(),
        })
    }
}

#[test]
fn a_password_is_asked_for_once() {
    let place = place();
    let mut create = request(place.file(), FileMode::Create);
    create
        .values
        .insert(keys::PASSWORD.into(), "geheim 密碼".into());
    let fs = open_in(Arc::new(LocalFs), create).unwrap();
    write(&fs, "/a", b"a").unwrap();

    let open = |user: &dyn User| {
        let request = request(place.file(), FileMode::Open);
        OpenedFile::open(plugin(), request, Arc::new(LocalFs), user)
    };
    assert_eq!(kind(open(&Nobody)), ErrorKind::Cancelled);
    let wrong = Someone("wrong", Mutex::default());
    assert_eq!(kind(open(&wrong)), ErrorKind::AuthFailed);
    let right = Someone("geheim 密碼", Mutex::default());
    let fs = open(&right).unwrap();
    // This opens the file again and again.
    write(&fs, "/b", b"b").unwrap();
    write(&fs, "/c", b"c").unwrap();
    assert_eq!(right.1.lock().unwrap().len(), 1);
    assert_eq!(fs.values()[keys::PASSWORD], "geheim 密碼");
}
