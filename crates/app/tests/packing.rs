//! New archives.

mod common;

use common::{ALT, CTRL, Window};
use egui::Key;
use std::fs;

const FILES: &[(&str, &str)] = &[
    ("docs/b.txt", "second"),
    ("docs/deep/c.txt", "third"),
    ("empty/", ""),
    ("a.txt", "first"),
];

/// Clicks into a field and replaces what is in it.
fn fill(window: &mut Window, label: &str, text: &str) {
    window.click_field(label);
    window.press_with(CTRL, Key::A);
    window.type_text(text);
}

fn choose(window: &mut Window, label: &str, option: &str) {
    window.click_combo(label);
    window.click_last(option);
}

/// Goes into the archive on the other side, and returns what is at its top.
fn open(window: &mut Window, name: &str) -> Vec<String> {
    window.press(Key::Tab);
    window.select(name);
    window.press(Key::Enter);
    let names = window.names(1);
    window.press(Key::Tab);
    names
}

#[test]
fn chosen_files_go_into_an_archive_on_the_other_side() {
    let mut window = Window::new(FILES);
    window.press_with(CTRL, Key::A);
    window.press_with(ALT, Key::F5);
    assert!(window.has("Pack 3 items"), "{}", window.text());
    // The name is that of the folder.
    let path = window.path("right/left.zip").display().to_string();
    assert!(window.text().contains(&path), "{}", window.text());
    window.picture("pack");
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["left.zip"], "{}", window.text());
    assert_eq!(open(&mut window, "left.zip"), ["docs", "empty", "a.txt"]);
    assert_eq!(window.names(0), ["docs", "empty", "a.txt"]);

    // Everything can be taken out again.
    window.press_with(ALT, Key::F5);
    window.press(Key::Escape);
    window.press(Key::Tab);
    window.press_with(CTRL, Key::A);
    fs::remove_dir_all(window.path("left/docs")).unwrap();
    window.press(Key::F5);
    window.harness_press(Key::Enter);
    window.wait("a question", |w| w.has("“a.txt” exists already"));
    window.answer("Overwrite");
    assert_eq!(window.read("left/docs/deep/c.txt"), "third");
}

#[test]
fn the_type_can_be_chosen_or_typed() {
    let mut window = Window::new(FILES);
    window.select("docs");
    window.press_with(ALT, Key::F5);
    choose(&mut window, "Type", "Tar with gzip");
    let path = window.path("right/docs.tar.gz").display().to_string();
    assert!(window.text().contains(&path), "{}", window.text());
    choose(&mut window, "Compression", "Best, but slow");
    window.answer("Pack");
    assert_eq!(open(&mut window, "docs.tar.gz"), ["docs"]);

    // Both are remembered.
    window.select("a.txt");
    window.press_with(ALT, Key::F5);
    let text = window.text();
    assert!(text.contains("a.tar.gz"), "{text}");
    assert!(window.read("config/settings.json").contains("best"));
    // Whoever types an ending means it, and nobody has to type one.
    let path = window.path("right/sub/named.7z").display().to_string();
    fs::create_dir(window.path("right/sub")).unwrap();
    fill(&mut window, "New archive", &path);
    assert!(window.has("Encrypt the names of the files as well"));
    let path = window.path("right/sub/named").display().to_string();
    fill(&mut window, "New archive", &path);
    window.press(Key::Enter);
    let data = fs::read(window.path("right/sub/named.7z")).unwrap();
    assert!(data.starts_with(b"7z"));

    let mut window = window.restart();
    window.select("docs");
    window.press_with(ALT, Key::F5);
    assert!(window.has("Encrypt the names of the files as well"));
}

#[test]
fn passwords_are_typed_twice_and_not_saved() {
    let mut window = Window::new(FILES);
    window.select("a.txt");
    window.press_with(ALT, Key::F5);
    choose(&mut window, "Type", "7z");
    assert!(!window.has("Repeat the password"));
    let label = "Password (if the files shall be encrypted)";
    fill(&mut window, label, "geheim");
    assert!(!window.is_enabled("Pack"));
    fill(&mut window, "Repeat the password", "gehiem");
    assert!(window.has("The passwords are not the same."));
    window.press(Key::Enter);
    assert!(window.names(1).is_empty(), "{}", window.text());
    fill(&mut window, "Repeat the password", "geheim");
    window.click("Encrypt the names of the files as well");
    window.picture("pack-encrypted");
    window.answer("Pack");
    // Whoever has just typed it is not asked.
    assert_eq!(open(&mut window, "a.7z"), ["a.txt"], "{}", window.text());

    let settings = window.read("config/settings.json");
    assert!(settings.contains("7z") && !settings.contains("geheim"));
    let mut window = window.restart();
    window.press(Key::Tab);
    window.select("a.7z");
    window.harness_press(Key::Enter);
    window.wait("a question", |w| w.text().contains("Password"));
    window.press(Key::Escape);
}

#[test]
fn archives_that_are_there_are_replaced_when_wanted() {
    let mut window = Window::new(FILES);
    window.select("a.txt");
    window.press_with(ALT, Key::F5);
    // Files can be added to a zip, but not to this.
    choose(&mut window, "Type", "7z");
    window.answer("Pack");
    let old = fs::read(window.path("right/a.7z")).unwrap();
    assert_eq!(open(&mut window, "a.7z"), ["a.txt"]);

    window.select("docs");
    window.press_with(ALT, Key::F5);
    // What is on the other side is an archive now, so this one goes next to the files.
    let path = window.path("left/docs.7z").display().to_string();
    assert!(window.text().contains(&path), "{}", window.text());
    let path = window.path("right/a.7z").display().to_string();
    fill(&mut window, "New archive", &path);
    window.press(Key::Enter);
    assert!(window.text().contains("“a.7z” exists already."));
    window.picture("pack-replace");
    window.press(Key::Enter);
    assert_eq!(fs::read(window.path("right/a.7z")).unwrap(), old);
    // Another name is another file.
    window.press(Key::End);
    window.press(Key::Backspace);
    assert!(!window.text().contains("exists already."));
    window.type_text("z");
    window.press(Key::Enter);
    assert_eq!(fs::read(window.path("right/a.7z")).unwrap(), old);
    window.answer("Replace");
    assert_ne!(fs::read(window.path("right/a.7z")).unwrap(), old);
    assert_eq!(window.names(1), ["docs"], "{}", window.text());

    // A folder is never replaced.
    fs::create_dir(window.path("right/folder.7z")).unwrap();
    window.press_with(ALT, Key::F5);
    let path = window.path("right/folder.7z").display().to_string();
    fill(&mut window, "New archive", &path);
    window.press(Key::Enter);
    assert!(!window.has("Replace"), "{}", window.text());
    assert!(window.has("Pack"), "{}", window.text());
}

#[test]
fn files_can_be_deleted_once_they_are_packed() {
    let mut window = Window::new(FILES);
    window.press_with(CTRL, Key::A);
    window.press_with(ALT, Key::F5);
    window.click("Delete the files once the archive is complete");
    window.answer("Pack");
    assert_eq!(window.names(0), [""; 0], "{}", window.text());
    assert_eq!(open(&mut window, "left.zip"), ["docs", "empty", "a.txt"]);
}

#[test]
fn archives_do_not_go_into_themselves() {
    let mut window = Window::new(FILES);
    window.select("a.txt");
    window.press_with(ALT, Key::F5);
    let path = window.path("left/a.zip").display().to_string();
    fill(&mut window, "New archive", &path);
    window.press(Key::Enter);
    window.select("a.zip");
    window.press_with(ALT, Key::F5);
    // The proposal is another name.
    let path = window.path("right/a.zip.zip").display().to_string();
    assert!(window.text().contains(&path), "{}", window.text());
    let path = window.path("left/a.zip").display().to_string();
    fill(&mut window, "New archive", &path);
    assert!(
        window.text().contains("cannot be packed into itself"),
        "{}",
        window.text()
    );
    assert!(!window.is_enabled("Pack"));
    let before = fs::read(window.path("left/a.zip")).unwrap();
    window.press(Key::Enter);
    window.press(Key::Escape);
    assert_eq!(fs::read(window.path("left/a.zip")).unwrap(), before);
}

#[test]
fn servers_get_archives_as_well() {
    let mut window = Window::new(FILES);
    window.press(Key::Tab);
    window.press_with(CTRL, Key::N);
    window.click("Memory");
    window.type_text("packing");
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.press_with(CTRL, Key::A);
    window.press_with(ALT, Key::F5);
    window.press(Key::Enter);
    let names = window.names(1);
    assert!(names.contains(&"left.zip".to_owned()), "{names:?}");
    assert_eq!(open(&mut window, "left.zip"), ["docs", "empty", "a.txt"]);

    // The other way, from the server to this computer.
    window.press(Key::Tab);
    window.press(Key::Backspace);
    window.select("left.zip");
    window.press_with(ALT, Key::F5);
    window.press(Key::Enter);
    assert!(
        window.path("left/left.zip.zip").exists(),
        "{}",
        window.text()
    );
}

#[test]
fn there_have_to_be_files_and_a_plugin() {
    let mut window = Window::new(&[]);
    window.press_with(ALT, Key::F5);
    assert!(window.has("There is nothing to pack"), "{}", window.text());
}
