//! The bar above the panes: what is in it and what its buttons do.

mod common;

use common::{CTRL, Window};
use egui::Key;
use ferro_app::{
    keys::Command,
    settings::{Settings, View},
    toolbar::Item,
};
use ferro_vfs::{LocalFs, VPath};
use std::path::Path;

fn with_items(files: &[(&str, &str)], items: Vec<Item>) -> Window {
    let settings = Settings {
        toolbar_items: Some(items),
        ..Settings::default()
    };
    Window::with_settings(files, settings)
}

fn folder(path: &Path, title: &str) -> Item {
    Item::Folder {
        path: LocalFs::from_native(path),
        title: title.into(),
        icon: "star".into(),
    }
}

fn program(line: &str, title: &str) -> Item {
    Item::Program {
        line: line.into(),
        title: title.into(),
        icon: String::new(),
    }
}

/// Changes the bar of a window that is open.
fn set(window: &mut Window, items: Vec<Item>) {
    window.app().settings.toolbar_items = Some(items);
    window.settle();
}

#[test]
fn buttons_do_what_they_say() {
    let mut window = with_items(&[("a/b", "")], Vec::new());
    let place = window.path("left/a");
    set(
        &mut window,
        vec![
            Item::command(Command::Brief),
            Item::Separator,
            folder(&place, "Work"),
            Item::Command {
                name: "FlyToTheMoon".into(),
                icon: String::new(),
            },
            Item::Space,
            folder(&place, ""),
        ],
    );
    window.picture("toolbar");
    assert!(!window.has("FlyToTheMoon"));
    window.click_first("Brief  (Ctrl+F1)");
    assert_eq!(window.app().panes[0].tab().view(), View::Brief);
    window.click("Work");
    assert_eq!(window.names(0), ["b"]);
    // In the active pane
    window.press(Key::Tab);
    window.click_first("a");
    assert_eq!(window.names(1), ["b"]);

    // What this version does not know is still there after a change.
    window.press_with(CTRL, Key::H);
    let window = window.restart();
    let saved = window.read("config/settings.json");
    assert!(saved.contains("FlyToTheMoon"), "{saved}");
}

#[cfg(unix)]
#[test]
fn programs_get_the_chosen_files() {
    let script = r#"sh -c 'printf "%s\n" "$PWD" "$@" > "$0"' "#;
    let mut window = with_items(&[("a b", ""), ("c", ""), ("d", "")], Vec::new());
    let out = window.path("out");
    let line = format!(
        "{script} '{}' {{file}} --in={{files}} {{other}}",
        out.display()
    );
    set(
        &mut window,
        vec![
            program(&line, "List"),
            program("no-such-program {file}", ""),
            program("echo \"", "Broken"),
        ],
    );
    window.select("a b");
    window.press(Key::Insert);
    window.press(Key::Insert);
    window.click("List");
    let [left, right] = ["left", "right"].map(|side| window.path(side).display().to_string());
    let expected = format!("{left}\n{left}/d\n--in={left}/a b\n--in={left}/c\n{right}\n");
    window.wait("the program", |_| {
        std::fs::read_to_string(&out).is_ok_and(|text| text == expected)
    });

    window.click("no-such-program");
    assert!(window.text().contains("Cannot start no-such-program"));
    window.click("Broken");
    assert!(window.text().contains("A quotation mark is missing."));
}

#[test]
fn the_bar_can_be_hidden() {
    let mut window = Window::new(&[]);
    assert!(window.has("New folder  (F7)"));
    window.click("Menu");
    window.click_menu("View");
    window.click_menu("Toolbar");
    assert!(!window.has("New folder  (F7)"));
    window.picture("toolbar-hidden");

    // The menu is still there, also after a restart.
    let mut window = window.restart();
    assert!(!window.app().settings.toolbar);
    window.click("Menu");
    window.click_menu("View");
    window.click_menu("Toolbar");
    assert!(window.has("New folder  (F7)"));
}

#[test]
fn a_menu_has_what_does_not_fit() {
    let folders = (0..40).map(|n| Item::Folder {
        path: VPath::new(&format!("/{n}")),
        title: format!("folder {n}"),
        icon: String::new(),
    });
    let mut window = with_items(&[], folders.collect());
    assert!(window.has("folder 5") && !window.has("folder 39"));
    window.click("More");
    window.picture("toolbar-more");
    window.click_menu("folder 39");
    assert!(window.text().contains("Cannot open"), "{}", window.text());

    // The usual bar fits into the smallest window.
    let mut window = Window::new(&[]);
    window.resize([640.0, 400.0]);
    window.picture("toolbar-narrow");
    assert!(!window.has("More"));
    let area = |label: &str| window.place_of(label);
    let gap = area("Light or dark").left() - area("Open terminal here  (F9)").right();
    assert!(gap > 0.0, "{gap}");
    // In narrow panes the path is more important than the buttons next to it.
    assert!(!window.has("Refresh") && !window.has("Show as"));
    window.resize([1200.0, 700.0]);
    assert!(window.has("Refresh") && window.has("Show as"));
}
