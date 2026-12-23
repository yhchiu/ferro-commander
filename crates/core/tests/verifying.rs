//! Reading copies again to compare them with the original.

mod common;

use common::{Line, Remote, Tree, run};
use ferro_core::{Location, jobs::*};
use ferro_vfs::*;
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

const MB: usize = 1 << 20;

fn data(length: usize) -> Vec<u8> {
    (0..length).map(|index| (index % 251) as u8).collect()
}

/// Copies or moves the only file of a tree, and returns the questions.
fn put(
    action: fn(Transfer) -> Action,
    from: Location,
    to: Location,
    verify: bool,
    answers: &[Answer],
) -> (Progress, Vec<Question>) {
    let items = from.fs.list(&from.path).unwrap();
    let transfer = Transfer {
        items: vec![from.path.child(&items[0].name)],
        from: from.fs,
        to,
        new_name: None,
        options: CopyOptions {
            verify,
            ..Default::default()
        },
    };
    let (end, asked) = run(action(transfer), answers);
    (end.progress, asked)
}

#[track_caller]
fn assert_damaged(question: &Question) {
    match question {
        Question::Failed { error, done, .. } => {
            assert_eq!(error.kind, ErrorKind::Damaged);
            assert_eq!(*done, 0, "all of it has to be copied again");
        }
        _ => panic!("{question:?}"),
    }
}

#[test]
fn damaged_copies_are_noticed() {
    let whole = data(3 * MB);
    for (moves, old) in [(false, None), (false, Some("old")), (true, None)] {
        let action = if moves { Action::Move } else { Action::Copy };
        for (answer, is_repaired) in [(Answer::Retry, true), (Answer::Skip, false)] {
            let (source, target) = (Tree::new(""), Tree::new(""));
            fs::write(source.native("film"), &whole).unwrap();
            let mut answers = vec![answer];
            if let Some(old) = old {
                target.add(&format!("film={old}"));
                answers.insert(0, Answer::Overwrite);
            }
            let position = Arc::new(AtomicU64::new(2 * MB as u64 + 77));
            let to = Location::new(Remote::with_damage(&position), target.path(""));
            // Two file systems, so that moving means copying
            let (progress, asked) = put(action, source.local(), to, true, &answers);
            assert_damaged(asked.last().unwrap());
            let is_moved = is_repaired && moves;
            assert_eq!(source.native("film").exists(), !is_moved);
            if is_repaired {
                assert!(fs::read(target.native("film")).unwrap() == whole);
                assert_eq!(progress.bytes_checked, whole.len() as u64);
                assert!((progress.fraction() - 1.0).abs() < 0.001);
            } else {
                target.expect(&old.map(|old| format!("film={old}")).unwrap_or_default());
            }
        }
    }
}

#[test]
fn nothing_is_read_again_unless_wanted() {
    let source = Tree::new("a=123456");
    for (verify, expected) in [(false, 0), (true, 6)] {
        let target = Tree::new("");
        let line = Line::new();
        let to = Location::new(Remote::with_line(&line), target.path(""));
        let (progress, _) = put(Action::Copy, source.local(), to, verify, &[]);
        assert_eq!(line.read.load(Ordering::Relaxed), expected);
        assert_eq!(progress.bytes_checked, expected);
        target.expect("a=123456");
    }
}

#[test]
fn what_was_there_before_is_compared_as_well() {
    let whole = data(9 * MB);
    let source = Tree::new("");
    fs::write(source.native("film"), &whole).unwrap();
    // Far from the end, where nobody looks without being asked
    let mut part = whole[..6 * MB].to_vec();
    part[10] ^= 1;
    for (verify, expected) in [(false, 1), (true, 2)] {
        let target = Tree::new("");
        fs::write(target.native("film"), &part).unwrap();
        let answers = [Answer::Resume, Answer::Overwrite];
        let answers = &answers[..expected];
        let (_, asked) = put(
            Action::Copy,
            source.local(),
            target.local(),
            verify,
            answers,
        );
        assert_eq!(asked.len(), expected);
        assert_eq!(fs::read(target.native("film")).unwrap() == whole, verify);
    }
    // A part that is right is completed, and the damage is in what is added.
    for damage in [None, Some(7 * MB as u64)] {
        let target = Tree::new("");
        fs::write(target.native("film"), &whole[..6 * MB]).unwrap();
        let position = Arc::new(AtomicU64::new(damage.unwrap_or(u64::MAX)));
        let to = Location::new(Remote::with_damage(&position), target.path(""));
        let mut answers = vec![Answer::Resume];
        answers.extend(damage.map(|_| Answer::Overwrite));
        put(Action::Copy, source.local(), to, true, &answers);
        assert!(fs::read(target.native("film")).unwrap() == whole);
    }
}

#[test]
fn a_connection_can_break_while_verifying() {
    let whole = data(6 * MB);
    let (source, target) = (Tree::new(""), Tree::new(""));
    fs::write(source.native("film"), &whole).unwrap();
    let line = Line::new();
    line.left.store(8 * MB as u64, Ordering::Relaxed);
    let to = Location::new(Remote::with_line(&line), target.path(""));
    let (_, asked) = put(Action::Copy, source.local(), to, true, &[Answer::Retry]);
    assert!(matches!(asked[..], [Question::Failed { done, .. }] if done == whole.len() as u64));
    let written = line.written.load(Ordering::Relaxed);
    assert_eq!(written, whole.len() as u64, "it is only read again");
    assert!(fs::read(target.native("film")).unwrap() == whole);
}
