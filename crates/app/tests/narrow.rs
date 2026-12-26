//! Tests about windows that are too narrow for everything in one row.

mod common;

use common::{CTRL, SHIFT, Window};
use egui::Key;
use ferro_app::keys::Command;
use std::fs;

const LONG: &str = "a file whose name is so long that nobody would ever want to read all of it.md";

fn open(size: [f32; 2]) -> Window {
    let window = Window::new(&[(LONG, "# Title\nsome words"), ("b.rs", "fn main() {}\n")]);
    fs::write(window.path("right").join("b.rs"), "fn other() {}\n").unwrap();
    let mut window = window.restart_with(["left", "right"]);
    window.resize(size);
    window
}

#[track_caller]
fn nothing_collides(window: &Window, page: &str) {
    let collisions = window.collisions();
    assert!(collisions.is_empty(), "{page}: {collisions:#?}");
}

/// Opens the pages one after the other.
fn look_at_all(size: [f32; 2]) {
    let mut window = open(size);
    window.select(LONG);
    window.press(Key::F3);
    // The picture is only for looking at it.
    let check = |window: &mut Window, page: &str| {
        window.picture(&format!("narrow-{}-{page}", size[0]));
        nothing_collides(window, page);
    };
    check(&mut window, "document");
    for (key, mode) in [(Key::Num1, "text"), (Key::Num2, "bytes")] {
        window.press(key);
        check(&mut window, mode);
    }
    window.press(Key::Escape);
    window.press(Key::F4);
    window.type_text("more ");
    assert!(window.has("• changed"), "{}", window.text());
    check(&mut window, "editor");
    window.press_with(CTRL, Key::S);
    window.press(Key::Escape);

    window.select("b.rs");
    window.press_with(SHIFT, Key::F3);
    assert!(window.has("Compare files"));
    check(&mut window, "comparison");
    window.press(Key::Escape);

    let pages = [
        (Command::Search, "Search files"),
        (Command::Duplicates, "Find duplicates"),
        (Command::Sync, "Synchronise folders"),
        (Command::MultiRename, "Rename many"),
    ];
    for (command, title) in pages {
        window.app().run(command);
        window.settle();
        assert!(window.has(title), "{}", window.text());
        check(&mut window, title);
        window.press(Key::Escape);
    }
}

#[test]
fn nothing_collides_in_the_smallest_window() {
    look_at_all([640.0, 400.0]);
}

#[test]
fn nothing_collides_in_a_zoomed_window() {
    look_at_all([584.0, 372.0]);
}

#[test]
fn nothing_collides_in_a_large_window() {
    look_at_all([1180.0, 760.0]);
}

#[test]
fn options_get_their_own_row_only_if_necessary() {
    let mut window = open([1180.0, 760.0]);
    window.select("b.rs");
    window.press(Key::F3);
    let is_below = |window: &Window| {
        let [options, buttons] = ["Wrap lines", "Close"].map(|name| window.place_of(name));
        options.top() > buttons.bottom()
    };
    assert!(!is_below(&window));
    window.resize([640.0, 400.0]);
    assert!(is_below(&window));
    // They work there, too.
    window.click("Hex");
    assert!(!window.has("Wrap lines"));
    window.click("Text");
    window.resize([1180.0, 760.0]);
    assert!(!is_below(&window));
}

#[test]
fn dialogs_can_be_used_in_small_windows() {
    let mut window = open([584.0, 372.0]);
    let dialogs = [
        (Command::Pack, "New archive", "Cancel"),
        (Command::Properties, "Location", "Close"),
        // Not where it was left.
        (Command::Properties, "Location", "Close"),
        (Command::CreateLink, "To folder", "Cancel"),
        (Command::Connect, "Server", "Cancel"),
        (Command::Copy, "To folder", "Cancel"),
    ];
    let whole = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(584.0, 372.0));
    for (command, label, button) in dialogs {
        window.select("b.rs");
        window.app().run(command);
        window.settle();
        let name = command.name();
        window.picture(&format!("narrow-{name}"));
        let place = window.places_of(label)[0];
        assert!(whole.contains_rect(place), "{name}: {place:?}");
        // The keyboard leads to the buttons, and they come into sight.
        window.press(Key::Tab);
        let mut steps = 1;
        while window.focused().as_deref() != Some(button) {
            assert!(steps < 40, "{name}: {}", window.text());
            window.press(Key::Tab);
            steps += 1;
        }
        window.picture(&format!("narrow-{name}-below"));
        let place = window.place_of(button);
        assert!(whole.contains_rect(place), "{name}: {place:?}");
        window.answer(button);
        assert!(!window.has(button), "{name}");
    }
}
