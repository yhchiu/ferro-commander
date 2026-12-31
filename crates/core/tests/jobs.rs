mod common;

use common::{Archive, Packed, Remote, Tree, run, wait_until};
use ferro_core::{Location, jobs::*};
use ferro_vfs::*;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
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

fn remote(tree: &Tree) -> Location {
    Location::new(Remote::working(), tree.path(""))
}

fn conflicts(asked: &[Question]) -> Vec<String> {
    let names = asked.iter().map(|question| match question {
        Question::Exists { path, .. } => path.name().unwrap().to_owned(),
        other => panic!("unexpected {other:?}"),
    });
    names.collect()
}

const PHOTOS: &str = "
    photos/a.jpg=A
    photos/trip/b.jpg=BB
    photos/trip/empty/
    note.txt=N";

#[test]
fn copies_folders_and_files() {
    for to_remote in [false, true] {
        let (source, target) = (Tree::new(PHOTOS), Tree::new(""));
        source.set_time("photos/a.jpg", 1_000_000_000);
        source.set_time("photos/trip", 1_100_000_000);
        let to = if to_remote {
            remote(&target)
        } else {
            target.local()
        };
        let (end, _) = run(
            Action::Copy(transfer(source.local(), &["photos", "note.txt"], to)),
            &[],
        );
        source.expect(PHOTOS);
        target.expect(PHOTOS);
        let progress = end.progress;
        assert_eq!((progress.items_done, progress.items_total), (6, 6));
        assert_eq!((progress.bytes_done, progress.bytes_total), (4, 4));
        for (name, time) in [
            ("photos/a.jpg", 1_000_000_000_000),
            ("photos/trip", 1_100_000_000_000),
        ] {
            let copy = LocalFs.stat(&target.path(name)).unwrap();
            assert_eq!(copy.modified, Some(time), "{name}");
        }
    }
}

#[test]
fn copies_under_a_new_name() {
    let tree = Tree::new("a.txt=A");
    let mut transfer = transfer(tree.local(), &["a.txt"], tree.local());
    transfer.new_name = Some("b.txt".into());
    run(Action::Copy(transfer), &[]);
    tree.expect("a.txt=A\nb.txt=A");
}

#[test]
fn missing_target_folders_are_created() {
    for (moves, expected) in [
        (false, "a.txt=A\nnew/deep/a.txt=A"),
        (true, "new/deep/a.txt=A"),
    ] {
        let tree = Tree::new("a.txt=A");
        let mut transfer = transfer(tree.local(), &["a.txt"], tree.local());
        transfer.to = transfer.to.child("new").child("deep");
        run(
            if moves {
                Action::Move(transfer)
            } else {
                Action::Copy(transfer)
            },
            &[],
        );
        tree.expect(expected);
    }
}

#[test]
fn copying_to_the_same_place_duplicates() {
    let tree = Tree::new("a.tar.gz=A\ndir.d/x=X");
    let duplicate = Action::Copy(transfer(tree.local(), &["a.tar.gz", "dir.d"], tree.local()));
    run(duplicate.clone(), &[]);
    run(duplicate, &[]);
    tree.expect(
        "a.tar.gz=A\na.tar (2).gz=A\na.tar (3).gz=A
         dir.d/x=X\ndir.d (2)/x=X\ndir.d (3)/x=X",
    );
}

#[test]
fn every_answer_to_a_conflict_works() {
    let sources = "1=new\n2=new\n3=new\nfolder/4=new";
    let targets = "1=old\n2=old\n3=old\nfolder/4=old\nfolder/5=stays";
    let all = ["1", "2", "3", "folder"];
    for (answers, asked, expected) in [
        (
            vec![
                Answer::Skip,
                Answer::Overwrite,
                Answer::Rename("three".into()),
                Answer::OverwriteAll,
            ],
            vec!["1", "2", "3", "4"],
            "1=old\n2=new\n3=old\nthree=new\nfolder/4=new\nfolder/5=stays",
        ),
        (vec![Answer::SkipAll], vec!["1"], targets),
        (
            vec![Answer::Skip, Answer::OverwriteAll],
            vec!["1", "2"],
            "1=old\n2=new\n3=new\nfolder/4=new\nfolder/5=stays",
        ),
        (
            vec![Answer::RenameAll],
            vec!["1"],
            "1=old\n1 (2)=new\n2=old\n2 (2)=new\n3=old\n3 (2)=new
             folder/4=old\nfolder/4 (2)=new\nfolder/5=stays",
        ),
        (
            vec![Answer::OverwriteOlder],
            vec!["1"],
            "1=old\n2=new\n3=new\nfolder/4=new\nfolder/5=stays",
        ),
        (
            // The new name exists as well, so there is another question.
            vec![Answer::Rename("2".into()), Answer::SkipAll],
            vec!["1", "2"],
            targets,
        ),
    ] {
        for (kind, moving) in [("copy", false), ("rename", true), ("copy and delete", true)] {
            let (source, target) = (Tree::new(sources), Tree::new(targets));
            for name in ["2", "3", "folder/4"] {
                target.set_time(name, 1_000_000_000);
            }
            source.set_time("1", 1_000_000_000);
            let to = if kind == "rename" || !moving {
                target.local()
            } else {
                remote(&target)
            };
            let transfer = transfer(source.local(), &all, to);
            let action = if moving {
                Action::Move(transfer)
            } else {
                Action::Copy(transfer)
            };
            let (end, questions) = run(action, &answers);
            assert_eq!(conflicts(&questions), asked, "{kind} {answers:?}");
            target.expect(expected);
            if !moving {
                source.expect(sources);
            } else {
                // Nothing got lost: what was not moved is still there.
                let moved = target.text().matches("=new").count();
                let left = source.text().matches("=new").count();
                assert_eq!(moved + left, 4, "{kind} {answers:?}");
            }
            assert_eq!(
                end.progress.skipped > 0,
                expected.matches("=new").count() < 4
            );
        }
    }
}

#[test]
fn a_folder_never_replaces_a_file() {
    let (source, target) = (Tree::new("a/x=X\nb=B"), Tree::new("a=A\nb/y=Y"));
    let action = Action::Copy(transfer(source.local(), &["a", "b"], target.local()));
    let (_, asked) = run(action, &[Answer::OverwriteAll, Answer::Overwrite]);
    for question in asked {
        assert!(matches!(
            question,
            Question::Exists {
                replaceable: false,
                ..
            }
        ));
    }
    target.expect("a=A\nb/y=Y");
}

#[test]
fn moves_by_renaming_and_by_copying() {
    for to_remote in [false, true] {
        let (source, target) = (Tree::new(PHOTOS), Tree::new("photos/c=C"));
        let to = if to_remote {
            remote(&target)
        } else {
            target.local()
        };
        let items = ["photos", "note.txt"];
        run(Action::Move(transfer(source.local(), &items, to)), &[]);
        source.expect("");
        target.expect(&format!("{PHOTOS}\nphotos/c=C"));
    }
}

#[test]
fn folders_do_not_go_into_themselves() {
    let tree = Tree::new("a/b/\na/x=X");
    let into = tree.local().child("a").child("b");
    for action in [Action::Copy, Action::Move] {
        let action = action(transfer(tree.local(), &["a"], into.clone()));
        let (_, asked) = run(action, &[Answer::Skip]);
        assert!(matches!(asked[0], Question::IntoItself { .. }));
    }
    tree.expect("a/b/\na/x=X");
}

#[cfg(unix)]
#[test]
fn links_are_copied_as_links_or_as_files() {
    let items = "real/x=X\nfile=F\nto-file->file\nto-dir->real\nbroken->nowhere\nin/loop->../in";
    let source = Tree::new(items);
    let all = ["real", "file", "to-file", "to-dir", "broken", "in"];

    let target = Tree::new("");
    run(
        Action::Copy(transfer(source.local(), &all, target.local())),
        &[],
    );
    target.expect(items);

    let target = Tree::new("");
    let action = Action::Copy(transfer(source.local(), &all, remote(&target)));
    let (_, asked) = run(action, &[Answer::Skip, Answer::Skip]);
    assert_eq!(asked.len(), 2, "the broken link and the loop: {asked:?}");
    target.expect("real/x=X\nfile=F\nto-file=F\nto-dir/x=X\nin/");
}

#[cfg(unix)]
#[test]
fn moving_a_link_leaves_what_it_points_to_alone() {
    let source = Tree::new("real/x=X\nto-dir->real\nto-file->real/x");
    let target = Tree::new("");
    let items = ["to-dir", "to-file"];
    run(
        Action::Move(transfer(source.local(), &items, remote(&target))),
        &[],
    );
    source.expect("real/x=X");
    target.expect("to-dir/x=X\nto-file=X");
}

#[cfg(unix)]
#[test]
fn deletes_everything_but_the_targets_of_links() {
    let tree = Tree::new("keep/x=X\nd/sub/y=Y\nd/link->../keep\nz=Z");
    let action = Action::Delete {
        fs: std::sync::Arc::new(LocalFs),
        items: vec![tree.path("d"), tree.path("z")],
    };
    let (end, _) = run(action, &[]);
    tree.expect("keep/x=X");
    assert_eq!(end.progress.items_done, 5);
}

#[test]
fn errors_can_be_retried_and_skipped() {
    let refuse = |operation: &str, path: &VPath| {
        (operation == "read" && path.name().unwrap().starts_with("bad"))
            .then_some(ErrorKind::PermissionDenied)
    };
    let source = Tree::new("d/bad1=1\nd/bad2=2\nd/bad3=3\nd/good=4");
    let from = Location::new(Remote::refusing(refuse), source.path(""));
    let target = Tree::new("");
    let action = Action::Move(transfer(from, &["d"], target.local()));
    let (end, asked) = run(action, &[Answer::Retry, Answer::Skip, Answer::SkipAll]);
    let paths: Vec<_> = asked
        .iter()
        .map(|question| match question {
            Question::Failed { path, error, .. } => {
                assert_eq!(error.kind, ErrorKind::PermissionDenied);
                path.name().unwrap()
            }
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(paths[0], paths[1], "a retry concerns the same file");
    assert_ne!(paths[1], paths[2]);
    // Nothing is deleted that did not arrive, and no part files are left.
    target.expect("d/good=4");
    source.expect("d/bad1=1\nd/bad2=2\nd/bad3=3");
    assert_eq!(end.progress.skipped, 3);
}

#[test]
fn deleting_stops_at_what_cannot_be_deleted() {
    let refuse = |operation: &str, path: &VPath| {
        (operation == "remove" && path.name() == Some("busy")).then_some(ErrorKind::InUse)
    };
    let tree = Tree::new("d/sub/busy=1\nd/other=2");
    let action = Action::Delete {
        fs: Remote::refusing(refuse),
        items: vec![tree.path("d")],
    };
    let (_, asked) = run(action, &[Answer::Skip]);
    assert_eq!(asked.len(), 1, "no complaints about folders: {asked:?}");
    tree.expect("d/sub/busy=1");
}

#[test]
fn pausing_and_cancelling() {
    let size = 300 << 20;
    let source = Tree::new("");
    std::fs::File::create(source.native("big"))
        .unwrap()
        .set_len(size)
        .unwrap();
    let target = Tree::new("");
    let action = Action::Copy(transfer(source.local(), &["big"], remote(&target)));
    let job = Job::start(action, &Queue::new(1), || {});
    wait_until(&job, |s| s.progress.bytes_done > 0);
    job.set_paused(true);
    std::thread::sleep(Duration::from_millis(50));
    let first = job.snapshot();
    std::thread::sleep(Duration::from_millis(50));
    let second = job.snapshot();
    assert!(first.paused && first.state == State::Running);
    assert_eq!(first.progress.bytes_done, second.progress.bytes_done);
    assert!(first.progress.bytes_done < size);
    job.cancel();
    let end = wait_until(&job, |s| s.state.is_over());
    assert_eq!(end.state, State::Cancelled);
    target.expect("");
}

fn packed(tree: &Tree, is_slow: bool) -> (Arc<Packed>, Location) {
    let packed = Arc::new(Packed {
        file: Location::new(Remote::working(), VPath::new("/some/files.zip")),
        order: &["c", "a", "dir", "z", "b"],
        read: Mutex::default(),
        is_slow,
        refusal: None,
        failures: Vec::new(),
    });
    let place = Location::new(packed.clone(), tree.local().path);
    (packed, place)
}

#[test]
fn files_of_archives_are_read_in_their_order() {
    let source = Tree::new("a=A\nb=B\nc=C\ndir/b=1\ndir/z=2");
    let target = Tree::new("");
    let (packed, from) = packed(&source, false);
    let items = ["a", "b", "c", "dir"];
    run(Action::Copy(transfer(from, &items, target.local())), &[]);
    assert_eq!(*packed.read.lock().unwrap(), ["c", "a", "z", "b", "b"]);
    target.expect("a=A\nb=B\nc=C\ndir/b=1\ndir/z=2");
}

#[cfg(unix)]
#[test]
fn links_in_archives_stay_links_if_possible() {
    let source = Tree::new("dir/a=A\ndir/b->a");
    let target = Tree::new("");
    let (_, from) = packed(&source, false);
    let copy = |to| Action::Copy(transfer(from.clone(), &["dir"], to));
    run(copy(target.local()), &[]);
    target.expect("dir/a=A\ndir/b->a");
    let server = Tree::new("");
    run(copy(remote(&server)), &[]);
    server.expect("dir/a=A\ndir/b->a");
}

#[test]
fn opening_an_archive_can_be_cancelled() {
    let (source, target) = (Tree::new("a=A"), Tree::new(""));
    let (_, from) = packed(&source, true);
    let action = Action::Copy(transfer(from, &["a"], target.local()));
    let job = Job::start(action, &Queue::new(1), || {});
    wait_until(&job, |s| s.state == State::Scanning);
    job.cancel();
    assert_eq!(
        wait_until(&job, |s| s.state.is_over()).state,
        State::Cancelled
    );
    target.expect("");
}

#[test]
fn without_an_answer_to_an_archive_nothing_happens() {
    let (source, target) = (Tree::new("a=A"), Tree::new(""));
    let packed = Packed {
        file: Location::new(Remote::working(), VPath::new("/files.zip")),
        order: &[],
        read: Mutex::default(),
        is_slow: false,
        refusal: Some(ErrorKind::Cancelled.into()),
        failures: Vec::new(),
    };
    let from = Location::new(Arc::new(packed), source.local().path);
    let action = Action::Copy(transfer(from, &["a"], target.local()));
    let job = Job::start(action, &Queue::new(1), || {});
    let end = wait_until(&job, |s| s.question.is_some() || s.state.is_over());
    assert_eq!(end.state, State::Cancelled);
    target.expect("");
}

#[test]
fn archives_are_unpacked_next_to_each_other_or_into_folders() {
    let first = Tree::new("a=1\nsame=1\ndir/b=1");
    let second = Tree::new("c=2\nsame=2\ndir/d=2");
    let target = Tree::new("a=0\nsecond/c=0");
    let packages = |has_folders: bool| {
        let package = |(tree, name): (&Tree, &str)| Package {
            top: packed(tree, false).1,
            folder: has_folders.then(|| name.to_owned()),
        };
        [(&first, "first"), (&second, "second")]
            .map(package)
            .to_vec()
    };
    let extract = |has_folders| Action::Extract {
        packages: packages(has_folders),
        to: target.local(),
        options: CopyOptions::default(),
    };
    let (_, asked) = run(extract(false), &[Answer::Skip, Answer::Overwrite]);
    assert_eq!(conflicts(&asked), ["a", "same"]);
    target.expect("a=0\nc=2\ndir/b=1\ndir/d=2\nsame=2\nsecond/c=0");

    let action = extract(true);
    let touched = action.touched();
    assert!(touched.contains(&target.local()) && touched.contains(&target.local().child("first")));
    let (end, asked) = run(action, &[Answer::Skip]);
    assert_eq!(conflicts(&asked), ["c"]);
    assert_eq!(end.progress.items_done + end.progress.skipped, 8);
    let folders = "first/a=1\nfirst/dir/b=1\nfirst/same=1\n\
        second/c=0\nsecond/dir/d=2\nsecond/same=2";
    target.expect(&format!("a=0\nc=2\ndir/b=1\ndir/d=2\nsame=2\n{folders}"));
}

#[test]
fn other_archives_are_unpacked_if_one_cannot_be_opened() {
    let (source, target) = (Tree::new("a=A"), Tree::new(""));
    let refused = Packed {
        file: Location::new(Remote::working(), VPath::new("/files.zip")),
        order: &[],
        read: Mutex::default(),
        is_slow: false,
        refusal: Some(ErrorKind::Cancelled.into()),
        failures: Vec::new(),
    };
    let package = |fs: Arc<dyn Vfs>| Package {
        top: Location::new(fs, source.local().path),
        folder: None,
    };
    let action = Action::Extract {
        packages: vec![
            package(Arc::new(refused)),
            package(packed(&source, false).0),
        ],
        to: target.local(),
        options: CopyOptions::default(),
    };
    let (end, _) = run(action, &[]);
    assert_eq!(end.progress.skipped, 1);
    target.expect("a=A");
}

fn syncs(archive: &Archive) -> u64 {
    archive.syncs.load(Ordering::Relaxed)
}

fn archive(content: &str) -> Archive {
    let file = VPath::new("/some/files.zip");
    Archive::new(content, Location::new(Remote::working(), file))
}

#[test]
fn everything_goes_into_an_archive_at_once() {
    let source = Tree::new(PHOTOS);
    let archive = archive("note.txt=old\nother=O");
    let copy = transfer(source.local(), &["photos", "note.txt"], archive.at("/"));
    let (end, asked) = run(Action::Copy(copy), &[Answer::Overwrite]);
    assert_eq!(conflicts(&asked), ["note.txt"]);
    assert_eq!((end.progress.skipped, end.progress.items_done), (0, 6));
    archive.content.expect(&format!("{PHOTOS}\nother=O"));
    source.expect(PHOTOS);
    assert_eq!(syncs(&archive), 1);

    // Files that a new archive has cannot be replaced.
    let mut archive = self::archive("a=old");
    archive.is_new = true;
    let source = Tree::new("a=A");
    let copy = transfer(source.local(), &["a"], archive.at("/"));
    let (_, asked) = run(Action::Copy(copy), &[Answer::RenameAll]);
    let [Question::Exists { replaceable, .. }] = asked.as_slice() else {
        panic!("{asked:?}");
    };
    assert!(!replaceable);
    archive.content.expect("a=old\na (2)=A");
}

#[test]
fn originals_are_deleted_only_when_the_archive_is_complete() {
    let items = ["photos", "note.txt"];
    for (answer, works) in [(Answer::Skip, false), (Answer::Retry, true)] {
        let source = Tree::new(PHOTOS);
        let archive = archive("");
        archive.failures.lock().unwrap().push(ErrorKind::NoSpace);
        let action = Action::Move(transfer(source.local(), &items, archive.at("/")));
        let job = Job::start(action, &Queue::new(1), || {});
        wait_until(&job, |s| s.question.is_some());
        source.expect(PHOTOS);
        archive.content.expect("");
        job.answer(answer);
        let end = wait_until(&job, |s| s.state.is_over()).progress;
        if works {
            source.expect("");
            archive.content.expect(PHOTOS);
            assert_eq!((end.skipped, end.items_done), (0, 6));
        } else {
            source.expect(PHOTOS);
            archive.content.expect("");
            assert_eq!((end.skipped, end.items_done), (6, 0));
        }
    }
}

#[test]
fn what_was_left_out_of_an_archive_stays_where_it_is() {
    let source = Tree::new("dir/a=A\ndir/b=B\ndir/deep/c=C");
    let archive = archive("dir/a=old");
    let action = Action::Move(transfer(source.local(), &["dir"], archive.at("/")));
    let (_, asked) = run(action, &[Answer::Skip]);
    assert_eq!(conflicts(&asked), ["a"]);
    source.expect("dir/a=A");
    archive.content.expect("dir/a=old\ndir/b=B\ndir/deep/c=C");
}

#[test]
fn moving_out_of_an_archive_deletes_there_at_once() {
    for fails in [false, true] {
        let archive = archive("dir/a=A\ndir/deep/b=B\nc=C\nd=D");
        let target = Tree::new("");
        let mut answers = Vec::new();
        if fails {
            archive.failures.lock().unwrap().push(ErrorKind::NoSpace);
            answers.push(Answer::Skip);
        }
        let action = Action::Move(transfer(archive.at("/"), &["dir", "c"], target.local()));
        run(action, &answers);
        target.expect("dir/a=A\ndir/deep/b=B\nc=C");
        if fails {
            archive.content.expect("dir/a=A\ndir/deep/b=B\nc=C\nd=D");
        } else {
            archive.content.expect("d=D");
            assert_eq!(syncs(&archive), 1);
        }
    }
}

#[test]
fn changes_within_an_archive_belong_together() {
    let archive = archive("dir/a=A\nb=B\nold/c=C");
    let top = archive.at("/");
    let to = |path: &str| Location::new(top.fs.clone(), VPath::new(path));
    let copy = transfer(top.clone(), &["dir", "b"], to("/new"));
    run(Action::Copy(copy), &[]);
    assert_eq!(syncs(&archive), 1);
    archive
        .content
        .expect("dir/a=A\nb=B\nold/c=C\nnew/dir/a=A\nnew/b=B");
    let moved = transfer(top.clone(), &["new/dir", "b"], to("/old"));
    run(Action::Move(moved), &[]);
    assert_eq!(syncs(&archive), 2);
    archive
        .content
        .expect("dir/a=A\nold/b=B\nold/c=C\nold/dir/a=A\nnew/b=B");
    let items = ["/old", "/new"].map(VPath::new).to_vec();
    let (fs, answers) = (top.fs, [Answer::Retry]);
    archive.failures.lock().unwrap().push(ErrorKind::NoSpace);
    run(Action::Delete { fs, items }, &answers);
    assert_eq!(syncs(&archive), 3);
    archive.content.expect("dir/a=A");
}

#[test]
fn nothing_happens_to_an_archive_that_shall_not_change() {
    const CONTENT: &str = "dir/a=A\nb=B";
    let mut archive = archive(CONTENT);
    let top = archive.at("/");
    let (source, target) = (Tree::new("n=N"), Tree::new(""));
    archive.is_refused = true;
    let refused = archive.at("/");
    let items = vec![VPath::new("/b")];
    let inside = Location::new(refused.fs.clone(), VPath::new("/new"));
    let actions = [
        Action::Copy(transfer(source.local(), &["n"], refused.clone())),
        Action::Move(transfer(source.local(), &["n"], refused.clone())),
        // Asked before the files are copied, not when they are deleted in the archive.
        Action::Move(transfer(refused.clone(), &["dir", "b"], target.local())),
        Action::Move(transfer(refused.clone(), &["b"], inside)),
        Action::Delete {
            fs: refused.fs.clone(),
            items: items.clone(),
        },
    ];
    for (index, action) in actions.into_iter().enumerate() {
        let job = Job::start(action, &Queue::new(1), || {});
        let end = wait_until(&job, |s| s.state.is_over());
        assert_eq!(end.state, State::Cancelled, "{index}");
        assert!(end.question.is_none(), "{index}");
        assert_eq!(archive.asked.load(Ordering::Relaxed), index as u64 + 1);
        archive.content.expect(CONTENT);
        source.expect("n=N");
        target.expect("");
    }
    // Reading is not a change.
    run(Action::Copy(transfer(refused, &["b"], target.local())), &[]);
    target.expect("b=B");
    assert_eq!(archive.asked.load(Ordering::Relaxed), 5);

    // One question is enough, also when the archive is written again after a problem.
    archive.failures.lock().unwrap().push(ErrorKind::NoSpace);
    run(Action::Delete { fs: top.fs, items }, &[Answer::Retry]);
    archive.content.expect("dir/a=A");
    assert_eq!(archive.asked.load(Ordering::Relaxed), 6);
}

fn patience(time: u64, is_ready: &Arc<AtomicBool>) -> Option<Patience> {
    let is_ready = is_ready.clone();
    Some(Patience {
        time: Duration::from_millis(time),
        is_ready: Box::new(move || is_ready.load(Ordering::Relaxed)),
    })
}

#[test]
fn files_that_come_later_go_into_an_archive_at_once() {
    let archive = archive("a=old");
    let top = archive.at("/");
    let (first, second) = (Tree::new("a=A\nb=B"), Tree::new("a=other\nc=C"));
    let copy = |tree: &Tree, name: &str, to: &Location| {
        Action::Copy(transfer(tree.local(), &[name], to.clone()))
    };
    let is_ready = Arc::<AtomicBool>::default();
    let start = |patience| {
        let action = copy(&first, "a", &top);
        Job::start_after(action, &Queue::new(1), || {}, patience, |_| ())
    };
    let mut job = start(patience(50, &is_ready));
    let inside = Location::new(top.fs.clone(), VPath::new("/dir"));
    let elsewhere = first.local();
    let more = [
        (copy(&first, "b", &top), true),
        // The same file again is not a second one.
        (copy(&first, "b", &top), true),
        (copy(&first, "b", &inside), false),
        (copy(&second, "c", &elsewhere), false),
        (
            Action::Move(transfer(first.local(), &["b"], top.clone())),
            false,
        ),
    ];
    for (index, (action, is_added)) in more.into_iter().enumerate() {
        assert_eq!(job.add(&action), is_added, "{index}");
    }
    // Something else changes the archive for longer than that.
    std::thread::sleep(Duration::from_millis(200));
    assert!(!job.snapshot().state.is_over());
    assert_eq!(syncs(&archive), 0);
    is_ready.store(true, Ordering::Relaxed);
    wait_until(&job, |s| s.question.is_some());
    // It is too late now.
    assert!(!job.add(&copy(&second, "c", &top)));
    job.answer(Answer::Overwrite);
    let end = wait_until(&job, |s| s.state.is_over());
    assert_eq!(end.state, State::Finished);
    assert_eq!(end.progress.items_done, 2);
    archive.content.expect("a=A\nb=B");
    assert_eq!(syncs(&archive), 1);
    assert_eq!(archive.asked.load(Ordering::Relaxed), 1);

    // Nobody has to wait for the end of the time.
    let mut job = start(patience(60_000, &is_ready));
    wait_until(&job, |s| s.state == State::Gathering);
    job.cancel();
    wait_until(&job, |s| s.state == State::Cancelled);
    assert!(!job.add(&copy(&first, "b", &top)));
    assert_eq!(syncs(&archive), 1);
}

#[test]
fn archives_are_checked_before_originals_are_deleted() {
    for is_damaging in [false, true] {
        let source = Tree::new("a=A\nb=B");
        let mut archive = archive("");
        archive.is_damaging = is_damaging;
        let mut action = transfer(source.local(), &["a", "b"], archive.at("/"));
        action.options.verify = true;
        let answers = [Answer::Retry, Answer::Skip, Answer::Skip];
        let answers = if is_damaging { &answers[..] } else { &[] };
        let (end, asked) = run(Action::Move(action), answers);
        assert!(asked.iter().all(|question| matches!(
            question,
            Question::Failed { error, .. } if error.kind == ErrorKind::Damaged
        )));
        if is_damaging {
            source.expect("a=A\nb=B");
        } else {
            source.expect("");
            archive.content.expect("a=A\nb=B");
            assert_eq!(end.progress.bytes_checked, 2);
        }
    }
}

#[test]
fn an_archive_does_not_go_into_itself() {
    let source = Tree::new("dir/a=A\ndir/new.zip=half\nb=B");
    let file = Location::new(source.local().fs, source.path("dir/new.zip"));
    let archive = Archive::new("", file);
    let items = ["dir", "b", "dir/new.zip"];
    let copy = transfer(source.local(), &items, archive.at("/"));
    run(Action::Copy(copy), &[]);
    archive.content.expect("dir/a=A\nb=B");

    // The folder cannot be deleted if the archive is in it.
    let moved = transfer(source.local(), &["dir", "b"], archive.at("/new"));
    let (_, asked) = run(Action::Move(moved), &[Answer::Skip]);
    assert!(matches!(asked[..], [Question::IntoItself { .. }]));
    source.expect("dir/a=A\ndir/new.zip=half");
}

#[cfg(unix)]
#[test]
fn links_stay_links_in_archives() {
    let source = Tree::new("dir/a=A\ndir/b->a");
    let archive = archive("");
    let copy = transfer(remote(&source), &["dir"], archive.at("/"));
    run(Action::Copy(copy), &[]);
    archive.content.expect("dir/a=A\ndir/b->a");
}

#[test]
fn above_an_archive_is_the_folder_that_it_is_in() {
    let tree = Tree::new("");
    let (packed, _) = packed(&tree, false);
    let top = Location::new(packed.clone(), VPath::root());
    let file = &packed.file;
    let folder = Location::new(file.fs.clone(), VPath::new("/some"));
    assert_eq!(top.above(), Some((folder, "files.zip".into())));
    let inner = top.child("a").child("b");
    assert_eq!(inner.above(), Some((top.child("a"), "b".into())));
    assert_eq!(inner.outermost(), *file);
    assert_eq!(file.outermost(), *file);
    assert_eq!(Location::new(file.fs.clone(), VPath::root()).above(), None);
}

#[test]
fn a_cancelled_question_ends_the_job() {
    let (source, target) = (Tree::new("a=new"), Tree::new("a=old"));
    let action = Action::Copy(transfer(source.local(), &["a"], target.local()));
    let job = Job::start(action, &Queue::new(1), || {});
    wait_until(&job, |s| s.question.is_some());
    job.cancel();
    let end = wait_until(&job, |s| s.state.is_over());
    assert!(end.state == State::Cancelled && end.question.is_none());
    target.expect("a=old");
}

#[test]
fn jobs_wait_for_their_turn() {
    let (source, target) = (Tree::new("a=new\nb=B"), Tree::new("a=old"));
    let queue = Queue::new(1);
    let copy = |name| Action::Copy(transfer(source.local(), &[name], target.local()));
    let first = Job::start(copy("a"), &queue, || {});
    wait_until(&first, |s| s.question.is_some());
    let second = Job::start(copy("b"), &queue, || {});
    let third = Job::start(copy("b"), &queue, || {});
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(second.snapshot().state, State::Queued);
    third.cancel();
    wait_until(&third, |s| s.state == State::Cancelled);
    first.answer(Answer::Skip);
    wait_until(&second, |s| s.state == State::Finished);
    target.expect("a=old\nb=B");
}

#[test]
fn the_limit_of_a_queue_can_change() {
    let (source, target) = (Tree::new("a=new\nb=B"), Tree::new("a=old"));
    let queue = Queue::new(1);
    let copy = |name| Action::Copy(transfer(source.local(), &[name], target.local()));
    let first = Job::start(copy("a"), &queue, || {});
    wait_until(&first, |s| s.question.is_some());
    let second = Job::start(copy("b"), &queue, || {});
    queue.set_parallel(2);
    wait_until(&second, |s| s.state == State::Finished);
    // Less than what is running already.
    queue.set_parallel(0);
    first.answer(Answer::Skip);
    wait_until(&first, |s| s.state == State::Finished);
    let third = Job::start(copy("b"), &queue, || {});
    wait_until(&third, |s| s.question.is_some());
    third.cancel();
}

#[test]
fn touched_folders_are_known() {
    let tree = Tree::new("");
    let action = Action::Move(transfer(tree.local(), &["x/1", "x/2", "y/3"], tree.local()));
    let folders: Vec<_> = action
        .touched()
        .iter()
        .map(|place| place.path.relative_to(&tree.path("")).unwrap().to_owned())
        .collect();
    assert_eq!(folders, ["x", "y", ""]);

    // The size of an archive changes with what is in it.
    let file = Location::new(tree.local().fs, tree.path("sub/files.zip"));
    let inside = Archive::new("", file).at("/dir");
    let copy = Action::Copy(transfer(tree.local(), &["a"], inside.clone()));
    let touched = copy.touched();
    assert!(touched[0] == inside && touched[1] == tree.local().child("sub"));
}

#[test]
fn it_is_known_what_a_job_takes_away() {
    let tree = Tree::new("");
    let here = tree.local();
    let takes = |action: &Action, path: &str| {
        action.takes_away(&Location::new(here.fs.clone(), tree.path(path)))
    };
    let delete = Action::Delete {
        fs: here.fs.clone(),
        items: vec![tree.path("a"), tree.path("b.zip")],
    };
    assert!(takes(&delete, "a/x/y.zip") && takes(&delete, "b.zip"));
    assert!(!takes(&delete, "a.zip") && !takes(&delete, "b") && !takes(&delete, "c.zip"));

    let to_target = || transfer(here.clone(), &["x/a", "x/b.zip"], here.child("to"));
    // Copies replace what has the same name.
    let copy = Action::Copy(to_target());
    assert!(!takes(&copy, "x/b.zip") && !takes(&copy, "to/c.zip"));
    assert!(takes(&copy, "to/b.zip") && takes(&copy, "to/a/deep.zip"));
    let moved = Action::Move(to_target());
    assert!(takes(&moved, "x/b.zip") && takes(&moved, "x/a/c.zip") && takes(&moved, "to/b.zip"));
    assert!(!takes(&moved, "x/c.zip"));
    let renamed = Action::Move(Transfer {
        new_name: Some("new.zip".into()),
        ..transfer(here.clone(), &["old.zip"], here.clone())
    });
    assert!(takes(&renamed, "old.zip") && takes(&renamed, "new.zip"));
    // Another file system has other files in the same places.
    let elsewhere = Location::new(
        Archive::new("", here.child("b.zip")).at("/").fs,
        tree.path("a"),
    );
    assert!(!delete.takes_away(&elsewhere));
}
