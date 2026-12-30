//! Searching, renaming many files, comparing folders and the settings.

mod common;

use common::{ALT, CTRL, SHIFT, Window};
use egui::Key;
use ferro_app::settings::{Settings, Theme, ThumbnailSize};
use std::fs;

#[test]
fn files_are_found_by_name_and_content() {
    let mut window = Window::new(&[
        ("notes.txt", "nothing of interest"),
        ("deep/er/letter.txt", "Dear Reader"),
        ("deep/letter.png", "dear reader"),
        ("deep/list.txt", "one\ntwo"),
    ]);
    window.press_with(ALT, Key::F7);
    window.type_text("*.txt");
    window.press(Key::Tab);
    window.type_text("dear");
    window.press(Key::Enter);
    assert!(window.has("letter.txt"), "{}", window.text());
    assert!(!window.has("list.txt") && !window.has("letter.png"));
    assert!(window.has("1 found in 3 folders"));
    window.picture("search");

    // The file can be looked at without losing the results.
    window.press(Key::F3);
    assert!(window.has("Dear Reader"));
    window.press(Key::Escape);
    assert!(window.has("letter.txt"));

    window.press(Key::Enter);
    assert_eq!(window.names(0), ["letter.txt"]);
    assert_eq!(window.cursor(), "letter.txt");
    window.press_with(CTRL, Key::F);
    assert!(window.has("1 found in 3 folders"), "the results are kept");
    window.press(Key::Escape);
    assert!(!window.has("1 found in 3 folders"));
}

#[test]
fn regular_expressions_and_folders_to_leave_out() {
    let mut window = Window::new(&[
        ("IMG_01.txt", "price: 100"),
        ("my IMG_02.txt", "price: 20"),
        ("node_modules/IMG_03.txt", "price: 300"),
        ("notes.txt", "no price: 400"),
    ]);
    window.press_with(ALT, Key::F7);
    window.type_text(r"^img_\d+");
    window.press(Key::Enter);
    assert!(window.has("Nothing found"), "not yet a regular expression");
    window.click("Name is a regular expression");
    window.answer("Search");
    assert!(window.has("IMG_01.txt") && window.has("IMG_03.txt"));
    assert!(!window.has("my IMG_02.txt"));

    window.click_field("Folders to leave out");
    window.type_text("node_modules");
    window.press(Key::Enter);
    assert!(window.has("IMG_01.txt") && !window.has("IMG_03.txt"));

    // What is wrong is said while typing.
    window.click_field("Text in the file");
    window.type_text("^price: (");
    let is_wrong = |window: &Window| window.text().contains("The regular expression is not");
    assert!(!is_wrong(&window));
    window.click("Text is a regular expression");
    assert!(is_wrong(&window), "{}", window.text());
    window.click_field("Text in the file");
    window.press(Key::Enter);
    assert!(window.has("IMG_01.txt"), "nothing was started");
    window.picture("search-regex");
    window.type_text(r"\d{3})$");
    assert!(!is_wrong(&window));
    window.click("Name is a regular expression");
    window.click_field("Name, such as *.txt; report");
    window.press_with(CTRL, Key::A);
    window.type_text("*.txt");
    window.press(Key::Enter);
    assert!(window.has("IMG_01.txt"), "{}", window.text());
    assert!(!window.has("notes.txt") && !window.has("my IMG_02.txt"));
}

/// Searches for pictures and shows them in the left pane.
fn found_pictures() -> Window {
    let mut window = Window::new(&[
        ("a.png", "top"),
        ("one/a.png", "one"),
        ("one/b.png", "one b"),
        ("two/deep/a.png", "deep"),
        ("two/c.txt", "no picture"),
    ]);
    window.press_with(ALT, Key::F7);
    window.type_text("*.png");
    window.press(Key::Enter);
    window.click("Show in pane");
    window
}

#[test]
fn results_are_worked_with_in_a_pane() {
    let mut window = found_pictures();
    assert_eq!(window.names(0), ["a.png", "a.png", "a.png", "b.png"]);
    assert!(window.has("Results"), "{}", window.text());
    window.click("Folder");
    assert_eq!(window.names(0), ["a.png", "a.png", "b.png", "a.png"]);
    window.picture("results-in-pane");

    // Both are called a.png, and there is place for one.
    window.select("one/a.png");
    window.press(Key::Insert);
    window.select("two/deep/a.png");
    window.press(Key::Insert);
    window.press(Key::F5);
    window.harness_press(Key::Enter);
    window.wait("a question", |window| window.has("Keep both"));
    window.answer("Keep both");
    assert_eq!(window.names(1), ["a (2).png", "a.png"]);
    let mut contents = [window.read("right/a.png"), window.read("right/a (2).png")];
    contents.sort();
    assert_eq!(contents, ["deep", "one"]);

    window.select("one/b.png");
    window.press(Key::F6);
    window.press(Key::Enter);
    assert_eq!(window.read("right/b.png"), "one b");
    assert_eq!(window.names(0), ["a.png", "a.png", "a.png"]);

    window.select("two/deep/a.png");
    window.press_with(SHIFT, Key::Delete);
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["a.png", "a.png"]);
    assert!(window.path("left/two/deep").exists());
    assert!(!window.path("left/two/deep/a.png").exists());

    // Back leads to the folder that was shown before, and forward to the list.
    window.press_with(ALT, Key::ArrowLeft);
    assert_eq!(window.names(0), ["one", "two", "a.png"]);
    window.press_with(ALT, Key::ArrowRight);
    assert_eq!(window.names(0), ["a.png", "a.png"]);
    window.press(Key::Backspace);
    assert_eq!(window.names(0), ["one", "two", "a.png"]);
}

#[test]
fn results_are_renamed() {
    let mut window = found_pictures();
    window.select("one/b.png");
    window.press(Key::F2);
    window.type_text("z");
    window.press(Key::Enter);
    assert_eq!(window.read("left/one/z.png"), "one b");
    assert_eq!(window.cursor(), "z.png");
    assert_eq!(window.names(0), ["a.png", "a.png", "a.png", "z.png"]);

    // The same new name is possible in different folders.
    window.press_with(CTRL, Key::A);
    window.press_with(CTRL, Key::M);
    window.type_text("new [N]");
    window.press(Key::Enter);
    window.picture("rename-results");
    for name in ["new a", "one/new a", "one/new z", "two/deep/new a"] {
        assert!(window.path(&format!("left/{name}.png")).exists(), "{name}");
    }
    window.click("Undo");
    assert_eq!(window.read("left/two/deep/a.png"), "deep");
    window.press(Key::Escape);
    assert_eq!(window.names(0), ["a.png", "a.png", "a.png", "z.png"]);

    // What is new is shown where it is.
    window.press(Key::F7);
    window.type_text("fresh");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["fresh", "one", "two", "a.png"]);
    assert_eq!(window.cursor(), "fresh");
}

#[test]
fn searches_can_be_narrowed() {
    let big = "x".repeat(3000);
    let mut window = Window::new(&[("small", "x"), ("big", &big), ("sub/big too", &big)]);
    window.press_with(ALT, Key::F7);
    window.click_field("Not smaller than");
    window.type_text("2 bananas");
    window.press(Key::Enter);
    assert!(window.has("Write sizes like 300 KB, 10 MB or 1.5 GB."));
    window.press_with(CTRL, Key::A);
    window.type_text("2 KB");
    window.press(Key::Enter);
    assert!(window.has("big") && window.has("big too") && !window.has("small"));
    window.click("Subfolders too");
    window.answer("Search");
    assert!(window.has("big") && !window.has("big too"));

    window.click_field("Not smaller than");
    window.press_with(CTRL, Key::A);
    window.type_text("5 GB");
    window.press(Key::Enter);
    assert!(window.has("Nothing found"), "{}", window.text());
}

#[test]
fn many_files_are_renamed_and_back() {
    let mut window = Window::new(&[("b.JPG", "b"), ("a.JPG", "a"), ("c.txt", "c"), ("x-1", "")]);
    window.type_text("+");
    window.press_with(CTRL, Key::A);
    window.type_text("*.jpg; c*");
    window.press(Key::Enter);
    window.press_with(CTRL, Key::M);
    window.press_with(CTRL, Key::A);
    window.type_text("photo [C]");
    assert!(window.has("→ photo 1.JPG") && window.has("→ photo 3.txt"));
    window.click_field("Extension");
    window.press_with(CTRL, Key::A);
    window.type_text("jpeg");
    window.picture("rename-many");
    window.press(Key::Enter);
    assert_eq!(window.read("left/photo 1.jpeg"), "a");
    assert_eq!(window.read("left/photo 2.jpeg"), "b");
    assert!(window.has("✓ photo 1.jpeg"), "{}", window.text());

    window.click("Undo");
    assert_eq!(window.read("left/b.JPG"), "b");
    assert!(!window.path("left/photo 1.jpeg").exists());

    // Names that are not possible.
    window.click_field("Name");
    window.press_with(CTRL, Key::A);
    window.type_text("same");
    assert!(window.has("3 names are not possible"), "{}", window.text());
    window.press(Key::Enter);
    assert!(window.path("left/b.JPG").exists());
    window.press(Key::Escape);
    assert_eq!(window.names(0), ["a.JPG", "b.JPG", "c.txt", "x-1"]);
}

#[test]
fn rules_for_renaming_are_saved() {
    let mut window = Window::new(&[("b.JPG", "b"), ("a.JPG", "a")]);
    window.press_with(CTRL, Key::A);
    window.press_with(CTRL, Key::M);
    window.press_with(CTRL, Key::A);
    window.type_text("photo [C]");
    window.click_menu("Saved rules");
    window.click_field("Name of this rule");
    window.type_text("Photos");
    window.click("Save rule");
    window.click_menu("Saved rules");
    window.click_field("Name of this rule");
    window.press_with(CTRL, Key::A);
    window.type_text("Another");
    window.press(Key::Enter);
    window.press(Key::Escape);

    let mut window = window.restart();
    window.press_with(CTRL, Key::A);
    window.press_with(CTRL, Key::M);
    assert!(!window.has("→ photo 1.JPG"));
    window.click_menu("Saved rules");
    window.picture("rename-rules");
    window.click("Photos");
    assert!(window.has("→ photo 1.JPG") && window.has("→ photo 2.JPG"));
    window.click_menu("Saved rules");
    window.click("Remove “Another”");
    let names = |window: &mut Window| {
        let rules = window.app().settings.renaming.iter();
        rules.map(|rule| rule.name.clone()).collect::<Vec<_>>()
    };
    assert_eq!(names(&mut window), ["Photos"]);
    // Nothing was renamed so far.
    assert!(window.path("left/a.JPG").exists());
}

#[test]
fn folders_are_compared() {
    let mut window = Window::new(&[("same", "1"), ("other", "22"), ("left only", "")]);
    for (name, content) in [("same", "1"), ("other", "1"), ("right only", "")] {
        fs::write(window.path("right").join(name), content).unwrap();
    }
    window.press_with(CTRL, Key::R);
    window.press(Key::Tab);
    window.press_with(CTRL, Key::R);
    window.press_with(SHIFT, Key::F2);
    assert!(window.has("Marked what is new or newer: 2 left, 2 right"));
    let marked = |window: &mut Window, side: usize| {
        let tab = window.app().panes[side].tab();
        let chosen = tab.chosen().into_iter().map(|entry| entry.name.clone());
        chosen.collect::<Vec<_>>()
    };
    let mut left = marked(&mut window, 0);
    left.sort();
    assert_eq!(left, ["left only", "other"]);
    assert_eq!(marked(&mut window, 1).len(), 2);
}

#[test]
fn settings_take_effect_and_are_kept() {
    let mut window = Window::new(&[(".hidden", "")]);
    window.press_with(CTRL, Key::Comma);
    window.click_combo("Language");
    window.click("繁體中文");
    assert!(window.has("設定"), "{}", window.text());
    window.click_combo("配色");
    window.click("淺色");
    window.click("檔案清單");
    window.click("顯示隱藏檔");
    window.scroll("顯示隱藏檔", 500.0);
    window.click_combo("縮圖大小");
    window.click("大");
    window.click("伺服器上的檔案也顯示縮圖");
    window.click("檔案操作");
    window.click_number("覆寫大檔案前先詢問方式，門檻為");
    window.press_with(CTRL, Key::A);
    window.type_text("250");
    window.press(Key::Enter);
    window.click_check_box("覆寫大檔案前先詢問方式，門檻為");
    window.picture("settings-zh");
    window.click("外觀");
    window.click_combo("縮放");
    window.click("125 %");
    window.picture("settings-zoomed");
    window.answer("關閉");
    assert_eq!(window.names(0), [".hidden"]);

    let mut window = window.restart();
    let settings = &window.app().settings;
    let expected = Settings {
        language: ferro_app::i18n::Language::TraditionalChinese,
        theme: Theme::Light,
        zoom: 1.25,
        show_hidden: true,
        thumbnail_size: ThumbnailSize::Large,
        server_thumbnails: true,
        ask_for_large_files: false,
        large_file: 250,
        window: settings.window.clone(),
        ..Default::default()
    };
    assert_eq!(*settings, expected);
    assert_eq!(window.names(0), [".hidden"]);
}

#[test]
fn settings_are_sorted_into_categories() {
    let mut window = Window::new(&[]);
    window.press_with(CTRL, Key::Comma);
    window.picture("settings-appearance");
    assert!(window.has("Language") && !window.has("Show hidden files"));

    // The keyboard starts in the list of categories.
    window.press(Key::ArrowDown);
    window.picture("settings-list");
    assert!(window.has("Show hidden files") && !window.has("Language"));
    window.press(Key::Tab);
    window.press(Key::Space);
    assert!(window.app().settings.show_hidden);
    window.press_with(SHIFT, Key::Tab);
    window.press(Key::End);
    window.picture("settings-plugins");
    assert!(window.has("Memory"), "the plugins are listed");
    window.press(Key::ArrowDown);
    assert!(window.has("Memory"), "the last one stays");
    window.press(Key::ArrowUp);
    assert!(window.has("Proxy server"));
    window.press(Key::Home);
    window.press(Key::ArrowUp);
    assert!(window.has("Language"));

    // And with the mouse, after which the keys go on from there.
    window.click("File operations");
    window.picture("settings-operations");
    assert!(window.has("Jobs at the same time"));
    window.press(Key::ArrowDown);
    assert!(window.has("Never more than"));
    window.press(Key::ArrowDown);
    assert!(window.has("Terminal program"));
    window.click_field("Terminal program");
    window.type_text("xterm");
    window.press(Key::ArrowUp);
    assert!(
        window.has("Terminal program"),
        "that was meant for the field"
    );
    window.press(Key::Escape);
    assert!(!window.has("Terminal program"));
    assert_eq!(window.app().settings.terminal, "xterm");
}

#[test]
fn narrow_windows_have_room_for_the_settings() {
    let mut window = Window::new(&[]);
    window.resize([520.0, 400.0]);
    window.press_with(CTRL, Key::Comma);
    window.picture("settings-narrow");
    assert!(window.has("Language"));
    window.click_combo("Category");
    window.click("File list");
    assert!(window.has("Show hidden files") && !window.has("Language"));
    window.click("Narrow rows");
    // It is the same category at the side.
    window.resize([1200.0, 760.0]);
    assert!(window.has("Show hidden files") && window.has("Appearance"));
    window.answer("Close");
    assert!(window.app().settings.compact);
}
