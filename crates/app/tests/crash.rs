//! What is left of a crash. This is a program of its own because the reports are
//! written for all threads.

mod common;

use common::Window;
use egui::Key;
use ferro_app::{crash, settings::Storage};

#[test]
fn the_user_is_told_about_a_crash_once() {
    let window = Window::new(&[("a.txt", "a")]);
    assert!(!window.has("Something went wrong last time"));
    crash::install(&Storage::new(window.path("config")));
    let name = window.path("left/a.txt");
    let crash = std::thread::Builder::new()
        .name("crashing".into())
        .spawn(move || panic!("cannot read {}", name.display()));
    crash.unwrap().join().unwrap_err();

    let mut window = window.restart();
    assert!(
        window.has("Something went wrong last time"),
        "{}",
        window.text()
    );
    let path = window.path("config").join("crash.txt");
    assert!(window.has(path.to_str().unwrap()), "{}", window.text());
    window.picture("crash");
    let report = window.read("config/crash.txt");
    assert!(report.starts_with("Ferro Commander "), "{report}");
    assert!(report.contains("thread \"crashing\""), "{report}");
    assert!(report.contains("crash.rs:"), "{report}");
    for secret in ["a.txt", "left", window.folder.path().to_str().unwrap()] {
        assert!(!report.contains(secret), "{report}");
    }

    window.answer("Show the report");
    assert!(window.text().contains("crashing"), "{}", window.text());
    window.press(Key::Escape);
    assert!(!window.has("Something went wrong last time"));

    let window = window.restart();
    assert!(!window.has("Something went wrong last time"));
}
