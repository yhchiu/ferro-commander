//! What jobs say about places that are full.

mod common;

use common::{Archive, Remote, Tree, run, shortage};
use ferro_core::{Location, jobs::*};
use ferro_temporary::Room;
use ferro_vfs::*;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

fn transfer(from: Location, items: &[&str], to: Location) -> Transfer {
    Transfer {
        items: items.iter().map(|item| from.path.resolve(item)).collect(),
        from: from.fs,
        to,
        new_name: None,
        options: CopyOptions::default(),
    }
}

#[test]
fn a_full_place_has_a_name() {
    let source = Tree::new("a=12345\nb=123");
    let target = Tree::new("other=1");
    let (to, _) = Remote::with_disk(&target, 7);
    let place = format!("remote://server.example{}", to.path);
    let copy = Action::Copy(transfer(source.local(), &["a", "b"], to));
    let (_, asked) = run(copy, &[Answer::Retry, Answer::Skip]);
    let Question::NoSpace(before) = &asked[0] else {
        panic!("{asked:?}");
    };
    let expected = Shortage {
        place: place.clone(),
        is_server: true,
        needed: Some(8),
        free: Some(6),
        ..Shortage::default()
    };
    assert_eq!(*before, expected);
    // The first file fits, and the second one does not.
    let Question::Failed { error, .. } = &asked[1] else {
        panic!("{asked:?}");
    };
    let shortage = error.shortage.as_deref().unwrap();
    assert_eq!((&shortage.place, shortage.is_server), (&place, true));
    assert_eq!((shortage.needed, shortage.free), (Some(3), Some(1)));
}

#[test]
fn a_limit_that_nobody_knows_is_not_explained_with_numbers() {
    // There is room, and the server refuses nevertheless.
    let source = Tree::new("a=12345");
    let target = Tree::new("");
    let (to, _) = Remote::with_disk(&target, 7000);
    let mut remote = Remote {
        disk: Some(Remote::with_disk(&target, 7000).1),
        ..Remote::default()
    };
    remote.refuse = |what, _| (what == "write").then_some(ErrorKind::NoSpace);
    let to = Location::new(Arc::new(remote), to.path);
    let copy = Action::Copy(transfer(source.local(), &["a"], to));
    let (_, asked) = run(copy, &[Answer::Skip]);
    let [Question::Failed { error, .. }] = asked.as_slice() else {
        panic!("{asked:?}");
    };
    let shortage = error.shortage.as_deref().unwrap();
    assert!(shortage.is_server && shortage.place.starts_with("remote://server.example/"));
    assert_eq!((shortage.needed, shortage.free), (None, None));
}

/// There are only so many bytes for temporary files.
struct Little;

impl Room for Little {
    fn folder(&self) -> Result<PathBuf> {
        Ok("/temporary".into())
    }
    fn take(&self, folder: &Path, bytes: u64) -> Result<()> {
        self.check(folder, bytes)
    }
    fn check(&self, folder: &Path, bytes: u64) -> Result<()> {
        if bytes <= 100 {
            return Ok(());
        }
        let shortage = Shortage {
            place: folder.display().to_string(),
            is_temporary: true,
            needed: Some(bytes),
            free: Some(100),
            ..Shortage::default()
        };
        Err(VfsError::from(ErrorKind::NoSpace).with_shortage(shortage))
    }
    fn give_back(&self, _: u64) {}
}

#[test]
fn archives_need_room_next_to_the_old_one() {
    ferro_temporary::install(Arc::new(Little));
    let source = Tree::new("a=12345");
    // The archive has 50 bytes, and is written anew.
    let around = Tree::new(&format!("a.zip={}", "z".repeat(50)));
    let archive = |total| {
        let (folder, _) = Remote::with_disk(&around, total);
        Archive::new("old=old", folder.child("a.zip"))
    };
    let copy = |archive: &Archive| Action::Copy(transfer(source.local(), &["a"], archive.at("/")));

    let enough = archive(105);
    assert!(run(copy(&enough), &[]).1.is_empty());
    enough.content.expect("a=12345\nold=old");
    let little = archive(104);
    let (_, asked) = run(copy(&little), &[Answer::Retry]);
    assert_eq!(shortage(&asked[0]), (55, 54));
    let Question::NoSpace(what) = &asked[0] else {
        unreachable!();
    };
    // It is only the most that it can be, and about the folder with the archive.
    assert!(what.is_most && what.is_server && !what.is_temporary);
    let folder = format!("remote://server.example{}", around.path(""));
    assert_eq!(what.place, folder);
    little.content.expect("a=12345\nold=old");

    // The same if it turns out to be so at the end.
    let little = archive(104);
    little.failures.lock().unwrap().push(ErrorKind::NoSpace);
    let (_, asked) = run(copy(&little), &[Answer::Retry, Answer::Skip]);
    let Question::Failed { error, .. } = &asked[1] else {
        panic!("{asked:?}");
    };
    assert_eq!(error.shortage.as_deref(), Some(what));
    little.content.expect("old=old");

    // Deleting something needs room as well.
    let little = archive(99);
    let items = vec![VPath::new("/old")];
    let delete = Action::Delete {
        fs: little.at("/").fs,
        items,
    };
    let (_, asked) = run(delete, &[Answer::Retry]);
    assert_eq!(shortage(&asked[0]), (50, 49));
}

#[test]
fn archives_on_servers_can_need_room_on_this_computer() {
    ferro_temporary::install(Arc::new(Little));
    let source = Tree::new(&format!("a={}\nb=b", "a".repeat(101)));
    let around = Tree::new("a.7z=old");
    let archive = |drafts| {
        let (folder, _) = Remote::with_disk(&around, 1000);
        let mut archive = Archive::new("", folder.child("a.7z"));
        archive.drafts = drafts;
        archive
    };
    let ask = |drafts, item, answers| {
        let copy = transfer(source.local(), &[item], archive(drafts).at("/"));
        run(Action::Copy(copy), answers).1
    };
    assert!(ask(false, "a", &[]).is_empty() && ask(true, "b", &[]).is_empty());
    let asked = ask(true, "a", &[Answer::Retry]);
    let [Question::NoSpace(what)] = asked.as_slice() else {
        panic!("{asked:?}");
    };
    assert!(what.is_temporary && what.is_most);
    assert_eq!(
        (what.place.as_str(), what.needed),
        ("/temporary", Some(101))
    );
}
