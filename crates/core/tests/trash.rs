//! In a file of its own because it changes the environment.
#![cfg(target_os = "linux")]

mod common;

use common::{Tree, run};
use ferro_core::{jobs::*, sync::*};
use ferro_vfs::LocalFs;
use std::sync::{Arc, mpsc};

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
    run(action, &[]);
    tree.expect("stays=S");
    let files = data.path().join("Trash/files");
    assert_eq!(std::fs::read(files.join("a.txt")).unwrap(), b"A");
    assert_eq!(std::fs::read(files.join("folder/b")).unwrap(), b"B");

    // Synchronising uses it as well, with whole folders.
    let model = Tree::new("stays=S");
    tree.add("old/deep/c=C\nold/d=D");
    for tree in [&model, &tree] {
        tree.set_time("stays", 1_000_000);
    }
    let places = Pair::new(model.local(), tree.local());
    let (over, wait) = mpsc::channel();
    let comparison = Comparison::start(places, Rules::default(), move || {
        let _ = over.send(());
    });
    wait.recv().unwrap();
    let mut plan = comparison.take().unwrap().unwrap();
    plan.suggest(Mode::Mirror(Side::Right));
    let action = Action::Sync {
        plan: Arc::new(plan),
        trash: true,
        options: CopyOptions::default(),
    };
    let (end, _) = run(action, &[]);
    assert_eq!((end.progress.items_done, end.progress.items_total), (4, 4));
    tree.expect("stays=S");
    assert_eq!(std::fs::read(files.join("old/deep/c")).unwrap(), b"C");
    assert!(!files.join("c").exists());
}
