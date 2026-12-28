//! Icons of the system for files.

mod common;

use common::{ALT, CTRL, Window, frames};
use egui::{Key, Pos2, Rect, vec2};
use ferro_app::{
    icons::Type,
    keys::Command,
    settings::{FileIcons, Settings, ThumbnailSize, View},
};
use ferro_vfs::{Entry, Kind};
use std::{collections::HashSet, fs, path::PathBuf, time::Duration};

fn wanted() -> Settings {
    Settings {
        file_icons: FileIcons::System,
        ..Settings::default()
    }
}

fn ending(name: &str) -> Type {
    Type::Ending(name.to_owned())
}

/// Files whose icons were wanted, without their folders.
fn files(window: &Window) -> Vec<String> {
    let asked = window.icons.asked.lock().unwrap();
    let name = |file: &PathBuf| file.file_name().unwrap().to_str().unwrap().to_owned();
    asked.files.iter().map(name).collect()
}

fn forget(window: &Window) {
    *window.icons.asked.lock().unwrap() = Default::default();
}

/// Whether an entry has that icon.
fn has(window: &mut Window, name: &str, icon: &str) -> bool {
    let row = window.place_of(name);
    window.icon_in(icon, row).is_some()
}

#[test]
fn types_have_endings() {
    let of = |name: &str| Type::of(&Entry::new(name, Kind::File));
    assert_eq!(of("a.txt"), ending(".txt"));
    assert_eq!(of("a.b.TXT"), ending(".TXT"));
    assert_eq!(of("a.tar.gz"), ending(".tar.gz"));
    assert_eq!(of("a.gz"), ending(".gz"));
    assert_eq!(of(".gz"), ending(".gz"));
    assert_eq!(of("Makefile"), ending("Makefile"));
    assert_eq!(of(".profile"), ending(".profile"));
    assert_eq!(Type::of(&Entry::new("a.txt", Kind::Dir)), Type::Folder);
    assert_eq!(Type::of(&Entry::new("a", Kind::LinkToDir)), Type::Folder);
    let mode = Some(0o755);
    let program = Entry {
        mode,
        ..Entry::new("tool", Kind::File)
    };
    assert_eq!(Type::of(&program), Type::Program);
    let script = Entry {
        mode,
        ..Entry::new("tool.sh", Kind::File)
    };
    assert_eq!(Type::of(&script), ending(".sh"));
}

#[test]
fn nothing_is_asked_unless_the_user_wants_it() {
    let mut window = Window::new(&[("a.txt", ""), ("b.exe", "1"), ("c/", "")]);
    window.settle();
    assert!(window.icons.asked.lock().unwrap().types.is_empty());
    assert!(!has(&mut window, "a.txt", ".txt"));

    window.press_with(CTRL, Key::Comma);
    window.click_combo("Icons of files");
    window.click("Those of the system");
    window.picture("icons-setting");
    window.press(Key::Escape);
    window.settle();
    assert_eq!(window.app().settings.file_icons, FileIcons::System);
    assert!(has(&mut window, "a.txt", ".txt"));
    assert!(has(&mut window, "b.exe", "b.exe 1"));
    assert!(has(&mut window, "c", "folder"));

    // It is remembered.
    let mut window = window.restart();
    window.settle();
    assert!(has(&mut window, "a.txt", ".txt"));
    window.app().settings.file_icons = FileIcons::Own;
    window.settle();
    assert!(!has(&mut window, "a.txt", ".txt"));
}

#[test]
fn every_type_is_asked_about_once() {
    let names = [
        "a.txt", "b.txt", "c.txt", "d.exe", "e.exe", "f.rs", "g.rs", "h/", "i/",
    ];
    let content = |name: &&'static str| (*name, "1");
    let files_there: Vec<_> = names.iter().map(content).collect();
    let mut window = Window::with_settings(&files_there, wanted());
    window.settle();
    for _ in 0..3 {
        window.press(Key::ArrowDown);
        window.press_with(CTRL, Key::Num2);
    }
    let asked = window.icons.asked.lock().unwrap();
    let kinds: HashSet<_> = asked.types.iter().cloned().collect();
    let there = [ending(".txt"), ending(".exe"), ending(".rs"), Type::Folder];
    assert_eq!(kinds, HashSet::from(there));
    assert_eq!(asked.types.len(), 4, "{:?}", asked.types);
    assert_eq!(asked.files.len(), 2, "{:?}", asked.files);
    let drawn: HashSet<_> = asked.drawn.iter().collect();
    assert_eq!(asked.drawn.len(), drawn.len(), "{:?}", asked.drawn);
    assert_eq!(drawn.len(), 6, "{drawn:?}");
}

#[test]
fn lists_do_not_wait_and_nothing_moves() {
    let there = [
        ("a.txt", ""),
        ("b.exe", "1"),
        ("c/", ""),
        ("d.strange", ""),
        ("e.crash", ""),
        ("f.exe", "broken"),
        (".hidden.txt", ""),
    ];
    let mut window = Window::new(&there);
    window.press_with(CTRL, Key::H);
    let gate = window.icons.gate.clone();
    for view in [View::Details, View::Brief, View::Thumbnails] {
        window.app().panes[0].tab_mut().set_view(view);
        window.app().settings.file_icons = FileIcons::Own;
        window.settle();
        let own = window.pixels();

        let held = gate.lock().unwrap();
        window.app().settings.file_icons = FileIcons::System;
        for _ in 0..20 {
            window.step();
        }
        assert!(!window.app().is_idle());
        assert!(window.pixels() == own, "icons of this program at first");
        drop(held);
        window.settle();
        for (name, icon) in [("a.txt", ".txt"), ("b.exe", "b.exe 1"), ("c", "folder")] {
            assert!(has(&mut window, name, icon), "{name} in {view:?}");
        }
        assert!(has(&mut window, "f.exe", ".exe"));
        window.picture(&format!("icons-{view:?}"));

        // Only what is where the icons were has changed.
        let new = window.pixels();
        let changed = |area: Rect| {
            // The row below may begin within the last line of pixels.
            let [x, y] = [area.x_range(), area.y_range().shrink(1.0)];
            let columns = x.min as u32..x.max as u32;
            let differs = |x: u32| {
                let mut rows = y.min as u32..y.max as u32;
                rows.any(|y| {
                    let [own, new] = [&own, &new].map(|all| all.get_pixel(x, y).0);
                    // The same letters can be somewhere else in the texture for texts.
                    own.iter().zip(new).any(|(own, new)| own.abs_diff(new) > 4)
                })
            };
            columns.filter(|x| differs(*x)).collect::<Vec<_>>()
        };
        for name in ["d.strange", "e.crash"] {
            let area = window.place_of(name);
            assert_eq!(changed(area), [0; 0], "{name} in {view:?}");
        }
        let area = window.place_of("a.txt");
        let icon = window.icon_in(".txt", area).unwrap();
        for x in changed(area) {
            let is_there = icon.x_range().expand(2.0).contains(x as f32);
            assert!(is_there, "column {x} in {view:?}, but {icon:?}");
        }
    }
}

#[test]
fn icons_have_the_size_that_is_needed() {
    let mut window = Window::with_settings(&[("a.txt", "")], wanted());
    window.settle();
    let sizes = |window: &Window| -> Vec<u32> {
        let asked = window.icons.asked.lock().unwrap();
        asked.drawn.iter().map(|(_, pixels)| *pixels).collect()
    };
    assert_eq!(sizes(&window), [16]);
    let row = window.place_of("a.txt");
    let icon = window.icon_in(".txt", row).unwrap();
    assert_eq!(icon.size(), vec2(16.0, 16.0));

    // Larger with the zoom, and in the view with thumbnails
    window.press_with(CTRL, Key::Plus);
    window.settle();
    let all = sizes(&window);
    assert!(all.len() == 2 && all[1] > 16, "{all:?}");
    window.press_with(CTRL, Key::Num0);
    window.app().settings.thumbnail_size = ThumbnailSize::Large;
    window.app().panes[0].tab_mut().set_view(View::Thumbnails);
    window.settle();
    let all = sizes(&window);
    assert!(all.len() == 3 && all[2] > 48, "{all:?}");
    let area = Rect::from_min_size(window.place_of("a.txt").min, vec2(400.0, 400.0));
    let icon = window.icon_in(".txt", area).unwrap();
    assert_eq!(icon.size(), vec2(all[2] as f32, all[2] as f32));

    // All of them are still known.
    window.app().panes[0].tab_mut().set_view(View::Details);
    window.settle();
    assert_eq!(sizes(&window).len(), 3);
}

#[test]
fn only_visible_files_are_opened() {
    let mut window = Window::with_settings(&[], wanted());
    for index in 0..500 {
        fs::write(window.path(&format!("left/{index:03}.exe")), "1").unwrap();
    }
    window.press_with(CTRL, Key::R);
    window.settle();
    let first = files(&window);
    assert!(first.len() > 10 && first.len() < 60, "{}", first.len());
    assert!(first.is_sorted(), "from top to bottom: {first:?}");
    assert!(has(&mut window, "000.exe", "000.exe 1"));

    // Those that are gone before their turn are never opened.
    forget(&window);
    let gate = window.icons.gate.clone();
    let held = gate.lock().unwrap();
    for _ in 0..8 {
        window.queue(Key::PageDown);
        window.step();
    }
    window.queue(Key::End);
    for _ in 0..5 {
        window.step();
    }
    drop(held);
    window.settle();
    let last = files(&window);
    assert!(last.contains(&"499.exe".to_owned()));
    assert!(last.len() < first.len() + 3, "{last:?}");
}

#[test]
fn changed_files_have_new_icons() {
    let mut window = Window::with_settings(&[("a.exe", "1"), ("b.exe", "1")], wanted());
    window.settle();
    assert!(has(&mut window, "a.exe", "a.exe 1"));
    forget(&window);
    fs::write(window.path("left/a.exe"), "22").unwrap();
    window.press_with(CTRL, Key::H);
    window.wait("the new icon", |window| has(window, "a.exe", "a.exe 22"));
    assert_eq!(files(&window), ["a.exe"]);

    // Reading a folder again also asks for the icons again.
    forget(&window);
    window.press_with(CTRL, Key::R);
    window.settle();
    let asked = window.icons.asked.lock().unwrap();
    assert_eq!((asked.types.len(), asked.files.len()), (1, 2));
    assert_eq!((asked.drawn.len(), asked.refreshed), (2, 1));
}

#[test]
fn files_that_are_not_here_are_not_opened() {
    let zip = common::zip(&[("a.exe", b"1"), ("b.txt", b"")]);
    let mut window = Window::with_settings(&[("there.exe", "1")], wanted());
    fs::write(window.path("left/a.zip"), zip).unwrap();
    window.press_with(CTRL, Key::R);
    window.settle();
    forget(&window);
    window.select("a.zip");
    window.press(Key::Enter);
    window.wait("the archive", |window| window.has("a.exe"));
    window.settle();
    assert!(has(&mut window, "a.exe", ".exe"));
    assert!(has(&mut window, "b.txt", ".txt"));
    assert!(files(&window).is_empty());
}

#[test]
fn other_lists_have_them_as_well() {
    let there = [("a/x.exe", "1"), ("b/x.exe", "1"), ("c.txt", "text")];
    let mut window = Window::with_settings(&there, wanted());
    window.settle();
    forget(&window);
    let whole = Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 760.0));

    window.press_with(ALT, Key::F7);
    window.press(Key::Enter);
    window.wait("the search", |window| window.has("c.txt"));
    window.settle();
    for icon in ["folder", ".txt", "x.exe 1"] {
        assert!(window.icon_in(icon, whole).is_some(), "{icon}");
    }
    window.press(Key::Escape);

    window.app().run(Command::Duplicates);
    window.settle();
    window.click("Search");
    window.settle();
    assert!(window.icon_in("x.exe 1", whole).is_some());
    window.press(Key::Escape);

    window.app().run(Command::Sync);
    window.settle();
    assert!(window.icon_in("x.exe 1", whole).is_some());
    window.press(Key::Escape);

    window.press_with(CTRL, Key::A);
    window.app().run(Command::MultiRename);
    window.settle();
    assert!(window.icon_in(".txt", whole).is_some());
    window.press(Key::Escape);

    // Both files with the same name were opened.
    let asked = window.icons.asked.lock().unwrap();
    let opened: HashSet<_> = asked.files.iter().collect();
    assert_eq!((opened.len(), asked.files.len()), (2, 2));
}

#[test]
fn lists_scroll_as_fast_as_with_other_icons() {
    let there = |window: &Window| {
        for index in 0..10_000 {
            // A quarter of them have their own.
            let extension = match index % 4 {
                0 => "exe".to_owned(),
                _ => format!("t{}", index % 200),
            };
            let name = format!("left/{index:05}.{extension}");
            fs::write(window.path(&name), "1").unwrap();
        }
    };
    // While they scroll, the icons in many files are being read.
    let mut own = Window::new(&[]);
    let mut system = Window::with_settings(&[], wanted());
    *system.icons.delay.lock().unwrap() = Duration::from_millis(5);
    for window in [&mut own, &mut system] {
        there(window);
        window.press_with(CTRL, Key::R);
        window.settle();
    }
    for view in [View::Details, View::Brief, View::Thumbnails] {
        for window in [&mut own, &mut system] {
            window.app().panes[0].tab_mut().set_view(view);
            window.press(Key::Home);
        }
        let [with_own, with_others] = frames([&mut own, &mut system]);
        println!("{view:?}: {with_own:?} and {with_others:?}");
        assert!(
            with_others < 2 * with_own + Duration::from_millis(5),
            "{with_others:?}, but {with_own:?} with the icons of this program"
        );
    }
}
