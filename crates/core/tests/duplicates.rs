//! Finding files that are there more than once.

mod common;

use common::{Remote, Tree};
use ferro_core::{Location, duplicates::*, pattern::Names, pattern::Pattern};
use ferro_vfs::ErrorKind;
use std::{fs, sync::mpsc};

fn search(place: Location, query: Query) -> (Vec<Group>, Status) {
    let (over, wait) = mpsc::channel();
    let search = Search::start(place, query, move || {
        let _ = over.send(());
    });
    wait.recv().unwrap();
    (search.take(), search.status())
}

/// Every group as sizes and paths, and the status.
fn find_in(tree: &Tree, place: Location, query: Query) -> (Vec<String>, Status) {
    let base = place.path.clone();
    let (groups, status) = search(place, query);
    let groups = groups.iter().map(|group| {
        let paths = group.copies.iter();
        let paths = paths.map(|copy| copy.path.relative_to(&base).unwrap());
        format!("{}: {}", group.size, paths.collect::<Vec<_>>().join(", "))
    });
    assert!(tree.0.path().exists() && status.over);
    assert_eq!(status.bytes_done, status.bytes_total);
    (groups.collect(), status)
}

fn find(tree: &Tree, query: Query) -> Vec<String> {
    find_in(tree, tree.local(), query).0
}

#[test]
fn files_with_the_same_contents_are_found() {
    let tree = Tree::new(
        "a=same\nb=other\nfolder/c=same\nfolder/deep/d=same\n\
         folder/e=some\ntwo=22\nfolder/two=22\nempty=\nfolder/empty=",
    );
    let (groups, status) = find_in(&tree, tree.local(), Query::default());
    assert_eq!(
        groups,
        ["4: a, folder/c, folder/deep/d", "2: two, folder/two"]
    );
    // Empty files have nothing in common.
    assert_eq!((status.folders, status.files), (3, 7));
    assert_eq!((status.links, status.unreadable), (0, 0));
}

#[test]
fn large_files_are_compared_to_the_end() {
    let tree = Tree::new("");
    let mut data = vec![b'x'; 3_000_000];
    let write = |name: &str, data: &[u8]| fs::write(tree.native(name), data).unwrap();
    write("a", &data);
    write("b", &data);
    data[2_999_999] = b'y';
    write("different at the end", &data);
    write("different at the end 2", &data);
    data[0] = b'y';
    write("different at the start", &data);
    let expected = [
        "3000000: a, b",
        "3000000: different at the end, different at the end 2",
    ];
    assert_eq!(find(&tree, Query::default()), expected);
}

#[test]
fn the_user_decides_what_is_a_duplicate() {
    let tree = Tree::new(
        "a.txt=1234\nb.txt=1234\nfolder/A.TXT=1234\nfolder/c.jpg=abcd\n\
         .git/a.txt=1234\nbig/x=12345678\nbig/y=12345678",
    );
    let query = |change: fn(&mut Query)| {
        let mut query = Query {
            skip: Names::new(".git"),
            min_size: Some(4),
            ..Query::default()
        };
        change(&mut query);
        find(&tree, query)
    };
    let names = "4: a.txt, folder/A.TXT";
    let big = "8: big/x, big/y";
    assert_eq!(query(|_| {}), [big, "4: a.txt, b.txt, folder/A.TXT"]);
    assert_eq!(query(|query| query.same_name = true), [names]);
    assert_eq!(
        query(|query| query.size_only = true),
        [big, "4: a.txt, b.txt, folder/A.TXT, folder/c.jpg"]
    );
    assert_eq!(query(|query| query.min_size = Some(5)), [big]);
    assert_eq!(query(|query| query.name = Pattern::new("a*")), [names]);
}

#[test]
fn hard_links_are_no_duplicates() {
    let tree = Tree::new("a=same\nfolder/b=same\nc=1234567");
    fs::hard_link(tree.native("a"), tree.native("folder/link")).unwrap();
    fs::hard_link(tree.native("c"), tree.native("c2")).unwrap();
    let (groups, status) = find_in(&tree, tree.local(), Query::default());
    assert_eq!(groups, ["4: a, folder/b"]);
    assert_eq!(status.links, 2);
    // This is no matter of contents.
    let query = Query {
        size_only: true,
        ..Query::default()
    };
    assert_eq!(find(&tree, query), ["4: a, folder/b"]);
}

#[cfg(unix)]
#[test]
fn symbolic_links_are_no_duplicates() {
    let tree = Tree::new("folder/a=same\nlink->folder/a\nagain->folder");
    assert_eq!(find(&tree, Query::default()), [""; 0]);
}

#[test]
fn what_cannot_be_read_is_counted() {
    let tree = Tree::new("a=same\nb=same\nc=same\nlocked/d=same");
    let fs = Remote::refusing(|operation, path| {
        let is_bad = match operation {
            "read" => path.name() == Some("b"),
            "list" => path.name() == Some("locked"),
            _ => false,
        };
        is_bad.then_some(ErrorKind::PermissionDenied)
    });
    let place = Location::new(fs, tree.path(""));
    let (groups, status) = find_in(&tree, place, Query::default());
    assert_eq!(groups, ["4: a, c"]);
    assert_eq!(status.unreadable, 2);
}

#[test]
fn a_search_ends_when_nobody_wants_it() {
    let tree = Tree::new("a=same\nb=same");
    let (over, wait) = mpsc::channel();
    let place = Location::new(Remote::refusing(|_, _| None), tree.path(""));
    let search = Search::start(place, Query::default(), move || {
        let _ = over.send(());
    });
    drop(search);
    wait.recv().unwrap();
}
