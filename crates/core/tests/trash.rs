//! In a file of its own because it changes the environment.
#![cfg(target_os = "linux")]

mod common;

use common::Tree;
use ferro_core::jobs::*;
use ferro_vfs::LocalFs;
use std::sync::Arc;

#[test]
fn files_go_to_the_trash_of_the_desktop() {
    // The trash of the home folder is only used for files on the same device.
    let data = tempfile::tempdir().unwrap();
    // SAFETY: this is the only test of this program, and it has no threads yet.
    unsafe { std::env::set_var("XDG_DATA_HOME", data.path()) };
    let tree = Tree::new("a.txt=A\nfolder/b=B\nstays=S");
    let action = Action::Trash {
        fs: Arc::new(LocalFs),
        items: vec![tree.path("a.txt"), tree.path("folder")],
    };
    let job = Job::start(action, &Queue::new(1), || {});
    let end = loop {
        let snapshot = job.snapshot();
        assert!(snapshot.question.is_none(), "{:?}", snapshot.question);
        if snapshot.state.is_over() {
            break snapshot;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert_eq!(end.state, State::Finished);
    tree.expect("stays=S");
    let files = data.path().join("Trash/files");
    assert_eq!(std::fs::read(files.join("a.txt")).unwrap(), b"A");
    assert_eq!(std::fs::read(files.join("folder/b")).unwrap(), b"B");
}
