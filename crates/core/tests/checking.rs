//! Reading archives to find out whether they are intact.

mod common;

use common::{Packed, Remote, Tree};
use ferro_core::{Location, jobs::*};
use ferro_vfs::*;
use std::sync::{Arc, Mutex};

fn packed(tree: &Tree, failures: &[(&'static str, ErrorKind)]) -> (Arc<Packed>, Location) {
    let packed = Arc::new(Packed {
        file: Location::new(Remote::working(), VPath::new("/files.zip")),
        order: &["c", "a", "dir", "b"],
        read: Mutex::default(),
        is_slow: false,
        refusal: None,
        failures: failures.to_vec(),
    });
    let place = Location::new(packed.clone(), tree.local().path);
    (packed, place)
}

fn check(archives: Vec<Location>) -> Job {
    Job::start(Action::Check(archives), &Queue::new(1), || {})
}

/// What was found, with paths as seen from the top folder of the tree.
fn problems(job: &Job, tree: &Tree) -> Vec<(usize, String, ErrorKind)> {
    let top = tree.path("");
    let problems = job.problems().into_iter();
    let problems = problems.map(|problem| {
        let path = problem.path.relative_to(&top).unwrap().to_owned();
        (problem.archive, path, problem.error.kind)
    });
    problems.collect()
}

#[test]
fn everything_in_an_archive_is_read() {
    let tree = Tree::new("a=first\nc=third\ndir/b=second\ndir/empty/");
    let (packed, place) = packed(&tree, &[]);
    let job = check(vec![place]);
    let end = common::wait_until(&job, |s| s.state.is_over());
    assert_eq!(end.state, State::Finished);
    assert!(job.problems().is_empty());
    assert_eq!(*packed.read.lock().unwrap(), ["c", "a", "b"]);
    let progress = end.progress;
    assert_eq!((progress.items_done, progress.items_total), (3, 3));
    assert_eq!((progress.bytes_done, progress.bytes_total), (16, 16));
}

#[test]
fn damaged_files_are_noted_without_a_question() {
    let tree = Tree::new("a=first\nb=second\nc=third\ndir/b=fourth");
    let failures = [("a", ErrorKind::Damaged), ("b", ErrorKind::AuthFailed)];
    let (_, damaged) = packed(&tree, &failures);
    let (_, intact) = packed(&tree, &[]);
    let missing = Location::new(intact.fs.clone(), tree.path("missing"));
    let job = check(vec![intact, damaged, missing]);
    let end = common::wait_until(&job, |s| s.question.is_some() || s.state.is_over());
    assert_eq!(end.state, State::Finished, "{:?}", end.question);
    let expected = [
        (2, "missing", ErrorKind::NotFound),
        (1, "a", ErrorKind::Damaged),
        (1, "dir/b", ErrorKind::AuthFailed),
        (1, "b", ErrorKind::AuthFailed),
    ];
    let expected = expected.map(|(archive, path, kind)| (archive, path.to_owned(), kind));
    assert_eq!(problems(&job, &tree), expected);
    assert!((end.progress.fraction() - 1.0).abs() < 1e-6);
}

#[test]
fn a_lost_connection_is_no_damage() {
    let tree = Tree::new("a=first\nb=second");
    let (_, place) = packed(&tree, &[("a", ErrorKind::ConnectionFailed)]);
    let job = check(vec![place]);
    for answer in [Answer::Retry, Answer::Skip] {
        let snapshot = common::wait_until(&job, |s| s.question.is_some() || s.state.is_over());
        assert!(matches!(snapshot.question, Some(Question::Failed { .. })));
        // Nothing is counted twice.
        assert_eq!(snapshot.progress.bytes_done, 5);
        job.answer(answer);
    }
    common::wait_until(&job, |s| s.state.is_over());
    let expected = (0, "a".to_owned(), ErrorKind::ConnectionFailed);
    assert_eq!(problems(&job, &tree), [expected]);
}

#[test]
fn without_a_password_there_is_no_result() {
    let tree = Tree::new("a=first");
    let refused = || {
        let packed = Packed {
            file: Location::new(Remote::working(), VPath::new("/files.zip")),
            order: &[],
            read: Mutex::default(),
            is_slow: false,
            refusal: Some(ErrorKind::Cancelled.into()),
            failures: Vec::new(),
        };
        Location::new(Arc::new(packed), tree.local().path)
    };
    let end = common::wait_until(&check(vec![refused()]), |s| s.state.is_over());
    assert_eq!(end.state, State::Cancelled);

    // The others are checked all the same.
    let (packed, place) = packed(&tree, &[]);
    let job = check(vec![refused(), place]);
    let end = common::wait_until(&job, |s| s.state.is_over());
    assert_eq!(end.state, State::Finished);
    let expected = (0, String::new(), ErrorKind::Cancelled);
    assert_eq!(problems(&job, &tree), [expected]);
    assert_eq!(*packed.read.lock().unwrap(), ["a"]);
}

#[test]
fn a_check_can_be_stopped() {
    let tree = Tree::new("a=first");
    let packed = Packed {
        file: Location::new(Remote::working(), VPath::new("/files.zip")),
        order: &[],
        read: Mutex::default(),
        is_slow: true,
        refusal: None,
        failures: Vec::new(),
    };
    let job = check(vec![Location::new(Arc::new(packed), tree.local().path)]);
    common::wait_until(&job, |s| s.state == State::Scanning);
    job.cancel();
    let end = common::wait_until(&job, |s| s.state.is_over());
    assert_eq!(end.state, State::Cancelled);
    assert!(job.problems().is_empty());
}
