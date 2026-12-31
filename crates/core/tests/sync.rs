//! Comparing two folders and deciding what to do about the differences.

mod common;

use common::{Archive, Packed, Remote, Tree, run, wait_until};
use ferro_core::{Location, jobs::*, pattern::Pattern, sync::*};
use ferro_vfs::*;
use std::sync::{Arc, Mutex, atomic::Ordering, mpsc};

const EVERYTHING: fn() -> Rules = || Rules {
    hidden: true,
    ..Rules::default()
};

fn compare(places: Pair<Location>, rules: Rules) -> Result<Plan, Failure> {
    let (over, wait) = mpsc::channel();
    let comparison = Comparison::start(places, rules, move || {
        let _ = over.send(());
    });
    wait.recv().unwrap();
    assert!(comparison.status().over);
    comparison.take().unwrap()
}

fn is_unreadable(failure: &Failure, kind: ErrorKind) -> bool {
    matches!(failure, Failure::Unreadable(error) if error.kind == kind)
}

fn local(left: &Tree, right: &Tree) -> Pair<Location> {
    Pair::new(left.local(), right.local())
}

/// One line for each item: its path, how the sides differ, and what will be done.
fn describe(plan: &Plan) -> String {
    let lines = plan.items().iter().map(|item| {
        let there = Side::BOTH.iter().find(|&&s| item.entries[s].is_some());
        let side = *there.unwrap();
        let path = item.paths[side].relative_to(&plan.places[side].path);
        let folder = if item.is_folder() { "/" } else { "" };
        let relation = match &item.relation {
            Relation::Same => "same".into(),
            Relation::Only(side) => format!("only {side:?}"),
            Relation::Newer(side) => format!("newer {side:?}"),
            Relation::Different => "different".into(),
            Relation::Clash => "clash".into(),
            Relation::Unknown(error) => format!("{:?}", error.kind),
        };
        let step = match item.step {
            Step::Nothing => "-".into(),
            Step::Copy(side) => format!("copy {side:?}"),
            Step::Delete(side) => format!("delete {side:?}"),
        };
        format!("{}{folder}: {relation}: {step}", path.unwrap()).to_lowercase()
    });
    lines.collect::<Vec<_>>().join("\n")
}

#[track_caller]
fn expect(plan: &Plan, lines: &[&str]) {
    assert_eq!(describe(plan), lines.join("\n"));
}

/// Two folders with one difference of each kind.
fn different() -> (Tree, Tree) {
    let left = Tree::new(
        "same=1\nnewer left=new\nnewer right=old\nother size=1\nclash/file=1
         only left=1\nboth/deep/only left=1\nleft/a=1\nleft/b/c=1\nleft/empty/",
    );
    let right = Tree::new(
        "same=1\nnewer left=old\nnewer right=new\nother size=22\nclash=1
         only right=1\nboth/deep/same=1\nboth/same=1\nright/a=1\nright/b/",
    );
    left.add("both/deep/same=1\nboth/same=1");
    for (tree, newer, older) in [
        (&left, "newer left", "newer right"),
        (&right, "newer right", "newer left"),
    ] {
        tree.set_time(newer, 2_000_000);
        for name in [older, "same", "other size", "both/deep/same", "both/same"] {
            tree.set_time(name, 1_000_001);
        }
    }
    (left, right)
}

#[test]
fn every_kind_of_difference_is_found() {
    let (left, right) = different();
    let mut plan = compare(local(&left, &right), EVERYTHING()).unwrap();
    let both = [
        "both/deep/only left: only left: copy right",
        "both/deep/same: same: -",
        "both/same: same: -",
        "clash/: clash: -",
        "left/: only left: copy right",
        "left/a: only left: copy right",
        "left/b/: only left: copy right",
        "left/b/c: only left: copy right",
        "left/empty/: only left: copy right",
        "newer left: newer left: copy right",
        "newer right: newer right: copy left",
        "only left: only left: copy right",
        "only right: only right: copy left",
        "other size: different: -",
        "right/: only right: copy left",
        "right/a: only right: copy left",
        "right/b/: only right: copy left",
        "same: same: -",
    ];
    expect(&plan, &both);
    let changed = |changes: &[(&str, &str)]| {
        let lines = both.iter().map(|line| {
            let (path, _) = line.rsplit_once(": ").unwrap();
            let change = changes.iter().find(|(name, _)| path.starts_with(name));
            change.map_or(line.to_string(), |(_, step)| format!("{path}: {step}"))
        });
        lines.collect::<Vec<_>>().join("\n")
    };
    plan.suggest(Mode::Update(Side::Right));
    let kept = [
        ("newer right", "-"),
        ("only right", "-"),
        ("other size", "copy right"),
        ("right", "-"),
    ];
    assert_eq!(describe(&plan), changed(&kept));
    plan.suggest(Mode::Mirror(Side::Right));
    let mirrored = [
        ("newer right", "copy right"),
        ("only right", "delete right"),
        ("other size", "copy right"),
        ("right", "delete right"),
    ];
    assert_eq!(describe(&plan), changed(&mirrored));
    let totals = plan.totals();
    assert_eq!(totals.copies.left, Amount::default());
    assert_eq!(totals.copies.right.items, 10);
    assert_eq!(totals.copies.right.bytes, 1 + 2 + 3 + 3 + 1 + 1);
    assert_eq!(totals.replaced, Pair::new(0, 3));
    assert_eq!(totals.deleted, Pair::new(0, 4));
    plan.suggest(Mode::Mirror(Side::Left));
    let mirrored = [
        ("both/deep/only left", "delete left"),
        ("left", "delete left"),
        ("newer left", "copy left"),
        ("only left", "delete left"),
        ("other size", "copy left"),
    ];
    assert_eq!(describe(&plan), changed(&mirrored));
}

#[test]
fn small_differences_of_time_are_rounding() {
    let time = |left: i64, right: i64, millis: i64| {
        let (a, b) = (Tree::new("file=1"), Tree::new("file=1"));
        for (tree, time) in [(&a, left * 1000), (&b, right * 1000 + millis)] {
            let change = MetaChange {
                modified: Some(time),
                ..MetaChange::default()
            };
            LocalFs.set_meta(&tree.path("file"), &change).unwrap();
        }
        let plan = compare(local(&a, &b), EVERYTHING()).unwrap();
        plan.items()[0].relation.clone()
    };
    assert_eq!(time(1_000_001, 1_000_001, 999), Relation::Same);
    // FAT keeps the time in steps of two seconds.
    assert_eq!(time(1_000_001, 1_000_003, 0), Relation::Same);
    assert_eq!(time(1_000_003, 1_000_001, 0), Relation::Same);
    assert_eq!(
        time(1_000_001, 1_000_003, 900),
        Relation::Newer(Side::Right)
    );
    assert_eq!(time(1_000_005, 1_000_002, 0), Relation::Newer(Side::Left));
    // Some servers tell only the minute.
    assert_eq!(time(1_000_020, 1_000_061, 0), Relation::Same);
    assert_eq!(time(1_000_020, 1_000_081, 0), Relation::Newer(Side::Right));
}

#[test]
fn contents_tell_what_times_do_not() {
    let left = Tree::new("a=same\nb=one1\nc=one1\nd=longer\ne=one1");
    let right = Tree::new("a=same\nb=two2\nc=two2\nd=long\ne=one1");
    for name in ["b", "e"] {
        left.set_time(name, 1_000_000);
        right.set_time(name, 1_000_000);
    }
    for name in ["a", "c", "d"] {
        left.set_time(name, 2_000_000);
        right.set_time(name, 1_000_000);
    }
    let plan = compare(local(&left, &right), EVERYTHING()).unwrap();
    let expected = [
        "a: newer left: copy right",
        "b: same: -",
        "c: newer left: copy right",
        "d: newer left: copy right",
        "e: same: -",
    ];
    expect(&plan, &expected);
    let rules = Rules {
        by_content: true,
        ..EVERYTHING()
    };
    let expected = [
        "a: same: -",
        "b: different: -",
        "c: newer left: copy right",
        "d: newer left: copy right",
        "e: same: -",
    ];
    expect(&compare(local(&left, &right), rules).unwrap(), &expected);
}

#[test]
fn what_is_left_out_stays() {
    let left = Tree::new("docs/a.txt=1\nkeep.txt=1");
    let right = Tree::new(
        "keep.txt=1\nkeep.bak=1\nold/a.txt=1\nold/b.bak=1\ngone/a.txt=1
         only bak/a.bak=1\ntarget/a.txt=1",
    );
    for tree in [&left, &right] {
        tree.set_time("keep.txt", 1_000_000);
    }
    let rules = Rules {
        names: Pattern::new("*.txt|target"),
        ..EVERYTHING()
    };
    let mut plan = compare(local(&left, &right), rules).unwrap();
    plan.suggest(Mode::Mirror(Side::Right));
    let expected = [
        "docs/: only left: copy right",
        "docs/a.txt: only left: copy right",
        "gone/: only right: delete right",
        "gone/a.txt: only right: delete right",
        "keep.txt: same: -",
        "old/: only right: -",
        "old/a.txt: only right: delete right",
    ];
    expect(&plan, &expected);
    assert_eq!(plan.left_out, 4);
}

#[test]
fn hidden_files_are_compared_if_wanted() {
    let left = Tree::new("a=1");
    let right = Tree::new("");
    #[cfg(unix)]
    left.add(".b=1");
    #[cfg(windows)]
    {
        left.add("b=1");
        let hide = std::process::Command::new("attrib")
            .arg("+h")
            .arg(left.native("b"))
            .status();
        assert!(hide.unwrap().success());
    }
    let plan = compare(local(&left, &right), Rules::default()).unwrap();
    expect(&plan, &["a: only left: copy right"]);
    assert_eq!(plan.left_out, 1);
    let plan = compare(local(&left, &right), EVERYTHING()).unwrap();
    assert_eq!(plan.items().len(), 2);
}

#[test]
fn choices_keep_the_plan_possible() {
    let left = Tree::new("dir/sub/a=1\ndir/b=1");
    let right = Tree::new("other=1");
    let mut plan = compare(local(&left, &right), EVERYTHING()).unwrap();
    plan.suggest(Mode::Mirror(Side::Left));
    let expected = [
        "dir/: only left: delete left",
        "dir/b: only left: delete left",
        "dir/sub/: only left: delete left",
        "dir/sub/a: only left: delete left",
        "other: only right: copy left",
    ];
    expect(&plan, &expected);
    // A folder cannot go while something in it stays.
    assert!(plan.set(3, Step::Nothing));
    let steps = |plan: &Plan| plan.items().iter().map(|i| i.step).collect::<Vec<_>>();
    let (delete, copy) = (Step::Delete(Side::Left), Step::Copy(Side::Right));
    let other = Step::Copy(Side::Left);
    let nothing = Step::Nothing;
    assert_eq!(steps(&plan), [nothing, delete, nothing, nothing, other]);
    // What goes to the other side needs its folder there.
    assert!(plan.set(3, copy));
    assert_eq!(steps(&plan), [copy, delete, copy, copy, other]);
    // A folder takes everything in it along.
    assert!(plan.set(0, nothing));
    assert_eq!(steps(&plan), [nothing, nothing, nothing, nothing, other]);
    assert!(plan.set(0, delete));
    assert_eq!(steps(&plan), [delete, delete, delete, delete, other]);
    // This is not there.
    assert!(!plan.set(4, delete));
    assert_eq!(plan.items()[4].step, other);
    let choices = plan.choices(4);
    assert_eq!(choices, [nothing, other, Step::Delete(Side::Right)]);
}

#[test]
fn folders_that_cannot_be_read_are_left_alone() {
    let left = Tree::new("a=1\nsecret/a=1");
    let right = Tree::new("alone/secret/b=1\nalone/c=1\nsecret/a=1");
    let refuse = |operation: &str, path: &VPath| {
        let is_secret = operation == "list" && path.name() == Some("secret");
        is_secret.then_some(ErrorKind::PermissionDenied)
    };
    let mut places = local(&left, &right);
    places.right.fs = Remote::refusing(refuse);
    let mut plan = compare(places, EVERYTHING()).unwrap();
    plan.suggest(Mode::Mirror(Side::Right));
    let expected = [
        "a: only left: copy right",
        // Something in it stays.
        "alone/: only right: -",
        "alone/c: only right: delete right",
        "alone/secret/: permissiondenied: -",
        "secret/: permissiondenied: -",
    ];
    expect(&plan, &expected);
    assert_eq!(plan.choices(3), [Step::Nothing]);
}

#[test]
fn a_lost_connection_ends_the_comparison() {
    let left = Tree::new("dir/a=1");
    let right = Tree::new("dir/a=1");
    let refuse = |operation: &str, path: &VPath| {
        let is_lost = operation == "list" && path.name() == Some("dir");
        is_lost.then_some(ErrorKind::ConnectionFailed)
    };
    let mut places = local(&left, &right);
    places.right.fs = Remote::refusing(refuse);
    let error = compare(places, EVERYTHING()).unwrap_err();
    assert!(is_unreadable(&error, ErrorKind::ConnectionFailed));
    let missing = Pair::new(left.local().child("missing"), right.local());
    let error = compare(missing, EVERYTHING()).unwrap_err();
    assert!(is_unreadable(&error, ErrorKind::NotFound));
}

/// A server on which files have the time when they were written, or which cannot be
/// written to at all.
struct Simple {
    caps: Caps,
    /// Whether names that differ in case only are the same name.
    ignores_case: bool,
}

impl Vfs for Simple {
    fn label(&self) -> String {
        "simple://server.example".into()
    }
    fn caps(&self) -> Caps {
        self.caps
    }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        LocalFs.list(dir)
    }
    fn stat(&self, path: &VPath) -> Result<Entry> {
        let name = path.name().unwrap_or_default();
        let mut entries = LocalFs.list(&path.parent().unwrap())?.into_iter();
        let entry = entries.find(|entry| match self.ignores_case {
            true => entry.name.eq_ignore_ascii_case(name),
            false => entry.name == name,
        });
        entry.ok_or(ErrorKind::NotFound.into())
    }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        LocalFs.open_read(path, offset)
    }
    fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        Err(ErrorKind::Unsupported.into())
    }
    fn create_dir(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
    fn remove_file(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
    fn remove_dir(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
    fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
}

#[test]
fn a_copy_on_a_server_without_times_is_no_newer_version() {
    let left = Tree::new("copied=1\nchanged here=1\nchanged there=1");
    let right = Tree::new("copied=1\nchanged here=1\nchanged there=22");
    for name in ["copied", "changed here", "changed there"] {
        left.set_time(name, 1_000_000);
        right.set_time(name, 2_000_000);
    }
    left.set_time("changed here", 3_000_000);
    let mut places = local(&left, &right);
    let simple = |caps| {
        Arc::new(Simple {
            caps,
            ignores_case: false,
        })
    };
    places.right.fs = simple(Caps::WRITE);
    let plan = compare(places.clone(), EVERYTHING()).unwrap();
    let expected = [
        "changed here: newer left: copy right",
        "changed there: newer right: copy left",
        "copied: same: -",
    ];
    expect(&plan, &expected);
    // Others keep the time, even if it cannot be changed later.
    places.right.fs = simple(Caps::WRITE | Caps::KEEPS_MODIFIED);
    let plan = compare(places.clone(), EVERYTHING()).unwrap();
    let expected = [
        "changed here: newer left: copy right",
        "changed there: newer right: copy left",
        "copied: newer right: copy left",
    ];
    expect(&plan, &expected);
    // Nothing goes to a place that cannot be written to.
    places.right.fs = simple(Caps::default());
    let mut plan = compare(places, EVERYTHING()).unwrap();
    let expected = [
        "changed here: newer left: -",
        "changed there: newer right: copy left",
        "copied: newer right: copy left",
    ];
    expect(&plan, &expected);
    let left_only = [Step::Nothing, Step::Copy(Side::Left)];
    assert_eq!(plan.choices(0), left_only);
    plan.suggest(Mode::Mirror(Side::Right));
    assert!(plan.totals().is_nothing());
}

#[cfg(target_os = "linux")]
#[test]
fn names_that_differ_in_case_are_one_name_where_they_are() {
    let left = Tree::new("Docs/A.txt=1\nDocs/new=1\nREADME=1\nreadme=1");
    let right = Tree::new("docs/a.TXT=1\nReadme=1");
    let paths = |plan: &Plan| {
        let items = plan.items().iter().map(|item| {
            let path = |side: Side| {
                let path = item.paths[side].relative_to(&plan.places[side].path);
                let mark = if item.entries[side].is_some() {
                    ""
                } else {
                    "?"
                };
                format!("{}{mark}", path.unwrap())
            };
            format!("{} {}", path(Side::Left), path(Side::Right))
        });
        items.collect::<Vec<_>>()
    };
    let mut places = local(&left, &right);
    places.right.fs = Arc::new(Simple {
        caps: Caps::WRITE,
        ignores_case: true,
    });
    let plan = compare(places, EVERYTHING()).unwrap();
    let mut found = paths(&plan);
    let expected = ["Docs/A.txt docs/a.TXT", "Docs/new docs/new?"];
    assert_eq!(found.drain(..2).collect::<Vec<_>>(), expected);
    // Only one of these can be on the right.
    assert_eq!(found.len(), 2);
    assert_eq!(found.iter().filter(|f| f.contains('?')).count(), 1);
    // Here they are different names.
    let plan = compare(local(&left, &right), EVERYTHING()).unwrap();
    assert_eq!(plan.items().len(), 8);
}

#[cfg(unix)]
#[test]
fn links_are_compared_by_where_they_lead() {
    let left = Tree::new("file=1\nsame->file\nother->file\nfile or link=1\nto dir->/");
    let right = Tree::new("file=1\nsame->file\nother->nowhere\nfile or link->file");
    for tree in [&left, &right] {
        tree.set_time("file", 1_000_000);
    }
    let expected = [
        "file: same: -",
        "file or link: different: -",
        "other: different: -",
        "same: same: -",
        "to dir: only left: copy right",
    ];
    let plan = compare(local(&left, &right), EVERYTHING()).unwrap();
    expect(&plan, &expected);
    // Links make no sense on another computer. The files take their place there.
    let mut places = local(&left, &right);
    places.right.fs = Remote::working();
    let plan = compare(places, EVERYTHING()).unwrap();
    assert_eq!(plan.items().len(), 4);
    assert_eq!(plan.left_out, 1);
    let kinds = plan.items().iter().map(|item| item.entries.left.as_ref());
    assert!(kinds.flatten().all(|entry| entry.kind == Kind::File));
}

#[test]
fn an_archive_is_not_compared_with_itself() {
    let left = Tree::new("a=1\nall.zip=packed");
    let content = Tree::new("a=1");
    let packed = Packed {
        file: left.local().child("all.zip"),
        order: &[],
        read: Mutex::default(),
        is_slow: false,
        refusal: None,
        failures: Vec::new(),
    };
    let places = Pair::new(
        left.local(),
        Location::new(Arc::new(packed), content.path("")),
    );
    let plan = compare(places, EVERYTHING()).unwrap();
    assert_eq!(plan.items().len(), 1);
    assert_eq!(plan.left_out, 1);
}

#[test]
fn files_that_cannot_be_read_are_noted() {
    let left = Tree::new("a=1\nb=1");
    let right = Tree::new("a=1\nb=1");
    let packed = Packed {
        file: Location::new(Remote::working(), VPath::new("/files.zip")),
        order: &[],
        read: Mutex::default(),
        is_slow: false,
        refusal: None,
        failures: vec![("a", ErrorKind::Damaged)],
    };
    let places = Pair::new(
        left.local(),
        Location::new(Arc::new(packed), right.path("")),
    );
    let rules = Rules {
        by_content: true,
        ..EVERYTHING()
    };
    let plan = compare(places, rules).unwrap();
    expect(&plan, &["a: damaged: -", "b: same: -"]);
}

#[test]
fn passwords_need_not_be_given() {
    let left = Tree::new("");
    let packed = Packed {
        file: Location::new(Remote::working(), VPath::new("/files.zip")),
        order: &[],
        read: Mutex::default(),
        is_slow: false,
        refusal: Some(ErrorKind::Cancelled.into()),
        failures: Vec::new(),
    };
    let places = Pair::new(Location::new(Arc::new(packed), VPath::root()), left.local());
    let error = compare(places, EVERYTHING()).unwrap_err();
    assert!(is_unreadable(&error, ErrorKind::Cancelled));
}

#[test]
fn a_comparison_can_be_stopped() {
    let left = Tree::new("");
    let packed = Packed {
        file: Location::new(Remote::working(), VPath::new("/files.zip")),
        order: &[],
        read: Mutex::default(),
        is_slow: true,
        refusal: None,
        failures: Vec::new(),
    };
    let places = Pair::new(Location::new(Arc::new(packed), VPath::root()), left.local());
    let (over, wait) = mpsc::channel();
    let comparison = Comparison::start(places, EVERYTHING(), move || {
        let _ = over.send(());
    });
    assert!(comparison.take().is_none());
    drop(comparison);
    wait.recv().unwrap();
}

#[test]
fn folders_in_each_other_are_noticed() {
    let tree = Tree::new("a/b/\nab/");
    let place = |name: &str| Location::new(Arc::new(LocalFs), tree.path(name));
    let overlap = |left: Location, right: Location| {
        let result = compare(Pair::new(left, right), EVERYTHING());
        matches!(result, Err(Failure::Overlap))
    };
    assert!(overlap(place("a"), place("a/b")));
    assert!(overlap(place("a/b"), place("a")));
    assert!(overlap(place("a"), place("a")));
    assert!(!overlap(place("a"), place("ab")));
    #[cfg(unix)]
    {
        tree.add("link->a/b");
        assert!(overlap(place("link"), place("a")));
    }
    let server = Remote::working();
    let there = |name: &str| Location::new(server.clone(), tree.path(name));
    assert!(overlap(there("a"), there("a/b")));
    assert!(!overlap(place("a"), there("a/b")));
}

/// The plan for these folders, carried out as it is.
fn carry_out(plan: Plan, answers: &[Answer]) -> (Snapshot, Vec<Question>) {
    let action = Action::Sync {
        plan: Arc::new(plan),
        trash: false,
        options: CopyOptions::default(),
    };
    run(action, answers)
}

fn plan(places: Pair<Location>, mode: Mode) -> Plan {
    let mut plan = compare(places, EVERYTHING()).unwrap();
    plan.suggest(mode);
    plan
}

#[test]
fn both_sides_get_what_they_miss() {
    let (left, right) = different();
    let plan = plan(local(&left, &right), Mode::Both);
    let action = Action::Sync {
        plan: Arc::new(plan.clone()),
        trash: false,
        options: CopyOptions::default(),
    };
    let takes = |place: Location, name: &str| action.takes_away(&place.child(name));
    assert!(takes(left.local(), "newer right") && !takes(left.local(), "newer left"));
    assert!(takes(right.local(), "newer left") && !takes(right.local(), "same"));
    let touched = action.touched();
    assert!(touched.contains(&left.local()));
    assert!(touched.contains(&right.local().child("both").child("deep")));
    assert!(!touched.contains(&right.local().child("both")));
    let (end, _) = carry_out(plan, &[]);
    let common = "both/deep/only left=1\nboth/deep/same=1\nboth/same=1\nleft/a=1\nleft/b/c=1
        left/empty/\nnewer left=new\nnewer right=new\nonly left=1\nonly right=1\nright/a=1
        right/b/\nsame=1";
    left.expect(&format!("{common}\nclash/file=1\nother size=1"));
    right.expect(&format!("{common}\nclash=1\nother size=22"));
    let progress = end.progress;
    assert_eq!((progress.items_done, progress.items_total), (13, 13));
    assert_eq!(progress.bytes_done, progress.bytes_total);
    assert_eq!(progress.skipped, 0);
    // Nothing is left to do.
    let plan = self::plan(local(&left, &right), Mode::Both);
    assert!(plan.totals().is_nothing(), "{}", describe(&plan));
}

#[test]
fn one_side_becomes_like_the_other() {
    let (left, right) = different();
    let before = left.text();
    let (end, _) = carry_out(plan(local(&left, &right), Mode::Mirror(Side::Right)), &[]);
    assert_eq!(end.progress.skipped, 0);
    assert_eq!(left.text(), before);
    right.expect(&before.replace("clash/file=1", "clash=1"));
}

#[test]
fn updating_deletes_nothing() {
    let (left, right) = different();
    let before = right.text();
    carry_out(plan(local(&left, &right), Mode::Update(Side::Left)), &[]);
    assert_eq!(right.text(), before);
    let text = left.text();
    for line in [
        "newer left=new",
        "newer right=new",
        "right/a=1",
        "left/a=1",
        "other size=22",
    ] {
        assert!(text.lines().any(|l| l == line), "{line} in {text}");
    }
}

#[test]
fn what_changed_meanwhile_is_not_lost() {
    let left = Tree::new("replaced=newer\nnew=1");
    let right = Tree::new("replaced=old\ndeleted=1\ngone=1\nfolder/deleted=1");
    left.set_time("replaced", 2_000_000);
    right.set_time("replaced", 1_000_000);
    let plan = plan(local(&left, &right), Mode::Mirror(Side::Right));
    right.add("replaced=changed\ndeleted=changed\nnew=other\nfolder/new=1");
    std::fs::remove_file(right.native("gone")).unwrap();
    let (end, asked) = carry_out(plan, &vec![Answer::Skip; 4]);
    right.expect("replaced=changed\ndeleted=changed\nnew=other\nfolder/new=1");
    assert_eq!(end.progress.skipped, 4);
    let kinds: Vec<_> = asked
        .iter()
        .map(|question| match question {
            Question::Failed { path, error, .. } => (path.name().unwrap(), Some(error.kind)),
            Question::Exists { path, .. } => (path.name().unwrap(), None),
            other => panic!("{other:?}"),
        })
        .collect();
    let expected = [
        ("folder", Some(ErrorKind::NotEmpty)),
        ("deleted", Some(ErrorKind::Other)),
        ("new", None),
        ("replaced", None),
    ];
    assert_eq!(kinds, expected);
}

#[test]
fn a_folder_stays_if_something_in_it_does() {
    let left = Tree::new("");
    let right = Tree::new("a/b/stuck=1\na/b/c=1\na/d=1\ne=1");
    let refuse = |operation: &str, path: &VPath| {
        let is_stuck = operation == "remove" && path.name() == Some("stuck");
        is_stuck.then_some(ErrorKind::PermissionDenied)
    };
    let mut places = local(&left, &right);
    places.right.fs = Remote::refusing(refuse);
    let (end, asked) = carry_out(plan(places, Mode::Mirror(Side::Right)), &[Answer::Skip]);
    right.expect("a/b/stuck=1");
    // The file and the two folders it is in.
    assert_eq!(end.progress.skipped, 3);
    assert_eq!(end.progress.items_done, 3);
    assert_eq!(asked.len(), 1);
}

#[test]
fn copies_keep_the_time_even_of_folders() {
    let left = Tree::new("dir/sub/a=1");
    let right = Tree::new("");
    for name in ["dir/sub/a", "dir/sub", "dir"] {
        left.set_time(name, 1_000_000);
    }
    let mut places = local(&left, &right);
    places.right.fs = Remote::working();
    carry_out(plan(places, Mode::Both), &[]);
    for name in ["dir/sub/a", "dir/sub", "dir"] {
        let time = LocalFs.stat(&right.path(name)).unwrap().modified;
        assert_eq!(time, Some(1_000_000_000), "{name}");
    }
}

#[test]
fn archives_change_once() {
    let left = Tree::new("a=1\nb/c=1\nchanged=new");
    let archive = Archive::new(
        "b/old=1\nchanged=old\ngone/x=1",
        Location::new(Remote::working(), VPath::new("/files.zip")),
    );
    left.set_time("changed", 2_000_000);
    archive.content.set_time("changed", 1_000_000);
    let places = Pair::new(left.local(), archive.at("/"));
    let plan = plan(places, Mode::Mirror(Side::Right));
    // An archive that cannot be written stays as it was.
    archive.failures.lock().unwrap().push(ErrorKind::NoSpace);
    let before = archive.content.text();
    let (end, _) = carry_out(plan.clone(), &[Answer::Skip]);
    assert_eq!(archive.content.text(), before);
    assert_eq!((end.progress.items_done, end.progress.skipped), (0, 6));
    // Neither does one that the user does not want to change.
    let mut refused = archive.clone();
    refused.is_refused = true;
    let places = Pair::new(left.local(), refused.at("/"));
    let refused = self::plan(places, Mode::Mirror(Side::Right));
    let action = Action::Sync {
        plan: Arc::new(refused),
        trash: false,
        options: CopyOptions::default(),
    };
    let job = Job::start(action, &Queue::new(1), || {});
    wait_until(&job, |s| s.state == State::Cancelled);
    assert_eq!(archive.content.text(), before);
    let (end, _) = carry_out(plan, &[]);
    archive.content.expect("a=1\nb/c=1\nchanged=new");
    assert_eq!((end.progress.items_done, end.progress.skipped), (6, 0));
    assert_eq!(archive.syncs.load(Ordering::Relaxed), 1);
}

#[test]
fn too_little_space_is_noticed_before_the_first_copy() {
    let left = Tree::new("a=12345678\nb=12345678");
    let right = Tree::new("b=1234\ngone=1234");
    left.set_time("b", 2_000_000);
    right.set_time("b", 1_000_000);
    let (place, disk) = Remote::with_disk(&right, 18);
    let places = Pair::new(left.local(), place);
    let plan = plan(places, Mode::Mirror(Side::Right));
    // What is deleted makes room, so 14 bytes are free.
    let action = Action::Sync {
        plan: Arc::new(plan.clone()),
        trash: false,
        options: CopyOptions::default(),
    };
    disk.total.store(15, Ordering::Relaxed);
    let job = Job::start(action, &Queue::new(1), || {});
    let asking = common::wait_until(&job, |s| s.question.is_some());
    let question = asking.question.unwrap();
    assert_eq!(common::shortage(&question), (12, 11));
    job.cancel();
    common::wait_until(&job, |s| s.state.is_over());
    right.expect("b=1234");
}

#[cfg(unix)]
#[test]
fn links_go_along() {
    let left = Tree::new("file=1\nlink->file\nto dir->/");
    let right = Tree::new("link->elsewhere");
    let plan = plan(local(&left, &right), Mode::Mirror(Side::Right));
    carry_out(plan, &[]);
    right.expect("file=1\nlink->file\nto dir->/");
}
