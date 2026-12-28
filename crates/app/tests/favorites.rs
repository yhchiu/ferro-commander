//! Finding folders and connections quickly.

mod common;

use common::{CTRL, Window, zip};
use egui::Key;
use ferro_app::{favorites::Favorite, visits::Visit};
use ferro_vfs::LocalFs;
use std::fs;

/// The favourites as they are saved, without the way to the folders of the test.
fn saved(window: &mut Window) -> Vec<String> {
    let folder = window.path("").display().to_string();
    let folder = folder.trim_end_matches(['/', '\\']).replace('\\', "/");
    let favorites = window.app().settings.favorites.iter();
    let texts = favorites.map(|favorite| match favorite {
        Favorite::Folder(visit) => format!("{}{}", visit.server, visit.path),
        Favorite::Connection(_) => "a connection".to_owned(),
    });
    texts
        .map(|text| text.trim_start_matches('/').to_owned())
        .map(|text| text.replace(folder.trim_start_matches('/'), ""))
        .collect()
}

/// Opens a window with these folders at the left as favourites.
fn open(folders: &[&str]) -> Window {
    let mut window = Window::new(&[("a.txt", "a"), ("b.txt", "b")]);
    for folder in folders {
        let path = window.path("left").join(folder);
        fs::create_dir(&path).unwrap();
        let favorite = Favorite::Folder(Visit {
            path: LocalFs::from_native(&path),
            ..Visit::default()
        });
        window.app().settings.favorites.push(favorite);
    }
    window.press_with(CTRL, Key::R);
    window
}

/// Connects the active pane to a server of the example plugin, and saves it under a name.
fn connect(window: &mut Window, server: &str, name: &str) {
    window.press_with(CTRL, Key::N);
    if window.has("Memory") {
        window.click("Memory");
    }
    window.type_text(server);
    window.click_field("Name (optional)");
    window.type_text(name);
    window.press(Key::Enter);
    let button = format!("Disconnect {name}");
    window.wait("the connection", |w| w.has(&button));
}

#[test]
fn folders_on_servers_are_favourites_too() {
    let mut window = Window::new(&[]);
    connect(&mut window, "favourite", "My server");
    window.press(Key::F7);
    window.type_text("deep");
    window.press(Key::Enter);
    window.double_click("deep");
    window.press(Key::F7);
    window.type_text("found");
    window.press(Key::Enter);
    assert!(!window.has("Favourites"));
    window.click_first("Add to favourites");
    assert!(window.has("Favourites"), "{}", window.text());
    assert!(window.has("Remove from favourites"));
    assert_eq!(saved(&mut window), ["mem://favourite/deep"]);
    window.picture("favourite-on-server");

    // It is a way back while the server is connected.
    window.click_first("Home");
    window.click_last("deep");
    assert_eq!(window.names(0), ["found"], "{}", window.text());

    // Otherwise it connects first.
    window.click("Disconnect My server");
    assert!(!window.has("found"), "{}", window.text());
    window.click_last("deep");
    window.wait("the connection", |w| w.has("Disconnect My server"));
    window.wait("the folder", |w| w.names(0) == ["found"]);

    // The same key takes it out again.
    window.press_with(CTRL, Key::B);
    assert_eq!(saved(&mut window), [""; 0]);
}

#[test]
fn connections_are_favourites() {
    let mut window = Window::new(&[]);
    connect(&mut window, "start", "My server");
    window.press(Key::F7);
    window.type_text("first folder");
    window.press(Key::Enter);
    window.click("Disconnect My server");
    // Nobody knows its first folder while it is not connected.
    window.right_click_last("My server");
    window.click_last("Add to favourites");
    assert_eq!(saved(&mut window), ["a connection"]);
    let mut window = window.restart();
    assert_eq!(saved(&mut window), ["a connection"]);

    window.click_first("My server");
    window.wait("the connection", |w| w.has("Disconnect My server"));
    window.wait("the folder", |w| w.names(0) == ["first folder"]);
    // The button next to the path knows that this is one already.
    assert!(window.has("Remove from favourites"), "{}", window.text());
    window.click_first("Home");
    window.click_first("My server");
    assert_eq!(window.names(0), ["first folder"]);

    // It does not outlive the connection.
    window.right_click_last("My server");
    window.click("Remove");
    window.answer("Remove");
    assert_eq!(saved(&mut window), [""; 0]);
    assert!(!window.has("Favourites"), "{}", window.text());
}

#[test]
fn folders_in_archives_are_favourites_too() {
    let mut window = Window::new(&[]);
    let archive = zip(&[("inner/b.txt", b"b")]);
    fs::write(window.path("left/a.zip"), archive).unwrap();
    window.press_with(CTRL, Key::R);
    window.double_click("a.zip");
    window.double_click("inner");
    window.press_with(CTRL, Key::B);
    assert_eq!(saved(&mut window), ["/left/a.zip/inner"]);
    let mut window = window.restart_with(["right", "right"]);
    // The other one is a tab from before.
    window.click_first("inner");
    window.wait("the files", |w| w.names(0) == ["b.txt"]);
}

#[test]
fn the_mouse_puts_favourites_in_order() {
    let mut window = open(&["one", "two", "three"]);
    let place = |window: &Window, name: &str| {
        let places = window.places_of(name);
        // The sidebar comes before the panes.
        places.into_iter().next().unwrap().center()
    };
    let (one, two, three) = (
        place(&window, "one"),
        place(&window, "two"),
        place(&window, "three"),
    );
    let below = egui::vec2(0.0, 10.0);

    window.hold_at(one, two + below, 1);
    window.picture("favourites-order");
    window.drop_at(two + below);
    assert_eq!(
        saved(&mut window),
        ["/left/two", "/left/one", "/left/three"]
    );
    // It did not go there.
    assert_eq!(
        window.names(0),
        ["one", "three", "two", "a.txt", "b.txt"],
        "{}",
        window.text()
    );

    window.drag_at(three, one - below);
    assert_eq!(
        saved(&mut window),
        ["/left/three", "/left/two", "/left/one"]
    );
    // Next to itself is where it is already.
    window.drag_at(two, two + below);
    window.drag_at(two, three - below);
    // Neither does it leave the list, nor is it lost.
    window.drag_at(one, window.place_of("a.txt").center());
    assert_eq!(
        saved(&mut window),
        ["/left/three", "/left/two", "/left/one"]
    );
    window.drag_at(one, three + below);
    let order = ["/left/two", "/left/one", "/left/three"];
    assert_eq!(saved(&mut window), order);

    let mut window = window.restart();
    assert_eq!(saved(&mut window), order);
}

#[test]
fn files_are_dropped_on_favourites() {
    let mut window = open(&["one"]);
    let favorite = window.places_of("one")[0].center();
    window.drag_at(window.place_of("a.txt").center(), favorite);
    window.press(Key::Enter);
    window.wait("the copy", |w| w.path("left/one/a.txt").exists());

    connect(&mut window, "files", "My server");
    window.press_with(CTRL, Key::B);
    window.click_first("Home");
    window.click_first("one");
    window.wait("the copy", |w| w.names(0) == ["a.txt"]);
    let favorite = window.places_of("My server")[0].center();
    window.drag_at(window.place_of("a.txt").center(), favorite);
    window.press(Key::Enter);
    window.click_first("My server");
    window.wait("the copy", |w| w.names(0) == ["a.txt"]);

    // Nothing happens if it is not connected.
    window.click("Disconnect My server");
    window.click_first("one");
    window.drag_at(window.place_of("a.txt").center(), favorite);
    assert!(!window.has("Copy “a.txt”"), "{}", window.text());
    assert_eq!(window.names(0), ["a.txt"]);
}

/// Whether the list of a tab is there. It has icons in front of the names.
fn is_open(window: &Window) -> bool {
    let star = egui_phosphor::regular::STAR;
    window.text().contains(&format!("{star} "))
}

#[test]
fn a_double_click_on_a_tab_shows_the_favourites() {
    let mut window = open(&["one", "two"]);
    // In the pane that is not active
    let tab = window.places_of("right")[0].center();
    window.double_click_at(tab);
    assert!(is_open(&window), "{}", window.text());
    window.picture("favourites-of-a-tab");
    window.click_menu("two");
    window.press_with(CTRL, Key::H);
    assert!(!is_open(&window), "{}", window.text());
    let shown = |window: &mut Window, side: usize| {
        let tab = window.app().panes[side].tab();
        tab.location.path.name().unwrap_or("/").to_owned()
    };
    assert_eq!(shown(&mut window, 0), "left");
    assert_eq!(shown(&mut window, 1), "two");
    assert_eq!(window.app().panes[1].tabs.len(), 1);

    // A click somewhere else closes it, and does nothing more.
    window.double_click_at(tab);
    assert!(is_open(&window));
    window.click_at(window.place_of("a.txt").center());
    assert!(!is_open(&window), "{}", window.text());

    // It also changes the list.
    window.double_click_at(tab);
    window.click_menu("Remove from favourites");
    assert_eq!(saved(&mut window), ["/left/one"]);
    window.double_click_at(tab);
    window.click_menu("Add to favourites");
    assert_eq!(saved(&mut window), ["/left/one", "/left/two"]);

    // A locked tab stays where it is.
    window.app().panes[1].tab_mut().is_locked = true;
    window.double_click_at(tab);
    window.click_menu("one");
    assert_eq!(window.app().panes[1].tabs.len(), 2);
    assert_eq!(shown(&mut window, 1), "one");
}

#[test]
fn the_list_of_a_tab_connects_as_well() {
    let mut window = Window::new(&[]);
    let tab = window.places_of("right")[0].center();
    window.double_click_at(tab);
    assert!(window.has("No favourites yet"), "{}", window.text());
    window.press(Key::Escape);
    assert!(!window.has("No favourites yet"), "{}", window.text());

    window.click_at(window.places_of("left")[0].center());
    connect(&mut window, "list", "My server");
    window.press(Key::F7);
    window.type_text("there");
    window.press(Key::Enter);
    window.press_with(CTRL, Key::B);
    window.click("Disconnect My server");
    window.double_click_at(tab);
    window.click_menu("My server");
    window.wait("the connection", |w| w.has("Disconnect My server"));
    window.wait("the folder", |w| w.names(1) == ["there"]);
}
