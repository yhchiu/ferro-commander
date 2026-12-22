use ferro_vfs::{Caps, VPath, Vfs};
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
}

/// Whether both are the same file system, so that files can be renamed from one
/// to the other.
pub(crate) fn same_fs(a: &Arc<dyn Vfs>, b: &Arc<dyn Vfs>) -> bool {
    Arc::ptr_eq(a, b) || (a.caps().has(Caps::LOCAL) && b.caps().has(Caps::LOCAL))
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
