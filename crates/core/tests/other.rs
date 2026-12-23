mod common;

use common::{Archive, Tree};
use ferro_core::{
    pattern::{Names, Pattern},
    rename,
    search::*,
};
use ferro_vfs::*;
use std::sync::{atomic::Ordering, mpsc};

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
        text: Some(Needle::new("檔案管理", true)),
        ..Default::default()
    };
    assert_eq!(search(&tree, query), ["big5", "long", "utf8", "utf16"]);

    let tree = Tree::new("a=Hello World\nb=hello world");
    let query = |match_case| Query {
        text: Some(Needle::new("hello w", match_case)),
        ..Default::default()
    };
    assert_eq!(search(&tree, query(false)), ["a", "b"]);
    assert_eq!(search(&tree, query(true)), ["b"]);
}

/// Files with a line that matches a regular expression.
fn matching(tree: &Tree, regex: &str) -> Vec<String> {
    let query = Query {
        text: Some(Needle::regex(regex, true).unwrap()),
        ..Default::default()
    };
    search(tree, query)
}

#[test]
fn regular_expressions_work_in_every_encoding() {
    let text = "第一行\r\n價格：NT$1234 元整\r\n這是一份以傳統編碼儲存的繁體中文文件。\r\n";
    let tree = Tree::new("other=price: NT$12 only");
    let write = |name: &str, data: &[u8]| std::fs::write(tree.native(name), data).unwrap();
    write("utf8", text.as_bytes());
    write("utf8 mark", "\u{feff}價格：NT$5678 元\r\n".as_bytes());
    write("big5", &encoding_rs::BIG5.encode(text).0);
    let units = |unit: fn(u16) -> [u8; 2]| text.encode_utf16().flat_map(unit).collect::<Vec<_>>();
    write(
        "utf16 le",
        &[vec![0xFF, 0xFE], units(u16::to_le_bytes)].concat(),
    );
    write(
        "utf16 be",
        &[vec![0xFE, 0xFF], units(u16::to_be_bytes)].concat(),
    );
    let all = ["big5", "utf8", "utf8 mark", "utf16 be", "utf16 le"];
    assert_eq!(matching(&tree, r"^價格：.*\d{4} 元"), all);
    assert_eq!(
        matching(&tree, r"整$"),
        ["big5", "utf8", "utf16 be", "utf16 le"]
    );
    assert_eq!(matching(&tree, r"^NT|\d{5}"), Vec::<String>::new());
    assert_eq!(matching(&tree, r"NT\$\d\d\b"), ["other"]);
    // Text around bytes that are none is still found.
    write("binary", b"\0\x01\xff\xfe\x80key=42;\0\0\xff");
    assert_eq!(matching(&tree, r"key=\d+"), ["binary"]);
    assert!(Needle::regex("a(", true).is_err());
}

#[test]
fn regular_expressions_see_over_the_borders_of_blocks() {
    const BLOCK: usize = 256 << 10;
    let tree = Tree::new("");
    // The words begin before the first border, on it or after it.
    for (name, distance) in [("before", 6), ("on", 0), ("half", 3)] {
        let mut data = vec![b'-'; BLOCK - distance];
        data.extend_from_slice(b"foobar baz\n");
        data.extend_from_slice(&vec![b'-'; BLOCK]);
        std::fs::write(tree.native(name), data).unwrap();
    }
    let all = ["before", "half", "on"];
    assert_eq!(matching(&tree, r"fo+bar\s\w+$"), all);
    assert_eq!(matching(&tree, r"-foobar"), all);
    let nothing: [&str; 0] = [];
    for not_there in [
        r"^foobar",
        r"\Boobar\b baz-",
        r"foobar$",
        r"foo\b",
        r"^oobar",
    ] {
        assert_eq!(matching(&tree, not_there), nothing, "{not_there}");
    }
    // A line that ends exactly at the border, and one that fills two blocks
    let mut data = vec![b'-'; BLOCK - 5];
    data.extend_from_slice(b"\nend\nnext");
    std::fs::write(tree.native("line"), data).unwrap();
    assert_eq!(matching(&tree, r"^end$"), ["line"]);
    assert_eq!(matching(&tree, r"^next$"), ["line"]);
}

#[test]
fn folders_can_be_left_out() {
    let tree = Tree::new(
        ".git/a=1\n.github/a=1\nsrc/a=1\nsrc/target/a=1\nsrc/targets/a=1\ntarget/deep/a=1\n.b=1",
    );
    let query = |skip: &str, skip_hidden| Query {
        skip: Names::new(skip),
        skip_hidden,
        name: Pattern::new("|src"),
        ..Default::default()
    };
    let found = search(&tree, query(".git; Target", false));
    let expected = [
        ".b",
        ".github",
        ".github/a",
        "src/a",
        "src/targets",
        "src/targets/a",
    ];
    assert_eq!(found, expected);
    let found = search(&tree, query("targ*", true));
    // Windows does not hide them because of their name.
    if cfg!(unix) {
        assert_eq!(found, ["src/a"], "nothing from hidden folders");
    }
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
    let changes_there = changes("a>x a/b>y a/b/c>d a/b/d>c a/e>z f>g");
    let results = rename::apply_anywhere(&LocalFs, &changes_there);
    let failed: Vec<_> = (0..results.len())
        .filter(|&i| results[i].is_err())
        .collect();
    assert_eq!(failed, [5], "{results:?}");
    tree.expect("x/y/d=1\nx/y/c=2\nx/z=3\nf=4\ng=5");
    let changes_back = changes("x>a x/y>b x/y/d>c x/y/c>d x/z>e");
    let results = rename::apply_anywhere(&LocalFs, &changes_back);
    assert!(results.iter().all(|result| result.is_ok()), "{results:?}");
    tree.expect("a/b/c=1\na/b/d=2\na/e=3\nf=4\ng=5");
}

#[test]
fn items_in_an_archive_are_renamed_all_at_once() {
    let place = Tree::new("a.zip=");
    let archive = Archive::new("a/b=1\na/c=2\nd=3", place.local().child("a.zip"));
    let changes = |text| {
        let pairs = pairs(text).into_iter();
        let changes = pairs.map(|(path, name)| (VPath::new(&path), name));
        changes.collect::<Vec<_>>()
    };
    let results = rename::apply_anywhere(&archive, &changes("a>x a/b>c a/c>b"));
    assert!(results.iter().all(|result| result.is_ok()), "{results:?}");
    archive.content.expect("d=3\nx/b=2\nx/c=1");
    assert_eq!(archive.syncs.load(Ordering::Relaxed), 1);

    // If that does not work, nothing was renamed.
    archive.failures.lock().unwrap().push(ErrorKind::NoSpace);
    let results = rename::apply_anywhere(&archive, &changes("x/b>e d>x"));
    let results: Vec<_> = results.into_iter().map(|r| r.unwrap_err().kind).collect();
    assert_eq!(results, [ErrorKind::NoSpace, ErrorKind::AlreadyExists]);
    archive.content.expect("d=3\nx/b=2\nx/c=1");
}
