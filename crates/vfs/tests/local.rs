use ferro_vfs::*;
use std::{
    io::{Read, Write},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

fn setup() -> (tempfile::TempDir, VPath) {
    let dir = tempfile::tempdir().unwrap();
    let path = LocalFs::from_native(dir.path());
    (dir, path)
}

fn write(path: &VPath, mode: WriteMode, data: &[u8]) -> Result<()> {
    let mut stream = LocalFs.open_write(path, &WriteOptions::new(mode))?;
    stream.write_all(data)?;
    stream.finish()
}

fn read(path: &VPath, offset: u64) -> Vec<u8> {
    let mut data = Vec::new();
    LocalFs
        .open_read(path, offset)
        .unwrap()
        .read_to_end(&mut data)
        .unwrap();
    data
}

#[test]
fn write_modes() {
    let (_guard, dir) = setup();
    let file = dir.child("報告.txt");
    write(&file, WriteMode::CreateNew, b"one").unwrap();
    assert_eq!(
        write(&file, WriteMode::CreateNew, b"x").unwrap_err().kind,
        ErrorKind::AlreadyExists
    );
    write(&file, WriteMode::Append, b"two").unwrap();
    assert_eq!(read(&file, 0), b"onetwo");
    assert_eq!(read(&file, 3), b"two");
    write(&file, WriteMode::Overwrite, b"3").unwrap();
    assert_eq!(read(&file, 0), b"3");
}

#[test]
fn listing_describes_entries() {
    let (_guard, dir) = setup();
    LocalFs.create_dir(&dir.child("folder")).unwrap();
    write(&dir.child("file.bin"), WriteMode::CreateNew, &[0; 1234]).unwrap();
    let change = MetaChange {
        modified: Some(1_500_000_000_000),
        ..MetaChange::default()
    };
    LocalFs.set_meta(&dir.child("file.bin"), &change).unwrap();
    LocalFs.set_meta(&dir.child("folder"), &change).unwrap();

    let mut entries = LocalFs.list(&dir).unwrap();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(entries.len(), 2);
    assert_eq!(
        (entries[0].name.as_str(), entries[0].kind),
        ("file.bin", Kind::File)
    );
    assert_eq!(
        (entries[0].size, entries[0].modified),
        (1234, Some(1_500_000_000_000))
    );
    assert_eq!(
        (entries[1].kind, entries[1].modified),
        (Kind::Dir, Some(1_500_000_000_000))
    );
    conformance::check_same(&entries[0], LocalFs.stat(&dir.child("file.bin")).unwrap());
}

#[test]
fn times_come_with_a_list() {
    let (_dir, root) = setup();
    let now = |time: SystemTime| time.duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
    let before = now(SystemTime::now()) - 5000;
    write(&root.child("a"), WriteMode::CreateNew, b"x").unwrap();
    let change = MetaChange {
        modified: Some(1_000_000_000_000),
        ..MetaChange::default()
    };
    LocalFs.set_meta(&root.child("a"), &change).unwrap();
    let entry = &LocalFs.list(&root).unwrap()[0];
    assert_eq!(entry.modified, change.modified);
    // Neither of them follows the time of the last change, except for the first one in Wine.
    let is_new = |time: i64| (before..before + 60_000).contains(&time);
    assert!(is_new(entry.accessed.unwrap()), "{entry:?}");
    let is_possible = |time| is_new(time) || cfg!(windows) && Some(time) == change.modified;
    assert!(entry.created.is_none_or(is_possible), "{entry:?}");
    assert!(cfg!(unix) || entry.created.is_some(), "{entry:?}");
}

#[test]
fn rename_refuses_to_overwrite_unless_asked() {
    let (_guard, dir) = setup();
    let (a, b) = (dir.child("a"), dir.child("b"));
    write(&a, WriteMode::CreateNew, b"a").unwrap();
    write(&b, WriteMode::CreateNew, b"b").unwrap();
    assert_eq!(
        LocalFs.rename(&a, &b, false).unwrap_err().kind,
        ErrorKind::AlreadyExists
    );
    assert_eq!(read(&b, 0), b"b");
    LocalFs.rename(&a, &b, true).unwrap();
    assert_eq!(read(&b, 0), b"a");
    assert_eq!(LocalFs.stat(&a).unwrap_err().kind, ErrorKind::NotFound);
}

#[test]
fn folders_are_not_files() {
    let (_guard, dir) = setup();
    assert_eq!(
        LocalFs.remove_dir(&dir.child("missing")).unwrap_err().kind,
        ErrorKind::NotFound
    );
    LocalFs.create_dir(&dir.child("d")).unwrap();
    write(&dir.child("d").child("f"), WriteMode::CreateNew, b"").unwrap();
    assert_eq!(
        LocalFs.remove_dir(&dir.child("d")).unwrap_err().kind,
        ErrorKind::NotEmpty
    );
    assert!(LocalFs.open_read(&dir.child("d"), 0).is_err());
    // Neither is something below a file.
    let file = dir.child("d").child("f");
    for path in [&file, &file.child("inside")] {
        let error = LocalFs.list(path).unwrap_err();
        assert_eq!(error.kind, ErrorKind::NotADirectory, "{path}");
    }
}

#[test]
fn space_and_sync() {
    let (_guard, dir) = setup();
    let space = LocalFs.space(&dir).unwrap();
    assert!(space.total >= space.free && space.total > 0);
    LocalFs.sync(&dir).unwrap();
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn undecodable_names_stay_usable() {
        let (guard, dir) = setup();
        // "中文" as an old Big5 system would have written it.
        let raw = std::ffi::OsStr::from_bytes(b"\xA4\xA4\xA4\xE5.txt");
        std::fs::write(guard.path().join(raw), b"data").unwrap();
        let entries = LocalFs.list(&dir).unwrap();
        let file = dir.child(&entries[0].name);
        assert_eq!(read(&file, 0), b"data");
        LocalFs
            .rename(&file, &dir.child("中文.txt"), false)
            .unwrap();
        assert_eq!(
            std::fs::read(guard.path().join("中文.txt")).unwrap(),
            b"data"
        );
    }

    #[test]
    fn owners_have_names() {
        use std::os::unix::fs::MetadataExt;
        let (guard, dir) = setup();
        std::fs::write(guard.path().join("a"), b"x").unwrap();
        let entry = &LocalFs.list(&dir).unwrap()[0];
        // A program that everybody has gives the names as well.
        let expected = |option| {
            let output = std::process::Command::new("id").arg(option).output();
            String::from_utf8(output.unwrap().stdout).unwrap()
        };
        assert_eq!(entry.owner.as_deref(), Some(expected("-un").trim()));
        let id = std::fs::metadata(guard.path().join("a")).unwrap().gid();
        if expected("-g").trim() == id.to_string() {
            assert_eq!(entry.group.as_deref(), Some(expected("-gn").trim()));
        }
        assert_eq!(entry.attributes, None);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn not_every_drive_keeps_the_time_of_creation() {
        let entry = LocalFs.stat(&VPath::new("/proc/version")).unwrap();
        assert_eq!(entry.created, None);
        assert_eq!(entry.owner.as_deref(), Some("root"));
    }

    #[test]
    fn links_are_told_apart_and_removed_themselves() {
        let (guard, dir) = setup();
        LocalFs.create_dir(&dir.child("real")).unwrap();
        write(
            &dir.child("real").child("inside"),
            WriteMode::CreateNew,
            b"x",
        )
        .unwrap();
        LocalFs.create_symlink(&dir.child("link"), "real").unwrap();
        LocalFs
            .create_symlink(&dir.child("broken"), "nowhere")
            .unwrap();
        let link = LocalFs.stat(&dir.child("link")).unwrap();
        assert_eq!(
            (link.kind, link.link_target.as_deref()),
            (Kind::LinkToDir, Some("real"))
        );
        assert_eq!(
            LocalFs.stat(&dir.child("broken")).unwrap().kind,
            Kind::LinkToFile
        );
        LocalFs.remove_file(&dir.child("link")).unwrap();
        assert!(guard.path().join("real/inside").exists());
    }

    #[test]
    fn typed_paths_are_understood() {
        let base = VPath::new("/usr/lib");
        assert_eq!(LocalFs::parse("../bin", &base).as_str(), "/usr/bin");
        assert_eq!(LocalFs::parse("/etc/", &base).as_str(), "/etc");
        let home = std::env::var("HOME").unwrap();
        assert_eq!(LocalFs::parse("~/x", &base).as_str(), format!("{home}/x"));
    }
}

#[test]
fn keeps_the_promises_of_the_trait() {
    let (_guard, dir) = setup();
    conformance::check(&LocalFs, &dir);
}

#[test]
fn what_was_written_can_be_read_from_the_drive() {
    let folder = tempfile::tempdir().unwrap();
    let file = LocalFs::from_native(folder.path()).child("file");
    // Whole blocks, whole sectors and less
    for length in [0, 1, 4096, 4097, 1 << 20, (1 << 20) + 5, 3 << 20] {
        let data: Vec<u8> = (0..length).map(|index| (index % 251) as u8).collect();
        write(&file, WriteMode::Overwrite, &data).unwrap();
        let mut back = Vec::new();
        let mut stream = LocalFs.open_check(&file).unwrap();
        stream.read_to_end(&mut back).unwrap();
        assert!(back == data, "{length}");
    }
}

#[test]
#[cfg(unix)]
fn links_stay_when_a_new_file_replaces_an_old_one() {
    let (guard, dir) = setup();
    let real = dir.child("folder").child("real");
    LocalFs.create_dir(&dir.child("folder")).unwrap();
    write(&real, WriteMode::CreateNew, b"old").unwrap();
    let link = |name: &str, target: &str| {
        LocalFs.create_symlink(&dir.child(name), target).unwrap();
        dir.child(name)
    };
    link("one", "folder/real");
    let two = link("two", "one");
    let replace = |target: &VPath, replace| {
        let mut new = NewFile::create(Arc::new(LocalFs), target.clone(), None).unwrap();
        new.write_all(b"new").unwrap();
        new.finish(replace)
    };
    let error = replace(&two, false).unwrap_err();
    assert_eq!(error.kind, ErrorKind::AlreadyExists);
    replace(&two, true).unwrap();
    assert_eq!(read(&real, 0), b"new");
    let kind = |path| LocalFs.stat(path).unwrap().kind;
    assert_eq!((kind(&two), kind(&real)), (Kind::LinkToFile, Kind::File));
    assert_eq!(guard.path().join("folder").read_dir().unwrap().count(), 1);

    // There is nothing behind this one.
    let broken = link("broken", "broken");
    replace(&broken, true).unwrap();
    assert_eq!(kind(&broken), Kind::File);
}

#[test]
fn new_files_appear_when_they_are_complete() {
    let (_guard, dir) = setup();
    let file = dir.child("a.txt");
    let names = || {
        let entries = LocalFs.list(&dir).unwrap();
        let names = entries.into_iter().map(|entry| entry.name);
        names.collect::<Vec<_>>()
    };
    let begin = |data: &[u8]| {
        let mut new = NewFile::create(Arc::new(LocalFs), file.clone(), None).unwrap();
        new.write_all(data).unwrap();
        assert_eq!(new.written(), data.len() as u64);
        new
    };
    drop(begin(b"given up"));
    assert_eq!(names(), [""; 0]);

    let new = begin(b"first");
    assert!(!names().contains(&"a.txt".to_owned()));
    new.finish(false).unwrap();
    assert_eq!(
        (names(), read(&file, 0)),
        (vec!["a.txt".into()], b"first".into())
    );

    let error = begin(b"second").finish(false).unwrap_err();
    assert_eq!(error.kind, ErrorKind::AlreadyExists);
    assert_eq!(
        (names(), read(&file, 0)),
        (vec!["a.txt".into()], b"first".into())
    );

    let mode = LocalFs.caps().has(Caps::SET_MODE).then_some(0o600);
    let change = MetaChange {
        mode,
        ..MetaChange::default()
    };
    LocalFs.set_meta(&file, &change).unwrap();
    begin(b"second").finish(true).unwrap();
    assert_eq!(
        (names(), read(&file, 0)),
        (vec!["a.txt".into()], b"second".into())
    );
    if mode.is_some() {
        let now = LocalFs.stat(&file).unwrap().mode;
        assert_eq!(now.map(|now| now & 0o777), mode);
    }

    // On Windows, this is in the way until somebody else has read it.
    let reader = LocalFs.open_read(&file, 0).unwrap();
    let reading = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        drop(reader);
    });
    begin(b"third").finish(true).unwrap();
    assert_eq!(
        (names(), read(&file, 0)),
        (vec!["a.txt".into()], b"third".into())
    );
    reading.join().unwrap();
}
