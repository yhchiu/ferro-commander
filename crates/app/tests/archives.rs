//! Archives in the panes.

mod common;

use common::{ALT, ALT_SHIFT, CTRL, CTRL_SHIFT, SHIFT, Window, tar, zip, zip_with};
use egui::Key;
use std::{
    fs,
    time::{Duration, Instant},
};
use zip::{AesMode, write::SimpleFileOptions};

const FILES: &[(&str, &[u8])] = &[
    ("docs/", b""),
    ("docs/b.txt", b"second"),
    ("docs/deep/c.txt", b"third"),
    ("a.txt", b"first"),
];

/// An archive that unpacks itself, which cannot be changed.
fn program() -> Vec<u8> {
    [b"#!/bin/sh\nexit\n".to_vec(), zip(FILES)].concat()
}

/// A window with files in the left folder, and the cursor on the first one.
fn window(files: &[(&str, &[u8])]) -> Window {
    let mut window = Window::new(&[]);
    for (name, data) in files {
        fs::write(window.path("left").join(name), data).unwrap();
    }
    window.press_with(CTRL, Key::R);
    window.select(files[0].0);
    window
}

#[test]
fn archives_are_entered_and_left_like_folders() {
    let mut window = window(&[("files.zip", &zip(FILES)), ("other.txt", b"")]);
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["docs", "a.txt"], "{}", window.text());
    // The name is on the tab and in the path.
    assert!(window.text().contains("files.zip"));
    window.picture("archive");
    window.press(Key::ArrowDown);
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["deep", "b.txt"]);
    window.press(Key::F3);
    assert!(!window.has("second"), "the cursor is on the way up");
    window.select("b.txt");
    window.press(Key::F3);
    assert!(window.has("second"), "{}", window.text());
    window.press(Key::Escape);

    window.press(Key::Backspace);
    assert_eq!(window.cursor(), "docs");
    window.press(Key::Backspace);
    assert_eq!(window.names(0), ["files.zip", "other.txt"]);
    assert_eq!(window.cursor(), "files.zip");
    window.press_with(ALT, Key::ArrowLeft);
    assert_eq!(window.names(0), ["docs", "a.txt"]);
    window.press_with(ALT, Key::ArrowLeft);
    assert_eq!(window.names(0), ["deep", "b.txt"]);

    // The folder with the archive is part of the path, if there is room for it.
    window.resize([1400.0, 760.0]);
    window.click_last("left");
    assert_eq!(window.names(0), ["files.zip", "other.txt"]);
    window.select("files.zip");
    window.press_with(CTRL, Key::O);
    assert_eq!(window.names(1), ["docs", "a.txt"], "{}", window.text());
}

#[test]
fn copying_from_an_archive_unpacks_files() {
    let files = [
        FILES,
        &[
            ("docs/link", b"->b.txt"),
            ("run", b"program"),
            ("odd/", b""),
        ],
    ]
    .concat();
    let options = SimpleFileOptions::default().unix_permissions(0o750);
    let mut window = window(&[("files.zip", &zip_with(&files, options))]);
    window.press(Key::Enter);
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["docs", "odd", "a.txt", "run"]);
    assert_eq!(window.read("right/docs/deep/c.txt"), "third");
    assert_eq!(window.read("right/docs/link"), "second");
    let found = fs::symlink_metadata(window.path("right/run")).unwrap();
    let original = window.app().panes[0].tab().entries();
    let original = original.iter().find(|entry| entry.name == "run").unwrap();
    let time = found.modified().unwrap();
    let time = time.duration_since(std::time::UNIX_EPOCH).unwrap();
    assert_eq!(original.modified, Some(time.as_millis() as i64));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(found.permissions().mode() & 0o777, 0o750);
        let target = fs::read_link(window.path("right/docs/link")).unwrap();
        assert_eq!(target.to_str(), Some("b.txt"));
    }
}

#[test]
fn archives_that_can_only_be_read_say_so() {
    let mut window = window(&[("files.zip", &program()), ("b.txt", b"second")]);
    window.press(Key::Enter);
    window.select("a.txt");
    for key in [Key::F2, Key::F6, Key::F7, Key::F8] {
        window.press(key);
        assert!(window.has("Cannot change files.zip"), "{}", window.text());
        assert!(!window.has("Cancel"), "{}", window.text());
        assert_eq!(window.names(0), ["docs", "a.txt"]);
    }
    // They do not take anything either.
    window.press(Key::Backspace);
    window.press_with(CTRL, Key::O);
    window.select("b.txt");
    window.press(Key::F5);
    assert!(window.has("Cannot change files.zip"), "{}", window.text());
    assert!(!window.has("Cancel"), "{}", window.text());
    window.press(Key::Tab);
    window.drop_from_outside(&["left/b.txt"]);
    assert!(!window.has("Cancel"), "{}", window.text());
}

#[test]
fn archives_in_archives_are_opened_as_well() {
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let inner = zip_with(FILES, stored);
    let outer = zip(&[("inner.zip", &inner), ("more/readme.txt", b"hello")]);
    let mut window = window(&[("outer.zip", &outer)]);
    window.press(Key::Enter);
    window.select("inner.zip");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["docs", "a.txt"], "{}", window.text());
    window.select("docs");
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.read("right/docs/deep/c.txt"), "third");

    let inside = window.path("left/outer.zip/inner.zip/docs");
    window.press_with(CTRL, Key::L);
    window.type_text(&inside.display().to_string());
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["deep", "b.txt"], "{}", window.text());
    for _ in 0..3 {
        window.press(Key::Backspace);
    }
    assert_eq!(window.cursor(), "outer.zip");
}

#[test]
fn passwords_are_asked_for_once() {
    let options = SimpleFileOptions::default().with_aes_encryption(AesMode::Aes256, "geheim");
    let mut window = window(&[("secret.zip", &zip_with(FILES, options))]);
    // Without an answer, everything stays as it is.
    window.press(Key::Enter);
    assert!(window.has("Encrypted archive"), "{}", window.text());
    window.press(Key::Escape);
    assert_eq!(window.names(0), ["secret.zip"], "{}", window.text());

    // Names can be seen without the password.
    window.press(Key::Enter);
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["docs", "a.txt"], "{}", window.text());
    window.select("a.txt");
    window.press(Key::F5);
    window.press(Key::Enter);
    assert!(window.has("Encrypted archive"), "{}", window.text());
    window.press(Key::Escape);
    assert_eq!(window.names(1), [""; 0]);
    window.press(Key::F3);
    assert!(window.has("Encrypted archive"), "{}", window.text());
    window.press(Key::Escape);
    window.press(Key::Escape);
    window.press(Key::F5);
    window.press(Key::Enter);
    window.harness_press(Key::Enter);
    window.wait("a problem", |w| w.has("Skip"));
    window.answer("Skip");
    assert_eq!(window.names(1), [""; 0]);

    // The question comes again as soon as somebody wants more than names.
    window.press(Key::F5);
    window.press(Key::Enter);
    window.type_text("wrong");
    window.press(Key::Enter);
    assert!(window.text().contains("not the right"), "{}", window.text());
    window.type_text("geheim");
    window.picture("archive-password");
    window.press(Key::Enter);
    assert_eq!(window.read("right/a.txt"), "first");

    // It is known until the program ends, and stored nowhere.
    let here = window.path("right");
    window.press_with(CTRL, Key::L);
    window.type_text(&here.display().to_string());
    window.press(Key::Enter);
    window.press_with(CTRL, Key::T);
    window.press_with(CTRL, Key::W);
    window.press_with(CTRL, Key::L);
    window.type_text(&window.path("left/secret.zip").display().to_string());
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["docs", "a.txt"], "{}", window.text());
    let config = fs::read_to_string(window.path("config/settings.json")).unwrap();
    assert!(!config.contains("geheim"));
}

#[test]
fn paths_can_lead_into_archives_and_out_of_them() {
    let mut window = window(&[("files.zip", &zip(FILES)), ("not.zip", b"text")]);
    let left = window.path("left");
    let mut go = |text: &str| {
        window.press_with(CTRL, Key::L);
        window.type_text(text);
        window.press(Key::Enter);
        window.names(0)
    };
    let inside = left.join("files.zip").join("docs");
    let files = ["files.zip", "not.zip"];
    assert_eq!(go(&inside.display().to_string()), ["deep", "b.txt"]);
    assert_eq!(go("deep"), ["c.txt"]);
    assert_eq!(go("../../.."), files);
    assert_eq!(go("files.zip"), ["docs", "a.txt"]);
    assert_eq!(go(&left.display().to_string()), files);
    assert_eq!(go("files.zip/nothing"), files);
    assert_eq!(go("not.zip"), files);
    assert!(
        window.text().contains("No plugin knows"),
        "{}",
        window.text()
    );
}

#[test]
fn the_program_can_be_started_with_an_archive() {
    let window = window(&[("files.zip", &zip(FILES)), ("text.txt", b"text")]);
    let mut window = window.restart_with(["left/files.zip", "right"]);
    window.wait("the archive", |window| window.names(0) == ["docs", "a.txt"]);
    // The plugins are loaded after the window is there, and nobody has to know.
    assert!(!window.text().contains("Cannot open"), "{}", window.text());

    let mut window = window.restart_with(["left/text.txt", "left/missing"]);
    window.wait("a message", |window| window.text().contains("Cannot open"));
    let text = window.text();
    for name in ["text.txt", "missing"] {
        let title = format!("Cannot open {}", window.path("left").join(name).display());
        assert!(text.contains(&title), "{text}");
    }
    assert_eq!(window.names(0), ["files.zip", "text.txt"], "{text}");
}

#[test]
fn any_file_can_be_opened_as_an_archive() {
    let mut window = window(&[("letter.docx", &zip(FILES)), ("text.txt", b"text")]);
    window.press_with(CTRL, Key::PageDown);
    assert_eq!(window.names(0), ["docs", "a.txt"], "{}", window.text());
    window.press_with(CTRL, Key::PageUp);
    assert_eq!(window.cursor(), "letter.docx");
    window.select("text.txt");
    window.press_with(CTRL, Key::PageDown);
    assert_eq!(window.names(0), ["letter.docx", "text.txt"]);
    assert!(
        window.text().contains("No plugin knows"),
        "{}",
        window.text()
    );
    window.press_with(CTRL_SHIFT, Key::Q);
    assert!(window.has("text"));
}

#[test]
fn the_encoding_of_names_can_be_chosen() {
    // "表" in Shift JIS, which is too short to be recognised.
    let archive = zip(&[("AB.txt", b"text")]);
    let mut old = archive.clone();
    let places: Vec<_> = archive.windows(2).enumerate().collect();
    for (place, _) in places.iter().filter(|(_, bytes)| *bytes == b"AB") {
        old[*place..place + 2].copy_from_slice(b"\x95\x5c");
    }
    let mut window = window(&[("old.zip", &old)]);
    window.press(Key::Enter);
    assert_ne!(window.names(0), ["表.txt"]);
    window.click("Archive options…");
    window.click_combo("Encoding of names");
    window.click_last("Japanese (Shift JIS)");
    window.picture("archive-options");
    window.answer("OK");
    assert_eq!(window.names(0), ["表.txt"], "{}", window.text());
    window.press(Key::Backspace);
    assert!(!window.has("Archive options…"));
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["表.txt"]);
}

#[test]
fn changes_of_the_archive_are_noticed() {
    let mut window = window(&[("files.zip", &zip(FILES))]);
    window.press(Key::Enter);
    let archive = window.path("left/files.zip");
    fs::write(&archive, zip(&[("new.txt", b"new")])).unwrap();
    window.wait("the new list", |w| w.names(0) == ["new.txt"]);
    // While somebody writes it, the old list stays without complaints.
    fs::write(&archive, b"PK\x03\x04").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    window.settle();
    assert_eq!(window.names(0), ["new.txt"]);
    assert!(!window.has("Cannot open"), "{}", window.text());
    fs::remove_file(archive).unwrap();
    window.wait("the folder", |w| w.names(0).is_empty());
}

/// Waits until nobody has the archive open because the tab has left it.
fn wait_until_closed(window: &mut Window, name: &str) {
    window.app().archives.patience = Duration::from_millis(100);
    let path = window.path(name);
    let start = Instant::now();
    window.wait("the archive to close", |_| {
        #[cfg(target_os = "linux")]
        if common::is_in_use(&path) {
            return false;
        }
        let _ = &path;
        start.elapsed() > Duration::from_millis(300)
    });
}

#[test]
fn the_history_leads_into_closed_archives() {
    let options = SimpleFileOptions::default().with_aes_encryption(AesMode::Aes256, "geheim");
    let mut window = window(&[("secret.zip", &zip_with(FILES, options))]);
    window.press(Key::Enter);
    window.type_text("geheim");
    window.press(Key::Enter);
    window.select("docs");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["deep", "b.txt"], "{}", window.text());
    window.press(Key::Backspace);
    window.press(Key::Backspace);
    wait_until_closed(&mut window, "left/secret.zip");

    // Nobody has to type the password again.
    window.press_with(ALT, Key::ArrowLeft);
    assert_eq!(window.names(0), ["docs", "a.txt"], "{}", window.text());
    window.press_with(ALT, Key::ArrowLeft);
    assert_eq!(window.names(0), ["deep", "b.txt"], "{}", window.text());
    window.select("b.txt");
    window.press(Key::F3);
    assert!(window.has("second"), "{}", window.text());
    window.press(Key::Escape);
    window.press_with(ALT, Key::ArrowRight);
    assert_eq!(window.names(0), ["docs", "a.txt"]);
}

#[test]
fn the_history_leads_out_of_archives_that_are_gone() {
    let nested = zip(&[("in.zip", &zip(FILES)), ("b.txt", b"")]);
    let mut window = window(&[("files.zip", &nested)]);
    fs::create_dir(window.path("left/other")).unwrap();
    window.press_with(CTRL, Key::R);
    window.select("files.zip");
    for name in ["files.zip", "in.zip", "docs"] {
        window.select(name);
        window.press(Key::Enter);
    }
    assert_eq!(window.names(0), ["deep", "b.txt"], "{}", window.text());
    let folder = window.path("left/other").display().to_string();
    window.press_with(CTRL, Key::L);
    window.type_text(&folder);
    window.press(Key::Enter);
    assert_eq!(window.names(0), [""; 0], "{}", window.text());

    // The archive has something else now.
    wait_until_closed(&mut window, "left/files.zip");
    fs::write(window.path("left/files.zip"), zip(&[("b.txt", b"")])).unwrap();
    window.press_with(ALT, Key::ArrowLeft);
    assert!(window.text().contains("Cannot open"), "{}", window.text());
    assert_eq!(window.names(0), [""; 0]);
    window.press_with(ALT, Key::ArrowLeft);
    assert_eq!(window.names(0), ["b.txt"], "{}", window.text());

    // It is gone, and so are the other places in it.
    fs::remove_file(window.path("left/files.zip")).unwrap();
    window.wait("the folder", |window| window.names(0) == ["other"]);
    window.press_with(ALT, Key::ArrowLeft);
    assert_eq!(window.names(0), ["other"], "{}", window.text());
}

#[test]
#[cfg(target_os = "linux")]
fn archives_are_not_in_the_way_of_jobs() {
    let files = ["a.zip", "b.zip", "c.zip"];
    let mut window = window(
        &files
            .map(|name| (name, program()))
            .each_ref()
            .map(|(name, data)| (*name, &**data)),
    );
    let look_into = |window: &mut Window, name: &str| {
        window.select(name);
        window.press(Key::Enter);
        assert_eq!(window.names(0), ["docs", "a.txt"], "{}", window.text());
        window.press(Key::Backspace);
        assert!(common::is_in_use(&window.path("left").join(name)), "{name}");
    };
    look_into(&mut window, "a.zip");
    window.press_with(SHIFT, Key::Delete);
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["b.zip", "c.zip"], "{}", window.text());
    assert!(!common::is_in_use(&window.path("left/a.zip")));

    look_into(&mut window, "b.zip");
    window.press(Key::F2);
    window.press_with(CTRL, Key::A);
    window.type_text("d.zip");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["c.zip", "d.zip"], "{}", window.text());
    let is_free = |window: &Window| {
        let names = ["b.zip", "d.zip"].map(|name| window.path("left").join(name));
        !names.iter().any(|path| common::is_in_use(path))
    };
    assert!(is_free(&window));

    look_into(&mut window, "c.zip");
    window.press(Key::F6);
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["c.zip"], "{}", window.text());
    let places = ["left/c.zip", "right/c.zip"].map(|name| window.path(name));
    assert!(!places.iter().any(|path| common::is_in_use(path)));
}

#[test]
fn drives_with_archives_can_be_removed() {
    let mut window = Window::new(&[]);
    let drive = window.path("drive");
    fs::create_dir(&drive).unwrap();
    let inner = zip(FILES);
    fs::write(drive.join("files.zip"), zip(&[("in.zip", &inner)])).unwrap();
    window.drives.add("STICK", &drive, true);
    window.press_with(CTRL, Key::R);
    window.app().drives.refresh();
    window.wait("the drive", |w| w.has("STICK"));
    window.click("STICK");
    window.select("files.zip");
    window.press(Key::Enter);
    window.select("in.zip");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["docs", "a.txt"], "{}", window.text());
    window.press_with(CTRL, Key::C);
    window.click("Eject STICK");
    assert!(!window.has("a.txt"), "{}", window.text());
    // Nothing may keep the drive busy.
    #[cfg(target_os = "linux")]
    for file in fs::read_dir("/proc/self/fd").unwrap() {
        let file = fs::read_link(file.unwrap().path()).unwrap_or_default();
        assert!(!file.starts_with(&drive), "{}", file.display());
    }
    fs::rename(&drive, window.path("gone")).unwrap();
}

#[test]
fn copies_for_other_programs_are_never_in_a_folder_that_was_there_before() {
    // All of them have the same process number.
    let mut folders = Vec::new();
    let mut windows = Vec::new();
    for _ in 0..3 {
        let mut window = window(&[("files.zip", &program())]);
        window.press(Key::Enter);
        window.select("a.txt");
        window.press_with(SHIFT, Key::Enter);
        window.press(Key::Enter);
        let started = window.programs.started.lock().unwrap().clone();
        let file = started.first().map(|(_, file)| file.clone());
        folders.push(file.unwrap_or_else(|| panic!("{}", window.text())));
        windows.push(window);
    }
    assert!(folders.iter().all(|file| file.exists()));
    folders.dedup();
    assert_eq!(folders.len(), 3);
}

#[test]
fn other_programs_get_a_copy_that_they_cannot_change() {
    // Other tests may get a folder with the same name as soon as this one is gone.
    let data = [b"#!".to_vec(), zip(&[("only here.txt", b"first")])].concat();
    let mut window = window(&[("files.zip", &data)]);
    window.press(Key::Enter);
    window.select("only here.txt");
    window.press_with(SHIFT, Key::Enter);
    window.press(Key::Enter);
    let started = window.programs.started.lock().unwrap().clone();
    let [(_, file)] = &*started else {
        panic!("{started:?}")
    };
    assert_eq!(fs::read_to_string(file).unwrap(), "first");
    assert!(fs::metadata(file).unwrap().permissions().readonly());
    let _window = window.restart();
    assert!(!file.exists());
}

#[test]
fn archives_on_servers_are_opened_as_well() {
    let mut window = window(&[("files.zip", &zip(FILES))]);
    window.press(Key::Tab);
    window.press_with(CTRL, Key::N);
    window.click("Memory");
    window.type_text("archives");
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["files.zip"], "{}", window.text());

    window.press(Key::Tab);
    window.select("files.zip");
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["docs", "a.txt"], "{}", window.text());
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["docs", "a.txt", "files.zip"]);
    assert_eq!(window.read("left/docs/deep/c.txt"), "third");

    // The archive goes together with the connection.
    window.click("Disconnect Memory");
    let place = window.app().panes[1].tab().location.clone();
    assert!(place.file().is_none(), "{}", window.text());
}

#[test]
fn another_archive_with_another_password_asks_again() {
    let encrypted = |password| {
        let options = SimpleFileOptions::default().with_aes_encryption(AesMode::Aes256, password);
        zip_with(FILES, options)
    };
    let mut window = window(&[("files.zip", &encrypted("first"))]);
    window.harness_press(Key::Enter);
    window.wait("a question", |w| w.text().contains("Password"));
    window.type_text("first");
    window.press(Key::Enter);
    window.select("a.txt");
    window.press(Key::F5);
    fs::write(window.path("left/files.zip"), encrypted("another one")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    window.harness_press(Key::Enter);
    window.wait("a question", |w| w.text().contains("Password"));
    window.type_text("another one");
    window.press(Key::Enter);
    assert_eq!(window.read("right/a.txt"), "first", "{}", window.text());
}

#[test]
fn several_archives_are_unpacked_at_once() {
    let first = zip(FILES);
    let options = SimpleFileOptions::default().with_aes_encryption(AesMode::Aes256, "geheim");
    let second = zip_with(&[("a.txt", b"other"), ("d.txt", b"fourth")], options);
    let files = [
        ("first.tar.zip", &*first),
        ("second.zip", &second),
        ("x", b""),
    ];
    let mut window = window(&files);
    window.press_with(CTRL, Key::A);
    window.select("x");
    window.press(Key::Space);
    window.press_with(ALT, Key::F9);
    assert!(window.has("Extract 2 items"), "{}", window.text());
    window.picture("extract");
    window.press(Key::Enter);
    window.type_text("geheim");
    window.press(Key::Enter);
    assert_eq!(
        window.names(1),
        ["first.tar", "second"],
        "{}",
        window.text()
    );
    assert_eq!(window.read("right/first.tar/a.txt"), "first");
    assert_eq!(window.read("right/first.tar/docs/deep/c.txt"), "third");
    assert_eq!(window.read("right/second/a.txt"), "other");

    // The other way, everything goes to the same place.
    window.press_with(CTRL, Key::A);
    window.press(Key::Space);
    window.press_with(ALT, Key::F9);
    window.click("Each archive into its own folder");
    window.harness_answer("Extract");
    window.wait("a conflict", |w| w.has("“a.txt” exists already"));
    // Which of the archives has the new one can be seen.
    let inside = window.path("left").join("second.zip");
    let inside = inside.display().to_string();
    assert!(window.text().contains(&inside), "{}", window.text());
    window.picture("extract-conflict");
    window.answer("Overwrite");
    assert_eq!(window.read("right/a.txt"), "other");
    assert_eq!(window.read("right/d.txt"), "fourth");
}

#[test]
fn an_archive_is_unpacked_from_outside_and_inside() {
    let mut window = window(&[("files.zip", &zip(FILES))]);
    window.press_with(ALT, Key::F9);
    window.click("Into a folder “files”");
    window.answer("Extract");
    assert_eq!(window.names(1), ["files"], "{}", window.text());
    assert_eq!(window.read("right/files/docs/b.txt"), "second");

    // Without a selection, everything is meant.
    window.press(Key::Enter);
    window.press_with(ALT, Key::F9);
    assert!(window.has("Extract “files.zip”"), "{}", window.text());
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["docs", "files", "a.txt"]);
    fs::remove_dir_all(window.path("right/docs")).unwrap();

    window.select("docs");
    window.press_with(ALT, Key::F9);
    assert!(window.has("Copy “docs”"), "{}", window.text());
    window.press(Key::Enter);
    assert_eq!(window.read("right/docs/deep/c.txt"), "third");

    // Folders cannot be unpacked.
    window.press(Key::Tab);
    window.select("files");
    window.press_with(ALT, Key::F9);
    assert!(
        window.has("There is no archive to extract"),
        "{}",
        window.text()
    );
}

#[test]
fn the_parts_of_an_archive_are_one() {
    let archive = zip(FILES);
    let (first, second) = archive.split_at(100);
    let files = [("files.zip.001", first), ("files.zip.002", second)];
    let mut window = window(&files);
    window.press_with(CTRL, Key::A);
    window.press_with(ALT, Key::F9);
    assert!(window.has("Extract “files.zip.001”"), "{}", window.text());
    window.click("Into a folder “files”");
    window.answer("Extract");
    assert_eq!(window.read("right/files/docs/deep/c.txt"), "third");
}

/// A zip with a file whose contents are not those that its checksum is for.
fn damaged_zip(files: &[(&str, &[u8])], text: &[u8]) -> Vec<u8> {
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut data = zip_with(files, stored);
    let place = data.windows(text.len()).position(|part| part == text);
    data[place.unwrap()] ^= 1;
    data
}

#[test]
fn archives_are_tested() {
    let options = SimpleFileOptions::default().with_aes_encryption(AesMode::Aes256, "geheim");
    let files = [
        ("bad.zip", &*damaged_zip(FILES, b"third")),
        ("good.zip", &zip(FILES)),
        ("half.zip", &zip(FILES)[..60]),
        ("secret.zip", &zip_with(FILES, options)),
        ("x.txt", b"no archive"),
    ];
    let mut window = window(&files);
    window.select("good.zip");
    window.press_with(ALT_SHIFT, Key::F9);
    let result = "No errors in “good.zip”, 3 files were read";
    assert!(window.has(result), "{}", window.text());

    window.select("bad.zip");
    window.press_with(ALT_SHIFT, Key::F9);
    assert!(window.has("Errors in “bad.zip”"), "{}", window.text());
    assert!(window.text().contains("docs/deep/c.txt: "));
    assert!(!window.text().contains("b.txt: "), "{}", window.text());
    window.press(Key::Enter);
    assert!(!window.has("Errors in “bad.zip”"), "{}", window.text());

    // Inside, the archive as a whole is meant.
    window.press(Key::Enter);
    window.select("a.txt");
    window.press_with(ALT_SHIFT, Key::F9);
    assert!(window.has("Errors in “bad.zip”"), "{}", window.text());
    window.press(Key::Escape);
    window.press(Key::Backspace);

    // One password, and one list for all archives.
    window.press_with(CTRL, Key::A);
    window.press_with(ALT_SHIFT, Key::F9);
    assert!(window.has("Encrypted archive"), "{}", window.text());
    window.type_text("geheim");
    window.press(Key::Enter);
    assert!(window.has("Errors in 5 items"), "{}", window.text());
    let text = window.text();
    let damage = "bad.zip/docs/deep/c.txt: The data is damaged. ";
    assert!(text.contains(damage), "{text}");
    for name in ["half.zip: ", "x.txt: "] {
        assert!(text.contains(name), "{text}");
    }
    for name in ["good.zip/", "secret.zip/", "secret.zip: "] {
        assert!(!text.contains(name), "{text}");
    }
    window.picture("test-archives");
    window.click("Copy list");
    window.press(Key::Escape);

    // There has to be something to test.
    window.press(Key::Tab);
    window.press_with(ALT_SHIFT, Key::F9);
    assert!(
        window.has("There is no archive to test"),
        "{}",
        window.text()
    );
}

#[test]
fn a_test_finds_what_was_overlooked_on_purpose() {
    let large = vec![b'x'; 5000];
    let mut archive = tar(&[("a.txt", b"first"), ("b.txt", &large)]);
    archive.truncate(3000);
    let mut window = window(&[("cut.tar", &archive)]);
    window.press(Key::Enter);
    assert!(window.has("Damaged archive"), "{}", window.text());
    window.answer("Show what is there");
    assert_eq!(window.names(0)[0], "a.txt", "{}", window.text());
    window.press(Key::Backspace);

    // There is no question, because the answer would be the result.
    window.press_with(ALT_SHIFT, Key::F9);
    assert!(window.has("Errors in “cut.tar”"), "{}", window.text());
    assert!(window.text().contains("cut.tar: "), "{}", window.text());
    window.press(Key::Enter);
    window.press(Key::Enter);
    assert_eq!(window.names(0)[0], "a.txt", "{}", window.text());
}

#[test]
fn a_search_looks_into_archives() {
    let inner = zip(FILES);
    let options = SimpleFileOptions::default().with_aes_encryption(AesMode::Aes256, "geheim");
    let files = [
        (
            "outer.zip",
            &*zip(&[("in/inner.zip", &inner), ("b.txt", b"second one")]),
        ),
        ("secret.zip", &zip_with(FILES, options)),
    ];
    let mut window = window(&files);
    window.press_with(ALT, Key::F7);
    window.type_text("b.txt");
    window.press(Key::Enter);
    assert!(window.has("Nothing found"), "{}", window.text());
    window.click("Archives too");
    window.answer("Search");
    // The names in an encrypted archive are no secret, and there is no question.
    assert!(window.text().contains("3 found in"), "{}", window.text());
    window.picture("search-archives");

    window.click_field("Text in the file");
    window.type_text("second");
    window.press(Key::Enter);
    assert!(window.text().contains("2 found in"), "{}", window.text());
    assert!(window.has("1 could not be read"), "{}", window.text());

    // All of them can be viewed, one after the other.
    window.press(Key::ArrowDown);
    window.press(Key::Home);
    window.press(Key::F3);
    assert!(window.has("second one"), "{}", window.text());
    window.press(Key::Escape);
    // They can be edited as well.
    window.press(Key::F4);
    window.press_with(CTRL, Key::Home);
    window.type_text("the ");
    window.press_with(CTRL, Key::S);
    window.press(Key::Escape);
    window.press(Key::F3);
    assert!(window.has("the second one"), "{}", window.text());
    window.press(Key::Escape);
    window.press(Key::ArrowDown);
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["deep", "b.txt"], "{}", window.text());
    assert_eq!(window.cursor(), "b.txt");
    window.press(Key::Backspace);
    window.press(Key::Backspace);
    assert_eq!(window.names(0), ["inner.zip"], "{}", window.text());

    // In a pane, the archive stands for everything in it.
    window.press_with(ALT, Key::F7);
    window.answer("Show in pane");
    assert_eq!(window.names(0), ["outer.zip"], "{}", window.text());
}

/// What is in the samples of the plugin.
const SAMPLE: [&str; 6] = ["hollow", "sub", "-dash", "@at", "a.txt", "empty"];

fn rar(name: &str) -> Vec<u8> {
    let samples = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../plugins/archive/tests/rar"
    );
    fs::read(std::path::Path::new(samples).join(name)).unwrap()
}

#[test]
#[ignore = "needs unrar or 7-Zip"]
fn rar_archives_are_like_others() {
    let parts = [1, 2, 3].map(|part| format!("rar5-parts.part{part}.rar"));
    let data = parts.clone().map(|name| rar(&name));
    let mut files: Vec<_> = parts.iter().map(String::as_str).zip(&data).collect();
    let locked = rar("rar4-hidden.rar");
    let nested = zip(&[("inner.rar", &rar("rar5-solid.rar"))]);
    files.extend([("locked.rar", &locked), ("nested.zip", &nested)]);
    let files: Vec<_> = files.iter().map(|(name, data)| (*name, &***data)).collect();
    let mut window = window(&files);
    // Any part leads to all of them.
    for part in &parts[..2] {
        window.select(part);
        window.press(Key::Enter);
        assert_eq!(window.names(0), SAMPLE, "{}", window.text());
        window.press(Key::Backspace);
        assert_eq!(window.cursor(), *part);
    }
    window.select("locked.rar");
    window.press(Key::Enter);
    window.type_text("secret");
    window.press(Key::Enter);
    assert_eq!(window.names(0), SAMPLE, "{}", window.text());
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.names(1), SAMPLE, "{}", window.text());
    assert_eq!(window.read("right/sub/資料/d.txt"), "the last file\n");
    window.press(Key::Backspace);

    window.select("nested.zip");
    window.press(Key::Enter);
    window.select("inner.rar");
    window.press(Key::Enter);
    assert_eq!(window.names(0), SAMPLE, "{}", window.text());
    window.select("a.txt");
    window.press(Key::F3);
    assert!(window.has("first"), "{}", window.text());
    window.press(Key::Escape);
    window.press(Key::Backspace);
    window.press(Key::Backspace);

    // One folder with one name for all parts.
    window.press_with(CTRL, Key::A);
    for other in ["locked.rar", "nested.zip"] {
        window.select(other);
        window.press(Key::Space);
    }
    window.press_with(ALT_SHIFT, Key::F9);
    let result = "No errors in “rar5-parts.part1.rar”, 7 files were read";
    assert!(window.has(result), "{}", window.text());
    window.press_with(ALT, Key::F9);
    window.click("Into a folder “rar5-parts”");
    window.answer("Extract");
    assert_eq!(window.read("right/rar5-parts/-dash"), "dash\n");
    // It can only be read.
    window.select(&parts[0]);
    window.press(Key::Enter);
    window.press(Key::Delete);
    assert_eq!(window.names(0), SAMPLE, "{}", window.text());
}
