mod common;

use common::Tree;
use ferro_core::{pattern::Pattern, rename, search::*};
use ferro_vfs::*;
use std::sync::mpsc;

fn search(tree: &Tree, query: Query) -> Vec<String> {
    let (over, wait) = mpsc::channel();
    let search = Search::start(tree.local(), query, move || {
        let _ = over.send(());
    });
    wait.recv().unwrap();
    assert!(search.status().over);
    let root = tree.path("");
    let found = search.take().into_iter();
    found
        .map(|found| {
            let path = found.dir.child(&found.entry.name);
            path.relative_to(&root).unwrap().to_owned()
        })
        .collect()
}

#[test]
fn files_are_found_by_name_size_and_time() {
    let tree = Tree::new("a.txt=1\nb/a2.TXT=333\nb/c/a10.txt=1\nb/.hidden/a.txt=1\nz.jpg=1");
    let named = || Query {
        name: Pattern::new("*.txt"),
        ..Default::default()
    };
    let all = ["a.txt", "b/a2.TXT", "b/.hidden/a.txt", "b/c/a10.txt"];
    assert_eq!(search(&tree, named()), all);
    let query = Query {
        max_depth: Some(1),
        ..named()
    };
    assert_eq!(search(&tree, query), ["a.txt", "b/a2.TXT"]);
    let query = Query {
        min_size: Some(2),
        ..Default::default()
    };
    assert_eq!(search(&tree, query), ["b/a2.TXT"]);
    tree.set_time("z.jpg", 1_000_000_000);
    let query = Query {
        modified_before: Some(1_100_000_000_000),
        ..Default::default()
    };
    assert_eq!(search(&tree, query), ["z.jpg"]);
}

#[test]
fn text_is_found_in_every_encoding() {
    let tree = Tree::new("utf8=前面 檔案管理 後面\nnothing=別的\nfolder/");
    let text = "前面 檔案管理 後面";
    let (big5, _, _) = encoding_rs::BIG5.encode(text);
    std::fs::write(tree.native("big5"), big5).unwrap();
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(tree.native("utf16"), utf16).unwrap();
    // A match across the border between two blocks.
    let mut long = vec![b'x'; (256 << 10) - 4];
    long.extend_from_slice("檔案管理".as_bytes());
    std::fs::write(tree.native("long"), long).unwrap();
    let query = Query {
        text: "檔案管理".into(),
        match_case: true,
        ..Default::default()
    };
    assert_eq!(search(&tree, query), ["big5", "long", "utf8", "utf16"]);

    let tree = Tree::new("a=Hello World\nb=hello world");
    let query = |match_case| Query {
        text: "hello w".into(),
        match_case,
        ..Default::default()
    };
    assert_eq!(search(&tree, query(false)), ["a", "b"]);
    assert_eq!(search(&tree, query(true)), ["b"]);
}

#[test]
fn folders_are_measured() {
    let tree = Tree::new("a=12345\nb/c=1\nb/d/");
    let (over, wait) = mpsc::channel();
    let measure = Measure::start(tree.local(), move || {
        let _ = over.send(());
    });
    wait.recv().unwrap();
    let expected = Size {
        bytes: 6,
        files: 2,
        folders: 2,
        complete: true,
    };
    assert_eq!(measure.size(), expected);
}

fn pairs(text: &str) -> Vec<(String, String)> {
    text.split(' ')
        .map(|pair| {
            let (old, new) = pair.split_once('>').unwrap();
            (old.to_owned(), new.to_owned())
        })
        .collect()
}

#[test]
fn names_can_be_swapped_and_shifted() {
    let tree = Tree::new("1=a\n2=b\n3=c\nx=x\ny=y");
    let results = rename::apply(&LocalFs, &tree.path(""), pairs("1>2 2>3 3>4 x>y y>x"));
    assert!(results.iter().all(|r| r.result.is_ok()), "{results:?}");
    tree.expect("2=a\n3=b\n4=c\nx=y\ny=x");
    let undo = results.into_iter().map(|r| (r.new, r.old));
    rename::apply(&LocalFs, &tree.path(""), undo);
    tree.expect("1=a\n2=b\n3=c\nx=x\ny=y");
}

#[test]
fn renaming_never_replaces() {
    let tree = Tree::new("a=a\nb=b\nc=c");
    let results = rename::apply(&LocalFs, &tree.path(""), pairs("a>b c>d"));
    let failed: Vec<_> = results.iter().filter(|r| r.result.is_err()).collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(
        failed[0].result.as_ref().unwrap_err().kind,
        ErrorKind::AlreadyExists
    );
    tree.expect("a=a\nb=b\nd=c");
    let error = rename::rename(&LocalFs, &tree.path(""), "a", "x/y").unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidName);
}

#[test]
fn items_of_many_folders_are_renamed() {
    let tree = Tree::new("a/b/c=1\na/b/d=2\na/e=3\nf=4\ng=5");
    let changes = |text| {
        let pairs = pairs(text).into_iter();
        let changes = pairs.map(|(path, name)| (tree.path(&path), name));
        changes.collect::<Vec<_>>()
    };
    let changes_there = changes("a>A a/b>B a/b/c>d a/b/d>c a/e>E f>g");
    let results = rename::apply_anywhere(&LocalFs, &changes_there);
    let failed: Vec<_> = (0..results.len())
        .filter(|&i| results[i].is_err())
        .collect();
    assert_eq!(failed, [5], "{results:?}");
    tree.expect("A/B/d=1\nA/B/c=2\nA/E=3\nf=4\ng=5");
    let changes_back = changes("A>a A/B>b A/B/d>c A/B/c>d A/E>e");
    let results = rename::apply_anywhere(&LocalFs, &changes_back);
    assert!(results.iter().all(|result| result.is_ok()), "{results:?}");
    tree.expect("a/b/c=1\na/b/d=2\na/e=3\nf=4\ng=5");
}
