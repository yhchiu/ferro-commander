//! What a tab lists: the items of its folder, or items from anywhere in a file
//! system.

use ferro_core::{Location, sort::Listed};
use ferro_vfs::{Caps, Entry, ErrorKind, Result, VPath};
use std::{borrow::Cow, collections::HashMap, ops::Deref, sync::Arc};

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
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Folder, Self::Folder) => true,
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
    pub fn list(&self, base: &Location) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        match self {
            Self::Folder => add(&mut items, base, &base.path, base.fs.list(&base.path)?),
            Self::Places(paths) => {
                let mut folders: HashMap<VPath, Vec<&VPath>> = HashMap::new();
                for path in paths.iter() {
                    if let Some(folder) = path.parent() {
                        folders.entry(folder).or_default().push(path);
                    }
                }
                for (folder, paths) in folders {
                    let entries = find(base, &folder, &paths)?;
                    add(&mut items, base, &folder, entries);
                }
            }
        }
        Ok(items)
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
            let names: std::collections::HashSet<_> =
                paths.iter().filter_map(|path| path.name()).collect();
            entries.retain(|entry| names.contains(entry.name.as_str()));
            Ok(entries)
        }
        Err(error) if is_gone(error.kind) => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

/// Adds the items of a folder.
fn add(items: &mut Vec<Item>, base: &Location, folder: &VPath, entries: Vec<Entry>) {
    let folder = (*folder != base.path).then(|| {
        let text = match folder.relative_to(&base.path) {
            Some(text) => text.to_owned(),
            None => folder.as_str().trim_end_matches('/').to_owned(),
        };
        let path = folder.clone();
        Arc::new(Folder { path, text })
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
    use ferro_vfs::LocalFs;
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
        let mut items = Source::Places(Arc::new(paths)).list(&base).unwrap();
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
}
