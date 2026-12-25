//! Tabs that are locked, named or moved.

mod common;

use common::*;
use egui::{Key, vec2};

/// What the tabs of a pane are called. The active one has a star.
fn tabs(window: &mut Window, side: usize) -> String {
    let pane = &window.app().panes[side];
    let title = |(index, tab): (usize, &ferro_app::tab::Tab)| {
        let mark = if index == pane.active { "*" } else { "" };
        let lock = if tab.is_locked { "!" } else { "" };
        format!("{mark}{}{lock}", ferro_app::ui::pane::title(tab))
    };
    let titles: Vec<_> = pane.tabs.iter().enumerate().map(title).collect();
    titles.join(" ")
}

/// A window with the tabs A, B and C at the left, for the folders a, b and c, and
/// with D at the right.
fn open() -> Window {
    let mut window = Window::new(&[("a/in a/x", ""), ("b/", ""), ("c/", "")]);
    for name in ["a", "b", "c"] {
        window.press_with(CTRL, Key::T);
        window.select(name);
        window.press(Key::Enter);
        // Back to the first one, so that the next one can be made of it.
        if name != "c" {
            window.app().panes[0].select(0);
            window.settle();
        }
    }
    let pane = &mut window.app().panes[0];
    pane.select(0);
    pane.close(0);
    pane.tabs.sort_by_key(|tab| tab.location.path.clone());
    pane.select(0);
    // Other names than those in the paths
    for tab in &mut pane.tabs {
        tab.label = tab.location.path.name().unwrap().to_uppercase();
    }
    window.app().panes[1].tabs[0].label = "D".into();
    window.settle();
    assert_eq!(tabs(&mut window, 0), "*A B C");
    window
}

#[test]
fn a_locked_tab_stays_in_its_folder() {
    let mut window = open();
    window.right_click_last("A");
    window.picture("tab-menu");
    window.click_menu("Lock tab");
    assert_eq!(tabs(&mut window, 0), "*A! B C");
    assert!(window.has("A, locked"), "{}", window.text());

    // Other folders open beside it.
    window.select("in a");
    window.press(Key::Enter);
    assert_eq!(tabs(&mut window, 0), "A! *in a B C");
    window.press(Key::Backspace);
    assert_eq!(tabs(&mut window, 0), "A! *a B C", "this one is not locked");
    window.press_with(CTRL, Key::W);
    window.click_first("A, locked");
    window.press(Key::Backspace);
    assert_eq!(tabs(&mut window, 0), "A! *left B C");
    window.press_with(CTRL, Key::W);

    // Lists of what is in this folder are fine.
    window.click_first("A, locked");
    window.press_with(CTRL_SHIFT, Key::B);
    assert_eq!(window.names(0), ["x"]);
    window.press_with(ALT, Key::ArrowLeft);
    assert_eq!(window.names(0), ["in a"]);
    assert_eq!(tabs(&mut window, 0), "*A! B C");

    // It is not closed by accident.
    window.press_with(CTRL, Key::W);
    assert!(window.has("This tab is locked"), "{}", window.text());
    assert_eq!(tabs(&mut window, 0), "*A! B C");
    window.right_click_last("A, locked");
    window.click_menu("Unlock tab");
    window.press_with(CTRL, Key::W);
    assert_eq!(tabs(&mut window, 0), "*B C");
}

#[test]
fn a_locked_tab_is_free_when_its_folder_is_gone() {
    let mut window = open();
    window.app().run(ferro_app::keys::Command::LockTab);
    // In Wine, folders exist as long as they are watched. That ends with another tab.
    window.app().panes[0].select(1);
    window.settle();
    std::fs::remove_dir_all(window.path("left/a")).unwrap();
    window.app().panes[0].select(0);
    window.press_with(CTRL, Key::R);
    window.wait("another folder", |window| tabs(window, 0) == "*left B C");
}

#[test]
fn whoever_comes_back_to_a_tab_sees_what_is_there_now() {
    let mut window = open();
    let change = |window: &mut Window, name: &str| {
        std::fs::write(window.path("left/a").join(name), "").unwrap();
    };
    assert_eq!(tabs(&mut window, 0), "*A B C");
    window.press_with(CTRL, Key::Tab);
    change(&mut window, "1");
    window.press_with(CTRL_SHIFT, Key::Tab);
    assert_eq!(window.names(0), ["in a", "1"]);

    window.click("B");
    change(&mut window, "2");
    window.press_with(CTRL, Key::W);
    window.press_with(CTRL, Key::W);
    assert_eq!(tabs(&mut window, 0), "*A");
    assert_eq!(window.names(0), ["in a", "1", "2"]);
}

#[test]
fn tabs_have_names_of_their_own() {
    let mut window = open();
    window.right_click_last("B");
    window.click_menu("Rename tab…");
    window.picture("tab-name");
    window.type_text("Photos");
    window.press(Key::Enter);
    assert_eq!(tabs(&mut window, 0), "*A Photos C");
    window.click("Photos");
    window.press(Key::Backspace);
    assert_eq!(tabs(&mut window, 0), "A *Photos C", "in every folder");

    // The name of the folder is no name of its own.
    window.app().run(ferro_app::keys::Command::RenameTab);
    window.settle();
    window.type_text("left");
    window.press(Key::Enter);
    window.select("c");
    window.press(Key::Enter);
    assert_eq!(tabs(&mut window, 0), "A *c C");
}

#[test]
fn tabs_are_moved_with_the_mouse_and_the_keyboard() {
    let mut window = open();
    let place = |window: &Window, name: &str| window.place_of(name).center();
    let end = place(&window, "B") + vec2(30.0, 0.0);
    window.hold("A", end, 1);
    window.picture("tab-drag");
    window.drop_at(end);
    assert_eq!(tabs(&mut window, 0), "B *A C");

    // Almost in place
    let start = place(&window, "C");
    window.hold("C", start + vec2(20.0, 0.0), 0);
    window.drop_at(start + vec2(20.0, 0.0));
    assert_eq!(tabs(&mut window, 0), "B *A C");

    // To the other side, but a pane is never without a tab.
    let end = place(&window, "D") - vec2(60.0, 0.0);
    window.hold("C", end, 0);
    window.drop_at(end);
    assert_eq!(tabs(&mut window, 0), "B *A");
    assert_eq!(tabs(&mut window, 1), "*C D");
    window.press_with(CTRL, Key::W);
    let end = place(&window, "B");
    window.hold("D", end, 0);
    window.drop_at(end);
    assert_eq!(tabs(&mut window, 1), "*D");

    window.click("A");
    window.press_with(CTRL_SHIFT, Key::PageUp);
    assert_eq!(tabs(&mut window, 0), "*A B");
    window.press_with(CTRL_SHIFT, Key::PageUp);
    assert_eq!(tabs(&mut window, 0), "*A B");
    window.press_with(CTRL_SHIFT, Key::PageDown);
    window.press_with(CTRL_SHIFT, Key::PageDown);
    assert_eq!(tabs(&mut window, 0), "B *A");
}

#[test]
fn tabs_are_the_same_after_a_new_start() {
    let mut window = open();
    window.press_with(CTRL_SHIFT, Key::PageDown);
    window.right_click_last("C");
    window.click_menu("Lock tab");
    window.right_click_last("C, locked");
    window.click_menu("Rename tab…");
    window.type_text("Work");
    window.press(Key::Enter);
    assert_eq!(tabs(&mut window, 0), "B *A Work!");
    let mut window = window.restart_as_it_was();
    assert_eq!(tabs(&mut window, 0), "B *A Work!");
    // Folders on the command line come beside the last one.
    let mut window = window.restart();
    assert_eq!(tabs(&mut window, 0), "B A *left Work!");
}
