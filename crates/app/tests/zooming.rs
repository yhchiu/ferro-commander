//! Tests about making texts larger and smaller.

mod common;

use common::{CTRL, CTRL_SHIFT, SHIFT, Window};
use egui::{Event, Key, MouseWheelUnit, Rect, TouchPhase, vec2};
use std::fs;

const STEPS: [u32; 10] = [75, 90, 100, 110, 125, 150, 175, 200, 250, 300];

/// Shows a file in the viewer.
fn open(name: &str, content: &[u8]) -> Window {
    let mut window = Window::new(&[]);
    fs::write(window.path("left").join(name), content).unwrap();
    show(&mut window, name);
    window
}

fn show(window: &mut Window, name: &str) {
    window.press_with(CTRL, Key::R);
    window.select(name);
    window.press(Key::F3);
}

fn numbered(count: usize) -> String {
    let lines: Vec<_> = (1..=count).map(|n| format!("line {n}.")).collect();
    lines.join("\n")
}

/// How large texts are, in percent. The interface has to stay as it is.
fn zoom(window: &mut Window) -> u32 {
    let settings = &window.app().settings;
    assert_eq!(settings.zoom, 1.0);
    (settings.text_zoom * 100.0).round() as u32
}

/// Turns the wheel of a mouse, which sends lines.
fn turn(window: &mut Window, over: Rect, notches: f32) {
    window.hover(over.center());
    window.event_with(
        CTRL,
        Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, notches),
            phase: TouchPhase::Move,
            modifiers: CTRL,
        },
    );
}

/// The rows that a text has on the screen, from the top.
fn rows(window: &Window, words: impl Fn(usize) -> String) -> Vec<Rect> {
    (1..100)
        .map(words)
        .take_while(|row| window.has(row))
        .map(|row| window.place_of(&row))
        .collect()
}

#[test]
fn texts_grow_with_the_keys_and_the_wheel() {
    let mut window = open("a.txt", numbered(500).as_bytes());
    assert_eq!(zoom(&mut window), 100);
    let normal = window.place_of("line 1.");
    window.press_with(CTRL, Key::Plus);
    assert_eq!(zoom(&mut window), 110);
    window.press_with(CTRL, Key::Equals);
    assert_eq!(zoom(&mut window), 125);
    let larger = window.place_of("line 1.");
    assert!((larger.width() / normal.width() - 1.25).abs() < 0.05);
    window.press_with(CTRL, Key::Minus);
    assert_eq!(zoom(&mut window), 110);
    window.press_with(CTRL, Key::Num0);
    assert_eq!(zoom(&mut window), 100);
    assert_eq!(window.place_of("line 1."), normal);

    // One notch is one step, and does not scroll.
    turn(&mut window, normal, 1.0);
    assert_eq!(zoom(&mut window), 110);
    turn(&mut window, normal, 2.0);
    assert_eq!(zoom(&mut window), 150);
    turn(&mut window, normal, -1.0);
    assert_eq!(zoom(&mut window), 125);
    assert!(window.has("line 1."));
    // Good wheels and touchpads send less at once.
    for _ in 0..4 {
        turn(&mut window, normal, 0.25);
    }
    assert_eq!(zoom(&mut window), 150);

    // It stops at the ends.
    for _ in 0..12 {
        window.press_with(CTRL, Key::Plus);
    }
    assert_eq!(zoom(&mut window), 300);
    turn(&mut window, normal, -30.0);
    assert_eq!(zoom(&mut window), 75);
    window.click_combo("Size of texts");
    window.click("200 %");
    assert_eq!(zoom(&mut window), 200);
    assert_eq!(window.chosen("Size of texts"), "200 %");
    window.picture("viewer-zoomed");
}

#[test]
fn the_zoom_is_for_all_files_and_comes_back() {
    let mut window = open("a.txt", b"first file");
    fs::write(window.path("left").join("b.txt"), "second file").unwrap();
    let normal = window.place_of("first file");
    window.press_with(CTRL, Key::Plus);
    window.press_with(CTRL, Key::Plus);
    let larger = window.place_of("first file");
    window.press(Key::Escape);
    show(&mut window, "b.txt");
    assert_eq!(window.place_of("second file").height(), larger.height());
    window.press(Key::Escape);
    let mut window = window.restart();
    assert_eq!(zoom(&mut window), 125);
    show(&mut window, "a.txt");
    assert_eq!(window.place_of("first file"), larger);
    window.press_with(CTRL, Key::Num0);
    assert_eq!(window.place_of("first file"), normal);
}

#[test]
fn rows_have_enough_space_with_every_step() {
    let mut window = open("a.txt", numbered(300).as_bytes());
    for _ in 0..STEPS.len() {
        window.press_with(CTRL, Key::Minus);
    }
    let mut heights = Vec::new();
    for step in STEPS {
        assert_eq!(zoom(&mut window), step);
        let rows = rows(&window, |row| format!("line {row}."));
        assert!(rows.len() > 5, "{step} %");
        for pair in rows.windows(2) {
            // The next one begins where this one ends, and the text fits.
            assert!((pair[0].bottom() - pair[1].top()).abs() < 0.01, "{step} %");
        }
        let expected = 18.0 * step as f32 / 100.0;
        assert!((rows[0].height() - expected).abs() < 0.6, "{step} %");
        heights.push(rows[0].height());
        window.press_with(CTRL, Key::Plus);
    }
    assert!(heights.is_sorted());
    // Bytes have no labels, but the same rows.
    window.press(Key::Num2);
    let top = |window: &Window, place: &str| window.place_of_drawn(place).top();
    let height = top(&window, "00000010") - top(&window, "00000000");
    assert!((height - 54.0).abs() < 0.6, "{height}");
}

#[test]
fn the_first_row_and_what_is_selected_stay() {
    let long = "word ".repeat(150);
    let lines: Vec<_> = (1..=400).map(|n| format!("line {n}. {long}")).collect();
    let mut window = open("a.txt", lines.join("\n").as_bytes());
    let first = format!("line 1. {long}");
    let place = window.place_of(&first);
    window.double_click_at(place.left_top() + vec2(5.0, 5.0));
    let copied = |window: &mut Window| {
        window.clipboard.clear();
        window.event(Event::Copy);
        window.clipboard.clone()
    };
    assert_eq!(copied(&mut window), "line");
    for _ in 0..3 {
        window.press(Key::PageDown);
    }
    let top = |window: &Window| {
        let text = window.text();
        let start = text.find("line ").unwrap();
        text[start..].split('.').next().unwrap().to_owned()
    };
    let before = top(&window);
    assert_ne!(before, "line 1");
    for key in [Key::Plus, Key::Plus, Key::Plus, Key::Minus, Key::Num0] {
        window.press_with(CTRL, key);
        assert_eq!(top(&window), before);
    }
    window.press(Key::Home);
    assert_eq!(copied(&mut window), "line");
    // The end can be reached with every step.
    for _ in 0..8 {
        window.press_with(CTRL, Key::Plus);
    }
    window.press(Key::End);
    assert!(window.has(&format!("line 400. {long}")));
}

#[test]
fn documents_and_bytes_grow_too() {
    let text = "# Title\n\nSome words\n\n- a point\n\n```\nlet code;\n```\n\n| a | b |\n|---|---|\n| c | d |\n";
    let more: Vec<_> = (1..=200).map(|n| format!("Paragraph {n}.")).collect();
    let text = format!("{text}\n{}\n", more.join("\n\n"));
    let mut window = open("a.md", text.as_bytes());
    let parts = [
        "Title",
        "Some words",
        "• a point",
        "let code;",
        "c",
        "Paragraph 1.",
    ];
    let places = |window: &Window| parts.map(|part| window.place_of(part));
    let normal = places(&window);
    window.picture("document-100");
    for _ in 0..3 {
        window.press_with(CTRL, Key::Plus);
    }
    assert_eq!(zoom(&mut window), 150);
    let larger = places(&window);
    window.picture("document-150");
    for (normal, larger) in normal.iter().zip(&larger) {
        let grown = larger.width() / normal.width();
        assert!((grown - 1.5).abs() < 0.08, "{grown}");
    }
    // The distances grow as well.
    let height = |places: &[Rect; 6]| places[5].top() - places[0].top();
    let grown = height(&larger) / height(&normal);
    assert!((grown - 1.5).abs() < 0.05, "{grown}");

    // What is at the top stays there.
    for _ in 0..8 {
        window.press(Key::PageDown);
    }
    let first = |window: &Window| {
        let shown = (1..=200_i32).find(|n| window.has(&format!("Paragraph {n}.")));
        shown.unwrap()
    };
    let before = first(&window);
    assert!(before > 20);
    for key in [Key::Plus, Key::Plus, Key::Minus, Key::Num0] {
        window.press_with(CTRL, key);
        let after = first(&window);
        assert!((after - before).abs() <= 1, "{before} {after}");
    }
    window.press(Key::End);
    assert!(window.has("Paragraph 200."));

    // The pointer still finds the right byte.
    window.press(Key::Home);
    window.press(Key::Num2);
    window.press_with(CTRL, Key::Plus);
    window.press_with(CTRL, Key::Plus);
    window.picture("bytes-125");
    let area = window.place_of_drawn("00000000");
    window
        .double_click_at(area.center() + vec2(area.width() * 0.5 + area.width() / 8.0 * 3.0, 0.0));
    window.clipboard.clear();
    window.event(Event::Copy);
    assert_eq!(window.clipboard, "23");
}

#[test]
fn long_texts_grow_too() {
    // More than is kept in memory.
    let line = "x".repeat(900);
    let lines: Vec<_> = (1..=38_000).map(|n| format!("line {n}. {line}")).collect();
    let mut window = open("a.txt", lines.join("\n").as_bytes());
    window.press(Key::W);
    let start = |window: &Window| window.text().find("line 1. ").is_some();
    assert!(start(&window));
    let height = |window: &Window, n: usize| {
        let part = |n: usize| window.place_of(&lines[n - 1]).top();
        part(n + 1) - part(n)
    };
    let normal = height(&window, 1);
    window.press_with(CTRL, Key::Plus);
    window.press_with(CTRL, Key::Plus);
    assert_eq!(zoom(&mut window), 125);
    assert!((height(&window, 1) / normal - 1.25).abs() < 0.04);
    window.press(Key::PageDown);
    assert!(window.has(&lines[20]) && !window.has(&lines[19]));
    window.press_with(CTRL, Key::Num0);
    assert!(window.has(&lines[20]) && !window.has(&lines[19]));
}

#[test]
fn the_keys_belong_to_the_quick_view_after_a_click() {
    let mut window = Window::new(&[("a.txt", "some words")]);
    window.press_with(CTRL_SHIFT, Key::Q);
    window.select("a.txt");
    window.settle();
    let place = window.place_of("some words");
    // The wheel is for what is under the pointer.
    turn(&mut window, place, 1.0);
    assert_eq!(zoom(&mut window), 110);
    window.click_at(place.center());
    window.press_with(CTRL, Key::Plus);
    assert_eq!(zoom(&mut window), 125);
    assert!(window.place_of("some words").width() > place.width() * 1.2);
}

#[test]
fn pictures_have_their_own_zoom() {
    let picture = image::RgbImage::from_pixel(40, 40, image::Rgb([200, 0, 0]));
    let mut data = Vec::new();
    let mut place = std::io::Cursor::new(&mut data);
    picture
        .write_to(&mut place, image::ImageFormat::Png)
        .unwrap();
    let mut window = open("a.png", &data);
    // The name is also above it.
    let height = |window: &Window| {
        let places = window.places_of("a.png");
        places
            .iter()
            .map(|place| place.height())
            .fold(0.0, f32::max)
    };
    let normal = height(&window);
    for _ in 0..20 {
        window.press_with(CTRL, Key::Plus);
    }
    assert_eq!(zoom(&mut window), 100);
    assert!(height(&window) > normal + 50.0);
    window.press_with(CTRL, Key::Num0);
    assert_eq!(height(&window), normal);
}

#[test]
fn the_end_of_wide_rows_can_be_reached() {
    for row in ["中文".repeat(150), "a\tb".repeat(150), "word ".repeat(190)] {
        for steps in [0, 3] {
            let mut window = open("a.txt", format!("{row}\nthe end").as_bytes());
            window.press(Key::W);
            for _ in 0..steps {
                window.press_with(CTRL, Key::Plus);
            }
            window.scroll_with(SHIFT, "the end", 90_000.0);
            let place = window.place_of(&row.replace('\t', "    "));
            assert!(place.left() < -1000.0, "{place:?}");
            // The window is about this wide.
            assert!(place.right() < 1200.0, "{place:?}");
        }
    }
}
