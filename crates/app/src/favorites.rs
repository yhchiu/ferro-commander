//! Folders and connections that the user wants to find quickly.

use crate::{
    network::{Network, Session},
    pane::local,
    visits::Visit,
};
use ferro_core::Location;
use ferro_vfs::VPath;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "Kept", into = "Kept")]
pub enum Favorite {
    /// Maybe on a server or in an archive.
    Folder(Visit),
    /// The number of a saved connection. Its first folder is only known while it is open.
    Connection(u64),
}

/// What is in the file.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Kept {
    /// On this computer. Before version 1.9.1, all of them were.
    Local(VPath),
    Connection {
        connection: u64,
    },
    Folder(Visit),
}

impl From<Kept> for Favorite {
    fn from(kept: Kept) -> Self {
        match kept {
            Kept::Local(path) => Self::Folder(Visit {
                path,
                ..Visit::default()
            }),
            Kept::Connection { connection } => Self::Connection(connection),
            Kept::Folder(visit) => Self::Folder(visit),
        }
    }
}

impl From<Favorite> for Kept {
    fn from(favorite: Favorite) -> Self {
        match favorite {
            Favorite::Connection(connection) => Self::Connection { connection },
            Favorite::Folder(visit) if visit.server.is_empty() && !visit.is_in_archive => {
                Self::Local(visit.path)
            }
            Favorite::Folder(visit) => Self::Folder(visit),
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
    pub fn words(&self, network: &Network) -> Option<Words> {
        match self {
            Self::Connection(id) => {
                let site = network.site(Some(*id))?;
                let session = network.session(*id);
                let label = session.map(|session| session.fs.label());
                let label = label.unwrap_or_default();
                Some(Words {
                    name: network.title(&site),
                    folder: label.clone(),
                    address: label,
                    is_on_server: true,
                    is_offline: session.is_none(),
                })
            }
            Self::Folder(visit) => {
                let is_on_server = !visit.server.is_empty();
                let (mut name, folder) = visit.words();
                if is_on_server && visit.path.is_root() {
                    let site = network.site(visit.site);
                    name = site.map_or(visit.server.clone(), |site| network.title(&site));
                }
                Some(Words {
                    name,
                    folder,
                    address: visit.address(),
                    is_on_server,
                    is_offline: is_on_server && network.site_of(&visit.server).is_none(),
                })
            }
        }
    }

    /// The folder if files can be put there right now.
    pub fn location(&self, network: &Network) -> Option<Location> {
        match self {
            Self::Folder(visit) if visit.is_in_archive => None,
            Self::Folder(visit) if visit.server.is_empty() => Some(local(visit.path.clone())),
            Self::Folder(visit) => network.find(&format!("{}{}", visit.server, visit.path)),
            Self::Connection(id) => network.session(*id).map(Session::home),
        }
    }

    /// Whether this is the way to a folder.
    pub fn leads_to(&self, folder: &Visit, network: &Network) -> bool {
        match self {
            Self::Folder(visit) => visit.is_same(folder),
            Self::Connection(id) => network
                .session(*id)
                .is_some_and(|session| folder.is_at(&session.home())),
        }
    }
}

/// Puts one in front of another one, or at the end.
pub fn shift(list: &mut Vec<Favorite>, from: usize, to: usize) {
    if from < list.len() && to <= list.len() {
        let favorite = list.remove(from);
        list.insert(if to > from { to - 1 } else { to }, favorite);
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
            Favorite::Folder(Visit {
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
            Favorite::Folder(on_server),
            Favorite::Folder(in_archive),
            Favorite::Connection(7),
        ];
        let text = serde_json::to_string(&list).unwrap();
        let again: Vec<Favorite> = serde_json::from_str(&text).unwrap();
        assert_eq!(again, list, "{text}");
    }

    #[test]
    fn one_goes_in_front_of_another_one() {
        let order = |from, to| {
            let mut list: Vec<_> = (0..4).map(Favorite::Connection).collect();
            shift(&mut list, from, to);
            let numbers = list.into_iter().map(|favorite| match favorite {
                Favorite::Connection(number) => number,
                Favorite::Folder(_) => unreachable!(),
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
