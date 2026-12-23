//! Checks that an implementation of [`Vfs`] keeps the promises of the trait.
//!
//! Every file system of the program runs this, so the code that copies and
//! deletes files can rely on them behaving the same.

use crate::*;
use std::io::{Read, Write};

fn write(fs: &dyn Vfs, path: &VPath, mode: WriteMode, data: &[u8]) -> Result<()> {
    let mut stream = fs.open_write(path, &WriteOptions::new(mode))?;
    stream.write_all(data)?;
    stream.finish()
}

fn read(fs: &dyn Vfs, path: &VPath, offset: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    fs.open_read(path, offset)?.read_to_end(&mut data)?;
    Ok(data)
}

fn names(fs: &dyn Vfs, dir: &VPath) -> Vec<String> {
    let mut names: Vec<_> = fs.list(dir).unwrap().into_iter().map(|e| e.name).collect();
    names.sort();
    names
}

fn kind<T>(result: Result<T>) -> ErrorKind {
    match result {
        Ok(_) => panic!("the operation should have failed"),
        Err(error) => error.kind,
    }
}

/// Data in which misplaced or missing blocks are noticed.
fn pattern(len: usize) -> Vec<u8> {
    (0..len as u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect()
}

/// Runs all checks inside the empty folder `root` and leaves it empty.
///
/// # Panics
/// Panics at the first broken promise.
pub fn check(fs: &dyn Vfs, root: &VPath) {
    assert!(
        fs.caps().has(Caps::WRITE | Caps::RENAME),
        "needs a writable file system"
    );
    assert_eq!(names(fs, root), [""; 0], "the test folder must be empty");
    folders(fs, root);
    contents(fs, root);
    awkward_names(fs, root);
    renaming(fs, root);
    missing_items(fs, root);
    attributes(fs, root);
    abandoned_streams(fs, root);
    parallel_use(fs, root);
    assert_eq!(names(fs, root), [""; 0], "the checks must clean up");
}

fn folders(fs: &dyn Vfs, root: &VPath) {
    let dir = root.child("folder");
    fs.create_dir(&dir).unwrap();
    assert_eq!(kind(fs.create_dir(&dir)), ErrorKind::AlreadyExists);
    assert_eq!(fs.stat(&dir).unwrap().kind, Kind::Dir);
    assert_eq!(fs.stat(&dir).unwrap().name, "folder");
    let inside = dir.child("inside");
    write(fs, &inside, WriteMode::CreateNew, b"x").unwrap();
    assert_eq!(kind(fs.remove_dir(&dir)), ErrorKind::NotEmpty);
    fs.remove_file(&inside).unwrap();
    assert_eq!(fs.list(&dir).unwrap(), []);
    fs.remove_dir(&dir).unwrap();
    assert_eq!(kind(fs.stat(&dir)), ErrorKind::NotFound);
}

fn contents(fs: &dyn Vfs, root: &VPath) {
    let file = root.child("data.bin");
    for len in [0, 1, 65_536, 3_000_001] {
        let data = pattern(len);
        write(fs, &file, WriteMode::Overwrite, &data).unwrap();
        assert_eq!(fs.stat(&file).unwrap().size, len as u64);
        assert!(
            read(fs, &file, 0).unwrap() == data,
            "{len} bytes came back different"
        );
    }
    let data = pattern(3_000_001);
    assert!(
        read(fs, &file, 2_000_000).unwrap() == data[2_000_000..],
        "wrong data after offset"
    );
    assert_eq!(
        kind(write(fs, &file, WriteMode::CreateNew, b"")),
        ErrorKind::AlreadyExists
    );

    write(fs, &file, WriteMode::Overwrite, b"short").unwrap();
    assert_eq!(
        read(fs, &file, 0).unwrap(),
        b"short",
        "old contents must be gone"
    );
    let appended = write(fs, &file, WriteMode::Append, b" and more");
    if fs.caps().has(Caps::WHOLE_FILES) {
        assert_eq!(kind(appended), ErrorKind::Unsupported);
        write(fs, &file, WriteMode::Overwrite, b"short and more").unwrap();
    } else {
        appended.unwrap();
    }
    assert_eq!(read(fs, &file, 0).unwrap(), b"short and more");
    let listed = fs.list(root).unwrap();
    assert_eq!(
        (listed.len(), listed[0].size, listed[0].kind),
        (1, 14, Kind::File)
    );
    fs.remove_file(&file).unwrap();
}

fn awkward_names(fs: &dyn Vfs, root: &VPath) {
    let mut expected = vec![
        " leading space",
        "#hash & ampersand; semicolon",
        "-dash",
        ".hidden",
        "100% (copy) [1]",
        "two  spaces.txt",
        "中文檔名 許功蓋.txt",
    ];
    expected.sort_unstable();
    for name in &expected {
        write(fs, &root.child(name), WriteMode::CreateNew, name.as_bytes()).unwrap();
    }
    assert_eq!(names(fs, root), expected);
    for name in &expected {
        assert_eq!(
            read(fs, &root.child(name), 0).unwrap(),
            name.as_bytes(),
            "{name:?}"
        );
        fs.remove_file(&root.child(name)).unwrap();
    }
    let dir = root.child("-資料夾 (新)");
    fs.create_dir(&dir).unwrap();
    write(fs, &dir.child("a"), WriteMode::CreateNew, b"").unwrap();
    assert_eq!(names(fs, &dir), ["a"]);
    fs.remove_file(&dir.child("a")).unwrap();
    fs.remove_dir(&dir).unwrap();
}

fn renaming(fs: &dyn Vfs, root: &VPath) {
    let (a, b, dir) = (root.child("a"), root.child("b"), root.child("dir"));
    write(fs, &a, WriteMode::CreateNew, b"a").unwrap();
    write(fs, &b, WriteMode::CreateNew, b"b").unwrap();
    assert_eq!(kind(fs.rename(&a, &b, false)), ErrorKind::AlreadyExists);
    assert_eq!(read(fs, &b, 0).unwrap(), b"b");
    fs.rename(&a, &b, true).unwrap();
    assert_eq!(
        (names(fs, root), read(fs, &b, 0).unwrap()),
        (vec!["b".into()], b"a".to_vec())
    );
    // Folders move with everything in them.
    fs.create_dir(&dir).unwrap();
    fs.rename(&b, &dir.child("moved"), false).unwrap();
    fs.rename(&dir, &root.child("dir2"), false).unwrap();
    assert_eq!(names(fs, &root.child("dir2")), ["moved"]);
    fs.remove_file(&root.child("dir2").child("moved")).unwrap();
    fs.remove_dir(&root.child("dir2")).unwrap();
}

fn missing_items(fs: &dyn Vfs, root: &VPath) {
    let missing = root.child("missing");
    assert_eq!(kind(fs.stat(&missing)), ErrorKind::NotFound);
    assert_eq!(kind(fs.list(&missing)), ErrorKind::NotFound);
    assert_eq!(kind(fs.open_read(&missing, 0)), ErrorKind::NotFound);
    assert_eq!(kind(fs.remove_file(&missing)), ErrorKind::NotFound);
    assert_eq!(kind(fs.remove_dir(&missing)), ErrorKind::NotFound);
    assert_eq!(
        kind(fs.rename(&missing, &root.child("x"), false)),
        ErrorKind::NotFound
    );
}

fn attributes(fs: &dyn Vfs, root: &VPath) {
    if fs.caps().has(Caps::SET_MODIFIED) {
        let file = root.child("dated");
        write(fs, &file, WriteMode::CreateNew, b"x").unwrap();
        let change = MetaChange {
            modified: Some(1_234_567_890_000),
            mode: None,
        };
        fs.set_meta(&file, &change).unwrap();
        assert_eq!(fs.stat(&file).unwrap().modified, change.modified);
        assert_eq!(fs.list(root).unwrap()[0].modified, change.modified);
        fs.remove_file(&file).unwrap();
    }
    if fs.caps().has(Caps::SPACE) {
        let space = fs.space(root).unwrap();
        assert!(space.total > 0 && space.free <= space.total, "{space:?}");
    }
}

fn abandoned_streams(fs: &dyn Vfs, root: &VPath) {
    let file = root.child("abandoned");
    write(fs, &file, WriteMode::CreateNew, &pattern(2_000_000)).unwrap();
    let mut stream = fs.open_read(&file, 0).unwrap();
    stream.read_exact(&mut [0; 1000]).unwrap();
    drop(stream);
    let options = WriteOptions::new(WriteMode::Overwrite);
    let mut stream = fs.open_write(&file, &options).unwrap();
    stream.write_all(&pattern(1000)).unwrap();
    drop(stream);
    // Whatever is left of the file, the file system still works.
    write(fs, &file, WriteMode::Overwrite, b"fine").unwrap();
    assert_eq!(read(fs, &file, 0).unwrap(), b"fine");
    fs.remove_file(&file).unwrap();
}

fn parallel_use(fs: &dyn Vfs, root: &VPath) {
    std::thread::scope(|scope| {
        for i in 0..4 {
            scope.spawn(move || {
                let file = root.child(&format!("parallel {i}"));
                let data = pattern(500_000 + i);
                write(fs, &file, WriteMode::CreateNew, &data).unwrap();
                fs.list(root).unwrap();
                assert!(read(fs, &file, 0).unwrap() == data, "threads got mixed up");
                fs.remove_file(&file).unwrap();
            });
        }
    });
}
