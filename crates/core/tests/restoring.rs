//! Getting things back from the trash. In a file of its own because it changes the
//! environment.
#![cfg(target_os = "linux")]

mod common;

use common::{Tree, run};
use ferro_core::{
    jobs::*,
    trash::{Trashed, list},
};
use ferro_vfs::{Kind, LocalFs};
use std::{os::unix::fs::MetadataExt, path::Path, sync::Arc};

/// What comes from this tree, sorted by where it was. The computer may have other trash.
fn trashed(tree: &Tree) -> Vec<Trashed> {
    let top = tree.local().path;
    let items = list().unwrap().into_iter();
    let mut items: Vec<_> = items
        .filter(|item| item.original.starts_with(&top))
        .collect();
    items.sort_by(|a, b| (&a.original, a.entry.size).cmp(&(&b.original, b.entry.size)));
    items
}

fn names(tree: &Tree) -> Vec<String> {
    let top = tree.local().path;
    let items = trashed(tree).into_iter();
    let name = |item: Trashed| item.original.relative_to(&top).unwrap().to_owned();
    items.map(name).collect()
}

fn throw(tree: &Tree, names: &[&str]) {
    let action = Action::Trash {
        fs: Arc::new(LocalFs),
        items: names.iter().map(|name| tree.path(name)).collect(),
    };
    run(action, &[]);
}

#[test]
fn things_come_back_from_the_trash() {
    let data = tempfile::tempdir().unwrap();
    // SAFETY: this is the only test of this program, and it has no threads yet.
    unsafe { std::env::set_var("XDG_DATA_HOME", data.path()) };
    let tree = Tree::new("a.txt=1\ndocs/50% ü.txt=22\ndocs/deep/b=333\nlink->a.txt\nstays=S");
    throw(&tree, &["a.txt", "docs", "link"]);
    // Two files with the same name.
    tree.add("a.txt=another");
    throw(&tree, &["a.txt"]);
    tree.expect("stays=S");

    let items = trashed(&tree);
    assert_eq!(names(&tree), ["a.txt", "a.txt", "docs", "link"]);
    let kinds: Vec<_> = items.iter().map(|item| item.entry.kind).collect();
    assert_eq!(kinds[..3], [Kind::File, Kind::File, Kind::Dir]);
    assert!(
        items
            .iter()
            .all(|item| item.entry.name == item.original.name().unwrap())
    );
    let now = std::time::SystemTime::now();
    let now = now
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    assert!(
        items
            .iter()
            .all(|item| (now - item.deleted.unwrap()).abs() < 100_000)
    );

    // Another file has taken the place in the meantime.
    tree.add("a.txt=new");
    let (end, asked) = run(Action::Restore(vec![items[0].clone()]), &[Answer::Skip]);
    assert!(matches!(asked[..], [Question::Exists { .. }]));
    assert_eq!((end.progress.items_done, end.progress.skipped), (0, 1));
    tree.expect("stays=S\na.txt=new");
    assert_eq!(names(&tree).len(), 4);
    run(
        Action::Restore(vec![items[0].clone()]),
        &[Answer::RenameAll],
    );
    tree.expect("stays=S\na.txt=new\na (2).txt=1");
    run(
        Action::Restore(vec![items[1].clone()]),
        &[Answer::Overwrite],
    );
    tree.expect("stays=S\na.txt=another\na (2).txt=1");

    // A file from the trash, whose folder went after it.
    std::fs::remove_file(tree.native("a.txt")).unwrap();
    run(Action::Restore(items[2..].to_vec()), &[]);
    throw(&tree, &["docs/deep/b"]);
    std::fs::remove_dir_all(tree.native("docs")).unwrap();
    let action = Action::Restore(trashed(&tree));
    assert_eq!(action.touched()[0].path, tree.path("docs/deep"));
    run(action, &[]);
    tree.expect("stays=S\na (2).txt=1\ndocs/deep/b=333\nlink->a.txt");
    assert!(trashed(&tree).is_empty());

    // Out of the trash for good.
    throw(&tree, &["docs", "stays"]);
    let items = trashed(&tree);
    assert_eq!(names(&tree), ["docs", "stays"]);
    let (end, _) = run(Action::Purge(vec![items[0].clone()]), &[]);
    assert_eq!(end.state, State::Finished);
    assert_eq!(names(&tree), ["stays"]);
    run(Action::Purge(trashed(&tree)), &[]);
    for folder in ["files", "info"] {
        let folder = data.path().join("Trash").join(folder);
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 0);
    }

    // The trash is on another drive than the folder.
    let far = Path::new("/dev/shm");
    let device = |path: &Path| std::fs::metadata(path).unwrap().dev();
    assert_ne!(
        device(far),
        device(data.path()),
        "this test needs two drives"
    );
    let far = tempfile::tempdir_in(far).unwrap();
    let trash = data.path().join("Trash");
    std::fs::create_dir(trash.join("files/photos")).unwrap();
    std::fs::write(trash.join("files/photos/a.jpg"), "a picture").unwrap();
    let original = far.path().join("gone/photos");
    let notes = format!(
        "[Trash Info]\nPath={}\nDeletionDate=2026-01-02T03:04:05\n",
        original.display()
    );
    std::fs::write(trash.join("info/photos.trashinfo"), notes).unwrap();
    let item = list().unwrap().into_iter();
    let item: Vec<_> = item
        .filter(|item| item.original == LocalFs::from_native(&original))
        .collect();
    let (end, _) = run(Action::Restore(item), &[]);
    assert_eq!((end.progress.items_done, end.progress.items_total), (2, 2));
    let picture = std::fs::read(original.join("a.jpg")).unwrap();
    assert_eq!(picture, b"a picture");
    for folder in ["files", "info"] {
        assert_eq!(std::fs::read_dir(trash.join(folder)).unwrap().count(), 0);
    }
}
