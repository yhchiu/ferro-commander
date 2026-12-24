//! Synchronising two folders.

mod common;

use common::{CTRL, CTRL_SHIFT, SHIFT, Window};
use egui::Key;
use ferro_vfs::{LocalFs, MetaChange, Vfs};
use std::fs;

/// Two folders, with files that are older or newer than others.
fn window(files: &[(&str, &str)]) -> Window {
    let window = Window::new(&[]);
    for (name, content) in files {
        let file = window.path(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
        let seconds = match name.rsplit('/').next().unwrap() {
            "newer.txt" if name.starts_with("left") => 3_000_000,
            "older.txt" if name.starts_with("right") => 3_000_000,
            _ => 2_000_000,
        };
        let change = MetaChange {
            modified: Some(seconds * 1000),
            ..MetaChange::default()
        };
        let path = LocalFs::from_native(&window.path(name));
        LocalFs.set_meta(&path, &change).unwrap();
    }
    window
}

const FILES: &[(&str, &str)] = &[
    ("left/newer.txt", "left"),
    ("left/older.txt", "left"),
    ("left/same.txt", "1"),
    ("left/docs/only left.txt", "1"),
    ("right/newer.txt", "right"),
    ("right/older.txt", "right"),
    ("right/same.txt", "1"),
    ("right/only right.txt", "1"),
];

/// The files of a folder, with their contents.
fn contents(window: &Window, folder: &str) -> Vec<String> {
    fn collect(folder: &std::path::Path, prefix: &str, list: &mut Vec<String>) {
        for item in fs::read_dir(folder).unwrap() {
            let item = item.unwrap();
            let name = format!("{prefix}{}", item.file_name().to_str().unwrap());
            if item.file_type().unwrap().is_dir() {
                collect(&item.path(), &format!("{name}/"), list);
            } else {
                let text = fs::read_to_string(item.path()).unwrap();
                list.push(format!("{name}={text}"));
            }
        }
    }
    let mut list = Vec::new();
    collect(&window.path(folder), "", &mut list);
    list.sort();
    list
}

#[test]
fn folders_become_the_same_in_both_directions() {
    let mut window = window(FILES);
    window.press_with(CTRL_SHIFT, Key::S);
    assert!(
        window.has("newer.txt: newer on the left"),
        "{}",
        window.text()
    );
    assert!(window.has("newer.txt: Copy to the right"));
    assert!(window.has("older.txt: Copy to the left"));
    assert!(window.has("docs/only left.txt: Copy to the right"));
    assert!(window.has("only right.txt: Copy to the left"));
    assert!(!window.has("same.txt: same"));
    window.picture("sync");
    window.click("Show what is the same");
    assert!(window.has("same.txt: same"));

    // Nothing happens before the user has agreed.
    window.click("Synchronise…");
    assert!(window.has("Synchronise the folders now?"));
    window.picture("sync-question");
    window.press(Key::Escape);
    assert_eq!(contents(&window, "right").len(), 4);
    window.press_with(CTRL, Key::Enter);
    window.answer("Synchronise");
    window.settle();
    let expected = [
        "docs/only left.txt=1",
        "newer.txt=left",
        "older.txt=right",
        "only right.txt=1",
        "same.txt=1",
    ];
    assert_eq!(contents(&window, "left"), expected);
    assert_eq!(contents(&window, "right"), expected);
    assert!(window.has("The folders are synchronised"));
    assert!(window.names(0).contains(&"only right.txt".to_owned()));

    window.press_with(CTRL_SHIFT, Key::S);
    assert!(window.has("Both folders have the same files"));
    assert!(!window.is_enabled("Synchronise…"));
}

#[test]
fn one_side_is_updated_or_mirrored() {
    let mut window = window(FILES);
    window.press_with(CTRL_SHIFT, Key::S);
    window.click_combo("Direction");
    window.click("Update the right side");
    assert!(window.has("only right.txt: Leave as it is"));
    assert!(window.has("older.txt: Leave as it is"));
    assert!(window.has("newer.txt: Copy to the right"));
    window.click_combo("Direction");
    window.click("Make right like left");
    assert!(window.has("only right.txt: Delete on the right"));
    assert!(window.has("older.txt: Copy to the right"));
    window.click("Synchronise…");
    assert!(window.has("Deleted in it: 1"), "{}", window.text());
    // The files of a test do not belong into the trash.
    window.click("Move files of this computer to the trash");
    assert!(window.has("This cannot be undone."));
    window.picture("sync-mirror");
    window.answer("Synchronise");
    window.settle();
    assert_eq!(contents(&window, "right"), contents(&window, "left"));
    assert_eq!(contents(&window, "left").len(), 4);
}

#[test]
fn every_item_can_be_decided_differently() {
    let mut window = window(FILES);
    window.press_with(CTRL_SHIFT, Key::S);
    // The first row is the folder, and what is in it follows.
    window.press(Key::Backspace);
    assert!(window.has("docs/only left.txt: Leave as it is"));
    assert!(window.has("docs: Leave as it is"));
    // A file needs its folder.
    window.click("docs/only left.txt: Leave as it is");
    assert!(window.has("docs/only left.txt: Copy to the right"));
    assert!(window.has("docs: Copy to the right"));
    window.press(Key::ArrowDown);
    window.press(Key::ArrowLeft);
    assert!(window.has("newer.txt: Copy to the left"));
    // There are two versions of this file, and one of the other.
    window.press(Key::F3);
    assert!(window.has("Compare files") && window.has("1 difference"));
    window.press(Key::Escape);
    // Two files at once.
    window.press(Key::ArrowDown);
    window.press_with(SHIFT, Key::ArrowDown);
    window.press(Key::Delete);
    assert!(window.has("only right.txt: Delete on the right"));
    assert!(window.has("older.txt: Copy to the left"), "it cannot go");
    window.press(Key::Backspace);
    assert!(window.has("older.txt: Leave as it is"));
    assert!(window.has("only right.txt: Leave as it is"));
    window.press_with(CTRL, Key::Enter);
    window.answer("Synchronise");
    window.settle();
    assert_eq!(window.read("left/newer.txt"), "right");
    assert_eq!(window.read("left/older.txt"), "left");
    assert_eq!(window.read("right/docs/only left.txt"), "1");
    assert!(!window.path("left/only right.txt").exists());
}

#[test]
fn what_is_compared_can_be_chosen() {
    let mut window = window(&[
        ("left/a.txt", "one"),
        ("left/b.jpg", "1"),
        ("right/a.txt", "two"),
        ("right/target/c.txt", "1"),
    ]);
    window.press_with(CTRL_SHIFT, Key::S);
    // The size and the time are the same.
    assert!(!window.has("a.txt: same"));
    assert!(window.has("target/c.txt: Copy to the left"));
    window.click("Compare contents");
    window.click("Compare again");
    assert!(window.has("a.txt: different, but none is newer"));
    assert!(window.has("a.txt: Leave as it is"));
    window.click_field("Files | what to leave out");
    window.type_text("*.txt|target");
    window.press(Key::Enter);
    assert!(!window.has("target/c.txt: Copy to the left"));
    assert!(!window.has("b.jpg: Copy to the right"));
    assert!(
        window.has("Nothing to do  ·  2 left out"),
        "{}",
        window.text()
    );
}

#[test]
fn folders_in_each_other_cannot_be_synchronised() {
    let window = Window::new(&[("a/b/c.txt", "1")]);
    let mut window = window.restart_with(["left", "left/a"]);
    window.press_with(CTRL_SHIFT, Key::S);
    let text = "One of the folders is in the other one, or both are the same.";
    assert!(window.has(text), "{}", window.text());
    assert!(!window.is_enabled("Synchronise…"));
    window.press(Key::Escape);
    assert_eq!(window.names(0), ["a"]);
}
