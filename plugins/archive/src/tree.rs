//! The folders in an archive, which only has a list of paths.

use ferro_plugin::vfs::{Entry, ErrorKind, Kind, Result, VPath, VfsError};
use indexmap::IndexMap;
use std::sync::Arc;

/// Links that are followed at most, in case that they lead in a circle.
const LINKS: u32 = 40;
/// Items that fit into memory for sure. The file could be made to have any number.
pub const ITEMS: usize = 2_000_000;
/// Folders inside of each other. No system can create that many.
const DEPTH: usize = 1000;

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Content {
    #[default]
    Folder,
    /// A file, with a number that the format knows it by.
    File(usize),
    /// A symbolic link to this path.
    Link(String),
    /// The same file as the one with this path.
    Same(String),
    /// A device or something else that is no use outside of the archive.
    Other,
}

/// What an archive tells about an item.
#[derive(Debug, Clone, Default)]
pub struct Item {
    pub content: Content,
    pub size: u64,
    /// Milliseconds since the Unix epoch.
    pub modified: Option<i64>,
    pub mode: Option<u32>,
    pub is_hidden: bool,
    pub is_readonly: bool,
    /// These two are milliseconds since the Unix epoch as well.
    pub created: Option<i64>,
    pub accessed: Option<i64>,
    /// Names, or numbers if there are no names.
    pub owner: Option<Arc<str>>,
    pub group: Option<Arc<str>>,
    /// Those of Windows.
    pub attributes: Option<u32>,
    /// Whether the archive has the file as it is.
    pub is_stored: bool,
}

#[derive(Default)]
struct Node {
    item: Item,
    /// The folder that it is in.
    parent: usize,
    /// What is in the folder, in the order of the archive.
    names: IndexMap<Box<str>, usize>,
}

/// Every item has a place, which is a number that stays the same.
pub struct Tree(Vec<Node>);

/// The place of the top folder.
pub const TOP: usize = 0;

fn too_many() -> VfsError {
    let text = "there are too many files and folders";
    VfsError::new(ErrorKind::Unsupported, text)
}

impl Tree {
    pub fn new() -> Self {
        Self(vec![Node::default()])
    }

    /// Adds an item. Whatever the path says, it ends up in the archive: `..` and a slash
    /// at the beginning have no meaning. The last one with the same path counts. Returns
    /// its place.
    pub fn add(&mut self, path: &str, item: Item) -> Result<usize> {
        let mut place = 0;
        for (depth, name) in path.split('/').enumerate() {
            let name = name.replace('\0', "");
            if matches!(name.as_str(), "" | "." | "..") {
                continue;
            }
            if depth > DEPTH || self.0.len() > ITEMS {
                return Err(too_many());
            }
            // Something with items in it is a folder.
            self.0[place].item.content = Content::Folder;
            let next = self.0.len();
            let name = name.into_boxed_str();
            let parent = place;
            place = *self.0[place].names.entry(name).or_insert(next);
            if place == next {
                self.0.push(Node {
                    parent,
                    ..Node::default()
                });
            }
        }
        let node = &mut self.0[place];
        if place != TOP && (item.content == Content::Folder || node.names.is_empty()) {
            node.item = item;
        }
        Ok(place)
    }

    pub fn item(&self, place: usize) -> &Item {
        &self.0[place].item
    }

    pub fn item_mut(&mut self, place: usize) -> &mut Item {
        &mut self.0[place].item
    }

    /// What is in a folder: names and places.
    pub fn children(&self, folder: usize) -> impl ExactSizeIterator<Item = (&str, usize)> {
        let names = self.0[folder].names.iter();
        names.map(|(name, place)| (&**name, *place))
    }

    pub fn child(&self, folder: usize, name: &str) -> Option<usize> {
        self.0[folder].names.get(name).copied()
    }

    /// Puts a new item into a folder, which has nothing with this name.
    pub fn insert(&mut self, folder: usize, name: &str, item: Item) -> Result<usize> {
        let place = self.0.len();
        if place > ITEMS {
            return Err(too_many());
        }
        self.0.push(Node {
            item,
            ..Node::default()
        });
        self.attach(folder, name, place);
        Ok(place)
    }

    /// Puts something into a folder that was taken away from another one.
    pub fn attach(&mut self, folder: usize, name: &str, place: usize) {
        self.0[place].parent = folder;
        self.0[folder].names.insert(name.into(), place);
    }

    /// Takes something with this name away, with everything in it.
    pub fn detach(&mut self, place: usize, name: &str) {
        let parent = self.0[place].parent;
        self.0[parent].names.swap_remove(name);
    }

    /// Whether a place is in a folder, or this folder itself.
    pub fn is_below(&self, folder: usize, mut place: usize) -> bool {
        while place != folder && place != TOP {
            place = self.0[place].parent;
        }
        place == folder
    }

    /// The path of something, without a slash at the beginning.
    pub fn path(&self, mut place: usize) -> String {
        let mut names = Vec::new();
        while place != TOP {
            let parent = self.0[place].parent;
            let mut siblings = self.children(parent);
            names.extend(siblings.find(|(_, other)| *other == place).map(|it| it.0));
            place = parent;
        }
        names.reverse();
        names.join("/")
    }

    pub fn set_meta(&mut self, path: &VPath, modified: i64, mode: Option<u32>) -> Result<()> {
        let place = self.find(path, false).ok_or(ErrorKind::NotFound)?;
        let item = &mut self.0[place].item;
        item.modified = Some(modified);
        item.mode = mode;
        Ok(())
    }

    /// Gives other names of a file its contents. To be called after the last item.
    pub fn connect(&mut self) {
        for index in 0..self.0.len() {
            let mut source = index;
            for _ in 0..LINKS {
                let Content::Same(path) = &self.0[source].item.content else {
                    break;
                };
                match self.find(&VPath::new(path), false) {
                    Some(found) => source = found,
                    None => break,
                }
            }
            if source != index {
                let (content, size) = match &self.0[source].item {
                    Item {
                        content: content @ Content::File(_),
                        size,
                        ..
                    } => (content.clone(), *size),
                    _ => (Content::Other, 0),
                };
                let item = &mut self.0[index].item;
                (item.content, item.size) = (content, size);
            }
        }
    }

    /// Goes on from the last of `places`, each of which is in the one before.
    fn walk(
        &self,
        places: &mut Vec<usize>,
        path: &str,
        follow_last: bool,
        links: &mut u32,
    ) -> Option<()> {
        let mut segments = path.split('/').filter(|name| !matches!(*name, "" | "."));
        let mut next = segments.next();
        while let Some(name) = next {
            next = segments.next();
            if name == ".." {
                places.pop();
                places.last()?;
                continue;
            }
            let place = *self.0[*places.last()?].names.get(name)?;
            match &self.0[place].item.content {
                Content::Link(target) if next.is_some() || follow_last => {
                    // Outside of the archive nobody knows what is there.
                    *links = links.checked_sub(1).filter(|_| !target.starts_with('/'))?;
                    self.walk(places, target, true, links)?;
                }
                _ => places.push(place),
            }
        }
        Some(())
    }

    fn places(&self, path: &VPath, follow_last: bool) -> Option<Vec<usize>> {
        let mut places = vec![0];
        self.walk(&mut places, path.as_str(), follow_last, &mut { LINKS })?;
        Some(places)
    }

    /// The place of whatever has this path.
    pub fn find(&self, path: &VPath, follow_last: bool) -> Option<usize> {
        self.places(path, follow_last)?.pop()
    }

    /// Describes something in the folder that `places` lead to.
    fn entry(&self, places: &[usize], name: &str, place: usize) -> Entry {
        let item = &self.0[place].item;
        let (kind, link_target) = match &item.content {
            Content::Folder => (Kind::Dir, None),
            Content::File(_) => (Kind::File, None),
            Content::Link(target) => {
                let mut places = places.to_vec();
                let end = self
                    .walk(&mut places, name, true, &mut { LINKS })
                    .and_then(|()| places.pop());
                let is_folder = end.is_some_and(|end| self.0[end].item.content == Content::Folder);
                let kind = if is_folder {
                    Kind::LinkToDir
                } else {
                    Kind::LinkToFile
                };
                (kind, Some(target.clone()))
            }
            Content::Same(_) | Content::Other => (Kind::Other, None),
        };
        let entry = Entry::new(name, kind);
        Entry {
            size: item.size,
            modified: item.modified,
            mode: item.mode,
            hidden: item.is_hidden || entry.hidden,
            readonly: item.is_readonly,
            link_target,
            created: item.created,
            accessed: item.accessed,
            owner: item.owner.clone(),
            group: item.group.clone(),
            attributes: item.attributes,
            stored: item.is_stored && kind == Kind::File,
            ..entry
        }
    }

    /// The place of a folder. Links are followed.
    pub fn folder(&self, path: &VPath) -> Result<usize> {
        let place = self.find(path, true).ok_or(ErrorKind::NotFound)?;
        match self.0[place].item.content {
            Content::Folder => Ok(place),
            _ => Err(ErrorKind::NotADirectory.into()),
        }
    }

    pub fn list(&self, folder: &VPath) -> Result<Vec<Entry>> {
        let places = self.places(folder, true).ok_or(ErrorKind::NotFound)?;
        let node = places.last().map(|place| &self.0[*place]);
        let node = node.filter(|node| node.item.content == Content::Folder);
        let names = node.ok_or(ErrorKind::NotADirectory)?.names.iter();
        Ok(names
            .map(|(name, place)| self.entry(&places, name, *place))
            .collect())
    }

    pub fn stat(&self, path: &VPath) -> Result<Entry> {
        let mut places = self.places(path, false).ok_or(ErrorKind::NotFound)?;
        let place = places.pop().ok_or(ErrorKind::NotFound)?;
        Ok(self.entry(&places, path.name().unwrap_or("/"), place))
    }

    /// The number of a file. Links are followed.
    pub fn file(&self, path: &VPath) -> Result<usize> {
        let place = self.find(path, true).ok_or(ErrorKind::NotFound)?;
        match self.0[place].item.content {
            Content::File(number) => Ok(number),
            Content::Folder => Err(ErrorKind::IsADirectory.into()),
            _ => Err(VfsError::new(
                ErrorKind::Unsupported,
                "this is neither a file nor a folder",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(items: &[(&str, Content)]) -> Tree {
        let mut tree = Tree::new();
        for (path, content) in items {
            let item = Item {
                content: content.clone(),
                size: 5,
                ..Item::default()
            };
            tree.add(path, item).unwrap();
        }
        tree.connect();
        tree
    }

    fn names(tree: &Tree, folder: &str) -> Vec<String> {
        let entries = tree.list(&VPath::new(folder)).unwrap();
        entries.into_iter().map(|entry| entry.name).collect()
    }

    fn link(target: &str) -> Content {
        Content::Link(target.into())
    }

    #[test]
    fn nothing_gets_out_of_the_archive() {
        let tree = tree(&[
            ("../../etc/passwd", Content::File(1)),
            ("/etc/shadow", Content::File(2)),
            ("a/../../b", Content::File(3)),
            ("./c/./d//e", Content::File(4)),
            ("..", Content::Folder),
            ("/", Content::File(5)),
        ]);
        assert_eq!(names(&tree, "/"), ["etc", "a", "c"]);
        assert_eq!(names(&tree, "/etc"), ["passwd", "shadow"]);
        assert_eq!(names(&tree, "/a"), ["b"]);
        assert_eq!(names(&tree, "/c/d"), ["e"]);
    }

    #[test]
    fn folders_are_not_endless() {
        let mut tree = Tree::new();
        let error = tree.add(&"a/".repeat(5000), Item::default()).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unsupported);
        tree.add(&"b/".repeat(500), Item::default()).unwrap();
    }

    #[test]
    fn missing_folders_are_added_and_the_last_item_counts() {
        let tree = tree(&[
            ("a/b/c", Content::File(1)),
            ("a/b", Content::Folder),
            ("a/b/c", Content::File(2)),
            // A file cannot have items in it.
            ("x", Content::File(3)),
            ("x/y", Content::File(4)),
            ("a", Content::File(5)),
        ]);
        assert_eq!(tree.file(&VPath::new("/a/b/c")).unwrap(), 2);
        assert_eq!(names(&tree, "/"), ["a", "x"]);
        assert_eq!(names(&tree, "/x"), ["y"]);
        let kind = |path| tree.file(&VPath::new(path)).unwrap_err().kind;
        assert_eq!(kind("/a"), ErrorKind::IsADirectory);
        assert_eq!(kind("/b"), ErrorKind::NotFound);
        let error = tree.list(&VPath::new("/a/b/c")).unwrap_err();
        assert_eq!(error.kind, ErrorKind::NotADirectory);
    }

    #[test]
    fn links_are_followed_inside_of_the_archive_only() {
        let tree = tree(&[
            ("lib/real.so.1", Content::File(1)),
            ("lib/real.so", link("real.so.1")),
            ("bin", link("./lib")),
            ("sub/up", link("../lib/real.so")),
            ("out", link("../../etc/passwd")),
            ("root", link("/etc")),
            ("circle", link("circle")),
            ("one", link("two/x")),
            ("two", link("one")),
        ]);
        let stat = |path| tree.stat(&VPath::new(path)).unwrap();
        assert_eq!(stat("/bin").kind, Kind::LinkToDir);
        assert_eq!(stat("/bin").link_target.as_deref(), Some("./lib"));
        assert_eq!(names(&tree, "/bin"), ["real.so.1", "real.so"]);
        for path in ["/bin/real.so", "/sub/up", "/lib/real.so"] {
            assert_eq!(tree.file(&VPath::new(path)).unwrap(), 1, "{path}");
            assert_eq!(stat(path).kind, Kind::LinkToFile, "{path}");
        }
        for path in ["/out", "/root", "/circle", "/one", "/two"] {
            assert_eq!(stat(path).kind, Kind::LinkToFile, "{path}");
            assert!(tree.file(&VPath::new(path)).is_err(), "{path}");
        }
        let listed = tree.list(&VPath::root()).unwrap();
        assert_eq!(listed[1], stat("/bin"));
    }

    #[test]
    fn other_names_of_a_file_are_files() {
        let same = |path: &str| Content::Same(path.into());
        let tree = tree(&[
            ("second", same("first")),
            ("third", same("./second")),
            ("first", Content::File(7)),
            ("lost", same("nowhere")),
            ("folder", Content::Folder),
            ("wrong", same("folder")),
            ("itself", same("itself")),
        ]);
        for path in ["/first", "/second", "/third"] {
            assert_eq!(tree.file(&VPath::new(path)).unwrap(), 7, "{path}");
            let entry = tree.stat(&VPath::new(path)).unwrap();
            assert_eq!((entry.kind, entry.size), (Kind::File, 5));
        }
        for path in ["/lost", "/wrong", "/itself"] {
            assert_eq!(tree.stat(&VPath::new(path)).unwrap().kind, Kind::Other);
        }
    }
}
