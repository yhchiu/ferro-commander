//! Operations while they are under way, and right after that.

mod common;

use common::{CTRL, SHIFT, Window};
use egui::{Key, Rect};
use ferro_app::{
    i18n::Language,
    keys::Command,
    settings::{Settings, Theme},
};
use std::fs;

/// Slow enough that nothing goes away while a test looks.
const SLOW: Option<f64> = Some(0.005);

/// The texts of operations and messages, more or less.
fn long_texts(window: &Window) -> Vec<String> {
    let texts = window.drawn().into_iter().map(|(text, _)| text);
    texts.filter(|text| text.chars().count() > 14).collect()
}

/// Where the names in both panes are.
fn names(window: &Window) -> Vec<(String, Rect)> {
    let mut drawn = window.drawn();
    drawn.retain(|(text, _)| text.starts_with("file "));
    drawn
}

#[test]
fn short_operations_can_be_seen() {
    for view in [Command::Details, Command::Brief, Command::Thumbnails] {
        let files: Vec<_> = (10..70)
            .map(|n| (format!("file {n}.txt"), "text"))
            .collect();
        let files: Vec<_> = files
            .iter()
            .map(|(name, text)| (&name[..], *text))
            .collect();
        let mut window = Window::new(&files);
        for command in [view, Command::OtherPane, view, Command::OtherPane] {
            window.app().run(command);
            window.settle();
        }
        window.pace = SLOW;
        window.select("file 11.txt");
        let before = names(&window);
        window.press(Key::F5);
        window.press(Key::Enter);
        let right = window.path("right").display().to_string();
        let text = format!("Copied “file 11.txt” to {right}");
        assert!(window.is_drawn(&text), "{text}: {:?}", long_texts(&window));
        // The lists do not wait for that.
        assert_eq!(window.names(1), ["file 11.txt"]);
        let left_only = |names: Vec<(String, Rect)>| {
            let middle = window.screen().center().x;
            let names = names.into_iter();
            names
                .filter(|(_, place)| place.left() < middle)
                .collect::<Vec<_>>()
        };
        assert_eq!(left_only(names(&window)), left_only(before));
        window.picture(&format!("short-{view:?}"));
        window.pass(1.0);
        assert!(window.is_drawn(&text));
        window.pass(0.6);
        assert!(!window.is_drawn(&text));
    }
}

#[test]
fn every_operation_tells_what_was_done() {
    let files = [
        ("a.txt", "a"),
        ("b.txt", "b"),
        ("c.txt", "c"),
        ("d.txt", "d"),
    ];
    let mut window = Window::new(&files);
    window.pace = SLOW;
    let right = window.path("right").display().to_string();
    let run = |window: &mut Window, names: &[&str], command: Command| {
        window.press_with(CTRL, Key::R);
        window.app().run(Command::UnmarkAll);
        for name in names {
            window.select(name);
            window.app().run(Command::Mark);
        }
        window.app().run(command);
        window.settle();
    };
    run(&mut window, &["a.txt", "b.txt"], Command::Copy);
    window.press(Key::Enter);
    let copied = format!("Copied 2 items to {right}");
    assert!(window.is_drawn(&copied), "{:?}", long_texts(&window));
    run(&mut window, &["c.txt"], Command::Move);
    window.press(Key::Enter);
    let moved = format!("Moved “c.txt” to {right}");
    assert!(window.is_drawn(&moved), "{:?}", long_texts(&window));
    run(&mut window, &["a.txt"], Command::Delete);
    window.press(Key::Enter);
    assert!(
        window.is_drawn("Deleted “a.txt”"),
        "{:?}",
        long_texts(&window)
    );
    run(&mut window, &["b.txt"], Command::Pack);
    window.press(Key::Enter);
    let packed = format!("Packed “b.txt” into {right}");
    let drawn = window.drawn();
    assert!(
        drawn.iter().any(|(text, _)| text.starts_with(&packed)),
        "{drawn:?}"
    );
    // The last one is at the top.
    assert!(window.is_drawn(&copied));
    let place = |start: &str| {
        let mut drawn = drawn.iter();
        drawn
            .find(|(text, _)| text.starts_with(start))
            .unwrap()
            .1
            .top()
    };
    let places = ["Packed", "Deleted", "Moved “c", "Copied"].map(place);
    assert!(places.is_sorted(), "{places:?}");
    window.picture("four");
    window.pass(1.6);
    assert!(!window.is_drawn("Deleted “a.txt”"));

    // Those with a message about the result have nothing else.
    window.press_with(CTRL, Key::R);
    window.select("d.txt");
    window.app().run(Command::Checksums);
    window.settle();
    window.press(Key::Enter);
    assert!(
        !window
            .drawn()
            .iter()
            .any(|(text, _)| text.contains("d.txt” to"))
    );
}

/// Copies files that exist already on the other side, and waits for the question.
fn conflict(window: &mut Window, names: &[&str]) {
    for name in names {
        fs::write(window.path(&format!("right/{name}")), "old").unwrap();
    }
    window.press_with(CTRL, Key::R);
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.harness_press(Key::Enter);
    window.wait("a conflict", |w| w.has("Overwrite"));
}

#[test]
fn long_operations_get_room() {
    let mut window = Window::new(&[("a.txt", "new")]);
    window.pace = SLOW;
    conflict(&mut window, &["a.txt"]);
    let lower_end = |window: &Window| window.place_of_drawn("1 item").top();
    let before = lower_end(&window);
    window.pass(1.5);
    assert_eq!(lower_end(&window), before);
    window.pass(1.0);
    let with_room = lower_end(&window);
    assert!(with_room < before - 40.0, "{with_room} {before}");
    window.picture("long");
    window.harness_answer("Overwrite");
    window.settle();
    assert_eq!(window.read("right/a.txt"), "new");
    assert_eq!(lower_end(&window), with_room);
    window.pass(1.6);
    assert_eq!(lower_end(&window), before);
}

#[test]
fn what_was_left_out_stays_until_it_is_closed() {
    let mut window = Window::new(&[("a.txt", "new")]);
    window.pace = SLOW;
    conflict(&mut window, &["a.txt"]);
    window.harness_answer("Skip");
    window.settle();
    let text = "Finished, but 1 items were skipped";
    assert!(window.is_drawn(text));
    window.pass(30.0);
    assert!(window.is_drawn(text));
    window.click("Close");
    assert!(!window.is_drawn(text));

    // Nobody has to see what they have stopped.
    conflict(&mut window, &["a.txt"]);
    window.harness_answer("Stop");
    window.settle();
    let drawn = window.drawn();
    assert!(
        !drawn.iter().any(|(text, _)| text.contains("a.txt” to")),
        "{drawn:?}"
    );
}

#[test]
fn nothing_waits_for_what_can_still_be_seen() {
    let mut window = Window::new(&[("a.txt", "a")]);
    window.pace = SLOW;
    window.press(Key::ArrowDown);
    window.press(Key::F5);
    window.press(Key::Enter);
    let text = |window: &Window| {
        long_texts(window)
            .iter()
            .any(|text| text.starts_with("Copied"))
    };
    assert!(text(&window));
    window.app().run(Command::Quit);
    window.step();
    window.step();
    assert!(window.is_closed, "{}", window.text());
}

#[test]
fn messages_are_above_operations() {
    for (theme, language) in [
        (Theme::Dark, Language::English),
        (Theme::Light, Language::TraditionalChinese),
    ] {
        let settings = Settings {
            theme,
            language,
            ..Settings::default()
        };
        let mut window = Window::with_settings(&[("a.txt", "a"), ("folder/b.txt", "b")], settings);
        window.pace = SLOW;
        for size in [[1000.0, 640.0], [640.0, 400.0]] {
            window.resize(size);
            window.select("folder");
            window.app().run(Command::Copy);
            window.settle();
            window.press(Key::Enter);
            window.app().run(Command::CopyNames);
            window.settle();
            window.picture(&format!("message-{theme:?}-{}", size[0]));
            let right = window.path("right").display().to_string();
            let drawn = window.drawn();
            let job = drawn
                .iter()
                .find(|(text, _)| text.contains(&right) && text.contains("folder"));
            let words = ["Copied to the clipboard", "已複製到剪貼簿"];
            let message = drawn.iter().find(|(text, _)| words.contains(&&text[..]));
            let (job, message) = (job.expect("the job").1, message.expect("the message").1);
            assert!(message.bottom() < job.top() - 8.0, "{message} {job}");
            window.press_with(SHIFT, Key::F8);
            window.pass(5.0);
            window.press(Key::Escape);
            fs::remove_dir_all(window.path("right/folder")).unwrap();
            window.press_with(CTRL, Key::R);
        }
    }
}
