//! What is too long for its place: lists with their bars, and menus.

mod common;

use common::Window;
use egui::{Event, Key, Rect, pos2, vec2};
use ferro_app::{
    keys::Command,
    settings::{Renaming, Settings, View},
    theme::BAR_SHORTEST,
    toolbar::Item,
};
use ferro_core::rename::Rule;
use std::fs;

const VIEWS: [View; 3] = [View::Details, View::Brief, View::Thumbnails];
/// The size of the smallest window, and what is left of a usual one at a zoom of 200 %.
const SMALL: [[f32; 2]; 2] = [[640.0, 400.0], [590.0, 380.0]];

fn length(bar: Rect) -> f32 {
    bar.size().max_elem()
}

fn width(bar: Rect) -> f32 {
    bar.size().min_elem()
}

#[test]
fn every_view_has_a_bar_beside_its_items() {
    let names: Vec<_> = (0..300).map(|n| format!("file {n:03}.txt")).collect();
    let files: Vec<_> = names.iter().map(|name| (name.as_str(), "")).collect();
    let mut window = Window::new(&files);
    window.press(Key::ArrowDown);
    for size in [[1180.0, 760.0], [640.0, 400.0]] {
        window.resize(size);
        for view in VIEWS {
            window.app().panes[0].tab_mut().set_view(view);
            window.press(Key::Home);
            // The mouse is somewhere else.
            window.hover(pos2(5.0, size[1] - 5.0));
            window.settle();
            let bars = window.bars();
            assert_eq!(bars.len(), 1, "{view:?}: {bars:?}");
            let bar = bars[0];
            assert_eq!(width(bar), 6.0);
            assert!(length(bar) >= BAR_SHORTEST);
            // It is also there with the mouse on the list, and wider with the mouse on it.
            window.hover(bar.center() - vec2(40.0, 40.0));
            window.settle();
            assert_eq!(window.bars(), [bar]);
            window.hover(bar.center());
            window.settle();
            let wide = window.bars()[0];
            assert_eq!(width(wide), 10.0);
            window.picture(&format!("bar-{view:?}-{}", size[0]));
            // Nothing is below it.
            let is_file = |label: &String| label.starts_with("file ");
            for name in window.names(0).iter().filter(|name| is_file(name)) {
                for place in window.places_of(name) {
                    let is_seen = place.top() < wide.bottom() + 200.0;
                    let covered = place.shrink(0.1).intersects(wide);
                    assert!(!(is_seen && covered), "{view:?}: {name} {place} {wide}");
                }
            }
            // To the end and back.
            let (from, to) = (wide.center(), wide.center() + vec2(2000.0, 2000.0));
            window.drag_at(from, to);
            assert!(window.has("file 299.txt"), "{view:?}");
            window.press(Key::End);
            assert!(window.has("file 299.txt"));
        }
    }
}

#[test]
fn the_viewer_and_the_comparison_have_the_same_bars() {
    let text: String = (0..500).map(|n| format!("line {n}\n")).collect();
    let window = Window::new(&[("a.txt", &text)]);
    let other = text.replace("line 7", "row 7") + &"long ".repeat(200);
    fs::write(window.path("right").join("a.txt"), other).unwrap();
    let mut window = window.restart();
    window.select("a.txt");
    for (command, count) in [(Command::View, 1), (Command::CompareFiles, 2)] {
        window.app().run(command);
        window.settle();
        window.hover(pos2(5.0, 5.0));
        window.settle();
        let bars = window.bars();
        assert_eq!(bars.len(), count, "{command:?}: {bars:?}");
        assert!(bars.iter().all(|&bar| width(bar) == 6.0));
        window.hover(bars[0].center());
        window.settle();
        assert_eq!(width(window.bars()[0]), 10.0);
        window.press(Key::Escape);
    }
}

/// Turns the wheel over the entry `from` of a menu until another one can be seen.
#[track_caller]
fn scroll_to(window: &mut Window, from: &str, label: &str) -> Rect {
    let in_sight = |window: &Window, label: &str| {
        let whole = window.screen();
        let exact = window.places_of(label);
        let places = match exact.is_empty() {
            true => window.places_with(label),
            false => exact,
        };
        let is_drawn =
            |place: &Rect| whole.contains_rect(*place) && window.is_drawn_at(label, *place);
        places.into_iter().rfind(is_drawn)
    };
    let at = in_sight(window, from).expect("the menu is open").center();
    for _ in 0..60 {
        if let Some(place) = in_sight(window, label) {
            return place;
        }
        window.scroll_at(at, 120.0);
        window.settle();
    }
    panic!("{label} is out of reach: {:?}", window.places_with(label));
}

fn many_buttons() -> Settings {
    let folder = |n| Item::Folder {
        path: format!("/{n}"),
        title: format!("folder {n:02}"),
        icon: String::new(),
    };
    Settings {
        toolbar_items: Some((0..60).map(folder).collect()),
        ..Default::default()
    }
}

#[test]
fn hidden_buttons_can_be_reached() {
    for size in SMALL {
        let mut window = Window::with_settings(&[("a.txt", "")], many_buttons());
        window.resize(size);
        window.click("More");
        window.picture(&format!("menu-more-{}", size[0]));
        let place = scroll_to(&mut window, " folder 25", " folder 59");
        window.click_at(place.center());
        assert!(window.text().contains("Cannot open"), "{}", window.text());
    }
}

#[test]
fn hidden_folders_can_be_reached() {
    for size in SMALL {
        let window = Window::new(&[]);
        let deep = (0..40).fold("left".to_owned(), |to, n| format!("{to}/deep {n:02}"));
        fs::create_dir_all(window.path(&deep)).unwrap();
        let mut window = window.restart_with([&deep, "right"]);
        window.resize(size);
        window.click_first("More folders");
        window.picture(&format!("menu-folders-{}", size[0]));
        let place = scroll_to(&mut window, "deep 36", "deep 00");
        window.click_at(place.center());
        assert_eq!(window.names(0), ["deep 01"]);
    }
}

#[test]
fn saved_rules_can_be_reached() {
    let rule = |n| Renaming {
        name: format!("rule {n:02}"),
        rule: Rule {
            name: format!("new {n:02}"),
            ..Rule::default()
        },
    };
    for size in SMALL {
        let settings = Settings {
            renaming: (0..40).map(rule).collect(),
            ..Default::default()
        };
        let mut window = Window::with_settings(&[("a.txt", "")], settings);
        window.resize(size);
        window.select("a.txt");
        window.app().run(Command::MultiRename);
        window.settle();
        window.click_menu("Saved rules");
        window.picture(&format!("menu-rules-{}", size[0]));
        // The field for a new one is always there.
        let whole = window.screen();
        assert!(
            whole.contains_rect(window.place_of("Save rule")),
            "{size:?}"
        );
        let place = scroll_to(&mut window, "rule 01", "rule 39");
        window.click_at(place.center());
        assert!(window.text().contains("new 39.txt"), "{}", window.text());
    }
}

#[test]
fn all_commands_can_be_added_to_the_toolbar() {
    for size in SMALL {
        let mut window = Window::new(&[("a.txt", "")]);
        window.resize(size);
        window.right_click_last("Open terminal here  (F9)");
        window.click_menu("Change the toolbar");
        window.click_menu("Add");
        let place = scroll_to(&mut window, " Folder", " Go");
        window.click_at(place.center());
        window.picture(&format!("menu-add-{}", size[0]));
        let place = scroll_to(&mut window, " Back", " Lock or unlock tab");
        window.click_at(place.center());
        let items = window.app().settings.toolbar_items();
        let added = Item::command(Command::LockTab);
        assert!(items.contains(&added), "{items:?}");
    }
}

#[test]
fn the_menu_of_the_program_fits() {
    for size in SMALL {
        let mut window = Window::new(&[("a.txt", "")]);
        window.resize(size);
        window.click("Menu");
        window.picture(&format!("menu-{}", size[0]));
        let place = scroll_to(&mut window, " Files", " About");
        window.click_at(place.center());
        assert!(window.has("Copyright (C) Yu-Hsiung Chiu"));
    }
}

#[test]
fn menus_follow_the_keyboard() {
    let mut window = Window::with_settings(&[("a.txt", "")], many_buttons());
    window.resize(SMALL[0]);
    window.click("More");
    let whole = window.screen();
    for _ in 0..200 {
        window.event(Event::Key {
            key: Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        });
        window.settle();
        let name = window.focused().unwrap_or_default();
        if name.contains("folder") {
            let place = window.places_with(&name)[0];
            assert!(whole.contains_rect(place), "{name}: {place}");
        }
        if name.contains("folder 59") {
            window.press(Key::Enter);
            assert!(window.text().contains("Cannot open"), "{}", window.text());
            return;
        }
    }
    panic!("the last one is out of reach");
}
