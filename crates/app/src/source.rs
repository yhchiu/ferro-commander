//! What a tab lists: the items of its folder, or items from anywhere in a file
//! system.

use ferro_core::{Location, sort::Listed, walk};
use ferro_vfs::{Caps, Entry, ErrorKind, Kind, Need, Result, VPath};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    ops::{ControlFlow, Deref},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

/// An item in a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    entry: Entry,
    /// Where the item is, unless it is in the folder of the tab.
    folder: Option<Arc<Folder>>,
}

#[derive(Debug, PartialEq, Eq)]
struct Folder {
    path: VPath,
    /// The path as seen from the folder of the tab.
    text: String,
    /// Whether it or a folder around it is hidden.
    is_hidden: bool,
}

impl Item {
    /// What tells the item from all others in the list: its path as seen from
    /// the folder of the tab. For items of that folder this is the name.
    pub fn key(&self) -> Cow<'_, str> {
        match &self.folder {
            None => Cow::Borrowed(&self.entry.name),
            Some(folder) => Cow::Owned(format!("{}/{}", folder.text, self.entry.name)),
        }
    }

    pub fn has_key(&self, key: &str) -> bool {
        match &self.folder {
            None => self.entry.name == key,
            Some(folder) => key
                .strip_suffix(self.entry.name.as_str())
                .and_then(|rest| rest.strip_suffix('/'))
                .is_some_and(|rest| rest == folder.text),
        }
    }

    /// Whether to leave the item out if hidden files are not shown.
    pub fn is_hidden(&self) -> bool {
        self.entry.hidden || self.folder.as_ref().is_some_and(|folder| folder.is_hidden)
    }

    /// The folder that the item is in. `base` is the folder of the tab.
    pub fn holder(&self, base: &Location) -> Location {
        match &self.folder {
            None => base.clone(),
            Some(folder) => Location::new(base.fs.clone(), folder.path.clone()),
        }
    }
}

impl Deref for Item {
    type Target = Entry;

    fn deref(&self) -> &Entry {
        &self.entry
    }
}

impl From<Item> for Entry {
    fn from(item: Item) -> Self {
        item.entry
    }
}

impl Listed for Item {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn folder(&self) -> &str {
        self.folder.as_ref().map_or("", |folder| &folder.text)
    }
}

/// Where the items of a list come from.
#[derive(Clone)]
pub enum Source {
    /// The folder of the tab.
    Folder,
    /// Items that were found in some way. Those that are gone are left out.
    Places(Arc<Vec<VPath>>),
    /// Everything below the folder except for the folders.
    Below,
}

/// What another thread tells while it reads a list, and is told.
#[derive(Default)]
pub struct Progress {
    is_unwanted: Arc<AtomicBool>,
    /// Items so far.
    items: AtomicUsize,
    /// Folders that could not be read.
    unreadable: AtomicUsize,
}

impl Progress {
    /// The list is not needed anymore.
    pub fn stop(&self) {
        self.is_unwanted.store(true, Ordering::Relaxed);
    }

    pub fn items(&self) -> usize {
        self.items.load(Ordering::Relaxed)
    }

    pub fn unreadable(&self) -> usize {
        self.unreadable.load(Ordering::Relaxed)
    }
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Folder, Self::Folder) | (Self::Below, Self::Below) => true,
            (Self::Places(a), Self::Places(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Source {
    /// Whether the items can be in different folders.
    pub fn is_mixed(&self) -> bool {
        !matches!(self, Self::Folder)
    }

    /// Finds items again whose path has changed.
    pub fn follow(&mut self, moves: &[(VPath, VPath)]) {
        let Self::Places(places) = self else { return };
        let new = places.iter().map(|path| follow(path.clone(), moves));
        let new: Vec<_> = new.collect();
        if new != **places {
            *places = Arc::new(new);
        }
    }

    /// Reads the items. `base` is the folder of the tab.
    pub fn list(&self, base: &Location, progress: &Progress) -> Result<Vec<Item>> {
        base.fs.prepare(Need::Names, &progress.is_unwanted)?;
        let mut items = Vec::new();
        match self {
            Self::Folder => add(
                &mut items,
                base,
                &base.path,
                base.fs.list(&base.path)?,
                false,
            ),
            Self::Places(paths) => {
                let mut folders: HashMap<VPath, Vec<&VPath>> = HashMap::new();
                for path in paths.iter() {
                    if let Some(folder) = path.parent() {
                        folders.entry(folder).or_default().push(path);
                    }
                }
                for (folder, paths) in folders {
                    let entries = find(base, &folder, &paths)?;
                    // Whoever found them did so on purpose.
                    add(&mut items, base, &folder, entries, false);
                }
            }
            Self::Below => return below(base, progress),
        }
        Ok(items)
    }
}

/// Reads all files below a folder. Links to folders are not followed.
fn below(base: &Location, progress: &Progress) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    let mut hidden = HashSet::new();
    let mut failure = None;
    let everything = |_: &Entry| true;
    walk(
        &*base.fs,
        &base.path,
        usize::MAX,
        everything,
        |dir, listing| {
            if progress.is_unwanted.load(Ordering::Relaxed) {
                failure = Some(ErrorKind::Cancelled.into());
                return ControlFlow::Break(());
            }
            let mut entries = match listing {
                Ok(entries) => entries,
                Err(error) if *dir == base.path => {
                    failure = Some(error);
                    return ControlFlow::Break(());
                }
                Err(error) => {
                    log::warn!("{dir}: {error}");
                    progress.unreadable.fetch_add(1, Ordering::Relaxed);
                    return ControlFlow::Continue(());
                }
            };
            let is_hidden = hidden.contains(dir);
            entries.retain(|entry| {
                let is_folder = entry.kind == Kind::Dir;
                if is_folder && (is_hidden || entry.hidden) {
                    hidden.insert(dir.child(&entry.name));
                }
                !is_folder
            });
            add(&mut items, base, dir, entries, is_hidden);
            progress.items.store(items.len(), Ordering::Relaxed);
            ControlFlow::Continue(())
        },
    );
    match failure {
        Some(error) => Err(error),
        None => Ok(items),
    }
}

/// Where something is after renaming. Folders come after what is in them.
pub fn follow(path: VPath, moves: &[(VPath, VPath)]) -> VPath {
    moves.iter().fold(path, |path, (from, to)| {
        path.moved(from, to).unwrap_or(path)
    })
}

/// Reads some items of a folder.
fn find(base: &Location, folder: &VPath, paths: &[&VPath]) -> Result<Vec<Entry>> {
    let is_gone = |kind| {
        use ErrorKind::{NotADirectory, NotFound, PermissionDenied};
        matches!(kind, NotFound | NotADirectory | PermissionDenied)
    };
    if base.fs.caps().has(Caps::LOCAL) {
        // The folder can have many more items than those that are wanted.
        let entries = paths.iter().map(|path| base.fs.stat(path));
        return entries
            .filter(|entry| !entry.as_ref().is_err_and(|error| is_gone(error.kind)))
            .collect();
    }
    // Asking a server once is much faster than asking for every item.
    match base.fs.list(folder) {
        Ok(mut entries) => {
            let names: HashSet<_> = paths.iter().filter_map(|path| path.name()).collect();
            entries.retain(|entry| names.contains(entry.name.as_str()));
            Ok(entries)
        }
        Err(error) if is_gone(error.kind) => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

/// Adds the items of a folder.
fn add(
    items: &mut Vec<Item>,
    base: &Location,
    folder: &VPath,
    entries: Vec<Entry>,
    is_hidden: bool,
) {
    let folder = (*folder != base.path).then(|| {
        let text = match folder.relative_to(&base.path) {
            Some(text) => text.to_owned(),
            None => folder.as_str().trim_end_matches('/').to_owned(),
        };
        let path = folder.clone();
        Arc::new(Folder {
            path,
            text,
            is_hidden,
        })
    });
    items.extend(entries.into_iter().map(|entry| Item {
        entry,
        folder: folder.clone(),
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::local;
    use ferro_vfs::{LocalFs, Vfs, WriteOptions, WriteStream};
    use std::fs;

    #[test]
    fn items_know_where_they_are() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir_all(folder.path().join("base/sub/inner")).unwrap();
        for name in ["base/a", "base/sub/a", "base/sub/inner/a", "a"] {
            fs::write(folder.path().join(name), name).unwrap();
        }
        let top = local(LocalFs::from_native(folder.path()));
        let base = top.child("base");
        let paths = ["a", "sub/a", "sub/inner/a", "sub/inner", "gone/b", "../a"];
        let paths = paths.map(|path| base.path.resolve(path)).to_vec();
        let source = Source::Places(Arc::new(paths));
        let mut items = source.list(&base, &Progress::default()).unwrap();
        items.sort_by_key(|item| item.key().into_owned());

        let outside = format!("{}/a", top.path.as_str());
        let keys: Vec<_> = items.iter().map(Item::key).collect();
        assert_eq!(keys, [&*outside, "a", "sub/a", "sub/inner", "sub/inner/a"]);
        for item in &items {
            let place = item.holder(&base).child(&item.name);
            assert_eq!(place.path, base.path.resolve(&item.key()));
            assert!(item.has_key(&item.key()));
        }
        assert_eq!(items[2].folder(), "sub");
        assert!(!items[2].has_key("a") && !items[1].has_key("sub/a"));
        assert!(!items[2].has_key("ssub/a") && !items[2].has_key("suba"));
    }

    /// Folders in folders without an end. Each has ten files, a folder that
    /// cannot be read, and a hidden folder.
    struct Endless {
        depth: usize,
    }

    impl Vfs for Endless {
        fn label(&self) -> String {
            "endless".into()
        }
        fn caps(&self) -> Caps {
            Caps::default()
        }
        fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
            if dir.name() == Some("locked") {
                return Err(ErrorKind::PermissionDenied.into());
            }
            let files = (0..10).map(|number| Entry::new(format!("{number}"), Kind::File));
            let mut entries: Vec<_> = files.collect();
            if dir.segments().count() < self.depth {
                let folders = ["deeper", "locked", ".hidden"];
                entries.extend(folders.map(|name| Entry::new(name, Kind::Dir)));
            }
            Ok(entries)
        }
        fn stat(&self, _: &VPath) -> Result<Entry> {
            Err(ErrorKind::Unsupported.into())
        }
        fn open_read(&self, _: &VPath, _: u64) -> Result<ferro_vfs::ReadStream> {
            Err(ErrorKind::Unsupported.into())
        }
        fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
            Err(ErrorKind::Unsupported.into())
        }
        fn create_dir(&self, _: &VPath) -> Result<()> {
            Err(ErrorKind::Unsupported.into())
        }
        fn remove_file(&self, _: &VPath) -> Result<()> {
            Err(ErrorKind::Unsupported.into())
        }
        fn remove_dir(&self, _: &VPath) -> Result<()> {
            Err(ErrorKind::Unsupported.into())
        }
        fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
            Err(ErrorKind::Unsupported.into())
        }
    }

    #[test]
    fn all_files_below_a_folder_are_listed() {
        let base = Location::new(Arc::new(Endless { depth: 2 }), VPath::root());
        let progress = Progress::default();
        let items = Source::Below.list(&base, &progress).unwrap();
        // The root, two folders in it that can be read, and two in each of them
        assert_eq!(items.len(), 70);
        assert_eq!(progress.items(), 70);
        assert_eq!(progress.unreadable(), 3);
        assert!(items.iter().all(|item| item.kind == Kind::File));
        let shown = items.iter().filter(|item| !item.is_hidden());
        let mut folders: Vec<_> = shown.map(Item::folder).collect();
        folders.dedup();
        assert_eq!(folders, ["", "deeper", "deeper/deeper"]);

        let locked = base.child("locked");
        let error = Source::Below.list(&locked, &progress).unwrap_err();
        assert_eq!(error.kind, ErrorKind::PermissionDenied);
    }

    #[test]
    fn a_list_that_nobody_wants_is_given_up() {
        let fs = Arc::new(Endless { depth: usize::MAX });
        let base = Location::new(fs, VPath::root());
        let progress = Arc::new(Progress::default());
        let told = progress.clone();
        let reading = std::thread::spawn(move || Source::Below.list(&base, &told));
        while progress.items() < 1000 {
            std::thread::yield_now();
        }
        progress.stop();
        let error = reading.join().unwrap().unwrap_err();
        assert_eq!(error.kind, ErrorKind::Cancelled);
    }
}
