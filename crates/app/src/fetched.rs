//! Copies of files that other programs open.
//!
//! Other programs cannot read from servers or archives, so a job copies such a file to a
//! folder for it alone. These copies are temporary files, so they count like all others.
//! If there is no room for others, those go away that no program uses.

use crate::system;
use ferro_temporary::{Counted, Folder, Spare, Store};
use ferro_vfs::*;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime},
};

/// How long a copy stays after it was opened. Large programs take long to start, and the user
/// may have to choose one first.
const STARTING: Duration = Duration::from_secs(300);

/// Tells versions of a file on this computer apart.
pub type Version = (u64, Option<SystemTime>);

/// Some programs take the file away for a moment to write a new one.
pub fn version(file: &Path) -> Option<Version> {
    let found = fs::metadata(file).ok()?;
    Some((found.len(), found.modified().ok()))
}

/// The folder for one file, as the job that copies it sees it. It goes away when this is
/// dropped.
pub struct Fetched {
    folder: Folder,
    store: Arc<Store>,
    copy: Mutex<Option<Copy>>,
    starting: Duration,
}

/// What the job left in the folder.
struct Copy {
    file: PathBuf,
    /// What it was when it was the same as the original.
    same: Version,
    /// When another program got it for the last time.
    opened: Instant,
}

impl Copy {
    /// Whether it can go away. It must not if it has changes that are nowhere else.
    fn is_unused(&self, starting: Duration) -> bool {
        self.opened.elapsed() >= starting && version(&self.file) == Some(self.same)
    }
}

impl Fetched {
    pub fn new(store: Arc<Store>) -> Result<Self> {
        Ok(Self {
            folder: Folder::new()?,
            store,
            copy: Mutex::default(),
            starting: STARTING,
        })
    }

    pub fn path(&self) -> &Path {
        self.folder.path()
    }

    fn copy(&self) -> MutexGuard<'_, Option<Copy>> {
        self.copy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The file is the same as the original if it still is what it was then. Nobody has to
    /// change it if that would get lost.
    pub fn is_same(&self, file: &Path, same: Version, is_fixed: bool) {
        if is_fixed {
            system::prevent_changes(file);
        }
        *self.copy() = Some(Copy {
            file: file.to_owned(),
            same,
            opened: Instant::now(),
        });
    }

    /// Whether another program has changed it since.
    pub fn is_changed(&self) -> bool {
        let copy = self.copy();
        let now = copy.as_ref().and_then(|copy| version(&copy.file));
        now.is_some() && now != copy.as_ref().map(|copy| copy.same)
    }

    /// Returns the file for another program, unless it had to make room.
    pub fn open(&self) -> Option<PathBuf> {
        let mut copy = self.copy();
        let copy = copy.as_mut().filter(|copy| copy.file.exists())?;
        copy.opened = Instant::now();
        Some(copy.file.clone())
    }
}

/// Only the file goes away. If a program has read it and writes it again later, it finds the
/// folder, and the user is asked about the changes like always.
impl Spare for Fetched {
    fn last_use(&self) -> Option<Instant> {
        let copy = self.copy.try_lock().ok()?;
        let copy = copy.as_ref()?;
        copy.is_unused(self.starting).then_some(copy.opened)
    }

    fn give_up(&self) -> bool {
        // Nobody can open it meanwhile.
        let Ok(copy) = self.copy.try_lock() else {
            return false;
        };
        let copy = copy.as_ref();
        let Some(Copy { file, .. }) = copy.filter(|copy| copy.is_unused(self.starting)) else {
            return false;
        };
        if system::is_open(file) {
            return false;
        }
        #[cfg(windows)]
        let is_fixed = fs::metadata(file).is_ok_and(|found| found.permissions().readonly());
        #[cfg(windows)]
        system::allow_changes(file);
        match fs::remove_file(file) {
            Ok(()) => {
                self.folder.forget();
                true
            }
            Err(error) => {
                log::info!("{}: {error}", file.display());
                #[cfg(windows)]
                if is_fixed {
                    system::prevent_changes(file);
                }
                false
            }
        }
    }
}

/// Windows does not remove files that cannot be changed.
#[cfg(windows)]
impl Drop for Fetched {
    fn drop(&mut self) {
        if let Some(copy) = &*self.copy() {
            system::allow_changes(&copy.file);
        }
    }
}

struct Stream(Counted<Box<dyn WriteStream>>);

impl Write for Stream {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl WriteStream for Stream {
    fn finish(self: Box<Self>) -> Result<()> {
        self.0.into_inner().finish()
    }
}

impl Vfs for Fetched {
    fn label(&self) -> String {
        LocalFs.label()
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

    fn open_check(&self, path: &VPath) -> Result<ReadStream> {
        LocalFs.open_check(path)
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        let stream = LocalFs.open_write(path, options)?;
        if options.mode != WriteMode::Append {
            // Only one file is ever here, and it begins again.
            self.folder.forget();
        }
        Ok(Box::new(Stream(self.folder.counted(stream))))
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

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        LocalFs.set_meta(path, change)
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        LocalFs.create_symlink(path, target)
    }

    /// What temporary files can take, so that the job asks before it copies too much.
    fn space(&self, path: &VPath) -> Result<Space> {
        Ok(Space {
            free: self.store.state()?.left(),
            ..LocalFs.space(path)?
        })
    }

    fn sync(&self, path: &VPath) -> Result<()> {
        LocalFs.sync(path)
    }

    fn native_path(&self, path: &VPath) -> Option<PathBuf> {
        LocalFs.native_path(path)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A copy that nobody has used for a while.
    pub fn unused(name: &str, text: &str, is_fixed: bool) -> (Arc<Fetched>, PathBuf) {
        let mut fetched = Fetched::new(Arc::default()).unwrap();
        fetched.starting = Duration::ZERO;
        let file = fetched.path().join(name);
        fs::write(&file, text).unwrap();
        fetched.is_same(&file, version(&file).unwrap(), is_fixed);
        (Arc::new(fetched), file)
    }

    #[test]
    fn copies_make_room_if_nobody_needs_them() {
        for is_fixed in [false, true] {
            let (fetched, file) = unused("a.txt", "text", is_fixed);
            assert!(fetched.last_use().is_some());
            // Somebody has it open.
            let open = fs::File::open(&file).unwrap();
            if cfg!(target_os = "linux") {
                assert!(!fetched.give_up());
                assert_eq!(fs::read_to_string(&file).unwrap(), "text");
            }
            drop(open);
            assert!(fetched.give_up());
            assert!(!file.exists() && fetched.open().is_none());
            // Whoever has read it before can still save it.
            fs::write(&file, "text and more").unwrap();
            assert!(fetched.is_changed());
        }
    }

    #[test]
    fn copies_with_changes_stay() {
        let (fetched, file) = unused("a.txt", "text", false);
        fs::write(&file, "changed").unwrap();
        assert!(fetched.is_changed());
        assert!(fetched.last_use().is_none() && !fetched.give_up());
        assert_eq!(fs::read_to_string(&file).unwrap(), "changed");
        // They are on the server now.
        fetched.is_same(&file, version(&file).unwrap(), false);
        assert!(!fetched.is_changed() && fetched.give_up());
    }

    #[test]
    fn programs_have_time_to_start() {
        let fetched = Fetched::new(Arc::default()).unwrap();
        // There is nothing yet.
        assert!(fetched.last_use().is_none() && !fetched.give_up());
        let file = fetched.path().join("a.txt");
        fs::write(&file, "text").unwrap();
        fetched.is_same(&file, version(&file).unwrap(), false);
        assert!(fetched.last_use().is_none() && !fetched.give_up());
        assert_eq!(fetched.open(), Some(file));
    }
}
