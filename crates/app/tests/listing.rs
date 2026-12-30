//! Lists of files as text files.

mod common;

use common::{CTRL, Window};
use egui::Key;

/// What is in a list, with the ends and the separator of Linux.
fn list(window: &Window, name: &str) -> Vec<String> {
    let text = window.read(name);
    let text = text.trim_start_matches('\u{FEFF}').replace('\\', "/");
    text.lines().map(str::to_owned).collect()
}

fn write(window: &mut Window) {
    window.answer("Write list");
    window.settle();
}

/// The same when there is a list already.
fn write_again(window: &mut Window, answer: &str) {
    window.harness_answer("Write list");
    window.wait("a question", |w| {
        !w.places_with("exists already").is_empty()
    });
    window.answer(answer);
    window.settle();
}

#[test]
fn everything_in_the_pane_is_listed() {
    let files = [("b.txt", "abc"), ("a 10", ""), ("a 9", ""), ("docs/c", "")];
    let mut window = Window::new(&files);
    window.choose("Tools", "Write list of files…");
    assert!(window.has("Write a list of 4 items"), "{}", window.text());
    window.picture("listing");
    write(&mut window);
    // It is on the other side, and named after the folder.
    assert_eq!(window.names(1), ["left.txt"]);
    let expected = ["docs/", "a 9", "a 10", "b.txt"];
    assert_eq!(list(&window, "right/left.txt"), expected);
    let folder = window.path("right").display().to_string();
    let text = format!("The list is in {folder}. Lines: 4");
    assert!(window.has(&text), "{}", window.text());
    window.picture("listing-end");

    // A filter counts, and there is a question before the old list is gone.
    window.press_with(CTRL, Key::S);
    window.type_text("txt");
    window.press(Key::Enter);
    window.settle();
    window.choose("Tools", "Write list of files…");
    assert!(window.has("Write a list of “b.txt”"), "{}", window.text());
    assert!(!window.has("Subfolders too"));
    write_again(&mut window, "Skip");
    assert_eq!(list(&window, "right/left.txt"), expected);
    window.choose("Tools", "Write list of files…");
    write_again(&mut window, "Overwrite");
    assert_eq!(list(&window, "right/left.txt"), ["b.txt"]);
}

#[test]
fn marked_files_are_listed_with_what_is_known() {
    let files = [("b.txt", "abc"), ("a", ""), ("docs/deep/c", "0123456789")];
    let mut window = Window::new(&files);
    window.select("b.txt");
    window.press(Key::Insert);
    window.select("docs");
    window.press(Key::Insert);
    window.choose("Tools", "Write list of files…");
    assert!(window.has("Write a list of 2 items"), "{}", window.text());
    window.click("Detailed: time, size and attributes as well");
    window.click("Subfolders too");
    window.picture("listing-detailed");
    write(&mut window);
    let lines = list(&window, "right/left.txt");
    let columns: Vec<Vec<_>> = lines
        .iter()
        .map(|line| line.split('\t').collect())
        .collect();
    let names: Vec<_> = columns.iter().map(|line| (line[1], line[3])).collect();
    let expected = [
        ("  ", "docs/"),
        ("  ", "docs/deep/"),
        ("10", "docs/deep/c"),
        (" 3", "b.txt"),
    ];
    assert_eq!(names, expected);
}

#[test]
fn a_list_can_go_into_the_same_folder() {
    let mut window = Window::new(&[("a", ""), ("b", "")]);
    let names = window.path("left/names.txt").display().to_string();
    for is_again in [false, true] {
        window.choose("Tools", "Write list of files…");
        window.press_with(CTRL, Key::A);
        window.type_text(&names);
        match is_again {
            false => write(&mut window),
            true => write_again(&mut window, "Overwrite"),
        }
        // The second time, the list is there already.
        assert_eq!(window.names(0), ["a", "b", "names.txt"]);
        assert_eq!(list(&window, "left/names.txt"), ["a", "b"]);
    }
}

/// Where the list would go.
fn proposal(window: &mut Window) -> String {
    window.choose("Tools", "Write list of files…");
    let place = window.field("Text file");
    window.press(Key::Escape);
    let folder = window.folder.path().display().to_string();
    let place = place.strip_prefix(&folder).expect("a place in the folder");
    place.replace('\\', "/")
}

#[test]
fn lists_go_where_they_can_be_written() {
    let mut window = Window::new(&[("docs/a", ""), ("b", "")]);
    let pack = common::zip(&[("in/x", b"1"), ("y", b"2")]);
    std::fs::write(window.path("right/pack.zip"), pack).unwrap();
    assert_eq!(proposal(&mut window), "/right/left.txt");

    // The other side is an archive.
    window.press(Key::Tab);
    window.press_with(CTRL, Key::R);
    window.select("pack.zip");
    window.press(Key::Enter);
    window.settle();
    // What is in it can be listed, and the name says where it was.
    assert_eq!(proposal(&mut window), "/left/pack.zip.txt");
    window.press(Key::Tab);
    assert_eq!(proposal(&mut window), "/left/left.txt");
}

/// Nobody but the administrator can write into some folders.
#[cfg(unix)]
#[test]
fn a_folder_without_permission_is_not_proposed() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let mut window = Window::new(&[("a", "")]);
    let right = window.path("right");
    fs::set_permissions(&right, PermissionsExt::from_mode(0o555)).unwrap();
    let is_possible = fs::write(right.join("test"), "").is_ok();
    let expected = if is_possible { "right" } else { "left" };
    assert_eq!(proposal(&mut window), format!("/{expected}/left.txt"));
    fs::set_permissions(&right, PermissionsExt::from_mode(0o755)).unwrap();
}

#[test]
fn results_of_a_search_are_listed_with_their_folders() {
    let mut window = Window::new(&[("docs/deep/a.txt", ""), ("b.txt", ""), ("c", "")]);
    window.press_with(common::ALT, Key::F7);
    window.type_text("*.txt");
    window.press(Key::Enter);
    window.settle();
    window.click("Show in pane");
    window.settle();
    window.choose("Tools", "Write list of files…");
    write(&mut window);
    let mut lines = list(&window, "right/left.txt");
    lines.sort();
    assert_eq!(lines, ["b.txt", "docs/deep/a.txt"]);
}

#[test]
fn there_is_nothing_to_list_in_an_empty_folder() {
    let mut window = Window::new(&[]);
    window.choose("Tools", "Write list of files…");
    window.settle();
    assert!(
        window.has("There is nothing to list here"),
        "{}",
        window.text()
    );
    assert!(!window.has("Write list"));
}

#[test]
fn servers_can_be_listed() {
    let mut window = Window::new(&[("docs/deep/a", "abc"), ("b", "")]);
    window.press(Key::Tab);
    window.press_with(CTRL, Key::N);
    window.click("Memory");
    window.type_text("files.example");
    window.click_field("Name (optional)");
    window.type_text("files.example");
    window.press(Key::Enter);
    window.wait("the connection", |w| w.has("Disconnect files.example"));

    // A list can go there,
    window.press(Key::Tab);
    window.choose("Tools", "Write list of files…");
    write(&mut window);
    assert_eq!(window.names(1), ["left.txt"]);
    // and come from there.
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.choose("Tools", "Write list of files…");
    assert!(window.has("Write a list of 3 items"), "{}", window.text());
    window.click("Subfolders too");
    window.picture("listing-server");
    write(&mut window);
    let names = window.names(0);
    let name = names.iter().find(|name| name.ends_with(".txt")).unwrap();
    let expected = ["docs/", "docs/deep/", "docs/deep/a", "b", "left.txt"];
    assert_eq!(list(&window, &format!("left/{name}")), expected);
}
