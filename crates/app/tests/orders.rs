//! Tests about how lists are sorted.

mod common;

use common::{Window, zip};
use egui::{Key, Modifiers};
use ferro_app::{keys::Command, settings::Settings};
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
    let settings = Settings {
        keep_orders: false,
        ..Settings::default()
    };
    let mut window = Window::with_settings(&FILES, settings);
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

const USUAL: [&str; 4] = ["sub", "a.txt", "b.txt", "c.txt"];
const BY_SIZE: [&str; 4] = ["sub", "c.txt", "b.txt", "a.txt"];

/// What is written about orders.
fn kept(window: &Window) -> String {
    fs::read_to_string(window.path("config/state.json")).unwrap_or_default()
}

#[test]
fn each_folder_keeps_its_order() {
    let mut window = Window::new(&FILES);
    // The same folder is also in another tab and in the other pane.
    window.press_with(CTRL, Key::T);
    window.app().run(Command::SameFolder);
    window.settle();
    assert_eq!(window.names(1), USUAL);
    sort(&mut window, "Size");
    assert_eq!(window.names(0), BY_SIZE);
    assert_eq!(window.names(1), BY_SIZE);
    window.press_with(CTRL, Key::Tab);
    assert_eq!(window.names(0), BY_SIZE);

    // Other folders do not have it, no matter how the user goes there.
    window.select("sub");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["x.txt", "y.txt"]);
    window.press(Key::Backspace);
    assert_eq!(window.names(0), BY_SIZE);
    window.press_with(Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(window.names(0), ["x.txt", "y.txt"]);
    sort(&mut window, "Name");
    assert_eq!(window.names(0), ["y.txt", "x.txt"], "the other way round");
    window.press_with(Modifiers::ALT, Key::ArrowRight);
    assert_eq!(window.names(0), BY_SIZE);

    assert_eq!(kept(&window), "", "it is written at the end");
    window = window.restart();
    let text = kept(&window);
    assert!(text.contains(r#""column": "size""#) && text.contains("/left/sub"));
    assert!(!window.read("config/settings.json").contains("left/sub"));
    assert_eq!(window.names(0), BY_SIZE);
    window.select("sub");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["y.txt", "x.txt"]);
}

#[test]
fn the_menus_bring_the_usual_order_back() {
    let mut window = Window::new(&FILES);
    let title = window.places_of("Modified")[0].center();
    let empty = window.places_of("Left pane")[0].center_bottom() - egui::vec2(0.0, 20.0);
    for place in [title, empty] {
        sort(&mut window, "Size");
        assert_eq!(window.names(0), BY_SIZE);
        window.right_click_at(place);
        window.picture("menu-usual-order");
        window.click_menu("Usual order");
        assert_eq!(window.names(0), USUAL);
        assert!(!window.has("Usual order"));
    }
    // The title of a pane that was not active is about that pane.
    window.press(Key::Tab);
    sort(&mut window, "Size");
    window.press(Key::Tab);
    window.right_click_at(title);
    window.click_menu("Usual order");
    assert_eq!(
        (window.app().active, window.names(0)),
        (0, USUAL.map(String::from).to_vec())
    );
    window = window.restart();
    assert!(!kept(&window).contains("size"));

    // Now it follows the settings again.
    choose(&mut window, "Size", false);
    assert_eq!(window.names(0), BY_SIZE);
}

#[test]
fn the_memory_for_orders_can_be_turned_off_and_cleared() {
    let mut window = Window::new(&FILES);
    sort(&mut window, "Size");
    let toggle = |window: &mut Window| {
        settings(window);
        window.click_check_box("Remember the order of each folder");
        window.answer("Close");
    };
    toggle(&mut window);
    assert_eq!(window.names(0), BY_SIZE, "nothing moves on the screen");
    // From now on it belongs to the tab.
    sort(&mut window, "Size");
    assert_eq!(window.names(0), USUAL);
    window.select("sub");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["x.txt", "y.txt"]);
    assert!(window.app().panes[0].tab().order().descending);
    window.press(Key::Backspace);
    window = window.restart();
    assert_eq!(window.names(0), USUAL, "it is not remembered");
    toggle(&mut window);
    assert_eq!(window.names(0), BY_SIZE, "what was known is still there");

    settings(&mut window);
    window.scroll("Remember the order of each folder", 300.0);
    window.click("Forget all of them (1)");
    assert!(window.has("Forget all of them (0)"));
    window.picture("settings-orders");
    window.answer("Close");
    assert_eq!(window.names(0), USUAL);
    window = window.restart();
    assert!(!kept(&window).contains("size"));
}

#[test]
fn lists_of_many_folders_have_an_order_for_themselves() {
    let mut window = Window::new(&FILES);
    sort(&mut window, "Size");
    window.app().run(Command::Flat);
    window.settle();
    let flat = ["c.txt", "y.txt", "b.txt", "x.txt", "a.txt"];
    assert_eq!(window.names(0), flat, "it begins like the folder");
    sort(&mut window, "Folder");
    assert_eq!(window.names(0)[3..], ["x.txt", "y.txt"]);
    window.press_with(CTRL, Key::R);
    assert_eq!(window.names(0)[3..], ["x.txt", "y.txt"]);
    window.app().run(Command::Flat);
    window.settle();
    assert_eq!(window.names(0), BY_SIZE, "the folder has its own again");
    window = window.restart();
    assert_eq!(kept(&window).matches("column").count(), 1);
}

#[test]
fn a_broken_file_is_no_problem() {
    let mut window = Window::new(&FILES);
    window.app().end();
    fs::write(window.path("config/state.json"), "{ \"orders\": [").unwrap();
    window = window.restart();
    assert_eq!(window.names(0), USUAL);
    assert!(window.path("config/state.broken.json").exists());
    sort(&mut window, "Size");
    window = window.restart();
    assert_eq!(window.names(0), BY_SIZE);
}

#[test]
fn folders_in_archives_keep_their_order_too() {
    let mut window = Window::new(&[]);
    let data = zip(&[("docs/a.txt", b"12"), ("docs/b.txt", b"1"), ("c.txt", b"")]);
    fs::write(window.path("left/files.zip"), data).unwrap();
    window.press_with(CTRL, Key::R);
    let enter = |window: &mut Window| {
        for name in ["files.zip", "docs"] {
            window.select(name);
            window.press(Key::Enter);
        }
    };
    enter(&mut window);
    sort(&mut window, "Size");
    assert_eq!(window.names(0), ["b.txt", "a.txt"]);
    window.press(Key::Backspace);
    assert_eq!(window.names(0), ["docs", "c.txt"]);
    window = window.restart();
    assert!(
        kept(&window).contains("files.zip/docs"),
        "{}",
        kept(&window)
    );
    enter(&mut window);
    assert_eq!(window.names(0), ["b.txt", "a.txt"]);
}
