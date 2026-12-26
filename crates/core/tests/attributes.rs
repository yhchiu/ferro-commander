//! Changing the attributes of many items.

mod common;

use common::{Remote, Tree, run_job};
use ferro_core::{
    attributes::{Attributes, Which},
    jobs::*,
};
use ferro_vfs::*;
use std::sync::Arc;

fn change(fs: Arc<dyn Vfs>, tree: &Tree, items: &[&str], attributes: Attributes) -> Action {
    Action::Change {
        fs,
        items: items.iter().map(|item| tree.path(item)).collect(),
        attributes,
    }
}

/// The places and reasons of what failed.
fn problems(tree: &Tree, job: &Job) -> Vec<String> {
    let problems = job.problems().into_iter().map(|problem| {
        let path = problem.path.relative_to(&tree.local().path);
        format!("{} {:?}", path.unwrap_or("?"), problem.error.kind)
    });
    problems.collect()
}

fn time(seconds: i64) -> Attributes {
    Attributes {
        modified: Some(seconds * 1000),
        ..Attributes::default()
    }
}

fn times(tree: &Tree, names: &[&str]) -> Vec<i64> {
    let time = |name: &&str| LocalFs.stat(&tree.path(name)).unwrap().modified.unwrap() / 1000;
    names.iter().map(time).collect()
}

#[test]
fn a_failure_does_not_stop_the_rest() {
    let tree = Tree::new("a=1\nb=2\nfolder/c=3\nfolder/d=4\nfolder/deep/e=5\ngone=");
    for name in ["a", "b", "folder/c", "folder/d", "folder/deep/e", "folder"] {
        tree.set_time(name, 1000);
    }
    let fs = Remote::refusing(|operation, path| {
        let is_refused = operation == "set_meta" && matches!(path.name(), Some("b" | "c"))
            || operation == "list" && path.name() == Some("deep");
        is_refused.then_some(ErrorKind::PermissionDenied)
    });
    let attributes = Attributes {
        inside: Some(Which::All),
        ..time(2000)
    };
    std::fs::remove_file(tree.native("gone")).unwrap();
    let action = change(fs, &tree, &["a", "gone", "b", "folder"], attributes);
    let (end, _, job) = run_job(action, &[]);
    let mut found = problems(&tree, &job);
    found.sort();
    let expected = [
        "b PermissionDenied",
        "folder/c PermissionDenied",
        "folder/deep PermissionDenied",
        "gone NotFound",
    ];
    assert_eq!(found, expected);
    assert_eq!((end.progress.items_done, end.progress.items_total), (7, 7));
    let names = ["a", "b", "folder/c", "folder/d", "folder/deep/e", "folder"];
    assert_eq!(times(&tree, &names), [2000, 1000, 1000, 2000, 1000, 2000]);
}

#[test]
fn a_lost_connection_is_a_question() {
    let tree = Tree::new("a=1\nb=2");
    let fs = Remote::refusing(|operation, _| {
        (operation == "set_meta").then_some(ErrorKind::ConnectionFailed)
    });
    let action = change(fs, &tree, &["a", "b"], time(2000));
    let (_, asked, job) = run_job(action, &[Answer::Retry, Answer::SkipAll]);
    assert!(matches!(&asked[1], Question::Failed { .. }), "{asked:?}");
    let expected = ["a ConnectionFailed", "b ConnectionFailed"];
    assert_eq!(problems(&tree, &job), expected);
}

#[test]
fn only_the_items_themselves_change() {
    let tree = Tree::new("folder/a=1");
    tree.set_time("folder/a", 1000);
    let action = change(Arc::new(LocalFs), &tree, &["folder"], time(2000));
    let touched = action.touched().len();
    let (end, _, job) = run_job(action, &[]);
    assert_eq!((end.progress.items_total, touched), (1, 1));
    assert!(job.problems().is_empty());
    assert_eq!(times(&tree, &["folder", "folder/a"]), [2000, 1000]);
}

#[test]
fn times_before_the_epoch_are_exact() {
    let tree = Tree::new("a=1");
    for millis in [-1, -1000, -1001, 0, 1, 1999] {
        let attributes = Attributes {
            modified: Some(millis),
            ..Attributes::default()
        };
        run_job(change(Arc::new(LocalFs), &tree, &["a"], attributes), &[]);
        let found = LocalFs.stat(&tree.path("a")).unwrap().modified;
        assert_eq!(found, Some(millis));
    }
}

#[cfg(unix)]
mod permissions {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, path::Path};

    fn set(path: &Path, mode: u32) {
        std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
    }

    /// Folders have to come before what is in them. They are open while this looks inside,
    /// since only the administrator could do that otherwise.
    fn modes(tree: &Tree, names: &[&str]) -> Vec<String> {
        let mut folders = Vec::new();
        let mut modes = Vec::new();
        for name in names {
            let mode = LocalFs.stat(&tree.path(name)).unwrap().mode.unwrap();
            modes.push(format!("{mode:o}"));
            let path = tree.native(name);
            if path.is_dir() {
                set(&path, mode | 0o700);
                folders.push((path, mode));
            }
        }
        for (path, mode) in folders.iter().rev() {
            set(path, *mode);
        }
        modes
    }

    /// Not even the administrator gets into a folder without permission.
    fn strict() -> Arc<dyn Vfs> {
        Remote::refusing(|operation, path| {
            let is_open = |folder: VPath| {
                LocalFs.stat(&folder).unwrap().mode.unwrap() & 0o100 != 0 || folder.is_root()
            };
            let is_refused = match operation {
                "list" => !is_open(path.clone()),
                _ => !path.parent().is_none_or(is_open),
            };
            is_refused.then_some(ErrorKind::PermissionDenied)
        })
    }

    #[test]
    fn folders_open_first_and_close_last() {
        let tree = Tree::new("top/in/a=1\ntop/b=2");
        let names = ["top", "top/in", "top/in/a", "top/b"];
        for (name, mode) in names.iter().zip([0o755, 0o755, 0o644, 0o4755]) {
            set(&tree.native(name), mode);
        }
        let to = |mask, bits| Attributes {
            mask,
            bits,
            inside: Some(Which::All),
            ..Attributes::default()
        };
        // No one gets in after that, and still everything has to change.
        let (_, _, job) = run_job(change(strict(), &tree, &["top"], to(0o777, 0o600)), &[]);
        assert_eq!(problems(&tree, &job), [""; 0]);
        assert_eq!(modes(&tree, &names), ["600", "600", "600", "4600"]);

        let action = change(
            strict(),
            &tree,
            &["top"],
            to(ferro_core::attributes::ALL_BITS, 0o710),
        );
        let (end, _, job) = run_job(action, &[]);
        assert_eq!(problems(&tree, &job), [""; 0]);
        assert_eq!((end.progress.items_done, end.progress.items_total), (4, 4));
        assert_eq!(modes(&tree, &names), ["710"; 4]);
    }

    #[test]
    fn some_servers_tell_permissions_only_in_listings() {
        let tree = Tree::new("a=1\nb=2\nfolder/c=3");
        let names = ["a", "b", "folder", "folder/c"];
        for (name, mode) in names.iter().zip([0o644, 0o664, 0o755, 0o600]) {
            set(&tree.native(name), mode);
        }
        let attributes = Attributes {
            mask: 0o222,
            inside: Some(Which::All),
            ..Attributes::default()
        };
        let action = change(
            Remote::listing_modes(),
            &tree,
            &["a", "b", "folder"],
            attributes,
        );
        let (_, _, job) = run_job(action, &[]);
        assert_eq!(problems(&tree, &job), Vec::<String>::new());
        assert_eq!(modes(&tree, &names), ["444", "444", "555", "400"]);
        set(&tree.native("folder"), 0o755);
    }

    #[test]
    fn links_lead_nowhere() {
        let tree = Tree::new("outside/a=1\ntop/b=2");
        set(&tree.native("outside/a"), 0o644);
        set(&tree.native("outside"), 0o755);
        let links = [("top/file", "../outside/a"), ("top/folder", "../outside")];
        for (link, target) in links {
            std::os::unix::fs::symlink(target, tree.native(link)).unwrap();
        }
        let attributes = Attributes {
            mask: 0o777,
            bits: 0o700,
            inside: Some(Which::All),
            ..time(1000)
        };
        let action = change(Arc::new(LocalFs), &tree, &["top", "top/file"], attributes);
        run_job(action, &[]);
        assert_eq!(modes(&tree, &["outside", "outside/a"]), ["755", "644"]);
        assert_eq!(modes(&tree, &["top", "top/b"]), ["700"; 2]);
        assert_ne!(times(&tree, &["outside/a"]), [1000]);
    }

    #[test]
    fn pipes_do_not_stop_anything() {
        let tree = Tree::new("a=1");
        let pipe = tree.native("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        set(&tree.native("a"), 0o200);
        run_job(
            change(Arc::new(LocalFs), &tree, &["pipe", "a"], time(1000)),
            &[],
        );
        assert_eq!(times(&tree, &["pipe", "a"]), [1000; 2]);
    }
}
