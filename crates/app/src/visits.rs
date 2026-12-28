//! Where the user has been: folders, and files that were looked at.

use ferro_core::Location;
use ferro_vfs::{Caps, VPath, names};
use serde::{Deserialize, Serialize};

/// As many folders and as many files are remembered.
const LIMIT: usize = 200;

/// A folder or a file.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Visit {
    /// What the server is called in addresses. Empty for this computer.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub server: String,
    /// The number of the server if it was saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<u64>,
    /// Archives are written like folders.
    pub path: VPath,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_in_archive: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_file: bool,
}

impl Visit {
    pub fn new(place: &Location, is_file: bool) -> Self {
        let Some(archive) = place.file() else {
            let is_local = place.fs.caps().has(Caps::LOCAL);
            let server = match is_local {
                true => String::new(),
                false => place.fs.label(),
            };
            return Self {
                server,
                path: place.path.clone(),
                is_file,
                ..Self::default()
            };
        };
        let outside = Self::new(&archive, is_file);
        let inside = place.path.relative_to(&VPath::root()).unwrap_or_default();
        Self {
            path: outside.path.resolve(inside),
            is_in_archive: true,
            ..outside
        }
    }

    /// Whether this is its path, maybe only written in another way.
    pub fn has_path(&self, path: &VPath) -> bool {
        let (own, path) = (self.path.as_str(), path.as_str());
        match cfg!(windows) && self.server.is_empty() {
            true => own.eq_ignore_ascii_case(path),
            false => own == path,
        }
    }

    pub fn is_same(&self, other: &Self) -> bool {
        self.server == other.server && self.has_path(&other.path)
    }

    pub fn is_at(&self, place: &Location) -> bool {
        self.is_same(&Self::new(place, false))
    }

    /// The folder to open, and what to look for there.
    pub fn folder(&self) -> (VPath, Option<String>) {
        match self.path.parent().filter(|_| self.is_file) {
            Some(folder) => (folder, self.path.name().map(str::to_owned)),
            None => (self.path.clone(), None),
        }
    }

    /// What the user reads: the name, and the folder that it is in.
    pub fn words(&self) -> (String, String) {
        match (self.path.name(), self.path.parent()) {
            (Some(name), Some(folder)) => (names::display(name).into_owned(), self.show(&folder)),
            _ => (self.address(), String::new()),
        }
    }

    /// All of it.
    pub fn address(&self) -> String {
        self.show(&self.path)
    }

    fn show(&self, path: &VPath) -> String {
        match self.server.is_empty() {
            true => ferro_vfs::LocalFs::show(path),
            false => self.server.clone() + &names::display(path.as_str()),
        }
    }
}

/// The newest ones come first.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Visits {
    pub list: Vec<Visit>,
}

impl Visits {
    pub fn add(&mut self, visit: Visit) {
        let is_same = |old: &Visit| old.path == visit.path && old.server == visit.server;
        self.list.retain(|old| !is_same(old));
        let is_file = visit.is_file;
        self.list.insert(0, visit);
        let mut count = 0;
        self.list.retain(|old| {
            count += usize::from(old.is_file == is_file);
            old.is_file != is_file || count <= LIMIT
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::local;

    fn visit(path: &str, is_file: bool) -> Visit {
        Visit::new(&local(VPath::new(path)), is_file)
    }

    #[test]
    fn the_last_ones_come_first_and_only_once() {
        let mut visits = Visits::default();
        for path in ["/a", "/b", "/a/c", "/a"] {
            visits.add(visit(path, false));
        }
        visits.add(visit("/b/x.txt", true));
        let paths: Vec<_> = visits.list.iter().map(|old| old.path.as_str()).collect();
        assert_eq!(paths, ["/b/x.txt", "/a", "/a/c", "/b"]);
        // Many files do not push folders out.
        for number in 0..2 * LIMIT {
            visits.add(visit(&format!("/b/{number}"), true));
        }
        assert_eq!(visits.list.len(), LIMIT + 3);
        assert_eq!(
            visits.list[0].path.as_str(),
            format!("/b/{}", 2 * LIMIT - 1)
        );
        assert_eq!(visits.list[LIMIT].path.as_str(), "/a");
    }

    #[test]
    fn files_are_found_in_their_folders() {
        let file = visit("/a/x.txt", true);
        assert_eq!(file.folder(), (VPath::new("/a"), Some("x.txt".into())));
        assert_eq!(visit("/a/b", false).folder(), (VPath::new("/a/b"), None));
        assert_eq!(visit("/a/b", false).words().0, "b");
        let on_server = Visit {
            server: "ftp://files.example".into(),
            ..file
        };
        let words = ("x.txt".to_owned(), "ftp://files.example/a".to_owned());
        assert_eq!(on_server.words(), words);
        let kept = serde_json::to_string(&on_server).unwrap();
        assert_eq!(serde_json::from_str::<Visit>(&kept).unwrap(), on_server);
    }
}
