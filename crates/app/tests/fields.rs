//! The menu of the fields for text.

mod common;

use common::{CTRL, SHIFT, Window};
use egui::{Key, vec2};

#[test]
fn text_is_cut_copied_and_pasted() {
    let mut window = Window::new(&[]);
    window.press(Key::F7);
    window.type_text("one two");
    // Nothing is selected.
    window.right_click_field("Name");
    let offered = |window: &Window| {
        ["Cut", "Copy", "Paste", "Delete", "Select all"].map(|entry| window.is_offered(entry))
    };
    assert_eq!(offered(&window), [false, false, true, false, true]);
    window.click_menu("Select all");
    assert_eq!(window.focused().as_deref(), Some("Name"));
    // The click is in the selection, which stays.
    window.right_click_field("Name");
    assert_eq!(offered(&window), [true; 5]);
    window.click_menu("Copy");
    assert_eq!(window.clipboard, "one two");
    assert_eq!(window.field("Name"), "one two");

    window.right_click_field("Name");
    window.click_menu("Cut");
    assert_eq!(window.field("Name"), "");
    window.right_click_field("Name");
    assert_eq!(offered(&window), [false, false, true, false, false]);
    window.click_menu("Paste");
    window.right_click_field("Name");
    window.click_menu("Paste");
    assert_eq!(window.field("Name"), "one twoone two");

    window.press_with(CTRL, Key::A);
    window.right_click_field("Name");
    window.click_menu("Delete");
    assert_eq!(window.field("Name"), "");
    assert_eq!(window.clipboard, "one two", "nothing else was copied");
}

#[test]
fn a_menu_does_not_end_typing() {
    let mut window = Window::new(&[("a.txt", "")]);
    // The path
    window.press_with(CTRL, Key::L);
    let path = window.field("Path");
    window.right_click_field("Path");
    window.press(Key::ArrowDown);
    window.press(Key::Enter);
    assert!(window.text().contains(" Select all"), "{}", window.text());
    window.press(Key::Escape);
    assert!(!window.text().contains(" Select all"), "{}", window.text());
    assert_eq!(window.field("Path"), path);
    window.right_click_field("Path");
    window.click_menu("Copy");
    assert_eq!(window.clipboard, path);
    // A click elsewhere closes the menu first.
    window.right_click_field("Path");
    window.click("a.txt");
    assert!(!window.text().contains(" Select all"), "{}", window.text());
    assert_eq!(window.field("Path"), path);
    window.press(Key::Escape);
    assert_eq!(window.focused().as_deref(), Some("Left pane"));

    // A name in the list
    window.select("a.txt");
    window.press(Key::F2);
    window.right_click_field("New name");
    window.press(Key::Escape);
    window.right_click_field("New name");
    window.click_menu("Select all");
    window.type_text("b");
    window.press(Key::Enter);
    assert!(window.path("left/b").exists());

    // The filter
    window.type_text("x");
    window.right_click_field("Filter");
    window.click_menu("Select all");
    window.right_click_field("Filter");
    window.click_menu("Delete");
    assert_eq!(window.app().panes[0].tab().filter(), "");
}

#[test]
fn passwords_are_not_copied() {
    let mut window = Window::new(&[("a", "")]);
    window.press_with(CTRL, Key::Comma);
    window.click_last("Network");
    window.click_combo("Proxy server");
    window.click("HTTP");
    window.click_field("Password");
    window.type_text("secret");
    window.press_with(CTRL, Key::A);
    window.right_click_field("Password");
    let entries = ["Cut", "Copy", "Paste", "Delete", "Select all"];
    let offered = entries.map(|entry| window.is_offered(entry));
    assert_eq!(offered, [false, false, true, true, true]);
    window.press(Key::Escape);
    window.event(egui::Event::Copy);
    window.event(egui::Event::Cut);
    assert_eq!(window.clipboard, "");
}

#[test]
fn fields_inside_of_menus_have_one_too() {
    let mut window = Window::new(&[("a", "")]);
    window.press_with(CTRL, Key::A);
    window.press_with(CTRL, Key::M);
    window.click_menu("Saved rules");
    window.click_field("Name of this rule");
    window.type_text("one");
    window.right_click_field("Name of this rule");
    window.click_menu("Select all");
    window.right_click_field("Name of this rule");
    window.click_menu("Cut");
    assert_eq!(window.clipboard, "one");
    window.right_click_field("Name of this rule");
    window.press(Key::Escape);
    assert!(!window.text().contains(" Select all"), "{}", window.text());
    assert_eq!(window.field("Name of this rule"), "", "it is still there");
    // Now the menu around it.
    window.press(Key::Escape);
    assert!(!window.has("Name of this rule"), "{}", window.text());
    assert!(window.text().contains("Saved rules"), "{}", window.text());
}

#[test]
fn a_right_click_never_selects() {
    let mut window = Window::new(&[]);
    window.press(Key::F7);
    window.type_text("one two three");
    let field = window.place_of_field("Name");
    let start = field.left_center() + vec2(12.0, 0.0);
    // Outside of the selection, it moves the cursor.
    window.press(Key::Home);
    for _ in 0..3 {
        window.press_with(SHIFT, Key::ArrowRight);
    }
    window.right_click_at(start + vec2(70.0, 0.0));
    assert!(!window.is_offered("Copy"));
    window.press(Key::Escape);
    window.type_text("X");
    let text = window.field("Name");
    assert!(text.starts_with("one t") && text.contains('X'), "{text}");
    window.right_drag_at(start, start + vec2(60.0, 0.0));
    window.type_text("Y");
    assert_eq!(
        window.field("Name").len(),
        text.len() + 1,
        "nothing is replaced"
    );
}

#[test]
fn the_editor_takes_back_what_the_menu_did() {
    let mut window = Window::new(&[("a.txt", "one\ntwo\n")]);
    window.select("a.txt");
    window.press(Key::F4);
    window.wait("the text", |w| w.app().is_idle());
    let at = window.long_field().0.left_top() + vec2(8.0, 8.0);
    window.press_with(CTRL, Key::A);
    window.right_click_at(at);
    window.click_menu("Cut");
    assert_eq!(window.clipboard, "one\ntwo\n");
    assert_eq!(window.long_field().1, "");
    window.press_with(CTRL, Key::Z);
    assert_eq!(window.long_field().1, "one\ntwo\n");
    // Escape only closes the menu, and not the editor.
    window.right_click_at(at);
    window.press(Key::Escape);
    window.press_with(CTRL, Key::End);
    // The menu is about the place of the click.
    window.right_click_at(at);
    window.click_menu("Paste");
    assert_eq!(window.long_field().1, "oone\ntwo\nne\ntwo\n");
}

#[test]
fn numbers_have_the_same_menu() {
    let mut window = Window::new(&[("a", "")]);
    window.press_with(CTRL, Key::Comma);
    window.click("File operations");
    let label = "Ask how to overwrite files larger than";
    let number = window.place_of_number(label).left_center() + vec2(10.0, 0.0);
    window.right_click_at(number);
    assert!(window.is_offered("Copy"), "all of it is selected");
    window.click_menu("Copy");
    assert_eq!(window.clipboard, "100");
    window.type_text("7");
    window.right_click_at(number);
    window.click_menu("Select all");
    window.right_click_at(number);
    window.click_menu("Cut");
    assert_eq!(window.clipboard, "7");
    window.type_text("12");
    window.press(Key::Enter);
    assert_eq!(window.app().settings.large_file, 12);
}

#[test]
fn facts_can_be_copied() {
    let mut window = Window::new(&[("a.txt", "12345")]);
    window.select("a.txt");
    window.press_with(common::ALT, Key::Enter);
    window.wait("the size", |w| w.text().contains("5 bytes"));
    let folder = window.path("left").display().to_string();
    let place = window.places_of(&folder)[0];
    window.right_click_at(place.left_center() + vec2(10.0, 0.0));
    assert!(!window.text().contains(" Paste"), "{}", window.text());
    window.type_text("nothing changes");
    window.click_menu("Select all");
    window.right_click_at(place.left_center() + vec2(10.0, 0.0));
    window.click_menu("Copy");
    assert_eq!(window.clipboard, folder);
    window.type_text("nothing changes");
    assert_eq!(window.places_of(&folder)[0], place);
}
