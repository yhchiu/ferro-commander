//! Clicks that change names in the list.

mod common;

use common::{Window, zip};
use egui::{Event, Key, Modifiers, Pos2, vec2};
use ferro_app::{
    keys::Command,
    settings::{Settings, View},
};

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
