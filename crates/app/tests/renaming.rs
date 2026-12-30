//! Clicks that change names in the list, and what renaming many files has done.

mod common;

use common::{CTRL, Window, zip};
use egui::{Event, Key, Modifiers, Pos2, vec2};
use ferro_app::{
    keys::Command,
    settings::{Settings, View},
};
use ferro_core::Location;
use ferro_vfs::*;
use std::sync::{Arc, Mutex};

const FILES: &[(&str, &str)] = &[("a.txt", "1"), ("b.txt", "2"), ("folder/c.txt", "3")];

const FIELD: &str = "New name";

/// Longer than the time in which another click makes it a double click.
const LONG: f64 = 0.8;

/// Seconds for each frame, so that a click with all that comes after it takes less time.
const FAST: f64 = 0.03;

fn name(window: &Window, name: &str) -> Pos2 {
    window.place_of_drawn(name).center()
}

/// Clicks and waits. Returns whether a name can be changed then, which is not done.
fn renames(window: &mut Window, at: Pos2) -> bool {
    renames_with(window, Modifiers::NONE, at)
}

fn renames_with(window: &mut Window, held: Modifiers, at: Pos2) -> bool {
    window.clicks_at(held, at, 1);
    window.pass(LONG);
    let renames = window.has(FIELD);
    if renames {
        window.press(Key::Escape);
        window.pass(LONG);
        assert!(!window.has(FIELD));
    }
    renames
}

#[test]
fn a_second_click_on_a_name_changes_it() {
    let mut window = Window::new(FILES);
    for view in [View::Details, View::Brief, View::Thumbnails] {
        window.app().panes[0].tab_mut().set_view(view);
        window.settle();
        let (a, b) = (name(&window, "a.txt"), name(&window, "b.txt"));
        assert!(!renames(&mut window, a), "the first one chooses");
        assert!(renames(&mut window, a), "{view:?}");
        // It is still chosen.
        assert!(renames(&mut window, a), "{view:?}");
        assert!(!renames(&mut window, b), "{view:?}");
        assert!(renames(&mut window, b), "{view:?}");

        // Beside the letters, a click only chooses.
        let row = window.places_of("b.txt").remove(0);
        let letters = window.place_of_drawn("b.txt");
        let beside = match view {
            View::Thumbnails => row.center_top() + vec2(0.0, 40.0),
            _ => letters.left_center() - vec2(15.0, 0.0),
        };
        assert!(row.contains(beside));
        assert!(!renames(&mut window, beside), "{view:?}");
        let behind = letters.right_center() + vec2(8.0, 0.0);
        assert!(row.contains(behind));
        assert!(!renames(&mut window, behind), "{view:?}");
    }
    // Neither does one in another column.
    window.app().panes[0].tab_mut().set_view(View::Details);
    window.settle();
    let size = window.place_of_drawn("1 B").center();
    for _ in 0..3 {
        assert!(!renames(&mut window, size));
    }
}

#[test]
fn the_name_is_changed_as_with_the_key() {
    let mut window = Window::new(FILES);
    let a = name(&window, "a.txt");
    window.pace = Some(FAST);
    window.click_at(a);
    window.pass(LONG);
    window.click_at(a);
    // Not at once, since it can be the first half of a double click.
    assert!(!window.has(FIELD));
    window.pass(0.5);
    window.picture("rename-with-a-click");
    window.type_text("new");
    window.press(Key::Enter);
    window.wait("the new name", |w| {
        w.names(0).contains(&"new.txt".to_owned())
    });
    // One click chooses it again.
    let new = name(&window, "new.txt");
    assert!(!renames(&mut window, new));
    assert!(renames(&mut window, new));
}

#[test]
fn the_keyboard_chooses_as_well() {
    let mut window = Window::new(FILES);
    window.press(Key::ArrowDown);
    window.press(Key::ArrowDown);
    assert_eq!(window.cursor(), "a.txt");
    let a = name(&window, "a.txt");
    assert!(renames(&mut window, a));
}

#[test]
fn a_cursor_is_no_choice() {
    let mut window = Window::new(FILES);
    // The program puts it somewhere.
    window.select("a.txt");
    let a = name(&window, "a.txt");
    assert!(!renames(&mut window, a));
    // The same after leaving a folder
    let folder = name(&window, "folder");
    window.double_click_at(folder);
    assert_eq!(window.names(0), ["c.txt"]);
    window.press(Key::Backspace);
    assert_eq!(window.cursor(), "folder");
    window.pass(LONG);
    let folder = name(&window, "folder");
    assert!(!renames(&mut window, folder));
    assert!(renames(&mut window, folder));
}

#[test]
fn everything_else_stops_it() {
    let mut window = Window::new(FILES);
    let (a, b) = (name(&window, "a.txt"), name(&window, "b.txt"));
    window.pace = Some(FAST);
    window.click_at(a);
    window.pass(LONG);
    type Do = fn(&mut Window, [Pos2; 2]);
    let cases: [(&str, Do); 6] = [
        ("a key", |window, _| window.press(Key::Home)),
        ("a letter", |window, _| {
            window.event(Event::Text("x".into()));
        }),
        ("the wheel", |window, _| {
            window.turn_wheel(Modifiers::NONE, 40.0);
        }),
        ("another click", |window, [_, b]| window.click_at(b)),
        ("a menu", |window, [a, _]| window.right_click_at(a)),
        ("another window", |window, _| {
            window.event(Event::WindowFocused(false));
        }),
    ];
    for (what, action) in cases {
        window.click_at(a);
        action(&mut window, [a, b]);
        window.pass(LONG);
        assert!(!window.has(FIELD), "{what}");
        window.press(Key::Escape);
        window.press(Key::Escape);
        window.click_at(a);
        window.pass(LONG);
        // It may have been chosen already.
        if window.has(FIELD) {
            window.press(Key::Escape);
        }
        window.pass(LONG);
    }
    // Without them, it works.
    assert!(renames(&mut window, a));

    // Dragging is no click.
    let folder = name(&window, "folder");
    window.drag_at(a, folder);
    window.pass(LONG);
    assert!(!window.has(FIELD));
}

#[test]
fn double_clicks_open() {
    let mut window = Window::new(FILES);
    let folder = name(&window, "folder");
    window.click_at(folder);
    window.pass(LONG);
    // Slow ones count too, as on Windows.
    window.pace = Some(FAST);
    window.click_at(folder);
    window.pass(0.1);
    window.click_at(folder);
    window.pass(LONG);
    assert!(!window.has(FIELD));
    assert_eq!(window.names(0), ["c.txt"]);
}

#[test]
fn only_plain_clicks_on_one_item_count() {
    let mut window = Window::new(FILES);
    let (a, b) = (name(&window, "a.txt"), name(&window, "b.txt"));
    assert!(!renames(&mut window, a));
    assert!(!renames_with(&mut window, Modifiers::SHIFT, a));
    // Marks it, and once more takes the mark away.
    assert!(!renames_with(&mut window, Modifiers::COMMAND, a));
    // The way up has no name.
    let up = name(&window, "..");
    assert!(!renames(&mut window, up));
    assert!(!renames(&mut window, up));
    // Several items keep their marks.
    window.clicks_at(Modifiers::NONE, a, 1);
    window.clicks_at(Modifiers::COMMAND, b, 1);
    assert_eq!(window.app().panes[0].tab().marked_count(), 2);
    assert!(!renames(&mut window, a));
    assert!(!renames(&mut window, a));
    assert_eq!(window.app().panes[0].tab().marked_count(), 2);
}

#[test]
fn clicks_that_are_about_something_else_do_not_count() {
    let mut window = Window::new(FILES);
    std::fs::write(window.path("right/z.txt"), "").unwrap();
    window.press(Key::Tab);
    window.app().run(Command::Refresh);
    window.press(Key::Tab);
    let (a, z) = (name(&window, "a.txt"), name(&window, "z.txt"));
    assert!(!renames(&mut window, a));
    // From the other pane
    assert!(!renames(&mut window, z));
    assert!(!renames(&mut window, a));
    assert!(renames(&mut window, a));
    // It closes a menu.
    window.right_click_at(a);
    window.pass(LONG);
    assert!(!renames(&mut window, a));
    assert!(renames(&mut window, a));
    // It brings the window to the front.
    window.pace = Some(FAST);
    window.focus(false);
    window.pass(LONG);
    window.focus(true);
    assert!(!renames(&mut window, a));
    assert!(renames(&mut window, a));
    window.focus(true);
    window.pass(LONG);
    assert!(renames(&mut window, a));
    // On some systems, the click comes first.
    window.focus(false);
    assert!(!renames(&mut window, a));
}

#[test]
fn it_can_be_turned_off() {
    let settings = Settings {
        rename_with_click: false,
        ..Settings::default()
    };
    let mut window = Window::with_settings(FILES, settings);
    let a = name(&window, "a.txt");
    assert!(!renames(&mut window, a));
    assert!(!renames(&mut window, a));
    window.press_with(Modifiers::COMMAND, Key::Comma);
    window.click("File list");
    window.click("Rename with a second click on the name");
    window.answer("Close");
    window.click_at(a);
    window.pass(LONG);
    assert!(renames(&mut window, a) || renames(&mut window, a));
}

#[test]
fn nothing_happens_where_nothing_can_change() {
    // Behind another file, archives cannot be changed.
    let archive = [b"#!/bin/sh\nexit\n".to_vec(), zip(&[("c.txt", b"3")])].concat();
    let mut window = Window::new(&[]);
    std::fs::write(window.path("left/files.zip"), archive).unwrap();
    window.app().run(Command::Refresh);
    window.settle();
    window.select("files.zip");
    window.press(Key::Enter);
    window.wait("the archive", |w| w.names(0) == ["c.txt"]);
    let c = name(&window, "c.txt");
    for _ in 0..3 {
        assert!(!renames(&mut window, c));
    }
    assert!(
        !window.text().contains("Cannot change"),
        "{}",
        window.text()
    );
}

const MANY: &[(&str, &str)] = &[("1.jpg", "1"), ("2.jpg", "2"), ("3.jpg", "3"), ("x", "x")];

/// Opens the page for all pictures with this template for the names.
fn many(window: &mut Window, template: &str) {
    window.press_with(CTRL, Key::A);
    window.app().run(Command::MultiRename);
    window.settle();
    window.press_with(CTRL, Key::A);
    window.type_text(template);
}

/// The lines of the list with their signs.
fn lines(window: &Window) -> Vec<String> {
    let text = window.text();
    let lines = text.lines().filter_map(|line| {
        let line = line.trim_start().strip_prefix("Label ")?;
        line.starts_with(['→', '✓', '✗']).then(|| line.to_owned())
    });
    lines.collect()
}

#[test]
fn the_page_tells_that_all_have_new_names() {
    let mut window = Window::new(&MANY[..3]);
    many(&mut window, "trip [C]");
    window.press(Key::Enter);
    assert_eq!(
        lines(&window),
        ["✓ trip 1.jpg", "✓ trip 2.jpg", "✓ trip 3.jpg"]
    );
    // The old names are still there.
    assert!(window.is_drawn("1.jpg") && window.is_drawn("Renamed: 3"));
    assert!(!window.has("Rename") && !window.has("Try again"));
    window.picture("renamed");
    // Once more closes the page and renames nothing.
    window.press(Key::Enter);
    assert!(!window.has("Rename many"));
    assert_eq!(window.names(0), ["trip 1.jpg", "trip 2.jpg", "trip 3.jpg"]);
}

#[test]
fn a_change_in_the_form_goes_on_with_the_new_names() {
    let mut window = Window::new(&MANY[..3]);
    many(&mut window, "trip [C]");
    window.press(Key::Enter);
    window.press_with(CTRL, Key::A);
    window.type_text("[N]!");
    let next = ["→ trip 1!.jpg", "→ trip 2!.jpg", "→ trip 3!.jpg"];
    assert_eq!(lines(&window), next);
    assert!(window.is_drawn("3 names change") && !window.is_drawn("Renamed: 3"));
    // The change before can still be taken back.
    window.click("Undo");
    assert_eq!(lines(&window), ["✓ 1.jpg", "✓ 2.jpg", "✓ 3.jpg"]);
    assert!(window.is_drawn("Old names again: 3"));
    assert!(!window.has("Undo"));
    window.picture("renamed-back");
    window.answer("Close");
    assert_eq!(window.names(0), ["1.jpg", "2.jpg", "3.jpg"]);
}

#[test]
fn items_that_fail_come_first_and_can_be_tried_again() {
    let mut window = Window::new(MANY);
    window.app().panes[0].tab_mut().select("1.jpg");
    many(&mut window, "[N]-[C]");
    let hide = |window: &Window| {
        std::fs::rename(window.path("left/2.jpg"), window.path("right/2.jpg")).unwrap();
    };
    hide(&window);
    window.press(Key::Enter);
    let order = ["✗ 2-2.jpg", "✓ 1-1.jpg", "✓ 3-3.jpg", "✓ x-4"];
    assert_eq!(lines(&window), order);
    assert!(window.is_drawn("Renamed: 3"));
    assert!(window.is_drawn("Not renamed: 1"));
    window.picture("renamed-partly");
    // Nothing has changed.
    window.click("Try again");
    assert_eq!(lines(&window), order);
    std::fs::rename(window.path("right/2.jpg"), window.path("left/2.jpg")).unwrap();
    window.click("Try again");
    assert_eq!(
        lines(&window),
        ["✓ 1-1.jpg", "✓ 2-2.jpg", "✓ 3-3.jpg", "✓ x-4"]
    );
    assert!(window.is_drawn("Renamed: 4"));
    assert!(!window.has("Try again"));

    // Both together are taken back, as far as it is possible.
    std::fs::write(window.path("left/3.jpg"), "another one").unwrap();
    window.click("Undo");
    assert_eq!(lines(&window), ["✗ 3.jpg", "✓ 1.jpg", "✓ 2.jpg", "✓ x"]);
    assert!(window.is_drawn("Old names again: 3"));
    assert!(window.is_drawn("Not renamed: 1"));
    std::fs::remove_file(window.path("left/3.jpg")).unwrap();
    window.click("Try again");
    assert!(window.is_drawn("Old names again: 4"));
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["1.jpg", "2.jpg", "3.jpg", "x"]);
}

#[test]
fn nothing_can_be_taken_back_if_all_have_failed() {
    let mut window = Window::new(&MANY[..2]);
    many(&mut window, "trip [C]");
    for name in ["1.jpg", "2.jpg"] {
        std::fs::remove_file(window.path("left").join(name)).unwrap();
    }
    window.press(Key::Enter);
    assert_eq!(lines(&window), ["✗ trip 1.jpg", "✗ trip 2.jpg"]);
    assert!(window.is_drawn("Not renamed: 2"));
    assert!(!window.text().contains("Renamed: "));
    assert!(!window.has("Undo") && window.has("Try again"));
    window.press(Key::Escape);
    assert!(!window.has("Rename many"));
}

/// Files on a server whose names change only when a test wants it.
struct Slow {
    folder: VPath,
    may_go_on: Arc<Mutex<()>>,
}

impl Vfs for Slow {
    fn label(&self) -> String {
        "slow://server.example".into()
    }
    fn caps(&self) -> Caps {
        Caps::WRITE | Caps::RENAME
    }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        LocalFs.list(&self.place(dir))
    }
    fn stat(&self, path: &VPath) -> Result<Entry> {
        LocalFs.stat(&self.place(path))
    }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        LocalFs.open_read(&self.place(path), offset)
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
    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        if from.name() != Some("1.jpg") {
            drop(self.may_go_on.lock().unwrap());
        }
        LocalFs.rename(&self.place(from), &self.place(to), overwrite)
    }
}

impl Slow {
    fn place(&self, path: &VPath) -> VPath {
        let inside = path.relative_to(&VPath::root()).unwrap_or_default();
        inside
            .split('/')
            .filter(|part| !part.is_empty())
            .fold(self.folder.clone(), |folder, name| folder.child(name))
    }
}

#[test]
fn the_page_stays_while_it_works() {
    let mut window = Window::new(MANY);
    let gate = Arc::new(Mutex::new(()));
    let slow = Slow {
        folder: LocalFs::from_native(&window.path("left")),
        may_go_on: gate.clone(),
    };
    let context = egui::Context::default();
    let place = Location::new(Arc::new(slow), VPath::root());
    window.app().panes[0].tab_mut().go(place, None, &context);
    window.settle();
    many(&mut window, "trip [C]");
    let held = gate.lock().unwrap();
    window.harness_press(Key::Enter);
    window.wait("the first one", |w| w.is_drawn("1 of 4 names changed"));
    window.picture("renaming");
    // Nothing closes the page, and the window asks first.
    window.harness_press(Key::Escape);
    window.harness_click("Close");
    window.pass(0.5);
    assert!(window.has("Rename many"));
    window.close();
    assert!(!window.is_closed);
    assert!(window.has("Quit while files are being processed?"));
    window.harness_answer("Cancel");
    drop(held);
    window.wait("the result", |w| w.is_drawn("Renamed: 4"));
    window.press(Key::Escape);
    assert!(!window.has("Rename many"));
    assert_eq!(window.read("left/trip 4"), "x");
}

/// What the fields for the name and for the text to replace have.
fn rule(window: &mut Window) -> (String, String) {
    let last = window.app().settings.last_renaming.clone();
    let rule = last.unwrap_or_default();
    (rule.name, rule.find)
}

#[test]
fn the_values_of_the_last_time_are_there_again() {
    let mut window = Window::new(&MANY[..3]);
    many(&mut window, "trip [C]");
    assert!(!window.has("Usual values"), "nothing was used so far");
    // Closing the page without renaming keeps nothing.
    window.press(Key::Escape);
    assert_eq!(rule(&mut window).0, "[N]");
    many(&mut window, "trip [C]");
    window.click_field("Replace");
    window.type_text("i");
    window.click_field("By");
    window.type_text("a");
    window.press(Key::Enter);
    let trap = ["trap 1.jpg", "trap 2.jpg", "trap 3.jpg"];
    assert_eq!(window.names(0), trap);
    // They stay in the form, with a way to be rid of them.
    assert!(window.is_drawn("Values from the last time") && window.is_drawn("trip [C]"));
    window.press(Key::Enter);
    std::fs::write(window.path("left/4.jpg"), "4").unwrap();

    // Also after a restart. The counter begins with the same number, and nothing is renamed yet.
    let mut window = window.restart();
    window.press_with(CTRL, Key::A);
    window.app().run(Command::MultiRename);
    window.settle();
    let lines_there = lines(&window);
    assert_eq!(lines_there.len(), 4);
    assert_eq!(lines_there[0], "→ trap 1.jpg", "{lines_there:?}");
    assert!(window.path("left/4.jpg").exists());
    window.picture("renaming-again");

    // Something else that is not used changes nothing for the next time.
    window.type_text("other [C]");
    assert!(window.has("→ other 1.jpg") && window.has("Usual values"));
    window.press(Key::Escape);
    assert_eq!(rule(&mut window), ("trip [C]".into(), "i".into()));

    // The usual values are only for now as well, and the first field is ready for others.
    window.app().run(Command::MultiRename);
    window.settle();
    window.click("Usual values");
    assert!(window.has("→ 4.jpg") && !window.has("Usual values"));
    window.type_text("new [C]");
    assert!(window.has("→ new 1.jpg"));
    window.press(Key::Escape);
    window.app().run(Command::MultiRename);
    window.settle();
    assert!(window.has("→ trap 1.jpg"));
}

#[test]
fn saved_rules_and_undoing_go_with_the_last_values() {
    let mut window = Window::new(&MANY[..2]);
    many(&mut window, "trip [C]");
    window.click_menu("Saved rules");
    window.click_field("Name of this rule");
    window.type_text("Trip");
    window.click("Save rule");
    window.click_field("Name");
    window.press_with(CTRL, Key::A);
    window.type_text("photo [C]");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["photo 1.jpg", "photo 2.jpg"]);
    // Taking it back leaves the values, so that it is easy to correct them.
    window.click("Undo");
    assert_eq!(window.names(0), ["1.jpg", "2.jpg"]);
    assert_eq!(rule(&mut window).0, "photo [C]");
    window.click_menu("Saved rules");
    window.click("Trip");
    assert!(window.has("→ trip 1.jpg") && !window.has("Usual values"));
    window.press(Key::Escape);
    window.press_with(CTRL, Key::A);
    window.app().run(Command::MultiRename);
    window.settle();
    assert_eq!(lines(&window), ["→ photo 1.jpg", "→ photo 2.jpg"]);
    // Once more, now with the saved one.
    window.click_menu("Saved rules");
    window.click("Trip");
    window.click("Rename");
    assert_eq!(window.names(0), ["trip 1.jpg", "trip 2.jpg"]);
    assert_eq!(rule(&mut window).0, "trip [C]");
    let saved = &window.app().settings.renaming;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].rule.name, "trip [C]");
}

#[test]
fn last_values_can_be_impossible() {
    let settings = Settings {
        last_renaming: Some(ferro_core::rename::Rule {
            find: "(".into(),
            regex: true,
            ..Default::default()
        }),
        ..Settings::default()
    };
    let mut window = Window::with_settings(&MANY[..2], settings);
    window.press_with(CTRL, Key::A);
    window.app().run(Command::MultiRename);
    window.settle();
    assert!(lines(&window).is_empty());
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["1.jpg", "2.jpg"]);
    window.click("Usual values");
    assert_eq!(lines(&window), ["→ 1.jpg", "→ 2.jpg"]);
}
