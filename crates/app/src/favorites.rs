//! Folders and connections that the user wants to find quickly.

use crate::{
    network::{Network, Session},
    pane::local,
    visits::Visit,
};
use ferro_core::Location;
use ferro_vfs::{LocalFs, VPath, names};
use serde::{Deserialize, Serialize};

/// Where a favourite leads to.
#[derive(Debug, Clone, PartialEq)]
pub enum Way {
    /// Maybe on a server or in an archive.
    Folder(Visit),
    /// The number of a saved connection. Its first folder is only known while it is open.
    Connection(u64),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "Kept", into = "Kept")]
pub struct Favorite {
    /// What the user calls it. Empty as long as the name of the folder is good enough.
    pub name: String,
    pub way: Way,
}

/// What is in the file. Versions before 1.9.3 ignore the names.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Kept {
    /// On this computer. Before version 1.9.1, all of them were.
    Local(VPath),
    Connection {
        connection: u64,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
    },
    Folder {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
        #[serde(flatten)]
        visit: Visit,
    },
}

impl From<Kept> for Favorite {
    fn from(kept: Kept) -> Self {
        let (name, way) = match kept {
            Kept::Local(path) => {
                let visit = Visit {
                    path,
                    ..Visit::default()
                };
                (String::new(), Way::Folder(visit))
            }
            Kept::Connection { connection, name } => (name, Way::Connection(connection)),
            Kept::Folder { visit, name } => (name, Way::Folder(visit)),
        };
        Self { name, way }
    }
}

impl From<Favorite> for Kept {
    fn from(Favorite { name, way }: Favorite) -> Self {
        match way {
            Way::Connection(connection) => Self::Connection { connection, name },
            Way::Folder(visit)
                if visit.server.is_empty() && !visit.is_in_archive && name.is_empty() =>
            {
                Self::Local(visit.path)
            }
            Way::Folder(visit) => Self::Folder { visit, name },
        }
    }
}

/// What to show for a favourite.
pub struct Words {
    pub name: String,
    /// The folder around it, or the server.
    pub folder: String,
    /// All of it. Empty if that is not known yet.
    pub address: String,
    pub is_on_server: bool,
    /// Whether opening it needs a connection first.
    pub is_offline: bool,
}

impl Favorite {
    pub fn folder(visit: Visit) -> Self {
        Self {
            name: String::new(),
            way: Way::Folder(visit),
        }
    }

    pub fn connection(id: u64) -> Self {
        Self {
            name: String::new(),
            way: Way::Connection(id),
        }
    }

    pub fn words(&self, network: &Network) -> Option<Words> {
        let mut words = match &self.way {
            Way::Connection(id) => {
                let site = network.site(Some(*id))?;
                let session = network.session(*id);
                let label = session.map(|session| session.fs.label());
                let label = label.unwrap_or_default();
                Words {
                    name: network.title(&site),
                    folder: label.clone(),
                    address: label,
                    is_on_server: true,
                    is_offline: session.is_none(),
                }
            }
            Way::Folder(visit) => {
                let is_on_server = !visit.server.is_empty();
                let (mut name, folder) = visit.words();
                if is_on_server && visit.path.is_root() {
                    let site = network.site(visit.site);
                    name = site.map_or(visit.server.clone(), |site| network.title(&site));
                }
                Words {
                    name,
                    folder,
                    address: visit.address(),
                    is_on_server,
                    is_offline: is_on_server && network.site_of(&visit.server).is_none(),
                }
            }
        };
        if !self.name.is_empty() {
            // This does not say what the folder is called.
            words.name.clone_from(&self.name);
            words.folder.clone_from(&words.address);
        }
        Some(words)
    }

    /// The folder if files can be put there right now.
    pub fn location(&self, network: &Network) -> Option<Location> {
        match &self.way {
            Way::Folder(visit) if visit.is_in_archive => None,
            Way::Folder(visit) if visit.server.is_empty() => Some(local(visit.path.clone())),
            Way::Folder(visit) => network.find(&format!("{}{}", visit.server, visit.path)),
            Way::Connection(id) => network.session(*id).map(Session::home),
        }
    }

    /// Whether this is the way to a folder.
    pub fn leads_to(&self, folder: &Visit, network: &Network) -> bool {
        match &self.way {
            Way::Folder(visit) => visit.is_same(folder),
            Way::Connection(id) => network
                .session(*id)
                .is_some_and(|session| folder.is_at(&session.home())),
        }
    }

    /// The folder as the user writes it, without the server. `None` for a connection.
    pub fn text(&self) -> Option<String> {
        match &self.way {
            Way::Folder(visit) if visit.server.is_empty() => Some(visit.address()),
            Way::Folder(visit) => Some(names::display(visit.path.as_str()).into_owned()),
            Way::Connection(_) => None,
        }
    }

    /// The same one with another name and another folder, as the user writes them. `None` if
    /// this would be somewhere else than on the same computer.
    pub fn changed(&self, name: &str, text: &str, is_in_archive: bool) -> Option<Self> {
        let way = match &self.way {
            Way::Connection(id) => Way::Connection(*id),
            // Not everything in a path can be shown, so it stays if nobody has changed it.
            Way::Folder(old) if self.text().as_deref() == Some(text) => Way::Folder(old.clone()),
            Way::Folder(old) => Way::Folder(Visit {
                path: parse(old, text.trim())?,
                is_in_archive,
                ..old.clone()
            }),
        };
        let name = name.trim().to_owned();
        Some(Self { name, way })
    }
}

/// Understands a folder on the computer where the old one is. It can be relative to that.
fn parse(old: &Visit, text: &str) -> Option<VPath> {
    let is_local = old.server.is_empty();
    let text = match is_local {
        true => text.strip_prefix("file://").unwrap_or(text),
        false => match text.strip_prefix(&old.server) {
            Some("") => "/",
            Some(rest) if rest.starts_with('/') => rest,
            _ => text,
        },
    };
    if text.is_empty() || text.contains("://") {
        return None;
    }
    if is_local {
        return Some(LocalFs::parse(text, &old.path));
    }
    // These are on this computer.
    let is_drive = cfg!(windows) && text.as_bytes().get(1) == Some(&b':');
    let is_home = text == "~" || text.starts_with("~/");
    (!is_drive && !is_home).then(|| old.path.resolve(text))
}

/// Puts something in a list in front of something else, or at the end.
pub fn shift<T>(list: &mut Vec<T>, from: usize, to: usize) {
    if from < list.len() && to <= list.len() {
        let one = list.remove(from);
        list.insert(if to > from { to - 1 } else { to }, one);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_of_older_versions_are_still_there() {
        let old = r#"["/a b","/C:/x"]"#;
        let list: Vec<Favorite> = serde_json::from_str(old).unwrap();
        let folder = |path: &str| {
            Favorite::folder(Visit {
                path: VPath::new(path),
                ..Visit::default()
            })
        };
        assert_eq!(list, [folder("/a b"), folder("/C:/x")]);
        // Older versions can read them, too.
        assert_eq!(serde_json::to_string(&list).unwrap(), old);
    }

    #[test]
    fn places_elsewhere_are_kept() {
        let on_server = Visit {
            server: "ftp://files.example".into(),
            site: Some(7),
            path: VPath::new("/pub"),
            ..Visit::default()
        };
        let in_archive = Visit {
            path: VPath::new("/a.zip/b"),
            is_in_archive: true,
            ..Visit::default()
        };
        let list = vec![
            Favorite::folder(on_server),
            Favorite::folder(in_archive),
            Favorite::connection(7),
        ];
        let text = serde_json::to_string(&list).unwrap();
        let again: Vec<Favorite> = serde_json::from_str(&text).unwrap();
        assert_eq!(again, list, "{text}");
    }

    #[test]
    fn names_are_kept_and_do_not_disturb_older_versions() {
        /// What version 1.9.2 knows.
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(untagged)]
        enum Old {
            Local(VPath),
            Connection { connection: u64 },
            Folder(Visit),
        }
        let named = |way: Way| Favorite {
            name: "My \u{1F4C1} name".into(),
            way,
        };
        let visit = |server: &str| Visit {
            server: server.into(),
            path: VPath::new("/a"),
            ..Visit::default()
        };
        let list = vec![
            named(Way::Folder(visit(""))),
            named(Way::Folder(visit("ftp://files.example"))),
            named(Way::Connection(7)),
            Favorite::folder(visit("")),
        ];
        let text = serde_json::to_string(&list).unwrap();
        let again: Vec<Favorite> = serde_json::from_str(&text).unwrap();
        assert_eq!(again, list, "{text}");
        let old: Vec<Old> = serde_json::from_str(&text).unwrap();
        let expected = [
            Old::Folder(visit("")),
            Old::Folder(visit("ftp://files.example")),
            Old::Connection { connection: 7 },
            Old::Local(VPath::new("/a")),
        ];
        assert_eq!(old, expected);
    }

    #[test]
    fn folders_are_typed_like_in_a_pane() {
        let favorite = |server: &str, path: &str| {
            Favorite::folder(Visit {
                server: server.into(),
                site: Some(3),
                path: VPath::new(path),
                ..Visit::default()
            })
        };
        let change = |old: &Favorite, text: &str| {
            let new = old.changed("  Name ", text, false)?;
            assert_eq!(new.name, "Name");
            let Way::Folder(visit) = new.way else {
                unreachable!()
            };
            assert_eq!(visit.site, Some(3));
            Some(visit.path.to_string())
        };
        let here = favorite("", "/home/someone");
        if cfg!(unix) {
            for (text, path) in [
                ("/etc", "/etc"),
                (" /etc/ ", "/etc"),
                ("deep/er", "/home/someone/deep/er"),
                ("../tester", "/home/tester"),
                ("file:///etc", "/etc"),
            ] {
                assert_eq!(change(&here, text).as_deref(), Some(path), "{text}");
            }
        }
        for text in ["", "  ", "ftp://files.example/a"] {
            assert_eq!(change(&here, text), None, "{text}");
        }
        let there = favorite("ftp://files.example", "/pub");
        for (text, path) in [
            ("/a b", "/a b"),
            ("c", "/pub/c"),
            ("ftp://files.example/d", "/d"),
            ("ftp://files.example", "/"),
        ] {
            assert_eq!(change(&there, text).as_deref(), Some(path), "{text}");
        }
        for text in [
            "ftp://other.example/a",
            "ftp://files.example.net/a",
            "~",
            "~/a",
            "file:///a",
        ] {
            assert_eq!(change(&there, text), None, "{text}");
        }
        // Only its name can change.
        let connection = Favorite::connection(5);
        assert_eq!(connection.text(), None);
        let new = connection.changed("New", "", false).unwrap();
        assert_eq!((&*new.name, new.way), ("New", Way::Connection(5)));
    }

    #[test]
    fn one_goes_in_front_of_another_one() {
        let order = |from, to| {
            let mut list: Vec<_> = (0..4).map(Favorite::connection).collect();
            shift(&mut list, from, to);
            let numbers = list.into_iter().map(|favorite| match favorite.way {
                Way::Connection(number) => number,
                Way::Folder(_) => unreachable!(),
            });
            numbers.collect::<Vec<_>>()
        };
        assert_eq!(order(0, 2), [1, 0, 2, 3]);
        assert_eq!(order(0, 4), [1, 2, 3, 0]);
        assert_eq!(order(3, 0), [3, 0, 1, 2]);
        assert_eq!(order(2, 2), [0, 1, 2, 3]);
        assert_eq!(order(2, 3), [0, 1, 2, 3]);
        // The list may have become shorter meanwhile.
        assert_eq!(order(4, 0), [0, 1, 2, 3]);
        assert_eq!(order(0, 5), [0, 1, 2, 3]);
    }
}
