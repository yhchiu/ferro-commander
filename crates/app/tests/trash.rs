//! The page of the trash. In a file of its own because it changes the environment.
#![cfg(target_os = "linux")]

mod common;

use common::{CTRL, Window};
use egui::Key;

#[test]
fn deleted_files_come_back() {
    let data = tempfile::tempdir().unwrap();
    // SAFETY: this is the only test of this program, and it has no threads yet.
    unsafe { std::env::set_var("XDG_DATA_HOME", data.path()) };
    let files = [("a.txt", "aaa"), ("b.txt", "bbb"), ("docs/x", "x")];
    let mut window = Window::new(&files);
    window.choose("Go", "Trash");
    assert!(window.has("The trash is empty"), "{}", window.text());
    assert!(!window.is_enabled("Empty trash"));
    window.press(Key::Escape);

    for name in ["docs", "a.txt", "b.txt"] {
        window.select(name);
        window.press(Key::F8);
        window.press(Key::Enter);
        window.settle();
    }
    assert!(!window.names(0).iter().any(|name| name == "docs"));
    window.click("Trash");
    assert!(window.has("3 items"), "{}", window.text());
    let folder = window.path("left");
    let row = |name: &str| format!("{name}, {}", folder.display());
    window.picture("trash");

    // All of them were deleted in the same second or not, so the order may differ.
    window.click(&row("a.txt"));
    window.press(Key::Enter);
    window.settle();
    assert_eq!(window.read("left/a.txt"), "aaa");
    assert!(window.has("2 items") && !window.has(&row("a.txt")));

    window.click(&row("b.txt"));
    window.press(Key::Delete);
    assert!(window.has("Delete “b.txt” permanently?"));
    window.press(Key::Enter);
    window.settle();
    assert!(!window.has(&row("b.txt")) && window.has(&row("docs")));

    // It says so if something else is there now.
    std::fs::create_dir(window.path("left/docs")).unwrap();
    std::fs::write(window.path("left/docs/x"), "new").unwrap();
    window.click(&row("docs"));
    window.harness_press(Key::Enter);
    window.wait("a question", |window| window.has("“x” exists already"));
    window.harness_answer("Skip");
    window.settle();
    assert_eq!(window.read("left/docs/x"), "new");
    assert!(window.has(&row("docs")));

    window.click("Empty trash");
    window.picture("empty-trash");
    window.answer("Delete");
    window.settle();
    assert!(window.has("The trash is empty"), "{}", window.text());
    let left = std::fs::read_dir(data.path().join("Trash/files")).unwrap();
    assert_eq!(left.count(), 0);

    // The panes know about it, too.
    window.press(Key::Escape);
    window.press_with(CTRL, Key::R);
    assert!(window.names(0).iter().any(|name| name == "a.txt"));
}
