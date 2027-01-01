//! The list of files: long ones, and everything the mouse can do in it.

mod common;

use common::{ALT, CTRL, CTRL_SHIFT, SHIFT, Window, frames};
use egui::{Key, Modifiers};
use ferro_app::{
    keys::Command,
    settings::{Settings, ThumbnailSize, View},
};
use ferro_core::Location;
use ferro_vfs::{Caps, Entry, ErrorKind, Kind, ReadStream, Result, VPath, Vfs, WriteOptions};
use std::{
    fs,
    io::{self, Read},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

/// A folder with many files, which exist only here and have no end.
struct Crowd {
    count: usize,
    extension: &'static str,
    /// Of the smallest one. The others have one byte more each.
    size: u64,
    /// How many files were opened, and how many of them were closed again.
    opened: Arc<AtomicUsize>,
    closed: Arc<AtomicUsize>,
}

struct Endless(Arc<AtomicUsize>);

impl Read for Endless {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        std::thread::sleep(Duration::from_millis(1));
        buffer.fill(0);
        Ok(buffer.len())
    }
}

impl Drop for Endless {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

impl Vfs for Crowd {
    fn label(&self) -> String {
        "crowd".into()
    }
    fn caps(&self) -> Caps {
        Caps::default()
    }
    fn list(&self, _: &VPath) -> Result<Vec<Entry>> {
        let file = |index| Entry {
            size: self.size + index as u64,
            modified: Some(1_700_000_000_000),
            ..Entry::new(format!("file {index}.{}", self.extension), Kind::File)
        };
        Ok((1..=self.count).map(file).collect())
    }
    fn stat(&self, _: &VPath) -> Result<Entry> {
        Err(ErrorKind::Unsupported.into())
    }
    fn open_read(&self, _: &VPath, _: u64) -> Result<ReadStream> {
        self.opened.fetch_add(1, Ordering::Relaxed);
        Ok(Box::new(Endless(self.closed.clone())))
    }
    fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn ferro_vfs::WriteStream>> {
        Err(ErrorKind::Unsupported.into())
    }
    fn create_dir(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
    fn remove_file(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
    fn remove_dir(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
    fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
}

const VIEWS: [View; 3] = [View::Details, View::Brief, View::Thumbnails];

/// Shows that many files in the left pane.
fn crowd(count: usize) -> Window {
    let mut window = Window::new(&[]);
    go(
        &mut window,
        Crowd {
            count,
            extension: "txt",
            size: 0,
            opened: Arc::default(),
            closed: Arc::default(),
        },
    );
    assert_eq!(window.names(0).len(), count);
    window
}

fn go(window: &mut Window, crowd: Crowd) {
    let place = Location::new(Arc::new(crowd), VPath::root());
    let context = egui::Context::default();
    window.app().panes[0].tab_mut().go(place, None, &context);
    window.settle();
}

/// Names of what is chosen in the left pane.
fn chosen(window: &mut Window) -> Vec<String> {
    let chosen = window.app().panes[0].tab().chosen();
    chosen.into_iter().map(|entry| entry.name.clone()).collect()
}

#[test]
fn long_lists_scroll_as_fast_as_short_ones() {
    let mut short = crowd(1_000);
    let mut long = crowd(100_000);
    for view in VIEWS {
        for window in [&mut short, &mut long] {
            window.press_with(CTRL, Key::D);
            window.app().panes[0].tab_mut().set_view(view);
            window.press(Key::Home);
        }
        for what in ["", ", everything marked"] {
            let [few, many] = frames([&mut short, &mut long]);
            println!("{view:?}{what}: {few:?} and {many:?}");
            assert!(
                many < 2 * few + Duration::from_millis(5),
                "{many:?}, but {few:?} for a short list{what}"
            );
            long.press_with(CTRL, Key::A);
        }
    }
}

/// Number in the name of the item under the cursor.
fn number(window: &mut Window) -> usize {
    let name = window.cursor();
    name[5..name.len() - 4].parse().unwrap()
}

#[test]
fn the_brief_view_has_columns() {
    let mut window = crowd(200);
    window.press_with(CTRL, Key::F1);
    window.picture("brief");
    assert!(window.has("file 1.txt") && window.has("file 50.txt"));
    let top = window.place_of("file 1.txt").top();
    // As many rows as the first column has
    let is_next = |n: &usize| window.place_of(&format!("file {n}.txt")).top() == top;
    let rows = (2..200).find(is_next).unwrap() - 1;
    window.press(Key::ArrowRight);
    assert_eq!(number(&mut window), 1 + rows);
    window.press(Key::ArrowDown);
    window.press(Key::ArrowRight);
    assert_eq!(number(&mut window), 2 + 2 * rows);
    window.press(Key::ArrowLeft);
    window.press(Key::ArrowUp);
    window.press(Key::ArrowUp);
    assert_eq!(number(&mut window), rows);

    // Shift marks the items on the way.
    window.press_with(SHIFT, Key::ArrowRight);
    assert_eq!(chosen(&mut window).len(), rows);
    window.press_with(CTRL, Key::D);

    // The wheel goes to the right, and the keys bring the cursor back.
    window.scroll("file 5.txt", 5000.0);
    assert!(!window.has("file 5.txt") && window.has("file 200.txt"));
    window.click_with(CTRL, "file 199.txt");
    assert_eq!(chosen(&mut window), ["file 199.txt"]);
    window.press(Key::Home);
    assert!(window.has("file 1.txt") && !window.has("file 200.txt"));

    // It can be sorted by what is not shown.
    window.click_first("Size");
    window.click_first("Size");
    assert_eq!(window.names(0)[0], "file 200.txt");
}

#[test]
fn every_tab_has_its_own_view() {
    let mut window = Window::new(&[("a", ""), ("b/c", "")]);
    window.press_with(CTRL, Key::F1);
    // New tabs look like the one before.
    window.press_with(CTRL, Key::T);
    let views = |window: &mut Window, side: usize| {
        let tabs = window.app().panes[side].tabs.iter();
        tabs.map(|tab| tab.view()).collect::<Vec<_>>()
    };
    assert_eq!(views(&mut window, 0), [View::Brief, View::Brief]);
    window.click_first("Show as");
    window.picture("view-menu");
    window.click_menu("Details");
    assert_eq!(views(&mut window, 0), [View::Brief, View::Details]);
    // The button belongs to its pane, even if that is not the active one.
    window.click_last("Show as");
    window.click_menu("Brief");
    assert_eq!(views(&mut window, 1), [View::Brief]);
    assert_eq!(window.app().active, 1);
    window.press(Key::Tab);
    // Another folder keeps the view.
    window.press_with(CTRL, Key::Tab);
    window.double_click("b");
    assert_eq!(window.names(0), ["c"]);
    assert_eq!(views(&mut window, 0), [View::Brief, View::Details]);
    let mut window = window.restart();
    let saved = window.app().settings.window.panes.clone();
    let views = |side: usize| -> Vec<_> { saved[side].list.iter().map(|tab| tab.view).collect() };
    assert_eq!(views(0), [View::Brief, View::Details]);
    assert_eq!(views(1), [View::Brief]);
}

#[test]
fn arrows_move_in_the_filter_and_not_in_the_list() {
    let mut window = crowd(200);
    window.press_with(CTRL, Key::F1);
    window.type_text("9");
    assert_eq!(window.names(0).len(), 38);
    let before = window.cursor();
    window.press(Key::ArrowLeft);
    assert_eq!(window.cursor(), before);
    window.type_text("1");
    assert_eq!(window.app().panes[0].tab().filter(), "19");
    let before = window.cursor();
    window.press(Key::ArrowDown);
    assert_ne!(window.cursor(), before, "up and down are for the list");
}

#[test]
fn the_filter_can_be_opened_before_anything_is_typed() {
    let mut window = crowd(20);
    // The harness learns about the window in the way of screen readers, and they want to know
    // the field that has the keyboard.
    window.press_with(CTRL, Key::S);
    assert_eq!(window.focused().as_deref(), Some("Filter"));
    window.type_text("19");
    assert_eq!(window.app().panes[0].tab().filter(), "19");
    assert_eq!(window.names(0), ["file 19.txt"]);
}

#[test]
fn the_list_follows_the_cursor() {
    let mut window = crowd(500);
    assert!(window.has("file 1.txt") && !window.has("file 100.txt"));
    window.press(Key::End);
    assert_eq!(window.cursor(), "file 500.txt");
    assert!(window.has("file 500.txt") && !window.has("file 1.txt"));
    // A page keeps one row of the last one in sight.
    let shown = |window: &Window| {
        (1..=500)
            .filter(|n| window.has(&format!("file {n}.txt")))
            .count()
    };
    let rows = shown(&window);
    assert!((15..30).contains(&rows), "{rows} rows");
    window.press(Key::PageUp);
    let first = window.cursor();
    let number: usize = first[5..first.len() - 4].parse().unwrap();
    assert!((500 - rows..=500 - rows + 2).contains(&number), "{first}");
    window.press(Key::ArrowUp);
    assert_eq!(window.cursor(), format!("file {}.txt", number - 1));
    window.press(Key::PageDown);
    window.press(Key::PageDown);
    assert_eq!(window.cursor(), "file 500.txt");
    window.press(Key::Home);
    assert!(window.has("file 1.txt"));
}

#[test]
fn arrows_to_the_sides_lead_to_the_ends_of_the_list_with_details() {
    let mut window = crowd(200);
    let go = |window: &mut Window, modifiers, key| {
        window.press_with(modifiers, key);
        window.app().panes[0].tab().cursor()
    };
    const NONE: Modifiers = Modifiers::NONE;
    assert_eq!(go(&mut window, NONE, Key::ArrowRight), 199);
    assert!(window.has("file 200.txt") && !window.has("file 1.txt"));
    assert_eq!(go(&mut window, NONE, Key::ArrowRight), 199);
    assert_eq!(go(&mut window, NONE, Key::ArrowLeft), 0);
    assert!(window.has("file 1.txt") && !window.has("file 200.txt"));
    assert_eq!(go(&mut window, NONE, Key::ArrowLeft), 0);

    // With Shift they mark the items on the way, like Home and End.
    for (key, like) in [(Key::ArrowLeft, Key::Home), (Key::ArrowRight, Key::End)] {
        let mut marked = Vec::new();
        for key in [key, like] {
            window.select("file 9.txt");
            marked.push((go(&mut window, SHIFT, key), chosen(&mut window)));
            window.press_with(CTRL, Key::D);
        }
        assert!(marked[0].1.len() >= 8, "{marked:?}");
        assert_eq!(marked[0], marked[1]);
    }

    // While something is typed in the filter, they move there.
    window.press(Key::Home);
    window.type_text("9");
    let before = window.cursor();
    for key in [Key::ArrowLeft, Key::ArrowRight] {
        window.press(key);
        assert_eq!(window.cursor(), before);
    }
}

#[test]
fn the_wheel_scrolls_without_the_cursor() {
    let mut window = crowd(500);
    let before = window.place_of("file 10.txt");
    window.scroll("file 5.txt", 54.0);
    let after = window.place_of("file 10.txt");
    assert_eq!(before.top() - after.top(), 54.0);
    window.scroll("file 10.txt", 5000.0);
    assert!(!window.has("file 10.txt"));
    assert_eq!(window.cursor(), "file 1.txt");
    // What is clicked is what is seen there.
    window.click("file 190.txt");
    assert_eq!(window.cursor(), "file 190.txt");
    window.press(Key::ArrowDown);
    assert_eq!(window.cursor(), "file 191.txt");
}

#[test]
fn items_are_marked_with_the_mouse() {
    let mut window = crowd(20);
    window.click("file 3.txt");
    assert_eq!(chosen(&mut window), ["file 3.txt"]);
    window.click_with(CTRL, "file 5.txt");
    window.click_with(CTRL, "file 7.txt");
    let several = ["file 3.txt", "file 5.txt", "file 7.txt"];
    assert_eq!(chosen(&mut window), several);
    window.click("file 4.txt");
    assert_eq!(chosen(&mut window), ["file 4.txt"]);
    assert_eq!(window.app().panes[0].tab().marked_count(), 0);
    window.type_text("/");
    assert_eq!(chosen(&mut window), several);

    window.click("file 9.txt");
    window.click_with(SHIFT, "file 12.txt");
    window.click_with(SHIFT, "file 5.txt");
    let range = [
        "file 5.txt",
        "file 6.txt",
        "file 7.txt",
        "file 8.txt",
        "file 9.txt",
    ];
    assert_eq!(chosen(&mut window), range);
    assert_eq!(window.app().panes[0].tab().marked_size(), 35);

    // The menu of a marked item is about all of them, others lose the marks.
    window.right_click_last("file 6.txt");
    assert!(window.text().contains(" Properties"), "the menu is open");
    window.press(Key::Escape);
    assert_eq!(chosen(&mut window), range);
    // A click only closes the menu.
    window.right_click_last("file 6.txt");
    window.click("file 2.txt");
    assert!(!window.text().contains(" Properties"), "the menu is closed");
    assert_eq!(chosen(&mut window), range);
    window.right_click_last("file 2.txt");
    window.press(Key::Escape);
    assert_eq!(chosen(&mut window), ["file 2.txt"]);
}

#[test]
fn a_click_on_nothing_unmarks_everything() {
    for command in [Command::Details, Command::Brief, Command::Thumbnails] {
        let mut window = Window::new(&[("a", ""), ("b", ""), ("../right/c", "")]);
        window.app().run(command);
        window.settle();
        window.click("c");
        window.press_with(CTRL, Key::A);
        window.click("a");
        window.click_with(CTRL, "b");
        assert_eq!(chosen(&mut window), ["a", "b"], "{command:?}");
        let list = window.place_of("Left pane");
        window.click_at(list.right_bottom() - egui::vec2(20.0, 20.0));
        assert_eq!(window.app().panes[0].tab().marked_count(), 0);
        let other = window.app().panes[1].tab().marked_count();
        assert_eq!(other, 1, "the other pane is not concerned");
    }
}

#[test]
fn columns_get_other_widths() {
    let mut window = Window::new(&[("a.txt", "12"), ("b.txt", "1"), ("../right/c", "")]);
    window.press_with(CTRL, Key::T);
    window.press_with(CTRL, Key::W);
    let places =
        |window: &mut Window| ["Name", "Size", "Modified"].map(|title| window.places_of(title));
    let old = places(&mut window);
    let line = |place: egui::Rect| place.left_center() - egui::vec2(7.0, 0.0);
    let start = line(old[1][0]);
    window.drag_at(start, start - egui::vec2(30.0, 0.0));
    let new = places(&mut window);
    let by = |index: usize, side: usize| new[index][side].width() - old[index][side].width();
    assert_eq!([by(0, 0), by(1, 0), by(2, 0)], [-30.0, 30.0, 0.0]);
    assert_eq!([by(0, 1), by(1, 1), by(2, 1)], [0.0; 3], "the other pane");
    assert_eq!(window.names(0), ["a.txt", "b.txt"], "nothing was sorted");

    // All tabs of the pane have the same widths.
    window.press_with(CTRL, Key::T);
    assert_eq!(places(&mut window), new);
    window = window.restart_as_it_was();
    assert_eq!(places(&mut window), old, "nothing is kept");
    // Nothing gets lost however far a line is dragged.
    let start = line(new[2][0]);
    window.drag_at(start, start - egui::vec2(2000.0, 0.0));
    let far = places(&mut window);
    assert!(far[0][0].width() > 40.0, "{far:?}");
    assert!(far[1][0].left() > far[0][0].right(), "{far:?}");

    for column in [1, 2] {
        let place = places(&mut window)[column][0];
        window.double_click_at(line(place));
    }
    assert_eq!(places(&mut window), old);
}

/// Pictures of several shapes, and files without one.
fn photos(window: &Window) {
    let save = |name: &str, width, height, color: [u8; 3]| {
        let shade = |x: u32, y: u32| {
            let light = 1.0 - 0.6 * (x + y) as f32 / (width + height) as f32;
            image::Rgb(color.map(|part| (f32::from(part) * light) as u8))
        };
        let picture = image::RgbImage::from_fn(width, height, shade);
        picture.save(window.path("left").join(name)).unwrap();
    };
    save("wide.png", 900, 300, [240, 120, 60]);
    save("tall.jpg", 400, 800, [60, 160, 240]);
    save("tiny.bmp", 24, 24, [240, 220, 60]);
    save(
        "one of many photos from the holiday with a very long name.jpg",
        640,
        480,
        [80, 200, 120],
    );
}

#[test]
fn thumbnails_are_shown() {
    let mut window = Window::new(&[
        ("folder/x", ""),
        (".hidden", ""),
        ("broken.png", "broken"),
        ("notes.txt", "text"),
    ]);
    photos(&window);
    let drawing = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 40 30'>\
                   <path d='M4 26L20 4l16 22z' stroke='#111' stroke-width='3' fill='none'/></svg>";
    std::fs::write(window.path("left/drawing.svg"), drawing).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("wide.png", window.path("left/link.png")).unwrap();
    window.press_with(CTRL, Key::R);
    window.press_with(CTRL, Key::H);
    window.press_with(CTRL_SHIFT, Key::F1);
    window.select("tall.jpg");
    window.press(Key::Insert);
    window.picture("thumbnails");
    let kept = window.path("config/cache/thumbnails");
    // The others are so small that they are read again next time. And nothing is made of files
    // that are out of sight.
    window.select("wide.png");
    let count = || std::fs::read_dir(&kept).unwrap().count();
    let before = count();
    assert!(before >= 1, "{before}");

    // All directions
    window.press(Key::Home);
    window.press(Key::ArrowRight);
    assert_eq!(window.cursor(), "folder");
    let above = window.place_of("folder");
    window.press(Key::ArrowDown);
    let cursor = window.cursor();
    let below = window.place_of(&cursor);
    assert!(below.left() == above.left() && below.top() == above.bottom());

    // Other sizes, with the wheel, the menu and the settings
    let height = |window: &mut Window| window.place_of("folder").height();
    let medium = height(&mut window);
    window.scroll_with(CTRL, "folder", -60.0);
    assert!(height(&mut window) > medium);
    assert_eq!(window.app().settings.thumbnail_size, ThumbnailSize::Large);
    window.click_first("Show as");
    window.picture("thumbnail-menu");
    window.click("Small");
    assert_eq!(window.app().settings.thumbnail_size, ThumbnailSize::Small);
    assert!(height(&mut window) < medium);
    window.click_first("Show as");
    window.click("Extra large");
    window.select("wide.png");
    window.picture("thumbnails-huge");
    assert!(count() > before, "larger ones are made as well");
}

#[test]
fn only_visible_files_are_read() {
    let settings = Settings {
        server_thumbnails: true,
        ..Settings::default()
    };
    for is_wanted in [true, false] {
        let settings = if is_wanted {
            settings.clone()
        } else {
            Settings::default()
        };
        let mut window = Window::with_settings(&[], settings);
        let (opened, closed) = (Arc::<AtomicUsize>::default(), Arc::default());
        let crowd = Crowd {
            count: 5_000,
            extension: "jpg",
            size: 20_000_000,
            opened: opened.clone(),
            closed: Arc::clone(&closed),
        };
        go(&mut window, crowd);
        window.app().panes[0].tab_mut().set_view(View::Thumbnails);
        // Down to the end and up again
        for key in [Key::PageDown, Key::PageUp] {
            for _ in 0..300 {
                window.queue(key);
                window.step();
            }
        }
        let count = opened.load(Ordering::Relaxed);
        if is_wanted {
            assert!(!window.app().is_idle(), "the files have no end");
            assert!((1..2_000).contains(&count), "{count} of 5000 files");
        } else {
            assert_eq!(count, 0, "servers are left alone");
        }
        // Another folder ends the work, or this would take forever.
        window.press_with(ALT, Key::Home);
        assert!(window.app().panes[0].tab().location.fs.label().is_empty());
        window.settle();
        let opened = opened.load(Ordering::Relaxed);
        assert_eq!(opened, closed.load(Ordering::Relaxed));
    }
}

#[test]
fn quick_view_reads_only_where_the_cursor_stays() {
    let mut window = Window::new(&[]);
    let (opened, closed) = (Arc::<AtomicUsize>::default(), Arc::<AtomicUsize>::default());
    for extension in ["dat", "jpg"] {
        let crowd = Crowd {
            count: 200,
            extension,
            size: 20_000_000,
            opened: opened.clone(),
            closed: closed.clone(),
        };
        go(&mut window, crowd);
        window.press(Key::Home);
        opened.store(0, Ordering::Relaxed);
        closed.store(0, Ordering::Relaxed);
        window.app().run(Command::QuickView);
        for _ in 0..100 {
            window.queue(Key::ArrowDown);
            window.step();
        }
        // More than none if the computer is busy with something else.
        let count = opened.load(Ordering::Relaxed);
        assert!(count < 20, "{count} files were read on the way");
        window.wait("reading", |_| opened.load(Ordering::Relaxed) > count);
        assert!(window.has(&format!("file 100.{extension}")));

        // The pictures have no end, but nobody waits for them later.
        window.press_with(CTRL_SHIFT, Key::Q);
        let start = Instant::now();
        while opened.load(Ordering::Relaxed) != closed.load(Ordering::Relaxed) {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn names_are_changed_in_every_view() {
    let mut window = Window::new(&[("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")]);
    for (view, name) in [(CTRL, "brief"), (CTRL_SHIFT, "thumbnails")] {
        window.press_with(view, Key::F1);
        window.select("b.txt");
        window.press(Key::F2);
        window.type_text(name);
        window.press(Key::ArrowDown);
        window.type_text("b");
        window.press(Key::Enter);
        assert_eq!(window.cursor(), "b.txt");
        assert!(window.path(&format!("left/{name}.txt")).exists());
    }
}

#[test]
fn files_of_all_subfolders_are_listed() {
    let mut window = Window::new(&[
        ("a.txt", "1"),
        ("one/b.txt", "22"),
        ("one/deep/c.txt", "333"),
        ("two/.git/d.txt", "4444"),
        ("empty/", ""),
    ]);
    window.select("one");
    window.press_with(CTRL_SHIFT, Key::B);
    assert_eq!(window.names(0), ["a.txt", "b.txt", "c.txt"]);
    assert!(
        window.has("left"),
        "the tab still has the name of the folder"
    );
    window.picture("flat");
    window.press_with(CTRL, Key::H);
    assert_eq!(window.names(0), ["a.txt", "b.txt", "c.txt", "d.txt"]);
    window.press_with(CTRL, Key::H);

    // The list is read again after files were changed from here.
    window.press_with(CTRL, Key::A);
    window.press(Key::F6);
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["a.txt", "b.txt", "c.txt"]);
    assert!(window.names(0).is_empty());
    assert!(window.has("Left pane"), "nothing covers the list");
    fs::write(window.path("left/one/deep/e.txt"), "").unwrap();
    window.press_with(CTRL, Key::R);
    assert_eq!(window.names(0), ["e.txt"]);

    // The command turns it off too, and the cursor stays near the file.
    window.select("one/deep/e.txt");
    window.press_with(CTRL_SHIFT, Key::B);
    assert_eq!(window.names(0), ["empty", "one", "two"]);
    assert_eq!(window.cursor(), "one");
    window.press_with(ALT, Key::ArrowLeft);
    assert_eq!(window.names(0), ["e.txt"]);
    assert_eq!(window.cursor(), "e.txt");
}
