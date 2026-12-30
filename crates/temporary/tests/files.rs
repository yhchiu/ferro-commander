//! Files that ask somebody for room.

use ferro_temporary::{Folder, Room, TemporaryFile, install};
use ferro_vfs::{ErrorKind, Result, VfsError};
use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
};

/// Has room for some bytes.
struct Narrow {
    folder: PathBuf,
    room: AtomicU64,
    used: AtomicU64,
    asked: AtomicUsize,
}

impl Room for Narrow {
    fn folder(&self) -> Result<PathBuf> {
        Ok(self.folder.clone())
    }

    fn take(&self, folder: &Path, bytes: u64) -> Result<()> {
        self.asked.fetch_add(1, Relaxed);
        self.check(folder, bytes)?;
        self.used.fetch_add(bytes, Relaxed);
        Ok(())
    }

    fn check(&self, folder: &Path, bytes: u64) -> Result<()> {
        assert_eq!(folder, self.folder);
        let fits = self.used.load(Relaxed) + bytes <= self.room.load(Relaxed);
        fits.then_some(()).ok_or(ErrorKind::NoSpace.into())
    }

    fn give_back(&self, bytes: u64) {
        let before = self.used.fetch_sub(bytes, Relaxed);
        assert!(before >= bytes, "more than was taken");
    }
}

/// The one who decides is the same for the whole process, so there is one test at a time.
fn with_room(bytes: u64, test: impl FnOnce(&Narrow)) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|error| error.into_inner());
    let folder = tempfile::tempdir().unwrap();
    let narrow = Arc::new(Narrow {
        folder: folder.path().to_owned(),
        room: AtomicU64::new(bytes),
        used: AtomicU64::new(0),
        asked: AtomicUsize::new(0),
    });
    install(narrow.clone());
    test(&narrow);
    assert_eq!(narrow.used.load(Relaxed), 0, "something did not go back");
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
}

fn kind(error: std::io::Error) -> ErrorKind {
    VfsError::from(error).kind
}

#[test]
fn contents_can_be_read_and_changed_anywhere() {
    with_room(1 << 30, |_| {
        let mut file = TemporaryFile::new().unwrap();
        assert!(file.is_empty());
        file.write_all(b"0123456789").unwrap();
        file.seek(SeekFrom::Start(2)).unwrap();
        file.write_all(b"ab").unwrap();
        assert_eq!(file.len(), 10);
        let mut data = [0; 3];
        assert_eq!(file.read_at(&mut data, 1).unwrap(), 3);
        assert_eq!(&data, b"1ab");
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        assert_eq!(text, "456789");
        assert_eq!(file.seek(SeekFrom::End(-1)).unwrap(), 9);
        assert_eq!(file.seek(SeekFrom::Current(-4)).unwrap(), 5);
        assert!(file.seek(SeekFrom::Current(-6)).is_err());
        file.set_len(5).unwrap();
        file.write_all(b"xy").unwrap();
        file.rewind().unwrap();
        text.clear();
        file.read_to_string(&mut text).unwrap();
        assert_eq!(text, "01ab4xy");
    });
}

#[test]
fn a_file_ends_where_the_room_does() {
    with_room(10 << 20, |narrow| {
        let mut file = TemporaryFile::new().unwrap();
        file.expect(10 << 20).unwrap();
        file.expect((10 << 20) + 1).unwrap_err();
        let piece = vec![7; 100_000];
        let error = loop {
            if let Err(error) = file.write_all(&piece) {
                break error;
            }
        };
        assert_eq!(kind(error), ErrorKind::NoSpace);
        // Everything up to the last piece that fits.
        assert_eq!(file.len(), (10 << 20) / 100_000 * 100_000);
        assert!(narrow.used.load(Relaxed) <= 10 << 20);
        file.expect(file.len()).unwrap();
        file.set_len(1000).unwrap();
        file.settle();
        assert_eq!(narrow.used.load(Relaxed), 1000);
        file.seek(SeekFrom::End(0)).unwrap();
        file.write_all(&piece).unwrap();
    });
}

#[test]
fn large_files_ask_rarely() {
    with_room(u64::MAX / 2, |narrow| {
        let mut file = TemporaryFile::new().unwrap();
        // This leaves a hole, so nothing large is on the disk.
        for step in 0..1000 {
            file.seek(SeekFrom::Start(step << 20)).unwrap();
            file.write_all(b"a").unwrap();
        }
        let asked = narrow.asked.load(Relaxed);
        assert!((15..40).contains(&asked), "asked {asked} times");
    });
}

#[test]
fn files_share_the_room() {
    with_room(1 << 20, |_| {
        let mut first = TemporaryFile::new().unwrap();
        let mut second = TemporaryFile::new().unwrap();
        first.write_all(&vec![1; 600 << 10]).unwrap();
        let error = second.write_all(&vec![2; 600 << 10]).unwrap_err();
        assert_eq!(kind(error), ErrorKind::NoSpace);
        drop(first);
        second.write_all(&vec![2; 600 << 10]).unwrap();
        let folder = Folder::new().unwrap();
        let mut target = folder.counted(Vec::new());
        target.write_all(&vec![3; 600 << 10]).unwrap_err();
        drop(second);
        target.write_all(&vec![3; 600 << 10]).unwrap();
        assert_eq!(target.into_inner().len(), 600 << 10);
        folder.expect(424 << 10).unwrap();
        folder.expect((424 << 10) + 1).unwrap_err();
    });
}

#[test]
fn a_folder_has_files_with_names() {
    with_room(3 << 20, |_| {
        let folder = Folder::new().unwrap();
        folder.expect(4 << 20).unwrap_err();
        let mut file = folder.create("a.rar").unwrap();
        file.write_all(&vec![1; 2 << 20]).unwrap();
        folder.expect(1 << 20).unwrap();
        folder.expect(2 << 20).unwrap_err();
        let path = folder.path().join("a.rar");
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 2 << 20);
        let mut other = folder.create("b.rar").unwrap();
        let error = other.write_all(&vec![1; 2 << 20]).unwrap_err();
        assert_eq!(kind(error), ErrorKind::NoSpace);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode();
            assert_eq!(mode(&path) & 0o777, 0o600);
            assert_eq!(mode(folder.path()) & 0o777, 0o700);
        }
        folder.forget();
        folder.expect(3 << 20).unwrap();
        other.write_all(&vec![1; 2 << 20]).unwrap();
        drop((file, other));
        drop(folder);
        assert!(!path.exists());
    });
}
