//! Tests about selecting and copying what the viewer shows.

mod common;

use common::Window;
use egui::{Event, Key, Modifiers, Pos2, Rect, vec2};
use encoding_rs::BIG5;
use std::{
    fs,
    io::{Seek, SeekFrom, Write},
};

const CTRL: Modifiers = Modifiers::COMMAND;
const SHIFT: Modifiers = Modifiers::SHIFT;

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

/// Where a character of a row begins. All characters are as wide as the first ones.
fn at(row: Rect, character: usize, count: usize) -> Pos2 {
    row.left_center() + vec2(row.width() * character as f32 / count as f32, 0.0)
}

/// What is copied now.
fn copied(window: &mut Window) -> String {
    window.clipboard.clear();
    window.event(Event::Copy);
    window.clipboard.clone()
}

#[test]
fn text_is_selected_with_the_mouse() {
    let text = "one two_2 three\r\n\ta 中文 b\n\nlast line";
    let mut window = open("a.txt", text.as_bytes());
    let (first, last) = (
        window.place_of("one two_2 three"),
        window.place_of("last line"),
    );
    assert_eq!(copied(&mut window), "", "nothing is selected");
    window.drag_at(at(first, 4, 15), at(first, 9, 15));
    assert_eq!(copied(&mut window), "two_2");
    window.drag_at(at(first, 9, 15), at(first, 4, 15));
    assert_eq!(copied(&mut window), "two_2", "it works backwards");
    window.drag_at(at(first, 10, 15), at(last, 4, 9));
    assert_eq!(copied(&mut window), "three\r\n\ta 中文 b\n\nlast");
    window.picture("viewer-selection");
    window.clicks_at(SHIFT, at(first, 13, 15), 1);
    assert_eq!(copied(&mut window), "thr", "it goes on from where it began");

    window.double_click_at(at(first, 6, 15));
    assert_eq!(copied(&mut window), "two_2");
    window.clicks_at(Modifiers::NONE, at(first, 6, 15), 3);
    assert_eq!(copied(&mut window), "one two_2 three\r\n");
    let second = window.place_of("    a 中文 b");
    window.drag_at(
        second.left_center(),
        second.right_center() + vec2(50.0, 0.0),
    );
    assert_eq!(copied(&mut window), "\ta 中文 b");
    window.press_with(CTRL, Key::A);
    assert_eq!(copied(&mut window), text);
    window.click_at(at(first, 3, 15));
    assert_eq!(copied(&mut window), "", "a click ends it");
    // Below the last line.
    window.drag_at(at(last, 5, 9), last.center() + vec2(300.0, 200.0));
    assert_eq!(copied(&mut window), "line");
}

#[test]
fn the_menu_copies_and_selects() {
    let mut window = open("a.txt", b"one two");
    let row = window.place_of("one two");
    window.right_click_at(at(row, 5, 7));
    assert!(!window.is_offered("Copy") && window.is_offered("Select all"));
    window.click_menu("Select all");
    window.right_click_at(at(row, 5, 7));
    window.click_menu("Copy");
    assert_eq!(window.clipboard, "one two");

    // A click elsewhere or Escape only closes it.
    window.right_click_at(at(row, 5, 7));
    window.click_at(at(row, 1, 7));
    assert!(!window.text().contains(" Select all"));
    assert_eq!(copied(&mut window), "one two");
    window.right_click_at(at(row, 5, 7));
    window.press(Key::Escape);
    assert!(!window.text().contains(" Select all"));
    assert_eq!(copied(&mut window), "one two");
    window.press(Key::Escape);
    assert!(!window.has("one two"), "{}", window.text());
}

#[test]
fn selecting_scrolls_and_scrolling_keeps_what_is_selected() {
    let lines: Vec<_> = (1..=2000).map(|number| format!("line {number}.")).collect();
    let mut window = open("a.txt", lines.join("\n").as_bytes());
    let first = window.place_of("line 1.");
    let below = first.left_center() + vec2(2.0, 5000.0);
    window.hold_at(at(first, 5, 7), below, 10);
    assert!(!window.has("line 1."), "{}", window.text());
    window.drop_at(below);
    let text = copied(&mut window);
    assert!(text.starts_with("1.\nline 2.\n"));
    let count = text.lines().count();
    assert!(count > 200, "{count}");
    window.press(Key::Home);
    assert!(window.has("line 1."));
    assert_eq!(copied(&mut window), text);
    window.press(Key::End);
    assert_eq!(copied(&mut window), text);
    // Back to the beginning.
    let last = window.place_of("line 2000.");
    let above = last.left_center() - vec2(-2.0, 90_000.0);
    window.hold_at(last.right_center(), above, 10);
    window.drop_at(above);
    assert_eq!(copied(&mut window), lines.join("\n"));
}

#[test]
fn broken_lines_are_copied_as_one() {
    let long = "some words in a long line ".repeat(100);
    let text = format!("{long}\nthe end");
    let mut window = open("a.txt", text.as_bytes());
    let end = window.place_of("the end");
    window.clicks_at(Modifiers::NONE, end.left_center() - vec2(0.0, 60.0), 3);
    assert_eq!(copied(&mut window), format!("{long}\n"));

    // What does not fit is reached to the side, too.
    window.press(Key::W);
    let end = window.place_of("the end");
    window.scroll_with(SHIFT, "the end", 4000.0);
    assert!(window.place_of("the end").left() < end.left() - 3000.0);
    let line = end.left_center() + vec2(20.0, -18.0);
    window.double_click_at(line);
    let word = copied(&mut window);
    assert!(["some", "words", "in", "a", "long", "line", " "].contains(&&*word));
}

#[test]
fn other_files_and_encodings_end_what_is_selected() {
    let mut window = Window::new(&[("a.txt", "one"), ("b.txt", "two")]);
    window.select("a.txt");
    window.press(Key::F3);
    window.press_with(CTRL, Key::A);
    assert_eq!(copied(&mut window), "one");
    window.press(Key::ArrowRight);
    assert_eq!(copied(&mut window), "");
    window.press_with(CTRL, Key::A);
    assert_eq!(copied(&mut window), "two");
    window.click_combo("Encoding");
    window.click("UTF-16LE");
    assert_eq!(copied(&mut window), "");

    // Words to look for belong to their field.
    window.press_with(CTRL, Key::F);
    window.type_text("wanted");
    window.press_with(CTRL, Key::A);
    assert_eq!(copied(&mut window), "wanted");
}

#[test]
fn bytes_are_copied_like_on_the_screen() {
    let mut window = open("a.bin", b"\0\x01\x02ELF 0123456789abcdef");
    assert_eq!(copied(&mut window), "");
    window.press_with(CTRL, Key::A);
    let all = "00 01 02 45 4c 46 20 30 31 32 33 34 35 36 37 38\n39 61 62 63 64 65 66";
    assert_eq!(copied(&mut window), all);

    let characters = window.place_of_drawn("···ELF 012345678");
    window.drag_at(at(characters, 2, 16), at(characters, 8, 16));
    assert_eq!(copied(&mut window), "·ELF 0");
    let digits = window.place_of_drawn("00 01 02 45 4c 46 20 30");
    window.picture("viewer-bytes-selection");
    window.drag_at(at(digits, 6, 23), digits.left_bottom() + vec2(1.0, 10.0));
    let part = "02 45 4c 46 20 30 31 32 33 34 35 36 37 38";
    assert_eq!(copied(&mut window), part);
    window.double_click_at(at(digits, 13, 23));
    assert_eq!(copied(&mut window), "4c");
    window.clicks_at(Modifiers::NONE, digits.center(), 3);
    assert_eq!(copied(&mut window), all.lines().next().unwrap());
    // The text is another matter.
    window.press(Key::Num1);
    assert_eq!(copied(&mut window), "");
}

#[test]
fn too_much_is_not_copied() {
    let limit = 8 << 20;
    let mut window = open("a.txt", "x".repeat(limit).as_bytes());
    window.press_with(CTRL, Key::A);
    assert_eq!(copied(&mut window).len(), limit);
    window.press(Key::Escape);

    let text = "one\n".repeat(limit / 4) + "end";
    fs::write(window.path("left/b.txt"), &text).unwrap();
    show(&mut window, "b.txt");
    window.press_with(CTRL, Key::A);
    assert!(window.text().contains("At most 8 MB"), "{}", window.text());
    assert_eq!(copied(&mut window), "");
    let first = window.places_of("one")[0];
    window.click_at(first.left_center());
    window.press(Key::End);
    let last = window.place_of("end");
    window.clicks_at(SHIFT, last.right_center(), 1);
    window.right_click_at(last.center());
    assert!(!window.is_offered("Copy") && !window.is_offered("Select all"));
    window.picture("viewer-too-much");
    window.press(Key::Escape);
    assert_eq!(copied(&mut window), "");
    // A bit less is fine.
    window.clicks_at(SHIFT, last.left_center(), 1);
    assert_eq!(copied(&mut window).len(), limit);
}

#[test]
fn long_texts_are_copied_without_being_in_memory() {
    let mut text = String::new();
    for line in 1..=700_000 {
        text += &format!("line {line} of a text that is longer than 32 MB, 中文\r\n");
    }
    assert!(text.len() > 32 << 20);
    let mut window = open("a.log", text.as_bytes());
    let row = "line 1 of a text that is longer than 32 MB, 中文";
    let first = window.place_of(row);
    window.double_click_at(first.right_center() - vec2(4.0, 0.0));
    assert_eq!(copied(&mut window), "中文");
    window.clicks_at(Modifiers::NONE, first.center(), 3);
    assert_eq!(copied(&mut window), format!("{row}\r\n"));
    window.picture("viewer-long-selection");
    window.press_with(CTRL, Key::A);
    assert!(window.text().contains("At most 8 MB"), "{}", window.text());

    // Far away from what is in memory.
    let from = first.left_center();
    window.click_at(from);
    window.press_with(CTRL, Key::G);
    window.type_text("140000");
    window.press(Key::Enter);
    let row = window.place_of("line 140000 of a text that is longer than 32 MB, 中文");
    window.clicks_at(SHIFT, row.left_center(), 1);
    let end = text.find("line 140000 ").unwrap();
    let part = copied(&mut window);
    assert_eq!(part.len(), end, "{}", window.text());
    assert!(part == text[..end], "it is the same");

    // Places mean something else now.
    window.click_combo("Encoding");
    window.click("gb18030");
    assert_eq!(copied(&mut window), "");
}

#[test]
fn texts_with_many_lines_are_used_like_others() {
    // Those with more than a million lines are read in parts.
    for lines in [990_000, 1_010_000] {
        let mut text = String::from("用來測試編碼偵測的中文\r\n");
        (2..=lines).for_each(|line| text += &format!("{line}\r\n"));
        text += "這是最後一行";
        let data = BIG5.encode(&text).0;
        let mut window = open("a.log", &data);
        let status = format!("{} lines", lines + 1);
        window.wait("the lines to be counted", |w| w.text().contains(&status));
        assert!(
            window.text().contains("Encoding: Big5"),
            "{}",
            window.text()
        );
        window.press(Key::End);
        assert!(window.has("這是最後一行") && window.is_drawn(&(lines + 1).to_string()));

        window.press_with(CTRL, Key::G);
        window.type_text("700000");
        window.press(Key::Enter);
        window.wait("the line", |w| w.has("700000"));
        window.double_click("700000");
        assert_eq!(copied(&mut window), "700000");
        let row = window.place_of("700001");
        window.clicks_at(SHIFT, row.right_center(), 1);
        assert_eq!(copied(&mut window), "700000\r\n700001");

        window.press_with(CTRL, Key::F);
        window.type_text("1234");
        window.press(Key::Enter);
        window.wait("what is looked for", |w| w.has("712340") || w.has("701234"));
        window.press(Key::Escape);

        window.click_combo("Encoding");
        window.click("gb18030");
        assert!(window.text().contains("Encoding: gb18030"));
        assert_eq!(copied(&mut window), "", "places mean something else now");
        window.press(Key::End);
        let row = format!("{lines}");
        assert!(window.has(&row) && !window.has("這是最後一行"));
    }
}

/// Windows would write all of a large file otherwise, and the drive would have no time for
/// the other tests. Other systems always do this.
#[cfg(windows)]
fn leave_empty_places_out(file: &fs::File) {
    use std::{os::windows::io::AsRawHandle, ptr::null_mut};
    use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_SPARSE};
    let (file, mut length) = (file.as_raw_handle(), 0);
    let (none, nowhere) = (null_mut(), null_mut());
    let is_done = unsafe {
        DeviceIoControl(
            file,
            FSCTL_SET_SPARSE,
            none,
            0,
            nowhere,
            0,
            &mut length,
            null_mut(),
        )
    };
    assert!(is_done != 0, "{}", std::io::Error::last_os_error());
}

#[cfg(not(windows))]
fn leave_empty_places_out(_: &fs::File) {}

#[test]
fn a_little_of_a_huge_file_can_be_copied() {
    let mut window = Window::new(&[]);
    let mut file = fs::File::create(window.path("left/huge")).unwrap();
    leave_empty_places_out(&file);
    file.set_len(5 << 30).unwrap();
    file.seek(SeekFrom::End(0)).unwrap();
    file.write_all(b"the end").unwrap();
    show(&mut window, "huge");
    window.press_with(CTRL, Key::A);
    assert!(window.text().contains("At most 8 MB"), "{}", window.text());
    window.press(Key::End);
    let end = window.place_of_drawn("the end");
    window.right_click_at(end.center());
    assert!(!window.is_offered("Copy") && !window.is_offered("Select all"));
    window.press(Key::Escape);
    window.drag_at(at(end, 4, 7), end.right_center() + vec2(50.0, 0.0));
    assert_eq!(copied(&mut window), "end");
}

/// Such as a log. The lists of Windows are behind as long as it is open.
#[test]
fn what_was_written_after_the_list_is_seen() {
    let mut window = Window::new(&[("a.bin", "one\0")]);
    window.select("a.bin");
    let mut file = fs::File::options();
    let mut file = file.append(true).open(window.path("left/a.bin")).unwrap();
    file.write_all(b"two").unwrap();
    window.press(Key::F3);
    window.press(Key::End);
    assert!(window.is_drawn("one·two"), "{}", window.text());
    window.press_with(CTRL, Key::A);
    assert_eq!(copied(&mut window), "6f 6e 65 00 74 77 6f");
}

#[test]
fn the_quick_view_shares_the_keyboard_with_the_list() {
    let mut window = Window::new(&[("a.txt", "one two"), ("b.txt", "three")]);
    window.select("a.txt");
    window.press_with(Modifiers::COMMAND | SHIFT, Key::Q);
    let row = window.place_of("one two");
    window.double_click_at(at(row, 5, 7));
    assert_eq!(copied(&mut window), "two");
    window.press_with(CTRL, Key::A);
    assert_eq!(copied(&mut window), "one two");
    window.right_click_at(row.center());
    window.click_menu("Copy");
    assert_eq!(window.clipboard, "one two");

    // Other keys are for the list, and with another file all of them are.
    window.press(Key::ArrowDown);
    assert_eq!(window.cursor(), "b.txt");
    assert!(window.has("three"), "{}", window.text());
    assert_eq!(copied(&mut window), "");
    window.press_with(CTRL, Key::A);
    assert_eq!(window.app().panes[0].tab().marked_count(), 2);
}
