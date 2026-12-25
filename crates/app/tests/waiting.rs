//! Tabs of the last time, which wait until somebody goes there.

mod common;

use common::*;
use egui::{Key, vec2};
use ferro_app::settings::Settings;
use std::fs;

/// Ends the program and starts it with tabs for folders of the test at the left.
fn open(window: Window, folders: &[&str], active: usize) -> Window {
    let mut window = window;
    window.app().end();
    let place = |folder: &&str| {
        let root = window.path("");
        ferro_vfs::LocalFs::from_native(&root.join(folder))
    };
    let mut settings: Settings =
        serde_json::from_str(&window.read("config/settings.json")).unwrap();
    settings.window.panes[0].folders = folders.iter().map(place).collect();
    settings.window.panes[0].active = active;
    let text = serde_json::to_string(&settings).unwrap();
    fs::write(window.path("config/settings.json"), text).unwrap();
    window.restart_as_it_was()
}

/// The names of the tabs at the left. Those that were read have a star, and the one that is
/// shown has brackets.
fn tabs(window: &mut Window) -> String {
    let pane = &window.app().panes[0];
    let title = |(index, tab): (usize, &ferro_app::tab::Tab)| {
        let star = if tab.is_loaded { "*" } else { "" };
        let title = ferro_app::ui::pane::title(tab) + star;
        match index == pane.active {
            true => format!("[{title}]"),
            false => title,
        }
    };
    let titles: Vec<_> = pane.tabs.iter().enumerate().map(title).collect();
    titles.join(" ")
}

#[test]
fn only_the_tabs_that_are_shown_are_read() {
    let names: Vec<_> = (0..40).map(|index| format!("left/{index}")).collect();
    let files: Vec<_> = (0..40).map(|index| format!("{index}/x")).collect();
    let files: Vec<_> = files.iter().map(|name| (name.as_str(), "")).collect();
    let folders: Vec<_> = names.iter().map(String::as_str).collect();
    let mut window = open(Window::new(&files), &folders, 7);
    let read = |window: &mut Window| -> Vec<usize> {
        let tabs = window.app().panes[0].tabs.iter().enumerate();
        let read = tabs.filter(|(_, tab)| tab.is_loaded || tab.is_loading());
        read.map(|(index, _)| index).collect()
    };
    assert_eq!(read(&mut window), [7]);
    assert_eq!(window.names(0), ["x"]);
    window.press_with(CTRL, Key::Tab);
    assert_eq!(read(&mut window), [7, 8]);
    assert_eq!(window.names(0), ["x"]);
    window.click("10");
    assert_eq!(read(&mut window), [7, 8, 10]);

    // Nothing else is a reason: hidden files, files that change, or another order.
    window.press_with(CTRL, Key::H);
    window.press_with(CTRL, Key::R);
    window.press(Key::F7);
    window.type_text("new");
    window.press(Key::Enter);
    window.wait("the folder", |window| window.names(0) == ["new", "x"]);
    window.app().run(ferro_app::keys::Command::UsualOrder);
    window.settle();
    assert_eq!(read(&mut window), [7, 8, 10]);

    // They come back though nobody looked at them.
    window = window.restart_as_it_was();
    assert_eq!(window.app().panes[0].tabs.len(), 40);
    assert_eq!(read(&mut window), [10]);
    // The history only knows where the user was.
    assert_eq!(
        window.read("config/history.json").matches("/left/").count(),
        3
    );
}

#[test]
fn a_tab_waits_for_its_folder() {
    let files = [("a/x", ""), ("b/y", "")];
    let mut window = open(Window::new(&files), &["left/gone/deep", "left/a"], 0);
    assert_eq!(tabs(&mut window), "[deep] a");
    assert!(window.text().contains("gone/deep"), "{}", window.text());
    assert!(window.has("Try again") && window.names(0).is_empty());
    window.picture("tab-waits");
    // It still is not there.
    window.press(Key::Enter);
    window.press_with(CTRL, Key::R);
    window.click("Try again");
    assert_eq!(tabs(&mut window), "[deep] a");
    fs::create_dir_all(window.path("left/gone/deep")).unwrap();
    fs::write(window.path("left/gone/deep/z"), "").unwrap();
    window.press(Key::Enter);
    assert_eq!(tabs(&mut window), "[deep*] a");
    assert_eq!(window.names(0), ["z"]);

    // From now on it is like others, which go to the next folder that is there.
    fs::remove_dir_all(window.path("left/gone")).unwrap();
    window.press_with(CTRL, Key::R);
    assert_eq!(tabs(&mut window), "[left*] a");
}

#[test]
fn a_tab_that_waits_can_go_elsewhere() {
    let files = [("a/x", ""), ("b/y", "")];
    let mut window = open(Window::new(&files), &["left/gone", "left/a"], 0);
    window.press(Key::Backspace);
    assert_eq!(tabs(&mut window), "[left*] a");
    // The place above it may be missing, too.
    window = open(window, &["left/gone/deep", "left/a"], 0);
    window.press(Key::Backspace);
    assert_eq!(tabs(&mut window), "[deep] a");
    assert!(window.has("Try again"));
    // It is tried again whenever the user comes back.
    window.press_with(CTRL, Key::Tab);
    fs::create_dir_all(window.path("left/gone/deep")).unwrap();
    window.click("deep");
    assert_eq!(tabs(&mut window), "[deep*] a*");
}

#[test]
fn tabs_that_wait_are_tabs_like_others() {
    let files = [("a/x", ""), ("b/y", ""), ("c/z", "")];
    let folders = ["left/a", "left/b", "left/gone", "left/c"];
    let mut window = open(Window::new(&files), &folders, 0);
    assert_eq!(tabs(&mut window), "[a*] b gone c");
    window.right_click_last("b");
    window.click_menu("Lock tab");
    window.right_click_last("c");
    window.click_menu("Rename tab");
    window.press_with(CTRL, Key::A);
    window.type_text("third");
    window.press(Key::Enter);
    assert_eq!(tabs(&mut window), "[a*] b gone third");
    // The middle button closes one.
    window.app().panes[0].close(2);
    window.settle();
    assert_eq!(tabs(&mut window), "[a*] b third");
    let (from, to) = (window.place_of("third"), window.places_of("a")[0]);
    window.drag_at(from.center(), to.left_center() + vec2(4.0, 0.0));
    // Whoever moves it sees it.
    assert_eq!(tabs(&mut window), "[third*] a* b");
    window = window.restart_as_it_was();
    assert_eq!(tabs(&mut window), "[third*] a b");
    assert!(window.app().panes[0].tabs[2].is_locked);

    // Closing a tab shows the next one.
    window.press_with(CTRL, Key::W);
    assert_eq!(tabs(&mut window), "[a*] b");
}

#[test]
fn folders_on_the_command_line_open_in_front() {
    let files = [("a/x", ""), ("b/y", ""), ("c/z", "")];
    let window = open(Window::new(&files), &["left/a", "left/b"], 0);
    let mut window = window.restart_with(["left/c", "right"]);
    assert_eq!(tabs(&mut window), "a [c*] b");
    assert_eq!(window.app().panes[1].tabs.len(), 1, "it is there already");
    let mut window = window.restart_with(["left/b", "right"]);
    assert_eq!(tabs(&mut window), "a c [b*]");
    // They are like all others the next time.
    let mut window = window.restart_as_it_was();
    assert_eq!(tabs(&mut window), "a c [b*]");
    // A new one goes to a folder that is there.
    window = window.restart_with(["left/no/such/folder", "right"]);
    assert_eq!(tabs(&mut window), "a c b [left*]");
}
