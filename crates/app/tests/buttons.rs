//! Tests about the buttons of dialogs, which can be in two orders.

mod common;

use common::{CTRL, SHIFT, Window};
use egui::Key;
use ferro_app::{
    i18n::{Language, t},
    keys::Command,
    settings::{MainButton, Settings},
};
use std::fs;

const BOTH: [MainButton; 2] = [MainButton::Right, MainButton::Left];
const FILES: &[(&str, &str)] = &[("a.txt", "new a"), ("b.txt", "new b"), ("folder/x", "")];

fn open(main_button: MainButton, language: Language) -> Window {
    let settings = Settings {
        main_button,
        language,
        ..Settings::default()
    };
    Window::with_settings(FILES, settings)
}

/// Checks that the buttons are next to each other, with the first one at the left or at the
/// right end. Returns where the row ends.
#[track_caller]
fn are_in_order(window: &Window, main: MainButton, buttons: &[&str]) -> f32 {
    let places = buttons.iter().map(|name| window.place_of_button(name));
    let mut places: Vec<_> = places.collect();
    if main == MainButton::Right {
        places.reverse();
    }
    for pair in places.windows(2) {
        let gap = pair[1].left() - pair[0].right();
        assert!((4.0..=16.0).contains(&gap), "{buttons:?}: {places:?}");
        assert_eq!(pair[0].center().y, pair[1].center().y);
    }
    places.last().unwrap().right()
}

/// Opens something in both ways, and compares the buttons. The first one is the main one.
fn look(what: &str, show: impl Fn(&mut Window), buttons: fn() -> Vec<&'static str>) {
    for (language, size) in [
        (Language::English, [1180.0, 760.0]),
        (Language::English, [584.0, 372.0]),
        (Language::TraditionalChinese, [1180.0, 760.0]),
    ] {
        let [right, left] = BOTH.map(|main| {
            let mut window = open(main, language);
            window.resize(size);
            show(&mut window);
            let end = are_in_order(&window, main, &buttons());
            window.picture(&format!("buttons-{what}-{main:?}-{language:?}-{}", size[0]));
            end
        });
        assert!((left - right).abs() < 1.0, "{what}: {left} and {right}");
    }
}

#[test]
fn the_main_button_is_where_the_user_wants_it() {
    let run = |command: Command| {
        move |window: &mut Window| {
            window.select("a.txt");
            window.app().run(command);
            window.settle();
        }
    };
    look("name", run(Command::NewFolder), || {
        vec![t().create, t().cancel]
    });
    look("delete", run(Command::Delete), || {
        vec![t().delete, t().cancel]
    });
    look("copy", run(Command::Copy), || {
        vec![t().cmd_copy, t().cancel]
    });
    look("connect", run(Command::Connect), || {
        vec![t().connect, t().cancel]
    });
    look("history", run(Command::History), || {
        vec![t().menu_go, t().cancel, t().clear_history]
    });
    let edit = |window: &mut Window| {
        window.select("a.txt");
        window.press(Key::F4);
        window.type_text("more ");
        window.press(Key::Escape);
    };
    look("editor", edit, || vec![t().save, t().discard, t().cancel]);
    let conflict = |window: &mut Window| {
        fs::write(window.path("right/a.txt"), "old").unwrap();
        window.select("a.txt");
        window.press(Key::F5);
        window.harness_press(Key::Enter);
        window.wait("a question", |window| window.has(t().keep_both));
        // The way out stays at the other end.
        let [stop, skip] = [t().stop_job, t().skip].map(|name| window.place_of_button(name));
        assert!(stop.right() + 4.0 <= skip.left(), "{stop:?} {skip:?}");
    };
    look("conflict", conflict, || {
        vec![t().overwrite, t().add_missing, t().keep_both, t().skip]
    });
}

#[test]
fn keys_do_the_same_in_both_orders() {
    for main in BOTH {
        let mut window = open(main, Language::English);
        window.press(Key::F7);
        window.type_text("one");
        window.press(Key::Enter);
        assert!(window.path("left/one").is_dir());
        window.press(Key::F7);
        window.type_text("two");
        window.press(Key::Escape);
        assert!(!window.has("Cancel") && !window.path("left/two").exists());

        // The main button comes first, wherever it is.
        window.press(Key::F7);
        window.type_text("two");
        let mut order = Vec::new();
        for _ in 0..6 {
            window.press(Key::Tab);
            order.extend(window.focused());
        }
        let find = |name| order.iter().position(|focused| focused == name);
        let [go, leave] = ["Create", "Cancel"].map(find);
        assert!(go.is_some() && go < leave, "{main:?}: {order:?}");
        while window.focused().as_deref() != Some("Create") {
            window.press_with(SHIFT, Key::Tab);
        }
        window.press(Key::Space);
        assert!(window.path("left/two").is_dir());
    }
}

#[test]
fn the_order_changes_at_once_and_is_kept() {
    let mut window = open(MainButton::Right, Language::English);
    window.app().run(Command::Settings);
    window.settle();
    window.scroll_at(egui::pos2(600.0, 400.0), 300.0);
    window.click_combo("Main button of dialogs");
    window.click("On the left: OK, Cancel");
    assert_eq!(window.app().settings.main_button, MainButton::Left);
    window.picture("buttons-setting");
    window.press(Key::Escape);
    let check = |window: &mut Window| {
        window.press(Key::F7);
        are_in_order(window, MainButton::Left, &["Create", "Cancel"]);
        window.press(Key::Escape);
    };
    check(&mut window);
    window = window.restart();
    check(&mut window);
}

/// How wide the buttons are is only known after they have been drawn.
#[test]
fn nobody_sees_the_buttons_move() {
    for main in BOTH {
        let mut window = open(main, Language::English);
        window.select("a.txt");
        window.press_with(CTRL, Key::A);
        for command in [Command::NewFolder, Command::Delete, Command::Pack] {
            window.app().run(command);
            window.step();
            while !window.has("Cancel") {
                window.step();
            }
            // Nobody sees the first try, which is for the size of the dialog.
            window.step();
            let first = window.place_of_button("Cancel");
            window.settle();
            assert_eq!(window.place_of_button("Cancel"), first, "{main:?}");
            window.press(Key::Escape);
        }

        // One more button appears with the box.
        fs::write(window.path("right/a.txt"), "old").unwrap();
        window.select("a.txt");
        window.press(Key::F5);
        window.harness_press(Key::Enter);
        window.wait("a question", |window| window.has("Keep both"));
        window.step();
        let end = |window: &Window| {
            let names = ["Overwrite", "Skip"];
            let ends = names.map(|name| window.place_of_button(name).right());
            ends[0].max(ends[1])
        };
        let before = end(&window);
        window.harness_click("Do this for all conflicts");
        while !window.has("Overwrite if older") {
            window.step();
        }
        assert_eq!(end(&window), before, "{main:?}");
    }
}
