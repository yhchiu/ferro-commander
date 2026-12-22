//! Helpers for the tests of this crate.
#![allow(dead_code, reason = "not every test uses everything")]

use ferro_core::Location;
use ferro_vfs::*;
use std::{fs, path::Path, sync::Arc};
use tempfile::TempDir;

/// The local file system in the role of a server: slower paths have to be used,
/// and operations can be made to fail.
pub struct Remote {
    pub refuse: fn(&str, &VPath) -> Option<ErrorKind>,
}

impl Remote {
    pub fn working() -> Arc<dyn Vfs> {
        Self::refusing(|_, _| None)
    }

    pub fn refusing(refuse: fn(&str, &VPath) -> Option<ErrorKind>) -> Arc<dyn Vfs> {
        Arc::new(Self { refuse })
    }

    fn check(&self, operation: &str, path: &VPath) -> Result<LocalFs> {
        match (self.refuse)(operation, path) {
            Some(kind) => Err(VfsError::new(kind, format!("no {operation} today"))),
            None => Ok(LocalFs),
        }
    }
}

impl Vfs for Remote {
    fn label(&self) -> String {
        "remote://server.example".into()
    }
    fn caps(&self) -> Caps {
        Caps::WRITE | Caps::RENAME | Caps::SET_MODIFIED
    }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.check("list", dir)?.list(dir)
    }
    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.check("stat", path)?.stat(path)
    }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        self.check("read", path)?.open_read(path, offset)
    }
    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        self.check("write", path)?.open_write(path, options)
    }
    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.check("create_dir", path)?.create_dir(path)
    }
    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.check("remove", path)?.remove_file(path)
    }
    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.check("remove", path)?.remove_dir(path)
    }
    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        self.check("rename", from)?.rename(from, to, overwrite)
    }
    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        self.check("set_meta", path)?.set_meta(path, change)
    }
}

/// A temporary folder described and checked as text: one item per line, folders
/// end with a slash, contents of files follow `=`, targets of links `->`.
pub struct Tree(pub TempDir);

impl Tree {
    pub fn new(items: &str) -> Self {
        let tree = Self(tempfile::tempdir().unwrap());
        tree.add(items);
        tree
    }

    pub fn add(&self, items: &str) {
        for item in items.lines().map(str::trim).filter(|item| !item.is_empty()) {
            if let Some((name, data)) = item.split_once('=') {
                let path = self.0.path().join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, data).unwrap();
            } else if let Some((name, target)) = item.split_once("->") {
                let path = self.0.path().join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                #[cfg(unix)]
                std::os::unix::fs::symlink(target, path).unwrap();
                #[cfg(not(unix))]
                panic!("no links here: {path:?} to {target}");
            } else {
                fs::create_dir_all(self.0.path().join(item)).unwrap();
            }
        }
    }

    pub fn native(&self, name: &str) -> std::path::PathBuf {
        self.0.path().join(name)
    }

    pub fn path(&self, name: &str) -> VPath {
        LocalFs::from_native(self.0.path()).resolve(name)
    }

    pub fn local(&self) -> Location {
        Location::new(Arc::new(LocalFs), self.path(""))
    }

    pub fn text(&self) -> String {
        let mut lines = Vec::new();
        describe(self.0.path(), "", &mut lines);
        lines.sort();
        lines.join("\n")
    }

    /// Compares the contents with a description like the one for [`Tree::new`].
    #[track_caller]
    pub fn expect(&self, items: &str) {
        let mut lines: Vec<_> = items
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        lines.sort();
        assert_eq!(self.text(), lines.join("\n"));
    }

    pub fn set_time(&self, name: &str, seconds: i64) {
        let change = MetaChange {
            modified: Some(seconds * 1000),
            mode: None,
        };
        LocalFs.set_meta(&self.path(name), &change).unwrap();
    }
}

fn describe(dir: &Path, prefix: &str, lines: &mut Vec<String>) {
    let mut empty = true;
    for item in fs::read_dir(dir).unwrap() {
        let item = item.unwrap();
        empty = false;
        let name = format!("{prefix}{}", item.file_name().to_str().unwrap());
        let kind = item.file_type().unwrap();
        if kind.is_symlink() {
            let target = fs::read_link(item.path()).unwrap();
            lines.push(format!("{name}->{}", target.display()));
        } else if kind.is_dir() {
            describe(&item.path(), &format!("{name}/"), lines);
        } else {
            lines.push(format!(
                "{name}={}",
                fs::read_to_string(item.path()).unwrap()
            ));
        }
    }
    if empty && !prefix.is_empty() {
        lines.push(prefix.to_owned());
    }
}
