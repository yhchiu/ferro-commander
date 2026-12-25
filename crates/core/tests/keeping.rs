//! What copies keep of the original, and where links lead.

mod common;

use common::{Tree, run};
use ferro_core::jobs::*;
use ferro_vfs::*;
use std::sync::Arc;

fn copy(fs: Arc<dyn Vfs>, from: &Tree, items: &[&str], to: &Tree, follow_links: bool) -> Action {
    Action::Copy(Transfer {
        from: fs,
        items: items.iter().map(|item| from.path(item)).collect(),
        to: to.local(),
        new_name: None,
        options: CopyOptions {
            follow_links,
            ..CopyOptions::default()
        },
    })
}

#[cfg(unix)]
mod links {
    use super::*;

    /// This computer tells where something really is. For a server, the program has to
    /// find out itself.
    fn places() -> [Arc<dyn Vfs>; 2] {
        [Arc::new(LocalFs), common::Remote::working()]
    }

    /// Copies everything without the links that lead back, and tells which ones those are.
    fn loops(tree: &Tree, item: &str, expected: &str) -> Vec<String> {
        let found = places().map(|fs| {
            let to = Tree::new("");
            let (end, asked) = run(copy(fs, tree, &[item], &to, true), &[Answer::SkipAll]);
            to.expect(expected);
            assert!(end.progress.skipped > 0);
            let [Question::Failed { path, error, .. }] = &asked[..] else {
                panic!("{asked:?}");
            };
            let is_loop = "the link leads back to a folder that it is in";
            assert_eq!(error.message, is_loop);
            path.relative_to(&tree.local().path).unwrap().to_owned()
        });
        found.into()
    }

    #[test]
    fn what_they_lead_to_is_copied_if_the_user_wants_that() {
        let tree = Tree::new(
            "real/a=1\nreal/in/b=2\nother=3\ntop/folder->../real\ntop/file->../other\n\
             top/again->../real\ntop/far->near\ntop/near->../real/in",
        );
        for fs in places() {
            let to = Tree::new("");
            let (end, _) = run(copy(fs, &tree, &["top", "top/file"], &to, true), &[]);
            to.expect(
                "top/folder/a=1\ntop/folder/in/b=2\ntop/again/a=1\ntop/again/in/b=2\n\
                 top/file=3\ntop/far/b=2\ntop/near/b=2\nfile=3",
            );
            assert_eq!(end.progress.items_done, end.progress.items_total);
        }
        let to = Tree::new("");
        run(copy(Arc::new(LocalFs), &tree, &["top"], &to, false), &[]);
        to.expect(
            "top/folder->../real\ntop/file->../other\ntop/again->../real\ntop/far->near\n\
             top/near->../real/in",
        );
    }

    #[test]
    fn links_that_lead_back_are_left_out() {
        let tree = Tree::new("top/a=1\ntop/in/b=2\ntop/in/self->.");
        let expected = "top/a=1\ntop/in/b=2";
        assert_eq!(loops(&tree, "top", expected), ["top/in/self"; 2]);
        let tree = Tree::new("top/a=1\ntop/in/b=2\ntop/in/back->../../top");
        assert_eq!(loops(&tree, "top", expected), ["top/in/back"; 2]);
        // The folder above contains it, too.
        let tree = Tree::new("top/a=1\ntop/in/b=2\ntop/in/up->../..");
        assert_eq!(loops(&tree, "top", expected), ["top/in/up"; 2]);
    }

    #[test]
    fn links_that_lead_back_in_a_roundabout_way_are_found() {
        // Every round would have a longer path.
        let tree = Tree::new("a/x=1\na/loop->../b/up/a\nb/up->..");
        assert_eq!(loops(&tree, "a", "a/x=1"), ["a/loop"; 2]);
        // Two folders that lead to each other.
        let tree = Tree::new("a/x=1\na/to-b->../b\nb/y=2\nb/to-a->../a");
        let expected = "a/x=1\na/to-b/y=2";
        assert_eq!(loops(&tree, "a", expected), ["a/to-b/to-a"; 2]);
    }

    #[test]
    fn links_to_nowhere_are_a_question() {
        let tree = Tree::new("top/a=1\ntop/broken->nothing\ntop/x->y\ntop/y->x");
        for fs in places() {
            let to = Tree::new("");
            let answers = [Answer::SkipAll, Answer::SkipAll];
            let action = copy(fs, &tree, &["top"], &to, true);
            let job = Job::start(action, &Queue::new(1), || {});
            for answer in answers {
                let now =
                    common::wait_until(&job, |now| now.question.is_some() || now.state.is_over());
                if now.question.is_some() {
                    job.answer(answer);
                }
            }
            let end = common::wait_until(&job, |now| now.state.is_over());
            assert_eq!(end.progress.skipped, 3);
            to.expect("top/a=1");
        }
    }
}

#[test]
#[cfg(unix)]
fn copies_do_not_run_with_the_rights_of_others() {
    use std::os::unix::fs::PermissionsExt;
    let tree = Tree::new("program=1\nfolder/a=2");
    for (name, mode) in [("program", 0o6755), ("folder", 0o2755)] {
        std::fs::set_permissions(tree.native(name), PermissionsExt::from_mode(mode)).unwrap();
    }
    let to = Tree::new("");
    let action = copy(Arc::new(LocalFs), &tree, &["program", "folder"], &to, false);
    run(action, &[]);
    let mode = |name| LocalFs.stat(&to.path(name)).unwrap().mode.unwrap();
    assert_eq!(mode("program"), 0o755);
    assert_eq!(mode("folder"), 0o2755);
}

/// What else Linux knows about a file, as names with values.
#[cfg(target_os = "linux")]
mod extras {
    use super::*;
    use std::{
        ffi::{CStr, CString},
        os::unix::ffi::OsStrExt,
        path::Path,
    };

    fn set(path: &Path, name: &CStr, value: &[u8]) {
        let path = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: the strings are NUL-terminated, and the length is that of the value.
        let result = unsafe {
            let data = value.as_ptr().cast();
            libc::setxattr(path.as_ptr(), name.as_ptr(), data, value.len(), 0)
        };
        assert_eq!(result, 0, "{}", std::io::Error::last_os_error());
    }

    fn get(path: &Path, name: &CStr) -> Option<Vec<u8>> {
        let path = CString::new(path.as_os_str().as_bytes()).unwrap();
        let mut value = vec![0u8; 1000];
        // SAFETY: the strings are NUL-terminated, and the length is that of the buffer.
        let size = unsafe {
            let buffer = value.as_mut_ptr().cast();
            libc::getxattr(path.as_ptr(), name.as_ptr(), buffer, value.len())
        };
        value.truncate(usize::try_from(size).ok()?);
        Some(value)
    }

    #[test]
    fn extended_attributes_and_access_lists_are_copied() {
        const LIST: &CStr = c"system.posix_acl_access";
        const FOLDER_LIST: &CStr = c"system.posix_acl_default";
        let tree = Tree::new("a=1\nfolder/b=2\nplain=3");
        let entry = |tag: u16, access: u16, id: u32| {
            [
                &tag.to_le_bytes()[..],
                &access.to_le_bytes(),
                &id.to_le_bytes(),
            ]
            .concat()
        };
        // Owner, a certain user, group, the most for the last two, others.
        let list = [
            entry(1, 6, u32::MAX),
            entry(2, 6, 1234),
            entry(4, 4, u32::MAX),
            entry(0x10, 6, u32::MAX),
            entry(0x20, 0, u32::MAX),
        ];
        let list = [&2u32.to_le_bytes()[..], &list.concat()].concat();
        let (a, folder) = (tree.native("a"), tree.native("folder"));
        set(&a, c"user.origin", b"https://files.example/a");
        set(&a, c"user.empty", b"");
        set(&a, LIST, &list);
        set(&folder, FOLDER_LIST, &list);
        set(&folder, c"user.note", b"mine");
        let to = Tree::new("");
        let items = ["a", "folder", "plain"];
        run(copy(Arc::new(LocalFs), &tree, &items, &to, false), &[]);
        let (copy, copied_folder) = (to.native("a"), to.native("folder"));
        let origin = get(&copy, c"user.origin").unwrap();
        assert_eq!(origin, b"https://files.example/a");
        assert_eq!(get(&copy, c"user.empty").unwrap(), b"");
        assert_eq!(get(&copy, LIST).unwrap(), list);
        assert_eq!(get(&copied_folder, FOLDER_LIST).unwrap(), list);
        assert_eq!(get(&copied_folder, c"user.note").unwrap(), b"mine");
        assert_eq!(get(&to.native("plain"), c"user.origin"), None);
        let entry = |tree: &Tree, name| {
            let entry = LocalFs.stat(&tree.path(name)).unwrap();
            (entry.mode, entry.modified)
        };
        for name in items {
            assert_eq!(entry(&to, name), entry(&tree, name), "{name}");
        }
    }
}

#[test]
fn a_server_can_get_the_time_before_the_contents() {
    let tree = Tree::new("a=1\nfolder/b=2");
    tree.set_time("a", 1_000_000);
    tree.set_time("folder/b", 2_000_000);
    let to = Tree::new("");
    let mut action = copy(Arc::new(LocalFs), &tree, &["a", "folder"], &to, false);
    let Action::Copy(transfer) = &mut action else {
        unreachable!()
    };
    transfer.to.fs = Arc::new(common::Remote {
        keeps_times: true,
        ..common::Remote::default()
    });
    let (end, asked) = run(action, &[]);
    assert!(asked.is_empty() && end.progress.skipped == 0);
    let time = |name| LocalFs.stat(&to.path(name)).unwrap().modified;
    assert_eq!(time("a"), Some(1_000_000_000));
    assert_eq!(time("folder/b"), Some(2_000_000_000));
}

#[test]
fn a_server_may_not_know_the_size_of_a_file() {
    let tree = Tree::new("a=something\nempty=");
    let to = Tree::new("");
    let from = Arc::new(common::Remote {
        hides_sizes: true,
        ..common::Remote::default()
    });
    let mut action = copy(from, &tree, &["a", "empty"], &to, false);
    let Action::Copy(transfer) = &mut action else {
        unreachable!()
    };
    transfer.to.fs = common::Remote::working();
    let (_, asked) = run(action, &[]);
    assert!(asked.is_empty(), "{asked:?}");
    to.expect("a=something\nempty=");
}

#[test]
#[cfg(windows)]
fn windows_marks_are_copied() {
    let tree = Tree::new("a=1\nfolder/b=2\nplain=3");
    let mark = |tree: &Tree, name, readonly, hidden| {
        let change = MetaChange {
            readonly: Some(readonly),
            hidden: Some(hidden),
            ..MetaChange::default()
        };
        LocalFs.set_meta(&tree.path(name), &change).unwrap();
    };
    mark(&tree, "a", true, true);
    mark(&tree, "folder", false, true);
    let to = Tree::new("");
    let marks = |name| {
        let entry = LocalFs.stat(&to.path(name)).unwrap();
        (entry.readonly, entry.hidden)
    };
    let items = ["a", "folder", "plain"];
    run(copy(Arc::new(LocalFs), &tree, &items, &to, false), &[]);
    assert_eq!(marks("a"), (true, true));
    assert_eq!(marks("folder"), (false, true));
    assert_eq!(marks("plain"), (false, false));

    // That does not protect a copy from being replaced by a new one.
    mark(&tree, "a", false, false);
    std::fs::write(tree.native("a"), "new").unwrap();
    let action = copy(Arc::new(LocalFs), &tree, &["a"], &to, false);
    run(action, &[Answer::Overwrite]);
    assert_eq!(to.read("a"), "new");
    assert_eq!(marks("a"), (false, false));
    let mark_new = |name| mark(&to, name, true, true);
    mark_new("a");
    std::fs::write(tree.native("a"), "newer").unwrap();
    let action = copy(Arc::new(LocalFs), &tree, &["a"], &to, false);
    run(action, &[Answer::Overwrite]);
    assert_eq!(to.read("a"), "newer");
}
