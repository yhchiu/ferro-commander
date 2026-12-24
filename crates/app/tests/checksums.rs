//! Checksums of files.

mod common;

use common::{CTRL, Window};
use egui::Key;

const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

#[test]
fn checksums_are_saved_and_verified() {
    let mut window = Window::new(&[("a.txt", "abc"), ("docs/b.txt", "abc"), ("c", "")]);
    window.press_with(CTRL, Key::A);
    window.choose("Tools", "Checksums…");
    assert!(window.has("Checksums of 3 items"), "{}", window.text());
    window.picture("checksums");
    window.answer("Calculate");
    window.settle();
    assert!(
        window.has(&format!("docs/b.txt: {ABC}")),
        "{}",
        window.text()
    );
    window.picture("checksums-result");
    window.press(Key::Escape);
    let names = window.names(0);
    assert!(names.contains(&"left.sha256".to_owned()), "{names:?}");
    let list = window.read("left/left.sha256");
    assert!(list.contains(&format!("{ABC}  docs/b.txt\n")), "{list}");

    window.press_with(CTRL, Key::D);
    window.select("left.sha256");
    window.choose("Tools", "Verify checksums");
    window.settle();
    assert!(window.has("All 3 files are intact"), "{}", window.text());

    std::fs::write(window.path("left/a.txt"), "abd").unwrap();
    std::fs::remove_file(window.path("left/docs/b.txt")).unwrap();
    window.choose("Tools", "Verify checksums");
    window.settle();
    assert!(window.has("Errors in “left.sha256”"), "{}", window.text());
    assert!(window.has("2 things are not as they should be:"));
    let text = window.text();
    assert!(text.contains("a.txt: The data is damaged."), "{text}");
    assert!(
        text.contains("docs/b.txt: The file or folder does not exist."),
        "{text}"
    );
    window.picture("checksums-wrong");
}

#[test]
fn the_ending_follows_the_algorithm() {
    let mut window = Window::new(&[("a.txt", "abc"), ("b.txt", "abc")]);
    window.press_with(CTRL, Key::A);
    window.choose("Tools", "Checksums…");
    window.click_combo("Algorithm");
    window.click("CRC-32");
    assert!(window.text().contains("left.sfv"), "{}", window.text());
    window.click("One file next to each of them");
    assert!(!window.text().contains("left.sfv"));
    window.answer("Calculate");
    window.settle();
    assert_eq!(window.read("left/a.txt.sfv"), "a.txt 352441C2\n");
    assert_eq!(window.read("left/b.txt.sfv"), "b.txt 352441C2\n");
    assert!(window.has("Saved next to each file"));
}

#[test]
fn a_file_is_compared_with_a_checksum_of_the_user() {
    let mut window = Window::new(&[("a.txt", "abc"), ("list", &format!("{ABC}  a.txt"))]);
    window.select("a.txt");
    window.choose("Tools", "Verify checksums");
    window.type_text("nonsense");
    assert!(window.has("This is no checksum of a known kind."));
    assert!(!window.is_enabled("Verify"));
    window.press_with(CTRL, Key::A);
    window.type_text(ABC);
    assert!(window.has("SHA-256 / BLAKE3"), "{}", window.text());
    window.picture("checksum-verify");
    window.press(Key::Enter);
    window.settle();
    assert!(window.has("“a.txt” is intact"), "{}", window.text());

    window.choose("Tools", "Verify checksums");
    window.type_text(&ABC.replace('b', "c"));
    window.press(Key::Enter);
    window.settle();
    let text = window.text();
    assert!(
        text.contains(&format!("checksum is {ABC} instead")),
        "{text}"
    );
    window.press(Key::Escape);

    // The name of a list need not tell that it is one.
    window.select("list");
    window.choose("Tools", "Verify checksums");
    window.click("This file has checksums of others");
    window.settle();
    assert!(window.has("All 1 files are intact"), "{}", window.text());
}
