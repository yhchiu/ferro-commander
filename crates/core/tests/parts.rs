//! Cutting files into parts, and putting them together again.

mod common;

use common::{Archive, Remote, Tree, run};
use ferro_core::{Location, jobs::*};
use ferro_vfs::*;
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};

/// Bytes that are different everywhere.
fn content(size: usize) -> Vec<u8> {
    (0..size as u32 / 4 + 1)
        .flat_map(|number| number.wrapping_mul(2_654_435_761).to_be_bytes())
        .take(size)
        .collect()
}

fn split(tree: &Tree, name: &str, to: &Tree, part: u64) -> Action {
    Action::Split {
        fs: Arc::new(LocalFs),
        items: vec![tree.path(name)],
        to: to.local(),
        part,
        with_notes: true,
    }
}

fn combine(tree: &Tree, items: &[&str], to: &Tree) -> Action {
    Action::Combine {
        fs: Arc::new(LocalFs),
        items: items.iter().map(|item| tree.path(item)).collect(),
        to: to.local(),
    }
}

fn names(tree: &Tree) -> Vec<String> {
    let entries = LocalFs.list(&tree.local().path).unwrap();
    let mut names: Vec<_> = entries.into_iter().map(|entry| entry.name).collect();
    names.sort();
    names
}

/// What went wrong, for each question.
fn failures(questions: &[Question]) -> Vec<String> {
    let texts = questions.iter().map(|question| match question {
        Question::Failed { path, error, .. } => {
            format!("{}: {}", path.name().unwrap(), error.message)
        }
        other => format!("{other:?}"),
    });
    texts.collect()
}

#[test]
fn files_come_back_from_their_parts() {
    let tree = Tree::new("");
    const PART: usize = 1_500_000;
    for (size, count) in [(0, 1), (1, 1), (PART, 1), (PART + 1, 2), (4 * PART - 1, 4)] {
        let (parts, back) = (Tree::new(""), Tree::new(""));
        fs::write(tree.native("影片 1.mkv"), content(size)).unwrap();
        let (end, questions) = run(split(&tree, "影片 1.mkv", &parts, PART as u64), &[]);
        assert!(questions.is_empty(), "{questions:?}");
        assert_eq!((end.progress.items_done, end.progress.skipped), (1, 0));
        assert_eq!(end.progress.bytes_done, size as u64);
        let mut expected: Vec<_> = (1..=count)
            .map(|number| format!("影片 1.mkv.{number:03}"))
            .collect();
        expected.push("影片 1.mkv.crc".into());
        assert_eq!(names(&parts), expected);
        let first = fs::metadata(parts.native("影片 1.mkv.001")).unwrap().len();
        assert_eq!(first, size.min(PART) as u64);

        // One of them is enough, and more of them do not matter.
        let last = &*expected[count - 1];
        let action = combine(&parts, &[last, "影片 1.mkv.001", "影片 1.mkv.crc"], &back);
        let (end, questions) = run(action, &[]);
        assert!(questions.is_empty(), "{questions:?}");
        assert_eq!((end.progress.items_done, end.progress.skipped), (1, 0));
        assert_eq!(names(&back), ["影片 1.mkv"]);
        assert!(fs::read(back.native("影片 1.mkv")).unwrap() == content(size));
    }
}

#[test]
fn notes_are_like_those_of_others() {
    let (tree, parts) = (Tree::new("a.txt=123456789"), Tree::new(""));
    run(split(&tree, "a.txt", &parts, 4), &[]);
    let notes = "filename=a.txt\r\nsize=9\r\ncrc32=CBF43926\r\n";
    assert_eq!(parts.read("a.txt.crc"), notes);
    assert_eq!(parts.read("a.txt.002"), "5678");

    // Total Commander leaves the ending out.
    let parts = Tree::new("a.001=1234\na.002=5678\na.003=9\na.crc=\nb.001=12\nb.002=34");
    fs::write(parts.native("a.crc"), notes).unwrap();
    let back = Tree::new("");
    let (end, _) = run(combine(&parts, &["a.001", "b.001"], &back), &[]);
    assert_eq!(end.progress.items_done, 2);
    assert_eq!(names(&back), ["a.txt", "b"]);
    assert_eq!(back.read("a.txt"), "123456789");
    assert_eq!(back.read("b"), "1234");
}

#[test]
fn damaged_and_missing_parts_are_noticed() {
    let (tree, parts, back) = (Tree::new("a=123456789"), Tree::new(""), Tree::new("a=old"));
    run(split(&tree, "a", &parts, 4), &[]);
    let try_it = |answers: &[Answer]| {
        let (end, questions) = run(combine(&parts, &["a.001"], &back), answers);
        (end.progress.skipped, failures(&questions))
    };
    fs::write(parts.native("a.002"), "56x8").unwrap();
    let (skipped, questions) = try_it(&[Answer::Overwrite, Answer::Skip]);
    assert_eq!(skipped, 1);
    let text = "a: the CRC32 checksum is ";
    assert!(questions[1].starts_with(text), "{questions:?}");
    assert!(questions[1].ends_with(" instead of cbf43926"));
    fs::write(parts.native("a.002"), "567").unwrap();
    let text = "a.001: the parts have 8 bytes instead of 9";
    assert_eq!(try_it(&[Answer::Skip]), (1, vec![text.into()]));
    fs::remove_file(parts.native("a.002")).unwrap();
    let text = "a.001: a.002 is missing";
    assert_eq!(try_it(&[Answer::Skip]), (1, vec![text.into()]));
    // Nothing happened to the old file.
    assert_eq!(names(&back), ["a"]);
    assert_eq!(back.read("a"), "old");

    let text = "x.txt: this is no part of a file";
    let tree = Tree::new("x.txt=1");
    let (_, questions) = run(combine(&tree, &["x.txt"], &back), &[Answer::Skip]);
    assert_eq!(failures(&questions), [text]);
}

#[test]
fn one_question_is_enough_for_all_parts() {
    let old = "a.txt.002=old\na.txt.003=old\na.txt.crc=old\na.txt.007=old";
    let (tree, parts) = (Tree::new("a.txt=1234567"), Tree::new(old));
    let action = || split(&tree, "a.txt", &parts, 3);
    let (end, questions) = run(action(), &[Answer::Skip]);
    assert_eq!((questions.len(), end.progress.skipped), (1, 1));
    assert_eq!(names(&parts).len(), 4);

    let (_, questions) = run(action(), &[Answer::Rename("b.002".into())]);
    assert!(
        matches!(&questions[..], [Question::Exists { path, .. }] if path == &parts.path("a.txt.002"))
    );
    assert_eq!(parts.read("b.001") + &parts.read("b.003"), "1237");
    assert!(parts.read("b.crc").starts_with("filename=a.txt\r\n"));

    let (end, questions) = run(action(), &[Answer::Overwrite]);
    assert_eq!((questions.len(), end.progress.items_done), (1, 1));
    assert_eq!(parts.read("a.txt.003"), "7");
    // The one that is left from another file does not matter.
    let back = Tree::new("");
    let (_, questions) = run(combine(&parts, &["a.txt.001"], &back), &[]);
    assert!(questions.is_empty(), "{questions:?}");
    assert_eq!(back.read("a.txt"), "1234567");
}

#[test]
fn no_parts_are_left_after_an_error() {
    let (tree, parts) = (Tree::new("a=123456789"), Tree::new("b=1"));
    static WRITES: AtomicU32 = AtomicU32::new(0);
    let fs = Remote::refusing(|operation, _| {
        let is_bad = operation == "write" && WRITES.fetch_add(1, Ordering::Relaxed) > 1;
        is_bad.then_some(ErrorKind::PermissionDenied)
    });
    let action = Action::Split {
        fs: Arc::new(LocalFs),
        items: vec![tree.path("a")],
        to: Location::new(fs, parts.local().path),
        part: 2,
        with_notes: true,
    };
    let (end, questions) = run(action, &[Answer::Retry, Answer::Skip]);
    let expected = ["a.003: no write today"; 2];
    assert_eq!(failures(&questions), expected);
    assert_eq!((end.progress.skipped, end.progress.items_done), (1, 0));
    assert_eq!(names(&parts), ["b"]);

    fs::write(tree.native("a"), content(10_000)).unwrap();
    let (_, questions) = run(split(&tree, "a", &parts, 1), &[Answer::Skip]);
    assert_eq!(failures(&questions), ["a: more than 9999 parts"]);
}

#[test]
fn parts_go_into_archives_and_come_from_them() {
    let (tree, back) = (Tree::new("a=123456789\nx.zip="), Tree::new(""));
    let file = Location::new(Arc::new(LocalFs), tree.path("x.zip"));
    let archive = Archive::new("", file);
    let action = Action::Split {
        fs: Arc::new(LocalFs),
        items: vec![tree.path("a")],
        to: archive.at("/parts"),
        part: 5,
        with_notes: true,
    };
    let (end, questions) = run(action, &[]);
    assert!(questions.is_empty(), "{questions:?}");
    assert_eq!((end.state, end.progress.skipped), (State::Finished, 0));
    assert_eq!(archive.content.read("parts/a.002"), "6789");
    assert_eq!(archive.syncs.load(Ordering::Relaxed), 1);
    let action = Action::Combine {
        fs: archive.at("/").fs,
        items: vec![VPath::new("/parts/a.001")],
        to: back.local(),
    };
    run(action, &[]);
    assert_eq!(back.read("a"), "123456789");
}
