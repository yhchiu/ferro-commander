//! Temporary files, their folder and their limit.

mod common;

use common::{CTRL, SHIFT, Window, zip};
use egui::Key;
use ferro_app::{
    keys::Command,
    settings::{Settings, Theme},
};
use std::{
    fs,
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

/// All windows of this program have the same place for temporary files, so there is one
/// test at a time.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// So many bytes that cannot be made smaller.
fn noise(len: usize) -> Vec<u8> {
    let mut state = 1u64;
    let next = |_| {
        state = state.wrapping_mul(6_364_136_223_846_793_005);
        state = state.wrapping_add(1);
        (state >> 56) as u8
    };
    (0..len).map(next).collect()
}

/// Temporary files go to this folder and can take so many megabytes.
fn settings(folder: &Path, limit: u64) -> Settings {
    Settings {
        temporary_folder: folder.display().to_string(),
        limit_temporary: true,
        temporary_limit: limit,
        ..Settings::default()
    }
}

fn window(settings: Settings, name: &str, data: &[u8]) -> Window {
    let mut window = Window::with_settings(&[], settings);
    fs::write(window.path("left").join(name), data).unwrap();
    window.press_with(CTRL, Key::R);
    window.select(name);
    window
}

fn used() -> u64 {
    common::temporary().state().unwrap().used
}

/// How many folders and files with names there are.
fn count(folder: &Path) -> usize {
    let homes = folder.read_dir().unwrap();
    let files = homes.flat_map(|home| home.unwrap().path().read_dir().unwrap());
    // Every program has a file that tells whether it runs.
    let files = files.filter(|file| file.as_ref().unwrap().file_name() != "lock");
    files.count()
}

#[test]
fn archives_in_archives_need_room() {
    let _alone = alone();
    let folder = tempfile::tempdir().unwrap();
    let inner = zip(&[("large", &noise(3 << 20)), ("a.txt", b"first")]);
    let outer = zip(&[("inner.zip", &inner)]);
    let mut window = window(settings(folder.path(), 2), "outer.zip", &outer);
    window.press(Key::Enter);
    window.select("inner.zip");
    window.press(Key::Enter);
    let text = window.text();
    assert!(
        text.contains("not enough room for temporary files"),
        "{text}"
    );
    assert!(text.contains(&folder.path().display().to_string()));
    assert!(text.contains("may not take more than 2.00 MB"), "{text}");
    assert_eq!(used(), 0);

    window.app().settings.temporary_limit = 5;
    let settings = window.app().settings.clone();
    common::temporary().choose(settings.temporary());
    window.press_with(CTRL, Key::R);
    if window.names(0) == ["inner.zip"] {
        window.select("inner.zip");
        window.press(Key::Enter);
    }
    assert_eq!(window.names(0), ["a.txt", "large"], "{}", window.text());
    assert!(used() >= 3 << 20);
    drop(window);
    assert_eq!(used(), 0);
}

#[test]
fn copies_for_other_programs_need_room() {
    let _alone = alone();
    let folder = tempfile::tempdir().unwrap();
    // An archive that cannot be changed, so nobody waits for changes of the copy.
    let files = zip(&[("large", &noise(3 << 20))]);
    let data = [b"#!/bin/sh\nexit\n".to_vec(), files].concat();
    let mut window = window(settings(folder.path(), 2), "files.zip", &data);
    window.press(Key::Enter);
    window.select("large");
    let open = |window: &mut Window| {
        window.press_with(SHIFT, Key::Enter);
        window.queue(Key::Enter);
        window.wait("the question", |window| {
            window.has("There may not be enough space")
        });
    };
    open(&mut window);
    let text = window.text();
    assert!(
        text.contains("not enough room for temporary files"),
        "{text}"
    );
    assert!(text.contains("3.00 MB are needed."), "{text}");
    assert!(text.contains("may not take more than 2.00 MB"), "{text}");
    window.click_last("Stop");
    window.settle();
    assert!(window.programs.started.lock().unwrap().is_empty());
    assert_eq!((count(folder.path()), used()), (0, 0), "{}", window.text());

    // Whoever wants it nevertheless gets as much as is allowed.
    open(&mut window);
    window.harness_answer("Continue anyway");
    window.wait("the message", |window| window.has("Try again"));
    let text = window.text();
    assert!(
        text.contains("There is not enough room for temporary files"),
        "{text}"
    );
    assert!(used() <= 2 << 20);
    // The message leads to the settings, and the question waits until these are closed.
    window.picture("temporary-full");
    window.harness_click("Settings for temporary files");
    window.wait("the settings", |window| {
        window.text().contains("Never more than")
    });
    let text = window.text();
    assert!(!text.contains("There is not enough room"), "{text}");
    window.app().settings.temporary_limit = 5;
    let choice = window.app().settings.temporary();
    common::temporary().choose(choice);
    window.queue(Key::Escape);
    window.wait("the message", |window| window.has("Try again"));
    window.harness_answer("Try again");
    window.settle();
    let started = window.programs.started.lock().unwrap().clone();
    let copy = &started[0].1;
    assert!(copy.starts_with(folder.path()), "{copy:?}");
    assert_eq!(fs::metadata(copy).unwrap().len(), 3 << 20);
    assert_eq!(used(), 3 << 20);
    drop(window);
}

#[test]
fn the_settings_show_where_temporary_files_are() {
    let _alone = alone();
    let folder = tempfile::tempdir().unwrap();
    for theme in [Theme::Light, Theme::Dark] {
        let settings = Settings {
            theme,
            ..Settings::default()
        };
        let mut window = Window::with_settings(&[], settings);
        window.app().run(Command::Settings);
        window.settle();
        window.click("Temporary files");
        window.wait("the folder", |window| window.text().contains("Now in "));
        window.click_field("Folder, or empty for the usual one");
        window.type_text("somewhere");
        window.wait("the message", |window| {
            window.text().contains("The folder above cannot be used")
        });
        window.picture(&format!("temporary-wrong-{theme:?}"));
        window.press_with(CTRL, Key::A);
        window.type_text(&folder.path().display().to_string());
        let expected = format!("Now in {}", folder.path().display());
        window.wait("the other folder", |window| {
            window.text().contains(&expected)
        });
        // Nobody else sees that somebody types there.
        assert_eq!(folder.path().read_dir().unwrap().count(), 0);
        assert!(
            window.text().contains("0 B are in use."),
            "{}",
            window.text()
        );
        window.click_check_box("Never more than");
        assert!(window.app().settings.limit_temporary);
        window.picture(&format!("temporary-{theme:?}"));
        window.press(Key::Escape);
        let choice = window.app().settings.temporary();
        assert_eq!(choice.folder.as_deref(), Some(folder.path()));
        assert_eq!(choice.limit, Some(10_000 << 20));
    }
}
