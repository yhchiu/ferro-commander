//! Finding folders and connections quickly.

mod common;

use common::{CTRL, Window, zip};
use egui::Key;
use ferro_app::favorites::Favorite;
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
