//! Finding the way around, with keyboard and mouse.

mod common;

use common::{ALT, CTRL, CTRL_SHIFT, FakeDrives, SHIFT, Window};
use egui::Key;

const FILES: &[(&str, &str)] = &[
    ("music/song.mp3", "la"),
    ("photos/2024/a.jpg", "jpg"),
    ("photos/b.jpg", "jpg"),
    ("notes 2.txt", "two"),
    ("notes 10.txt", "ten ten"),
    (".hidden", "shh"),
];

#[test]
fn folders_are_opened_with_the_keyboard() {
    let mut window = Window::new(FILES);
    assert_eq!(
        window.names(0),
        ["music", "photos", "notes 2.txt", "notes 10.txt"]
    );
    window.press(Key::ArrowDown);
    window.press(Key::ArrowDown);
    assert_eq!(window.cursor(), "photos");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["2024", "b.jpg"]);
    window.press(Key::Backspace);
    assert_eq!(window.cursor(), "photos", "going up selects the old folder");
    window.press_with(ALT, Key::ArrowLeft);
    assert_eq!(window.names(0), ["2024", "b.jpg"]);
    window.press_with(ALT, Key::ArrowRight);
    assert_eq!(window.names(0).len(), 4);
    window.press(Key::End);
    assert_eq!(window.cursor(), "notes 10.txt");
    window.press(Key::Home);
    assert_eq!(window.cursor(), "..");
    window.picture("navigation");
}

#[test]
fn folders_are_opened_with_the_mouse() {
    let mut window = Window::new(FILES);
    // The whole path has to be in sight.
    window.resize([1400.0, 800.0]);
    window.click("photos");
    assert_eq!(window.cursor(), "photos");
    window.double_click("photos");
    assert_eq!(window.names(0), ["2024", "b.jpg"]);
    let name = window.folder.path().file_name().unwrap().to_str().unwrap();
    let name = name.to_owned();
    // The first one with this name is in the left pane.
    window.click_first(&name);
    assert_eq!(window.names(0), ["config", "left", "right"]);
}

#[test]
fn panes_and_tabs_are_independent() {
    let mut window = Window::new(FILES);
    window.press(Key::Tab);
    assert_eq!(window.app().active, 1);
    window.press_with(CTRL, Key::T);
    window.press(Key::Backspace);
    assert_eq!(window.names(1), ["config", "left", "right"]);
    window.press_with(CTRL, Key::Tab);
    assert_eq!(window.names(1), [""; 0]);
    window.press_with(CTRL, Key::W);
    assert_eq!(window.app().panes[1].tabs.len(), 1);
    window.press_with(CTRL, Key::W);
    assert_eq!(window.app().panes[1].tabs.len(), 1, "one always stays");

    window.press_with(ALT, Key::Z);
    assert_eq!(window.names(0), window.names(1));
    window.press_with(CTRL, Key::U);
    assert_eq!(window.app().active, 1);
}

#[test]
fn typing_filters() {
    let mut window = Window::new(FILES);
    window.type_text("n");
    window.type_text("o");
    assert_eq!(window.names(0), ["notes 2.txt", "notes 10.txt"]);
    assert_eq!(window.cursor(), "notes 2.txt");
    window.press(Key::ArrowDown);
    assert_eq!(window.cursor(), "notes 10.txt");
    window.press(Key::Backspace);
    assert_eq!(window.names(0).len(), 2, "n");
    window.press(Key::Escape);
    assert_eq!(window.names(0).len(), 4);
    assert_eq!(window.cursor(), "notes 10.txt");
    // Now keys mean commands again.
    window.press_with(CTRL, Key::H);
    assert_eq!(window.names(0).len(), 5);
}

#[test]
fn marks_are_set_by_pattern() {
    let mut window = Window::new(FILES);
    window.type_text("+");
    window.type_text("*.txt");
    window.press(Key::Enter);
    assert_eq!(window.app().panes[0].tab().marked_count(), 2);
    assert!(window.has("Left pane"));
    window.type_text("*");
    assert_eq!(window.app().panes[0].tab().marked_count(), 2);
    window.press_with(CTRL, Key::A);
    assert_eq!(window.app().panes[0].tab().marked_count(), 4);
    window.press(Key::Escape);
    window.press(Key::Home);
    window.press_with(SHIFT, Key::ArrowDown);
    window.press_with(SHIFT, Key::ArrowDown);
    window.press(Key::Insert);
    let app = window.app();
    assert_eq!(app.panes[0].tab().marked_count(), 2, "music and photos");
}

#[test]
fn files_are_marked_with_keys_and_menus() {
    let mut window = Window::new(&[("folder/", ""), ("a.txt", "12"), ("b.txt", "345")]);
    let mut marked = |act: fn(&mut Window)| {
        act(&mut window);
        let chosen = window.app().panes[0].tab().chosen();
        let names: Vec<_> = chosen.into_iter().map(|item| item.name.clone()).collect();
        names.join(" ")
    };
    let keys = |window: &mut Window| window.press_with(CTRL_SHIFT, Key::A);
    assert_eq!(marked(keys), "a.txt b.txt");
    let invert = |window: &mut Window| {
        window.press_with(CTRL, Key::A);
        window.press_with(CTRL_SHIFT, Key::I);
    };
    assert_eq!(marked(invert), "folder");
    let menu = |window: &mut Window| window.choose("Marks", "Invert marks of files");
    assert_eq!(marked(menu), "folder a.txt b.txt");
    let empty_space = |window: &mut Window| {
        let list = window.place_of("Left pane");
        window.right_click_at(list.right_bottom() - egui::vec2(20.0, 20.0));
        window.click_menu("Mark all files");
    };
    assert_eq!(marked(empty_space), "a.txt b.txt");
}

#[test]
fn files_with_the_same_extension_are_marked() {
    let mut window = Window::new(&[("a.txt", ""), ("b.jpg", ""), ("c.TXT", "")]);
    let marked = |window: &mut Window| window.app().panes[0].tab().marked_count();
    window.select("a.txt");
    window.press_with(ALT, Key::Plus);
    assert_eq!(marked(&mut window), 2);
    window.choose("Mark", "Unmark same extension");
    assert_eq!(marked(&mut window), 0);

    // An operation takes the marks away. They come back for the next one.
    window.press_with(ALT, Key::Plus);
    window.press(Key::F5);
    window.press(Key::Enter);
    window.wait("copies", |window| window.names(1).len() == 2);
    assert_eq!(marked(&mut window), 0);
    window.type_text("/");
    assert_eq!(marked(&mut window), 2);
}

#[test]
fn places_are_visited_again() {
    let mut window = Window::new(FILES);
    window.double_click("photos");
    window.double_click("2024");
    window.press_with(ALT, Key::ArrowUp);
    window.press_with(ALT, Key::ArrowUp);
    window.select("notes 2.txt");
    window.press(Key::F3);
    window.press(Key::Escape);
    window.press_with(ALT, Key::ArrowDown);
    window.picture("history");
    // The last one comes first: the file.
    window.press(Key::ArrowDown);
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["2024", "b.jpg"]);
    window.press_with(ALT, Key::ArrowDown);
    window.type_text("NOTES left");
    window.press(Key::Enter);
    assert_eq!(window.cursor(), "notes 2.txt");

    // Also next time.
    let mut window = window.restart();
    window.choose("Go", "History");
    window.type_text("2024");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["a.jpg"]);
    // Unless the user does not want it.
    window.press_with(ALT, Key::ArrowDown);
    window.click("Keep the history when the program ends");
    window.press(Key::Escape);
    assert!(!window.read("config/history.json").contains("photos"));
    window.press_with(ALT, Key::ArrowDown);
    assert!(window.has("notes 2.txt"));
    window.click("Clear history");
    window.press_with(ALT, Key::ArrowDown);
    assert!(window.has("Clear history") && !window.has("notes 2.txt"));
}

#[test]
fn a_path_can_be_typed() {
    let mut window = Window::new(FILES);
    window.press_with(CTRL, Key::L);
    let target = window.path("left").join("photos");
    window.type_text(target.to_str().unwrap());
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["2024", "b.jpg"]);
    window.press_with(CTRL, Key::L);
    window.type_text("nowhere");
    window.press(Key::Enter);
    assert!(
        window.has("The file or folder does not exist."),
        "{}",
        window.text()
    );
    assert_eq!(window.names(0), ["2024", "b.jpg"]);
}

#[test]
fn columns_sort() {
    let mut window = Window::new(FILES);
    window.click_first("Size");
    assert_eq!(
        window.names(0),
        ["music", "photos", "notes 2.txt", "notes 10.txt"]
    );
    window.click_first("Size");
    assert_eq!(
        window.names(0),
        ["photos", "music", "notes 10.txt", "notes 2.txt"]
    );
}

#[test]
fn changes_from_outside_appear() {
    let mut window = Window::new(FILES);
    std::fs::write(window.path("left/new.txt"), "").unwrap();
    window.wait("the new file", |w| w.names(0).contains(&"new.txt".into()));
    // Windows tells about this too, but Wine does not.
    if cfg!(not(windows)) {
        std::fs::remove_dir_all(window.path("left")).unwrap();
        window.wait("the folder above", |w| w.names(0) == ["config", "right"]);
    }
}

#[test]
fn drives_are_opened_and_ejected() {
    let mut window = Window::new(FILES);
    let stick = window.path("left/photos");
    window.drives.add("STICK", &stick, true);
    let closed = window.path("left/music");
    window.drives.add("CARD", &closed, false);
    // Where the pretended mount will put it.
    window.drives.0.lock().unwrap()[1].file_system = closed.to_str().unwrap().into();
    window.app().drives.refresh();
    window.wait("the drives", |w| w.has("STICK") && w.has("CARD"));
    window.picture("drives");

    window.click("STICK");
    assert_eq!(window.names(0), ["2024", "b.jpg"]);
    window.click("Eject STICK");
    window.wait("the drive to go", |w| !w.has("STICK"));
    assert!(window.has("STICK can be removed now"));
    assert_ne!(
        window.names(0),
        ["2024", "b.jpg"],
        "it is not looked at anymore"
    );

    window.click("CARD");
    window.wait("the card", |w| w.names(0) == ["song.mp3"]);
    window.wait("the button", |w| w.has("Unmount CARD"));
    window.click("Unmount CARD");
    window.wait("the card to close", |w| w.names(0) != ["song.mp3"]);
}

#[test]
fn a_password_opens_protected_drives() {
    let mut window = Window::new(FILES);
    let vault = window.path("left/music");
    window.drives.add_locked("VAULT", &vault);
    window.app().drives.refresh();
    window.wait("the drive", |w| w.has("VAULT"));

    window.click("VAULT");
    assert!(window.has("Unlock VAULT"));
    assert!(!window.is_enabled("Unlock"));
    window.type_text("wrong");
    window.harness_press(Key::Enter);
    window.wait("another try", |w| w.has("The password is wrong."));
    window.picture("unlock");
    window.type_text(FakeDrives::PASSWORD);
    window.press(Key::Enter);
    window.wait("the files", |w| w.names(0) == ["song.mp3"]);

    window.wait("the button", |w| w.has("Lock VAULT"));
    window.picture("unlocked");
    window.click("Lock VAULT");
    window.wait("the drive to close", |w| w.names(0) != ["song.mp3"]);
    window.wait("the button to go", |w| !w.has("Lock VAULT"));
    window.click("VAULT");
    assert!(window.has("Unlock VAULT"));
}

#[test]
fn everything_is_remembered() {
    let mut window = Window::new(FILES);
    window.press(Key::Tab);
    window.press_with(CTRL, Key::H);
    window.press_with(CTRL, Key::B);
    let mut window = window.restart();
    let app = window.app();
    assert_eq!(app.active, 1);
    assert!(app.settings.show_hidden);
    assert_eq!(app.settings.favorites.len(), 1);
    assert!(window.has("Favourites"), "{}", window.text());
}
