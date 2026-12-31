//! Finding files that are there more than once.

use crate::{
    Location,
    online::{Consent, Missing},
    pattern::{Names, Pattern},
    streams::{read, read_full, unless},
    walk::walk,
};
use ferro_memory::{Doing, doing};
use ferro_vfs::{Entry, ErrorKind, Kind, Result, VPath};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::ControlFlow,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

/// How much of a file to read at first. Most files that are different differ early.
const START: usize = 64 << 10;
const BLOCK: usize = 1 << 20;

/// Which files to compare, and how.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub name: Pattern,
    pub min_size: Option<u64>,
    /// Whether to leave out hidden files, and what is in hidden folders.
    pub skip_hidden: bool,
    /// Folders to leave out with everything in them.
    pub skip: Names,
    /// Whether only files with the same name can be duplicates. Case makes no difference.
    pub same_name: bool,
    /// Whether files of the same size count without looking into them.
    pub size_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    pub path: VPath,
    pub entry: Entry,
}

/// Files that are the same, in the order of their folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub size: u64,
    pub copies: Vec<Copy>,
}

#[derive(Debug, Clone, Default)]
pub struct Status {
    /// What is being looked at.
    pub current: Option<VPath>,
    pub folders: u64,
    /// Files that match the query.
    pub files: u64,
    /// Other names of files that are in the list already.
    pub links: u64,
    /// Folders and files that could not be read.
    pub unreadable: u64,
    /// For comparing contents.
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// Files that may be the same, but are only online. The search waits until somebody
    /// says whether to fetch them, see [`Search::fetch`].
    pub missing: Option<Missing>,
    /// Files that were not compared, because they are only online.
    pub left_out: u64,
    pub over: bool,
}

#[derive(Default)]
struct Shared {
    found: Vec<Group>,
    status: Status,
}

/// A running search for duplicates. Dropping it stops it.
pub struct Search {
    shared: Arc<Mutex<Shared>>,
    consent: Arc<Consent>,
    stop: Arc<AtomicBool>,
}

impl Search {
    /// Starts looking in `place`. `notify` is called when it is over.
    pub fn start(place: Location, query: Query, notify: impl Fn() + Send + 'static) -> Self {
        let search = Self {
            shared: Arc::default(),
            consent: Arc::default(),
            stop: Arc::default(),
        };
        let seeker = Seeker {
            place,
            query,
            shared: search.shared.clone(),
            consent: search.consent.clone(),
            stop: search.stop.clone(),
        };
        std::thread::spawn(move || {
            let _busy = doing(Doing::Searching);
            let _ = seeker.look();
            seeker.note(|status| status.over = true);
            notify();
        });
        search
    }

    /// Takes what was found since the last call. The largest files come first.
    pub fn take(&self) -> Vec<Group> {
        std::mem::take(&mut lock(&self.shared).found)
    }

    pub fn status(&self) -> Status {
        let missing = self.consent.question();
        Status {
            missing,
            ..lock(&self.shared).status.clone()
        }
    }

    /// Says whether to fetch the files that are only online. Otherwise they are not
    /// compared.
    pub fn fetch(&self, may_fetch: bool) {
        self.consent.answer(may_fetch);
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.consent.stop();
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Seeker {
    place: Location,
    query: Query,
    shared: Arc<Mutex<Shared>>,
    consent: Arc<Consent>,
    stop: Arc<AtomicBool>,
}

/// The seeker was stopped.
struct Stopped;

impl Seeker {
    fn note(&self, change: impl FnOnce(&mut Status)) {
        change(&mut lock(&self.shared).status);
    }

    fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn checkpoint(&self) -> Result<(), Stopped> {
        match self.is_stopped() {
            true => Err(Stopped),
            false => Ok(()),
        }
    }

    fn look(&self) -> Result<(), Stopped> {
        let groups = self.candidates()?.into_iter().rev();
        let groups = groups.map(|((size, _), copies)| Group { size, copies });
        let mut groups: Vec<_> = groups.collect();
        // Several names of one file are no waste of space, and reading it once is enough.
        for group in &mut groups {
            self.checkpoint()?;
            self.remove_links(&mut group.copies);
        }
        groups.retain(|group| group.copies.len() > 1);
        if !self.query.size_only {
            self.ask_to_fetch(&mut groups)?;
            let sizes = groups.iter();
            let sizes = sizes.map(|group| group.size * group.copies.len() as u64);
            let total = sizes.sum();
            self.note(|status| status.bytes_total = total);
        }
        for Group { size, copies } in groups {
            let same = match self.query.size_only {
                true => vec![copies],
                false => self.compare(size, copies)?,
            };
            let found = same.into_iter();
            let found = found.filter(|copies| copies.len() > 1);
            let found = found.map(|copies| Group { size, copies });
            lock(&self.shared).found.extend(found);
        }
        Ok(())
    }

    /// Takes out the files that are only online, unless they may be fetched.
    fn ask_to_fetch(&self, groups: &mut Vec<Group>) -> Result<(), Stopped> {
        let files = groups.iter().flat_map(|group| &group.copies);
        let missing: Missing = files.map(|copy| &copy.entry).collect();
        if missing.is_empty() || self.consent.ask(missing, &self.stop) {
            return self.checkpoint();
        }
        self.checkpoint()?;
        for group in &mut *groups {
            group.copies.retain(|copy| !copy.entry.online_only);
        }
        groups.retain(|group| group.copies.len() > 1);
        self.note(|status| status.left_out = missing.files);
        Ok(())
    }

    /// Files that may be the same, by their size and maybe their name.
    fn candidates(&self) -> Result<BTreeMap<(u64, String), Vec<Copy>>, Stopped> {
        let query = &self.query;
        let is_skipped = |entry: &Entry| {
            query.skip_hidden && entry.hidden
                || entry.kind == Kind::Dir && query.skip.have(&entry.name)
        };
        // Without contents, there is nothing to be the same.
        let min_size = query.min_size.unwrap_or(0).max(1);
        let mut files = BTreeMap::<_, Vec<_>>::new();
        let Location { fs, path } = &self.place;
        let enter = |entry: &Entry| !is_skipped(entry);
        walk(&**fs, path, usize::MAX, enter, |folder, listing| {
            self.note(|status| {
                status.current = Some(folder.clone());
                status.folders += 1;
                status.unreadable += u64::from(listing.is_err());
            });
            for entry in listing.unwrap_or_default() {
                let is_wanted = entry.kind == Kind::File
                    && entry.size >= min_size
                    && !is_skipped(&entry)
                    && query.name.matches(&entry.name);
                if !is_wanted {
                    continue;
                }
                self.note(|status| status.files += 1);
                let name = match query.same_name {
                    true => entry.name.to_lowercase(),
                    false => String::new(),
                };
                let path = folder.child(&entry.name);
                let same = files.entry((entry.size, name)).or_default();
                same.push(Copy { path, entry });
            }
            match self.checkpoint() {
                Ok(()) => ControlFlow::Continue(()),
                Err(Stopped) => ControlFlow::Break(()),
            }
        });
        self.checkpoint()?;
        files.retain(|_, copies| copies.len() > 1);
        Ok(files)
    }

    fn remove_links(&self, copies: &mut Vec<Copy>) {
        let fs = &self.place.fs;
        let mut seen = HashSet::new();
        let before = copies.len();
        copies.retain(|copy| {
            if copy.entry.online_only {
                // Even a look at such a file might fetch it.
                return true;
            }
            let identity = fs.native_path(&copy.path);
            let identity = identity.and_then(|path| identity_of(&path));
            // Whoever does not know has to count it.
            identity.is_none_or(|identity| seen.insert(identity))
        });
        let links = (before - copies.len()) as u64;
        self.note(|status| status.links += links);
    }

    /// Divides files of the same size by their contents.
    fn compare(&self, size: u64, copies: Vec<Copy>) -> Result<Vec<Vec<Copy>>, Stopped> {
        let mut groups = vec![copies];
        if size > START as u64 {
            groups = self.divide(size, groups, |file| self.start_of(file))?;
        }
        self.divide(size, groups, |file| self.digest(file))
    }

    /// Divides groups further by what `look` finds in the files.
    fn divide(
        &self,
        size: u64,
        groups: Vec<Vec<Copy>>,
        look: impl Fn(&Copy) -> Result<blake3::Hash>,
    ) -> Result<Vec<Vec<Copy>>, Stopped> {
        let mut divided = Vec::new();
        for group in groups {
            if group.len() < 2 {
                self.note(|status| status.bytes_done += size);
                continue;
            }
            let mut order = Vec::new();
            let mut same = HashMap::<_, Vec<_>>::new();
            for copy in group {
                self.checkpoint()?;
                let mut before = 0;
                self.note(|status| {
                    status.current = Some(copy.path.clone());
                    before = status.bytes_done;
                });
                match look(&copy) {
                    Ok(hash) => {
                        let same = same.entry(hash).or_default();
                        if same.is_empty() {
                            order.push(hash);
                        }
                        same.push(copy);
                    }
                    Err(error) if error.kind == ErrorKind::Cancelled => return Err(Stopped),
                    Err(_) => self.note(|status| {
                        status.unreadable += 1;
                        status.bytes_done = before + size;
                    }),
                }
            }
            divided.extend(order.into_iter().filter_map(|hash| same.remove(&hash)));
        }
        Ok(divided)
    }

    fn start_of(&self, file: &Copy) -> Result<blake3::Hash> {
        let mut data = vec![0; START];
        let mut reader = self.place.fs.open_read(&file.path, 0)?;
        let count = read_full(&mut reader, &mut data, &mut unless(|| self.is_stopped()))?;
        Ok(blake3::hash(&data[..count]))
    }

    fn digest(&self, file: &Copy) -> Result<blake3::Hash> {
        let mut reader = self.place.fs.open_read(&file.path, 0)?;
        let mut data = vec![0; BLOCK];
        let mut hasher = blake3::Hasher::new();
        loop {
            self.checkpoint().map_err(|Stopped| ErrorKind::Cancelled)?;
            match read(&mut reader, &mut data, &mut unless(|| self.is_stopped()))? {
                0 => return Ok(hasher.finalize()),
                count => {
                    hasher.update(&data[..count]);
                    self.note(|status| status.bytes_done += count as u64);
                }
            }
        }
    }
}

/// What all names of a file on this computer have in common, and no other file has.
#[cfg(unix)]
fn identity_of(path: &std::path::Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let found = path.symlink_metadata().ok()?;
    Some((found.dev(), found.ino()))
}

#[cfg(windows)]
fn identity_of(path: &std::path::Path) -> Option<(u64, u64)> {
    let file = std::fs::File::open(path).ok()?;
    let found = winapi_util::file::information(file).ok()?;
    Some((found.volume_serial_number(), found.file_index()))
}
