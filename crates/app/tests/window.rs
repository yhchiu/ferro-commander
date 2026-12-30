//! What the program remembers of its window.

mod common;

use common::*;
use egui::Key;
use ferro_app::{keys::Command, pane, settings};
use std::fs;

fn kept(window: &mut Window) -> settings::Window {
    window.app().settings.window.clone()
}

/// Turns the memory for the window on or off.
fn toggle(window: &mut Window) {
    window.press_with(CTRL, Key::Comma);
    window.picture("settings-appearance");
    // It can be below what fits.
    window.scroll_at(egui::pos2(600.0, 400.0), 400.0);
    window.click("Remember window and tabs");
    window.answer("Close");
}

#[test]
fn the_window_comes_back_where_it_was() {
    let mut window = Window::new(&[]);
    window.desktop.set([30.0, -40.0], false);
    window = window.restart_as_it_was();
    let was = kept(&mut window);
    assert_eq!((was.corner, was.maximized), (Some([30, -40]), false));
    assert_eq!(was.size, [1200.0, 760.0]);

    // Without news about the place, the former one is still the right one.
    window.desktop.set([0.0, 0.0], true);
    window.resize([1900.0, 1000.0]);
    window = window.restart_as_it_was();
    let was = kept(&mut window);
    assert_eq!((was.corner, was.maximized), (Some([30, -40]), true));
    assert_eq!(was.size, [1200.0, 760.0]);
}

#[test]
fn the_zoom_of_the_program_does_not_change_the_window() {
    let mut window = Window::new(&[]);
    window.app().settings.zoom = 1.5;
    window = window.restart();
    window.app().end();
    // The window of the test keeps its pixels.
    assert_eq!(kept(&mut window).size, [1200.0, 760.0]);
}

#[test]
fn the_memory_for_the_window_can_be_turned_off() {
    let mut window = Window::new(&[("sub/", "")]);
    window.desktop.set([30.0, 40.0], true);
    window.press_with(CTRL, Key::T);
    window.app().settings.window.split = 0.4;
    toggle(&mut window);
    assert_eq!(window.app().panes[0].tabs.len(), 2, "nothing closes now");
    window = window.restart_as_it_was();
    let usual = settings::Window {
        split: 0.4,
        ..Default::default()
    };
    assert_eq!(kept(&mut window), usual);
    for side in 0..2 {
        let pane = &window.app().panes[side];
        assert_eq!(pane.tabs.len(), 1);
        assert_eq!(pane.tab().location.path, pane::home());
    }
    assert!(!window.read("config/settings.json").contains("left"));

    toggle(&mut window);
    window.desktop.set([30.0, 40.0], false);
    window = window.restart();
    assert_eq!(kept(&mut window).corner, Some([30, 40]));
}

#[test]
fn windows_of_older_versions_come_back() {
    let mut window = Window::new(&[("sub/", "")]);
    window.app().end();
    let left = window.app().panes[0].tab().location.path.child("sub");
    let text = format!(
        r#"{{"language": "en", "window": {{
            "size": [900, 700], "maximized": true, "split": 0.3, "active_pane": 1,
            "panes": [{{"folders": ["{left}", "{left}"], "active": 1}}, {{}}]
        }}}}"#,
        left = left.as_str(),
    );
    fs::write(window.path("config/settings.json"), text).unwrap();
    window = window.restart_as_it_was();
    let was = kept(&mut window);
    assert_eq!((was.size, was.corner), ([900.0, 700.0], None));
    assert!(was.maximized && window.app().settings.keep_window);
    assert_eq!(window.app().panes[0].tabs.len(), 2);
    assert_eq!(window.app().active, 1);
}

#[test]
fn the_program_says_who_made_it() {
    let mut window = Window::new(&[]);
    window.click("Menu");
    window.click_menu("About");
    assert!(
        window.has("Copyright (C) Yu-Hsiung Chiu"),
        "{}",
        window.text()
    );
    window.picture("about");
}

#[test]
fn the_program_leads_to_its_pages() {
    const WEBSITE: &str = "https://github.com/yhchiu/ferro-commander";
    let links = [
        ("Website", WEBSITE.to_owned()),
        (
            "Report a bug or request a feature",
            format!("{WEBSITE}/issues"),
        ),
    ];
    let mut window = Window::new(&[]);
    window.app().run(Command::About);
    window.settle();
    let opened = |window: &Window| window.programs.pages.lock().unwrap().clone().unwrap();
    for (name, address) in &links {
        let hints = window.hints(window.place_of(name).center());
        assert_eq!(hints.len(), 1, "{hints:?}");
        assert_eq!(hints[0].0, *address);
        window.click(name);
        assert_eq!(opened(&window).last(), Some(address));
        assert!(window.has(name), "the window stays open");
    }
    // With the keyboard
    for (name, address) in &links {
        for _ in 0..8 {
            if window.focused().is_some_and(|focused| focused == *name) {
                break;
            }
            window.press(Key::Tab);
        }
        let before = opened(&window).len();
        window.press(Key::Enter);
        let pages = opened(&window);
        assert_eq!((pages.len(), pages.last()), (before + 1, Some(address)));
    }

    *window.programs.pages.lock().unwrap() = None;
    window.click("Website");
    let shown = window.text();
    assert!(shown.contains("The browser cannot be opened"), "{shown}");
    assert!(shown.contains(WEBSITE), "{shown}");
    window.picture("about-no-browser");
}
