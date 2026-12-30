//! What the window tells about one file: below the brief view and next to the mouse.

mod common;

use common::{Window, zip};
use egui::Key;
use ferro_app::{
    i18n::Language,
    keys::Command,
    settings::{Settings, View},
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
fn the_brief_view_tells_about_the_file_under_the_cursor() {
    let mut window = Window::new(&[("a.txt", "some text"), ("folder/b.txt", "12345"), ("c", "")]);
    window.app().run(Command::Brief);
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
    window.picture("about-brief");

    // A folder has no size until it is counted.
    window.press(Key::Home);
    window.press(Key::ArrowDown);
    let shown = line(&window, "3 items");
    assert_eq!((&*shown[0], shown.len()), ("folder", 3), "{shown:?}");
    window.press(Key::Space);
    let marked = "1 of 3 marked · 5 B";
    window.wait("the size of the folder", |window| window.is_drawn(marked));
    let shown = line(&window, marked);
    assert_eq!(shown[..2], ["folder", "5 B"]);
    assert_eq!(shown.len(), 4);

    // Other views have no such line.
    window.app().run(Command::Details);
    window.settle();
    assert!(line(&window, marked).is_empty());
}

#[test]
fn the_line_is_always_there() {
    let mut window = Window::new(&[("empty/x", ""), ("full/a.txt", "")]);
    fs::remove_file(window.path("left/empty/x")).unwrap();
    window.app().run(Command::Brief);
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
