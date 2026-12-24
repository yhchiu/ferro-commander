//! Two files side by side.

mod common;

use common::{ALT, SHIFT, Window};
use egui::Key;
use std::{fmt::Write, fs};

/// A window with these files in its left and its right pane.
fn window(left: &[(&str, &[u8])], right: &[(&str, &[u8])]) -> Window {
    let window = Window::new(&[]);
    for (side, files) in [("left", left), ("right", right)] {
        fs::create_dir_all(window.path(side)).unwrap();
        for (name, data) in files {
            fs::write(window.path(side).join(name), data).unwrap();
        }
    }
    window.restart_with(["left", "right"])
}

fn numbered(count: usize, change: impl Fn(usize) -> Option<&'static str>) -> String {
    let mut text = String::new();
    for number in 1..=count {
        match change(number) {
            Some(line) => text.push_str(line),
            None => writeln!(text, "line {number}").unwrap(),
        }
    }
    text
}

#[test]
fn texts_are_shown_side_by_side() {
    let left = numbered(400, |number| match number {
        5 => Some("the old name is here\n"),
        200 => Some("one\ntwo\nthree\n"),
        _ => None,
    });
    let right = numbered(400, |number| match number {
        5 => Some("the new name is here\n"),
        390 => Some(""),
        _ => None,
    });
    let mut window = window(
        &[("notes.txt", left.as_bytes())],
        &[("other", b"x"), ("notes.txt", right.as_bytes())],
    );
    window.select("notes.txt");
    window.press_with(SHIFT, Key::F3);
    let text = window.text();
    assert!(window.has("3 differences") && window.has("1 / 3"), "{text}");
    assert!(window.has("the old name is here") && window.has("the new name is here"));
    assert!(
        window.has("UTF-8 LF | UTF-8 LF  ·  3.43 KB | 3.42 KB"),
        "{text}"
    );
    window.picture("comparing");
    window.press_with(ALT, Key::ArrowDown);
    assert!(window.has("2 / 3") && window.has("two") && window.has("line 200"));
    window.picture("comparing-missing");
    assert!(!window.has("line 2") && !window.has("line 390"));
    window.click("Next difference");
    assert!(window.has("3 / 3") && window.has("line 390"));
    window.press_with(ALT, Key::ArrowDown);
    assert!(window.has("3 / 3"));
    window.press_with(ALT, Key::ArrowUp);
    window.press_with(ALT, Key::ArrowUp);
    assert!(window.has("1 / 3") && window.has("the old name is here"));
    window.press(Key::End);
    assert!(window.has("line 400") && !window.has("the old name is here"));
    window.press(Key::Escape);
    assert_eq!(window.names(1), ["notes.txt", "other"]);
}

#[test]
fn encodings_and_line_ends_are_no_differences() {
    let text = "第一行：這是一份繁體中文文件。\n第二行：用來測試編碼偵測。\n";
    let big5 = encoding_rs::BIG5
        .encode(&text.replace('\n', "\r\n"))
        .0
        .into_owned();
    let mut window = window(
        &[("a.txt", text.as_bytes()), ("b.txt", b"One  word\nx\n")],
        &[("a.txt", &big5), ("b.txt", b"one word\nx\n")],
    );
    window.select("a.txt");
    window.press_with(SHIFT, Key::F3);
    let shown = window.text();
    assert!(
        window.has("The texts are the same, but the files are not"),
        "{shown}"
    );
    assert!(shown.contains("UTF-8 LF | Big5 CRLF"), "{shown}");
    window.press(Key::Num2);
    assert!(!window.has("The files are the same"));
    window.press(Key::Escape);

    window.select("b.txt");
    window.press_with(SHIFT, Key::F3);
    assert!(window.has("1 difference"));
    window.click("Ignore spaces");
    assert!(window.has("1 difference"));
    window.click("Ignore case");
    window.settle();
    assert!(window.has("The texts are the same, but the files are not"));
    window.click("Ignore spaces");
    window.settle();
    assert!(window.has("1 difference"));
}

#[test]
fn other_files_are_compared_byte_by_byte() {
    let left: Vec<u8> = (0..100_000u32).map(|n| (n % 251) as u8).collect();
    let mut right = left.clone();
    right[33] = 0xff;
    right[90_000] = 0xff;
    right.extend(b"end");
    let mut window = window(&[("a", &left), ("b", b"x")], &[("c", &right), ("b", b"x")]);
    window.press(Key::Tab);
    window.select("c");
    window.press(Key::Tab);
    window.select("a");
    window.press_with(SHIFT, Key::F3);
    window.settle();
    assert!(
        window.has("3 differences") && window.has("1 / 3"),
        "{}",
        window.text()
    );
    let row = "20 ff 22 23 24 25 26 27 28 29 2a 2b 2c 2d 2e 2f   ·\"#$%&'()*+,-./";
    assert!(window.has(row), "{}", window.text());
    assert!(!window.is_enabled("Text"));
    window.picture("comparing-bytes");
    window.press_with(ALT, Key::ArrowDown);
    window.press_with(ALT, Key::ArrowDown);
    window.settle();
    assert!(window.text().contains("65 6e 64"), "{}", window.text());
    window.press(Key::Escape);

    window.select("b");
    window.press_with(SHIFT, Key::F3);
    assert!(window.has("The files are the same"));
    window.click("Hex");
    window.settle();
    assert!(window.has("The files are the same"));
}

#[test]
fn the_files_are_the_ones_that_the_user_means() {
    let mut window = window(
        &[("a", b"left a"), ("b", b"left b"), ("c", b"left c")],
        &[("b", b"right b"), ("d", b"right d")],
    );
    let compared = |window: &mut Window| {
        window.press_with(SHIFT, Key::F3);
        let text = window.text();
        let shown = ["left a", "left b", "left c", "right b", "right d"];
        let shown: Vec<_> = shown.into_iter().filter(|&line| window.has(line)).collect();
        assert_eq!(shown.len(), 2, "{text}");
        window.press(Key::Escape);
        shown.join(", ")
    };
    // The cursor of the other pane, unless there is a file with the same name.
    window.press(Key::Tab);
    window.select("b");
    window.press(Key::Tab);
    window.select("a");
    assert_eq!(compared(&mut window), "left a, right b");
    window.select("b");
    window.press(Key::Tab);
    window.select("d");
    assert_eq!(compared(&mut window), "left b, right d");
    window.press(Key::Tab);
    assert_eq!(compared(&mut window), "left b, right b");
    // Marked files come first.
    window.press(Key::Tab);
    window.press(Key::Insert);
    window.press(Key::Tab);
    assert_eq!(compared(&mut window), "left b, right d");
    window.press(Key::Home);
    window.press(Key::ArrowDown);
    window.press(Key::Insert);
    window.press(Key::ArrowDown);
    window.press(Key::Insert);
    assert_eq!(compared(&mut window), "left a, left c");
    window.press(Key::ArrowUp);
    window.press(Key::Insert);
    window.press_with(SHIFT, Key::F3);
    assert!(window.has("Nothing to compare"), "{}", window.text());
}

#[test]
fn a_file_that_was_changed_is_compared_again() {
    let mut window = window(&[("a.txt", b"same\n")], &[("a.txt", b"same\n")]);
    window.select("a.txt");
    window.press_with(SHIFT, Key::F3);
    assert!(window.has("The files are the same"), "{}", window.text());
    fs::write(window.path("right/a.txt"), "same\nmore\n").unwrap();
    window.press_with(common::CTRL, Key::R);
    window.settle();
    assert!(
        window.has("1 difference") && window.has("more"),
        "{}",
        window.text()
    );
    fs::remove_file(window.path("right/a.txt")).unwrap();
    window.press_with(common::CTRL, Key::R);
    window.settle();
    assert!(
        window.text().contains("Cannot open a.txt"),
        "{}",
        window.text()
    );
}

#[test]
fn long_lines_are_scrolled_together() {
    let long = "a long line with many words ".repeat(20_000);
    let left = format!("first\n{long}left end\n\tindented\nthird\n");
    let right = format!("first\n{long}right end\n\tindented\n第三行\n");
    let mut window = window(
        &[("a.txt", left.as_bytes())],
        &[("a.txt", right.as_bytes())],
    );
    window.select("a.txt");
    window.press_with(SHIFT, Key::F3);
    assert!(window.has("2 differences"));
    for _ in 0..4 {
        window.press(Key::ArrowRight);
    }
    window.picture("comparing-long");
}

#[test]
#[cfg(unix)]
fn another_program_can_compare_files() {
    let script = r#"sh -c 'cat "$1" "$2" > "$1.both"' sh"#;
    let mut window = window(&[("a", b"left ")], &[("a", b"right")]);
    window.app().settings.comparer = script.into();
    window.select("a");
    window.press_with(SHIFT, Key::F3);
    let file = window.path("left/a.both");
    window.wait("the program", |_| {
        fs::read_to_string(&file).is_ok_and(|text| text == "left right")
    });
    assert!(window.has("Left pane"));
}
