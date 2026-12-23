//! Going on with copies that were interrupted.

mod common;

use common::{Line, Remote, Tree};
use ferro_core::{Location, jobs::*};
use ferro_vfs::*;
use std::{
    fs,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

const MB: usize = 1 << 20;

/// Bytes that are nowhere the same.
fn data(length: usize) -> Vec<u8> {
    let mut state = 7_u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 24) as u8
    };
    (0..length).map(|_| next()).collect()
}

fn write(tree: &Tree, name: &str, data: &[u8], time: i64) {
    fs::write(tree.native(name), data).unwrap();
    tree.set_time(name, time);
}

/// Runs a job and returns its questions, one for each answer.
fn run(
    action: fn(Transfer) -> Action,
    from: Location,
    to: Location,
    answers: &[Answer],
) -> (Vec<Question>, Snapshot) {
    let mut items: Vec<_> = from.fs.list(&from.path).unwrap();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let items = items.iter().map(|item| from.path.child(&item.name));
    let action = action(Transfer {
        items: items.collect(),
        from: from.fs,
        to,
        new_name: None,
        ask_above: None,
    });
    let job = Job::start(action, &Queue::new(1), || {});
    let mut answers = answers.iter();
    let mut asked = Vec::new();
    let start = Instant::now();
    let end = loop {
        let snapshot = job.snapshot();
        if snapshot.state.is_over() {
            break snapshot;
        }
        if let Some(question) = snapshot.question {
            let answer = answers.next();
            job.answer(answer.unwrap_or_else(|| panic!("{question:?}")).clone());
            asked.push(question);
        }
        assert!(start.elapsed() < Duration::from_secs(20), "stuck");
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(answers.count(), 0, "answers are left: {asked:?}");
    (asked, end)
}

#[track_caller]
fn is_resumable(question: &Question) -> bool {
    match question {
        Question::Exists { resumable, .. } => *resumable,
        _ => panic!("{question:?}"),
    }
}

#[test]
fn what_is_missing_is_added() {
    let whole = data(9 * MB + 5);
    // Less than what is compared, more than that, and one byte is missing.
    for there in [1, 3 * MB, 7 * MB + 3, whole.len() - 1] {
        let (source, target) = (Tree::new(""), Tree::new(""));
        write(&source, "film", &whole, 1_000);
        write(&target, "film", &whole[..there], 2_000);
        let line = Line::new();
        let to = Location::new(Remote::with_line(&line), target.path(""));
        let (asked, end) = run(Action::Copy, source.local(), to, &[Answer::Resume]);
        assert!(is_resumable(&asked[0]));
        assert!(fs::read(target.native("film")).unwrap() == whole, "{there}");
        let written = line.written.load(Ordering::Relaxed) as usize;
        assert_eq!(written, whole.len() - there);
        let read = line.read.load(Ordering::Relaxed) as usize;
        assert_eq!(read, there.min(4 * MB), "only the end is compared");
        assert_eq!(end.progress.bytes_done, end.progress.bytes_total);
        // It is a copy like any other.
        let time = LocalFs.stat(&target.path("film")).unwrap().modified;
        assert_eq!(time, Some(1_000_000));
    }
}

#[test]
fn something_else_is_not_continued() {
    let whole = data(6 * MB);
    let mut other = whole[..5 * MB].to_vec();
    // Data that got lost on its way, as after a broken connection
    other[2 * MB..2 * MB + 9].fill(0);
    let (source, target) = (Tree::new(""), Tree::new(""));
    write(&source, "film", &whole, 1_000);
    write(&target, "film", &other, 1_000);
    let answers = [Answer::Resume, Answer::Skip];
    let (asked, end) = run(Action::Copy, source.local(), target.local(), &answers);
    assert!(is_resumable(&asked[0]) && !is_resumable(&asked[1]));
    assert!(fs::read(target.native("film")).unwrap() == other);
    assert_eq!((end.progress.bytes_done, end.progress.skipped), (0, 1));
    // The other answers still work.
    let answers = [Answer::Resume, Answer::Overwrite];
    run(Action::Copy, source.local(), target.local(), &answers);
    assert!(fs::read(target.native("film")).unwrap() == whole);
}

#[test]
fn a_changed_source_is_not_continued() {
    for (source_time, target_time, target, expected) in [
        (5_000, 1_000, "abc", false),
        // The clock of some file systems moves in steps of two seconds.
        (5_001, 5_000, "abc", true),
        (1_000, 5_000, "abc", true),
        (1_000, 5_000, "", false),
        (1_000, 5_000, "abcdef", false),
        (1_000, 5_000, "abcdefgh", false),
    ] {
        let (from, to) = (Tree::new(""), Tree::new(""));
        write(&from, "a", b"abcdef", source_time);
        write(&to, "a", target.as_bytes(), target_time);
        // Asking for it anyway leaves the file alone.
        let answer = if expected {
            Answer::Resume
        } else {
            Answer::ResumeAll
        };
        let (asked, _) = run(Action::Copy, from.local(), to.local(), &[answer]);
        assert_eq!(is_resumable(&asked[0]), expected, "{target:?}");
        let expected = if expected { "abcdef" } else { target };
        to.expect(&format!("a={expected}"));
    }
}

#[test]
fn a_whole_batch_goes_on() {
    let source = Tree::new("a=1234\nb=1234\nc/d=1234\ne=1234\nf=1234\ng=1234");
    let target = Tree::new("a=1234\nb=12\nc/d=123\ne=other\nf=xx");
    for name in ["a", "b", "c/d", "e", "f", "g"] {
        source.set_time(name, 1_000);
    }
    // `a` is asked about first, but is complete.
    let answers = [
        Answer::Skip,
        Answer::ResumeAll,
        Answer::Skip,
        Answer::Overwrite,
    ];
    let (asked, _) = run(Action::Copy, source.local(), target.local(), &answers);
    let names: Vec<_> = asked
        .iter()
        .map(|question| match question {
            Question::Exists { path, .. } => path.name().unwrap(),
            _ => panic!("{question:?}"),
        })
        .collect();
    assert_eq!(names, ["a", "b", "e", "f"]);
    target.expect("a=1234\nb=1234\nc/d=1234\ne=other\nf=1234\ng=1234");
    // Now everything is there, apart from what is something else.
    fs::write(target.native("g"), "1").unwrap();
    let answers = [
        Answer::Skip,
        Answer::Skip,
        Answer::Skip,
        Answer::Skip,
        Answer::Skip,
        Answer::ResumeAll,
    ];
    run(Action::Copy, source.local(), target.local(), &answers);
    target.expect("a=1234\nb=1234\nc/d=1234\ne=other\nf=1234\ng=1234");
}

#[test]
fn moving_compares_everything_before_the_original_goes() {
    let whole = data(6 * MB);
    for damage in [None, Some(100)] {
        let (source, target) = (Tree::new(""), Tree::new(""));
        let mut part = whole[..5 * MB + 7].to_vec();
        if let Some(position) = damage {
            part[position] ^= 1;
        }
        write(&source, "film", &whole, 1_000);
        write(&target, "film", &part, 1_000);
        let mut answers = vec![Answer::Resume];
        answers.extend(damage.map(|_| Answer::Skip));
        let from = Location::new(Remote::working(), source.path(""));
        run(Action::Move, from, target.local(), &answers);
        assert_eq!(source.native("film").exists(), damage.is_some());
        let expected = if damage.is_some() { &part } else { &whole };
        assert!(fs::read(target.native("film")).unwrap() == *expected);
    }
}

#[test]
fn trying_again_goes_on_where_it_stopped() {
    let whole = data(9 * MB);
    for (is_upload, old) in [
        (true, None),
        (false, None),
        (true, Some("old")),
        (false, Some("old")),
    ] {
        let (source, target) = (Tree::new(""), Tree::new(""));
        write(&source, "film", &whole, 1_000);
        if let Some(old) = old {
            target.add(&format!("film={old}"));
        }
        let line = Line::new();
        line.left.store(6 * MB as u64, Ordering::Relaxed);
        let remote = Remote::with_line(&line);
        let (mut from, mut to) = (source.local(), target.local());
        if is_upload {
            to.fs = remote;
        } else {
            from.fs = remote;
        }
        let mut answers = vec![Answer::Retry];
        if old.is_some() {
            answers.insert(0, Answer::Overwrite);
        }
        let (asked, end) = run(Action::Copy, from, to, &answers);
        let Some(Question::Failed { done, .. }) = asked.last() else {
            panic!("{asked:?}");
        };
        assert!((4 * MB as u64..=6 * MB as u64).contains(done), "{done}");
        assert!(fs::read(target.native("film")).unwrap() == whole);
        assert_eq!(fs::read_dir(target.native("")).unwrap().count(), 1);
        assert_eq!(end.progress.bytes_done, end.progress.bytes_total);
        let count = |count: &std::sync::atomic::AtomicU64| count.load(Ordering::Relaxed) as usize;
        if is_upload {
            assert_eq!(count(&line.written), whole.len(), "nothing is sent twice");
        } else {
            assert_eq!(count(&line.read), whole.len() + 4 * MB, "only the end is");
        }
    }
}

#[test]
fn trying_again_starts_over_if_the_source_changed() {
    let whole = data(3 * MB);
    let (source, target) = (Tree::new(""), Tree::new(""));
    write(&source, "film", &whole, 1_000);
    let line = Line::new();
    line.left.store(2 * MB as u64, Ordering::Relaxed);
    let transfer = Transfer {
        items: vec![source.path("film")],
        from: Remote::with_line(&line),
        to: target.local(),
        new_name: None,
        ask_above: None,
    };
    let job = Job::start(Action::Copy(transfer), &Queue::new(1), || {});
    let start = Instant::now();
    while job.snapshot().question.is_none() {
        assert!(start.elapsed() < Duration::from_secs(20), "stuck");
        std::thread::sleep(Duration::from_millis(1));
    }
    // The end of what was copied is still the same.
    let mut changed = whole;
    changed[5] ^= 1;
    write(&source, "film", &changed, 1_500);
    job.answer(Answer::Retry);
    while !job.snapshot().state.is_over() {
        assert!(start.elapsed() < Duration::from_secs(20), "stuck");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(fs::read(target.native("film")).unwrap() == changed);
    assert_eq!(fs::read_dir(target.native("")).unwrap().count(), 1);
}

#[test]
fn nothing_is_left_of_a_copy_that_is_given_up() {
    let source = Tree::new("a=123456");
    for (answers, expected) in [(vec![Answer::Skip], ""), (vec![Answer::Retry], "a=123456")] {
        let target = Tree::new("");
        let line = Line::new();
        line.left.store(3, Ordering::Relaxed);
        let to = Location::new(Remote::with_line(&line), target.path(""));
        run(Action::Copy, source.local(), to, &answers);
        target.expect(expected);
    }
}
