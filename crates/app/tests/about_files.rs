//! What the window tells about one file: below the brief view and next to the mouse.

mod common;

use common::{FakeRemarks, Window, zip};
use egui::Key;
use ferro_app::{
    i18n::Language,
    keys::Command,
    remarks::Remarks,
    settings::{Settings, Theme, View},
};
use ferro_core::Location;
use ferro_vfs::{
    Caps, Entry, ErrorKind, Kind, LocalFs, ReadStream, Result, VPath, Vfs, WriteOptions,
    WriteStream,
};
use std::{
    fs,
    sync::{Arc, Mutex},
};

/// A server that tells what the test wants, and counts what it is asked.
#[derive(Clone, Default)]
struct Server {
    entries: Vec<Entry>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn ask<T>(&self, what: &str) -> Result<T> {
        self.asked.lock().unwrap().push(what.to_owned());
        Err(ErrorKind::Unsupported.into())
    }
}

impl Vfs for Server {
    fn label(&self) -> String {
        "server".into()
    }
    fn caps(&self) -> Caps {
        Caps::default()
    }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.asked.lock().unwrap().push("list".to_owned());
        Ok(match dir.parent() {
            None => self.entries.clone(),
            Some(_) => Vec::new(),
        })
    }
    fn stat(&self, _: &VPath) -> Result<Entry> {
        self.ask("stat")
    }
    fn open_read(&self, _: &VPath, _: u64) -> Result<ReadStream> {
        self.ask("read")
    }
    fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        self.ask("write")
    }
    fn create_dir(&self, _: &VPath) -> Result<()> {
        self.ask("create")
    }
    fn remove_file(&self, _: &VPath) -> Result<()> {
        self.ask("remove")
    }
    fn remove_dir(&self, _: &VPath) -> Result<()> {
        self.ask("remove")
    }
    fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
        self.ask("rename")
    }
}

const TIME: i64 = 1_700_000_000_000;
/// The same in the time zone of this computer, as the details view shows it.
fn time() -> String {
    let time = jiff::Timestamp::from_millisecond(TIME).unwrap();
    let time = time.to_zoned_datetime(jiff::tz::TimeZone::system());
    time.strftime("%Y-%m-%d %H:%M").to_string()
}

const LONG: &str =
    "the minutes of a very long meeting that nobody remembers, second part.final.txt";

fn file(name: &str) -> Entry {
    Entry {
        size: 1_234_567,
        modified: Some(TIME),
        ..Entry::new(name, Kind::File)
    }
}

/// Shows what a server tells in the left pane, in the brief view.
fn on_server(window: &mut Window, entries: Vec<Entry>) -> Server {
    let server = Server {
        entries,
        ..Server::default()
    };
    let place = Location::new(Arc::new(server.clone()), VPath::root());
    let context = egui::Context::default();
    let tab = window.app().panes[0].tab_mut();
    tab.go(place, None, &context);
    tab.set_view(View::Brief);
    window.settle();
    server
}

/// The texts of the line about the item under the cursor, from left to right. It is above the
/// number of items in the left pane.
fn line(window: &Window, items: &str) -> Vec<String> {
    let below = window.place_of_drawn(items).center().y;
    let names = ["Left pane", "左側面板"];
    let list = names.iter().flat_map(|name| window.places_of(name)).next();
    let list = list.unwrap().x_range();
    let mut line = window.drawn();
    line.retain(|(_, place)| {
        (10.0..32.0).contains(&(below - place.center().y)) && list.contains(place.center().x)
    });
    line.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    line.into_iter().map(|(text, _)| text).collect()
}

#[test]
fn views_without_columns_tell_about_the_file_under_the_cursor() {
    for (view, picture) in [
        (Command::Brief, "about-brief"),
        (Command::Thumbnails, "about-thumbnails"),
    ] {
        for theme in [Theme::Light, Theme::Dark] {
            tell_about_the_file_under_the_cursor(view, theme, &format!("{picture}-{theme:?}"));
        }
    }
}

fn tell_about_the_file_under_the_cursor(view: Command, theme: Theme, picture: &str) {
    let files = [("a.txt", "some text"), ("folder/b.txt", "12345"), ("c", "")];
    let settings = Settings {
        theme,
        ..Settings::default()
    };
    let mut window = Window::with_settings(&files, settings);
    window.app().run(view);
    window.settle();
    assert_eq!(line(&window, "3 items"), [".."]);

    window.select("a.txt");
    let shown = line(&window, "3 items");
    let digits = |text: &str| text.replace(|c: char| c.is_ascii_digit(), "0");
    assert_eq!(shown[..2], ["a.txt", "9 B"], "{shown:?}");
    assert_eq!(digits(&shown[2]), "0000-00-00 00:00");
    // Which ones it has depends on the system.
    let letters = if cfg!(windows) { "RHSAI" } else { "rwx-" };
    assert!(shown[3].chars().all(|c| letters.contains(c)), "{shown:?}");
    assert_eq!(shown.len(), 4);
    window.picture(picture);

    // A folder has no size until it is counted.
    window.select("folder");
    let shown = line(&window, "3 items");
    assert_eq!((&*shown[0], shown.len()), ("folder", 3), "{shown:?}");
    window.press(Key::Space);
    let marked = "1 of 3 marked · 5 B";
    window.wait("the size of the folder", |window| window.is_drawn(marked));
    let shown = line(&window, marked);
    assert_eq!(shown[..2], ["folder", "5 B"]);
    assert_eq!(shown.len(), 4);

    // The view with columns has no such line.
    window.app().run(Command::Details);
    window.settle();
    assert!(line(&window, marked).is_empty());
}

#[test]
fn the_line_is_always_there() {
    for view in [Command::Brief, Command::Thumbnails] {
        let mut window = Window::new(&[("empty/x", ""), ("full/a.txt", "")]);
        fs::remove_file(window.path("left/empty/x")).unwrap();
        window.app().run(view);
        window.settle();
        let place = window.place_of_drawn("2 items");
        window.select("empty");
        window.press(Key::Enter);
        assert_eq!(line(&window, "0 items"), [".."]);
        assert_eq!(
            window.place_of_drawn("0 items").center().y,
            place.center().y
        );
    }
}

/// The line takes some of the room of the list.
#[test]
fn the_cursor_stays_in_sight_above_the_line() {
    let names: Vec<_> = (1..=60).map(|n| format!("file {n}.txt")).collect();
    let files: Vec<_> = names.iter().map(|name| (&**name, "text")).collect();
    let mut window = Window::new(&files);
    window.resize([900.0, 420.0]);
    for view in [Command::Thumbnails, Command::Brief] {
        window.app().run(view);
        window.settle();
        for key in [Key::End, Key::PageUp, Key::ArrowUp, Key::PageDown, Key::End] {
            window.press(key);
            let name = window.cursor();
            let item = window.place_of(&name);
            let below = window.place_of_drawn("60 items").center().y - 32.0;
            assert!(item.bottom() <= below + 1.0, "{name}: {item:?}, {below}");
            assert_eq!(line(&window, "60 items")[0], name);
        }
    }
}

#[test]
fn servers_archives_and_files_in_the_cloud_are_told_about() {
    let mut window = Window::new(&[]);
    fs::write(window.path("left/a.zip"), zip(&[("docs/b.txt", b"second")])).unwrap();
    let entries = vec![
        Entry {
            mode: Some(0o640),
            ..file("a")
        },
        Entry {
            attributes: Some(0x23),
            ..file("b")
        },
        Entry {
            online_only: true,
            ..file("c")
        },
        Entry::new("d", Kind::File),
    ];
    let server = on_server(&mut window, entries);
    let time = time();
    for (name, facts) in [
        ("a", &["1.18 MB", &time, "rw-r-----"][..]),
        ("b", &["1.18 MB", &time, "RHA"]),
        ("c", &["1.18 MB", &time]),
        ("d", &["0 B"]),
    ] {
        window.select(name);
        assert_eq!(line(&window, "4 items"), [&[name][..], facts].concat());
    }
    assert_eq!(*server.asked.lock().unwrap(), ["list"]);

    // An archive, where the folder of a file belongs to its name when they are all shown
    let place = Location::new(
        Arc::new(LocalFs),
        LocalFs::from_native(&window.path("left")),
    );
    let context = egui::Context::default();
    window.app().panes[0].tab_mut().go(place, None, &context);
    window.settle();
    window.select("a.zip");
    window.press(Key::Enter);
    window.app().run(Command::Flat);
    window.settle();
    window.select("docs/b.txt");
    let shown = line(&window, "1 item");
    assert_eq!(shown[..2], ["docs/b.txt", "6 B"], "{shown:?}");
}

#[test]
fn long_names_are_shortened_in_narrow_panes() {
    for (language, items) in [
        (Language::English, "2 items"),
        (Language::TraditionalChinese, "2 個項目"),
    ] {
        let settings = Settings {
            language,
            ..Settings::default()
        };
        let mut window = Window::with_settings(&[], settings);
        let entries = vec![
            Entry {
                mode: Some(0o644),
                ..file(LONG)
            },
            Entry {
                mode: Some(0o644),
                ..file(&"檔案名稱很長".repeat(9))
            },
        ];
        on_server(&mut window, entries);
        window.select(LONG);
        let mut counts = Vec::new();
        for width in [1300.0, 1000.0, 640.0, 520.0] {
            window.resize([width, 400.0]);
            window.picture(&format!("about-{language:?}-{width}"));
            let shown = line(&window, items);
            counts.push(shown.len());
            let (start, end) = shown[0].split_once('…').unwrap();
            assert!(LONG.starts_with(start) && LONG.ends_with(end), "{shown:?}");
            assert!(end.contains("txt"), "{shown:?}");
            // Nothing else is ever cut.
            let time = time();
            let facts = ["1.18 MB", &time, "rw-r--r--"];
            assert_eq!(shown[1..], facts[..shown.len() - 1]);
        }
        assert_eq!(counts[0], 4);
        assert!(counts.is_sorted_by(|a, b| a >= b), "{counts:?}");
        assert!(counts[3] < 4, "{counts:?}");
    }
}

/// Where the mouse has to be to rest on an item.
fn on(window: &Window, name: &str) -> egui::Pos2 {
    window.place_of(name).left_center() + egui::vec2(30.0, 0.0)
}

/// What the hint about an item says, line by line.
fn hint(window: &mut Window, name: &str) -> Vec<String> {
    let at = on(window, name);
    let mut hints = window.hints(at);
    hints.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    hints.into_iter().map(|(text, _)| text).collect()
}

/// Files that say all there is.
fn known() -> Vec<Entry> {
    vec![
        Entry {
            created: Some(TIME - 86_400_000),
            accessed: Some(TIME + 5_000),
            mode: Some(0o640),
            owner: Some("arthur".into()),
            group: Some("users".into()),
            ..file("a")
        },
        Entry {
            online_only: true,
            ..file("b")
        },
        Entry {
            link_target: Some("somewhere/else".to_owned()),
            ..Entry::new("c", Kind::LinkToDir)
        },
        Entry {
            created: Some(TIME),
            ..file(LONG)
        },
    ]
}

#[test]
fn hints_tell_all_about_a_file() {
    let mut window = Window::new(&[]);
    let server = on_server(&mut window, known());
    let (date, _) = time()
        .split_once(' ')
        .map(|(a, b)| (a.to_owned(), b))
        .unwrap();
    for view in [View::Details, View::Brief, View::Thumbnails] {
        window.app().panes[0].tab_mut().set_view(view);
        window.settle();
        let shown = hint(&mut window, "a");
        window.picture(&format!("hint-{view:?}"));
        let text = shown.join("|");
        for part in [
            "a|",
            "Size|1.18 MB (1,234,567 bytes)",
            &format!("Modified|{date}"),
            "Created|20",
            "Accessed|20",
            "Permissions|rw-r-----",
            "Owner|arthur",
            "Group|users",
        ] {
            assert!(text.contains(part), "{view:?}: {part} is not in {text}");
        }
        assert_eq!(shown.len(), 1 + 2 * 7);
        let shown = hint(&mut window, "b");
        let note = "Only in the cloud. Opening it downloads 1.18 MB.";
        assert_eq!(shown.last().unwrap(), note);
        assert_eq!(shown.len(), 1 + 2 * 2 + 1);
        assert_eq!(hint(&mut window, "c"), ["c", "Target", "somewhere/else"]);
        // Others can read it, too.
        assert!(window.has("Target: somewhere/else"), "{}", window.text());
        // Long names are complete.
        assert_eq!(hint(&mut window, LONG)[0], LONG);
    }
    assert_eq!(*server.asked.lock().unwrap(), ["list"]);
}

#[test]
fn a_hint_goes_when_it_is_not_wanted() {
    let mut window = Window::new(&[]);
    on_server(&mut window, known());
    window.app().run(Command::Details);
    window.settle();
    window.pace = Some(0.1);
    let is_shown = |window: &Window| window.is_drawn("Owner");
    let at = on(&window, "a");
    let appears = |window: &mut Window, after: std::ops::Range<f64>| {
        let mut time = 0.0;
        while !is_shown(window) {
            assert!(time < after.end, "it does not appear");
            window.pass(0.1);
            time += 0.1;
        }
        assert!(time >= after.start, "it appears after {time} s");
    };
    window.hover(at);
    appears(&mut window, 0.2..0.8);
    // It stays as long as the mouse does.
    window.pass(3.0);
    assert!(is_shown(&window));

    // The next item takes the same time again, although other hints appear at once.
    let next = on(&window, "b");
    window.hover(next);
    window.pass(0.1);
    assert!(!is_shown(&window) && !window.text().contains("Only in the cloud."));
    window.pass(1.0);
    assert!(window.text().contains("Only in the cloud."));
    window.hover(at);
    appears(&mut window, 0.2..0.8);

    // Keys, until the mouse moves again
    window.press(Key::ArrowDown);
    window.pass(1.0);
    assert!(!is_shown(&window));
    window.hover(at + egui::vec2(3.0, 0.0));
    appears(&mut window, 0.2..0.8);

    // A click, and the menu that another one opens
    window.click_at(at);
    window.pass(1.0);
    assert!(!is_shown(&window));
    window.hover(at + egui::vec2(3.0, 0.0));
    appears(&mut window, 0.2..0.8);
    window.right_click_at(at);
    window.pass(1.0);
    window.hover(at + egui::vec2(3.0, 0.0));
    window.pass(1.0);
    assert!(!is_shown(&window) && !window.menu_entries().is_empty());
    window.press(Key::Escape);
    window.settle();

    // The wheel
    window.hover(at);
    appears(&mut window, 0.0..2.0);
    window.turn_wheel(egui::Modifiers::NONE, 10.0);
    assert!(!is_shown(&window));
    appears(&mut window, 0.2..0.8);

    // While a file gets another name, and while it is dragged
    window.hover(at);
    appears(&mut window, 0.0..2.0);
    window.select("a");
    window.app().run(Command::Rename);
    window.settle();
    window.hover(next);
    window.pass(1.0);
    assert!(!window.text().contains("Only in the cloud."));
    window.press(Key::Escape);
    window.settle();
    window.hold_at(at, next, 20);
    assert!(!window.text().contains("Only in the cloud."));
    assert!(!is_shown(&window), "{}", window.text());
}

#[test]
fn hints_about_files_can_be_turned_off() {
    let mut window = Window::new(&[]);
    on_server(&mut window, known());
    let _ = hint(&mut window, "a");
    assert!(window.is_drawn("Owner"));
    window.press_with(common::CTRL, Key::Comma);
    window.settle();
    window.click("File list");
    window.click_check_box("Show details when the mouse rests on a file");
    window.press(Key::Escape);
    window.settle();
    assert_eq!(hint(&mut window, "a"), [""; 0]);
    // What there was before stays: long names, and files that are only online.
    assert_eq!(hint(&mut window, LONG), [LONG]);
    let note = "Only in the cloud. Opening it downloads 1.18 MB.";
    assert_eq!(hint(&mut window, "b"), [note]);
}

#[test]
fn hints_stay_in_the_window() {
    for (theme, language) in [
        (Theme::Dark, Language::English),
        (Theme::Light, Language::TraditionalChinese),
    ] {
        let settings = Settings {
            theme,
            language,
            ..Settings::default()
        };
        let mut window = Window::with_settings(&[], settings);
        let name = "without_a_space_".repeat(12) + ".txt";
        let mut entries = known();
        for number in 0..40 {
            entries.push(file(&format!("{number:02} {name}")));
        }
        entries.push(Entry {
            link_target: Some("a/very/long/path/".repeat(100)),
            ..file("z")
        });
        on_server(&mut window, entries);
        for size in [[1000.0, 640.0], [640.0, 400.0]] {
            window.resize(size);
            window.app().run(Command::Details);
            for key in ["a", "z"] {
                window.hover(egui::pos2(1.0, 1.0));
                window.select(key);
                window.settle();
                let at = on(&window, key);
                let hints = window.hints(at);
                window.picture(&format!("hint-{theme:?}-{}-{key}", size[0]));
                let screen = window.screen();
                assert!(hints.len() > 4);
                for (text, place) in hints {
                    assert!(screen.contains_rect(place), "{place:?} {text}");
                    assert!(!place.contains(at));
                }
            }
        }
    }
}

#[test]
fn scrolling_with_the_mouse_on_a_list_takes_no_longer() {
    let open = |file_hints| {
        let settings = Settings {
            file_hints,
            ..Settings::default()
        };
        let mut window = Window::with_settings(&[], settings);
        let files = (0..100_000).map(|number| Entry {
            owner: Some("arthur".into()),
            ..file(&format!("{number:05}.txt"))
        });
        on_server(&mut window, files.collect());
        window.app().run(Command::Details);
        window.settle();
        window.press(Key::Home);
        let at = on(&window, "00003.txt");
        assert_eq!(window.hints(at).len() > 1, file_hints);
        window
    };
    let [without, with] = common::frames([&mut open(false), &mut open(true)]);
    println!("{without:?} without hints, {with:?} with them");
    assert!(with < 2 * without + std::time::Duration::from_millis(5));
}

/// What the system says about a document.
fn document(remarks: &FakeRemarks) {
    let words = Remarks {
        owner: Some("COMPUTER\\arthur".to_owned()),
        lines: ["Authors: Arthur", "Pages: 12", "a line without a title"]
            .map(str::to_owned)
            .into(),
    };
    let mut known = remarks.known.lock().unwrap();
    known.insert("report.txt".to_owned(), words);
}

fn asked(window: &Window) -> Vec<String> {
    std::mem::take(&mut window.remarks.asked.lock().unwrap())
}

fn has_question(window: &mut Window) -> bool {
    !window.remarks.asked.lock().unwrap().is_empty()
}

#[test]
fn the_system_tells_more() {
    let mut window = Window::new(&[("report.txt", "text"), ("other.txt", ""), ("crash.txt", "")]);
    document(&window.remarks);
    let gate = window.remarks.gate.clone();
    let held = gate.lock().unwrap();
    // The answer takes long. The hint is there already.
    let shown = hint(&mut window, "report.txt");
    let known = shown.len();
    assert!(known > 4 && !window.is_drawn("Authors"), "{shown:?}");
    window.picture("remarks-before");
    window.wait("the question", has_question);
    assert_eq!(asked(&window), ["report.txt"]);
    drop(held);
    window.wait("the answer", |window| window.is_drawn("Authors"));
    window.picture("remarks-after");
    assert!(window.has("Pages: 12") && window.has("a line without a title"));
    // The list knows the owner itself where this test runs.
    assert_eq!(window.is_drawn("COMPUTER\\arthur"), cfg!(windows));

    // Known things are not asked again.
    let _ = hint(&mut window, "other.txt");
    window.wait("the other file", has_question);
    assert_eq!(asked(&window), ["other.txt"]);
    let shown = hint(&mut window, "report.txt");
    assert!(shown.contains(&"Authors".to_owned()) && asked(&window).is_empty());
    // Another version of the file is.
    fs::write(window.path("left/report.txt"), "more text").unwrap();
    window.press_with(common::CTRL, Key::R);
    let _ = hint(&mut window, "report.txt");
    window.wait("the answer", |window| window.is_drawn("Authors"));
    assert_eq!(asked(&window), ["report.txt"]);

    // Something in the system can go wrong.
    let shown = hint(&mut window, "crash.txt");
    assert!(shown.len() > 4);
    window.wait("the question", has_question);
    assert_eq!(asked(&window), ["crash.txt"]);
    let _ = hint(&mut window, "report.txt");
    assert!(window.is_drawn("Authors"));
}

#[test]
fn whoever_moves_on_gets_no_answer() {
    let mut window = Window::new(&[("report.txt", "text"), ("other.txt", "")]);
    document(&window.remarks);
    let gate = window.remarks.gate.clone();
    let held = gate.lock().unwrap();
    let _ = hint(&mut window, "report.txt");
    window.wait("the question", has_question);
    assert_eq!(asked(&window), ["report.txt"]);
    // As long as there is no answer, nothing else is asked, and hints go on.
    let shown = hint(&mut window, "other.txt");
    assert!(shown.len() > 4 && asked(&window).is_empty());
    window.hover(egui::pos2(1.0, 1.0));
    window.settle();
    drop(held);
    std::thread::sleep(std::time::Duration::from_millis(100));
    window.pass(1.0);
    assert!(asked(&window).is_empty(), "nobody waits for the other file");
    assert!(!window.is_drawn("Authors"));
}

#[test]
fn the_system_is_not_asked_about_everything() {
    let mut window = Window::new(&[("report.txt", "text"), ("folder/x", "")]);
    document(&window.remarks);
    fs::write(window.path("left/a.zip"), zip(&[("report.txt", b"text")])).unwrap();
    window.press_with(common::CTRL, Key::R);
    window.select("a.zip");
    window.press(Key::Enter);
    assert!(hint(&mut window, "report.txt").len() > 2);
    on_server(&mut window, vec![file("report.txt")]);
    assert!(hint(&mut window, "report.txt").len() > 2);
    window.pass(1.0);
    assert_eq!(asked(&window), [""; 0]);

    // The user can do without it.
    let mut settings = Settings {
        system_hints: false,
        ..Settings::default()
    };
    for file_hints in [true, false] {
        settings.file_hints = file_hints;
        let mut window = Window::with_settings(&[("report.txt", "text")], settings.clone());
        document(&window.remarks);
        assert_eq!(hint(&mut window, "report.txt").len() > 4, file_hints);
        window.pass(1.0);
        assert_eq!(asked(&window), [""; 0]);
    }
    // Without any hints there is nothing to ask for.
    settings.system_hints = true;
    let mut window = Window::with_settings(&[("report.txt", "text")], settings);
    assert_eq!(hint(&mut window, "report.txt"), [""; 0]);
    assert_eq!(asked(&window), [""; 0]);
    window.press_with(common::CTRL, Key::Comma);
    window.click("File list");
    assert!(!window.is_enabled("Also what the system says, such as the author of a document"));
    window.click_check_box("Show details when the mouse rests on a file");
    assert!(window.is_enabled("Also what the system says, such as the author of a document"));
    window.picture("remarks-settings");
}
