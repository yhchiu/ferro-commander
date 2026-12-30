use ferro_vfs::{Caps, Entry, VPath, Vfs};
use std::{fmt, sync::Arc};

/// A path in a file system: enough to address a file anywhere.
#[derive(Clone)]
pub struct Location {
    pub fs: Arc<dyn Vfs>,
    pub path: VPath,
}

impl Location {
    pub fn new(fs: Arc<dyn Vfs>, path: VPath) -> Self {
        Self { fs, path }
    }

    pub fn child(&self, name: &str) -> Self {
        Self::new(self.fs.clone(), self.path.child(name))
    }

    /// The file whose contents this is a part of, such as an archive.
    pub fn file(&self) -> Option<Self> {
        self.fs.origin().map(|(fs, path)| Self::new(fs, path))
    }

    /// Whether this is `other`, or in it.
    pub fn is_in(&self, other: &Self) -> bool {
        self.path.starts_with(&other.path) && same_fs(&self.fs, &other.fs)
    }

    /// Whether reading this file, which `entry` describes, can begin at any place. If not,
    /// it goes through everything that comes before.
    pub fn can_jump(&self, entry: &Entry) -> bool {
        entry.stored || self.fs.origin().is_none()
    }

    /// The archive that this is in, or this itself if it is in none. If an archive is in
    /// another one, this is the outer one.
    pub fn outermost(&self) -> Self {
        let mut place = self.clone();
        while let Some(file) = place.file() {
            place = file;
        }
        place
    }

    /// The folder that this is in, and the name in it. What is at the top of an archive
    /// is in the folder of the archive.
    pub fn above(&self) -> Option<(Self, String)> {
        match (self.path.parent(), self.path.name()) {
            (Some(folder), Some(name)) => {
                Some((Self::new(self.fs.clone(), folder), name.to_owned()))
            }
            _ => self.file()?.above(),
        }
    }
}

/// Whether both are the same file system, so that files can be renamed from one
/// to the other.
pub(crate) fn same_fs(a: &Arc<dyn Vfs>, b: &Arc<dyn Vfs>) -> bool {
    Arc::ptr_eq(a, b) || (a.caps().has(Caps::LOCAL) && b.caps().has(Caps::LOCAL))
}

/// Whether links from one file system make sense in the other. Those on a server lead
/// nowhere elsewhere, but the links of an archive belong to the files in it.
pub(crate) fn keeps_links(from: &Arc<dyn Vfs>, to: &Arc<dyn Vfs>) -> bool {
    let has_archive = from.origin().is_some() || to.origin().is_some();
    to.caps().has(Caps::SYMLINK) && (same_fs(from, to) || has_archive)
}

impl PartialEq for Location {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path && same_fs(&self.fs, &other.fs)
    }
}

impl fmt::Debug for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.fs.label(), self.path)
    }
}
