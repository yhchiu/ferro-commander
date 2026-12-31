//! Decides for the whole program. See `docs/adr/0011-room-for-temporary-files.md`.

use crate::{Room, left};
use ferro_vfs::{ErrorKind, LocalFs, Result, Shortage, Vfs, VfsError};
use std::{
    cell::RefCell,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

/// This part of a disk stays free, but not more than [`MOST_RESERVE`].
const RESERVE: u64 = 10;
const MOST_RESERVE: u64 = 2 << 30;
/// This part of what is free can be used if the folder is in memory.
const OF_MEMORY: u64 = 4;

/// What the settings say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    /// `None` for the usual one.
    pub folder: Option<PathBuf>,
    /// The most that all files together can take, in bytes.
    pub limit: Option<u64>,
}

/// What is known about the disk that a folder is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Disk {
    pub total: u64,
    pub free: u64,
    /// Nothing there ever gets to a disk.
    pub is_memory: bool,
}

impl Disk {
    fn of(folder: &Path) -> Result<Self> {
        let space = LocalFs.space(&LocalFs::from_native(folder))?;
        Ok(Self {
            total: space.total,
            free: space.free,
            is_memory: is_memory(folder),
        })
    }

    /// What has to stay free if temporary files take `used` bytes already.
    fn reserve(&self, used: u64) -> u64 {
        if self.is_memory {
            let ours = self.free.saturating_add(used) / OF_MEMORY;
            self.free.saturating_sub(ours.saturating_sub(used))
        } else {
            (self.total / RESERVE).min(MOST_RESERVE)
        }
    }
}

#[cfg(target_os = "linux")]
fn is_memory(folder: &Path) -> bool {
    // From <linux/magic.h>.
    const TMPFS: u64 = 0x0102_1994;
    const RAMFS: u64 = 0x8584_58f6;
    rustix::fs::statfs(folder).is_ok_and(|info| {
        #[allow(
            clippy::unnecessary_cast,
            reason = "the type of the field differs between targets"
        )]
        let kind = info.f_type as u64 & 0xffff_ffff;
        kind == TMPFS || kind == RAMFS
    })
}

#[cfg(not(target_os = "linux"))]
fn is_memory(_: &Path) -> bool {
    false
}

/// What the settings show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// The folder in which that of this program is, or would be.
    pub folder: PathBuf,
    pub is_memory: bool,
    /// Whether it is another one than the settings say, because that does not work.
    pub is_other: bool,
    /// How much temporary files take now.
    pub used: u64,
    pub free: u64,
    /// How much of that stays free.
    pub kept: u64,
    /// The most that all files together can take.
    pub limit: Option<u64>,
}

impl State {
    /// How much more can be written.
    pub fn left(&self) -> u64 {
        let of_disk = self.free.saturating_sub(self.kept);
        let limit = self.limit.unwrap_or(u64::MAX);
        of_disk.min(limit.saturating_sub(self.used))
    }
}

/// The folder of this program, in another one that it shares with others.
struct Home {
    around: PathBuf,
    path: PathBuf,
    /// Others leave the folder alone as long as this is open.
    lock: File,
}

#[derive(Default)]
struct Homes {
    /// The last one is in use. The others can still have files.
    all: Vec<Home>,
    /// What the choice was when the last one was made.
    wanted: Option<PathBuf>,
}

type Look = dyn Fn(&Path) -> Result<Disk> + Send + Sync;
type Help = dyn Fn() -> bool + Send + Sync;

/// What a store has said to somebody who asked for room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    ThereIsRoom,
    ThereIsNone(Shortage),
}

thread_local! {
    static LAST_ANSWER: RefCell<Option<Answer>> = const { RefCell::new(None) };
}

/// The folder and the limits for the temporary files of a program and its plugins.
///
/// Folders can be on a server that does not answer. Only those who write files wait for it,
/// not those who choose something or give room back.
pub struct Store {
    choice: Mutex<Choice>,
    homes: Mutex<Homes>,
    used: AtomicU64,
    /// Held while somebody looks whether something fits, and takes it.
    taking: Mutex<()>,
    look: Box<Look>,
    /// Makes room in the plugins.
    help: Mutex<Option<Arc<Help>>>,
    /// Where to go without a choice, beginning with the best.
    usual: Vec<PathBuf>,
}

impl Default for Store {
    fn default() -> Self {
        Self::new(usual(), Disk::of)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Store {
    fn new(
        usual: Vec<PathBuf>,
        look: impl Fn(&Path) -> Result<Disk> + Send + Sync + 'static,
    ) -> Self {
        Self {
            choice: Mutex::default(),
            homes: Mutex::default(),
            used: AtomicU64::new(0),
            taking: Mutex::default(),
            look: Box::new(look),
            help: Mutex::default(),
            usual,
        }
    }

    /// Whom to ask if there is no room, besides [`crate::make_room`]. It returns whether it
    /// has removed anything.
    pub fn set_help(&self, help: impl Fn() -> bool + Send + Sync + 'static) {
        *lock(&self.help) = Some(Arc::new(help));
    }

    /// The last answer that this thread got since somebody looked. So whoever calls a plugin
    /// learns that it goes on without a file, for which there was no room.
    pub fn last_answer() -> Option<Answer> {
        LAST_ANSWER.take()
    }

    /// The folder without a choice, if it works.
    pub fn usual(&self) -> &Path {
        self.usual.first().map_or(Path::new(""), |folder| folder)
    }

    /// What has been written already stays where it is.
    pub fn choose(&self, choice: Choice) {
        *lock(&self.choice) = choice;
    }

    pub fn state(&self) -> Result<State> {
        let Choice {
            folder: wanted,
            limit,
        } = lock(&self.choice).clone();
        let in_use = {
            let homes = lock(&self.homes);
            homes.in_use(&wanted).map(|home| home.around.clone())
        };
        let folder = match in_use {
            Some(folder) => folder,
            // The user may still be typing, so nothing is made that others can see.
            None => self.find(&wanted, |around| {
                tempfile::tempfile_in(around)?;
                Ok(around.to_owned())
            })?,
        };
        let disk = (self.look)(&folder)?;
        let used = self.used.load(Relaxed);
        Ok(State {
            is_memory: disk.is_memory,
            is_other: wanted.is_some_and(|wanted| wanted != folder),
            used,
            free: disk.free,
            kept: disk.reserve(used),
            limit,
            folder,
        })
    }

    /// Removes everything, because the program ends. Files that are still open can stay on
    /// Windows.
    pub fn close(&self) {
        for home in std::mem::take(&mut lock(&self.homes).all) {
            if let Err(error) = left::remove(&home.path, Some(home.lock)) {
                log::warn!("cannot remove {}: {error}", home.path.display());
            }
        }
    }

    /// Removes what programs have left that ended suddenly. That can take some time.
    pub fn clear_up(&self) {
        let mut folders: Vec<_> = lock(&self.choice).folder.clone().into_iter().collect();
        folders.extend_from_slice(&self.usual);
        for (index, folder) in folders.iter().enumerate() {
            if folder.is_absolute() && !folders[..index].contains(folder) {
                left::clear(folder);
            }
        }
    }

    /// The first folder that works.
    fn find<T>(
        &self,
        wanted: &Option<PathBuf>,
        mut attempt: impl FnMut(&Path) -> io::Result<T>,
    ) -> Result<T> {
        let mut failure = VfsError::from(ErrorKind::NotFound);
        for around in wanted.iter().chain(&self.usual) {
            // Anything else would depend on where the program was started.
            let result = match around.is_absolute() {
                true => attempt(around),
                false => Err(io::ErrorKind::InvalidInput.into()),
            };
            match result {
                Ok(result) => return Ok(result),
                Err(error) => {
                    let folder = around.display();
                    log::warn!("no temporary files can be in {folder}: {error}");
                    failure = error.into();
                }
            }
        }
        Err(failure)
    }

    fn make_room(&self) -> bool {
        // Nobody else has to wait meanwhile.
        let help = lock(&self.help).clone();
        crate::make_room() || help.is_some_and(|help| help())
    }

    /// Tries it until it works, or nothing is left that can go away.
    fn insist(&self, attempt: impl Fn() -> Result<()>) -> Result<()> {
        loop {
            let result = attempt();
            let shortage = match &result {
                Err(error) if error.kind == ErrorKind::NoSpace => error.shortage.as_deref(),
                _ => None,
            };
            if shortage.is_some() && self.make_room() {
                continue;
            }
            LAST_ANSWER.set(match shortage {
                Some(shortage) => Some(Answer::ThereIsNone(shortage.clone())),
                None => result.is_ok().then_some(Answer::ThereIsRoom),
            });
            return result;
        }
    }

    fn ask(&self, folder: &Path, bytes: u64, needed: Option<u64>) -> Result<()> {
        if bytes == 0 {
            return Ok(());
        }
        let limit = lock(&self.choice).limit;
        let disk = (self.look)(folder)?;
        let used = self.used.load(Relaxed);
        let kept = disk.reserve(used);
        let limit = limit.filter(|limit| used.saturating_add(bytes) > *limit);
        if limit.is_none() && bytes <= disk.free.saturating_sub(kept) {
            return Ok(());
        }
        let homes = lock(&self.homes);
        let home = homes.all.iter().find(|home| home.path == folder);
        let place = home.map_or(folder, |home| &home.around);
        let shortage = Shortage {
            place: place.display().to_string(),
            is_temporary: true,
            needed,
            free: Some(disk.free),
            kept: Some(kept),
            limit,
            ..Shortage::default()
        };
        let error = VfsError::new(ErrorKind::NoSpace, "no room for temporary files");
        Err(error.with_shortage(shortage))
    }
}

impl Homes {
    /// The folder that is there for this choice.
    fn in_use(&self, wanted: &Option<PathBuf>) -> Option<&Home> {
        let home = self.all.last().filter(|_| self.wanted == *wanted);
        // Some systems remove old files there, even if the program still runs.
        home.filter(|home| home.path.is_dir())
    }
}

impl Home {
    fn new(around: &Path) -> io::Result<Self> {
        #[cfg_attr(windows, expect(unused_mut))]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        let name = left::name();
        // A program that was killed can have had the same number.
        for number in 0..1000 {
            let path = around.join(match number {
                0 => name.clone(),
                _ => format!("{name}-{number}"),
            });
            match builder.create(&path) {
                Ok(()) => {
                    let lock = left::mark(&path).inspect_err(|_| {
                        let _ = left::remove(&path, None);
                    })?;
                    let around = around.to_owned();
                    return Ok(Self { around, path, lock });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }
}

/// Where temporary files go if nobody chooses another place.
#[cfg(unix)]
fn usual() -> Vec<PathBuf> {
    let chosen = std::env::var_os("TMPDIR").map(PathBuf::from);
    chosen.into_iter().chain(of_the_system(is_memory)).collect()
}

/// Many systems have `/tmp` in memory, where large files take what programs need.
#[cfg(unix)]
fn of_the_system(is_memory: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut folders = ["/tmp", "/var/tmp"].map(PathBuf::from);
    folders.sort_by_key(|folder| is_memory(folder));
    folders.into()
}

#[cfg(windows)]
fn usual() -> Vec<PathBuf> {
    vec![std::env::temp_dir()]
}

impl Room for Store {
    fn folder(&self) -> Result<PathBuf> {
        let wanted = lock(&self.choice).folder.clone();
        let mut homes = lock(&self.homes);
        if let Some(home) = homes.in_use(&wanted) {
            return Ok(home.path.clone());
        }
        homes.all.retain(|home| home.path.is_dir());
        // An earlier one is as good as a new one.
        let home = self.find(&wanted, |around| {
            let old = homes.all.iter().position(|home| home.around == *around);
            match old {
                Some(index) => Ok(homes.all.remove(index)),
                None => Home::new(around),
            }
        })?;
        let path = home.path.clone();
        homes.all.push(home);
        homes.wanted = wanted;
        Ok(path)
    }

    fn take(&self, folder: &Path, bytes: u64) -> Result<()> {
        self.insist(|| {
            let _one = lock(&self.taking);
            self.ask(folder, bytes, None)?;
            self.used.fetch_add(bytes, Relaxed);
            Ok(())
        })
    }

    fn check(&self, folder: &Path, bytes: u64) -> Result<()> {
        self.insist(|| self.ask(folder, bytes, Some(bytes)))
    }

    fn give_back(&self, bytes: u64) {
        let less = |used: u64| Some(used.saturating_sub(bytes));
        // Never fails, because there is always a new number.
        let _ = self.used.fetch_update(Relaxed, Relaxed, less);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    const GB: u64 = 1 << 30;

    /// Disks that say what the test wants.
    fn disks(usual: &[&Path], disk: Disk) -> (Store, Arc<Mutex<Disk>>) {
        let shared = Arc::new(Mutex::new(disk));
        let usual = usual.iter().map(|folder| folder.to_path_buf()).collect();
        let look = {
            let shared = shared.clone();
            move |_: &Path| Ok(*shared.lock().unwrap())
        };
        (Store::new(usual, look), shared)
    }

    fn disk(total: u64, free: u64) -> Disk {
        Disk {
            total,
            free,
            is_memory: false,
        }
    }

    fn left(store: &Store) -> u64 {
        store.state().unwrap().left()
    }

    fn shortage(result: Result<()>) -> Shortage {
        let error = result.unwrap_err();
        assert_eq!(error.kind, ErrorKind::NoSpace);
        *error.shortage.unwrap()
    }

    #[test]
    fn a_part_of_the_disk_stays_free() {
        let folder = tempfile::tempdir().unwrap();
        let (store, disk) = disks(&[folder.path()], disk(100 * GB, 10 * GB));
        let home = store.folder().unwrap();
        store.check(&home, 8 * GB).unwrap();
        assert_eq!(left(&store), 8 * GB);
        let shortage = shortage(store.check(&home, 8 * GB + 1));
        assert_eq!(shortage.place, folder.path().display().to_string());
        assert!(shortage.is_temporary);
        assert_eq!(shortage.needed, Some(8 * GB + 1));
        assert_eq!(shortage.free, Some(10 * GB));
        assert_eq!(shortage.kept, Some(2 * GB));
        assert_eq!(shortage.limit, None);
        // A tenth of a small one.
        *disk.lock().unwrap() = self::disk(500 << 20, 60 << 20);
        store.check(&home, 10 << 20).unwrap();
        store.check(&home, 11 << 20).unwrap_err();
        // More than what must stay is gone already.
        *disk.lock().unwrap() = self::disk(100 * GB, GB);
        store.check(&home, 1).unwrap_err();
        store.check(&home, 0).unwrap();
        assert_eq!(left(&store), 0);
    }

    #[test]
    fn a_quarter_of_the_memory_can_be_used() {
        let folder = tempfile::tempdir().unwrap();
        let memory = |free| Disk {
            is_memory: true,
            ..disk(8 * GB, free)
        };
        let (store, disk) = disks(&[folder.path()], memory(8 * GB));
        let home = store.folder().unwrap();
        store.take(&home, GB).unwrap();
        *disk.lock().unwrap() = memory(7 * GB);
        assert_eq!(left(&store), GB);
        store.take(&home, GB).unwrap();
        *disk.lock().unwrap() = memory(6 * GB);
        assert_eq!(shortage(store.take(&home, 1)).kept, Some(6 * GB));
        store.give_back(GB);
        *disk.lock().unwrap() = memory(7 * GB);
        store.take(&home, GB).unwrap();
    }

    #[test]
    fn others_make_room_if_there_is_none() {
        let folder = tempfile::tempdir().unwrap();
        let (store, _) = disks(&[folder.path()], disk(100 * GB, 90 * GB));
        let store = Arc::new(store);
        store.choose(Choice {
            limit: Some(5 * GB),
            ..Choice::default()
        });
        let home = store.folder().unwrap();
        store.take(&home, 5 * GB).unwrap();
        assert_eq!(Store::last_answer(), Some(Answer::ThereIsRoom));
        assert_eq!(Store::last_answer(), None);
        // Two of the files can go away.
        let left = Arc::new(Mutex::new(vec![GB, 2 * GB]));
        let help = {
            let (store, left) = (Arc::downgrade(&store), left.clone());
            move || match (store.upgrade(), left.lock().unwrap().pop()) {
                (Some(store), Some(bytes)) => {
                    store.give_back(bytes);
                    true
                }
                _ => false,
            }
        };
        store.set_help(help);
        store.take(&home, GB).unwrap();
        assert_eq!(*left.lock().unwrap(), [GB], "one was enough");
        store.check(&home, 2 * GB).unwrap();
        assert!(left.lock().unwrap().is_empty());
        let shortage = shortage(store.check(&home, 3 * GB));
        let answer = Store::last_answer();
        assert_eq!(answer, Some(Answer::ThereIsNone(shortage)));
        assert_eq!(store.state().unwrap().used, 3 * GB);
    }

    #[test]
    fn the_limit_counts_for_all_files() {
        let folder = tempfile::tempdir().unwrap();
        let (store, _) = disks(&[folder.path()], disk(100 * GB, 90 * GB));
        store.choose(Choice {
            limit: Some(3 * GB),
            ..Choice::default()
        });
        let home = store.folder().unwrap();
        store.take(&home, 2 * GB).unwrap();
        assert_eq!(shortage(store.take(&home, 2 * GB)).limit, Some(3 * GB));
        store.take(&home, GB).unwrap();
        assert_eq!(left(&store), 0);
        store.give_back(2 * GB);
        store.take(&home, 2 * GB).unwrap();
        // A lower limit than what is there already.
        store.choose(Choice {
            limit: Some(GB),
            ..Choice::default()
        });
        assert_eq!(left(&store), 0);
        store.choose(Choice::default());
        assert_eq!(store.state().unwrap().used, 3 * GB);
        assert_eq!(left(&store), 88 * GB);
    }

    #[test]
    fn the_first_folder_that_works_is_used() {
        let folder = tempfile::tempdir().unwrap();
        let [first, second, chosen] = ["first", "second", "chosen"].map(|name| {
            let path = folder.path().join(name);
            fs::create_dir(&path).unwrap();
            path
        });
        let missing = folder.path().join("missing");
        let usual = [&*missing, &*first, &*second];
        let (store, _) = disks(&usual, disk(100 * GB, 90 * GB));
        // To look at it changes nothing.
        assert_eq!(store.state().unwrap().folder, first);
        assert_eq!(fs::read_dir(&first).unwrap().count(), 0);
        let home = store.folder().unwrap();
        assert_eq!(home.parent(), Some(&*first));
        assert_eq!(store.folder().unwrap(), home);
        assert!(!store.state().unwrap().is_other);

        let choose = |folder: &Path| {
            store.choose(Choice {
                folder: Some(folder.to_owned()),
                limit: None,
            });
        };
        choose(&chosen);
        let other = store.folder().unwrap();
        assert_eq!(other.parent(), Some(&*chosen));
        assert!(home.exists(), "there may still be files");
        choose(&missing);
        assert_eq!(store.folder().unwrap(), home);
        assert!(store.state().unwrap().is_other);
        choose(&chosen);
        assert_eq!(store.folder().unwrap(), other);
        assert!(!store.state().unwrap().is_other);

        // Something else has cleaned up. Older versions of Windows do not allow that.
        let is_gone = fs::remove_dir_all(&other).is_ok();
        assert!(is_gone || cfg!(windows));
        let other = store.folder().unwrap();
        assert!(other.exists());

        fs::write(other.join("a"), "a").unwrap();
        store.close();
        assert!(!home.exists() && !other.exists());
    }

    #[test]
    fn nothing_works() {
        let folder = tempfile::tempdir().unwrap();
        let missing = folder.path().join("missing");
        let (store, _) = disks(&[&missing], disk(100 * GB, 90 * GB));
        assert_eq!(store.folder().unwrap_err().kind, ErrorKind::NotFound);
        store.choose(Choice {
            folder: Some("somewhere".into()),
            limit: None,
        });
        assert!(store.folder().is_err());
        assert!(store.state().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn nobody_else_can_look_into_it() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let (store, _) = disks(&[folder.path()], disk(100 * GB, 90 * GB));
        let mode = fs::metadata(store.folder().unwrap()).unwrap();
        assert_eq!(mode.permissions().mode() & 0o777, 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn disks_are_better_than_memory() {
        let folders = |in_memory: &'static [&str]| {
            of_the_system(|folder| in_memory.iter().any(|other| folder == Path::new(other)))
        };
        let [tmp, var] = ["/tmp", "/var/tmp"].map(PathBuf::from);
        assert_eq!(folders(&[]), [&*tmp, &*var]);
        assert_eq!(folders(&["/tmp"]), [&*var, &*tmp]);
        assert_eq!(folders(&["/tmp", "/var/tmp"]), [tmp, var]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn memory_is_recognised() {
        if Path::new("/dev/shm").exists() {
            assert!(is_memory(Path::new("/dev/shm")));
        }
        assert!(!is_memory(Path::new("/proc")));
        assert!(!is_memory(Path::new("/not/there")));
    }

    #[test]
    fn real_disks_are_looked_at() {
        let store = Store::default();
        let state = store.state().unwrap();
        assert!(state.folder.is_dir());
        assert_eq!(state.used, 0);
        store.close();
    }
}
