//! Calculating checksums of files, and comparing files with them.

mod common;

use common::{Archive, Remote, Tree, run, run_job};
use ferro_core::{Location, checksum::Kind, jobs::*};
use ferro_vfs::*;
use std::{fs, sync::Arc};

const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn sum(tree: &Tree, items: &[&str], kind: Kind, save: Save) -> Action {
    Action::Sum {
        fs: Arc::new(LocalFs),
        items: items.iter().map(|item| tree.path(item)).collect(),
        kind,
        save,
    }
}

fn place(tree: &Tree, name: &str) -> Location {
    Location::new(Arc::new(LocalFs), tree.path(name))
}

fn verify(list: Location) -> Action {
    Action::Verify(vec![Proof::List(list)])
}

/// What is wrong, as paths in the tree with the reasons.
fn problems(job: &Job, tree: &Tree) -> Vec<String> {
    let problems = job.problems().into_iter().map(|problem| {
        let path = problem.path.relative_to(&tree.local().path);
        let path = path.unwrap_or("?").to_owned();
        format!("{path}: {:?} {}", problem.error.kind, problem.error.message)
    });
    problems.collect()
}

#[test]
fn checksums_are_saved_and_compared() {
    let tree = Tree::new("a.txt=abc\nfolder/b 2=\nfolder/b 10=abc\nfolder/deep/c=");
    let list = place(&tree, "folder.sha256");
    let action = sum(
        &tree,
        &["a.txt", "folder"],
        Kind::Sha256,
        Save::Together(list.clone()),
    );
    let (end, _, job) = run_job(action, &[]);
    assert_eq!((end.progress.items_done, end.progress.items_total), (4, 4));
    assert_eq!((end.progress.bytes_done, end.progress.bytes_total), (6, 6));
    assert_eq!(job.sums()[1], (tree.path("folder/b 2"), EMPTY.to_owned()));
    let text = tree.read("folder.sha256");
    let expected =
        format!("{ABC}  a.txt\n{EMPTY}  folder/b 2\n{ABC}  folder/b 10\n{EMPTY}  folder/deep/c\n");
    assert_eq!(text, expected);

    let (end, _, job) = run_job(verify(list.clone()), &[]);
    assert_eq!(end.progress.items_total, 4);
    assert_eq!(problems(&job, &tree), [""; 0]);

    // One byte is different, one file is gone, and there is something new.
    tree.add("folder/b 10=abd\nfolder/new=");
    fs::remove_file(tree.native("folder/deep/c")).unwrap();
    let (_, _, job) = run_job(verify(list), &[]);
    let found = problems(&job, &tree);
    assert!(found[0].starts_with("folder/deep/c: NotFound"), "{found:?}");
    let text = "folder/b 10: Damaged the SHA256 checksum is a52d159f";
    assert!(found[1].starts_with(text), "{found:?}");
    assert_eq!(found.len(), 2);
}

#[test]
fn every_file_can_have_its_own_list() {
    let tree = Tree::new("a=abc\nfolder/b=abc\nfolder/b.md5=old");
    let action = sum(&tree, &["a", "folder/b"], Kind::Md5, Save::Apart);
    let (_, questions) = run(action, &[Answer::Overwrite]);
    assert!(matches!(&questions[..], [Question::Exists { path, .. }]
        if path == &tree.path("folder/b.md5")));
    let value = "900150983cd24fb0d6963f7d28e17f72";
    assert_eq!(tree.read("a.md5"), format!("{value}  a\n"));
    assert_eq!(tree.read("folder/b.md5"), format!("{value}  b\n"));
}

#[test]
fn an_old_list_is_only_replaced_if_the_user_wants_that() {
    let tree = Tree::new("a=abc\nlist.sfv=old");
    let action = || {
        let save = Save::Together(place(&tree, "list.sfv"));
        sum(&tree, &["a", "list.sfv"], Kind::Crc32, save)
    };
    let (end, _) = run(action(), &[Answer::Skip]);
    assert_eq!(end.progress.skipped, 1);
    tree.expect("a=abc\nlist.sfv=old");
    let (end, _) = run(action(), &[Answer::Rename("new.sfv".into())]);
    assert_eq!(end.progress.skipped, 0);
    assert_eq!(tree.read("list.sfv"), "old");
    assert_eq!(tree.read("new.sfv"), "a 352441C2\n");
    // The list has no checksum of itself.
    run(action(), &[Answer::Overwrite]);
    assert_eq!(tree.read("list.sfv"), "a 352441C2\n");
}

#[test]
fn a_single_checksum_is_compared() {
    let tree = Tree::new("a=abc\nfolder/x=");
    let check = |name: &str, value: &str| {
        let proof = Proof::Value {
            file: place(&tree, name),
            value: value.into(),
        };
        let (_, _, job) = run_job(Action::Verify(vec![proof]), &[]);
        problems(&job, &tree)
    };
    assert_eq!(check("a", &format!(" {} ", ABC.to_uppercase())), [""; 0]);
    // It may be another kind with values of the same length.
    let blake3 = "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85";
    assert_eq!(check("a", blake3), [""; 0]);
    assert_eq!(check("a", EMPTY).len(), 1);
    assert!(check("folder", ABC)[0].starts_with("folder: IsADirectory"));
    assert!(check("missing", ABC)[0].starts_with("missing: NotFound"));
}

#[test]
fn strange_lists_are_reported() {
    let tree = Tree::new(&format!(
        "a=abc\nlist.sha256={ABC}  a\nempty.md5=\nother.md5=text"
    ));
    fs::write(
        tree.native("list.sha256"),
        format!("{ABC}  a\nhello\n{ABC} *folder\\b\n{ABC}  ../{}/a\n", {
            let folder = tree.local().path;
            folder.name().unwrap().to_owned()
        }),
    )
    .unwrap();
    let (end, _, job) = run_job(verify(place(&tree, "list.sha256")), &[]);
    assert_eq!(end.progress.items_total, 2);
    let found = problems(&job, &tree);
    let text = "list.sha256: Damaged lines without a known checksum: 2";
    assert_eq!(found[0], text);
    assert!(found[1].starts_with("folder/b: NotFound"), "{found:?}");
    assert_eq!(found.len(), 2);
    for name in ["empty.md5", "other.md5"] {
        let (_, _, job) = run_job(verify(place(&tree, name)), &[]);
        let text = format!("{name}: Damaged there are no checksums in this file");
        assert_eq!(problems(&job, &tree), [text]);
    }
}

#[test]
fn files_that_cannot_be_read_are_left_out() {
    let tree = Tree::new("a=abc\nb=abc\nc=abc");
    let fs = Remote::refusing(|operation, path| {
        let is_bad = operation == "read" && path.name() == Some("b");
        is_bad.then_some(ErrorKind::PermissionDenied)
    });
    let list = Location::new(fs.clone(), tree.path("list.md5"));
    let action = Action::Sum {
        fs: fs.clone(),
        items: ["a", "b", "c"].map(|name| tree.path(name)).to_vec(),
        kind: Kind::Md5,
        save: Save::Together(list.clone()),
    };
    let (end, questions, job) = run_job(action, &[Answer::Skip]);
    assert!(matches!(&questions[..], [Question::Failed { path, .. }] if path == &tree.path("b")));
    assert_eq!(end.progress.skipped, 1);
    assert_eq!((end.progress.bytes_done, end.progress.bytes_total), (6, 6));
    assert_eq!(job.sums().len(), 2);
    let text = tree.read("list.md5");
    assert_eq!(text.lines().count(), 2);
    // Files that cannot be read are problems, and no reason for questions.
    let text = format!("{text}900150983cd24fb0d6963f7d28e17f72  b\n");
    fs::write(tree.native("list.md5"), text).unwrap();
    let (_, questions, job) = run_job(verify(list), &[]);
    assert!(questions.is_empty());
    assert!(problems(&job, &tree)[0].starts_with("b: PermissionDenied"));
}

#[test]
fn checksums_of_files_in_an_archive_go_into_it_together() {
    let tree = Tree::new("a.zip=");
    let archive = Archive::new("a=abc\nfolder/b=abc", place(&tree, "a.zip"));
    let fs = archive.at("/").fs;
    let action = Action::Sum {
        fs: fs.clone(),
        items: vec![VPath::new("/a"), VPath::new("/folder/b")],
        kind: Kind::Crc32,
        save: Save::Apart,
    };
    let (end, _) = run(action, &[]);
    assert_eq!((end.state, end.progress.skipped), (State::Finished, 0));
    assert_eq!(archive.content.read("a.sfv"), "a 352441C2\n");
    assert_eq!(archive.content.read("folder/b.sfv"), "b 352441C2\n");
    let syncs = archive.syncs.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(syncs, 1);

    // And for files elsewhere, the list only has their names.
    let to = Tree::new("");
    let action = Action::Sum {
        fs,
        items: vec![VPath::new("/folder/b")],
        kind: Kind::Crc32,
        save: Save::Together(place(&to, "x.sfv")),
    };
    run(action, &[]);
    assert_eq!(to.read("x.sfv"), "b 352441C2\n");
}
