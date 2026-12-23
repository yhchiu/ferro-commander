//! Where the exports of a server are in its tree of folders.

use ferro_plugin::vfs::VPath;
use std::collections::BTreeSet;

/// The folders of a server that can be opened. With NFS 4 that is the whole tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exports(Vec<VPath>);

/// What a path of the program stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place<'a> {
    /// `rest` is relative to the export, and empty for the export itself.
    Inside {
        export: &'a VPath,
        rest: &'a str,
    },
    /// A folder on the way to exports, with the names that lead to them.
    Above(BTreeSet<&'a str>),
    Nowhere,
}

impl Exports {
    /// A single tree with everything.
    pub fn everything() -> Self {
        Self(vec![VPath::root()])
    }

    /// Exports by name. `wanted` belongs to them, even if the server does not tell.
    pub fn listed(mut exports: Vec<VPath>, wanted: &VPath) -> Self {
        if !Self::have(&exports, wanted) {
            exports.push(wanted.clone());
        }
        Self(exports)
    }

    /// Whether a folder is in one of the exports or on the way to one.
    pub fn have(exports: &[VPath], folder: &VPath) -> bool {
        exports
            .iter()
            .any(|export| folder.starts_with(export) || export.starts_with(folder))
    }

    pub fn find<'a>(&'a self, path: &'a VPath) -> Place<'a> {
        // Exports can be inside others.
        let export = self
            .0
            .iter()
            .filter(|export| path.starts_with(export))
            .max_by_key(|export| export.as_str().len());
        if let Some(export) = export {
            let rest = path.relative_to(export).unwrap_or_default();
            return Place::Inside { export, rest };
        }
        let names: BTreeSet<_> = self
            .0
            .iter()
            .filter_map(|export| export.relative_to(path)?.split('/').next())
            .collect();
        if names.is_empty() && !path.is_root() {
            return Place::Nowhere;
        }
        Place::Above(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exports(paths: &[&str], wanted: &str) -> Exports {
        let paths = paths.iter().map(|path| VPath::new(path)).collect();
        Exports::listed(paths, &VPath::new(wanted))
    }

    #[test]
    fn folders_lead_to_the_exports() {
        let exports = exports(&["/srv/music", "/srv/films", "/home"], "/");
        let find = |path: &str| match exports.find(&VPath::new(path)) {
            Place::Inside { export, rest } => format!("{export}|{rest}"),
            Place::Above(names) => names.into_iter().collect::<Vec<_>>().join(","),
            Place::Nowhere => "nowhere".into(),
        };
        assert_eq!(find("/"), "home,srv");
        assert_eq!(find("/srv"), "films,music");
        assert_eq!(find("/srv/music"), "/srv/music|");
        assert_eq!(find("/srv/music/a/b"), "/srv/music|a/b");
        assert_eq!(find("/srv/musical"), "nowhere");
        assert_eq!(find("/etc"), "nowhere");
    }

    #[test]
    fn exports_inside_others_win() {
        let exports = exports(&["/", "/data"], "/");
        let data = VPath::new("/data/x");
        let place = exports.find(&data);
        assert!(matches!(place, Place::Inside { export, rest: "x" } if export.as_str() == "/data"));
        let other = VPath::new("/database");
        let place = exports.find(&other);
        assert!(matches!(place, Place::Inside { export, rest: "database" } if export.is_root()));
    }

    #[test]
    fn an_export_can_be_hidden() {
        let hidden = exports(&["/home"], "/secret/plans");
        let path = VPath::new("/secret/plans/a");
        assert!(matches!(
            hidden.find(&path),
            Place::Inside { rest: "a", .. }
        ));
        // Nothing is made up for folders that are inside an export or above one.
        for known in ["/srv/music", "/"] {
            assert_eq!(exports(&["/srv"], known), exports(&["/srv"], "/srv"));
        }
        assert_eq!(
            Exports::listed(vec![], &VPath::root()),
            Exports::everything()
        );
    }
}
