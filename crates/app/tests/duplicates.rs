//! Finding files that are there more than once.

mod common;

use common::{CTRL, SHIFT, Window};
use egui::Key;
use ferro_vfs::{LocalFs, MetaChange, Vfs};

fn window() -> Window {
    let files = [
        ("a.txt", "the same"),
        ("copies/b.txt", "the same"),
        ("copies/deep/a.txt", "the same"),
        ("copies/c.txt", "8 others"),
        ("docs/large", "this one is larger"),
        ("large", "this one is larger"),
    ];
    let window = Window::new(&files);
    for (index, (name, _)) in files.iter().enumerate() {
        let change = MetaChange {
            modified: Some(2_000_000_000 + index as i64 * 60_000),
            ..MetaChange::default()
        };
        let path = LocalFs::from_native(&window.path(&format!("left/{name}")));
        LocalFs.set_meta(&path, &change).unwrap();
    }
    window
}

#[test]
fn duplicates_are_found_marked_and_deleted() {
    let mut window = window();
    window.choose("Tools", "Find duplicates");
    window.press(Key::Enter);
    window.settle();
    let text = window.text();
    assert!(
        window.has("2 files of 18 B") && window.has("3 files of 8 B"),
        "{text}"
    );
    assert!(!window.has("copies/c.txt"));
    assert!(window.has("2 groups, 34 B could be freed"), "{text}");
    window.click("Mark");
    window.click("All but the newest of each group");
    assert!(window.has("3 marked (34 B)"), "{}", window.text());
    let marked = |window: &Window| {
        let names = [
            "docs/large",
            "large",
            "a.txt",
            "copies/b.txt",
            "copies/deep/a.txt",
        ];
        names.map(|name| window.is_checked(name))
    };
    assert_eq!(marked(&window), [true, false, true, true, false]);
    window.picture("duplicates");
    window.click("Mark");
    window.click("All but the oldest of each group");
    assert_eq!(marked(&window), [false, true, false, true, true]);
    window.click("Mark");
    window.click("All but the first of each group");
    assert_eq!(marked(&window), [true, false, false, true, true]);

    window.click("Show in pane");
    assert_eq!(window.names(0).len(), 5);
    // The marks go along, so only the first ones stay.
    window.press_with(SHIFT, Key::Delete);
    window.press(Key::Enter);
    window.settle();
    assert_eq!(window.names(0), ["a.txt", "large"]);
    assert_eq!(window.read("left/copies/c.txt"), "8 others");
    assert!(window.path("left/a.txt").exists() && window.path("left/large").exists());
}

#[test]
fn files_are_marked_one_by_one() {
    let mut window = window();
    window.choose("Tools", "Find duplicates");
    window.click_field("Not smaller than");
    window.type_text("nonsense");
    assert!(window.text().contains("Write sizes like"));
    assert!(!window.is_enabled("Search"));
    window.press_with(CTRL, Key::A);
    window.type_text("5");
    window.click("Only with the same name");
    window.click("Search");
    window.settle();
    assert!(window.has("2 files of 8 B"), "{}", window.text());
    assert!(!window.has("copies/b.txt"));
    // The list starts with the larger files.
    window.press(Key::ArrowDown);
    window.press(Key::Space);
    window.press(Key::Space);
    assert!(window.is_checked("docs/large") && window.is_checked("large"));
    assert!(window.has("2 marked (36 B)"), "{}", window.text());
    window.press_with(SHIFT, Key::ArrowUp);
    window.press_with(SHIFT, Key::ArrowUp);
    window.press(Key::Space);
    assert!(!window.is_checked("large"));
    window.click("a.txt");
    window.press(Key::F3);
    assert!(window.text().contains("the same"), "{}", window.text());
    window.press(Key::Escape);
    window.press(Key::Enter);
    assert_eq!(window.cursor(), "a.txt");
}

#[test]
fn a_folder_without_duplicates() {
    let mut window = Window::new(&[("a", "1"), ("b", "2")]);
    window.choose("Tools", "Find duplicates");
    assert!(window.text().contains("Empty files are left out."));
    window.press(Key::Enter);
    window.settle();
    assert!(window.has("There are no duplicates"), "{}", window.text());
    window.press(Key::Escape);
    assert_eq!(window.names(0), ["a", "b"]);
}
