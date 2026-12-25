//! Tests about Markdown in the viewer.

mod common;

use common::Window;
use egui::{Event, Key, Modifiers, vec2};
use ferro_app::{
    keys::Command,
    settings::{Settings, Theme},
};
use std::fs;

const CTRL: Modifiers = Modifiers::COMMAND;

const README: &str = "\
# Ferro 指南

A **fast** and _small_ manager for files, see <https://a.example/start>.
Read the [last part](#the-end) or a [file](file:///etc/passwd).

![The main window](pictures/main.png)

## What it can do 功能

- Copy files
  - with a queue
  - and **回報進度**
- [x] Markdown
- [ ] Everything else

1. Open a pane
2. Press `F5`

> A quote with a list:
>
> - inside of it
>
> > and another one

### Code

```rust
/// Adds numbers.
fn add(a: u32, b: u32) -> u32 {
\ta + b // sum
}
```

| Key | What it does | Number |
|:----|:------------:|-------:|
| F3  | Shows a file | 10     |
| `F5`| Copies **all** files that are marked in this pane to the folder of the other pane, and asks before anything is replaced | 2 000 |

---

<p align=\"center\">Words in <b>tags</b></p>

";

fn guide() -> String {
    let more: Vec<_> = (0..60).map(|i| format!("Paragraph {i}.")).collect();
    let more = more.join("\n\n");
    format!("{README}{more}\n\n## The end\n\nA needle is here.\n\n{more}\n\nReally over\n")
}

/// Shows a file in the viewer.
fn open(name: &str, content: &str) -> Window {
    let mut window = Window::new(&[(name, content)]);
    window.select(name);
    window.press(Key::F3);
    window
}

/// What is copied now.
fn copied(window: &mut Window) -> String {
    window.clipboard.clear();
    window.event(Event::Copy);
    window.clipboard.clone()
}

/// The addresses that were opened in the browser.
fn pages(window: &Window) -> Vec<String> {
    window.programs.pages.lock().unwrap().clone().unwrap()
}

#[test]
fn markdown_opens_as_a_document() {
    let mut window = open("README.md", &guide());
    for text in [
        "Ferro 指南",
        "A fast and small manager for files, see https://a.example/start. Read the last part or a file.",
        "The main window",
        "• Copy files",
        "• with a queue",
        "[x] Markdown",
        "[ ] Everything else",
        "2. Press F5",
        "• inside of it",
        "and another one",
    ] {
        assert!(window.has(text), "{text}\n{}", window.text());
    }
    window.picture("viewer-document");
    for _ in 0..30 {
        window.press(Key::ArrowDown);
    }
    for text in ["Shows a file", "2 000", "Words in tags"] {
        assert!(window.has(text), "{text}\n{}", window.text());
    }
    window.picture("viewer-document-table");
    assert_eq!(window.color_of("fn"), Some(window.palette().keyword));

    window.press(Key::Num1);
    assert!(window.has("# Ferro 指南"), "the text is as it was written");
    window.press(Key::Num2);
    assert!(!window.has("# Ferro 指南"));
    window.press(Key::Num4);
    assert!(window.has("Shows a file"), "it is where it was");
    window.click("Text");
    assert!(window.has("# Ferro 指南"));
    window.click("Document");
    assert!(window.has("Shows a file"));

    let mut window = open("a.txt", "# no document");
    window.press(Key::Num4);
    assert!(window.has("# no document") && !window.has("Document"));
}

#[test]
fn links_open_the_browser_or_lead_to_headings() {
    let mut window = open("README.md", &guide());
    let line = "A fast and small manager for files, see https://a.example/start. Read the last part or a file.";
    // Where a word of the line is, more or less.
    let at = |window: &Window, word: &str| {
        let place = window.place_of(line);
        let middle = line.find(word).unwrap() + word.len() / 2;
        let part = middle as f32 / line.len() as f32;
        place.left_top() + vec2(place.width() * part, 10.0)
    };
    let web = at(&window, "https://a.example/start");
    window.hover(web);
    window.settle();
    assert!(
        window.has("https://a.example/start"),
        "it tells where it goes"
    );
    window.picture("viewer-document-link");
    window.click_at(web);
    assert_eq!(pages(&window), ["https://a.example/start"]);
    let file = at(&window, " file.");
    window.hover(file);
    window.settle();
    assert!(window.has("file:///etc/passwd"));
    window.click_at(file);
    assert_eq!(pages(&window).len(), 1, "files are not opened");

    // To select the text of a link does not open it.
    window.drag_at(web - vec2(20.0, 0.0), web + vec2(20.0, 0.0));
    assert!("https://a.example/start".contains(&copied(&mut window)));
    assert_eq!(pages(&window).len(), 1);

    let last = at(&window, "last part");
    window.click_at(last);
    assert!(window.has("A needle is here."), "{}", window.text());
    assert!(!window.has("Ferro 指南"));
    let heading = window.place_of("The end");
    assert!(heading.top() < 160.0, "it is at the top: {heading:?}");
}

#[test]
fn a_document_scrolls_from_the_start_to_the_end() {
    let mut window = open("README.md", &guide());
    window.press(Key::End);
    assert!(window.has("Really over") && !window.has("Ferro 指南"));
    let bottom = window.place_of("Really over").bottom();
    window.press(Key::ArrowDown);
    window.press(Key::PageDown);
    assert_eq!(window.place_of("Really over").bottom(), bottom);
    window.press(Key::PageUp);
    assert!(!window.has("Really over"));
    window.press(Key::PageDown);
    assert_eq!(window.place_of("Really over").bottom(), bottom);
    window.press(Key::Home);
    let top = window.place_of("Ferro 指南").top();
    window.press(Key::PageUp);
    assert_eq!(window.place_of("Ferro 指南").top(), top);
    window.press(Key::ArrowDown);
    assert_eq!(window.place_of("Ferro 指南").top(), top - 18.0);

    let mut window = open("empty.md", "");
    window.press(Key::End);
    window.press_with(CTRL, Key::A);
    assert_eq!(copied(&mut window), "");
    let mut window = open("short.md", "# short");
    window.press(Key::End);
    assert!(window.has("short"));
}

#[test]
fn words_are_found_and_selected_as_they_are_read() {
    let mut window = open("README.md", &guide());
    window.press_with(CTRL, Key::F);
    window.type_text("needle is");
    window.press(Key::Enter);
    assert!(window.has("A needle is here."), "{}", window.text());
    window.picture("viewer-document-found");
    window.press(Key::Escape);

    let place = window.place_of("A needle is here.");
    window.double_click_at(place.left_center() + vec2(35.0, 0.0));
    assert_eq!(copied(&mut window), "needle");
    window.clicks_at(Modifiers::NONE, place.left_center() + vec2(35.0, 0.0), 3);
    assert_eq!(copied(&mut window), "A needle is here.");
    window.press_with(CTRL, Key::A);
    let whole = copied(&mut window);
    assert!(whole.starts_with("Ferro 指南\n\nA fast and small manager"));
    assert!(whole.contains("• Copy files\n  • with a queue\n  • and 回報進度\n[x] Markdown"));
    assert!(whole.contains("Key\tWhat it does\tNumber\nF3\tShows a file\t10\n"));
    assert!(whole.contains("{\n\ta + b // sum\n}\n"));
    assert!(whole.ends_with("Paragraph 59.\n\nReally over"));

    // The cells of a table are selected from the left to the right.
    window.press(Key::Home);
    window.press_with(CTRL, Key::F);
    window.type_text("Shows a file");
    window.press(Key::Enter);
    window.press(Key::Escape);
    let (first, last) = (window.place_of("F3"), window.place_of("10"));
    window.drag_at(first.left_center(), last.right_center() + vec2(3.0, 0.0));
    assert_eq!(copied(&mut window), "F3\tShows a file\t10");
    window.picture("viewer-document-selected");
    window.right_click_at(first.center());
    window.click_menu("Select all");
    assert_eq!(copied(&mut window), whole);

    // The line that the user goes to is one of the file.
    window.press_with(CTRL, Key::G);
    window.type_text("3");
    window.press(Key::Enter);
    assert!(
        window.text().contains("A **fast** and"),
        "{}",
        window.text()
    );
}

#[test]
fn long_files_and_other_encodings_can_be_read() {
    let line = "Some words of a long file, which is still a document. ";
    let long = format!("# Long\n\n{}\n\nlast", line.repeat(35_000));
    assert!(long.len() < 2 << 20);
    let mut window = open("a.md", &long);
    assert!(window.has("Long"));
    window.press(Key::End);
    assert!(window.has("last") && !window.has("Long"));
    window.press(Key::PageUp);
    window.press_with(CTRL, Key::A);
    assert!(copied(&mut window).len() > 1_800_000);

    let long = format!("# Long\n\n{}", line.repeat(40_000));
    assert!(long.len() > 2 << 20);
    let window = open("b.md", &long);
    assert!(window.has("# Long") && !window.has("Document"));

    let mut window = Window::new(&[("c.markdown", "")]);
    let (data, ..) = encoding_rs::BIG5.encode("# 標題\n\n這是一份以大五碼儲存的繁體中文文件。");
    fs::write(window.path("left/c.markdown"), data).unwrap();
    window.press_with(CTRL, Key::R);
    window.select("c.markdown");
    window.press(Key::F3);
    assert!(window.has("這是一份以大五碼儲存的繁體中文文件。"));
    window.click_combo("Encoding");
    window.click("gb18030");
    assert!(!window.has("標題"), "it is read again");
    fs::write(window.path("left/d.md"), b"\0\x01\x02\0").unwrap();
    window.press(Key::Escape);
    window.press_with(CTRL, Key::R);
    window.select("d.md");
    window.press(Key::F3);
    window.place_of_drawn("00 01 02 00");
}

#[test]
fn the_quick_view_shows_documents_too() {
    for theme in [Theme::Light, Theme::Dark] {
        let settings = Settings {
            theme,
            ..Settings::default()
        };
        let mut window = Window::with_settings(&[("README.md", &guide())], settings);
        window.select("README.md");
        window.app().run(Command::QuickView);
        window.settle();
        assert!(window.has("Ferro 指南") && window.has("and another one"));
        window.picture(if theme == Theme::Light {
            "quick-view-document"
        } else {
            "quick-view-document-dark"
        });
        window.click("Text");
        assert!(window.has("# Ferro 指南"));
    }
}
