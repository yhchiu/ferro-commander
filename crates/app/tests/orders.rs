//! Tests about how lists are sorted.

mod common;

use common::Window;
use egui::{Key, Modifiers};
use ferro_app::keys::Command;
use std::fs;

const CTRL: Modifiers = Modifiers::COMMAND;

/// The largest file is the first one by name.
const FILES: [(&str, &str); 5] = [
    ("a.txt", "12345"),
    ("b.txt", "123"),
    ("c.txt", "1"),
    ("sub/x.txt", "123"),
    ("sub/y.txt", "1"),
];

/// Opens the settings for lists.
fn settings(window: &mut Window) {
    window.app().run(Command::Settings);
    window.settle();
    window.click("File list");
}

/// Changes the usual order.
fn choose(window: &mut Window, column: &str, changes_direction: bool) {
    settings(window);
    window.click_combo("Usual order");
    window.click_last(column);
    if changes_direction {
        window.click_check_box("In descending order");
    }
    window.picture("settings-order");
    window.answer("Close");
}

/// Clicks a title above the list on the left.
fn sort(window: &mut Window, title: &str) {
    let place = window.places_of(title)[0];
    window.click_at(place.center());
}

#[test]
fn lists_follow_the_usual_order_until_the_user_chooses_another() {
    let mut window = Window::new(&FILES);
    assert_eq!(window.names(0), ["sub", "a.txt", "b.txt", "c.txt"]);
    // One tab gets an order of its own.
    window.press_with(CTRL, Key::T);
    sort(&mut window, "Name");
    assert_eq!(window.names(0), ["sub", "c.txt", "b.txt", "a.txt"]);
    window.press_with(CTRL, Key::Tab);
    assert_eq!(window.names(0), ["sub", "a.txt", "b.txt", "c.txt"]);

    choose(&mut window, "Size", false);
    assert_eq!(window.names(0), ["sub", "c.txt", "b.txt", "a.txt"]);
    choose(&mut window, "Size", true);
    assert_eq!(window.names(0), ["sub", "a.txt", "b.txt", "c.txt"]);
    assert!(window.app().panes[1].tab().order().descending);

    // New tabs and other folders use it, too.
    window.press_with(CTRL, Key::T);
    assert_eq!(window.names(0), ["sub", "a.txt", "b.txt", "c.txt"]);
    window.select("sub");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["x.txt", "y.txt"]);
    window = window.restart();
    assert_eq!(window.names(0), ["sub", "a.txt", "b.txt", "c.txt"]);
    let order = window.app().panes[0].tab().order();
    assert_eq!(order, window.app().settings.usual_order);
}

#[test]
fn settings_of_other_versions_keep_their_meaning() {
    for (order, expected) in [
        ("", ["sub", "a.txt", "b.txt", "c.txt"]),
        (
            r#""usual_order": {"column": "size"},"#,
            ["sub", "c.txt", "b.txt", "a.txt"],
        ),
        (
            r#""usual_order": {"column": "owner", "then": "size"},"#,
            ["sub", "a.txt", "b.txt", "c.txt"],
        ),
    ] {
        let mut window = Window::new(&FILES);
        let text = format!(r#"{{{order} "language": "en", "favorites": ["/x"]}}"#);
        window.app().end();
        fs::write(window.path("config/settings.json"), text).unwrap();
        window = window.restart();
        assert_eq!(window.names(0), expected, "{order}");
        assert_eq!(window.app().settings.favorites.len(), 1, "{order}");
    }
}
