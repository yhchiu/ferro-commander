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

/// Opens the window with the keys and shows only one command.
fn find(window: &mut Window, command: &str) {
    window.press(Key::F1);
    window.type_text(command);
}

#[test]
fn keys_are_changed_by_pressing_new_ones() {
    let mut window = Window::new(&[("a.txt", "")]);
    find(&mut window, "new folder");
    window.picture("keys");
    assert!(!window.has("F5"), "{}", window.text());
    window.click("F7");
    assert!(window.has("Press the new keys…"));
    window.picture("keys-recording");
    // Needed for the filter
    window.press(Key::K);
    assert!(window.has("These are needed for typing or for moving in the list."));
    window.press_with(CTRL_SHIFT, Key::K);
    assert!(window.has("Ctrl+Shift+K"), "{}", window.text());
    assert!(!window.has("F7"));

    // Another one, which is not on its own on Windows.
    window.click("Add keys for “New folder”");
    window.event_with(Modifiers::SHIFT, Event::Cut);
    assert!(
        window.has("Shift+Delete belongs to “Delete permanently”."),
        "{}",
        window.text()
    );
    window.press(Key::Escape);
    window.click("Add keys for “New folder”");
    window.press_with(ALT, Key::End);
    window.click("Close");

    let mut window = window.restart();
    for (modifiers, key, name) in [(CTRL_SHIFT, Key::K, "one"), (ALT, Key::End, "two")] {
        window.press_with(modifiers, key);
        window.type_text(name);
        window.press(Key::Enter);
        assert!(window.path("left").join(name).is_dir(), "{name}");
    }

    // Without any
    find(&mut window, "new folder");
    window.click("Ctrl+Shift+K");
    window.click("Remove Ctrl+Shift+K");
    assert!(!window.has("Ctrl+Shift+K"), "{}", window.text());
    window.press(Key::Escape);
    window.press_with(CTRL_SHIFT, Key::K);
    assert!(!window.has("Create"), "{}", window.text());
}

#[test]
fn keys_of_other_commands_are_only_taken_after_a_question() {
    let mut window = Window::new(&[]);
    let keys = |window: &Window| window.read("config/settings.json");
    find(&mut window, "new");
    window.click("Add keys for “New folder”");
    window.press_with(CTRL, Key::T);
    assert!(
        window.has("Ctrl+T belongs to “New tab”."),
        "{}",
        window.text()
    );
    window.picture("keys-question");
    window.answer("Cancel");
    window.click("Add keys for “New folder”");
    window.press_with(CTRL, Key::T);
    // The button has the keyboard.
    window.press(Key::Enter);
    assert!(!window.has("Ctrl+T belongs to “New tab”."));
    assert!(window.has("Ctrl+T"));

    // Restored keys are taken back.
    window.click("Add keys for “New tab”");
    window.press(Key::F7);
    assert!(
        window.has("F7 belongs to “New folder”."),
        "{}",
        window.text()
    );
    window.click("Use here instead");
    window.click("Restore the usual keys of “New folder”");
    assert!(window.has("F7 belongs to “New tab”."), "{}", window.text());
    window.click("Use here instead");
    assert!(
        keys(&window).contains(r#""NewTab": []"#),
        "{}",
        keys(&window)
    );
    window.click("Restore the usual keys of “New tab”");
    assert!(!keys(&window).contains("\"keys\""), "{}", keys(&window));

    // All at once, and back.
    window.click("F7");
    window.press(Key::F12);
    window.click("Restore all usual keys");
    assert!(window.has("F7") && !window.has("F12"));
    window.click("Undo restoring");
    assert!(window.has("F12") && !window.has("F7"));
    window.press(Key::Escape);
    window.press(Key::F12);
    assert!(window.has("Create"), "{}", window.text());
}

/// The harness learns about the window in the way of screen readers. Like them, it stops the
/// program if the keyboard is given to something that is not there.
#[test]
fn every_command_can_be_run_from_the_menu() {
    use ferro_app::ui::bars;
    let run = |menu: &str, title: &str| {
        let settings = Settings {
            // Starts nothing here.
            terminal: "terminal".into(),
            // Not all of them are there otherwise.
            play_from_servers: true,
            ..Settings::default()
        };
        let files = [("a.txt", "abc"), ("docs/b.txt", "")];
        let mut window = Window::with_settings(&files, settings);
        window.select("a.txt");
        window.choose(menu, title);
        window.press(Key::Escape);
    };
    // Half a minute on a slow computer, unless several are busy with it.
    std::thread::scope(|scope| {
        for (_, menu, commands) in bars::menus() {
            let commands: Vec<_> = commands.iter().flatten().collect();
            for part in commands.chunks(8) {
                let part = part.to_vec();
                scope.spawn(move || part.iter().for_each(|command| run(menu, command.title())));
            }
        }
    });
}
