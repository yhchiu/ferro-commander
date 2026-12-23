//! Makes archives with the plugin as the program does, and reads them again.

use ferro_plugin::{
    FileMode, FileRequest, Nobody,
    host::{LoadedPlugin, OpenedFile},
    keys,
};
use ferro_vfs::*;
use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const TYPES: [&str; 7] = ["zip", "7z", "tar", "tar.gz", "tar.bz2", "tar.xz", "tar.zst"];
const LEVELS: [&str; 4] = ["store", "fast", "normal", "best"];
const TIME: i64 = 1_234_567_890_000;

fn plugin() -> Arc<LoadedPlugin> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let folder = std::env::current_exe().unwrap();
    let name = format!("{DLL_PREFIX}ferro_plugin_archive{DLL_SUFFIX}");
    // SAFETY: the library was built from this repository.
    unsafe { LoadedPlugin::load(&folder.with_file_name(name)) }.unwrap()
}

/// The local files, but like on a server: nobody can go back while writing.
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

/// The folder with the new archive.
struct Place {
    folder: tempfile::TempDir,
    around: Arc<dyn Vfs>,
}

impl Place {
    fn new() -> Self {
        Self::on(Arc::new(LocalFs))
    }

    fn on(around: Arc<dyn Vfs>) -> Self {
        let folder = tempfile::tempdir().unwrap();
        Self { folder, around }
    }

    fn path(&self) -> PathBuf {
        self.folder.path().join("new")
    }

    fn request(&self, values: &[(&str, &str)]) -> FileRequest {
        let mut request = FileRequest::new(LocalFs::from_native(&self.path()));
        let values = values.iter();
        request.values = values
            .map(|(key, value)| ((*key).into(), (*value).into()))
            .collect();
        request
    }

    fn make(&self, kind: &str, mode: FileMode, values: &[(&str, &str)]) -> OpenedFile {
        let mut request = self.request(values);
        (request.file_type, request.mode) = (kind.into(), mode);
        OpenedFile::open(plugin(), request, self.around.clone(), &Nobody).unwrap()
    }

    fn create(&self, kind: &str, values: &[(&str, &str)]) -> OpenedFile {
        self.make(kind, FileMode::Create, values)
    }

    fn open(&self, values: &[(&str, &str)]) -> Result<OpenedFile> {
        OpenedFile::open(plugin(), self.request(values), self.around.clone(), &Nobody)
    }

    /// Everything that is in the folder now.
    fn names(&self) -> Vec<String> {
        let entries = LocalFs.list(&LocalFs::from_native(self.folder.path()));
        entries.unwrap().into_iter().map(|e| e.name).collect()
    }
}

fn begin(file: &OpenedFile) -> Arc<dyn Vfs> {
    file.begin(&Arc::default()).unwrap().unwrap()
}

fn path(text: &str) -> VPath {
    VPath::new(text)
}

fn meta(mode: u32) -> MetaChange {
    MetaChange {
        modified: Some(TIME),
        mode: Some(mode),
    }
}

/// Writes in pieces like a job.
fn write(fs: &dyn Vfs, to: &str, data: &[u8]) -> Result<()> {
    let options = WriteOptions {
        size: Some(data.len() as u64),
        meta: meta(0o750),
        ..WriteOptions::new(WriteMode::CreateNew)
    };
    let mut stream = fs.open_write(&path(to), &options)?;
    for piece in data.chunks(1 << 20) {
        stream.write_all(piece)?;
    }
    stream.finish()
}

fn read(fs: &dyn Vfs, from: &str) -> Vec<u8> {
    let mut data = Vec::new();
    let mut stream = fs.open_read(&path(from), 0).unwrap();
    stream.read_to_end(&mut data).unwrap();
    data
}

fn why<T>(result: Result<T>) -> ErrorKind {
    result.err().expect("the operation should have failed").kind
}

fn add_sample(fs: &dyn Vfs) {
    for (name, data) in conformance::sample() {
        match data {
            None => fs.create_dir(&path(name)).unwrap(),
            Some(data) => write(fs, name, &data).unwrap(),
        }
    }
}

/// Bytes that cannot be made smaller.
fn noise(len: usize) -> Vec<u8> {
    let mut state = 1u64;
    let next = |_| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 56) as u8
    };
    (0..len).map(next).collect()
}

#[test]
fn every_type_keeps_what_is_put_into_it() {
    std::thread::scope(|scope| {
        for kind in TYPES {
            scope.spawn(move || {
                for (is_near, level) in [(true, "normal"), (false, "fast")] {
                    let around: Arc<dyn Vfs> = if is_near {
                        Arc::new(LocalFs)
                    } else {
                        Arc::new(Server)
                    };
                    let place = Place::on(around);
                    let file = place.create(kind, &[("level", level)]);
                    let changes = begin(&file);
                    add_sample(&*changes);
                    assert_eq!(changes.list(&path("folder")).unwrap().len(), 3);
                    changes.sync(&VPath::root()).unwrap();
                    drop(changes);
                    assert_eq!(place.names(), ["new"], "{kind}");
                    conformance::check_reading(&file, &VPath::root());
                    conformance::check_reading(&place.open(&[]).unwrap(), &VPath::root());
                }
            });
        }
    });
}

#[test]
fn levels_make_a_difference() {
    // Words that come again and again, but never in the same order.
    let words: Vec<_> = noise(4000)
        .chunks(8)
        .map(|word| format!("{word:?}"))
        .collect();
    let order = noise(30_000);
    let words = order.chunks(2).map(|at| {
        let at = usize::from(at[0]) << 8 | usize::from(at[1]);
        words[at % words.len()].as_str()
    });
    let text = words.collect::<Vec<_>>().join(" ");
    for kind in TYPES {
        let sizes = LEVELS.map(|level| {
            let place = Place::new();
            let changes = begin(&place.create(kind, &[("level", level)]));
            write(&*changes, "text", text.as_bytes()).unwrap();
            changes.sync(&VPath::root()).unwrap();
            std::fs::metadata(place.path()).unwrap().len()
        });
        assert!(sizes.is_sorted_by(|a, b| a >= b), "{kind}: {sizes:?}");
        let can_store = kind == "tar" || !kind.starts_with("tar");
        assert_eq!(sizes[0] > text.len() as u64, can_store, "{kind}: {sizes:?}");
    }
}

#[test]
fn times_permissions_and_links_are_kept() {
    for kind in TYPES {
        let place = Place::new();
        let file = place.create(kind, &[]);
        let changes = begin(&file);
        changes.create_dir(&path("folder")).unwrap();
        changes.set_meta(&path("folder"), &meta(0o700)).unwrap();
        write(&*changes, "folder/file", b"text").unwrap();
        changes.create_symlink(&path("up"), "folder/file").unwrap();
        changes.set_meta(&path("up"), &meta(0o777)).unwrap();
        // Longer than a name in the header of a tar archive can be.
        let long = format!("folder/{}", "長".repeat(80));
        write(&*changes, &long, b"long").unwrap();
        changes.create_symlink(&path("long"), &long).unwrap();
        changes.create_dir(&path("last")).unwrap();
        // It is too late for this one.
        assert!(changes.set_meta(&path("folder"), &meta(0o777)).is_err());
        changes.sync(&VPath::root()).unwrap();

        let stat = |name: &str| file.stat(&path(name)).unwrap();
        for (name, mode) in [("folder", 0o700), ("folder/file", 0o750), ("up", 0o777)] {
            let entry = stat(name);
            assert_eq!(entry.modified, Some(TIME), "{kind}: {name}");
            assert_eq!(entry.mode, Some(mode), "{kind}: {name}");
        }
        assert_eq!(stat("up").link_target.as_deref(), Some("folder/file"));
        assert_eq!(stat("last").kind, Kind::Dir);
        assert_eq!(read(&file, "up"), b"text");
        assert_eq!(read(&file, "long"), b"long");
    }
}

#[test]
fn passwords_protect_the_contents_and_maybe_the_names() {
    for (kind, hides_names) in [("zip", false), ("7z", false), ("7z", true)] {
        let place = Place::new();
        let hides = hides_names.to_string();
        let values = [(keys::PASSWORD, "geheim"), ("hide_names", &hides)];
        let file = place.create(kind, &values);
        let changes = begin(&file);
        write(&*changes, "secret.txt", b"nobody shall see this").unwrap();
        write(&*changes, "large", &noise(5_000_000)).unwrap();
        changes.sync(&VPath::root()).unwrap();
        // Whoever made it need not be asked.
        assert_eq!(read(&file, "secret.txt"), b"nobody shall see this");
        assert_eq!(read(&file, "large").len(), 5_000_000);

        let data = std::fs::read(place.path()).unwrap();
        let has = |text: &[u8]| data.windows(text.len()).any(|part| part == text);
        assert!(!has(b"nobody"), "{kind}");
        let without = place.open(&[(keys::PASSWORD, "")]);
        if hides_names {
            assert_eq!(why(without), ErrorKind::Cancelled);
        } else {
            let without = without.unwrap();
            assert_eq!(without.list(&VPath::root()).unwrap().len(), 2);
            let opened = without.open_read(&path("secret.txt"), 0);
            let read = opened.and_then(|mut stream| Ok(stream.read(&mut [0; 4])?));
            assert_eq!(why(read), ErrorKind::AuthFailed);
        }
        assert!(place.open(&[(keys::PASSWORD, "geheim")]).is_ok());
    }
}

#[test]
fn files_that_break_off_leave_nothing_or_no_archive() {
    let whole = noise(6_000_000);
    for (kind, is_repeated) in TYPES
        .iter()
        .flat_map(|kind| [(*kind, false), (*kind, true)])
    {
        let place = Place::new();
        let file = place.create(kind, &[("level", "fast")]);
        let changes = begin(&file);
        write(&*changes, "first", b"first").unwrap();
        let start = |name: &str, data: &[u8]| {
            let options = WriteOptions {
                size: Some(whole.len() as u64),
                ..WriteOptions::new(WriteMode::CreateNew)
            };
            let mut stream = changes.open_write(&path(name), &options).unwrap();
            stream.write_all(data).unwrap();
            // Nobody else can write meanwhile.
            let second = changes.open_write(&path("second"), &options);
            assert_eq!(why(second), ErrorKind::InUse);
        };
        // This one was only in memory.
        start("small", &whole[..1000]);
        write(&*changes, "small", b"small").unwrap();
        // This one is in the archive already.
        start("large", &whole[..5_000_000]);
        if !kind.starts_with("tar") {
            if is_repeated {
                write(&*changes, "large", &whole).unwrap();
            }
            write(&*changes, "last", b"last").unwrap();
            changes.sync(&VPath::root()).unwrap();
            if is_repeated {
                assert!(read(&file, "large") == whole, "{kind}");
            } else {
                assert!(file.stat(&path("large")).is_err(), "{kind}");
                // What was written of it is no longer there.
                let size = std::fs::metadata(place.path()).unwrap().len();
                assert!(size < 10_000, "{kind}: {size}");
            }
            assert_eq!(read(&file, "first"), b"first");
            assert_eq!(read(&file, "small"), b"small");
            assert_eq!(read(&file, "last"), b"last");
        } else {
            assert!(changes.sync(&VPath::root()).is_err(), "{kind}");
            drop(changes);
            assert_eq!(place.names(), [""; 0], "{kind}");
        }
    }
}

#[test]
fn files_may_change_while_they_are_packed() {
    let whole = noise(7_000_000);
    for kind in TYPES {
        // The size that was expected, and how much there is.
        for (expected, there) in [
            (Some(10), 7_000_000),
            (Some(6_000_000), 7_000_000),
            (Some(7_000_000), 10),
            (None, 7_000_000),
            (None, 0),
        ] {
            let place = Place::new();
            let file = place.create(kind, &[("level", "fast")]);
            let changes = begin(&file);
            let options = WriteOptions {
                size: expected,
                ..WriteOptions::new(WriteMode::CreateNew)
            };
            let mut stream = changes.open_write(&path("file"), &options).unwrap();
            for piece in whole[..there].chunks(700_000) {
                stream.write_all(piece).unwrap();
            }
            stream.finish().unwrap();
            write(&*changes, "last", b"last").unwrap();
            changes.sync(&VPath::root()).unwrap();
            let found = read(&file, "file");
            // The size is at the beginning of a tar archive.
            let is_cut = kind.starts_with("tar") && expected == Some(6_000_000);
            let len = if is_cut { 6_000_000 } else { there };
            assert!(
                found == whole[..len],
                "{kind}: {expected:?}, {}",
                found.len()
            );
            assert_eq!(read(&file, "last"), b"last");
        }
    }
}

#[test]
fn nothing_is_left_if_nobody_wants_the_archive() {
    let data = noise(10_000_000);
    for kind in TYPES {
        for around in [Arc::new(LocalFs) as Arc<dyn Vfs>, Arc::new(Server)] {
            let place = Place::on(around);
            let file = place.create(kind, &[("level", "fast")]);
            let stop = Arc::<AtomicBool>::default();
            let changes = file.begin(&stop).unwrap().unwrap();
            write(&*changes, "file", &data).unwrap();
            let is_stopped = kind == "zip" || place.around.caps().has(Caps::LOCAL);
            stop.store(true, Ordering::Relaxed);
            if !is_stopped {
                assert_eq!(why(changes.sync(&path("/"))), ErrorKind::Cancelled);
            }
            drop(changes);
            assert_eq!(place.names(), [""; 0], "{kind}");
        }
    }
}

#[test]
fn files_that_are_there_are_replaced_only_if_wanted() {
    for kind in TYPES {
        let place = Place::new();
        std::fs::write(place.path(), "old").unwrap();
        let changes = begin(&place.create(kind, &[]));
        write(&*changes, "file", b"new").unwrap();
        assert_eq!(why(changes.sync(&VPath::root())), ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(place.path()).unwrap(), b"old");
        drop(changes);

        let file = place.make(kind, FileMode::Replace, &[]);
        let changes = begin(&file);
        write(&*changes, "file", b"new").unwrap();
        assert_eq!(std::fs::read(place.path()).unwrap(), b"old");
        changes.sync(&VPath::root()).unwrap();
        assert_eq!(read(&file, "file"), b"new");
        assert_eq!(place.names(), ["new"]);
    }
}

#[test]
fn archives_can_be_empty_or_full_of_nothing() {
    for kind in TYPES {
        let place = Place::new();
        let file = place.create(kind, &[]);
        begin(&file).sync(&VPath::root()).unwrap();
        assert_eq!(file.list(&VPath::root()).unwrap(), [], "{kind}");

        let place = Place::new();
        let file = place.create(kind, &[]);
        let changes = begin(&file);
        changes.create_dir(&path("folder")).unwrap();
        write(&*changes, "folder/empty", b"").unwrap();
        changes.sync(&VPath::root()).unwrap();
        assert_eq!(file.stat(&path("folder/empty")).unwrap().size, 0);
        assert_eq!(read(&file, "folder/empty"), b"");
    }
}

#[test]
fn everything_is_added_once_and_into_folders() {
    let place = Place::new();
    let changes = begin(&place.create("zip", &[]));
    write(&*changes, "a", b"a").unwrap();
    changes.create_dir(&path("folder")).unwrap();
    assert_eq!(why(write(&*changes, "a", b"b")), ErrorKind::AlreadyExists);
    assert_eq!(
        why(changes.create_dir(&path("folder"))),
        ErrorKind::AlreadyExists
    );
    let missing = why(write(&*changes, "missing/a", b"a"));
    assert_eq!(missing, ErrorKind::NotFound);
    let below = why(write(&*changes, "a/b", b"a"));
    assert_eq!(below, ErrorKind::NotADirectory);
    let gone = why(changes.remove_file(&path("nothing")));
    assert_eq!(gone, ErrorKind::NotFound);
    let reading = why(changes.open_read(&path("a"), 0));
    assert_eq!(reading, ErrorKind::Unsupported);
    changes.sync(&VPath::root()).unwrap();
    assert_eq!(why(write(&*changes, "b", b"b")), ErrorKind::ReadOnly);
}
