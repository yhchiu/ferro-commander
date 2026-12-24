//! Changing folders in both panes at once.

mod common;

use common::{CTRL, Window};
use egui::Key;

/// Where both panes are, below the folder of the test.
fn places(window: &mut Window) -> [String; 2] {
    let top = window.path("");
    let top = top.to_str().unwrap().replace('\\', "/");
    let top = top.trim_end_matches('/').to_owned();
    [0, 1].map(|side| {
        let path = window.app().panes[side].tab().location.path.to_string();
        let place = path.find(&top).map(|at| &path[at + top.len()..]);
        place.unwrap_or(&path).to_owned()
    })
}

fn open() -> Window {
    let mut window = Window::new(&[
        ("a/deep/1.txt", "1"),
        ("a/only/2.txt", "2"),
        ("b/3.txt", "3"),
        ("other/x", ""),
    ]);
    for folder in ["right/a/deep", "right/b"] {
        std::fs::create_dir_all(window.path(folder)).unwrap();
    }
    window.press_with(CTRL, Key::R);
    window
}

#[test]
fn the_other_pane_follows_until_a_folder_is_missing() {
    let mut window = open();
    window.select("a");
    window.press(Key::Enter);
    assert_eq!(places(&mut window), ["/left/a", "/right"]);
    window.press(Key::Backspace);

    window.choose("Go", "Change folders together");
    window.select("a");
    window.press(Key::Enter);
    window.settle();
    assert_eq!(places(&mut window), ["/left/a", "/right/a"]);
    window.picture("together");
    window.select("deep");
    window.press(Key::Enter);
    window.settle();
    assert_eq!(places(&mut window), ["/left/a/deep", "/right/a/deep"]);
    // Either side can lead.
    window.press(Key::Tab);
    window.press(Key::Backspace);
    window.settle();
    assert_eq!(places(&mut window), ["/left/a", "/right/a"]);
    let tab = |window: &mut Window, side: usize| {
        let tab = window.app().panes[side].tab();
        tab.current().map(|item| item.name.clone())
    };
    assert_eq!(tab(&mut window, 0).as_deref(), Some("deep"));

    window.press(Key::Tab);
    window.select("only");
    window.press(Key::Enter);
    window.settle();
    assert_eq!(places(&mut window), ["/left/a/only", "/right/a"]);
    let text = "There is no folder “only” on the other side";
    assert!(window.has(text), "{}", window.text());
    window.picture("together-missing");
    // It does not go on with something else after that.
    window.press(Key::Backspace);
    window.select("deep");
    window.press(Key::Enter);
    window.settle();
    assert_eq!(places(&mut window), ["/left/a/deep", "/right/a"]);
}

#[test]
fn panes_go_up_together_and_begin_elsewhere() {
    let mut window = open();
    window.choose("Go", "Change folders together");
    window.press(Key::Backspace);
    window.settle();
    assert_eq!(places(&mut window), ["", ""]);
    window.select("left");
    window.press(Key::Enter);
    window.settle();
    assert_eq!(places(&mut window), ["/left", "/left"]);

    // Another tab begins at its own place.
    window.press_with(CTRL, Key::T);
    window.settle();
    let right = window.path("right").to_str().unwrap().to_owned();
    window.press_with(CTRL, Key::L);
    window.press_with(CTRL, Key::A);
    window.type_text(&right);
    window.press(Key::Enter);
    window.settle();
    assert_eq!(places(&mut window), ["/right", "/left"]);
    window.select("b");
    window.press(Key::Enter);
    window.settle();
    assert_eq!(places(&mut window), ["/right/b", "/left/b"]);

    // The button is only there while it is on.
    assert!(window.has("Change folders together"));
    window.choose("Go", "Change folders together");
    assert!(!window.has("Change folders together"));
    window.press(Key::Backspace);
    window.settle();
    assert_eq!(places(&mut window), ["/right", "/left/b"]);
}
