//! Creating links.

mod common;

use common::{Remote, Tree, run};
use ferro_core::{Location, jobs::*};
use ferro_vfs::*;

const ABSOLUTE: LinkKind = LinkKind::Symbolic { is_relative: false };

fn link(from: Location, items: &[&str], to: Location, kind: LinkKind) -> Action {
    Action::Link {
        items: items.iter().map(|item| from.path.resolve(item)).collect(),
        fs: from.fs,
        to,
        new_name: None,
        kind,
    }
}

fn named(action: Action, name: &str) -> Action {
    match action {
        Action::Link {
            fs,
            items,
            to,
            kind,
            ..
        } => Action::Link {
            fs,
            items,
            to,
            new_name: Some(name.to_owned()),
            kind,
        },
        action => action,
    }
}

/// Changing one of them changes the other one.
fn are_the_same(tree: &Tree, names: [&str; 2]) -> bool {
    std::fs::write(tree.native(names[0]), "changed").unwrap();
    tree.read(names[1]) == "changed"
}

#[test]
fn hard_links_are_the_same_file() {
    let tree = Tree::new("in/a=1\nin/b=2\nin/folder/c=3\nout/");
    let action = link(
        tree.local(),
        &["in/a", "in/folder", "in/b"],
        tree.local().child("out"),
        LinkKind::Hard,
    );
    let (end, asked) = run(action, &[Answer::Skip]);
    let [Question::Failed { error, .. }] = &asked[..] else {
        panic!("{asked:?}");
    };
    assert_eq!(error.kind, ErrorKind::IsADirectory);
    assert_eq!((end.progress.items_done, end.progress.skipped), (2, 1));
    tree.expect("in/a=1\nin/b=2\nin/folder/c=3\nout/a=1\nout/b=2");
    assert!(are_the_same(&tree, ["in/a", "out/a"]));

    // Doing that again is no problem, and leaves nothing behind.
    let action = link(
        tree.local(),
        &["in/a"],
        tree.local().child("out"),
        LinkKind::Hard,
    );
    run(action, &[Answer::Overwrite]);
    assert_eq!(std::fs::read_dir(tree.native("out")).unwrap().count(), 2);
    assert!(are_the_same(&tree, ["out/a", "in/a"]));
}

#[test]
fn another_file_only_gives_way_if_the_user_wants_that() {
    let tree = Tree::new("in/a=1\nout/a=old");
    let action = || {
        link(
            tree.local(),
            &["in/a"],
            tree.local().child("out"),
            LinkKind::Hard,
        )
    };
    run(action(), &[Answer::Skip]);
    tree.expect("in/a=1\nout/a=old");
    run(action(), &[Answer::RenameAll]);
    tree.expect("in/a=1\nout/a=old\nout/a (2)=1");
    run(action(), &[Answer::Overwrite]);
    tree.expect("in/a=1\nout/a=1\nout/a (2)=1");
    assert!(are_the_same(&tree, ["in/a", "out/a"]));
}

#[test]
fn a_link_next_to_the_original_gets_another_name() {
    let tree = Tree::new("a.txt=1");
    let action = || link(tree.local(), &["a.txt"], tree.local(), LinkKind::Hard);
    let (_, asked) = run(action(), &[]);
    assert!(asked.is_empty());
    tree.expect("a.txt=1\na (2).txt=1");
    run(named(action(), "b"), &[]);
    tree.expect("a.txt=1\na (2).txt=1\nb=1");
}

#[test]
fn nothing_leads_to_another_server() {
    let tree = Tree::new("a=1\nout/");
    let to = Location::new(Remote::working(), tree.path("out"));
    assert!(!ABSOLUTE.is_possible(&tree.local().fs, &to.fs));
    let (_, asked) = run(link(tree.local(), &["a"], to, ABSOLUTE), &[Answer::Skip]);
    assert_eq!(asked.len(), 1);
    tree.expect("a=1\nout/");
    assert!(!LinkKind::Hard.is_possible(&Remote::working(), &Remote::working()));
}

#[cfg(unix)]
mod symbolic {
    use super::*;
    use std::{fs::read_link, path::Path};

    const RELATIVE: LinkKind = LinkKind::Symbolic { is_relative: true };

    fn text(tree: &Tree, name: &str) -> String {
        let target = read_link(tree.native(name)).unwrap();
        target.to_str().unwrap().to_owned()
    }

    #[test]
    fn links_lead_to_files_and_folders() {
        let tree = Tree::new("in/a=1\nin/folder/c=3\nout/deep/");
        let to = tree.local().child("out").child("deep");
        let items = ["in/a", "in/folder"];
        run(link(tree.local(), &items, to.clone(), ABSOLUTE), &[]);
        assert_eq!(
            text(&tree, "out/deep/a"),
            tree.native("in/a").to_str().unwrap()
        );
        assert_eq!(tree.read("out/deep/folder/c"), "3");
        run(
            link(tree.local(), &items, to, RELATIVE),
            &[Answer::OverwriteAll],
        );
        assert_eq!(text(&tree, "out/deep/a"), "../../in/a");
        assert_eq!(text(&tree, "out/deep/folder"), "../../in/folder");
        assert_eq!(tree.read("out/deep/folder/c"), "3");
        assert_eq!(tree.read("in/folder/c"), "3");
    }

    #[test]
    fn relative_links_work_in_folders_that_are_links() {
        for is_server in [false, true] {
            let tree = Tree::new("in/a=1\nfar/away/out/\nout->far/away/out\nsource->in");
            let from = if is_server {
                Location::new(Remote::working(), tree.path(""))
            } else {
                tree.local()
            };
            let to = from.child("out");
            run(link(from, &["source/a"], to, RELATIVE), &[]);
            assert_eq!(text(&tree, "far/away/out/a"), "../../../in/a");
            assert_eq!(tree.read("out/a"), "1");
        }
    }

    #[test]
    fn a_link_never_replaces_what_it_leads_to() {
        // It is the same folder, only the way there is another one.
        let tree = Tree::new("in/a=1\nsame->in");
        let to = tree.local().child("same");
        let (_, asked) = run(link(tree.local(), &["in/a"], to, ABSOLUTE), &[]);
        assert!(asked.is_empty());
        assert_eq!(tree.read("in/a"), "1");
        assert_eq!(
            Path::new(&text(&tree, "in/a (2)")),
            tree.native("in/a").as_path()
        );
    }

    #[test]
    fn links_to_links_lead_to_the_link() {
        let tree = Tree::new("a=1\nb->a\nout/");
        run(
            link(tree.local(), &["b"], tree.local().child("out"), RELATIVE),
            &[],
        );
        assert_eq!(text(&tree, "out/b"), "../b");
    }
}

#[test]
#[cfg(windows)]
fn symbolic_links_need_a_right_on_windows() {
    let tree = Tree::new("in/a=1\nin/folder/c=3\nout/");
    for (name, inside) in [("a", "1"), ("folder", "3")] {
        // Written as on servers and in archives.
        let (link, target) = (tree.path(&format!("out/{name}")), format!("../in/{name}"));
        let result = LocalFs.create_symlink(&link, &target);
        if result.is_ok() {
            let entry = LocalFs.stat(&link).unwrap();
            assert_eq!(entry.link_target.as_deref(), Some(&*target));
        }
        match result {
            Ok(()) if name == "a" => assert_eq!(tree.read("out/a"), inside),
            Ok(()) => assert_eq!(tree.read("out/folder/c"), inside),
            // Wine has no links.
            Err(error) if error.kind == ErrorKind::Unsupported => {}
            Err(error) => {
                assert_eq!(error.kind, ErrorKind::PermissionDenied);
                assert_eq!(error.detail.as_deref(), Some(VfsError::NO_RIGHT_TO_LINK));
            }
        }
    }
}
