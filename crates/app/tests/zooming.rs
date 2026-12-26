//! Tests about making texts larger and smaller.

mod common;

use common::{CTRL, CTRL_SHIFT, SHIFT, Window};
use egui::{Event, Key, Modifiers, MouseWheelUnit, Pos2, Rect, TouchPhase, vec2};
use ferro_app::settings::Settings;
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

fn edit(count: usize) -> Window {
    let mut window = Window::new(&[("a.txt", &numbered(count))]);
    window.select("a.txt");
    window.press(Key::F4);
    window
}

/// The numbers of the lines that the editor shows.
fn edited(window: &Window) -> Vec<usize> {
    let is_shown = |n: &usize| window.place_of_row(&format!("line {n}.")).is_some();
    (1..=300).filter(is_shown).collect()
}

fn numbered(count: usize) -> String {
    let lines: Vec<_> = (1..=count).map(|n| format!("line {n}.")).collect();
    lines.join("\n")
}

/// Where a character of a row begins. All characters are as wide as the first ones.
fn at(row: Rect, character: usize, count: usize) -> Pos2 {
    row.left_center() + vec2(row.width() * character as f32 / count as f32, 0.0)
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
    let height = top(&window, "00000008") - top(&window, "00000000");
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

    // There are fewer in a row if they do not fit, and the same one stays at the top.
    window.press(Key::PageDown);
    turn(&mut window, area, 20.0);
    assert_eq!(zoom(&mut window), 300);
    let first = |window: &Window| {
        let is_shown = |at: &usize| window.is_drawn(&format!("{at:08x}"));
        (0..200).map(|row| row * 8).find(is_shown).unwrap()
    };
    let start = first(&window);
    assert!(start > 0x50, "{start}");
    let characters = text.replace('\n', "·");
    let shown: String = characters.chars().skip(start).take(8).collect();
    let characters = window.place_of_drawn(&shown);
    assert!(characters.right() < 1180.0, "{characters:?}");
    window.picture("bytes-300");
    window.press_with(CTRL, Key::Num0);
    assert_eq!(first(&window), start / 16 * 16);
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

#[test]
fn the_editor_grows_too() {
    let mut window = edit(300);
    let normal = window.place_of_row("line 5.").unwrap();
    for _ in 0..3 {
        window.press_with(CTRL, Key::Plus);
    }
    assert_eq!(zoom(&mut window), 150);
    let larger = window.place_of_row("line 5.").unwrap();
    assert!((larger.height() / normal.height() - 1.5).abs() < 0.08);
    assert!((larger.width() / normal.width() - 1.5).abs() < 0.08);
    window.picture("editor-150");
    turn(&mut window, normal, 1.0);
    assert_eq!(zoom(&mut window), 175);
    assert_eq!(window.chosen("Size of texts"), "175 %");
    assert!(window.has("Save") && !window.has("• changed"));

    // A click finds the character with the smallest and the largest step.
    for (notches, line) in [(-20.0, 7), (20.0, 4)] {
        turn(&mut window, normal, notches);
        let place = window.place_of_row(&format!("line {line}.")).unwrap();
        window.click_at(at(place, 2, 7));
        window.type_text("x");
        let text = window.long_field().1;
        assert_eq!(text.lines().nth(line - 1), Some(&*format!("lixne {line}.")));
    }
}

#[test]
fn the_editor_keeps_its_place() {
    let mut window = edit(300);
    // The cursor is far above.
    let place = window.place_of_row("line 5.").unwrap();
    window.hover(place.center());
    window.event(Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(0.0, -2000.0),
        phase: TouchPhase::Move,
        modifiers: Default::default(),
    });
    window.settle();
    let first = edited(&window)[0];
    assert!(first > 50, "{first}");
    for key in [Key::Plus, Key::Plus, Key::Plus, Key::Minus, Key::Num0] {
        window.press_with(CTRL, key);
        assert!(edited(&window)[0].abs_diff(first) <= 1);
    }

    // The cursor stays in sight, also from the last visible row.
    let last = *edited(&window).last().unwrap() - 1;
    let row = format!("line {last}.");
    let place = window.place_of_row(&row).unwrap();
    window.click_at(at(place, 3, 7));
    for _ in 0..8 {
        window.press_with(CTRL, Key::Plus);
        assert!(window.place_of_row(&row).is_some(), "{last}");
    }
    window.press_with(CTRL, Key::Num0);
    assert!(window.place_of_row(&row).is_some());

    // The end is still the end.
    window.press_with(CTRL | Modifiers::CTRL, Key::End);
    for key in [Key::Plus, Key::Minus, Key::Minus, Key::Minus] {
        window.press_with(CTRL, key);
        assert!(window.place_of_row("line 300.").is_some());
    }
}

#[test]
fn comparisons_grow_too() {
    let window = Window::new(&[]);
    let left = numbered(300).replace("line 7.", "the old line");
    let right = numbered(300).replace("line 7.", "the new line");
    fs::write(window.path("left").join("a.txt"), left).unwrap();
    fs::write(window.path("right").join("a.txt"), right).unwrap();
    let mut window = window.restart_with(["left", "right"]);
    window.select("a.txt");
    window.press_with(SHIFT, Key::F3);
    let row = |window: &Window, n: usize| {
        let places = window.places_of(&format!("line {n}."));
        assert_eq!(places.len(), 2);
        assert_eq!(places[0].y_range(), places[1].y_range(), "side by side");
        places[0]
    };
    let normal = row(&window, 1);
    for (steps, percent) in [(-30.0, 75), (30.0, 300)] {
        turn(&mut window, normal, steps);
        assert_eq!(zoom(&mut window), percent);
        let (first, second) = (row(&window, 1), row(&window, 2));
        assert!((first.bottom() - second.top()).abs() < 0.01);
        assert!((first.height() - 18.0 * percent as f32 / 100.0).abs() < 0.6);
        // Numbers are next to their lines, and end where these begin.
        let number = window.place_of_drawn("2");
        assert!(second.y_range().contains(number.center().y));
        assert!((number.width() / 7.0 - percent as f32 / 100.0).abs() < 0.1);
        let old = window.place_of("the old line");
        let buttons = window.places_of("Copy to the right");
        assert!(old.y_range().contains(buttons[0].center().y));
        window.picture(&format!("comparing-{percent}"));
    }
    window.press_with(CTRL, Key::Num0);
    assert_eq!(row(&window, 1), normal);
    window.press_with(CTRL, Key::Plus);
    assert_eq!(window.chosen("Size of texts"), "110 %");

    window.click("Hex");
    window.wait("the bytes", |window| window.is_drawn("00000010"));
    let height = |window: &Window| {
        let place = |text| window.place_of_drawn(text).top();
        place("00000010") - place("00000000")
    };
    let normal = height(&window);
    let place = window.place_of_drawn("00000010");
    for _ in 0..3 {
        window.press_with(CTRL, Key::Plus);
    }
    assert_eq!(zoom(&mut window), 175);
    assert!((height(&window) / normal - 175.0 / 110.0).abs() < 0.05);
    window.picture("comparing-bytes");
    turn(&mut window, place, 20.0);
    assert!(window.is_drawn("00000004") && !window.is_drawn("00000002"));
    let places = window.places_of("6c 69 6e 65  line");
    assert!(
        places.iter().all(|place| place.right() < 1180.0),
        "{places:?}"
    );
    window.picture("comparing-bytes-300");
}

/// How large the interface is, in percent, in the settings and on the screen.
fn interface(window: &mut Window) -> u32 {
    let settings = &window.app().settings;
    assert_eq!(settings.text_zoom, 1.0);
    let zoom = settings.zoom;
    assert_eq!(window.zoom_factor(), zoom);
    (zoom * 100.0).round() as u32
}

#[test]
fn the_interface_goes_through_the_steps_of_the_settings() {
    let mut window = Window::new(&[("a.txt", "one")]);
    let steps = [75, 90, 100, 110, 125, 150, 175, 200];
    for _ in 0..3 {
        window.press_with(CTRL, Key::Minus);
    }
    for step in steps {
        assert_eq!(interface(&mut window), step);
        window.press_with(CTRL, Key::Plus);
    }
    assert_eq!(interface(&mut window), 200, "it stops at the end");
    for step in steps.into_iter().rev() {
        assert_eq!(interface(&mut window), step);
        window.press_with(CTRL, Key::Minus);
    }
    window.press_with(CTRL, Key::Num0);
    assert_eq!(interface(&mut window), 100);

    // The settings have the same steps, and the keys work there, too.
    window.press_with(CTRL, Key::Comma);
    window.press_with(CTRL, Key::Equals);
    assert_eq!(window.chosen("Size"), "110 %");
    // Clicks of tests only meet their target at 100 %.
    window.press_with(CTRL, Key::Num0);
    window.click_combo("Size");
    window.picture("settings-zoom");
    window.click("175 %");
    assert_eq!(interface(&mut window), 175);
    let mut window = window.restart();
    assert_eq!(interface(&mut window), 175);
}

#[test]
fn a_zoom_of_an_older_version_becomes_the_nearest_step() {
    for (old, new) in [(1.3, 125), (0.5, 75), (3.0, 200), (1.4, 150)] {
        let settings = Settings {
            zoom: old,
            ..Settings::default()
        };
        let mut window = Window::with_settings(&[], settings);
        assert_eq!(interface(&mut window), new);
    }
}

#[test]
fn the_keys_for_the_zoom_are_in_the_list() {
    let mut window = Window::new(&[]);
    window.press(Key::F1);
    window.type_text("size of");
    assert!(window.has("Size of everything"));
    assert!(window.has("Size of texts in files"));
    assert_eq!(window.places_of("Ctrl+0").len(), 2);
    assert_eq!(window.places_of("Ctrl+wheel").len(), 1);
    window.picture("keys-fixed");
    window.press_with(CTRL, Key::A);
    window.type_text("wheel");
    assert!(!window.has("Size of everything") && window.has("Ctrl+wheel"));
}
