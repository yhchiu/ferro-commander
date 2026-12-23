//! Archives whose contents are changed in the panes.

mod common;

use common::{ALT, CTRL, SHIFT, Window, zip, zip_with};
use egui::Key;
use std::{fs, io::Read};
use zip::{AesMode, ZipArchive, write::SimpleFileOptions};

const FILES: &[(&str, &[u8])] = &[
    ("docs/", b""),
    ("docs/b.txt", b"second"),
    ("docs/deep/c.txt", b"third"),
    ("a.txt", b"first"),
];

/// A window with an archive that is open on the right side, and some files on the left.
fn window(archive: &[u8]) -> Window {
    let files = [("new.txt", "new"), ("more/d.txt", "fourth")];
    let mut window = Window::new(&files);
    fs::write(window.path("right/files.zip"), archive).unwrap();
    window.press(Key::Tab);
    window.press_with(CTRL, Key::R);
    window.select("files.zip");
    window.press(Key::Enter);
    window.press(Key::Tab);
    window
}

/// The files in an archive, with their contents.
fn contents(window: &Window, name: &str) -> Vec<String> {
    read(&fs::read(window.path(name)).unwrap(), None)
}

fn read(archive: &[u8], password: Option<&str>) -> Vec<String> {
    let mut archive = ZipArchive::new(std::io::Cursor::new(archive)).unwrap();
    let mut found = Vec::new();
    for index in 0..archive.len() {
        let mut file = match password {
            Some(password) => archive.by_index_decrypt(index, password.as_bytes()),
            None => archive.by_index(index),
        }
        .unwrap();
        if file.is_file() {
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            found.push(format!("{}: {text}", file.name().unwrap()));
        }
    }
    found.sort();
    found
}

/// Clicks into a field and replaces what is in it.
fn fill(window: &mut Window, label: &str, text: &str) {
    window.click_field(label);
    window.press_with(CTRL, Key::A);
    window.type_text(text);
}

#[test]
fn files_go_into_archives_and_out_of_them() {
    let mut window = window(&zip(FILES));
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(
        window.names(1),
        ["docs", "more", "a.txt", "new.txt"],
        "{}",
        window.text()
    );
    assert_eq!(
        contents(&window, "right/files.zip"),
        [
            "a.txt: first",
            "docs/b.txt: second",
            "docs/deep/c.txt: third",
            "more/d.txt: fourth",
            "new.txt: new"
        ]
    );
    assert_eq!(window.names(0), ["more", "new.txt"]);

    // Moving a file there and others back.
    window.select("new.txt");
    window.press(Key::F6);
    window.harness_press(Key::Enter);
    window.wait("a question", |w| w.has("“new.txt” exists already"));
    window.answer("Overwrite");
    assert_eq!(window.names(0), ["more"], "{}", window.text());
    window.press(Key::Tab);
    window.select("docs");
    window.press(Key::F6);
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["docs", "more"], "{}", window.text());
    assert_eq!(window.names(1), ["more", "a.txt", "new.txt"]);
    assert_eq!(window.read("left/docs/deep/c.txt"), "third");
    assert_eq!(
        contents(&window, "right/files.zip"),
        ["a.txt: first", "more/d.txt: fourth", "new.txt: new"]
    );
    let files = fs::read_dir(window.path("right")).unwrap().count();
    assert_eq!(files, 1, "nothing is left over");
}

#[test]
fn archives_are_changed_like_folders() {
    let mut window = window(&zip(FILES));
    window.press(Key::Tab);
    window.press(Key::F7);
    window.type_text("資料");
    window.press(Key::Enter);
    assert_eq!(window.cursor(), "資料", "{}", window.text());
    window.press_with(SHIFT, Key::F4);
    window.type_text("empty.txt");
    window.press(Key::Enter);
    assert_eq!(window.cursor(), "empty.txt", "{}", window.text());

    window.select("docs");
    window.press(Key::F2);
    window.type_text("papers");
    window.press(Key::Enter);
    assert_eq!(
        window.names(1),
        ["papers", "資料", "a.txt", "empty.txt"],
        "{}",
        window.text()
    );
    window.select("a.txt");
    window.press(Key::F8);
    window.press(Key::Enter);
    assert_eq!(
        contents(&window, "right/files.zip"),
        [
            "empty.txt: ",
            "papers/b.txt: second",
            "papers/deep/c.txt: third"
        ],
        "{}",
        window.text()
    );

    // Copying and moving within the archive.
    window.press(Key::Tab);
    let inside = window.path("right/files.zip/papers/deep");
    window.press_with(CTRL, Key::L);
    window.type_text(&inside.display().to_string());
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.select("empty.txt");
    window.press(Key::F6);
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["c.txt", "empty.txt"], "{}", window.text());
    window.press(Key::Tab);
    window.select("c.txt");
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["papers", "資料", "c.txt"]);
    assert_eq!(
        contents(&window, "right/files.zip"),
        [
            "c.txt: third",
            "papers/b.txt: second",
            "papers/deep/c.txt: third",
            "papers/deep/empty.txt: "
        ]
    );
}

#[test]
fn many_files_in_an_archive_are_renamed_at_once() {
    let files: Vec<_> = (0..200).map(|n| format!("file {n:03}.txt")).collect();
    let files: Vec<_> = files.iter().map(|name| (&**name, &b"text"[..])).collect();
    let mut window = window(&zip(&files));
    window.press(Key::Tab);
    window.press_with(CTRL, Key::A);
    window.press_with(CTRL, Key::M);
    window.type_text("photo [C]");
    window.press(Key::Enter);
    window.press(Key::Escape);
    let names = window.names(1);
    assert_eq!(names.len(), 200);
    assert!(names.iter().all(|name| name.starts_with("photo ")));
    let files = contents(&window, "right/files.zip");
    assert_eq!(files[0], "photo 1.txt: text");
    assert_eq!(files.len(), 200);
}

#[test]
fn texts_in_archives_are_edited() {
    let mut window = window(&zip(FILES));
    window.press(Key::Tab);
    window.select("a.txt");
    window.press(Key::F4);
    window.type_text("very ");
    window.press_with(CTRL, Key::S);
    assert!(!window.has("• changed"), "{}", window.text());
    window.type_text("really ");
    window.press_with(CTRL, Key::S);
    window.press(Key::Escape);
    let files = contents(&window, "right/files.zip");
    assert_eq!(files[0], "a.txt: very really first");
    assert_eq!(window.names(1), ["docs", "a.txt"], "{}", window.text());
}

#[test]
fn changes_by_other_programs_go_back_into_the_archive() {
    let mut window = window(&zip(FILES));
    window.press(Key::Tab);
    window.select("a.txt");
    window.press_with(SHIFT, Key::Enter);
    window.press(Key::Enter);
    let started = window.programs.started.lock().unwrap().clone();
    let [(_, file)] = &*started else {
        panic!("{started:?}")
    };
    fs::write(file, "changed text").unwrap();
    window.wait("a question", |w| w.has("Update “a.txt” in the archive?"));
    window.picture("archive-update");
    window.answer("Update");
    let files = contents(&window, "right/files.zip");
    assert_eq!(files[0], "a.txt: changed text", "{}", window.text());
}

#[test]
fn archives_in_archives_are_changed_as_well() {
    let outer = zip(&[("sub/inner.zip", &zip(FILES)), ("readme.txt", b"hello")]);
    let mut window = window(&outer);
    window.press(Key::Tab);
    window.select("sub");
    window.press(Key::Enter);
    window.select("inner.zip");
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["docs", "a.txt"], "{}", window.text());
    window.press(Key::Tab);
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.press(Key::Enter);
    let names = ["docs", "more", "a.txt", "new.txt"];
    assert_eq!(window.names(1), names, "{}", window.text());

    let inner = |window: &Window| {
        let outer = fs::read(window.path("right/files.zip")).unwrap();
        let mut outer = ZipArchive::new(std::io::Cursor::new(outer)).unwrap();
        assert_eq!(outer.len(), 2, "nothing is left over");
        let mut inner = Vec::new();
        let mut file = outer.by_name("sub/inner.zip").unwrap();
        file.read_to_end(&mut inner).unwrap();
        read(&inner, None)
    };
    assert_eq!(inner(&window).len(), 5);

    // Out of the inner archive into the outer one, and back.
    let outside = window.path("right/files.zip");
    window.press_with(CTRL, Key::L);
    window.type_text(&outside.display().to_string());
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.select("docs");
    window.press(Key::F6);
    window.press(Key::Enter);
    assert_eq!(
        window.names(0),
        ["docs", "sub", "readme.txt"],
        "{}",
        window.text()
    );
    assert_eq!(window.names(1), ["more", "a.txt", "new.txt"]);
    window.press(Key::Tab);
    window.select("readme.txt");
    window.press(Key::F6);
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["docs", "sub"], "{}", window.text());
    let names = ["more", "a.txt", "new.txt", "readme.txt"];
    assert_eq!(window.names(1), names);
}

#[test]
fn files_are_added_to_an_archive_that_is_there() {
    let mut window = Window::new(&[("new.txt", "new"), ("more/d.txt", "fourth")]);
    fs::write(window.path("right/files.zip"), zip(FILES)).unwrap();
    window.press_with(CTRL, Key::A);
    window.press_with(ALT, Key::F5);
    let path = window.path("right/files.zip").display().to_string();
    fill(&mut window, "New archive", &path);
    window.press(Key::Enter);
    assert!(
        window.text().contains("“files.zip” exists already."),
        "{}",
        window.text()
    );
    assert!(window.has("Replace"));
    window.picture("pack-add");
    window.press(Key::Enter);
    assert_eq!(contents(&window, "right/files.zip").len(), 5);

    // Other types can only be replaced.
    fs::write(window.path("right/files.7z"), "").unwrap();
    window.press_with(CTRL, Key::A);
    window.press_with(ALT, Key::F5);
    let path = window.path("right/files.7z").display().to_string();
    fill(&mut window, "New archive", &path);
    window.press(Key::Enter);
    assert!(window.has("Replace") && !window.has("Add"));
}

#[test]
fn encrypted_archives_ask_for_the_password_before_they_change() {
    let options = SimpleFileOptions::default().with_aes_encryption(AesMode::Aes256, "geheim");
    let mut window = Window::new(&[("new.txt", "new")]);
    fs::write(window.path("right/files.zip"), zip_with(FILES, options)).unwrap();
    window.press(Key::Tab);
    window.press_with(CTRL, Key::R);
    window.select("files.zip");
    window.press(Key::Enter);
    // Looking at the names is possible without it.
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.select("new.txt");
    window.press(Key::F5);
    window.press(Key::Enter);
    assert!(window.has("Encrypted archive"), "{}", window.text());
    window.type_text("geheim");
    window.press(Key::Enter);
    let names = ["docs", "a.txt", "new.txt"];
    assert_eq!(window.names(1), names, "{}", window.text());
    let archive = fs::read(window.path("right/files.zip")).unwrap();
    assert_eq!(read(&archive, Some("geheim"))[3], "new.txt: new");
    let mut archive = ZipArchive::new(std::io::Cursor::new(archive)).unwrap();
    assert!(archive.by_name("new.txt").is_err(), "it is encrypted");
}

#[test]
fn files_are_pasted_and_dropped_into_archives() {
    let mut window = window(&zip(FILES));
    window.select("new.txt");
    window.event(egui::Event::Cut);
    window.press(Key::Tab);
    window.release_v();
    let names = ["docs", "a.txt", "new.txt"];
    assert_eq!(window.names(1), names, "{}", window.text());
    assert_eq!(window.names(0), ["more"]);
    window.drop_from_outside(&["left/more"]);
    window.press(Key::Enter);
    let names = ["docs", "more", "a.txt", "new.txt"];
    assert_eq!(window.names(1), names, "{}", window.text());
    assert_eq!(contents(&window, "right/files.zip").len(), 5);
}

#[test]
#[cfg(unix)]
fn a_link_to_an_archive_stays_a_link() {
    let mut window = Window::new(&[("new.txt", "new")]);
    fs::create_dir(window.path("real")).unwrap();
    fs::write(window.path("real/files.zip"), zip(FILES)).unwrap();
    let link = window.path("right/link.zip");
    std::os::unix::fs::symlink("../real/files.zip", &link).unwrap();
    window.press(Key::Tab);
    window.press_with(CTRL, Key::R);
    window.select("link.zip");
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.select("new.txt");
    window.press(Key::F5);
    window.press(Key::Enter);
    let names = ["docs", "a.txt", "new.txt"];
    assert_eq!(window.names(1), names, "{}", window.text());
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(contents(&window, "real/files.zip").len(), 4);
}

#[test]
#[cfg(unix)]
fn permissions_of_files_in_archives_are_changed() {
    let mut window = window(&zip(FILES));
    window.press(Key::Tab);
    window.select("a.txt");
    window.press_with(ALT, Key::Enter);
    window.click("Owner: Execute");
    window.answer("Apply");
    let archive = fs::File::open(window.path("right/files.zip")).unwrap();
    let mut archive = ZipArchive::new(archive).unwrap();
    let mode = archive.by_name("a.txt").unwrap().unix_mode().unwrap();
    assert_eq!(mode & 0o777, 0o744, "{}", window.text());
}
