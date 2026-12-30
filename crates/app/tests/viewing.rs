//! Files that open in the viewer instead of the usual program.

mod common;

use common::{CTRL, Window, zip};
use egui::Key;
use ferro_app::{
    keys::Command,
    settings::{Settings, Theme},
};
use std::{fs, io::Cursor};

const FILES: &[(&str, &str)] = &[
    ("a.txt", "a text"),
    ("b.MD", "# An article"),
    ("c.rs", "fn main() {}"),
    ("page.html", "<p>A page</p>"),
    ("song.mp3", "ID3"),
    ("unknown", "nobody knows"),
];

fn window() -> Window {
    let settings = Settings {
        open_in_viewer: true,
        ..Settings::default()
    };
    let window = Window::with_settings(FILES, settings);
    *window.programs.opened.lock().unwrap() = Some(Vec::new());
    window
}

/// The names of the files that were opened with their usual programs.
fn opened(window: &Window) -> Vec<String> {
    let opened = window.programs.opened.lock().unwrap();
    let name = |file: &std::path::PathBuf| file.file_name().unwrap().to_string_lossy().into_owned();
    opened.iter().flatten().map(name).collect()
}

/// Whether the viewer covers the panes.
fn is_viewer(window: &Window) -> bool {
    !window.has("Left pane")
}

fn check_viewer(window: &mut Window, content: &str) {
    window.wait(content, |w| is_viewer(w) && w.text().contains(content));
    window.press(Key::Escape);
    assert!(!is_viewer(window));
}

#[test]
fn files_that_the_viewer_knows_open_there() {
    let mut window = window();
    let mut picture = Cursor::new(Vec::new());
    let image = image::RgbImage::from_pixel(40, 30, image::Rgb([200, 60, 20]));
    image
        .write_to(&mut picture, image::ImageFormat::Png)
        .unwrap();
    fs::write(window.path("left/d.png"), picture.into_inner()).unwrap();
    window.press_with(CTRL, Key::R);
    for (name, content) in [
        ("a.txt", "a text"),
        ("b.MD", "An article"),
        ("c.rs", "fn main() {}"),
        ("d.png", "40 × 30"),
    ] {
        window.double_click(name);
        check_viewer(&mut window, content);
        window.select(name);
        window.press(Key::Enter);
        check_viewer(&mut window, content);
    }
    assert!(opened(&window).is_empty());
    // The files next to it are a key away, also those with another program.
    window.select("a.txt");
    window.press(Key::Enter);
    window.press(Key::ArrowRight);
    check_viewer(&mut window, "An article");
}

#[test]
fn other_files_open_as_before() {
    let mut window = window();
    // Pages in the browser are more than their text.
    for name in ["page.html", "song.mp3", "unknown"] {
        window.select(name);
        window.press(Key::Enter);
        assert!(!is_viewer(&window), "{name}");
        window.right_click_at(window.place_of(name).center());
        assert!(!window.text().contains("usual program"), "{name}");
        window.press(Key::Escape);
    }
    assert_eq!(opened(&window), ["page.html", "song.mp3", "unknown"]);

    window.app().settings.viewer_exceptions = "*.txt".to_owned();
    window.select("page.html");
    window.press(Key::Enter);
    check_viewer(&mut window, "A page");
    window.select("a.txt");
    window.press(Key::Enter);
    assert!(!is_viewer(&window));
    // Nothing is everything otherwise.
    window.app().settings.viewer_exceptions = " ".to_owned();
    window.press(Key::Enter);
    check_viewer(&mut window, "a text");

    window.app().settings.open_in_viewer = false;
    window.press(Key::Enter);
    assert!(!is_viewer(&window));
    let all = ["page.html", "song.mp3", "unknown", "a.txt", "a.txt"];
    assert_eq!(opened(&window), all);
    window.right_click_at(window.place_of("a.txt").center());
    assert!(window.text().contains("Open with…"), "{}", window.text());
    assert!(!window.text().contains("usual program"));
}

#[test]
fn the_menu_still_has_the_usual_program() {
    let mut window = window();
    window.right_click_at(window.place_of("a.txt").center());
    window.picture("viewing-menu");
    window.click_menu("Open with the usual program");
    assert_eq!(opened(&window), ["a.txt"]);
    assert!(!is_viewer(&window));
    window.right_click_at(window.place_of("a.txt").center());
    window.click_menu("Open");
    check_viewer(&mut window, "a text");
}

#[test]
#[cfg(unix)]
fn links_and_other_viewers_work_as_well() {
    let mut window = window();
    std::os::unix::fs::symlink("a.txt", window.path("left/link.txt")).unwrap();
    std::os::unix::fs::symlink("nowhere", window.path("left/lost.txt")).unwrap();
    window.press_with(CTRL, Key::R);
    window.select("link.txt");
    window.press(Key::Enter);
    check_viewer(&mut window, "a text");
    window.select("lost.txt");
    window.press(Key::Enter);
    check_viewer(&mut window, "does not exist");

    window.app().settings.viewer = r#"sh -c 'cp "$1" "$1.seen"' sh"#.into();
    window.double_click("c.rs");
    window.wait("the other viewer", |w| w.path("left/c.rs.seen").exists());
    assert!(!is_viewer(&window));
}

#[test]
fn files_in_archives_open_there_too() {
    let mut window = window();
    let archive = zip(&[("in.txt", b"in the archive"), ("in.mp3", b"ID3")]);
    fs::write(window.path("left/more.zip"), archive).unwrap();
    window.press_with(CTRL, Key::R);
    window.select("more.zip");
    window.press(Key::Enter);
    window.wait("the archive", |w| w.names(0) == ["in.mp3", "in.txt"]);
    window.double_click("in.txt");
    check_viewer(&mut window, "in the archive");
    window.select("in.mp3");
    window.press(Key::Enter);
    window.wait("the program", |w| opened(w) == ["in.mp3"]);
}

#[test]
fn files_on_servers_open_there_too() {
    let mut window = window();
    window.select("a.txt");
    window.press_with(CTRL, Key::C);
    window.press_with(CTRL, Key::N);
    if window.has("Memory") {
        window.click("Memory");
    }
    window.type_text("files.example");
    window.press(Key::Enter);
    window.wait("the connection", |w| w.names(0).is_empty());
    window.press_with(CTRL, Key::V);
    window.wait("the file", |w| w.names(0) == ["a.txt"]);
    window.double_click("a.txt");
    check_viewer(&mut window, "a text");
    window.right_click_at(window.place_of("a.txt").center());
    window.click_menu("Open with the usual program");
    window.wait("the program", |w| opened(w) == ["a.txt"]);
}

#[test]
fn the_setting_is_with_the_programs() {
    for theme in [Theme::Light, Theme::Dark] {
        let settings = Settings {
            theme,
            ..Settings::default()
        };
        let mut window = Window::with_settings(FILES, settings);
        window.app().run(Command::Settings);
        window.settle();
        window.click("External programs");
        let title = "Open files in the viewer if it can show them";
        assert!(!window.has("Usual values"));
        window.click(title);
        assert!(window.app().settings.open_in_viewer);
        window.click_field("Except for");
        window.press_with(CTRL, Key::A);
        window.type_text("*.md");
        window.picture(&format!("viewing-settings-{theme:?}"));
        window.click("Usual values");
        window.press(Key::Escape);
        let settings = window.app().settings.clone();
        let usual = Settings::default().viewer_exceptions;
        assert_eq!(settings.viewer_exceptions, usual);
    }
}
