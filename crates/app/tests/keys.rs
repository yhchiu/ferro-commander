//! Keys that the user has changed.

mod common;

use common::*;
use egui::{Event, Key, Modifiers};
use ferro_app::{keys::Changes, settings::Settings};

fn settings(keys: &str) -> Settings {
    let keys: Changes = serde_json::from_str(keys).unwrap();
    Settings {
        keys,
        ..Default::default()
    }
}

#[test]
fn keys_from_the_settings_are_used_and_shown() {
    let changes = r#"{"NewFolder": ["Ctrl+Shift+K"], "Terminal": ["F7"], "Keys": ["/"]}"#;
    let mut window = Window::with_settings(&[("a.txt", "")], settings(changes));
    assert!(!window.has("Some keys in the settings do not work"));
    window.press(Key::F7);
    assert!(!window.has("New folder name"), "{}", window.text());
    window.press_with(CTRL_SHIFT, Key::K);
    window.type_text("new");
    window.press(Key::Enter);
    assert!(window.path("left/new").is_dir());

    window.event_with(Modifiers::NONE, Event::Text("/".into()));
    assert!(window.has("Ctrl+Shift+K"), "{}", window.text());
    window.press(Key::Escape);

    // They are still there after the next start.
    let mut window = window.restart();
    window.press_with(CTRL_SHIFT, Key::K);
    window.type_text("again");
    window.press(Key::Enter);
    assert!(window.path("left/again").is_dir());
}

#[test]
fn wrong_keys_in_the_settings_are_told() {
    let changes = r#"{"Copy": ["Hyper+C"], "Fly": ["F5"], "Move": ["Ctrl+T"], "Swap": ["Ctrl+T"]}"#;
    let mut window = Window::with_settings(&[], settings(changes));
    let text = window.text();
    for line in [
        "Some keys in the settings do not work",
        "Copy: “Hyper+C” cannot be used.",
        "“Fly” is no command of this version.",
        "Ctrl+T is for “Move” and not for “Swap panes” too.",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    // What this version does not know is not lost.
    window.press(Key::F7);
    window.press(Key::Escape);
    let window = window.restart();
    assert!(window.read("config/settings.json").contains("Fly"));
}

#[test]
fn shift_and_delete_do_not_cut_on_windows() {
    let mut window = Window::new(&[("a.txt", "")]);
    window.select("a.txt");
    // This is what the library for windows makes of it.
    window.event_with(Modifiers::SHIFT, Event::Cut);
    assert!(window.text().contains("permanently?"), "{}", window.text());
}
