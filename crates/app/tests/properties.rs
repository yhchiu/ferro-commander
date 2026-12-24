//! The dialog that shows what is known about files, and changes their attributes.

mod common;

use common::{ALT, CTRL, Window};
use egui::Key;
use ferro_vfs::{LocalFs, MetaChange, Vfs};

const FILES: &[(&str, &str)] = &[
    ("folder/deep/x.txt", "x"),
    ("folder/y.txt", "y"),
    ("a.txt", "new a"),
    ("b.txt", "new b"),
];

const INSIDE: &str = "Also change everything in the folders";

fn modified(window: &Window, name: &str) -> i64 {
    let path = LocalFs::from_native(&window.path(name));
    LocalFs.stat(&path).unwrap().modified.unwrap()
}

fn local_time(milliseconds: i64) -> String {
    let time = jiff::Timestamp::from_millisecond(milliseconds).unwrap();
    let time = time.to_zoned_datetime(jiff::tz::TimeZone::system());
    time.strftime("%Y-%m-%d %H:%M:%S").to_string()
}

/// Chooses these items and opens the dialog.
fn open(window: &mut Window, names: &[&str]) {
    window.press_with(CTRL, Key::R);
    for name in names {
        window.select(name);
        if names.len() > 1 {
            window.press(Key::Insert);
        }
    }
    window.press_with(ALT, Key::Enter);
}

#[cfg(unix)]
mod permissions {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn set(window: &Window, modes: &[(&str, u32)]) {
        for (name, mode) in modes {
            let path = window.path(&format!("left/{name}"));
            std::fs::set_permissions(path, PermissionsExt::from_mode(*mode)).unwrap();
        }
    }

    fn modes(window: &Window, names: &[&str]) -> Vec<String> {
        let mode = |name: &&str| {
            let meta = std::fs::metadata(window.path(&format!("left/{name}")));
            format!("{:o}", meta.unwrap().permissions().mode() & 0o7777)
        };
        names.iter().map(mode).collect()
    }

    #[test]
    fn those_of_one_file_are_shown_and_changed() {
        let mut window = Window::new(FILES);
        set(&window, &[("a.txt", 0o644)]);
        open(&mut window, &["a.txt"]);
        assert!(window.has("5 B (5 bytes)"), "{}", window.text());
        assert!(window.has("rw-r--r--") && !window.has("Apply"));
        window.click("Owner: Execute");
        assert!(window.has("rwxr--r--"));
        // Back to what it was, there is nothing to do.
        window.click("Owner: Execute");
        assert!(!window.has("Apply"), "{}", window.text());
        window.click("Owner: Execute");
        window.picture("properties");
        window.answer("Apply");
        assert_eq!(modes(&window, &["a.txt"]), ["744"]);
    }

    #[test]
    fn several_files_change_together() {
        let mut window = Window::new(FILES);
        set(&window, &[("a.txt", 0o754), ("b.txt", 0o600)]);
        open(&mut window, &["a.txt", "b.txt"]);
        assert!(window.has("2 items"), "{}", window.text());
        assert!(window.is_checked("Owner: Read") && !window.is_checked("Group: Read"));
        window.click("Group: Read");
        window.click("Others: Read");
        window.click("Others: Read");
        window.picture("properties-many");
        window.answer("Apply");
        // The rest is as different as before.
        assert_eq!(modes(&window, &["a.txt", "b.txt"]), ["750", "640"]);
    }

    #[test]
    fn a_number_is_enough_for_everything_in_a_folder() {
        let mut window = Window::new(FILES);
        let names = ["folder", "folder/deep", "folder/y.txt", "folder/deep/x.txt"];
        set(&window, &[(names[0], 0o755), (names[1], 0o755)]);
        set(&window, &[(names[2], 0o644), (names[3], 0o755)]);
        open(&mut window, &["folder"]);
        window.click(INSIDE);
        assert!(!window.is_checked("Owner: Read"), "{}", window.text());
        window.click_combo("What changes");
        window.click("Only files");
        window.click_field("As a number");
        window.type_text("99");
        assert!(window.has("Permissions are three or four digits from 0 to 7."));
        assert!(!window.is_enabled("Apply"));
        window.press_with(CTRL, Key::A);
        window.type_text("2600");
        assert!(window.is_checked("Set group ID") && window.is_checked("Owner: Write"));
        window.picture("properties-folder");
        window.press(Key::Enter);
        assert_eq!(modes(&window, &names), ["755", "755", "2600", "2600"]);
    }
}

#[test]
fn times_are_typed() {
    let mut window = Window::new(FILES);
    open(&mut window, &["a.txt", "folder"]);
    window.click_field("Modified");
    window.press_with(CTRL, Key::A);
    window.type_text("tomorrow");
    let complaint = "The time has to look like 2026-12-31 23:59:00.";
    assert!(window.has(complaint), "{}", window.text());
    assert!(!window.is_enabled("Apply"));
    window.press_with(CTRL, Key::A);
    window.type_text("2001-02-03 04:05");
    assert!(!window.has(complaint));
    window.answer("Apply");
    let time = modified(&window, "left/a.txt");
    assert_eq!(local_time(time), "2001-02-03 04:05:00");
    assert_eq!(modified(&window, "left/folder"), time);
    assert_ne!(modified(&window, "left/folder/y.txt"), time);

    open(&mut window, &["folder"]);
    window.click(INSIDE);
    window.click("Set to now");
    window.answer("Apply");
    assert!(modified(&window, "left/folder") > time);
    let inside = modified(&window, "left/folder/deep/x.txt");
    assert_eq!(modified(&window, "left/folder"), inside);
}

#[test]
fn what_cannot_be_changed_is_reported() {
    let mut window = Window::new(FILES);
    open(&mut window, &["a.txt", "b.txt"]);
    std::fs::remove_file(window.path("left/b.txt")).unwrap();
    window.click_field("Modified");
    window.press_with(CTRL, Key::A);
    window.type_text("2001-02-03");
    window.answer("Apply");
    assert!(window.has("Not everything could be changed"));
    assert!(window.has("1 of 2 items are as before:"));
    assert!(window.text().contains("b.txt: "), "{}", window.text());
    window.picture("properties-report");
    let time = modified(&window, "left/a.txt");
    assert!(local_time(time).starts_with("2001-02-03 00:00"));
}

#[test]
#[cfg(windows)]
fn windows_marks_are_changed() {
    let mut window = Window::new(FILES);
    let place = |window: &Window, name: &str| LocalFs::from_native(&window.path(name));
    let marks = |window: &Window, name: &str| {
        let entry = LocalFs.stat(&place(window, name)).unwrap();
        (entry.readonly, entry.hidden)
    };
    let change = MetaChange {
        readonly: Some(true),
        ..MetaChange::default()
    };
    LocalFs
        .set_meta(&place(&window, "left/a.txt"), &change)
        .unwrap();
    open(&mut window, &["a.txt", "b.txt"]);
    window.click("Read-only");
    window.click("Hidden");
    window.answer("Apply");
    assert_eq!(marks(&window, "left/a.txt"), (true, true));
    assert_eq!(marks(&window, "left/b.txt"), (true, true));

    // Only files can be read-only.
    open(&mut window, &["folder"]);
    assert!(!window.is_enabled("Read-only"));
    window.click(INSIDE);
    window.click("Read-only");
    window.answer("Apply");
    assert_eq!(marks(&window, "left/folder/deep/x.txt"), (true, false));
}

#[test]
#[cfg(unix)]
fn links_are_not_changed() {
    let mut window = Window::new(FILES);
    std::os::unix::fs::symlink("a.txt", window.path("left/link.txt")).unwrap();
    open(&mut window, &["link.txt"]);
    assert!(window.has("Link to a.txt"), "{}", window.text());
    assert!(!window.has("Set to now") && !window.has("Owner: Read"));
    window.click("Close");
    let before = modified(&window, "left/a.txt");
    let change = MetaChange {
        modified: Some(before - 5_000_000),
        ..MetaChange::default()
    };
    let other = LocalFs::from_native(&window.path("left/b.txt"));
    LocalFs.set_meta(&other, &change).unwrap();
    open(&mut window, &["b.txt", "link.txt"]);
    assert!(window.has("Links stay as they are."));
    window.click("Set to now");
    window.answer("Apply");
    assert_eq!(modified(&window, "left/a.txt"), before);
    assert_ne!(modified(&window, "left/b.txt"), before - 5_000_000);
}
