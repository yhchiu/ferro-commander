//! The bar above the panes: what is in it and what its buttons do.

mod common;

use common::{ALT, CTRL, Way, Window};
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

/// The shown items from left to right.
fn order(window: &Window) -> Vec<String> {
    let names = ["one", "two", "three", "four"];
    let mut places: Vec<_> = names
        .iter()
        .filter_map(|name| Some((window.places_of(name).into_iter().next()?.left(), *name)))
        .collect();
    places.sort_by(|a, b| a.0.total_cmp(&b.0));
    places
        .into_iter()
        .map(|(_, name)| name.to_owned())
        .collect()
}

#[test]
fn buttons_are_dragged_to_other_places() {
    let named = |name: &str| Item::Folder {
        path: format!("/{name}"),
        title: name.into(),
        icon: String::new(),
    };
    let unknown = Item::Command {
        name: "FlyToTheMoon".into(),
        icon: String::new(),
    };
    let items = vec![
        named("one"),
        unknown,
        named("two"),
        Item::Separator,
        named("three"),
        Item::Space,
        named("four"),
    ];
    let mut window = with_items(&[], items);
    let place = |window: &Window, name: &str| window.places_of(name)[0].center();
    let side = |x: f32| egui::vec2(x, 0.0);

    let (one, two) = (place(&window, "one"), place(&window, "two"));
    window.hold_at(one, two + side(10.0), 1);
    window.picture("toolbar-moving");
    window.drop_at(two + side(10.0));
    assert_eq!(order(&window), ["two", "one", "three", "four"]);
    assert_eq!(bar(&mut window), "FlyToTheMoon two one | three _ four");
    // It is no click.
    assert_eq!(window.names(0), [""; 0]);
    assert!(!window.text().contains("Cannot open"), "{}", window.text());

    // Both ends of the space
    let (three, four) = (place(&window, "three"), place(&window, "four"));
    let two = place(&window, "two");
    window.drag_at(two, four - side(60.0));
    assert_eq!(bar(&mut window), "FlyToTheMoon one | three _ two four");
    let one = place(&window, "one");
    window.drag_at(one, three + side(40.0));
    assert_eq!(bar(&mut window), "FlyToTheMoon | three one _ two four");
    // The very end, also far away from the last button
    let one = place(&window, "one");
    window.drag_at(one, four + side(14.0));
    assert_eq!(bar(&mut window), "FlyToTheMoon | three _ two four one");

    // Next to itself is where it is already, with or without a line.
    let two = place(&window, "two");
    window.drag_at(two, two + side(12.0));
    window.drag_at(two, two - side(100.0));
    // Outside of the bar
    let below = two + egui::vec2(0.0, 200.0);
    window.drag_at(two, below);
    // The other button of the mouse
    window.right_drag_at(two, place(&window, "three"));
    window.press(Key::Escape);
    // Esc while it is moving
    let three = place(&window, "three");
    window.hold_at(two, three - side(12.0), 0);
    window.press(Key::Escape);
    window.drop_at(three - side(12.0));
    assert_eq!(bar(&mut window), "FlyToTheMoon | three _ two four one");
    assert!(!window.text().contains("Cannot open"), "{}", window.text());

    // Lines are moved as well.
    let left = place(&window, "three") - side(25.0);
    window.drag_at(left, place(&window, "four") + side(10.0));
    assert_eq!(bar(&mut window), "FlyToTheMoon three _ two four | one");

    let mut window = window.restart();
    assert_eq!(bar(&mut window), "FlyToTheMoon three _ two four | one");
    // A click stays a click if the hand moves a little.
    let three = place(&window, "three");
    window.pace = Some(0.05);
    window.drag_at(three, three + side(4.0));
    assert!(window.text().contains("Cannot open"), "{}", window.text());
    assert_eq!(bar(&mut window), "FlyToTheMoon three _ two four | one");
}

#[test]
fn the_usual_bar_can_be_put_in_order() {
    let mut window = Window::new(&[]);
    let place = |window: &Window, name: &str| window.place_of(name).center();
    let (first, second) = ("New folder  (F7)", "New file  (Shift+F4)");
    let right = egui::vec2(10.0, 0.0);
    let (from, to) = (place(&window, first), place(&window, second));
    window.drag_at(from, to + right);
    assert!(window.place_of(first).left() > window.place_of(second).left());
    assert!(window.app().settings.toolbar_items.is_some());
    // Back to the usual one, which newer versions can change
    let (from, to) = (place(&window, second), place(&window, first));
    window.drag_at(from, to + right);
    assert!(window.app().settings.toolbar_items.is_none());

    // The button for more leads to the others. In front of it is in front of them.
    let folders = (0..40).map(|n| Item::Folder {
        path: format!("/{n}"),
        title: format!("folder {n}"),
        icon: String::new(),
    });
    set(&mut window, folders.collect());
    let more = place(&window, "More");
    window.drag_at(place(&window, "folder 0"), more);
    let items = window.app().settings.toolbar_items().to_vec();
    let at = items.iter().position(|item| item.title() == "folder 0");
    let next = items[at.unwrap() + 1].title();
    assert!(!window.has(&next), "{next}");
    let gap = window.place_of("More").left() - window.place_of("folder 0").right();
    assert!((0.0..4.0).contains(&gap), "{gap}");
}

/// Makes a program that leaves a file with this name next to itself.
fn make_program(window: &Window, name: &str, trace: &str) -> String {
    let (name, text) = match cfg!(windows) {
        true => (
            format!("{name}.cmd"),
            format!("@echo x> \"%~dp0{trace}\"\r\n"),
        ),
        false => (
            name.to_owned(),
            format!("#!/bin/sh\necho x > \"$(dirname \"$0\")/{trace}\"\n"),
        ),
    };
    let file = window.path("left").join(&name);
    std::fs::write(&file, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    name
}

#[test]
fn folders_and_programs_become_buttons() {
    let files = [("work/deep/b", "b"), ("notes.txt", "a"), ("other/c", "c")];
    let mut window = with_items(&files, vec![Item::command(Command::Copy), Item::Space]);
    let program = make_program(&window, "my tool", "started");
    window.press_with(CTRL, Key::R);
    let copy = "Copy  (F5)";
    let bar_at = |window: &Window, x: f32| window.places_of(copy)[0].center() + egui::vec2(x, 0.0);

    // A line shows where a folder goes.
    let work = window.place_of("work").center();
    let left = bar_at(&window, -14.0);
    window.hold_at(work, left, 1);
    window.picture("toolbar-new-folder");
    window.drop_at(left);
    window.wait("the button", |w| w.app().is_idle());
    assert_eq!(bar(&mut window), "work Copy _");
    // The first one is the button.
    let button = |window: &Window, name: &str| {
        let mut places = window.places_of(name);
        places.sort_by(|a, b| a.top().total_cmp(&b.top()));
        places[0].center()
    };
    window.click_at(button(&window, "work"));
    assert_eq!(window.names(0), ["deep"]);
    window.press(Key::Backspace);

    // A document cannot be a button.
    let right = bar_at(&window, 60.0);
    window.hold_at(window.place_of("notes.txt").center(), right, 1);
    assert_eq!(window.mouse(), egui::CursorIcon::NoDrop);
    window.picture("toolbar-no-document");
    window.drop_at(right);
    assert_eq!(bar(&mut window), "work Copy _");
    assert!(!window.text().contains("Cannot"), "{}", window.text());

    // Several items in their order, without the document between them
    for name in ["other", "work", &program, "notes.txt"] {
        window.select(name);
        window.press(Key::Insert);
    }
    let from = window.place_of("other").center();
    window.hold_at(from, right, 1);
    assert_eq!(window.mouse(), egui::CursorIcon::Copy);
    window.drop_at(right);
    window.wait("the buttons", |w| w.app().is_idle());
    // The one that was there has moved.
    assert_eq!(bar(&mut window), format!("Copy other work {program} _"));
    window.picture("toolbar-new-buttons");

    let mut window = window.restart();
    window.click_at(button(&window, &program));
    window.wait("the program", |w| w.path("left/started").exists());
}

#[test]
fn other_programs_drop_new_buttons() {
    let mut window = with_items(&[], vec![Item::command(Command::Copy), Item::Space]);
    std::fs::create_dir_all(window.path("others/work")).unwrap();
    std::fs::write(window.path("others/notes.txt"), "a").unwrap();
    let copy = window.places_of("Copy  (F5)")[0].center();
    let (before, after) = (copy - egui::vec2(14.0, 0.0), copy + egui::vec2(60.0, 0.0));
    for (way, at, expected) in [
        (Way::Library, before, "work Copy _"),
        (Way::System, after, "Copy work _"),
    ] {
        window.drag_from_outside(way, &["others/work"], at);
        assert_eq!(window.mouse(), egui::CursorIcon::Copy);
        window.picture(&format!("toolbar-from-outside-{way:?}"));
        window.drop_from_outside_at(way, &["others/work"], at);
        window.wait("the button", |w| w.app().is_idle());
        assert_eq!(bar(&mut window), expected);
    }
    // What it is becomes known when it is dropped.
    window.drop_from_outside_at(Way::System, &["others/notes.txt"], after);
    window.wait("the answer", |w| w.text().contains("“notes.txt”"));
    assert_eq!(bar(&mut window), "Copy work _");
}

#[test]
fn other_computers_and_archives_have_no_buttons() {
    let mut window = with_items(&[], vec![Item::command(Command::Copy)]);
    let archive = common::zip(&[("inner/b.txt", b"b")]);
    std::fs::write(window.path("left/a.zip"), archive).unwrap();
    window.press_with(CTRL, Key::R);
    window.double_click("a.zip");
    let to = window.places_of("Copy  (F5)")[0].center();
    window.hold_at(window.place_of("inner").center(), to, 1);
    assert_eq!(window.mouse(), egui::CursorIcon::NoDrop);
    window.drop_at(to);
    assert_eq!(bar(&mut window), "Copy");
}

#[test]
fn files_that_only_look_like_programs_are_no_buttons() {
    if cfg!(windows) {
        // Names say it all there.
        return;
    }
    let mut window = with_items(&[("a", "text")], vec![Item::command(Command::Copy)]);
    let program = make_program(&window, "picture.png", "started");
    std::fs::write(window.path("left").join(&program), "\x7fPNG").unwrap();
    window.press_with(CTRL, Key::R);
    let to = window.places_of("Copy  (F5)")[0].center();
    window.drag_at(window.place_of("picture.png").center(), to);
    let title = "Cannot put “picture.png” in the toolbar";
    window.wait("the notice", |w| w.has(title));
    window.picture("toolbar-no-program");
    assert_eq!(bar(&mut window), "Copy");
}

/// A program with an icon that the user has chosen, or with its own one.
fn program_with(line: &str, chosen: &str) -> Item {
    Item::Program {
        line: line.to_owned(),
        title: line.rsplit(['/', '\\']).next().unwrap().to_owned(),
        icon: chosen.to_owned(),
    }
}

#[test]
fn programs_have_their_own_icon() {
    let mut window = with_items(&[("paint", "1"), ("other", "1")], Vec::new());
    let path = |name: &str| window.path("left").join(name).display().to_string();
    let (paint, other, gone) = (path("paint"), path("other"), path("gone"));
    let gate = window.icons.gate.clone();
    let held = gate.lock().unwrap();
    let items = vec![
        program_with(&paint, ""),
        program_with(&other, "star"),
        program_with(&gone, ""),
        Item::Space,
    ];
    window.app().settings.toolbar_items = Some(items);
    window.pass(0.5);
    let button = |window: &Window| {
        let top = |place: &egui::Rect| place.top() < 40.0;
        window.places_of("paint").into_iter().find(top).unwrap()
    };
    // Until it is there, it is that of this program, and nothing moves.
    let place = button(&window);
    assert_eq!(window.icon_in("paint 1", place), None);
    window.picture("program-icon-before");
    drop(held);
    window.wait("the icon", |w| w.icon_in("paint 1", place).is_some());
    window.settle();
    assert_eq!(button(&window), place);
    let icon = window.icon_in("paint 1", place).unwrap();
    assert_eq!(icon.size(), egui::Vec2::splat(18.0));
    assert!((icon.center() - place.center()).length() <= 1.0, "{icon}");
    window.picture("program-icon");
    // Nobody needs that of the second one, and lists show their usual icons.
    let screen = window.screen();
    assert_eq!(window.icon_in("other 1", screen), None);
    let asked = window.icons.asked.clone();
    let mut programs = asked.lock().unwrap().programs.clone();
    programs.sort();
    assert_eq!(programs, [gone, paint.clone()]);
    assert!(asked.lock().unwrap().types.is_empty());

    // Another version takes its place. The old one stays until then.
    std::fs::write(&paint, "2").unwrap();
    let held = gate.lock().unwrap();
    window.app().run(Command::Refresh);
    window.pass(0.5);
    assert!(window.icon_in("paint 1", place).is_some());
    drop(held);
    window.wait("the new one", |w| w.icon_in("paint 2", place).is_some());
}

#[test]
fn icons_of_programs_are_in_menus_and_settings() {
    let mut window = editor(&[]);
    let paint = window.path("left/paint").display().to_string();
    std::fs::write(&paint, "1").unwrap();
    let has_icon = |w: &mut Window, place: egui::Rect| w.icon_in("paint 1", place).is_some();
    // The bar behind the settings is dark. The one at the right is in their list.
    set(&mut window, vec![program_with(&paint, "")]);
    let row = window.places_of("paint").pop().unwrap();
    window.wait("the icon", |w| has_icon(w, row));
    // It is also the first one to choose.
    window.click_at(row.center());
    window.click("Choose an icon");
    let usual = window.places_with(" Usual icon")[0];
    assert!(has_icon(&mut window, usual));
    window.picture("program-icon-settings");
    window.click("star");
    assert!(!has_icon(&mut window, row));
    window.click_menu("Choose an icon");
    let usual = window.places_with(" Usual icon")[0];
    assert!(has_icon(&mut window, usual));
    window.click_menu("Usual icon");
    assert!(has_icon(&mut window, row));
    window.press(Key::Escape);

    // The buttons that have no room are in a menu.
    let mut items = vec![Item::command(Command::Copy); 40];
    items.push(program_with(&paint, ""));
    set(&mut window, items);
    window.click("More");
    let entry = window.places_with(" paint")[0];
    window.wait("the icon", |w| has_icon(w, entry));
    window.picture("program-icon-more");
}
