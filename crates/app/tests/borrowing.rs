//! Files on servers and in archives that other programs open.

mod common;

use common::{SHIFT, Window, server::Server, zip};
use egui::Key;
use ferro_app::settings::{Settings, Theme};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering::Relaxed},
};

const WHICH: &str = "Which “a.txt” do you want to open?";
const UPLOAD: &str = "Upload the changes to “a.txt”?";

/// Shows these files on a server in the left pane.
fn window(settings: Settings, files: &[(&str, &[u8])]) -> (Window, Arc<Server>) {
    let mut window = Window::with_settings(&[], settings);
    for (name, data) in files {
        let file = window.path("left").join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, data).unwrap();
    }
    *window.programs.opened.lock().unwrap() = Some(Vec::new());
    let server = Server::show(&mut window);
    (window, server)
}

/// The files that other programs were asked to open since the last time.
fn opened(window: &Window) -> Vec<PathBuf> {
    let mut opened = window.programs.opened.lock().unwrap();
    std::mem::take(opened.as_mut().unwrap())
}

/// Opens a file with its usual program, which gets a copy.
fn open(window: &mut Window, name: &str) -> PathBuf {
    window.select(name);
    window.press(Key::Enter);
    opened_one(window)
}

fn opened_one(window: &Window) -> PathBuf {
    let opened = opened(window);
    let [file] = opened.as_slice() else {
        panic!("{opened:?}\n{}", window.text())
    };
    file.clone()
}

fn read(file: &Path) -> String {
    fs::read_to_string(file).unwrap()
}

#[test]
fn a_file_is_fetched_once_until_it_changes() {
    let files: &[(&str, &[u8])] = &[
        ("a.txt", b"first"),
        ("one/a.txt", b"in one"),
        ("two/a.txt", b"in two"),
    ];
    let (mut window, server) = window(Settings::default(), files);
    let first = open(&mut window, "a.txt");
    assert_eq!(read(&first), "first");
    for _ in 0..2 {
        assert_eq!(open(&mut window, "a.txt"), first);
    }
    // For any other program as well.
    window.press_with(SHIFT, Key::Enter);
    window.press(Key::Enter);
    let started = window.programs.started.lock().unwrap().clone();
    assert_eq!(started, [("Writer".to_owned(), first.clone())]);
    assert_eq!(server.reads.load(Relaxed), 1);

    // The same size, but another time.
    fs::write(window.path("left/a.txt"), "other").unwrap();
    let second = open(&mut window, "a.txt");
    assert_ne!(second, first);
    assert_eq!(
        (read(&first), read(&second)),
        ("first".into(), "other".into())
    );
    assert_eq!(open(&mut window, "a.txt"), second);
    assert_eq!(server.reads.load(Relaxed), 2);

    // The name alone does not make it the same.
    for (index, folder) in ["one", "two", "one", "two"].into_iter().enumerate() {
        window.select(folder);
        window.press(Key::Enter);
        let copy = open(&mut window, "a.txt");
        assert_eq!(read(&copy), format!("in {folder}"));
        assert_eq!(server.reads.load(Relaxed), 3 + index.min(1) as u64);
        window.press(Key::Backspace);
    }

    // If a program has deleted it, it is there again.
    fs::remove_file(&second).unwrap();
    assert_eq!(read(&open(&mut window, "a.txt")), "other");
    // One that the server does not know when it is from may have changed.
    let unknown = fs::File::options()
        .write(true)
        .open(window.path("left/a.txt"));
    let minute = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_040);
    unknown.unwrap().set_modified(minute).unwrap();
    let before = open(&mut window, "a.txt");
    assert_ne!(open(&mut window, "a.txt"), before);
}

#[test]
fn a_file_is_fetched_once_for_impatient_users() {
    let (mut window, server) = window(Settings::default(), &[("a.txt", b"first")]);
    window.select("a.txt");
    server.is_slow.store(true, Relaxed);
    for _ in 0..3 {
        window.queue(Key::Enter);
        (0..3).for_each(|_| window.step());
    }
    assert_eq!(window.app().jobs.list.len(), 1);
    assert!(opened(&window).is_empty());
    server.is_slow.store(false, Relaxed);
    window.settle();
    assert_eq!(read(&opened_one(&window)), "first");
    assert_eq!(server.reads.load(Relaxed), 1);
}

#[test]
fn the_user_says_which_version_to_open() {
    let settings = Settings {
        theme: Theme::Dark,
        ..Settings::default()
    };
    let (mut window, server) = window(settings, &[("a.txt", b"first")]);
    let copy = open(&mut window, "a.txt");
    fs::write(&copy, "changed here").unwrap();
    window.wait("the question about changes", |window| window.has(UPLOAD));
    window.answer("Don't upload");
    let ask = |window: &mut Window, answer: &str| {
        window.select("a.txt");
        window.press(Key::Enter);
        assert!(window.has(WHICH), "{}", window.text());
        window.answer(answer);
        assert!(!window.has(WHICH), "{}", window.text());
    };
    ask(&mut window, "Cancel");
    assert!(opened(&window).is_empty());
    window.press(Key::Enter);
    window.picture("which-copy");
    window.press(Key::Escape);
    assert!(opened(&window).is_empty());
    ask(&mut window, "Changed copy");
    assert_eq!(opened_one(&window), copy);
    assert_eq!(server.reads.load(Relaxed), 1);
    ask(&mut window, "Original");
    let original = opened_one(&window);
    assert_eq!(read(&original), "first");
    assert_eq!(read(&copy), "changed here");
    // The user has decided.
    assert_eq!(open(&mut window, "a.txt"), original);
    assert_eq!(server.reads.load(Relaxed), 2);
}

#[test]
fn a_copy_is_as_good_as_the_original_after_the_upload() {
    let (mut window, server) = window(Settings::default(), &[("a.txt", b"first")]);
    let copy = open(&mut window, "a.txt");
    let change = |window: &mut Window, text: &str| {
        fs::write(&copy, text).unwrap();
        window.wait("the question about changes", |window| window.has(UPLOAD));
        window.harness_answer("Upload");
    };
    change(&mut window, "changed here");
    window.settle();
    assert_eq!(window.read("left/a.txt"), "changed here");
    assert_eq!(open(&mut window, "a.txt"), copy);
    assert_eq!(server.reads.load(Relaxed), 1);

    // If somebody else has changed it as well, both can stay. Then it is not the same.
    fs::write(window.path("left/a.txt"), "changed there").unwrap();
    change(&mut window, "mine");
    window.wait("a conflict", |window| window.has("“a.txt” exists already"));
    window.answer("Keep both");
    assert_eq!(window.read("left/a (2).txt"), "mine");
    let original = open(&mut window, "a.txt");
    assert_ne!(original, copy);
    assert_eq!(read(&original), "changed there");
}

#[test]
fn copies_that_cannot_go_back_are_opened_again_as_well() {
    let archive = zip(&[("a.txt", b"first"), ("b.txt", b"second")]);
    let (mut window, server) = window(Settings::default(), &[("files.zip", &archive)]);
    server.is_read_only.store(true, Relaxed);
    window.select("files.zip");
    window.press(Key::Enter);
    let copy = open(&mut window, "a.txt");
    assert!(copy.metadata().unwrap().permissions().readonly());
    assert_eq!(open(&mut window, "a.txt"), copy);
    // Also after the archive was left.
    window.press(Key::Backspace);
    window.press(Key::Enter);
    assert_eq!(open(&mut window, "a.txt"), copy);

    let archive = zip(&[("a.txt", b"another"), ("b.txt", b"second")]);
    fs::write(window.path("left/files.zip"), archive).unwrap();
    window.press(Key::Backspace);
    window.press(Key::Enter);
    let other = open(&mut window, "a.txt");
    assert_eq!(
        (read(&copy), read(&other)),
        ("first".into(), "another".into())
    );
}
