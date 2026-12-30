//! Writing lists of files.

mod common;

use common::{Archive, Remote, Tree, run, wait_until};
use ferro_core::{Location, jobs::*};
use ferro_vfs::*;
use std::sync::Arc;

/// Everything in a folder of the tree, as the pane has it.
fn listing(fs: Arc<dyn Vfs>, folder: VPath, to: Location) -> Listing {
    let mut entries = fs.list(&folder).unwrap();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let items = entries.into_iter();
    Listing {
        items: items
            .map(|entry| (folder.child(&entry.name), entry))
            .collect(),
        fs,
        folder,
        with_subfolders: false,
        with_hidden: false,
        is_detailed: false,
        to,
    }
}

fn local(tree: &Tree, folder: &str, to: &str) -> Listing {
    let to = Location::new(Arc::new(LocalFs), tree.path(to));
    listing(Arc::new(LocalFs), tree.path(folder), to)
}

/// The lines of a list, with the ends and the separator of Linux.
fn lines(text: &str) -> Vec<String> {
    let text = match cfg!(windows) {
        true => {
            let text = text
                .strip_prefix('\u{FEFF}')
                .expect("a mark at the beginning");
            assert_eq!(text.matches('\n').count(), text.matches("\r\n").count());
            text.replace("\r\n", "\n").replace('\\', "/")
        }
        false => text.to_owned(),
    };
    text.lines().map(str::to_owned).collect()
}

#[test]
fn names_are_written_in_the_order_of_the_pane() {
    let tree = Tree::new("from/b.txt=abc\nfrom/a 10=\nfrom/a 9=\nfrom/docs/deep/c=\nto");
    let mut list = local(&tree, "from", "to/from.txt");
    list.items.reverse();
    let (end, asked) = run(Action::List(list), &[]);
    assert!(asked.is_empty());
    assert_eq!((end.progress.items_done, end.progress.items_total), (4, 4));
    let text = tree.read("to/from.txt");
    assert_eq!(lines(&text), ["docs/", "b.txt", "a 9", "a 10"]);
}

#[test]
fn what_is_in_folders_follows_them() {
    let tree =
        Tree::new("from/docs/b 10=\nfrom/docs/b 9=\nfrom/docs/deep/c=\nfrom/docs/.h=\nfrom/z=");
    let mut list = local(&tree, "from", "names.txt");
    list.with_subfolders = true;
    let (end, _) = run(Action::List(list.clone()), &[]);
    let expected = [
        "docs/",
        "docs/deep/",
        "docs/deep/c",
        "docs/b 9",
        "docs/b 10",
        "z",
    ];
    // Only the name tells on Linux that a file is hidden.
    let expected: Vec<_> = expected.map(str::to_owned).into();
    if cfg!(unix) {
        assert_eq!(lines(&tree.read("names.txt")), expected);
        assert_eq!(end.progress.items_total, 6);
    }
    list.with_hidden = true;
    let (end, _) = run(Action::List(list), &[Answer::Overwrite]);
    assert_eq!(end.progress.items_total, 7);
    assert!(lines(&tree.read("names.txt")).contains(&"docs/.h".to_owned()));
}

#[cfg(unix)]
#[test]
fn links_are_not_followed() {
    let tree = Tree::new("from/docs/a=");
    std::os::unix::fs::symlink(tree.native("from"), tree.native("from/docs/back")).unwrap();
    let mut list = local(&tree, "from", "names.txt");
    list.with_subfolders = true;
    run(Action::List(list), &[]);
    let text = tree.read("names.txt");
    assert_eq!(lines(&text), ["docs/", "docs/back/", "docs/a"]);
}

#[test]
fn there_is_more_about_files_if_that_is_wanted() {
    let tree = Tree::new("from/large=abcdefghijkl\nfrom/small=abc\nfrom/docs/a=");
    let mut list = local(&tree, "from", "names.txt");
    list.is_detailed = true;
    run(Action::List(list), &[]);
    let lines = lines(&tree.read("names.txt"));
    let columns: Vec<Vec<_>> = lines
        .iter()
        .map(|line| line.split('\t').collect())
        .collect();
    let sizes: Vec<_> = columns.iter().map(|line| line[1]).collect();
    assert_eq!(sizes, ["  ", "12", " 3"]);
    let names: Vec<_> = columns.iter().map(|line| line[3]).collect();
    assert_eq!(names, ["docs/", "large", "small"]);
    for line in columns {
        assert_eq!(line[0].len(), "2026-01-31 12:00:00".len(), "{line:?}");
        assert!(!line[2].trim().is_empty(), "{line:?}");
    }
}

#[test]
fn a_list_does_not_contain_itself() {
    let tree = Tree::new("a=\nb=");
    run(Action::List(local(&tree, "", "names.txt")), &[]);
    assert_eq!(lines(&tree.read("names.txt")), ["a", "b"]);
    // Now it is there, and is written again.
    let (_, asked) = run(
        Action::List(local(&tree, "", "names.txt")),
        &[Answer::Overwrite],
    );
    assert!(matches!(asked[0], Question::Exists { .. }), "{asked:?}");
    assert_eq!(lines(&tree.read("names.txt")), ["a", "b"]);
}

#[test]
fn an_old_list_can_stay() {
    let tree = Tree::new("from/a=\nnames.txt=old");
    let list = local(&tree, "from", "names.txt");
    let (end, _) = run(Action::List(list.clone()), &[Answer::Skip]);
    assert_eq!((end.progress.items_done, end.progress.skipped), (0, 1));
    assert_eq!(tree.read("names.txt"), "old");
    let answer = Answer::Rename("other.txt".into());
    let (end, _) = run(Action::List(list), &[answer]);
    assert_eq!(end.progress.skipped, 0);
    assert_eq!(tree.read("names.txt"), "old");
    assert_eq!(lines(&tree.read("other.txt")), ["a"]);
}

/// Refuses to give what is in files.
fn unreadable() -> Arc<dyn Vfs> {
    let refuse = |what: &str, _: &VPath| (what == "read").then_some(ErrorKind::PermissionDenied);
    Arc::new(Remote {
        refuse,
        ..Remote::default()
    })
}

#[test]
fn files_on_servers_are_not_read() {
    let tree = Tree::new("from/docs/a=abc\nfrom/b=abc\nto");
    let to = Location::new(Arc::new(LocalFs), tree.path("to/names.txt"));
    let mut list = listing(unreadable(), tree.path("from"), to);
    list.with_subfolders = true;
    let (end, _) = run(Action::List(list), &[]);
    assert_eq!((end.progress.skipped, end.progress.items_total), (0, 3));
    let text = tree.read("to/names.txt");
    assert_eq!(lines(&text), ["b", "docs/", "docs/a"]);
}

#[test]
fn a_folder_that_cannot_be_read_is_skipped() {
    let tree = Tree::new("from/docs/a=\nfrom/z=");
    let refuse = |what: &str, path: &VPath| {
        (what == "list" && path.name() == Some("docs")).then_some(ErrorKind::PermissionDenied)
    };
    let fs = Arc::new(Remote {
        refuse,
        ..Remote::default()
    });
    let to = Location::new(Arc::new(LocalFs), tree.path("names.txt"));
    let mut list = listing(fs, tree.path("from"), to);
    list.with_subfolders = true;
    let (end, asked) = run(Action::List(list), &[Answer::Skip]);
    assert!(matches!(asked[0], Question::Failed { .. }), "{asked:?}");
    assert_eq!((end.progress.skipped, end.progress.items_done), (1, 2));
    assert_eq!(lines(&tree.read("names.txt")), ["docs/", "z"]);
}

#[test]
fn a_list_can_be_stopped() {
    let tree = Tree::new("from/docs/a=\nfrom/z=\nnames.txt=old");
    let mut list = local(&tree, "from", "names.txt");
    list.with_subfolders = true;
    let job = Job::start(Action::List(list), &Queue::new(1), || {});
    wait_until(&job, |s| s.question.is_some());
    job.cancel();
    let end = wait_until(&job, |s| s.state.is_over());
    assert_eq!(end.state, State::Cancelled);
    assert_eq!(tree.read("names.txt"), "old");
}

#[test]
fn a_list_can_go_into_an_archive() {
    let tree = Tree::new("from/a=\nfrom/b=");
    let place = Location::new(Arc::new(LocalFs), tree.path("a.zip"));
    let archive = Archive::new("old=", place);
    let list = listing(
        Arc::new(LocalFs),
        tree.path("from"),
        archive.at("/names.txt"),
    );
    let action = Action::List(list);
    // The folder that changed is the top of the archive.
    assert_eq!(action.touched()[0].path, VPath::root());
    let (end, _) = run(action, &[]);
    assert_eq!(end.progress.items_done, 2);
    assert_eq!(lines(&archive.content.read("names.txt")), ["a", "b"]);
}
