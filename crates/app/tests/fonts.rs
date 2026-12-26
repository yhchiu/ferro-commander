//! Tests about fonts that the user chooses.

mod common;

use common::{CTRL, Window, fonts::fill};
use egui::{FontFamily, Key};
use std::fs;

const INTERFACE: &str = "Font of the interface";
const TEXTS: &str = "Font of texts";
const MISSING: &str =
    "This computer does not have this font. The one that is built in is used instead.";

/// A window with the settings and some fonts to choose from.
fn open() -> Window {
    let mut window = Window::new(&[("a.txt", "some words\nmore")]);
    fill(&window.path("fonts"));
    window.press_with(CTRL, Key::Comma);
    window
}

/// The first fonts of the interface and of texts.
fn used(window: &Window) -> [String; 2] {
    let interface = &window.fonts(&FontFamily::Proportional)[1];
    let texts = &window.fonts(&FontFamily::Monospace)[0];
    [interface.clone(), texts.clone()]
}

const OURS: [&str; 2] = ["inter", "Hack"];

#[test]
fn a_font_for_texts_is_chosen() {
    let mut window = open();
    assert_eq!(used(&window), OURS);
    assert_eq!(window.chosen(TEXTS), "Built in (Hack)");
    window.click_combo(TEXTS);
    assert!(window.has("Ferro Mono"), "{}", window.text());
    assert!(!window.has("Ferro Sans") && !window.has("Ferro Signs"));
    window.picture("fonts-list");
    window.click("Ferro Mono");
    assert!(!window.has("Search fonts"), "the list is closed");
    assert_eq!(window.chosen(TEXTS), "Ferro Mono");
    assert_eq!(window.chosen(INTERFACE), "Built in (Inter)");
    assert_eq!(used(&window), ["inter", "chosen-fixed"]);
    window.picture("fonts-chosen");

    // Its lines are high, so that rows need more space.
    window.press(Key::Escape);
    window.select("a.txt");
    window.press(Key::F3);
    let (first, second) = (window.place_of("some words"), window.place_of("more"));
    assert!(first.height() > 20.0, "{first:?}");
    assert!(second.top() >= first.bottom() - 0.01);
    window.press(Key::Escape);

    window.press_with(CTRL, Key::Comma);
    window.click_combo(TEXTS);
    window.click("Built in (Hack)");
    assert_eq!(used(&window), OURS);
    assert_eq!(window.app().settings.text_font, None);
}

#[test]
fn the_list_is_narrowed_by_typing() {
    let mut window = open();
    window.click_combo(INTERFACE);
    window.type_text("FERRO");
    assert!(window.has("Ferro Mono") && window.has("Ferro Sans"));
    assert!(!window.has("Built in (Inter)"));
    window.press(Key::ArrowDown);
    window.press(Key::Enter);
    assert_eq!(window.chosen(INTERFACE), "Ferro Sans");
    assert_eq!(used(&window), ["chosen-inter", "Hack"]);
    let medium = window.fonts(&FontFamily::Name("medium".into()));
    assert_eq!(medium[..2], ["icons", "chosen-inter-medium"]);

    // Names in other languages can be typed, too.
    window.click_combo(INTERFACE);
    window.type_text("等寬");
    assert!(window.has("Ferro Mono") && !window.has("Ferro Sans"));
    // Escape closes only the list.
    window.press(Key::Escape);
    assert_eq!(window.chosen(INTERFACE), "Ferro Sans");
    window.click_combo(INTERFACE);
    assert!(window.has("Built in (Inter)"), "it begins anew");
    window.type_text("no such font");
    assert!(window.has("Not found"));
    window.press(Key::Enter);
    assert_eq!(used(&window), ["chosen-inter", "Hack"]);
}

#[test]
fn chosen_fonts_come_back() {
    let mut window = open();
    for (label, name) in [(INTERFACE, "Ferro Sans"), (TEXTS, "Ferro Mono")] {
        window.click_combo(label);
        window.click(name);
    }
    let choices = |window: &mut Window| {
        let settings = &window.app().settings;
        [&settings.interface_font, &settings.text_font].map(|font| font.clone().unwrap())
    };
    let before = choices(&mut window);
    let mut window = window.restart();
    assert_eq!(used(&window), ["chosen-inter", "chosen-fixed"]);
    assert_eq!(choices(&mut window), before);

    // The files are somewhere else.
    let [old, new] = ["fonts", "fonts/new"].map(|name| window.path(name));
    fs::create_dir(&new).unwrap();
    fs::rename(old.join("mono.ttf"), new.join("mono.ttf")).unwrap();
    let mut window = window.restart();
    assert_eq!(used(&window), ["chosen-inter", "chosen-fixed"]);
    let [interface, texts] = choices(&mut window);
    assert_eq!(interface, before[0]);
    assert_eq!(texts.family, before[1].family);
    let file = &texts.files[0];
    assert!(file.ends_with("mono.ttf") && file.contains("new"), "{file}");
}

#[test]
fn a_missing_font_is_replaced_until_it_is_there() {
    let mut window = open();
    window.click_combo(TEXTS);
    window.click("Ferro Mono");
    let choice = window.app().settings.text_font.clone();
    assert!(choice.is_some() && !window.has(MISSING));
    // Windows does not rename folders with files that are in use.
    let [font, away] = ["fonts/mono.ttf", "mono.ttf"].map(|name| window.path(name));
    fs::rename(&font, &away).unwrap();
    let mut window = window.restart();
    assert_eq!(used(&window), OURS);
    window.press_with(CTRL, Key::Comma);
    assert!(window.has(MISSING), "{}", window.text());
    assert_eq!(window.chosen(TEXTS), "Ferro Mono");
    assert_eq!(window.app().settings.text_font, choice, "the choice stays");
    window.picture("fonts-missing");
    window.press(Key::Escape);

    fs::rename(&away, &font).unwrap();
    window.press_with(CTRL, Key::Comma);
    assert!(!window.has(MISSING));
    assert_eq!(used(&window), ["inter", "chosen-fixed"]);
}
