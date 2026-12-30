//! The bar above the panes: what is in it and what its buttons do.

mod common;

use common::{ALT, CTRL, Window};
use egui::Key;
use ferro_app::{
    keys::Command,
    settings::{Settings, View},
    toolbar::Item,
};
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
        path: path.display().to_string(),
        title: title.into(),
        icon: "star".into(),
    }
}

#[cfg(unix)]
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
        path: format!("/{n}"),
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

#[test]
fn every_button_has_one_hint() {
    let long = format!(
        "/{}the last folder",
        "a folder with a long name/".repeat(20)
    );
    let folder = |path: &str, title: &str| Item::Folder {
        path: path.into(),
        title: title.into(),
        icon: String::new(),
    };
    let program = |line: &str, title: &str| Item::Program {
        line: line.into(),
        title: title.into(),
        icon: String::new(),
    };
    let buttons = [
        (Item::command(Command::Search), "Search files  (Alt+F7)"),
        (Item::command(Command::About), "About"),
        (folder("/data/reports", ""), "reports (/data/reports)"),
        (folder("/data/reports", "Work"), "Work (/data/reports)"),
        // The name is the path.
        (folder("/", ""), "/"),
        (program("notes --new", "Notes"), "Notes (notes --new)"),
        (program("/opt/notes -a", ""), "notes (/opt/notes -a)"),
        (folder(&long, "Far away"), ""),
    ];
    let names = buttons.iter().map(|(item, hint)| match item {
        Item::Command { .. } => (*hint).to_owned(),
        item => item.title(),
    });
    let names: Vec<_> = names.collect();
    let mut items = vec![Item::Space];
    items.extend(buttons.iter().map(|(item, _)| item.clone()));
    let mut window = with_items(&[], items);
    for size in [[1180.0, 760.0], [640.0, 400.0]] {
        window.resize(size);
        for (name, (_, expected)) in names.iter().zip(&buttons) {
            let button = window.place_of(name);
            let hints = window.hints(button.center());
            assert_eq!(hints.len(), 1, "{name}: {hints:?}");
            let (hint, place) = &hints[0];
            assert!(window.screen().contains_rect(*place), "{hint}: {place}");
            assert!(place.height() < 20.0, "one line: {hint}: {place}");
            if expected.is_empty() {
                let is_cut = hint.starts_with("Far away (/a folder") && hint.contains('…');
                assert!(is_cut && hint.ends_with("/the last folder)"), "{hint}");
                window.picture(&format!("hint-long-{}", size[0]));
            } else {
                assert_eq!(hint, expected);
            }
        }
    }
    window.hints(window.place_of("Work").center());
    window.picture("hint-folder");
}

/// The bar as names: commands, `|` for a separator and `_` for a space.
fn bar(window: &mut Window) -> String {
    let name = |item: &Item| match item {
        Item::Separator => "|".to_owned(),
        Item::Space => "_".to_owned(),
        Item::Command { name, .. } => name.clone(),
        other => other.title(),
    };
    let items = window.app().settings.toolbar_items().iter().map(name);
    items.collect::<Vec<_>>().join(" ")
}

const USUAL: &str = "Sidebar | NewFolder NewFile Swap SameFolder Search MultiRename Connect \
                     Terminal _ Hidden Theme Settings";

/// Opens the page that changes the bar, with a few commands in it.
fn editor(items: &[Command]) -> Window {
    let items = items.iter().copied().map(Item::command).collect();
    let mut window = with_items(&[("a.txt", "")], items);
    window.press_with(CTRL, Key::Comma);
    window.click("Toolbar");
    window
}

#[test]
fn buttons_are_added_and_changed() {
    let mut window = Window::new(&[("a.txt", "")]);
    window.right_click_last("Open terminal here  (F9)");
    window.click_menu("Change the toolbar");
    window.picture("toolbar-editor");
    assert_eq!(bar(&mut window), USUAL);
    assert!(!window.has("Restore the usual buttons"));

    // New buttons come behind the chosen one.
    window.click("Search files");
    window.click_menu("Add");
    window.picture("toolbar-add");
    window.click_menu("Files");
    window.click_menu("Copy");
    let with_copy = USUAL.replace("Search", "Search Copy");
    assert_eq!(bar(&mut window), with_copy);
    window.click_menu("Add");
    window.click_menu("Separator");
    let with_line = USUAL.replace("Search", "Search Copy |");
    assert_eq!(bar(&mut window), with_line);

    // The folder of the active pane, with another title and icon
    window.click_menu("Add");
    window.click_menu("Folder");
    assert_eq!(bar(&mut window), with_line.replace("| M", "| left M"));
    window.click_field("Title, or empty for the usual one");
    window.type_text("Work");
    window.click_menu("Choose an icon");
    window.picture("toolbar-icons");
    window.click("star");
    window.picture("toolbar-folder");
    let folder = window.path("left").display().to_string();
    let added = Item::Folder {
        path: folder,
        title: "Work".into(),
        icon: "star".into(),
    };
    assert_eq!(window.app().settings.toolbar_items()[9], added);

    // A program, whose field has the keyboard
    window.click_menu("Add");
    window.click_menu("Program");
    window.type_text("gimp \"{file}");
    window.picture("toolbar-program");
    assert!(window.text().contains("A quotation mark is missing."));
    window.type_text("\"");
    assert!(!window.text().contains("A quotation mark is missing."));
    assert_eq!(bar(&mut window), with_line.replace("| M", "| Work gimp M"));
    window.answer("Close");
    let mut window = window.restart();
    assert!(window.has("Work") && window.has("gimp"));

    // The usual bar comes back, and so does this one after a mistake.
    let own = bar(&mut window);
    window.press_with(CTRL, Key::Comma);
    window.click("Toolbar");
    window.click("Restore the usual buttons");
    assert_eq!(bar(&mut window), USUAL);
    assert_eq!(window.app().settings.toolbar_items, None);
    window.click("Undo restoring");
    assert_eq!(bar(&mut window), own);
    window.click("Restore the usual buttons");
    window.answer("Close");
    let saved = window.restart().read("config/settings.json");
    assert!(!saved.contains("gimp"), "{saved}");
}

#[test]
fn buttons_are_sorted_and_removed() {
    use Command::{Copy, Delete, Move, Rename};
    let mut window = editor(&[Copy, Move, Rename, Delete]);
    // The commands are also buttons at the bottom of the window.
    window.app().settings.function_keys = false;
    window.settle();
    window.drag("Delete permanently", "Move");
    window.picture("toolbar-sorted");
    assert_eq!(bar(&mut window), "Copy Delete Move Rename");
    window.drag("Copy", "Rename");
    assert_eq!(bar(&mut window), "Delete Move Copy Rename");
    // A click is no movement.
    window.click("Move");
    assert_eq!(bar(&mut window), "Delete Move Copy Rename");
    window.click("Move up");
    assert_eq!(bar(&mut window), "Move Delete Copy Rename");
    window.click("Move up");
    assert_eq!(bar(&mut window), "Move Delete Copy Rename");
    window.click("Move down");
    window.click("Move down");
    window.click("Move down");
    window.click("Move down");
    assert_eq!(bar(&mut window), "Delete Copy Rename Move");

    // The same with the keyboard
    assert_eq!(window.focused().as_deref(), Some("Move"));
    window.press(Key::ArrowUp);
    window.press_with(ALT, Key::ArrowUp);
    assert_eq!(bar(&mut window), "Delete Rename Copy Move");
    window.press(Key::ArrowDown);
    window.press(Key::Delete);
    assert_eq!(bar(&mut window), "Delete Rename Move");
    window.press(Key::Delete);
    window.press(Key::Delete);
    window.press(Key::Delete);
    window.press(Key::Delete);
    assert_eq!(bar(&mut window), "");
    // An empty bar is one too.
    let mut window = window.restart();
    assert_eq!(window.app().settings.toolbar_items, Some(Vec::new()));
}

#[test]
fn a_long_bar_scrolls_while_sorting() {
    use Command::{Copy, Delete};
    let mut items = vec![Copy];
    items.extend([Command::Search; 30]);
    items.push(Delete);
    let mut window = editor(&items);
    window.app().settings.function_keys = false;
    window.settle();
    let is_visible = |window: &Window| {
        window.place_of("Delete permanently").bottom() < window.place_of("Close").top()
    };
    assert!(!is_visible(&window));
    // Held at the lower edge until the end of the list is there
    let end = window.place_of("Close").center_top() - egui::vec2(200.0, 24.0);
    window.hold("Copy", end, 120);
    window.picture("toolbar-long");
    assert!(is_visible(&window));
    let below = window.place_of("Delete permanently").center_bottom();
    window.drop_at(below);
    let bar = bar(&mut window);
    assert!(
        bar.starts_with("Search") && bar.ends_with("Delete Copy"),
        "{bar}"
    );
}
