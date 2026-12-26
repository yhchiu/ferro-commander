//! Archives that only other programs can read. Needs unrar, 7z, genisoimage, bsdtar, xz,
//! zip and ar.
//! Run with `scripts/integration-tests.sh`.
//!
//! The samples in the folder `rar` were made with rar 5.40 and 7.00. Each of them that
//! starts with `rar4` or `rar5` has the files of [`files`] in it, unless its name says
//! something else.

mod common;

use common::{noise, plugin};
use ferro_plugin::{Answer, FileRequest, Nobody, Question, User, host::OpenedFile, keys};
use ferro_vfs::*;
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

type Files = BTreeMap<String, Vec<u8>>;

/// 2026-01-02 03:04:05 in UTC.
const TIME: i64 = 1_767_323_045_000;

fn samples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/rar")
}

fn files() -> Files {
    let files = [
        ("a.txt", b"first\n".to_vec()),
        ("empty", Vec::new()),
        ("sub/b [1].bin", noise(3000)),
        ("sub/資料/c.txt", b"the same line again\n".repeat(200)),
        ("sub/資料/d.txt", b"the last file\n".to_vec()),
        ("-dash", b"dash\n".to_vec()),
        ("@at", b"at\n".to_vec()),
    ];
    files.map(|(path, data)| (path.to_owned(), data)).into()
}

/// Has some passwords, and notes what was asked.
#[derive(Default)]
struct Typist {
    passwords: Mutex<Vec<&'static str>>,
    asked: Mutex<Vec<String>>,
}

impl Typist {
    fn new(passwords: &[&'static str]) -> Self {
        let passwords = passwords.iter().rev().copied().collect();
        Self {
            passwords: Mutex::new(passwords),
            ..Self::default()
        }
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}

impl User for Typist {
    fn ask(&self, question: &Question) -> Result<Answer> {
        let title = question.title.get("en").to_owned();
        self.asked.lock().unwrap().push(title);
        let mut answer = Answer::default();
        if !question.fields.is_empty() {
            let password = self.passwords.lock().unwrap().pop();
            let password = password.ok_or(ErrorKind::Cancelled)?;
            answer.values.insert(keys::PASSWORD.into(), password.into());
        }
        Ok(answer)
    }
}

/// Files that no other program can see.
struct Remote;

impl Vfs for Remote {
    fn label(&self) -> String {
        "remote".into()
    }

    fn caps(&self) -> Caps {
        Caps::default()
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

fn open_in(around: Arc<dyn Vfs>, path: &Path, user: &dyn User) -> Result<OpenedFile> {
    let path = LocalFs::from_native(path);
    let name = path.name().unwrap().to_owned();
    let plugin = plugin();
    let types = plugin.manifest.files.iter();
    let fitting = types.filter_map(|kind| Some((kind.ending_of(&name)?, kind.id.clone())));
    let request = FileRequest {
        file_type: fitting.max().unwrap_or_default().1,
        ..FileRequest::new(path)
    };
    OpenedFile::open(plugin, request, around, user)
}

fn open(path: &Path, user: &dyn User) -> Result<OpenedFile> {
    open_in(Arc::new(LocalFs), path, user)
}

fn read(fs: &dyn Vfs, path: &str) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    fs.open_read(&VPath::new(path), 0)?.read_to_end(&mut data)?;
    Ok(data)
}

/// The files below a folder, and what happens if they are read.
fn read_all(fs: &dyn Vfs, dir: &VPath, found: &mut BTreeMap<String, Result<Vec<u8>>>) {
    for entry in fs.list(dir).unwrap() {
        let path = dir.child(&entry.name);
        if entry.kind.is_dir_like() {
            read_all(fs, &path, found);
        } else {
            let name = path.as_str().trim_start_matches('/').to_owned();
            let data = read(fs, path.as_str());
            if let Ok(data) = &data {
                assert_eq!(data.len() as u64, entry.size, "{name}");
            }
            found.insert(name, data);
        }
    }
}

fn contents(fs: &dyn Vfs) -> Files {
    let mut found = BTreeMap::new();
    read_all(fs, &VPath::root(), &mut found);
    let found = found.into_iter().map(|(name, data)| {
        let data = data.unwrap_or_else(|error| panic!("{name}: {error}"));
        (name, data)
    });
    found.collect()
}

fn check(fs: &dyn Vfs, expected: &Files, about: &str) {
    let found = contents(fs);
    let names = |files: &Files| files.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(&found), names(expected), "{about}");
    for (name, data) in expected {
        assert!(found[name] == *data, "{about}: {name}");
    }
}

#[test]
#[ignore = "needs programs"]
fn every_kind_of_rar_can_be_read() {
    let names = [
        "rar4.rar",
        "rar4-solid.rar",
        "rar4-locked.rar",
        "rar4-hidden.rar",
        "rar4-parts.part1.rar",
        "rar4-parts.part2.rar",
        "rar4-volumes.rar",
        "rar4-volumes.r00",
        "rar5.rar",
        "rar5-solid.rar",
        "rar5-locked.rar",
        "rar5-hidden.rar",
        "rar5-parts.part1.rar",
        "rar5-parts.part3.rar",
    ];
    for name in names {
        let user = Typist::new(&["secret"]);
        let fs = open(&samples().join(name), &user).unwrap();
        check(&fs, &files(), name);
        let has_password = name.contains("locked") || name.contains("hidden");
        assert_eq!(user.asked().len(), usize::from(has_password), "{name}");
        assert!(!fs.caps().has(Caps::WRITE));

        let hollow = fs.stat(&VPath::new("hollow")).unwrap();
        assert_eq!(hollow.kind, Kind::Dir, "{name}");
        let last = fs.stat(&VPath::new("sub/資料/d.txt")).unwrap();
        let time = if name.starts_with("rar5") {
            TIME
        } else {
            // It is that of whoever made the archive.
            let time: jiff::civil::DateTime = "2026-01-02 03:04:05".parse().unwrap();
            let time = time.to_zoned(jiff::tz::TimeZone::system()).unwrap();
            time.timestamp().as_millisecond()
        };
        assert_eq!(last.modified, Some(time), "{name}");
        // Old versions of 7-Zip say nothing about them in the older format.
        if name.starts_with("rar5") || last.mode.is_some() {
            assert_eq!(last.mode, Some(0o755), "{name}");
            let first = fs.stat(&VPath::new("a.txt")).unwrap();
            assert_eq!(first.mode, Some(0o640), "{name}");
        }
    }
}

#[test]
#[ignore = "needs programs"]
fn files_can_be_read_from_the_middle_and_at_the_same_time() {
    for name in ["rar4-solid.rar", "rar5.rar", "rar5-solid.rar"] {
        let fs = open(&samples().join(name), &Nobody).unwrap();
        for (path, data) in files().iter().rev() {
            for offset in [data.len(), data.len() / 2, 1] {
                let mut found = Vec::new();
                let stream = fs.open_read(&VPath::new(path), offset as u64);
                stream.unwrap().read_to_end(&mut found).unwrap();
                assert!(found == data[offset.min(data.len())..], "{name}: {path}");
            }
        }
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| check(&fs, &files(), name));
            }
        });
        // Nobody has to read to the end.
        let mut stream = fs.open_read(&VPath::new("sub/b [1].bin"), 0).unwrap();
        stream.read_exact(&mut [0; 10]).unwrap();
        drop(stream);
        check(&fs, &files(), name);
    }
}

#[test]
#[ignore = "needs programs"]
fn the_right_password_is_necessary() {
    for version in ["rar4", "rar5"] {
        let locked = samples().join(format!("{version}-locked.rar"));
        let user = Typist::new(&["wrong", "Secret", "secret"]);
        let fs = open(&locked, &user).unwrap();
        check(&fs, &files(), version);
        assert_eq!(user.asked().len(), 3, "{version}");
        // Only the names are of interest.
        let fs = open(&locked, &Typist::new(&["wrong", ""])).unwrap();
        assert_eq!(fs.list(&VPath::root()).unwrap().len(), 6);
        let error = read(&fs, "a.txt").unwrap_err();
        assert_eq!(error.kind, ErrorKind::AuthFailed);
        assert!(read(&fs, "empty").unwrap_err().kind == ErrorKind::AuthFailed);

        let hidden = samples().join(format!("{version}-hidden.rar"));
        let user = Typist::new(&["wrong", "", "secret"]);
        let fs = open(&hidden, &user).unwrap();
        check(&fs, &files(), version);
        assert_eq!(user.asked().len(), 3, "{version}");
        let error = open(&hidden, &Nobody).map(drop).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Cancelled);
    }
}

#[test]
#[ignore = "needs programs"]
fn links_and_copies_lead_to_their_files() {
    for name in ["rar4-links.rar", "rar5-links.rar"] {
        let fs = open(&samples().join(name), &Nobody).unwrap();
        let link = fs.stat(&VPath::new("link")).unwrap();
        // Old versions of 7-Zip say nothing about links in the older format.
        if link.kind != Kind::File {
            assert_eq!(link.kind, Kind::LinkToFile, "{name}");
            assert_eq!(link.link_target.as_deref(), Some("a.txt"));
            assert_eq!(read(&fs, "link").unwrap(), b"first\n");
            let folder = fs.stat(&VPath::new("folder")).unwrap();
            assert_eq!(folder.kind, Kind::LinkToDir, "{name}");
            assert_eq!(read(&fs, "folder/in.txt").unwrap(), b"in\n");
        }
        for path in ["a.txt", "hard.txt"] {
            assert_eq!(read(&fs, path).unwrap(), b"first\n", "{name}: {path}");
            assert_eq!(fs.stat(&VPath::new(path)).unwrap().size, 6);
        }
        for path in ["b.txt", "copy.txt"] {
            assert_eq!(read(&fs, path).unwrap(), b"the same twice\n", "{name}");
        }
    }
    let fs = open(&samples().join("rar5-copies.rar"), &Nobody).unwrap();
    let expected = [
        ("a.txt", &b"first\n"[..]),
        ("b.txt", b"the same twice\n"),
        ("copy.txt", b"the same twice\n"),
        ("z.txt", b"first\n"),
    ];
    let expected = expected.map(|(name, data)| (name.to_owned(), data.to_vec()));
    check(&fs, &expected.into(), "copies");
}

#[test]
#[ignore = "needs programs"]
fn names_with_a_meaning_do_no_harm() {
    let fs = open(&samples().join("rar5-names.rar"), &Nobody).unwrap();
    let mut found = contents(&fs);
    // Some programs do not write this one as it is.
    let line = found.remove("new\nline").or(found.remove("new_line"));
    assert_eq!(line.unwrap(), b"new\n");
    let expected = [
        ("a*.txt", &b"star\n"[..]),
        ("ab.txt", b"plain\n"),
        ("c?.txt", b"what\n"),
        ("old.txt", b"y\n"),
        ("old.txt;1", b"x\n"),
        ("zz.txt", b"last\n"),
    ];
    let expected = expected.map(|(name, data)| (name.to_owned(), data.to_vec()));
    assert_eq!(found, expected.into());

    // The archive itself can have such a name as well.
    let folder = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let names = ["r*.rar", "-x.rar", "@y.rar", "no ending", "新 [1].RAR"];
    #[cfg(windows)]
    let names = ["-x.rar", "@y.rar", "no ending", "新 [1].RAR"];
    std::fs::copy(samples().join("rar5.rar"), folder.path().join("r1.rar")).unwrap();
    for name in names {
        let path = folder.path().join(name);
        std::fs::copy(samples().join("rar4.rar"), &path).unwrap();
        check(&open(&path, &Nobody).unwrap(), &files(), name);
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::OsStr::from_bytes(b"\xFF\xFE.rar");
        let path = folder.path().join(name);
        std::fs::copy(samples().join("rar4.rar"), &path).unwrap();
        check(&open(&path, &Nobody).unwrap(), &files(), "raw bytes");
    }
}

/// Changes one byte in the large file, which is most of the archive.
fn damage(name: &str, folder: &Path) -> PathBuf {
    let mut data = std::fs::read(samples().join(name)).unwrap();
    let middle = data.len() / 2;
    data[middle] ^= 0x55;
    let path = folder.join(name);
    std::fs::write(&path, data).unwrap();
    path
}

#[test]
#[ignore = "needs programs"]
fn one_damaged_file_does_not_affect_the_others() {
    let folder = tempfile::tempdir().unwrap();
    for name in ["rar4.rar", "rar5.rar", "rar4-locked.rar", "rar5-locked.rar"] {
        let path = damage(name, folder.path());
        for _ in 0..3 {
            let fs = open(&path, &Typist::new(&["secret"])).unwrap();
            let mut found = BTreeMap::new();
            // Once more, as it is known by then.
            for _ in 0..2 {
                read_all(&fs, &VPath::root(), &mut found);
                for (path, expected) in files() {
                    match &found[&path] {
                        Ok(data) => assert!(*data == expected, "{name}: {path}"),
                        Err(error) => {
                            assert_eq!(path, "sub/b [1].bin", "{name}: {error}");
                            assert_eq!(error.kind, ErrorKind::Damaged, "{name}: {error}");
                        }
                    }
                }
                assert!(found["sub/b [1].bin"].is_err(), "{name}");
            }
        }
    }
    // Whatever comes later in a solid archive depends on it. It must not be wrong.
    for name in ["rar4-solid.rar", "rar5-solid.rar"] {
        let fs = open(&damage(name, folder.path()), &Nobody).unwrap();
        let mut found = BTreeMap::new();
        read_all(&fs, &VPath::root(), &mut found);
        for (path, expected) in files() {
            if let Ok(data) = &found[&path] {
                assert!(*data == expected, "{name}: {path}");
            }
        }
        assert!(found["sub/b [1].bin"].is_err(), "{name}");
        assert!(found["empty"].is_ok(), "{name}");
    }
}

#[test]
#[ignore = "needs programs"]
fn what_is_left_of_an_archive_can_be_read() {
    let folder = tempfile::tempdir().unwrap();
    for version in ["rar4", "rar5"] {
        let name = format!("{version}.rar");
        let data = std::fs::read(samples().join(&name)).unwrap();
        let path = folder.path().join(&name);
        std::fs::write(&path, &data[..data.len() - 200]).unwrap();
        let error = open(&path, &Nobody).map(drop).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Damaged, "{name}: {error}");
        let user = Typist::default();
        let fs = open(&path, &user).unwrap();
        assert_eq!(user.asked(), ["Damaged archive"], "{name}");
        let big = read(&fs, "sub/b [1].bin").unwrap();
        assert!(big == noise(3000), "{name}");

        // A part in the middle and one at the end are missing.
        for missing in [2, 3] {
            let folder = tempfile::tempdir().unwrap();
            for part in (1..=3).filter(|part| *part != missing) {
                let name = format!("{version}-parts.part{part}.rar");
                std::fs::copy(samples().join(&name), folder.path().join(&name)).unwrap();
            }
            let first = folder.path().join(format!("{version}-parts.part1.rar"));
            let fs = open(&first, &Typist::default()).unwrap();
            let mut found = BTreeMap::new();
            read_all(&fs, &VPath::root(), &mut found);
            let bad: Vec<_> = found.iter().filter(|(_, data)| data.is_err()).collect();
            assert!(matches!(bad.len(), 1..=3), "{version}: {bad:?}");
            for (path, data) in &found {
                let expected = &files()[path];
                assert!(data.as_ref().is_ok_and(|data| data == expected) || data.is_err());
            }
        }
        let folder = tempfile::tempdir().unwrap();
        let name = format!("{version}-parts.part2.rar");
        let path = folder.path().join(&name);
        std::fs::copy(samples().join(&name), &path).unwrap();
        let error = open(&path, &Nobody).map(drop).unwrap_err();
        assert!(error.message.contains("part1.rar"), "{error}");
    }
    for (name, data) in [("a.rar", &b"Rar!\x1A\x07\x01\0"[..]), ("b.rar", b"nothing")] {
        let path = folder.path().join(name);
        std::fs::write(&path, data).unwrap();
        let error = open(&path, &Nobody).map(drop).unwrap_err();
        let is_right = matches!(error.kind, ErrorKind::Damaged | ErrorKind::Unsupported);
        assert!(is_right, "{name}: {error:?}");
    }
}

#[test]
#[ignore = "needs programs"]
fn archives_elsewhere_are_copied_as_long_as_they_are_open() {
    let ours = || {
        let there = std::fs::read_dir(std::env::temp_dir()).unwrap();
        let names = there.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        let ours = names.filter(|name| name.starts_with("ferro-archive"));
        ours.collect::<std::collections::BTreeSet<_>>()
    };
    let before = ours();
    for name in ["rar5-parts.part2.rar", "rar4-volumes.rar", "rar5-solid.rar"] {
        let fs = open_in(Arc::new(Remote), &samples().join(name), &Nobody).unwrap();
        check(&fs, &files(), name);
        let copies: Vec<_> = ours().difference(&before).cloned().collect();
        let [copy] = &copies[..] else {
            panic!("{copies:?}");
        };
        let copy = std::env::temp_dir().join(copy);
        drop(fs);
        assert!(!copy.exists(), "{name}");
    }
}

#[test]
#[ignore = "needs programs"]
fn programs_that_unpack_themselves_can_be_opened() {
    let folder = tempfile::tempdir().unwrap();
    for name in ["rar4.rar", "rar5-solid.rar"] {
        let mut data = b"MZ".to_vec();
        data.extend(noise(100_000));
        data.extend(std::fs::read(samples().join(name)).unwrap());
        let path = folder.path().join("setup.exe");
        std::fs::write(&path, data).unwrap();
        check(&open(&path, &Nobody).unwrap(), &files(), name);
    }
}

/// Runs a line in a folder with a sample, where `{}` is the archive in the folder above.
#[cfg(unix)]
fn make(folder: &Path, archive: &str, line: &str) -> PathBuf {
    let sample = folder.join("sample");
    if !sample.exists() {
        std::fs::create_dir(&sample).unwrap();
        for (path, data) in conformance::sample() {
            match data {
                None => std::fs::create_dir_all(sample.join(path)).unwrap(),
                Some(data) => std::fs::write(sample.join(path), data).unwrap(),
            }
        }
    }
    let archive = folder.join(archive);
    let output = std::process::Command::new("sh")
        .args(["-c", &line.replace("{}", archive.to_str().unwrap())])
        .env("LC_ALL", "C.UTF-8")
        .current_dir(&sample)
        .output();
    let output = output.unwrap();
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{line}: {text}");
    archive
}

#[cfg(unix)]
#[test]
#[ignore = "needs programs"]
fn rare_formats_can_be_read() {
    let folder = tempfile::tempdir().unwrap();
    let lines = [
        ("a.iso", "genisoimage -quiet -R -J -joliet-long -o {} ."),
        ("a.wim", "7z a -twim {} * >&2"),
        ("a.cpio", "bsdtar --format cpio -cf {} *"),
        ("new.cpio", "bsdtar --format newc -cf {} *"),
        ("parts.zip", "zip -q -r -s 100k {} *"),
    ];
    for (name, line) in lines {
        eprintln!("{name}");
        let path = make(folder.path(), name, line);
        for around in [Arc::new(LocalFs) as Arc<dyn Vfs>, Arc::new(Remote)] {
            let fs = open_in(around, &path, &Nobody).unwrap();
            conformance::check_reading(&fs, &VPath::root());
        }
    }
    // A package has two archives in it, which can be opened as well.
    let text = "printf '2.0\\n' > ../debian-binary; tar -czf ../control.tar.gz a* ; \
        tar -cJf ../data.tar.xz * ; cd ..; ar rc {} debian-binary control.tar.gz data.tar.xz";
    let path = make(folder.path(), "a.deb", text);
    let found = contents(&open(&path, &Nobody).unwrap());
    let names: Vec<_> = found.keys().map(String::as_str).collect();
    for name in ["control.tar.gz", "data.tar.xz"] {
        assert!(names.contains(&name), "{names:?}");
    }
    let data = std::fs::read(folder.path().join("data.tar.xz")).unwrap();
    assert!(found["data.tar.xz"] == data);
    // Nobody knows the size of this one before.
    let big = noise(300_000);
    std::fs::write(folder.path().join("sample/big.txt"), &big).unwrap();
    let path = make(
        folder.path(),
        "big.txt.lzma",
        "xz --format=lzma -c big.txt > {}",
    );
    check(
        &open(&path, &Nobody).unwrap(),
        &[("big.txt".to_owned(), big)].into(),
        "lzma",
    );

    let path = folder.path().join("a.iso");
    std::fs::write(&path, noise(100_000)).unwrap();
    let error = open(&path, &Nobody).map(drop).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
}

#[cfg(unix)]
#[test]
#[ignore = "needs programs"]
fn the_middle_of_a_large_archive_is_not_far() {
    let folder = tempfile::tempdir().unwrap();
    let sample = folder.path().join("sample");
    std::fs::create_dir(&sample).unwrap();
    let data = |number: usize| {
        let mut data = noise(20_000 + number % 7);
        data[..8].copy_from_slice(&number.to_le_bytes());
        data
    };
    let count = 5000;
    for number in 0..count {
        std::fs::write(sample.join(format!("f{number:05}")), data(number)).unwrap();
    }
    let path = make(folder.path(), "a.wim", "7z a -twim -mx0 {} * >&2");
    let fs = open(&path, &Nobody).unwrap();
    let started = std::time::Instant::now();
    for number in [4999, 20, 3000, 3001, 3002, 2000] {
        let found = read(&fs, &format!("f{number:05}")).unwrap();
        assert!(found == data(number), "{number}");
    }
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    let started = std::time::Instant::now();
    for number in 1000..count {
        let found = read(&fs, &format!("f{number:05}")).unwrap();
        assert!(found == data(number), "{number}");
    }
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
}
