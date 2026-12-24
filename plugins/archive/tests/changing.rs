//! Changes zip archives with the plugin as the program does.

mod common;

use common::{RawFile, RawZip, noise, plugin};
use ferro_plugin::{FileMode, FileRequest, Nobody, host::OpenedFile, keys};
use ferro_vfs::*;
use std::{
    io::{self, Cursor, Read, Write},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const TIME: i64 = 1_234_567_890_000;

/// The local files, but nothing can be written anymore after a while. It can also be like
/// a server, where nobody can go back while writing.
struct Flaky {
    is_near: bool,
    left: AtomicUsize,
    /// How many files are being read.
    open: AtomicUsize,
    /// How many of them were open when another file took the place of one.
    in_the_way: AtomicUsize,
}

impl Flaky {
    fn new(is_near: bool, left: usize) -> Arc<Self> {
        Arc::new(Self {
            is_near,
            left: AtomicUsize::new(left),
            open: AtomicUsize::new(0),
            in_the_way: AtomicUsize::new(0),
        })
    }

    fn count(&self) -> Result<()> {
        let left = self.left.load(Ordering::Relaxed).checked_sub(1);
        let left = left.ok_or(ErrorKind::ConnectionFailed)?;
        self.left.store(left, Ordering::Relaxed);
        Ok(())
    }
}

struct FlakyStream(Box<dyn WriteStream>, Arc<Flaky>);

impl Write for FlakyStream {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.1.count()?;
        self.0.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl WriteStream for FlakyStream {
    fn finish(self: Box<Self>) -> Result<()> {
        self.1.count()?;
        self.0.finish()
    }
}

struct Reader(ReadStream, Arc<Flaky>);

impl Read for Reader {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.0.read(data)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.1.open.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The file system with this in it.
struct Around(Arc<Flaky>);

#[rustfmt::skip]
impl Vfs for Around {
    fn label(&self) -> String { "server".into() }
    fn caps(&self) -> Caps { if self.0.is_near { LocalFs.caps() } else { Caps::WRITE | Caps::RENAME } }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> { LocalFs.list(dir) }
    fn stat(&self, path: &VPath) -> Result<Entry> { LocalFs.stat(path) }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let stream = LocalFs.open_read(path, offset)?;
        self.0.open.fetch_add(1, Ordering::Relaxed);
        Ok(Box::new(Reader(stream, self.0.clone())))
    }
    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        self.0.count()?;
        Ok(Box::new(FlakyStream(LocalFs.open_write(path, options)?, self.0.clone())))
    }
    fn create_dir(&self, path: &VPath) -> Result<()> { LocalFs.create_dir(path) }
    fn remove_file(&self, path: &VPath) -> Result<()> { LocalFs.remove_file(path) }
    fn remove_dir(&self, path: &VPath) -> Result<()> { LocalFs.remove_dir(path) }
    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        self.0.count()?;
        let open = self.0.open.load(Ordering::Relaxed);
        self.0.in_the_way.fetch_max(open, Ordering::Relaxed);
        LocalFs.rename(from, to, overwrite)
    }
    fn native_path(&self, path: &VPath) -> Option<PathBuf> {
        LocalFs.native_path(path).filter(|_| self.0.is_near)
    }
}

/// A folder with an archive in it.
struct Place {
    folder: tempfile::TempDir,
    around: Arc<dyn Vfs>,
}

impl Place {
    fn new(data: &[u8]) -> Self {
        Self::on(Arc::new(LocalFs), data)
    }

    fn on(around: Arc<dyn Vfs>, data: &[u8]) -> Self {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.zip"), data).unwrap();
        Self { folder, around }
    }

    fn data(&self) -> Vec<u8> {
        std::fs::read(self.folder.path().join("a.zip")).unwrap()
    }

    /// The archive as somebody else sees it.
    fn archive(&self) -> ZipArchive<Cursor<Vec<u8>>> {
        ZipArchive::new(Cursor::new(self.data())).unwrap()
    }

    fn try_open(&self, values: &[(&str, &str)]) -> Result<OpenedFile> {
        let mut request = FileRequest::new(LocalFs::from_native(self.folder.path()).child("a.zip"));
        request.language = "zh-TW".into();
        let values = values.iter();
        request.values = values
            .map(|(key, value)| ((*key).into(), (*value).into()))
            .collect();
        OpenedFile::open(plugin(), request, self.around.clone(), &Nobody)
    }

    fn open(&self) -> OpenedFile {
        self.try_open(&[]).unwrap()
    }

    fn names(&self) -> Vec<String> {
        names(&LocalFs, LocalFs::from_native(self.folder.path()).as_str())
    }
}

fn begin(file: &OpenedFile) -> Arc<dyn Vfs> {
    file.begin(&Arc::default()).unwrap().unwrap()
}

fn path(text: &str) -> VPath {
    VPath::new(text)
}

/// The names in a folder, in the order of the alphabet.
fn names(fs: &dyn Vfs, folder: &str) -> Vec<String> {
    let entries = fs.list(&path(folder)).unwrap();
    let mut names: Vec<_> = entries.into_iter().map(|entry| entry.name).collect();
    names.sort();
    names
}

fn write(fs: &dyn Vfs, to: &str, data: &[u8]) -> Result<()> {
    let options = WriteOptions {
        size: Some(data.len() as u64),
        meta: MetaChange {
            modified: Some(TIME),
            mode: Some(0o640),
            ..MetaChange::default()
        },
        ..WriteOptions::new(WriteMode::Overwrite)
    };
    let mut stream = fs.open_write(&path(to), &options)?;
    for piece in data.chunks(1 << 20) {
        stream.write_all(piece)?;
    }
    stream.finish()
}

fn try_read(fs: &dyn Vfs, from: &str) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    fs.open_read(&path(from), 0)?.read_to_end(&mut data)?;
    Ok(data)
}

fn read(fs: &dyn Vfs, from: &str) -> Vec<u8> {
    try_read(fs, from).unwrap()
}

fn why<T>(result: Result<T>) -> ErrorKind {
    result.err().expect("the operation should have failed").kind
}

fn contains(data: &[u8], part: &[u8]) -> bool {
    data.windows(part.len()).any(|window| window == part)
}

/// An ordinary archive.
fn sample(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        if name.ends_with('/') {
            let options = SimpleFileOptions::default();
            zip.add_directory(*name, options).unwrap();
        } else {
            let options = SimpleFileOptions::default();
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn an_archive_is_like_a_folder_with_files() {
    let empty = RawZip::default().finish();
    let full = sample(&[("other/file", b"data")]);
    std::thread::scope(|scope| {
        for around in [Arc::new(LocalFs) as Arc<dyn Vfs>, server()] {
            let empty = &empty;
            scope.spawn(move || {
                let place = Place::on(around, empty);
                conformance::check(&place.open(), &VPath::root());
                assert_eq!(place.data(), *empty, "nothing should be left");
                assert_eq!(place.names(), ["a.zip"]);
            });
        }
        scope.spawn(|| {
            let place = Place::new(&full);
            let file = place.open();
            file.create_dir(&path("other/test")).unwrap();
            conformance::check(&file, &path("other/test"));
            assert_eq!(read(&file, "other/file"), b"data");
        });
    });
}

fn server() -> Arc<dyn Vfs> {
    Arc::new(Around(Flaky::new(false, usize::MAX)))
}

type Work = Box<dyn FnOnce() + Send>;

/// Does something right before a file is opened for reading, or right after that.
#[derive(Default)]
struct Late {
    before: Mutex<Option<Work>>,
    after: Mutex<Option<Work>>,
}

impl Late {
    fn work(work: &Mutex<Option<Work>>) {
        let work = work.lock().unwrap().take();
        if let Some(work) = work {
            work();
        }
    }
}

#[rustfmt::skip]
impl Vfs for Late {
    fn label(&self) -> String { "late".into() }
    fn caps(&self) -> Caps { Caps::WRITE | Caps::RENAME }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> { LocalFs.list(dir) }
    fn stat(&self, path: &VPath) -> Result<Entry> { LocalFs.stat(path) }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        Self::work(&self.before);
        let stream = LocalFs.open_read(path, offset);
        Self::work(&self.after);
        stream
    }
    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        LocalFs.open_write(path, options)
    }
    fn create_dir(&self, path: &VPath) -> Result<()> { LocalFs.create_dir(path) }
    fn remove_file(&self, path: &VPath) -> Result<()> { LocalFs.remove_file(path) }
    fn remove_dir(&self, path: &VPath) -> Result<()> { LocalFs.remove_dir(path) }
    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        LocalFs.rename(from, to, overwrite)
    }
}

/// Every file is somewhere else in the new archive.
#[test]
fn files_are_read_while_the_archive_is_replaced() {
    let large: Vec<u8> = (0..300_000_u32).flat_map(u32::to_le_bytes).collect();
    let data = sample(&[("a", b"first"), ("b", &large), ("c", b"last")]);
    let late = Arc::new(Late::default());
    let place = Place::on(late.clone(), &data);
    let file = Arc::new(place.open());
    assert_eq!(read(&*file, "c"), b"last");
    for (gone, expected) in [("a", large.as_slice()), ("c", large.as_slice())] {
        let other = file.clone();
        let work = move || other.remove_file(&path(gone)).unwrap();
        *late.before.lock().unwrap() = Some(Box::new(work));
        assert!(read(&*file, "b") == expected);
        assert!(late.before.lock().unwrap().is_none());
    }
    // Other programs may do that as well.
    let place = Place::on(late.clone(), &data);
    let file = place.open();
    let new = sample(&[("b", b"new"), ("c", b"new as well")]);
    let target = place.folder.path().join("a.zip");
    let work = move || std::fs::write(target, new).unwrap();
    *late.before.lock().unwrap() = Some(Box::new(work));
    assert_eq!(read(&file, "b"), b"new");
    assert_eq!(read(&file, "c"), b"new as well");
}

/// The list of an old archive does not take the place of the one of the new archive.
/// This cannot happen on Windows, where files that are open are not replaced.
#[cfg(not(windows))]
#[test]
fn what_was_changed_last_is_known() {
    let late = Arc::new(Late::default());
    let place = Place::on(late.clone(), &sample(&[("old", b"text")]));
    let file = Arc::new(place.open());
    let data = sample(&[("a", b"first"), ("b", b"second")]);
    std::fs::write(place.folder.path().join("a.zip"), data).unwrap();
    let other = file.clone();
    let work = move || other.remove_file(&path("a")).unwrap();
    *late.after.lock().unwrap() = Some(Box::new(work));
    file.prepare(Need::Names, &Arc::default()).unwrap();
    assert!(late.after.lock().unwrap().is_none());
    assert_eq!(names(&*file, "/"), ["b"]);
}

/// A field that nobody knows, and one with another version of the name.
fn unknown_field(name: &[u8]) -> Vec<u8> {
    let mut field = b"\x01\xFA\x03\0xyz\x75\x70".to_vec();
    field.extend((name.len() as u16 + 5).to_le_bytes());
    field.push(1);
    field.extend([1, 2, 3, 4]);
    field.extend(name);
    field
}

#[test]
fn what_stays_is_copied_as_it_is() {
    let big5 = |text: &'static str| encoding_rs::BIG5.encode(text).0;
    let (old_name, comment) = (big5("報告/許功蓋.txt"), big5("這是註解"));
    let extra = unknown_field("報告/許功蓋.txt".as_bytes());
    let crc = 0x1234_5678;
    let descriptor = [
        b"PK\x07\x08".as_slice(),
        &u32::to_le_bytes(crc),
        &[4, 0, 0, 0],
    ];
    let descriptor = [descriptor.concat().as_slice(), &[9, 0, 0, 0]].concat();
    let strange = RawFile {
        name: &old_name,
        packed: b"????",
        // There are sizes behind the data.
        flags: 8,
        method: 77,
        crc,
        size: 9,
        extra: [&extra, b"\x01\xFA\x01\0z"],
        comment: &comment,
        behind: &descriptor,
        made_by: 0x0B14,
        attributes: 0x21,
    };
    let mut zip = RawZip::default();
    zip.comment = b"about everything".to_vec();
    zip.add(&RawFile {
        name: b"gone",
        packed: b"secret",
        size: 6,
        ..RawFile::default()
    });
    let [data, item] = zip.add(&strange);
    let zip = zip.finish();

    for around in [Arc::new(LocalFs) as Arc<dyn Vfs>, server()] {
        let place = Place::on(around, &zip);
        let file = place.open();
        let changes = begin(&file);
        changes.remove_file(&path("gone")).unwrap();
        write(&*changes, "new", b"new").unwrap();
        changes.sync(&VPath::root()).unwrap();
        drop(changes);
        let changed = place.data();
        assert!(contains(&changed, &data));
        assert!(contains(&changed, &item));
        assert!(changed.ends_with(&zip[zip.len() - 18..]));
        assert!(!contains(&changed, b"secret"));
        assert_eq!(names(&file, "/"), ["new", "報告"]);
        assert_eq!(file.stat(&path("報告/許功蓋.txt")).unwrap().size, 9);

        // Now it gets a name that every program can read. The folder is mentioned only by
        // the file in it.
        file.rename(&path("報告"), &path("文件"), false).unwrap();
        assert_eq!(names(&file, "/文件"), ["許功蓋.txt"]);
        let mut archive = place.archive();
        let index = archive.index_for_name("文件/許功蓋.txt").unwrap();
        let entry = archive.by_index_raw(index).unwrap();
        assert_eq!(entry.comment(), "這是註解");
        assert_eq!((entry.crc32(), entry.size()), (crc, 9));
        let changed = place.data();
        assert!(contains(&changed, b"\x01\xFA\x03\0xyz????PK\x07\x08"));
        assert!(!contains(&changed, "報告".as_bytes()));
        assert!(!contains(&changed, &old_name));
        assert_eq!(place.names(), ["a.zip"]);
    }
}

#[test]
fn several_changes_take_effect_together() {
    let large = noise(6_000_000);
    let zip = sample(&[
        ("a/one", b"one"),
        ("a/two", b"two"),
        ("b/", b""),
        ("b/three", b"three"),
        ("four", b"four"),
        ("large", &large),
    ]);
    for around in [Arc::new(LocalFs) as Arc<dyn Vfs>, server()] {
        let place = Place::on(around, &zip);
        let file = place.open();
        let changes = begin(&file);
        changes.rename(&path("a"), &path("b/c"), false).unwrap();
        write(&*changes, "b/c/one", b"another one").unwrap();
        write(&*changes, "new", b"first").unwrap();
        // The second one counts, and nothing of the first stays.
        write(&*changes, "new", &noise(100_000)).unwrap();
        write(&*changes, "new", b"second").unwrap();
        changes
            .rename(&path("new"), &path("renamed"), false)
            .unwrap();
        changes.create_dir(&path("empty")).unwrap();
        changes
            .rename(&path("empty"), &path("b/empty"), false)
            .unwrap();
        changes.create_symlink(&path("link"), "b/three").unwrap();
        changes.remove_file(&path("large")).unwrap();
        let change = MetaChange {
            modified: Some(TIME),
            mode: Some(0o700),
            ..MetaChange::default()
        };
        changes.set_meta(&path("four"), &change).unwrap();
        changes.set_meta(&path("b/c"), &change).unwrap();
        changes.set_meta(&path("renamed"), &change).unwrap();
        // The one who makes the changes sees them, and nobody else.
        assert_eq!(names(&*changes, "/"), ["b", "four", "link", "renamed"]);
        assert_eq!(read(&*changes, "b/c/two"), b"two");
        assert_eq!(why(try_read(&*changes, "renamed")), ErrorKind::Unsupported);
        assert_eq!(names(&file, "/"), ["a", "b", "four", "large"]);
        assert_eq!(read(&file, "a/one"), b"one");
        assert_eq!(place.data(), zip);
        changes.sync(&VPath::root()).unwrap();
        drop(changes);

        for file in [&file, &place.open()] {
            assert_eq!(names(file, "/"), ["b", "four", "link", "renamed"]);
            assert_eq!(names(file, "/b"), ["c", "empty", "three"]);
            assert_eq!(names(file, "/b/c"), ["one", "two"]);
            assert_eq!(names(file, "/b/empty"), [""; 0]);
            for (name, text) in [
                ("b/c/one", "another one"),
                ("b/c/two", "two"),
                ("b/three", "three"),
                ("four", "four"),
                ("link", "three"),
                ("renamed", "second"),
            ] {
                assert_eq!(read(file, name), text.as_bytes(), "{name}");
            }
            for name in ["four", "b/c", "renamed"] {
                let entry = file.stat(&path(name)).unwrap();
                assert_eq!(entry.modified, Some(TIME), "{name}");
                assert_eq!(entry.mode, Some(0o700), "{name}");
            }
        }
        let size = place.data().len();
        assert!(size < 3000, "{size} bytes is too much");
        assert_eq!(place.names(), ["a.zip"]);
    }
}

#[test]
fn if_anything_fails_the_archive_stays_as_it_was() {
    let zip = sample(&[("old", &noise(700_000)), ("folder/file", b"text")]);
    let new = noise(5_000_000);
    for is_near in [true, false] {
        let mut failures = 0;
        loop {
            let flaky = Flaky::new(is_near, failures);
            let place = Place::on(Arc::new(Around(flaky)), &zip);
            let file = place.open();
            let work = || {
                let changes = begin(&file);
                write(&*changes, "new", &new)?;
                changes.rename(&path("old"), &path("folder/old"), false)?;
                changes.remove_file(&path("folder/file"))?;
                changes.sync(&VPath::root())
            };
            match work() {
                Ok(()) => {
                    assert!(read(&file, "new") == new);
                    assert_eq!(names(&file, "/"), ["folder", "new"]);
                    break;
                }
                Err(error) => {
                    assert_eq!(error.kind, ErrorKind::ConnectionFailed, "{failures}");
                    assert!(place.data() == zip, "{failures}");
                    assert_eq!(names(&file, "/"), ["folder", "old"]);
                    assert_eq!(read(&file, "folder/file"), b"text");
                }
            }
            assert_eq!(place.names(), ["a.zip"]);
            failures += 1;
        }
        let expected = if is_near { 1.. } else { 20.. };
        assert!(expected.contains(&failures), "{failures}");
    }

    // The same is true if nobody wants it anymore.
    let place = Place::new(&zip);
    let file = place.open();
    let stop = Arc::<AtomicBool>::default();
    let changes = file.begin(&stop).unwrap().unwrap();
    write(&*changes, "new", &new).unwrap();
    stop.store(true, Ordering::Relaxed);
    assert_eq!(why(changes.sync(&VPath::root())), ErrorKind::Cancelled);
    drop(changes);
    let changes = begin(&file);
    write(&*changes, "new", &new).unwrap();
    drop(changes);
    assert!(place.data() == zip);
    assert_eq!(place.names(), ["a.zip"]);
}

#[test]
fn the_old_archive_is_closed_before_another_takes_its_place() {
    let flaky = Flaky::new(false, usize::MAX);
    let big = noise(1 << 20);
    let archive = sample(&[("a.txt", b"first"), ("big", &big)]);
    let place = Place::on(Arc::new(Around(flaky.clone())), &archive);
    let file = place.open();
    assert_eq!(read(&file, "/a.txt"), b"first");
    assert_ne!(flaky.open.load(Ordering::Relaxed), 0, "it stays open");
    let changes = begin(&file);
    assert_eq!(read(&*changes, "/a.txt"), b"first");
    write(&*changes, "/new.txt", b"new").unwrap();
    changes.sync(&path("/")).unwrap();
    assert_eq!(flaky.in_the_way.load(Ordering::Relaxed), 0);
    drop(changes);
    assert_eq!(read(&file, "/new.txt"), b"new");
    file.remove_file(&path("/a.txt")).unwrap();
    assert_eq!(names(&file, "/"), ["big", "new.txt"]);
    assert_eq!(flaky.in_the_way.load(Ordering::Relaxed), 0);
}

#[test]
fn files_that_break_off_leave_nothing_behind() {
    let new = noise(6_000_000);
    let place = Place::new(&sample(&[("old", b"old")]));
    let file = place.open();
    let changes = begin(&file);
    for name in ["old", "new"] {
        let options = WriteOptions::new(WriteMode::Overwrite);
        let mut stream = changes.open_write(&path(name), &options).unwrap();
        stream.write_all(&new).unwrap();
        // Nothing else can happen meanwhile.
        assert_eq!(why(changes.remove_file(&path("old"))), ErrorKind::InUse);
        assert_eq!(why(changes.sync(&VPath::root())), ErrorKind::InUse);
    }
    write(&*changes, "last", b"last").unwrap();
    changes.sync(&VPath::root()).unwrap();
    assert_eq!(names(&file, "/"), ["last", "old"]);
    assert_eq!(read(&file, "old"), b"old");
    assert_eq!(read(&file, "last"), b"last");
    assert!(place.data().len() < 1000);
}

#[test]
fn attributes_can_be_changed() {
    let change = |time, mode| MetaChange {
        modified: time,
        mode,
        ..MetaChange::default()
    };
    // Old programs only knew the time on the clock, and no permissions.
    let mut zip = RawZip::default();
    let name = encoding_rs::BIG5.encode("許功蓋").0;
    zip.add(&RawFile {
        name: &name,
        ..RawFile::default()
    });
    // This one has the time in every possible way.
    let extra = [
        b"\x55\x54\x05\0\x01\0\0\0\0".as_slice(),
        b"\x0A\0\x20\0\0\0\0\0\x01\0\x18\0",
        &[7; 24],
    ]
    .concat();
    zip.add(&RawFile {
        name: b"times/file",
        extra: [&extra, &extra],
        made_by: 0x0314,
        attributes: 0o100_644 << 16,
        ..RawFile::default()
    });
    let place = Place::new(&zip.finish());
    let file = place.open();
    for name in ["許功蓋", "times/file", "times"] {
        file.set_meta(&path(name), &change(Some(TIME), None))
            .unwrap();
        let entry = file.stat(&path(name)).unwrap();
        assert_eq!(entry.modified, Some(TIME), "{name}");
        file.set_meta(&path(name), &change(None, Some(0o750)))
            .unwrap();
        // Before 1901 or after 2038, only some of the ways are possible.
        let entry = file.stat(&path(name)).unwrap();
        assert_eq!(entry.modified, Some(TIME), "{name}");
        assert_eq!(entry.mode, Some(0o750), "{name}");
        let late = 4_102_444_800_000;
        file.set_meta(&path(name), &change(Some(late), None))
            .unwrap();
        let entry = file.stat(&path(name)).unwrap();
        assert_eq!(entry.modified, Some(late), "{name}");
    }
    assert_eq!(names(&file, "/"), ["times", "許功蓋"]);
    let mut archive = place.archive();
    let entry = archive.by_name("times/file").unwrap();
    assert_eq!(entry.unix_mode(), Some(0o100_750));
}

#[test]
fn encrypted_archives_stay_encrypted() {
    use zip::unstable::write::FileOptionsExt;
    let mut zip = ZipWriter::new_stream(Vec::new());
    let options = SimpleFileOptions::default();
    let old = options.with_deprecated_encryption(b"geheim").unwrap();
    zip.start_file("old/way", old).unwrap();
    zip.write_all(b"This was encrypted long ago").unwrap();
    let new = options.with_aes_encryption(zip::AesMode::Aes128, "geheim");
    zip.start_file("new/way", new).unwrap();
    zip.write_all(b"This was encrypted today").unwrap();
    let place = Place::new(&zip.finish().unwrap().into_inner());

    let file = place.try_open(&[(keys::PASSWORD, "")]).unwrap();
    // This works without the password.
    file.rename(&path("new"), &path("newer"), false).unwrap();
    let change = MetaChange {
        modified: Some(TIME),
        ..MetaChange::default()
    };
    file.set_meta(&path("old/way"), &change).unwrap();
    // But this would not be encrypted.
    let refused = file.open_write(&path("secret"), &WriteOptions::new(WriteMode::CreateNew));
    assert_eq!(why(refused), ErrorKind::AuthFailed);
    drop(file);

    let file = place.try_open(&[(keys::PASSWORD, "geheim")]).unwrap();
    write(&file, "secret", b"nobody shall see this").unwrap();
    file.create_dir(&path("folder")).unwrap();
    assert_eq!(read(&file, "secret"), b"nobody shall see this");
    assert_eq!(read(&file, "newer/way"), b"This was encrypted today");
    assert_eq!(read(&file, "old/way"), b"This was encrypted long ago");
    assert_eq!(file.stat(&path("old/way")).unwrap().modified, Some(TIME));
    assert!(!contains(&place.data(), b"nobody"));
    let without = place.try_open(&[(keys::PASSWORD, "")]).unwrap();
    assert_eq!(why(try_read(&without, "secret")), ErrorKind::AuthFailed);

    // Files can be encrypted in an archive where the others are not.
    let place = Place::new(&sample(&[("a.txt", b"first")]));
    let values = [(keys::PASSWORD, "geheim"), ("level", "store")];
    let file = place.try_open(&values).unwrap();
    write(&file, "secret", b"nobody shall see this").unwrap();
    write(&file, "other", b"nor this").unwrap();
    assert_eq!(read(&file, "secret"), b"nobody shall see this");
    let mut archive = place.archive();
    assert!(!archive.by_name("a.txt").unwrap().encrypted());
    for name in ["secret", "other"] {
        assert!(archive.by_name(name).is_err(), "{name}");
    }
}

#[test]
fn a_folder_stays_when_the_last_file_in_it_goes() {
    let place = Place::new(&sample(&[("a/b/file", b"1"), ("c/file", b"2")]));
    let file = place.open();
    file.remove_file(&path("a/b/file")).unwrap();
    assert_eq!(names(&file, "/a"), ["b"]);
    file.rename(&path("c/file"), &path("a/b/c"), false).unwrap();
    assert_eq!(names(&file, "/"), ["a", "c"]);
    file.remove_dir(&path("c")).unwrap();
    assert_eq!(names(&file, "/"), ["a"]);
}

#[test]
fn some_files_have_to_be_the_first() {
    let mut zip = RawZip::default();
    zip.add(&RawFile {
        name: b"mimetype",
        packed: b"application/epub+zip",
        size: 20,
        crc: 0x2CAB_616F,
        ..RawFile::default()
    });
    let zip = zip.store(b"chapter").finish();
    let start = b"PK\x03\x04\x14\0\0\0\0\0\0\0\x21\0\x6F\x61\xAB\x2C\x14\0\0\0\x14\0\0\0\x08\0\0\0mimetypeapplication/epub+zip";
    assert!(zip.starts_with(start));
    for around in [Arc::new(LocalFs) as Arc<dyn Vfs>, server()] {
        let place = Place::on(around, &zip);
        let file = place.open();
        write(&file, "chapter 2", &noise(5_000_000)).unwrap();
        assert!(place.data().starts_with(start));
        write(&file, "chapter", b"other text").unwrap();
        assert!(place.data().starts_with(start));
        assert_eq!(read(&file, "mimetype"), b"application/epub+zip");
        write(&file, "mimetype", b"other").unwrap();
        assert_eq!(read(&file, "mimetype"), b"other");
        assert_eq!(names(&file, "/"), ["chapter", "chapter 2", "mimetype"]);
        let data = place.data();
        assert!(!contains(&data, b"application/epub+zip"));
    }
}

#[test]
fn some_archives_cannot_be_changed() {
    let zip = sample(&[("file", b"text")]);
    let program = [b"MZ some program".as_slice(), &zip].concat();
    let place = Place::new(&program);
    let file = place.open();
    assert!(!file.caps().has(Caps::WRITE));
    let error = file.remove_file(&path("file")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ReadOnly);
    assert!(error.message.contains("programs"), "{error}");
    assert_eq!(place.data(), program);

    let place = Place::new(&[]);
    let (first, second) = zip.split_at(50);
    let folder = LocalFs::from_native(place.folder.path());
    for (name, data) in [("b.zip.001", first), ("b.zip.002", second)] {
        std::fs::write(place.folder.path().join(name), data).unwrap();
    }
    let request = FileRequest::new(folder.child("b.zip.001"));
    let file = OpenedFile::open(plugin(), request, Arc::new(LocalFs), &Nobody).unwrap();
    assert!(!file.caps().has(Caps::WRITE));
    assert_eq!(why(write(&file, "new", b"")), ErrorKind::ReadOnly);

    // Files that overlap can only be read.
    let mut zip = RawZip::default();
    zip.add(&RawFile {
        name: b"outer",
        packed: &sample(&[("inner", b"")]),
        ..RawFile::default()
    });
    let mut zip = zip.store(b"last");
    let start = zip.list.len() - 4 - 4;
    zip.list[start..][..4].copy_from_slice(&35_u32.to_le_bytes());
    let zip = zip.finish();
    let place = Place::new(&zip);
    let file = place.open();
    let result = file.create_dir(&path("new"));
    assert_eq!(why(result), ErrorKind::Damaged);
    assert_eq!(place.data(), zip);
}

#[test]
fn links_lead_to_the_right_place() {
    let place = Place::new(&sample(&[("real/file", b"old")]));
    let file = place.open();
    file.create_symlink(&path("folder"), "real").unwrap();
    file.create_symlink(&path("file"), "folder/file").unwrap();
    file.create_symlink(&path("nowhere"), "lost").unwrap();
    write(&file, "folder/new", b"new").unwrap();
    write(&file, "file", b"other").unwrap();
    assert!(write(&file, "nowhere", b"other").is_err());
    assert_eq!(names(&file, "/real"), ["file", "new"]);
    assert_eq!(read(&file, "real/file"), b"other");
    assert_eq!(file.stat(&path("file")).unwrap().kind, Kind::LinkToFile);
    // The link goes, but not what it leads to.
    file.remove_file(&path("folder")).unwrap();
    assert_eq!(names(&file, "/real"), ["file", "new"]);
    let into_itself = file.rename(&path("real"), &path("real/sub"), false);
    assert!(into_itself.is_err());
}

#[test]
fn many_files_need_longer_numbers() {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..66_000 {
        let options = SimpleFileOptions::default();
        zip.start_file(format!("{}/{index}", index % 7), options)
            .unwrap();
    }
    let place = Place::new(&zip.finish().unwrap().into_inner());
    let file = place.open();
    write(&file, "new", b"new").unwrap();
    assert_eq!(place.archive().len(), 66_001);
    assert_eq!(read(&file, "new"), b"new");
    // With few files, the usual ones are enough again.
    let changes = begin(&file);
    for index in 0..66_000 {
        let name = format!("{}/{index}", index % 7);
        changes.remove_file(&path(&name)).unwrap();
    }
    changes.sync(&VPath::root()).unwrap();
    assert_eq!(place.archive().len(), 8);
    assert!(!contains(&place.data(), b"PK\x06\x06"));
}

#[test]
fn new_archives_can_be_changed_as_well() {
    let place = Place::new(&[]);
    let mut request = FileRequest::new(LocalFs::from_native(place.folder.path()).child("new.zip"));
    (request.mode, request.file_type) = (FileMode::Create, "zip".into());
    let file = OpenedFile::open(plugin(), request, Arc::new(LocalFs), &Nobody).unwrap();
    let changes = begin(&file);
    write(&*changes, "folder/file", b"x").unwrap_err();
    changes.create_dir(&path("folder")).unwrap();
    write(&*changes, "folder/file", b"text").unwrap();
    changes.sync(&VPath::root()).unwrap();
    drop(changes);
    file.rename(&path("folder"), &path("other"), false).unwrap();
    assert_eq!(read(&file, "other/file"), b"text");
}
