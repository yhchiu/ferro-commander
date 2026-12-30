//! Synchronising two folders.

mod common;

use common::{CTRL, CTRL_SHIFT, SHIFT, Window};
use egui::{Key, Rect};
use ferro_app::settings::{Settings, Theme};
use ferro_core::Location;
use ferro_vfs::{
    Caps, Entry, ErrorKind, Kind, LocalFs, MetaChange, ReadStream, Result, VPath, Vfs,
    WriteOptions, WriteStream,
};
use std::{fs, sync::Arc, time::Duration};

/// Two folders, with files that are older or newer than others.
fn window(files: &[(&str, &str)]) -> Window {
    window_with(files, Settings::default())
}

fn window_with(files: &[(&str, &str)], settings: Settings) -> Window {
    let window = Window::with_settings(&[], settings);
    for (name, content) in files {
        let file = window.path(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
        let seconds = match name.rsplit('/').next().unwrap() {
            "newer.txt" if name.starts_with("left") => 3_000_000,
            "older.txt" if name.starts_with("right") => 3_000_000,
            _ => 2_000_000,
        };
        let change = MetaChange {
            modified: Some(seconds * 1000),
            ..MetaChange::default()
        };
        let path = LocalFs::from_native(&window.path(name));
        LocalFs.set_meta(&path, &change).unwrap();
    }
    window
}

const FILES: &[(&str, &str)] = &[
    ("left/newer.txt", "left"),
    ("left/older.txt", "left"),
    ("left/same.txt", "1"),
    ("left/docs/only left.txt", "1"),
    ("right/newer.txt", "right"),
    ("right/older.txt", "right"),
    ("right/same.txt", "1"),
    ("right/only right.txt", "1"),
];

/// The files of a folder, with their contents.
fn contents(window: &Window, folder: &str) -> Vec<String> {
    fn collect(folder: &std::path::Path, prefix: &str, list: &mut Vec<String>) {
        for item in fs::read_dir(folder).unwrap() {
            let item = item.unwrap();
            let name = format!("{prefix}{}", item.file_name().to_str().unwrap());
            if item.file_type().unwrap().is_dir() {
                collect(&item.path(), &format!("{name}/"), list);
            } else {
                let text = fs::read_to_string(item.path()).unwrap();
                list.push(format!("{name}={text}"));
            }
        }
    }
    let mut list = Vec::new();
    collect(&window.path(folder), "", &mut list);
    list.sort();
    list
}

#[test]
fn folders_become_the_same_in_both_directions() {
    let mut window = window(FILES);
    window.press_with(CTRL_SHIFT, Key::S);
    assert!(
        window.has("newer.txt: newer on the left"),
        "{}",
        window.text()
    );
    assert!(window.has("newer.txt: Copy to the right"));
    assert!(window.has("older.txt: Copy to the left"));
    assert!(window.has("docs/only left.txt: Copy to the right"));
    assert!(window.has("only right.txt: Copy to the left"));
    assert!(!window.has("same.txt: same"));
    window.picture("sync");
    window.click("Show what is the same");
    assert!(window.has("same.txt: same"));

    // Nothing happens before the user has agreed.
    window.click("Synchronise…");
    assert!(window.has("Synchronise the folders now?"));
    window.picture("sync-question");
    window.press(Key::Escape);
    assert_eq!(contents(&window, "right").len(), 4);
    window.press_with(CTRL, Key::Enter);
    window.answer("Synchronise");
    window.settle();
    let expected = [
        "docs/only left.txt=1",
        "newer.txt=left",
        "older.txt=right",
        "only right.txt=1",
        "same.txt=1",
    ];
    assert_eq!(contents(&window, "left"), expected);
    assert_eq!(contents(&window, "right"), expected);
    assert!(window.has("The folders are synchronised"));
    assert!(window.names(0).contains(&"only right.txt".to_owned()));

    window.press_with(CTRL_SHIFT, Key::S);
    assert!(window.has("Both folders have the same files"));
    assert!(!window.is_enabled("Synchronise…"));
}

#[test]
fn one_side_is_updated_or_mirrored() {
    let mut window = window(FILES);
    window.press_with(CTRL_SHIFT, Key::S);
    window.click_combo("Direction");
    window.click("Update the right side");
    assert!(window.has("only right.txt: Leave as it is"));
    assert!(window.has("older.txt: Leave as it is"));
    assert!(window.has("newer.txt: Copy to the right"));
    window.click_combo("Direction");
    window.click("Make right like left");
    assert!(window.has("only right.txt: Delete on the right"));
    assert!(window.has("older.txt: Copy to the right"));
    window.click("Synchronise…");
    assert!(window.has("Deleted in it: 1"), "{}", window.text());
    // The files of a test do not belong into the trash.
    window.click("Move files of this computer to the trash");
    assert!(window.has("This cannot be undone."));
    window.picture("sync-mirror");
    window.answer("Synchronise");
    window.settle();
    assert_eq!(contents(&window, "right"), contents(&window, "left"));
    assert_eq!(contents(&window, "left").len(), 4);
}

#[test]
fn every_item_can_be_decided_differently() {
    let mut window = window(FILES);
    window.press_with(CTRL_SHIFT, Key::S);
    // The first row is the folder, and what is in it follows.
    window.press(Key::Backspace);
    assert!(window.has("docs/only left.txt: Leave as it is"));
    assert!(window.has("docs: Leave as it is"));
    // A file needs its folder.
    window.click("docs/only left.txt: Leave as it is");
    assert!(window.has("docs/only left.txt: Copy to the right"));
    assert!(window.has("docs: Copy to the right"));
    window.press(Key::ArrowDown);
    window.press(Key::ArrowLeft);
    assert!(window.has("newer.txt: Copy to the left"));
    // There are two versions of this file, and one of the other.
    window.press(Key::F3);
    assert!(window.has("Compare files") && window.has("1 difference"));
    window.press(Key::Escape);
    // Two files at once.
    window.press(Key::ArrowDown);
    window.press_with(SHIFT, Key::ArrowDown);
    window.press(Key::Delete);
    assert!(window.has("only right.txt: Delete on the right"));
    assert!(window.has("older.txt: Copy to the left"), "it cannot go");
    window.press(Key::Backspace);
    assert!(window.has("older.txt: Leave as it is"));
    assert!(window.has("only right.txt: Leave as it is"));
    window.press_with(CTRL, Key::Enter);
    window.answer("Synchronise");
    window.settle();
    assert_eq!(window.read("left/newer.txt"), "right");
    assert_eq!(window.read("left/older.txt"), "left");
    assert_eq!(window.read("right/docs/only left.txt"), "1");
    assert!(!window.path("left/only right.txt").exists());
}

#[test]
fn what_is_compared_can_be_chosen() {
    let mut window = window(&[
        ("left/a.txt", "one"),
        ("left/b.jpg", "1"),
        ("right/a.txt", "two"),
        ("right/target/c.txt", "1"),
    ]);
    window.press_with(CTRL_SHIFT, Key::S);
    // The size and the time are the same.
    assert!(!window.has("a.txt: same"));
    assert!(window.has("target/c.txt: Copy to the left"));
    window.click("Compare contents");
    window.click("Compare again");
    assert!(window.has("a.txt: different, but none is newer"));
    assert!(window.has("a.txt: Leave as it is"));
    window.click_field("Files | what to leave out");
    window.type_text("*.txt|target");
    window.press(Key::Enter);
    assert!(!window.has("target/c.txt: Copy to the left"));
    assert!(!window.has("b.jpg: Copy to the right"));
    assert!(
        window.has("Nothing to do  ·  2 left out"),
        "{}",
        window.text()
    );
}

#[test]
fn folders_in_each_other_cannot_be_synchronised() {
    let window = Window::new(&[("a/b/c.txt", "1")]);
    let mut window = window.restart_with(["left", "left/a"]);
    window.press_with(CTRL_SHIFT, Key::S);
    let text = "One of the folders is in the other one, or both are the same.";
    assert!(window.has(text), "{}", window.text());
    assert!(!window.is_enabled("Synchronise…"));
    window.press(Key::Escape);
    assert_eq!(window.names(0), ["a"]);
}

/// Where a name is drawn below the headings of the page, from left to right.
fn drawn(window: &Window, name: &str) -> Vec<Rect> {
    let all = window.drawn().into_iter();
    let mut places: Vec<_> = all
        .filter(|(text, place)| text == name && place.top() > 100.0)
        .map(|(_, place)| place)
        .collect();
    places.sort_by(|a, b| a.left().total_cmp(&b.left()));
    places
}

#[test]
fn both_sides_are_next_to_each_other() {
    let mut window = window(FILES);
    window.press_with(CTRL_SHIFT, Key::S);
    // The list has one column for all names.
    assert_eq!(drawn(&window, "newer.txt").len(), 1);
    window.click("Two columns");
    window.picture("sync-sides");
    let middle = window.screen().center().x;
    for name in ["newer.txt", "older.txt"] {
        let places = drawn(&window, name);
        assert_eq!(places.len(), 2, "{name}");
        assert!(places[0].right() < middle && places[1].left() > middle);
        assert_eq!(places[0].top(), places[1].top());
    }
    // The other side of these is empty.
    let only = drawn(&window, "only left.txt");
    assert!(only.len() == 1 && only[0].right() < middle, "{only:?}");
    let only = drawn(&window, "only right.txt");
    assert!(only.len() == 1 && only[0].left() > middle, "{only:?}");

    // What happens is chosen as in the list.
    window.click("newer.txt: Copy to the right");
    assert!(window.has("newer.txt: Leave as it is"));
    window.press(Key::ArrowLeft);
    assert!(window.has("newer.txt: Copy to the left"));
    window.press_with(CTRL, Key::Enter);
    window.answer("Synchronise");
    window.settle();
    assert_eq!(contents(&window, "left"), contents(&window, "right"));
    assert_eq!(window.read("left/newer.txt"), "right");
}

#[test]
fn chosen_rows_stay_when_the_view_changes() {
    let mut window = window(FILES);
    window.press_with(CTRL_SHIFT, Key::S);
    window.press(Key::ArrowDown);
    window.press(Key::ArrowDown);
    window.press_with(SHIFT, Key::ArrowDown);
    let chosen = |window: &Window| -> Vec<bool> {
        let rows = [
            "docs: only on the left",
            "docs/only left.txt: only on the left",
            "newer.txt: newer on the left",
            "older.txt: newer on the right",
            "only right.txt: only on the right",
        ];
        rows.iter().map(|row| window.is_checked(row)).collect()
    };
    let before = [false, false, true, true, false];
    assert_eq!(chosen(&window), before);
    window.click("Two columns");
    assert_eq!(chosen(&window), before);
    // The keys go on there.
    window.press(Key::Backspace);
    assert!(window.has("newer.txt: Leave as it is"));
    assert!(window.has("older.txt: Leave as it is"));
    window.click("One column");
    assert_eq!(chosen(&window), before);
    assert!(window.has("newer.txt: Leave as it is"));
    window.press(Key::ArrowRight);
    assert!(window.has("older.txt: Copy to the right"));

    // The next time begins with what was chosen last.
    window.click("Two columns");
    window.press(Key::Escape);
    let mut window = window.restart();
    window.press_with(CTRL_SHIFT, Key::S);
    assert_eq!(drawn(&window, "newer.txt").len(), 2);
    window.click("One column");
    window.press(Key::Escape);
    window.press_with(CTRL_SHIFT, Key::S);
    assert_eq!(drawn(&window, "newer.txt").len(), 1);
}

#[test]
fn both_sides_fit_into_small_windows() {
    let long = "some folder/another folder with a long name/the last folder of them all";
    let files = [
        (
            format!("left/{long}/a file with quite a long name.txt"),
            "1",
        ),
        (
            format!("right/{long}/a file with quite a long name.txt"),
            "22",
        ),
        (format!("right/{long}/b.txt"), "1"),
    ];
    let files = files.each_ref().map(|(name, text)| (name.as_str(), *text));
    for theme in [Theme::Light, Theme::Dark] {
        let settings = Settings {
            theme,
            sync_sides: true,
            ..Settings::default()
        };
        let mut window = window_with(&files, settings);
        window.press_with(CTRL_SHIFT, Key::S);
        for width in [1184.0, 900.0, 640.0, 584.0] {
            window.resize([width, 420.0]);
            // No name goes, but the first folders do.
            assert_eq!(drawn(&window, "b.txt").len(), 1, "{width}");
            let all = window.drawn();
            let folders = all.iter().filter(|(text, _)| text.ends_with("them all/"));
            let cut = folders.filter(|(text, _)| text.starts_with('…')).count();
            assert!(cut >= 1, "{width}: {all:?}");
            window.picture(&format!("sync-sides-{theme:?}-{width}"));
        }
    }
}

/// A server with nothing but these files, whose names can have capital letters or not.
struct Shelf {
    name: &'static str,
    entries: Vec<Entry>,
}

impl Vfs for Shelf {
    fn label(&self) -> String {
        format!("shelf://{}.example", self.name)
    }
    fn caps(&self) -> Caps {
        Caps::WRITE
    }
    fn list(&self, _: &VPath) -> Result<Vec<Entry>> {
        Ok(self.entries.clone())
    }
    fn stat(&self, path: &VPath) -> Result<Entry> {
        let name = path.name().unwrap_or_default();
        let mut entries = self.entries.iter();
        let entry = entries.find(|entry| entry.name.eq_ignore_ascii_case(name));
        entry.cloned().ok_or(ErrorKind::NotFound.into())
    }
    fn open_read(&self, _: &VPath, _: u64) -> Result<ReadStream> {
        Err(ErrorKind::Unsupported.into())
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

/// Opens the page for two servers with these files, and with a column for each of them.
fn shelves(left: Vec<Entry>, right: Vec<Entry>) -> Window {
    let settings = Settings {
        sync_sides: true,
        ..Settings::default()
    };
    let mut window = Window::with_settings(&[], settings);
    let context = egui::Context::default();
    for (side, name, entries) in [(0, "left", left), (1, "right", right)] {
        let place = Location::new(Arc::new(Shelf { name, entries }), VPath::root());
        window.app().panes[side].tab_mut().go(place, None, &context);
    }
    window.settle();
    window.press_with(CTRL_SHIFT, Key::S);
    window.wait("the comparison", |w| w.text().contains(" left"));
    window
}

fn file(name: &str, size: u64) -> Entry {
    Entry {
        size,
        ..Entry::new(name, Kind::File)
    }
}

#[test]
fn names_are_shown_as_they_are_on_each_side() {
    let left = vec![file("Report.TXT", 1), file("other.txt", 1)];
    let right = vec![
        file("report.txt", 22),
        file("OTHER.txt", 2),
        file("only right", 1),
    ];
    let mut window = shelves(left, right);
    let middle = window.screen().center().x;
    let names = |window: &Window, name: &str| {
        let all = drawn(window, name).into_iter();
        all.map(|place| place.left() < middle).collect::<Vec<_>>()
    };
    assert_eq!(names(&window, "Report.TXT"), [true]);
    assert_eq!(names(&window, "report.txt"), [false]);
    assert_eq!(names(&window, "OTHER.txt"), [false]);
    assert_eq!(names(&window, "only right"), [false]);
    window.picture("sync-case");
    window.click("One column");
    assert_eq!(names(&window, "Report.TXT"), [true]);
    assert_eq!(names(&window, "report.txt"), [false; 0]);
}

#[test]
fn long_comparisons_scroll_as_fast_as_short_ones() {
    let open = |count: u64| {
        let files = |start: u64| {
            let names = (start..count).map(|n| file(&format!("folder of {n}, file {n:06}.txt"), n));
            names.collect::<Vec<_>>()
        };
        let mut window = shelves(files(0), files(count / 2));
        window.press(Key::Home);
        window
    };
    let (mut short, mut long) = (open(1_000), open(100_000));
    let [few, many] = common::frames([&mut short, &mut long]);
    println!("{few:?} for 1000 rows, {many:?} for 100 000 rows");
    assert!(many < 2 * few + Duration::from_millis(5));
}
