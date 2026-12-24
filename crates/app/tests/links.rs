//! Creating links to files and folders.

mod common;

use common::Window;
use egui::Key;

const FILES: &[(&str, &str)] = &[("a.txt", "aaa"), ("b.txt", "bbb"), ("docs/x", "x")];

/// Changing one of them changes the other one.
fn are_the_same(window: &Window, one: &str, other: &str) -> bool {
    std::fs::write(window.path(one), "changed").unwrap();
    window.read(other) == "changed"
}

#[test]
fn a_file_gets_another_name() {
    let mut window = Window::new(FILES);
    window.select("a.txt");
    window.choose("Files", "New link");
    assert!(window.has("Create a link to “a.txt”"), "{}", window.text());
    window.click("Hard link");
    assert!(!window.is_enabled("The path starts at the folder of the link"));
    window.click_field("Name");
    window.press_with(common::CTRL, Key::A);
    window.type_text("same.txt");
    window.picture("link");
    window.press(Key::Enter);
    window.settle();
    assert!(window.names(1).iter().any(|name| name == "same.txt"));
    assert_eq!(window.read("right/same.txt"), "aaa");
    assert!(are_the_same(&window, "right/same.txt", "left/a.txt"));

    // It has to be somewhere, and folders have no second name.
    window.select("docs");
    window.choose("Files", "New link");
    assert!(!window.is_enabled("Hard link"));
    window.press(Key::Escape);
}

#[test]
#[cfg(unix)]
fn links_lead_to_all_chosen_items() {
    let mut window = Window::new(FILES);
    window.press_with(common::CTRL, Key::A);
    window.choose("Files", "New link");
    assert!(window.has("Create a link to 3 items"), "{}", window.text());
    window.click_check_box("The path starts at the folder of the link");
    window.press(Key::Enter);
    window.settle();
    assert_eq!(window.read("right/docs/x"), "x");
    let target = |name| std::fs::read_link(window.path(name)).unwrap();
    assert_eq!(target("right/a.txt").to_str(), Some("../left/a.txt"));
    assert_eq!(target("right/docs").to_str(), Some("../left/docs"));

    // Without that, the whole path is there.
    window.select("b.txt");
    window.choose("Files", "New link");
    window.harness_press(Key::Enter);
    window.wait("the question", |window| window.has("Overwrite"));
    window.answer("Overwrite");
    window.settle();
    let target = std::fs::read_link(window.path("right/b.txt")).unwrap();
    assert_eq!(target, window.path("left/b.txt"));
}
