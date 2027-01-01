//! Changing files through the window.

mod common;

use common::{CTRL, SHIFT, Way, Window};
use egui::{Key, pos2, vec2};
use ferro_app::{dragging::End, keys::Command, settings::Settings};
use std::path::PathBuf;

const FILES: &[(&str, &str)] = &[
    ("folder/deep/x.txt", "x"),
    ("a.txt", "new a"),
    ("b.txt", "new b"),
    ("c.txt", "new c"),
];

#[test]
fn files_are_copied_to_the_other_pane() {
    let mut window = Window::new(FILES);
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    assert!(window.has("Copy 4 items"), "{}", window.text());
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["folder", "a.txt", "b.txt", "c.txt"]);
    assert_eq!(window.read("right/folder/deep/x.txt"), "x");
    assert_eq!(window.app().panes[0].tab().marked_count(), 0);
}

#[test]
#[cfg(unix)]
fn what_links_lead_to_can_be_copied() {
    let mut window = Window::new(FILES);
    std::os::unix::fs::symlink("folder", window.path("left/link")).unwrap();
    window.press_with(CTRL, Key::R);
    window.select("link");
    window.press(Key::F5);
    window.click_check_box("Copy what links lead to, not the links");
    window.picture("copy-links");
    window.press(Key::Enter);
    let copy = window.path("right/link");
    assert!(copy.symlink_metadata().unwrap().is_dir());
    assert_eq!(window.read("right/link/deep/x.txt"), "x");

    // Moving is another matter: the link goes, and nothing else.
    window.select("link");
    window.press(Key::F6);
    assert!(!window.has("Copy what links lead to, not the links"));
}

#[test]
fn one_file_can_get_a_new_name_on_the_way() {
    let mut window = Window::new(FILES);
    window.select("a.txt");
    window.press(Key::F6);
    window.press(Key::Tab);
    window.press_with(CTRL, Key::A);
    window.type_text("z.txt");
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["z.txt"]);
    assert_eq!(window.names(0), ["folder", "b.txt", "c.txt"]);
}

#[test]
fn conflicts_are_asked_about() {
    let mut window = Window::new(FILES);
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(window.path("right").join(name), "old").unwrap();
    }
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.harness_press(Key::Enter);
    window.wait("a question", |w| w.has("“a.txt” exists already"));
    window.picture("conflict");
    window.harness_answer("Overwrite");
    window.wait("the next one", |w| w.has("“b.txt” exists already"));
    window.harness_answer("Skip");
    window.wait("the last one", |w| w.has("“c.txt” exists already"));
    window.harness_answer("Keep both");
    window.settle();
    assert_eq!(window.read("right/a.txt"), "new a");
    assert_eq!(window.read("right/b.txt"), "old");
    assert_eq!(window.read("right/c.txt"), "old");
    assert_eq!(window.read("right/c (2).txt"), "new c");
}

#[test]
fn the_program_asks_before_it_ends_in_the_middle_of_work() {
    let with_key: fn(&mut Window) = |window| {
        window.app().run(Command::Quit);
        window.step();
        window.step();
    };
    for quit in [with_key, Window::close] {
        for answer in ["Cancel", "Quit"] {
            let mut window = Window::new(FILES);
            std::fs::write(window.path("right/a.txt"), "old").unwrap();
            window.select("a.txt");
            window.press(Key::F5);
            window.harness_press(Key::Enter);
            window.wait("a conflict", |w| w.has("“a.txt” exists already"));
            quit(&mut window);
            quit(&mut window);
            assert!(!window.is_closed);
            // One after the other, and only one question.
            window.harness_answer("Skip");
            let question = "Quit while files are being processed?";
            window.wait("a question", |w| w.has(question));
            window.answer(answer);
            assert_eq!(window.is_closed, answer == "Quit");
            assert!(!window.has(question));
            quit(&mut window);
            assert!(window.is_closed, "there is nothing left to do");
            assert_eq!(window.read("right/a.txt"), "old");
        }
    }
}

#[test]
fn one_answer_counts_for_all() {
    let mut window = Window::new(FILES);
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(window.path("right").join(name), "old").unwrap();
    }
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.harness_press(Key::Enter);
    window.wait("a question", |w| w.has("“a.txt” exists already"));
    window.harness_click("Do this for all conflicts");
    window.wait("more choices", |w| w.has("Overwrite if older"));
    window.harness_answer("Overwrite");
    window.settle();
    for name in ["a", "b", "c"] {
        let content = window.read(&format!("right/{name}.txt"));
        assert_eq!(content, format!("new {name}"));
    }
}

#[test]
fn a_new_name_can_be_chosen_in_a_conflict() {
    let mut window = Window::new(FILES);
    for name in ["a.txt", "taken.txt"] {
        std::fs::write(window.path("right").join(name), "old").unwrap();
    }
    window.select("a.txt");
    window.press(Key::F5);
    window.harness_press(Key::Enter);
    window.wait("a question", |w| w.has("“a.txt” exists already"));
    for (name, complaint) in [
        ("taken.txt", "There is something else with this name."),
        ("a/b", "A name cannot be empty or contain a slash."),
    ] {
        window.harness_fill("New name", name);
        assert!(window.has(complaint), "{}", window.text());
        window.harness_answer("Keep both");
        assert!(window.has("“a.txt” exists already"), "nothing happens");
    }
    window.picture("conflict-name");
    // Appears after the folder was read.
    std::fs::write(window.path("right").join("late.txt"), "late").unwrap();
    window.harness_fill("New name", "late.txt");
    window.wait("another question", |w| w.has("“late.txt” exists already"));
    window.harness_fill("New name", "free.txt");
    window.settle();
    assert_eq!(window.read("right/free.txt"), "new a");
    for (name, content) in [("a", "old"), ("taken", "old"), ("late", "late")] {
        assert_eq!(window.read(&format!("right/{name}.txt")), content);
    }
}

#[test]
fn incomplete_files_are_completed() {
    let mut window = Window::new(FILES);
    for (name, data) in [("a.txt", "old"), ("b.txt", "ne"), ("c.txt", "new ")] {
        std::fs::write(window.path("right").join(name), data).unwrap();
    }
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.harness_press(Key::Enter);
    // The beginning is another one, which shows only when it is compared.
    window.wait("a question", |w| w.has("“a.txt” exists already"));
    window.picture("resume");
    window.harness_answer("Resume");
    window.wait("the same question", |w| {
        w.has("“a.txt” exists already") && !w.has("Resume")
    });
    window.harness_answer("Skip");
    window.wait("the next one", |w| w.has("“b.txt” exists already"));
    window.harness_click("Do this for all conflicts");
    window.wait("more choices", |w| w.has("Overwrite if older"));
    window.harness_answer("Resume");
    window.settle();
    assert_eq!(window.read("right/a.txt"), "old");
    assert_eq!(window.read("right/b.txt"), "new b");
    assert_eq!(window.read("right/c.txt"), "new c");
}

#[test]
fn copies_are_verified_if_wanted() {
    let settings = ferro_app::settings::Settings {
        verify_copies: true,
        ..Default::default()
    };
    let mut window = Window::with_settings(FILES, settings);
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["folder", "a.txt", "b.txt", "c.txt"]);
    assert_eq!(window.read("right/a.txt"), "new a");
}

/// Three files that exist on both sides. The user decides how to overwrite those
/// above `limit` megabytes, and has chosen to overwrite all.
fn overwriting(limit: u64) -> Window {
    let settings = ferro_app::settings::Settings {
        large_file: limit,
        ..Default::default()
    };
    let mut window = Window::with_settings(FILES, settings);
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(window.path("right").join(name), "old").unwrap();
    }
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.harness_press(Key::Enter);
    window.wait("a question", |w| w.has("“a.txt” exists already"));
    window.harness_click("Do this for all conflicts");
    window.wait("more choices", |w| w.has("Overwrite if older"));
    window.harness_answer("Overwrite");
    window
}

#[test]
fn the_way_to_overwrite_large_files_is_asked() {
    let mut window = overwriting(0);
    let question = |name| format!("How should “{name}.txt” be overwritten?");
    window.wait("a question", |w| w.has(&question("a")));
    window.picture("overwrite-large");
    window.harness_answer("Overwrite safely");
    window.wait("the next one", |w| w.has(&question("b")));
    window.harness_answer("Overwrite directly");
    window.wait("the last one", |w| w.has(&question("c")));
    window.harness_answer("Skip");
    window.settle();
    assert_eq!(window.read("right/a.txt"), "new a");
    assert_eq!(window.read("right/b.txt"), "new b");
    assert_eq!(window.read("right/c.txt"), "old");
    assert_eq!(window.names(1), ["folder", "a.txt", "b.txt", "c.txt"]);
}

#[test]
fn one_way_to_overwrite_counts_for_all() {
    for (answer, expected) in [
        ("Overwrite safely", "new"),
        ("Overwrite directly", "new"),
        ("Skip", "old"),
    ] {
        let mut window = overwriting(0);
        window.wait("a question", |w| {
            w.has("How should “a.txt” be overwritten?")
        });
        window.harness_click("Do this for all such files");
        window.harness_answer(answer);
        window.settle();
        for name in ["a", "b", "c"] {
            let content = window.read(&format!("right/{name}.txt"));
            assert!(content.starts_with(expected), "{answer}: {content}");
        }
    }
}

#[test]
fn small_files_are_just_overwritten() {
    let mut window = overwriting(1);
    window.settle();
    assert_eq!(window.read("right/a.txt"), "new a");

    // One byte more than a megabyte is large.
    let source = window.path("left/b.txt");
    for (size, is_large) in [(1 << 20, false), ((1 << 20) + 1, true)] {
        std::fs::write(&source, vec![b'x'; size]).unwrap();
        std::fs::write(window.path("right/b.txt"), "old").unwrap();
        window.press_with(CTRL, Key::R);
        window.select("b.txt");
        window.press(Key::F5);
        window.harness_press(Key::Enter);
        window.wait("a question", |w| w.has("“b.txt” exists already"));
        window.harness_answer("Overwrite");
        if is_large {
            window.wait("the way", |w| w.has("How should “b.txt” be overwritten?"));
            window.harness_answer("Overwrite directly");
        }
        window.settle();
        assert_eq!(window.read("right/b.txt").len(), size);
    }
}

#[test]
fn folders_and_files_are_created() {
    let mut window = Window::new(FILES);
    window.press(Key::F7);
    window.type_text("新資料夾");
    window.press(Key::Enter);
    assert_eq!(window.cursor(), "新資料夾");
    assert!(window.path("left/新資料夾").is_dir());

    window.press_with(SHIFT, Key::F4);
    window.type_text("a.txt");
    window.press(Key::Enter);
    assert!(window.has("It exists already."), "{}", window.text());
    window.type_text("2");
    window.press(Key::Enter);
    assert_eq!(window.read("left/a.txt2"), "");
    assert_eq!(window.read("left/a.txt"), "new a");
}

#[test]
fn new_folders_can_be_called_like_the_item_at_the_cursor() {
    let files = [
        ("album/", ""),
        ("album.2/", ""),
        (".profile", ""),
        ("film.part1.mkv", ""),
        ("影片.mp4", ""),
        ("notes", ""),
    ];
    let settings = Settings {
        show_hidden: true,
        ..Settings::default()
    };
    let mut window = Window::with_settings(&files, settings);
    for (item, name) in [
        ("album", "album"),
        // Only files have an extension.
        ("album.2", "album.2"),
        (".profile", ".profile"),
        ("film.part1.mkv", "film.part1"),
        ("影片.mp4", "影片"),
        ("notes", "notes"),
    ] {
        window.select(item);
        window.press(Key::F7);
        assert_eq!(window.field("Name"), name, "{item}");
        window.press(Key::Escape);
    }

    // A file can get a folder of its own with two keys.
    window.select("film.part1.mkv");
    window.press(Key::F7);
    window.picture("new-folder");
    window.press(Key::Enter);
    assert!(window.path("left/film.part1").is_dir());
    assert_eq!(window.cursor(), "film.part1");
    // The same name again is not possible, but something can be added to it.
    window.press(Key::F7);
    window.press(Key::Enter);
    assert!(window.has("It exists already."), "{}", window.text());
    window.press(Key::End);
    window.type_text(" (2)");
    window.press(Key::Enter);
    assert!(window.path("left/film.part1 (2)").is_dir());

    // Everything is selected, so typing replaces it.
    window.select("影片.mp4");
    window.press(Key::F7);
    window.type_text("films");
    window.press(Key::Enter);
    assert!(window.path("left/films").is_dir());

    // The way up is no item, and new files are not called like others.
    window.press(Key::Home);
    window.press(Key::F7);
    assert_eq!(window.field("Name"), "");
    window.press(Key::Escape);
    window.select("notes");
    window.press_with(SHIFT, Key::F4);
    assert_eq!(window.field("Name"), "");
}

#[test]
fn renaming_keeps_the_extension_unless_asked() {
    let mut window = Window::new(FILES);
    window.select("a.txt");
    window.press(Key::F2);
    // The name without its extension is selected, so typing replaces it.
    window.type_text("報告");
    window.picture("rename");
    window.press(Key::Enter);
    assert_eq!(window.cursor(), "報告.txt");
    assert_eq!(window.read("left/報告.txt"), "new a");

    window.press(Key::F2);
    window.type_text("b");
    window.press(Key::Enter);
    assert!(window.has("It exists already."));
    window.press(Key::Escape);
    assert_eq!(window.read("left/b.txt"), "new b");
}

#[test]
fn names_that_are_not_possible_are_not_taken() {
    let mut window = Window::new(FILES);
    window.select("a.txt");
    window.press(Key::F2);
    window.type_text("x/y");
    window.press(Key::Enter);
    assert!(window.has("A name cannot be empty or contain a slash."));
    window.picture("rename-invalid");
    window.press_with(CTRL, Key::A);
    window.press(Key::Delete);
    window.press(Key::Enter);
    window.type_text("fine");
    window.press(Key::Escape);
    // Nothing happened, and the list has the keyboard again.
    assert_eq!(window.names(0), ["folder", "a.txt", "b.txt", "c.txt"]);
    window.press(Key::ArrowDown);
    assert_eq!(window.cursor(), "b.txt");
}

#[test]
fn arrows_go_on_with_the_next_name() {
    let mut window = Window::new(FILES);
    window.select("a.txt");
    window.press(Key::F2);
    // The list is sorted anew, but the next one is still the one that was below.
    window.type_text("z");
    window.press(Key::ArrowDown);
    window.type_text("y");
    window.press(Key::ArrowDown);
    assert_eq!(window.names(0), ["folder", "c.txt", "y.txt", "z.txt"]);
    // Without a change, only the cursor moves.
    window.press(Key::ArrowDown);
    window.press(Key::ArrowUp);
    window.type_text("x");
    window.press(Key::ArrowUp);
    assert_eq!(window.names(0), ["folder", "x.txt", "y.txt", "z.txt"]);
    window.type_text("drawer");
    window.press(Key::Tab);
    assert_eq!(window.names(0), ["drawer", "x.txt", "y.txt", "z.txt"]);
    window.type_text("first");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["drawer", "first.txt", "y.txt", "z.txt"]);
    assert_eq!(window.read("left/z.txt"), "new a");
    assert_eq!(window.read("left/y.txt"), "new b");
}

#[test]
fn clicking_elsewhere_takes_the_new_name() {
    let mut window = Window::new(FILES);
    window.select("a.txt");
    window.press(Key::F2);
    window.type_text("new");
    window.click("c.txt");
    assert_eq!(window.names(0), ["folder", "b.txt", "c.txt", "new.txt"]);
    assert_eq!(window.cursor(), "c.txt");
    // What is not possible is forgotten.
    window.select("b.txt");
    window.press(Key::F2);
    window.type_text("x/y");
    window.click("folder");
    assert_eq!(window.names(0), ["folder", "b.txt", "c.txt", "new.txt"]);
    window.press(Key::ArrowDown);
    assert_eq!(window.cursor(), "b.txt");
}

#[test]
fn deleting_asks_first() {
    let mut window = Window::new(FILES);
    window.select("folder");
    window.press_with(SHIFT, Key::Delete);
    assert!(
        window.has("Delete “folder” permanently?"),
        "{}",
        window.text()
    );
    window.press(Key::Escape);
    assert!(window.path("left/folder").exists());
    window.press_with(SHIFT, Key::Delete);
    // The keyboard is on the button.
    window.press(Key::Enter);
    assert!(!window.path("left/folder").exists());
    assert_eq!(window.names(0), ["a.txt", "b.txt", "c.txt"]);
}

#[test]
fn the_clipboard_copies_and_moves() {
    let mut window = Window::new(FILES);
    window.select("a.txt");
    window.event(egui::Event::Copy);
    window.press(Key::Tab);
    window.event(egui::Event::Paste("text of the clipboard".into()));
    window.release_v();
    assert_eq!(window.names(1), ["a.txt"], "pasted once");

    window.press(Key::Tab);
    window.select("b.txt");
    window.event(egui::Event::Cut);
    window.press(Key::Tab);
    // Without text in the clipboard, only this can be seen of Ctrl+V.
    window.release_v();
    assert_eq!(window.names(1), ["a.txt", "b.txt"]);
    assert_eq!(window.names(0), ["folder", "a.txt", "c.txt"]);
}

#[test]
fn folder_sizes_are_counted() {
    let mut window = Window::new(FILES);
    window.select("folder");
    window.press(Key::Space);
    let app = window.app();
    let tab = app.panes[0].tab();
    assert_eq!(tab.marked_size(), 1);
    assert_eq!(tab.marked_count(), 1);
}

#[test]
fn files_are_dragged_to_other_programs() {
    let mut window = Window::new(&[("a.txt", "a"), ("b.txt", "b"), ("sub/", "")]);
    let others = window.others.clone();
    let taken = |window: &Window| -> Vec<String> {
        let mut taken = window.others.taken.lock().unwrap();
        let left = window.path("left");
        let name = |file: &PathBuf| file.strip_prefix(&left).unwrap().display().to_string();
        let names = |files: &Vec<PathBuf>| files.iter().map(name).collect::<Vec<_>>().join(" ");
        let all = taken.iter().map(names).collect();
        taken.clear();
        all
    };
    window.select("a.txt");
    window.press(Key::Insert);
    window.press(Key::Insert);
    let outside = pos2(-30.0, 300.0);
    window.hold("b.txt", outside, 3);
    assert_eq!(taken(&window), ["a.txt b.txt"], "only once");
    window.settle();

    // The button counts as released, so nothing is dragged anymore.
    let sub = window.place_of("sub").center();
    window.hover(sub);
    window.settle();
    assert!(!window.has("Copy to"), "{}", window.text());

    // Whoever comes back drops the files here, and not as if they were strange.
    *others.end.lock().unwrap() = End::Here {
        place: sub.into(),
        shift: true,
    };
    window.hold("b.txt", outside, 0);
    window.drop_from_outside(&["left/a.txt", "left/b.txt"]);
    assert_eq!(taken(&window), ["a.txt b.txt"]);
    window.answer("Move");
    assert_eq!(window.read("left/sub/a.txt"), "a");
    assert_eq!(window.read("left/sub/b.txt"), "b");
    assert!(!window.path("left/a.txt").exists());
}

#[test]
fn files_of_other_programs_are_dropped() {
    // Not every system tells where. Then, it is the pane that the user works with.
    let mut window = Window::new(&[("a.txt", "a")]);
    window.press(Key::Tab);
    window.drop_from_outside(&["left/a.txt"]);
    window.answer("Copy");
    assert_eq!(window.read("right/a.txt"), "a");
}

#[test]
fn files_of_other_programs_go_where_they_are_dropped() {
    for way in [Way::Library, Way::System] {
        let mut window = Window::new(&[("folder/in.txt", "in"), ("a.txt", "a")]);
        std::fs::create_dir(window.path("others")).unwrap();
        for name in ["one.txt", "two.txt", "three.txt"] {
            std::fs::write(window.path("others").join(name), name).unwrap();
        }
        let folder = window.place_of("folder").center();
        let [left, right] = [folder + vec2(0.0, 200.0), folder + vec2(500.0, 200.0)];
        window.drag_from_outside(way, &["others/one.txt"], left);
        assert!(!window.has("Copy to"), "{}", window.text());

        // The left side is the one that the user works with.
        window.drop_from_outside_at(way, &["others/one.txt"], right);
        window.answer("Copy");
        assert_eq!(window.read("right/one.txt"), "one.txt", "{way:?}");
        window.press(Key::Tab);
        window.drop_from_outside_at(way, &["others/one.txt", "others/two.txt"], left);
        window.answer("Copy");
        assert_eq!(window.read("left/two.txt"), "two.txt", "{way:?}");
        window.drop_from_outside_at(way, &["others/three.txt"], folder);
        window.answer("Copy");
        assert_eq!(window.read("left/folder/three.txt"), "three.txt", "{way:?}");

        // Nothing takes them there. The mouse is free after that.
        let nowhere = window.screen().center_bottom() - vec2(0.0, 5.0);
        window.drop_from_outside_at(way, &["others/one.txt"], nowhere);
        assert!(!window.has("Copy to"), "{}", window.text());
        window.drag_from_outside(way, &["others/one.txt"], folder);
        window.leave_from_outside(way);
        window.click("a.txt");
        assert!(!window.has("Copy to"), "{}", window.text());
        assert_eq!(window.cursor(), "a.txt", "{way:?}");

        // Something else is in front of the lists.
        window.press(Key::F7);
        window.drop_from_outside_at(way, &["others/one.txt"], left);
        assert!(!window.has("Copy to"), "{}", window.text());
    }
}

#[test]
fn files_are_dragged_into_folders() {
    let mut window = Window::new(FILES);
    window.drag("a.txt", "folder");
    assert!(window.has("Copy “a.txt”"), "{}", window.text());
    window.press(Key::Enter);
    assert_eq!(window.read("left/folder/a.txt"), "new a");
}

#[test]
fn what_is_dragged_is_what_the_user_holds() {
    let mut window = Window::new(FILES);
    window.click("a.txt");
    window.click_with(CTRL, "b.txt");
    window.drag("b.txt", "folder");
    assert!(window.has("Copy 2 items"), "{}", window.text());
    window.press(Key::Escape);
    window.drag("c.txt", "folder");
    assert!(window.has("Copy “c.txt”"), "{}", window.text());
}

#[test]
fn chinese_is_complete() {
    let settings = ferro_app::settings::Settings {
        language: ferro_app::i18n::Language::TraditionalChinese,
        ..Default::default()
    };
    let mut window = Window::with_settings(FILES, settings);
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    assert!(window.has("複製 4 個項目"), "{}", window.text());
    window.press(Key::Escape);
    assert!(!window.has("複製 4 個項目"));
}
