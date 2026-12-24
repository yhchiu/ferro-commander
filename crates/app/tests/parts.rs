//! Cutting files into parts, and putting them together again.

mod common;

use common::{CTRL, Window};
use egui::Key;

#[test]
fn a_file_is_cut_and_put_together_again() {
    let text: String = (0..700).map(|number| format!("{number:07}\n")).collect();
    let mut window = Window::new(&[("film.txt", text.as_str()), ("docs/x", "")]);
    window.select("film.txt");
    window.choose("Tools", "Split…");
    assert!(window.has("Split “film.txt”"), "{}", window.text());
    // It would be a single part.
    assert!(window.has("This is not larger than one part."));
    assert!(!window.is_enabled("Split"));
    window.click_combo("Size of a part");
    window.picture("split-sizes");
    window.click("Other…");
    window.click_field("Bytes, or with a unit");
    window.type_text("2x");
    assert!(window.has("For example 50 MB or 1.5 GB"));
    window.press(Key::Backspace);
    window.type_text(" KB");
    assert!(window.has("3 parts"), "{}", window.text());
    window.picture("split");
    window.press(Key::Enter);
    window.settle();
    let names = window.names(1);
    let parts = [
        "film.txt.001",
        "film.txt.002",
        "film.txt.003",
        "film.txt.crc",
    ];
    assert!(
        parts
            .iter()
            .all(|part| names.iter().any(|name| name == part)),
        "{names:?}"
    );

    // All that is chosen belongs to the same file.
    window.press(Key::Tab);
    window.press_with(CTRL, Key::A);
    window.choose("Tools", "Combine parts…");
    assert!(
        window.has("Combine the parts of “film.txt”"),
        "{}",
        window.text()
    );
    window.picture("combine");
    std::fs::remove_file(window.path("left/film.txt")).unwrap();
    window.answer("Combine");
    window.settle();
    assert_eq!(window.read("left/film.txt"), text);

    // One part is enough. An old file is only replaced if the user wants that.
    window.select("film.txt.002");
    window.choose("Tools", "Combine parts…");
    window.harness_press(Key::Enter);
    window.wait("a question", |w| w.has("“film.txt” exists already"));
    window.picture("combine-exists");
    window.click("Skip");
    assert_eq!(window.read("left/film.txt"), text);
}

#[test]
fn other_files_are_no_parts() {
    let mut window = Window::new(&[("a.txt", "abc"), ("docs/b", "")]);
    window.select("a.txt");
    window.choose("Tools", "Combine parts…");
    assert!(
        window.has("No part of a file is chosen"),
        "{}",
        window.text()
    );
    window.select("docs");
    window.choose("Tools", "Split…");
    assert!(window.has("No file is chosen"));
}
