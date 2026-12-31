//! Looking into files and changing them.

mod common;

use common::{CTRL, CTRL_SHIFT, SHIFT, Window, zip};
use egui::Key;
#[cfg(unix)]
use ferro_app::settings::Settings;
use std::fs;

fn open(files: &[(&str, &[u8])], key: Key) -> Window {
    let mut window = Window::new(&[]);
    for (name, content) in files {
        fs::write(window.path("left").join(name), content).unwrap();
    }
    window.press_with(CTRL, Key::R);
    window.select(files[0].0);
    window.press(key);
    window
}

#[test]
fn text_is_shown_and_searched() {
    let mut text = String::from("第一行\r\nsecond\tline\n");
    for number in 3..500 {
        text += &format!("line {number}\n");
    }
    let mut window = open(&[("a.txt", text.as_bytes())], Key::F3);
    assert!(window.has("第一行"), "{}", window.text());
    assert!(window.has("second    line"));
    assert!(!window.has("line 450"));
    window.press(Key::End);
    assert!(window.has("line 499") && !window.has("第一行"));
    window.press_with(CTRL, Key::F);
    window.type_text("SECOND");
    window.press(Key::Enter);
    assert!(window.has("second    line"));
    window.type_text("x");
    window.press(Key::Enter);
    assert!(window.has("Not found"));
    window.picture("viewer");
    window.press(Key::Escape);
    window.press(Key::Escape);
    assert_eq!(window.cursor(), "a.txt", "the panes are back");
    assert!(window.has("Left pane"));
}

#[test]
fn other_encodings_are_recognised() {
    let (data, ..) = encoding_rs::BIG5.encode("這是一份以大五碼儲存的繁體中文文件。");
    let mut window = open(&[("big5.txt", &data)], Key::F3);
    assert!(
        window.has("這是一份以大五碼儲存的繁體中文文件。"),
        "{}",
        window.text()
    );
    window.press(Key::Num2);
    window.picture("viewer-bytes");
    window.press(Key::Num1);
    assert!(window.text().contains("Encoding: Big5"));
}

#[test]
fn pictures_are_shown() {
    let mut data = Vec::new();
    let picture = image::RgbImage::from_fn(300, 200, |x, y| {
        image::Rgb([x.min(255) as u8, y as u8, 128])
    });
    let mut target = std::io::Cursor::new(&mut data);
    picture
        .write_to(&mut target, image::ImageFormat::Png)
        .unwrap();
    let files: [(&str, &[u8]); 2] = [("a.png", &data), ("b.png", b"no picture")];
    let mut window = open(&files, Key::F3);
    assert!(window.has("a.png"));
    window.picture("viewer-picture");
    window.press(Key::Escape);
    window.select("b.png");
    window.press(Key::F3);
    window.press(Key::Num2);
    window.press(Key::Escape);
    assert_eq!(window.cursor(), "b.png");
}

/// Something with round and transparent parts, a text and a filter.
const DRAWING: &str = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 60 30'>
  <filter id='soft'><feGaussianBlur stdDeviation='1'/></filter>
  <linearGradient id='sky'><stop stop-color='#28c'/><stop offset='1' stop-color='#e52'/></linearGradient>
  <circle cx='16' cy='16' r='12' fill='#0006' filter='url(#soft)'/>
  <circle cx='15' cy='15' r='12' fill='url(#sky)'/>
  <text x='30' y='19' font-size='12' font-family='sans-serif'>Hi</text>
</svg>";

#[test]
fn drawings_are_shown_in_any_size() {
    let broken = "<svg xmlns='http://www.w3.org/2000/svg'><g>";
    let files: [(&str, &[u8]); 2] = [("a.svg", DRAWING.as_bytes()), ("b.svg", broken.as_bytes())];
    let mut window = open(&files, Key::F3);
    window.wait("the drawing", |window| window.text().contains("60 × 30"));
    window.settle();
    window.picture("viewer-drawing");
    window.click("100 %");
    window.settle();
    window.picture("viewer-drawing-small");
    // It is a text as well.
    window.click("Text");
    window.wait("its text", |window| {
        window.text().contains("feGaussianBlur")
    });
    window.press(Key::Escape);

    window.select("b.svg");
    window.press(Key::F3);
    window.settle();
    assert!(!window.text().contains(" × "));
    window.press(Key::Escape);
    assert_eq!(window.cursor(), "b.svg");
}

/// A picture of one color.
fn png(color: [u8; 3]) -> Vec<u8> {
    let mut data = Vec::new();
    let picture = image::RgbImage::from_pixel(40, 30, image::Rgb(color));
    let mut target = std::io::Cursor::new(&mut data);
    let format = image::ImageFormat::Png;
    picture.write_to(&mut target, format).unwrap();
    data
}

#[test]
fn files_are_looked_at_one_after_the_other() {
    let (red, blue) = (png([200, 0, 0]), png([0, 0, 200]));
    let files: [(&str, &[u8]); 5] = [
        ("b.png", &red),
        ("a.txt", b"first text"),
        ("c.txt", b"second text"),
        ("d.png", &blue),
        ("e.bin", b"\0\x01\x02ELF"),
    ];
    let mut window = open(&files, Key::F3);
    assert!(
        window.has("b.png") && window.text().contains("2 / 5"),
        "{}",
        window.text()
    );

    // At the start, there is nothing before it.
    window.press(Key::ArrowLeft);
    assert!(window.has("first text"));
    window.press(Key::ArrowLeft);
    assert!(window.has("first text") && window.text().contains("1 / 5"));
    assert!(!window.is_enabled("Previous file"));

    window.press(Key::ArrowRight);
    assert!(
        window.has("b.png") && window.text().contains("40 × 30"),
        "{}",
        window.text()
    );
    window.press(Key::ArrowRight);
    assert!(window.has("second text"));
    window.click("Next file");
    assert!(window.has("d.png") && window.text().contains("40 × 30"));
    window.press(Key::ArrowRight);
    assert!(window.text().contains("5 / 5") && !window.is_enabled("Next file"));
    window.press(Key::ArrowRight);
    assert!(window.text().contains("5 / 5"));

    // The arrows belong to the words while looking for some.
    window.press(Key::ArrowLeft);
    window.press(Key::ArrowLeft);
    window.press_with(CTRL, Key::F);
    window.type_text("text");
    window.press(Key::ArrowLeft);
    assert!(window.has("second text"));
    window.press(Key::Escape);
    window.press(Key::Escape);
    assert_eq!(window.cursor(), "c.txt", "the list went along");
}

#[test]
fn the_other_pane_shows_the_file_under_the_cursor() {
    let mut window = open(
        &[
            ("a.txt", b"some words"),
            ("b.png", &png([0, 90, 200])),
            ("c.bin", b"\0\x01\x02ELF"),
        ],
        Key::Home,
    );
    fs::create_dir(window.path("left/folder")).unwrap();
    fs::write(window.path("right/other.txt"), "on the other side").unwrap();
    window.press_with(CTRL, Key::R);
    window.press_with(CTRL_SHIFT, Key::Q);
    assert!(window.has("Quick view") && !window.has("Right pane"));
    window.select("a.txt");
    window.settle();
    assert!(window.has("some words"), "{}", window.text());
    // Changes are noticed.
    fs::write(window.path("left/a.txt"), "other words now").unwrap();
    window.press_with(CTRL, Key::R);
    assert!(window.has("other words now"), "{}", window.text());

    window.select("b.png");
    window.settle();
    assert!(window.text().contains("40 × 30"), "{}", window.text());
    window.picture("quick-view");
    window.select("folder");
    window.settle();
    assert!(!window.text().contains("40 × 30"));
    window.picture("quick-view-folder");

    // The list has the keyboard also after a click in the view.
    window.select("a.txt");
    window.settle();
    window.click("Hex");
    assert!(!window.has("other words now"));
    window.press(Key::ArrowDown);
    assert_eq!(window.cursor(), "b.png");

    // The view goes to the side that is not used.
    window.press(Key::Tab);
    assert!(window.has("Right pane") && !window.has("Left pane"));
    // Nobody asked for this list to be read again, so it takes a moment.
    window.wait("the new file", |w| {
        w.names(1).iter().any(|name| name == "other.txt")
    });
    window.select("other.txt");
    window.settle();
    assert!(window.has("on the other side"));
    window.click("Close");
    assert!(window.has("Left pane") && !window.has("Quick view"));
}

#[test]
fn the_next_pictures_are_read_beforehand() {
    let (red, blue) = (png([200, 0, 0]), png([0, 0, 200]));
    let files: [(&str, &[u8]); 4] = [
        ("b.png", &red),
        ("a.png", &blue),
        ("c.png", &blue),
        ("d.png", &blue),
    ];
    let mut window = open(&files, Key::F3);
    for name in ["a.png", "b.png", "c.png", "d.png"] {
        fs::remove_file(window.path("left").join(name)).unwrap();
    }
    for key in [Key::ArrowRight, Key::ArrowLeft] {
        window.press(key);
        assert!(window.text().contains("40 × 30"), "{}", window.text());
    }
    // The one before was forgotten on the way, and is gone now.
    window.press(Key::ArrowLeft);
    assert!(window.text().contains("1 / 4") && !window.text().contains("40 × 30"));
}

#[test]
fn large_pictures_are_read_when_they_are_looked_at() {
    // Bitmaps that end after they told their size.
    let bitmap = |side: u32| {
        let mut data = b"BM".to_vec();
        for number in [1000, 0, 54, 40, side, side, 1 | 24 << 16, 0, 0, 0, 0, 0, 0] {
            data.extend(number.to_le_bytes());
        }
        data
    };
    let red = png([200, 0, 0]);
    let files: [(&str, &[u8]); 3] = [
        ("a.png", &red),
        ("b.bmp", &bitmap(7000)),
        ("c.bmp", &bitmap(50_000)),
    ];
    let mut window = open(&files, Key::F3);
    window.press(Key::ArrowRight);
    window.wait("the large picture", |w| {
        w.text().contains("not enough image data") || w.text().contains("fill whole buffer")
    });
    window.press(Key::ArrowRight);
    let text = "This picture has 50000 × 50000 pixels.";
    window.wait("the larger picture", |w| w.text().contains(text));
    window.picture("viewer-too-large");
    window.press(Key::ArrowLeft);
    window.press(Key::ArrowLeft);
    window.wait("the small picture", |w| w.text().contains("40 × 30"));
}

#[test]
fn a_text_is_changed_and_saved() {
    let mut window = open(&[("a.txt", b"one\r\ntwo\r\n")], Key::F4);
    window.type_text("zero ");
    assert!(window.has("• changed"), "{}", window.text());
    window.picture("editor");
    window.press_with(CTRL, Key::S);
    assert_eq!(window.read("left/a.txt"), "zero one\r\ntwo\r\n");
    assert!(!window.has("• changed"));
    let names = fs::read_dir(window.path("left")).unwrap().count();
    assert_eq!(names, 1, "nothing is left over");
    window.press(Key::Escape);
    let app = window.app();
    let size = app.panes[0].tab().current().unwrap().size;
    assert_eq!(size, 15, "the list shows the new size");
}

#[test]
fn unsaved_changes_are_asked_about() {
    let mut window = open(&[("a.txt", b"text")], Key::F4);
    window.type_text("more ");
    window.press(Key::Escape);
    let question = "Save the changes to “a.txt”?";
    assert!(window.has(question), "{}", window.text());
    window.press(Key::Escape);
    assert!(!window.has(question) && window.has("• changed"));

    window.press(Key::F10);
    window.answer("Discard");
    assert_eq!(window.read("left/a.txt"), "text");
    assert_eq!(window.cursor(), "a.txt");

    window.press(Key::F4);
    window.type_text("more ");
    window.press(Key::Escape);
    window.answer("Save");
    assert_eq!(window.read("left/a.txt"), "more text");
    assert!(window.has("Left pane"));
}

#[test]
fn unsaved_changes_outlive_the_button_that_closes_the_window() {
    let mut window = open(&[("a.txt", b"text")], Key::F4);
    window.type_text("more ");
    let question = "Save the changes to “a.txt”?";
    for is_minimized in [false, true, false] {
        window.minimize(is_minimized);
        window.close();
        assert!(window.has(question) && !window.is_closed);
        window.answer("Cancel");
        assert!(!window.has(question) && window.has("• changed"));
    }
    window.close();
    window.answer("Save");
    assert_eq!(window.read("left/a.txt"), "more text");
    assert!(!window.is_closed);
    window.close();
    assert!(window.is_closed);
}

#[test]
fn a_program_is_chosen_for_a_file() {
    let mut window = Window::new(&[("a.txt", "text"), ("b", "more")]);
    let started = |window: &Window| -> Vec<String> {
        let mut started = window.programs.started.lock().unwrap();
        let name = |path: &std::path::Path| path.file_name().unwrap().display().to_string();
        let started = started.drain(..);
        started
            .map(|(program, file)| format!("{program} {}", name(&file)))
            .collect()
    };
    window.select("a.txt");
    window.press_with(SHIFT, Key::Enter);
    assert!(window.has("Open “a.txt” with"), "{}", window.text());
    assert!(window.has("Other programs"));
    window.picture("open-with");
    window.press(Key::ArrowDown);
    window.press(Key::Enter);
    assert_eq!(started(&window), ["Painter a.txt"]);
    assert!(!window.has("Open “a.txt” with"));

    // Another one from now on.
    window.press_with(SHIFT, Key::Enter);
    window.type_text("paint");
    assert!(!window.has("Writer"));
    window.click_check_box("Always open files of this type with it");
    window.answer("Open");
    assert_eq!(started(&window), ["Painter a.txt"]);
    assert_eq!(window.programs.names.lock().unwrap()[0], "Painter");

    // Names without an ending need a look at the file.
    window.select("b");
    window.press_with(SHIFT, Key::Enter);
    assert!(window.has("Always open files of this type with it"));
    window.double_click("Writer");
    assert_eq!(started(&window), ["Writer b"]);

    // Those that are gone, and command lines.
    window.press_with(SHIFT, Key::Enter);
    window.type_text("play");
    window.press(Key::Enter);
    assert!(window.has("Cannot start Player"), "{}", window.text());
    window.press_with(SHIFT, Key::Enter);
    window.type_text("no-such-program --flag");
    window.press(Key::Enter);
    assert!(
        window.has("Cannot start no-such-program"),
        "{}",
        window.text()
    );
}

#[test]
fn the_menu_of_the_system_is_behind_the_own_one() {
    let mut window = Window::new(&[("a.txt", "a"), ("b.txt", "b"), ("folder/c.txt", "c")]);
    let menus = window.others.menus.clone();
    let shown = || std::mem::take(menus.lock().unwrap().as_mut().unwrap());
    window.right_click_last("a.txt");
    assert!(window.is_offered("Show more options"), "{}", window.text());
    window.picture("more-options");
    window.click_menu("Show more options");
    assert_eq!(shown(), [vec![window.path("left/a.txt")]]);
    window.settle();
    assert!(shown().is_empty(), "it is shown once");

    // All that is chosen, also where the user does something else meanwhile
    window.press_with(CTRL, Key::A);
    window.right_click_last("b.txt");
    window.click_menu("Show more options");
    let all = ["left/folder", "left/a.txt", "left/b.txt"].map(|file| window.path(file));
    let mut files = shown().remove(0);
    files.sort_unstable();
    let mut expected = all.to_vec();
    expected.sort_unstable();
    assert_eq!(files, expected);

    // It can fail.
    let _ = menus.lock().unwrap().take();
    window.right_click_last("b.txt");
    window.click_menu("Show more options");
    assert!(window.has("Show more options"), "{}", window.text());
    window.click("Close");
    assert!(!window.has("Show more options"), "{}", window.text());
    *menus.lock().unwrap() = Some(Vec::new());

    // It is the last entry, and the smallest window has no room for all.
    window.resize([640.0, 400.0]);
    window.select("b.txt");
    window.right_click_last("b.txt");
    window.picture("more-options-small");
    let first = window.places_with("Open with")[0].center();
    window.scroll_at(first, 1000.0);
    window.picture("more-options-small-end");
    let last = window.places_with("Show more options")[0];
    assert!(last.max.y < 400.0, "{last}");
    window.click_at(last.center());
    assert_eq!(shown().len(), 1);
    window.resize([1200.0, 760.0]);

    // Others cannot look into archives.
    fs::write(window.path("left/files.zip"), zip(&[("in.txt", b"in")])).unwrap();
    window.press_with(CTRL, Key::R);
    window.wait("the archive", |w| w.names(0).len() == 4);
    window.double_click("files.zip");
    assert_eq!(window.names(0), ["in.txt"]);
    window.right_click_last("in.txt");
    assert!(window.is_offered("Properties"), "{}", window.text());
    let text = window.text();
    assert!(!text.contains(" Show more options"), "{text}");
}

#[test]
fn folders_open_with_other_programs() {
    let mut window = Window::new(&[("photos/a.txt", "a"), ("notes.txt", "n")]);
    let started = |window: &Window| window.programs.started.lock().unwrap().clone();
    let folder = window.path("left/photos");
    window.right_click_last("photos");
    window.click_menu("Open with");
    assert!(window.has("Open “photos” with"), "{}", window.text());
    assert!(window.has("Folders") && window.is_drawn("usual"));
    assert!(!window.has("Always open files of this type with it"));
    // The dialog of the system is only for files.
    assert!(!window.has("Choose another app…"));
    window.picture("open-with-folder");
    window.press(Key::Enter);
    assert_eq!(started(&window), [("Folders".to_owned(), folder.clone())]);
    assert!(!window.has("Open “photos” with"));

    window.select("photos");
    window.press_with(SHIFT, Key::Enter);
    window.type_text("paint");
    window.press(Key::Enter);
    assert_eq!(started(&window)[1], ("Painter".to_owned(), folder));

    if cfg!(unix) {
        window.press_with(SHIFT, Key::Enter);
        window.type_text(r#"sh -c 'ls "$1" > "$1.list"' sh"#);
        window.press(Key::Enter);
        let list = window.path("left/photos.list");
        window.wait("the list", |_| {
            fs::read(&list).is_ok_and(|list| list == b"a.txt\n")
        });
    }

    // The way up is no folder to open with something.
    let up = window.place_of_drawn("..").center();
    window.right_click_at(up);
    assert!(!window.is_offered("Open with"));
}

/// Chooses each entry of the menu for an item. Something has to happen, or the entry is grey.
fn try_all(window: &mut Window, name: &str, grey: &[&str]) {
    // The first one belongs to the left pane.
    let place = window.place_of_drawn(name).center();
    let count = |window: &Window| {
        let mut texts = std::collections::HashMap::new();
        for (text, _) in window.drawn() {
            *texts.entry(text).or_insert(0) += 1;
        }
        texts.insert(format!("copied: {}", window.clipboard), 1);
        texts
    };
    window.right_click_at(place);
    let entries = window.menu_entries();
    assert!(entries.len() > 15, "{entries:?}");
    let off = entries.iter().filter(|(_, is_on)| !is_on);
    let off: Vec<_> = off.map(|(title, _)| title.as_str()).collect();
    // Their keys follow.
    let is_same = |(title, name): (&&str, &&str)| title.starts_with(name);
    let are_same = off.len() == grey.len() && off.iter().zip(grey).all(is_same);
    assert!(are_same, "{name}: {off:?}");
    window.press(Key::Escape);
    // This leads elsewhere, so it is the last one.
    let (open, others) = entries.split_first().unwrap();
    for (title, is_on) in others.iter().chain([open]) {
        // Files in the clipboard cannot be seen, and the system shows its menu.
        if !is_on || title.contains("to clipboard") || title == "Show more options" {
            continue;
        }
        let before = count(window);
        window.right_click_at(place);
        window.click_menu(title);
        let after = count(window);
        let is_new = |(text, count): (&String, &i32)| before.get(text).is_none_or(|n| n < count);
        assert!(after.iter().any(is_new), "{title} of {name}: {after:?}");
        for _ in 0..3 {
            window.press(Key::Escape);
        }
    }
}

#[test]
fn no_entry_of_the_menu_does_nothing() {
    let files = [("folder/a.txt", "a"), ("b.txt", "b")];
    try_all(&mut Window::new(&files), "folder", &["Edit"]);
}

#[test]
fn the_way_up_is_nothing_to_work_with() {
    let mut window = Window::new(&[("b.txt", "b")]);
    let grey = [
        "Open with",
        "View",
        "Edit",
        "Pack",
        "Extract",
        "Test archive",
        "Copy",
        "Move",
        "Rename",
        "Rename many",
        "New link",
        "Delete",
        "Delete permanently",
        "Copy to clipboard",
        "Cut to clipboard",
        "Copy names",
        "Copy full paths",
        "Properties",
    ];
    try_all(&mut window, "..", &grey);
}

#[test]
fn folders_in_archives_are_unknown_to_others() {
    let mut window = Window::new(&[]);
    fs::write(
        window.path("left/files.zip"),
        zip(&[("folder/in.txt", b"in")]),
    )
    .unwrap();
    window.press_with(CTRL, Key::R);
    window.wait("the archive", |w| w.names(0).len() == 1);
    window.double_click("files.zip");
    try_all(&mut window, "folder", &["Open with", "Edit"]);
    // The keys say why.
    let mut window = Window::new(&[]);
    fs::write(
        window.path("left/files.zip"),
        zip(&[("folder/in.txt", b"in")]),
    )
    .unwrap();
    window.press_with(CTRL, Key::R);
    window.wait("the archive", |w| w.names(0).len() == 1);
    window.double_click("files.zip");
    window.select("folder");
    window.press_with(SHIFT, Key::Enter);
    assert!(window.has("Cannot open folder"), "{}", window.text());
}

#[test]
fn the_system_can_choose_the_program() {
    let mut window = Window::new(&[("a.txt", "a")]);
    let asked = |window: &Window| window.programs.asked.lock().unwrap().clone().unwrap();
    window.select("a.txt");
    window.press_with(SHIFT, Key::Enter);
    window.picture("open-with-system");
    window.answer("Choose another app…");
    assert!(!window.has("Open “a.txt” with"), "{}", window.text());
    window.wait("the dialog", |w| !asked(w).is_empty());
    assert_eq!(asked(&window), [window.path("left/a.txt")]);

    // It is gone since then.
    window.press_with(SHIFT, Key::Enter);
    *window.programs.asked.lock().unwrap() = None;
    window.answer("Choose another app…");
    window.wait("the failure", |w| w.has("Cannot open a.txt"));
    window.press_with(SHIFT, Key::Enter);
    assert!(window.has("Open “a.txt” with"), "{}", window.text());
    assert!(!window.has("Choose another app…"), "{}", window.text());
}

#[test]
#[cfg(unix)]
fn other_programs_look_at_files_and_change_them() {
    let settings = Settings {
        viewer: r#"sh -c 'cp "$1" "$1.seen"' sh"#.into(),
        editor: r#"sh -c 'cp "$1" "$2.new"' sh {file} {file}"#.into(),
        ..Settings::default()
    };
    let mut window = Window::with_settings(&[("my file.txt", "text")], settings);
    window.select("my file.txt");
    window.press(Key::F3);
    assert!(window.has("Left pane"));
    window.wait("the viewer", |w| w.path("left/my file.txt.seen").exists());
    window.press(Key::F4);
    window.wait("the editor", |w| w.path("left/my file.txt.new").exists());

    // Mistakes in the settings are told.
    window.app().settings.viewer = "\"sh".into();
    window.press(Key::F3);
    assert!(
        window.has("A quotation mark is missing."),
        "{}",
        window.text()
    );
}

#[test]
fn words_are_found_in_the_editor() {
    let mut window = open(&[("a.txt", b"one two one")], Key::F4);
    window.press_with(CTRL, Key::F);
    window.type_text("one");
    window.press(Key::Enter);
    window.press(Key::F3);
    window.press_with(SHIFT, Key::F3);
    window.press(Key::F3);
    window.press(Key::Escape);
    // The second one is selected, and typing replaces it.
    window.type_text("three");
    window.press_with(CTRL, Key::S);
    assert_eq!(window.read("left/a.txt"), "one two three");
}

#[test]
#[cfg(unix)]
fn saving_keeps_links_and_rights() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let mut window = open(&[("script", b"echo")], Key::F4);
    let script = window.path("left/script");
    window.press(Key::Escape);
    fs::set_permissions(&script, PermissionsExt::from_mode(0o750)).unwrap();
    symlink("script", window.path("left/link")).unwrap();
    window.press_with(CTRL, Key::R);
    for (name, text) in [("script", "1 echo"), ("link", "2 1 echo")] {
        window.select(name);
        window.press(Key::F4);
        window.type_text(&text[..2]);
        window.press_with(CTRL, Key::S);
        window.press(Key::Escape);
        assert_eq!(window.read("left/script"), text);
    }
    let mode = fs::metadata(&script).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o750);
    assert!(
        fs::symlink_metadata(window.path("left/link"))
            .unwrap()
            .is_symlink()
    );
}

#[test]
fn binary_files_are_not_edited() {
    let mut window = open(&[("a.bin", b"\x7fELF\0\0\0\x01\0")], Key::F4);
    assert!(
        window.has("This is not a text, or it is larger than 8 MB."),
        "{}",
        window.text()
    );
    window.press(Key::Escape);
    window.press(Key::F3);
    assert!(window.has("9 B") || window.text().contains("Hex"));
}

const PROGRAM: &str = "// About\nfn main() {\n\tlet name = \"x\"; // why\n}\n";

#[test]
fn programs_have_colours() {
    // The viewer cuts long lines, and the editor wraps them.
    let long = format!(
        "{PROGRAM}const LONG: &str = \"{}\"; //far\n",
        "x ".repeat(700)
    );
    let mut window = open(&[("a.rs", long.as_bytes())], Key::F3);
    let p = window.palette();
    assert_eq!(window.color_of("//far"), Some(p.comment));
    assert_eq!(
        window.color_of("// About"),
        Some(p.comment),
        "{}",
        window.text()
    );
    assert_eq!(window.color_of("main"), Some(p.function));
    // The words after a tab are not somewhere else.
    assert_eq!(window.color_of("let"), Some(p.keyword));
    assert_eq!(window.color_of("\"x\""), Some(p.string));
    assert_eq!(window.color_of("name ="), Some(p.text));
    window.picture("viewer-colors");
    window.press(Key::Escape);

    window.press(Key::F4);
    assert_eq!(window.color_of("let"), Some(p.keyword), "{}", window.text());
    assert_eq!(window.color_of("// why"), Some(p.comment));
    assert_eq!(window.color_of("//far"), Some(p.comment));
    let plain = window.color_of("name =");
    // The colours follow what is typed, also in the lines after it.
    window.press_with(CTRL, Key::Home);
    window.type_text("/* ");
    assert_eq!(window.color_of("let"), Some(p.comment));
    window.type_text("*/ ");
    assert_eq!(window.color_of("let"), Some(p.keyword));
    window.press(Key::Enter);
    assert_eq!(window.color_of("let"), Some(p.keyword));
    assert_eq!(window.color_of("name ="), plain);
    window.picture("editor-colors");

    window.click_combo("Colours for");
    window.click("Plain text");
    window.settle();
    assert_eq!(window.color_of("let"), plain);
}

#[test]
fn words_are_replaced_in_the_editor() {
    let text = "one = 1\r\ntwo = 2\r\nONE = 3\r\n";
    let mut window = open(&[("a.txt", text.as_bytes())], Key::F4);
    window.press_with(CTRL, Key::H);
    window.type_text("one");
    window.click_field("By");
    window.type_text("1st");
    // The first step only shows what is going to be replaced.
    window.press(Key::Enter);
    assert!(!window.has("• changed"));
    // The words are marked while the bar has the keyboard.
    let (marked, other) = (window.vertices_of("one = 1"), window.vertices_of("two = 2"));
    assert_eq!(marked, other + 4);
    window.press(Key::Enter);
    assert!(window.has("• changed"), "{}", window.text());
    window.picture("editor-replace");
    window.press(Key::Escape);
    window.press_with(CTRL, Key::S);
    assert_eq!(
        window.read("left/a.txt"),
        "1st = 1\r\ntwo = 2\r\nONE = 3\r\n"
    );

    // The word that is selected now is the one that the bar is about.
    window.press_with(CTRL, Key::R);
    window.type_text("^(\\w+) = (\\d)$");
    window.click("Regular expression");
    window.click_field("By");
    window.press_with(CTRL, Key::A);
    window.type_text("$2\\t$1");
    window.click("Replace all");
    assert!(window.has("3 replaced"), "{}", window.text());
    window.press(Key::Escape);
    window.press_with(CTRL, Key::S);
    assert_eq!(window.read("left/a.txt"), "1\t1st\r\n2\ttwo\r\n3\tONE\r\n");
    // All of it is one step. After that there can be steps that only move the cursor.
    window.press_with(CTRL, Key::Z);
    window.press_with(CTRL, Key::S);
    assert_eq!(
        window.read("left/a.txt"),
        "1st = 1\r\ntwo = 2\r\nONE = 3\r\n"
    );
    (0..5).for_each(|_| window.press_with(CTRL, Key::Z));
    window.press_with(CTRL, Key::S);
    assert_eq!(window.read("left/a.txt"), text);
    (0..5).for_each(|_| window.press_with(CTRL, Key::Y));
    window.press_with(CTRL, Key::S);
    assert_eq!(window.read("left/a.txt"), "1\t1st\r\n2\ttwo\r\n3\tONE\r\n");
}

#[test]
fn a_wrong_expression_changes_nothing() {
    let mut window = open(&[("a.txt", b"one (two)")], Key::F4);
    window.press_with(CTRL, Key::H);
    window.type_text("(");
    window.click("Regular expression");
    window.click("Replace all");
    let wrong = "The regular expression is not valid";
    assert!(window.text().contains(wrong), "{}", window.text());
    window.click("Regular expression");
    assert!(!window.text().contains(wrong));
    window.click("Replace all");
    assert!(window.has("1 replaced"));
    window.click("Match case");
    window.click_field("Find");
    window.press_with(CTRL, Key::A);
    window.type_text("ONE");
    window.click("Replace all");
    assert!(window.has("Not found"));
}

#[test]
fn the_editor_goes_to_a_line() {
    let text: String = (1..=300).map(|line| format!("line {line}\n")).collect();
    let mut window = open(&[("a.txt", text.as_bytes())], Key::F4);
    window.press_with(CTRL, Key::G);
    window.type_text("250:3");
    window.press(Key::Enter);
    assert!(window.color_of("250:3  ·").is_some());
    assert!(!window.has("• changed"));
    window.type_text("x");
    window.press_with(CTRL, Key::S);
    let changed = window.read("left/a.txt");
    assert_eq!(changed.lines().nth(249), Some("lixne 250"));
    // There are not as many lines.
    window.press_with(CTRL, Key::G);
    window.type_text("999");
    window.press(Key::Enter);
    assert!(window.color_of("301:1  ·").is_some());
}

#[test]
fn the_viewer_finds_expressions_and_goes_to_lines() {
    let text: String = (1..=300).map(|line| format!("line {line}\n")).collect();
    let mut window = open(&[("a.txt", text.as_bytes())], Key::F3);
    window.press_with(CTRL, Key::F);
    window.type_text("^line 2.5$");
    window.press(Key::Enter);
    assert!(window.has("Not found"));
    window.click("Regular expression");
    window.press(Key::F3);
    assert!(window.has("line 205") && !window.has("line 100"));
    window.press(Key::F3);
    assert!(window.has("line 215"));
    window.press_with(SHIFT, Key::F3);
    window.press_with(SHIFT, Key::F3);
    assert!(window.has("line 295"), "{}", window.text());
    window.picture("viewer-found");
    window.press_with(CTRL, Key::G);
    window.type_text("120");
    window.press(Key::Enter);
    assert!(window.has("line 120") && !window.has("line 295"));
    assert!(!window.has("Go to line"));
}

#[test]
fn long_texts_are_read_in_blocks() {
    let mut text = String::from("\u{feff}");
    for line in 1..=650_000 {
        text += &format!("line {line} of a text that is longer than 32 MB, 中文\n");
    }
    text += &"in one line ".repeat(2000);
    assert!(text.len() > 32 << 20);
    let mut window = open(&[("a.log", text.as_bytes())], Key::F3);
    let status = |window: &Window, words: &str| {
        let text = window.text();
        assert!(text.contains(words), "{text}");
    };
    assert!(window.has("line 1 of a text that is longer than 32 MB, 中文"));
    status(&window, "650001 lines  ·  at 0 %");
    window.press(Key::PageDown);
    assert!(window.has("line 21 of a text that is longer than 32 MB, 中文"));
    assert!(!window.has("line 20 of a text that is longer than 32 MB, 中文"));
    window.press(Key::ArrowUp);
    assert!(window.has("line 20 of a text that is longer than 32 MB, 中文"));

    // The last line is longer than the window.
    window.press(Key::End);
    status(&window, "at 100 %");
    assert!(!window.text().contains("of a text"), "{}", window.text());
    window.press(Key::W);
    window.press(Key::End);
    assert!(window.has("line 650000 of a text that is longer than 32 MB, 中文"));
    window.press(Key::W);

    window.press_with(CTRL, Key::G);
    window.type_text("500000");
    window.press(Key::Enter);
    assert!(window.has("line 500000 of a text that is longer than 32 MB, 中文"));
    status(&window, "at 76 %");
    window.press_with(CTRL, Key::F);
    window.type_text("line 41 .*中");
    window.click("Regular expression");
    window.press(Key::F3);
    assert!(window.has("line 41 of a text that is longer than 32 MB, 中文"));
    window.picture("viewer-long");
    window.press_with(SHIFT, Key::F3);
    assert!(window.has("line 41 of a text that is longer than 32 MB, 中文"));
    window.click_field("Find");
    window.type_text("nowhere");
    window.press(Key::Enter);
    assert!(window.has("Not found"));
    window.press(Key::Escape);

    // Other ways to look at it, and back.
    window.press(Key::Num2);
    assert!(window.color_of("ef bb bf 6c 69 6e 65").is_some());
    window.press(Key::Num1);
    window.press(Key::Home);
    assert!(window.has("line 1 of a text that is longer than 32 MB, 中文"));
}

#[test]
fn bytes_are_found_in_the_viewer() {
    let mut data = vec![0; 2 << 20];
    data[1 << 20..][..4].copy_from_slice(b"\xca\xfeOK");
    let mut window = open(&[("a.bin", &data)], Key::F3);
    window.press_with(CTRL, Key::F);
    window.type_text("cafe 4f");
    window.press(Key::Enter);
    assert!(window.has("Not found"), "{}", window.text());
    window.click("Hexadecimal numbers");
    window.press(Key::F3);
    assert!(!window.has("Not found"));
    window.picture("viewer-found-bytes");
    assert!(window.color_of("ca fe 4f 4b 00").is_some());
    window.click_field("Find");
    window.type_text("a");
    window.press(Key::Enter);
    assert!(window.text().contains("two digits"));

    window.press_with(CTRL, Key::G);
    window.type_text("1ffff0");
    window.press(Key::Enter);
    assert!(window.color_of("001ffff0").is_some());
    assert!(window.color_of("ca fe").is_none());
    // Words are found without hexadecimal numbers.
    window.press_with(CTRL, Key::F);
    window.type_text("ok");
    window.click("Hexadecimal numbers");
    window.press_with(SHIFT, Key::F3);
    assert!(window.color_of("ca fe 4f 4b 00").is_some());
}
