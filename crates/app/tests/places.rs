//! The menu at the beginning of the path, with all that the sidebar leads to.

mod common;

use common::{CTRL, FakeDrives, Window, zip};
use egui::{Key, Rect, vec2};
use ferro_app::{
    favorites::Favorite,
    i18n::Language,
    keys::Command,
    settings::{Settings, Theme},
    visits::Visit,
};
use ferro_vfs::LocalFs;
use std::fs;

const FILES: &[(&str, &str)] = &[
    ("a.txt", "a"),
    ("music/song.mp3", "song"),
    ("photos/b.jpg", "b"),
];

/// Opens the menu of a pane with a click on the arrow.
fn open(window: &mut Window, side: usize) {
    let arrow = window.places_of("Other places")[side];
    window.click_at(arrow.center());
}

/// Clicks an entry of the open menu.
fn choose(window: &mut Window, name: &str) {
    // Between the symbol and the name are two spaces.
    let entries = window.places_with(&format!("  {name}"));
    assert_eq!(entries.len(), 1, "{name}");
    window.click_at(entries[0].center());
}

/// The symbol at the beginning of a path. The arrow is next to it.
fn root(window: &Window, side: usize) -> Rect {
    let arrow = window.places_of("Other places")[side];
    arrow.translate(vec2(-15.0, 0.0))
}

/// What the sidebar has, without the buttons in its rows.
fn sidebar(window: &Window) -> Vec<String> {
    let text = window.text();
    let lines = text.lines().map(str::trim);
    let rows = lines.skip_while(|line| *line != "Label Places");
    let rows = rows.take_while(|line| !line.ends_with("New connection…"));
    let is_row = |line: &&str| {
        let buttons = ["Eject ", "Unmount ", "Disconnect "];
        let name = line.trim_start_matches("Button ");
        !buttons.iter().any(|button| name.starts_with(button))
    };
    let rows = rows.filter(is_row);
    let names = rows.filter_map(|line| line.split_once(' '));
    names.map(|(_, name)| name.to_owned()).collect()
}

/// The same for the open menu.
fn menu(window: &Window) -> Vec<String> {
    // The place of an entry comes last: “/folder”, “C:\folder”, or the end of a long one.
    let is_place = |word: &str| word.starts_with(['/', '…']) || word.get(1..3) == Some(":\\");
    let text = window.text();
    let lines: Vec<_> = text.lines().map(str::trim).collect();
    let first = lines.iter().rposition(|line| *line == "Label Places");
    let rows = lines[first.unwrap()..].iter();
    let rows = rows.take_while(|line| !line.contains(" New connection…"));
    let names = rows.filter_map(|line| {
        let entry = line.strip_prefix("Button ");
        // There is a symbol first.
        let entry = entry.and_then(|entry| entry.split_once(' '));
        let words = entry.map(|(_, name)| name.split_whitespace());
        let name = words.map(|words| words.take_while(|word| !is_place(word)));
        let name = name.map(|words| words.collect::<Vec<_>>().join(" "));
        name.or(line.strip_prefix("Label ").map(str::to_owned))
    });
    names.collect()
}

fn connect(window: &mut Window, server: &str) {
    window.press_with(CTRL, Key::N);
    if window.has("Memory") {
        window.click("Memory");
    }
    window.type_text(server);
    window.click_field("Name (optional)");
    window.type_text(server);
    window.press(Key::Enter);
    let label = format!("Disconnect {server}");
    window.wait("the connection", |w| w.has(&label));
}

#[test]
fn the_menu_has_what_the_sidebar_has() {
    let mut window = Window::new(FILES);
    let check = |window: &mut Window, more: &[&str]| {
        let there = sidebar(window);
        for name in more {
            assert!(there.iter().any(|known| known == name), "{name}: {there:?}");
        }
        open(window, 0);
        assert_eq!(menu(window), there);
        window.press(Key::Escape);
        assert_eq!(window.places_with(" New connection…").len(), 0);
    };
    check(&mut window, &["Places", "Trash", "Network"]);

    let photos = window.path("left/photos");
    let favorite = Favorite::folder(Visit {
        path: LocalFs::from_native(&photos),
        ..Visit::default()
    });
    window.app().settings.favorites.push(favorite);
    window.drives.add_locked("VAULT", &photos);
    window.drives.add("STICK", &window.path("left/music"), true);
    window.drives.add("", &window.path("right"), false);
    window.app().drives.refresh();
    window.wait("the drives", |w| w.has("STICK") && w.has("VAULT"));
    let all = [
        "Favourites",
        "photos",
        "Drives",
        "STICK",
        "VAULT",
        "32.0 GB volume",
    ];
    check(&mut window, &all);

    connect(&mut window, "files.example");
    check(&mut window, &["files.example"]);
    window.click("Disconnect files.example");
    // Whoever has no sidebar has the menu.
    let there = sidebar(&window);
    window.app().run(Command::Sidebar);
    window.settle();
    assert!(!window.has("Trash"));
    open(&mut window, 1);
    assert_eq!(menu(&window), there);
}

#[test]
fn places_open_in_the_pane_with_the_menu() {
    let mut window = Window::new(FILES);
    window.drives.add("STICK", &window.path("left/music"), true);
    window
        .drives
        .add("CARD", &window.path("left/photos"), false);
    window.drives.0.lock().unwrap()[1].file_system =
        window.path("left/photos").to_str().unwrap().into();
    window.app().drives.refresh();
    window.wait("the drives", |w| w.has("STICK") && w.has("CARD"));
    // The sidebar only moves the active one.
    assert_eq!(window.app().active, 0);
    open(&mut window, 1);
    window.picture("places");
    choose(&mut window, "STICK");
    assert_eq!(window.app().active, 1);
    assert_eq!(window.names(1), ["song.mp3"]);
    assert_eq!(window.names(0), ["music", "photos", "a.txt"]);

    // A right click on the symbol does the same, and drives are mounted first.
    let symbol = root(&window, 0);
    window.right_click_at(symbol.center());
    choose(&mut window, "CARD");
    window.wait("the card", |w| w.names(0) == ["b.jpg"]);
    assert_eq!(window.app().active, 0);

    // The one that is shown is marked, and both the arrow and Escape close the menu.
    open(&mut window, 1);
    assert_eq!(window.places_with("  STICK").len(), 1);
    open(&mut window, 1);
    assert_eq!(window.places_with("  STICK").len(), 0);
    assert_eq!(window.app().active, 0, "nothing was chosen");

    // A click on the symbol itself leads to the top, as it always did.
    let symbol = root(&window, 1);
    window.click_at(symbol.center());
    assert_eq!(window.app().active, 1);
    assert!(window.app().panes[1].tab().location.path.is_root());
}

#[test]
fn locked_drives_ask_for_the_password() {
    let mut window = Window::new(FILES);
    let vault = window.path("left/music");
    window.drives.add_locked("VAULT", &vault);
    window.app().drives.refresh();
    window.wait("the drive", |w| w.has("VAULT"));
    open(&mut window, 1);
    choose(&mut window, "VAULT");
    assert!(window.has("Unlock VAULT"));
    window.type_text(FakeDrives::PASSWORD);
    window.press(Key::Enter);
    window.wait("the files", |w| w.names(1) == ["song.mp3"]);
}

#[test]
fn servers_and_archives_have_a_way_back() {
    let mut window = Window::new(FILES);
    let home = window.app().panes[0].tab().location.clone();
    window
        .app()
        .settings
        .favorites
        .push(Favorite::folder(Visit::new(&home, false)));
    connect(&mut window, "files.example");
    assert!(!window.names(0).contains(&"a.txt".to_owned()));
    window.picture("places-server");
    open(&mut window, 0);
    choose(&mut window, "left");
    assert_eq!(window.names(0), ["music", "photos", "a.txt"]);

    fs::write(window.path("left/more.zip"), zip(&[("in/c.txt", b"c")])).unwrap();
    window.press_with(CTRL, Key::R);
    window.select("more.zip");
    window.press(Key::Enter);
    window.wait("the archive", |w| w.names(0) == ["in"]);
    open(&mut window, 0);
    choose(&mut window, "files.example");
    let label = window.app().panes[0].tab().location.fs.label();
    assert!(label.contains("files.example"), "{label}");
}

#[test]
fn the_beginning_of_a_long_path_stays() {
    let deep = "one folder/another folder/the third folder/number four/the last one";
    let file = format!("{deep}/x.txt");
    let mut window = Window::new(&[(&file, "x")]);
    let to = window.path("left").join(deep).display().to_string();
    window.press_with(CTRL, Key::L);
    window.type_text(&to);
    window.press(Key::Enter);
    for width in [1184.0, 900.0, 640.0] {
        window.resize([width, 500.0]);
        let arrow = window.places_of("Other places")[0];
        // The first one is the tab.
        let last = *window.places_of("the last one").last().unwrap();
        assert!(arrow.right() < last.left(), "{width}: {arrow} {last}");
        assert!(last.width() > 30.0, "{width}: {last}");
        assert!(window.has("More folders"), "{width}");
        window.picture(&format!("places-long-{width}"));
        open(&mut window, 0);
        choose(&mut window, "Trash");
        assert!(window.has("Trash"));
        window.press(Key::Escape);
    }
    window.resize([1184.0, 500.0]);
    // The other pane has one too if the folder for the test is deep.
    let more = window.places_of("More folders")[0];
    let arrow = window.places_of("Other places")[0];
    assert!(arrow.right() <= more.left(), "{arrow} {more}");
    window.click_at(more.center());
    window.click("one folder");
    assert_eq!(window.names(0), ["another folder"]);
}

#[test]
fn long_menus_scroll() {
    for (theme, language, new) in [
        (Theme::Light, Language::TraditionalChinese, "新增連線…"),
        (Theme::Dark, Language::English, "New connection…"),
    ] {
        let settings = Settings {
            theme,
            language,
            favorites: (0..30)
                .map(|n| {
                    Favorite::folder(Visit {
                        path: ferro_vfs::VPath::new(&format!("/some/where/folder {n}")),
                        ..Visit::default()
                    })
                })
                .collect(),
            ..Settings::default()
        };
        let mut window = Window::with_settings(FILES, settings);
        window.resize([700.0, 450.0]);
        let title = match language {
            Language::English => "Other places",
            _ => "其他位置",
        };
        let arrow = window.places_of(title)[1];
        window.click_at(arrow.center());
        window.picture(&format!("places-many-{theme:?}"));
        let entry = window.places_with("  folder 3")[0];
        window.scroll_at(entry.center(), 3000.0);
        let last = window.places_with(&format!("  {new}"))[0];
        assert!(window.screen().contains_rect(last), "{last}");
    }
}
