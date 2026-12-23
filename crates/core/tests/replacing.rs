//! Replacing files when there is little space, or when they are large.

mod common;

use common::{Remote, Tree};
use ferro_core::{Location, jobs::*};
use ferro_vfs::*;
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

fn wait_until(job: &Job, condition: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let start = Instant::now();
    loop {
        let snapshot = job.snapshot();
        if condition(&snapshot) {
            return snapshot;
        }
        let waited = start.elapsed();
        assert!(waited < Duration::from_secs(20), "stuck: {snapshot:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Copies everything from one folder to another, and always wants to replace
/// what is there. Returns the other questions, one for each answer.
fn replace(from: Location, to: Location, limit: Option<u64>, answers: &[Answer]) -> Vec<Question> {
    replace_by(Action::Copy, from, to, limit, answers)
}

fn replace_by(
    action: fn(Transfer) -> Action,
    from: Location,
    to: Location,
    limit: Option<u64>,
    answers: &[Answer],
) -> Vec<Question> {
    let mut items: Vec<_> = from.fs.list(&from.path).unwrap();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let action = action(Transfer {
        items: items
            .iter()
            .map(|item| from.path.child(&item.name))
            .collect(),
        from: from.fs,
        to,
        new_name: None,
        ask_above: limit,
    });
    let job = Job::start(action, &Queue::new(1), || {});
    let mut answers = answers.iter();
    let mut asked = Vec::new();
    loop {
        let snapshot = wait_until(&job, |s| s.question.is_some() || s.state.is_over());
        match snapshot.question {
            None => break,
            Some(Question::Exists { .. }) => job.answer(Answer::OverwriteAll),
            Some(question) => {
                let answer = answers.next();
                job.answer(answer.unwrap_or_else(|| panic!("{question:?}")).clone());
                asked.push(question);
            }
        }
    }
    assert_eq!(answers.count(), 0, "answers are left: {asked:?}");
    asked
}

fn remote(tree: &Tree) -> Location {
    Location::new(Remote::working(), tree.path(""))
}

/// What a question about replacing says: free bytes, whether both fit, and
/// whether writing over the old file is possible.
#[track_caller]
fn details(question: &Question) -> (Option<u64>, bool, Direct) {
    match question {
        Question::Replace {
            free, fits, direct, ..
        } => (*free, *fits, *direct),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn nothing_is_asked_while_there_is_room() {
    let (source, target) = (Tree::new("a=newer"), Tree::new("a=old"));
    let (to, _) = Remote::with_disk(&target, 8);
    assert!(replace(source.local(), to, None, &[]).is_empty());
    target.expect("a=newer");
}

#[test]
fn too_little_room_for_both_is_noticed_before() {
    for (answers, expected) in [
        (vec![Answer::Directly], "a=newer"),
        (vec![Answer::Skip], "a=old"),
        // The user may know better. If not, nothing is lost.
        (vec![Answer::Safely, Answer::Skip], "a=old"),
    ] {
        let (source, target) = (Tree::new("a=newer"), Tree::new("a=old"));
        let (to, _) = Remote::with_disk(&target, 7);
        let asked = replace(source.local(), to, None, &answers);
        assert_eq!(details(&asked[0]), (Some(4), false, Direct::Possible));
        if let Some(Question::Failed { error, .. }) = asked.get(1) {
            assert_eq!(error.kind, ErrorKind::NoSpace);
        }
        target.expect(expected);
        source.expect("a=newer");
    }
}

#[test]
fn the_old_file_is_not_given_up_for_one_that_cannot_fit() {
    let (source, target) = (Tree::new("a=newer"), Tree::new("a=old"));
    let (to, _) = Remote::with_disk(&target, 4);
    // The job as a whole gets a warning first.
    let answers = [Answer::Retry, Answer::Directly];
    let asked = replace(source.local(), to, None, &answers);
    assert!(matches!(asked[0], Question::NoSpace { needed: 2, free: 1 }));
    assert_eq!(details(&asked[1]), (Some(1), false, Direct::NoSpace));
    target.expect("a=old");
}

#[test]
fn space_can_be_made_while_the_question_waits() {
    let (source, target) = (Tree::new("a=newer"), Tree::new("a=old"));
    let (to, disk) = Remote::with_disk(&target, 7);
    let action = Action::Copy(Transfer {
        items: vec![source.path("a")],
        from: source.local().fs,
        to,
        new_name: None,
        ask_above: None,
    });
    let job = Job::start(action, &Queue::new(1), || {});
    wait_until(&job, |s| {
        matches!(s.question, Some(Question::Exists { .. }))
    });
    job.answer(Answer::Overwrite);
    wait_until(&job, |s| {
        matches!(s.question, Some(Question::Replace { .. }))
    });
    disk.total.store(100, Ordering::Relaxed);
    job.answer(Answer::Retry);
    let end = wait_until(&job, |s| s.question.is_some() || s.state.is_over());
    assert_eq!(end.state, State::Finished);
    target.expect("a=newer");
}

#[test]
fn unknown_space_stops_nothing() {
    let (source, target) = (Tree::new("a=newer"), Tree::new("a=old"));
    assert!(replace(source.local(), remote(&target), None, &[]).is_empty());
    target.expect("a=newer");

    // This is what file systems report that do not know their size.
    let (source, target) = (Tree::new("a="), Tree::new("a=old"));
    let (to, _) = Remote::with_disk(&target, 0);
    assert!(replace(source.local(), to, None, &[]).is_empty());
    target.expect("a=");
}

#[test]
fn only_files_above_the_limit_are_large() {
    let sources = "1=12345\n2=123456\n3=new";
    let targets = "1=old\n2=old\n3=an old one that is larger than the new one";
    for (limit, asked) in [(None, 0), (Some(6), 0), (Some(5), 1), (Some(0), 3)] {
        let (source, target) = (Tree::new(sources), Tree::new(targets));
        let answers = vec![Answer::Directly; asked];
        let questions = replace(source.local(), remote(&target), limit, &answers);
        for question in &questions {
            assert_eq!(details(question), (None, true, Direct::Possible));
        }
        target.expect(sources);
    }
    // New files are never a reason to ask.
    let (source, target) = (Tree::new(sources), Tree::new(""));
    assert!(replace(source.local(), remote(&target), Some(0), &[]).is_empty());
}

#[test]
fn one_answer_can_count_for_all() {
    let (sources, targets) = ("1=new 1\n2=new 2\n3=new 3", "1=old\n2=old\n3=old");
    for (answers, expected) in [
        (vec![Answer::SafelyAll], sources),
        (vec![Answer::DirectlyAll], sources),
        (vec![Answer::SkipAll], targets),
        (
            vec![Answer::Directly, Answer::SkipAll],
            "1=new 1\n2=old\n3=old",
        ),
        (
            vec![Answer::Skip, Answer::SafelyAll],
            "1=old\n2=new 2\n3=new 3",
        ),
    ] {
        let (source, target) = (Tree::new(sources), Tree::new(targets));
        replace(source.local(), remote(&target), Some(4), &answers);
        target.expect(expected);
    }
}

#[test]
fn the_answer_for_all_does_not_hide_a_lack_of_space() {
    // Large files are to be replaced safely, but then one does not fit.
    let targets = "1=old\n2=old";
    let (source, target) = (Tree::new("1=new1\n2=new 22"), Tree::new(targets));
    let (to, _) = Remote::with_disk(&target, 11);
    let answers = [Answer::SafelyAll, Answer::Directly];
    let asked = replace(source.local(), to, Some(3), &answers);
    assert_eq!(details(&asked[0]), (Some(5), true, Direct::Possible));
    assert_eq!(details(&asked[1]), (Some(4), false, Direct::Possible));
    target.expect("1=new1\n2=new 22");

    // Somebody who knows about it is not asked again.
    let (source, target) = (Tree::new("1=new1\n2=new2"), Tree::new(targets));
    let (to, _) = Remote::with_disk(&target, 9);
    let answers = [Answer::SafelyAll, Answer::SkipAll];
    let asked = replace(source.local(), to, None, &answers);
    assert_eq!(details(&asked[0]), (Some(3), false, Direct::Possible));
    assert!(matches!(asked[1], Question::Failed { .. }));
    target.expect(targets);
}

#[test]
fn interruptions_leave_no_half_files() {
    let break_off =
        |operation: &str, _: &VPath| (operation == "data").then_some(ErrorKind::ConnectionFailed);
    for (answer, left) in [(Answer::Safely, "a=old"), (Answer::Directly, "")] {
        for action in [Action::Copy, Action::Move] {
            let (source, target) = (Tree::new("a=newer"), Tree::new("a=old"));
            let to = Location::new(Remote::refusing(break_off), target.path(""));
            let answers = [answer.clone(), Answer::Retry, Answer::Skip];
            let asked = replace_by(action, source.local(), to, Some(0), &answers);
            assert_eq!(asked.len(), 3, "{asked:?}");
            target.expect(left);
            source.expect("a=newer");
        }
    }
}

#[test]
fn the_old_file_is_not_touched_before_there_is_something_new() {
    let unreadable =
        |operation: &str, _: &VPath| (operation == "read").then_some(ErrorKind::PermissionDenied);
    let read_only =
        |operation: &str, _: &VPath| (operation == "write").then_some(ErrorKind::PermissionDenied);
    for (from, to) in [
        (Remote::refusing(unreadable), Remote::working()),
        (Remote::working(), Remote::refusing(read_only)),
    ] {
        let (source, target) = (Tree::new("a=newer"), Tree::new("a=old"));
        let from = Location::new(from, source.path(""));
        let to = Location::new(to, target.path(""));
        replace(from, to, Some(0), &[Answer::Directly, Answer::Skip]);
        target.expect("a=old");
    }
}

#[test]
fn cancelling_leaves_no_half_file() {
    let (source, target) = (Tree::new(""), Tree::new("big=old"));
    let file = std::fs::File::create(source.native("big")).unwrap();
    file.set_len(300 << 20).unwrap();
    let action = Action::Copy(Transfer {
        items: vec![source.path("big")],
        from: source.local().fs,
        to: remote(&target),
        new_name: None,
        ask_above: Some(100 << 20),
    });
    let job = Job::start(action, &Queue::new(1), || {});
    for answer in [Answer::Overwrite, Answer::Directly] {
        wait_until(&job, |s| s.question.is_some());
        job.answer(answer);
    }
    wait_until(&job, |s| s.progress.bytes_done > 0);
    job.cancel();
    let end = wait_until(&job, |s| s.state.is_over());
    assert_eq!(end.state, State::Cancelled);
    target.expect("");
}

#[test]
fn a_file_is_never_written_over_itself() {
    // Two names of one file.
    let (source, target) = (Tree::new("a=same"), Tree::new(""));
    std::fs::hard_link(source.native("a"), target.native("a")).unwrap();
    assert!(replace(source.local(), target.local(), Some(0), &[]).is_empty());
    source.expect("a=same");
    target.expect("a=same");

    // A folder that is mounted as well.
    let tree = Tree::new("a=same");
    let (to, _) = Remote::with_disk(&tree, 5);
    let asked = replace(tree.local(), to, None, &[Answer::DirectlyAll]);
    assert_eq!(details(&asked[0]), (Some(1), false, Direct::Unsafe));
    tree.expect("a=same");
}

#[cfg(unix)]
#[test]
fn replacing_a_link_never_changes_what_it_leads_to() {
    let (source, target) = (Tree::new("a=newer"), Tree::new("other=old\na->other"));
    assert!(replace(source.local(), remote(&target), Some(0), &[]).is_empty());
    target.expect("other=old\na=newer");
}

#[cfg(unix)]
#[test]
fn an_old_link_stays_until_the_new_one_is_there() {
    let stuck = |operation: &str, _: &VPath| (operation == "rename").then_some(ErrorKind::InUse);
    let tree = Tree::new("from/a->new\nto/a->old");
    for (fs, expected) in [
        (Remote::refusing(stuck), "from/a->new\nto/a->old"),
        (Remote::working(), "from/a->new\nto/a->new"),
    ] {
        let place = |name| Location::new(fs.clone(), tree.path(name));
        let is_stuck = expected.ends_with("old");
        let answers = vec![Answer::Skip; usize::from(is_stuck)];
        replace(place("from"), place("to"), None, &answers);
        tree.expect(expected);
    }
}

#[test]
fn the_first_check_counts_the_room_that_old_files_make() {
    let (source, target) = (Tree::new("a=12345\nb=12345"), Tree::new("a=1234\nother=1"));
    // 5 bytes are free, 10 are needed, 4 of them are those of the old file.
    let (to, _) = Remote::with_disk(&target, 10);
    let asked = replace(source.local(), to, None, &[Answer::Retry, Answer::Skip]);
    assert!(matches!(asked[0], Question::NoSpace { needed: 6, free: 5 }));
    let (to, _) = Remote::with_disk(&target, 11);
    assert!(replace(source.local(), to, None, &[]).is_empty());
}
