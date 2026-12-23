//! The list of files: long ones, and everything the mouse can do in it.

mod common;

use common::{CTRL, SHIFT, Window};
use egui::Key;
use ferro_app::settings::View;
use ferro_core::Location;
use ferro_vfs::{Caps, Entry, ErrorKind, Kind, ReadStream, Result, VPath, Vfs, WriteOptions};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// A folder with many files, which exist only here.
struct Crowd(usize);

impl Vfs for Crowd {
    fn label(&self) -> String {
        "crowd".into()
    }
    fn caps(&self) -> Caps {
        Caps::default()
    }
    fn list(&self, _: &VPath) -> Result<Vec<Entry>> {
        let file = |index| Entry {
            size: index as u64,
            modified: Some(1_700_000_000_000),
            ..Entry::new(format!("file {index}.txt"), Kind::File)
        };
        Ok((1..=self.0).map(file).collect())
    }
    fn stat(&self, _: &VPath) -> Result<Entry> {
        Err(ErrorKind::Unsupported.into())
    }
    fn open_read(&self, _: &VPath, _: u64) -> Result<ReadStream> {
        Err(ErrorKind::Unsupported.into())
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

const VIEWS: [View; 2] = [View::Details, View::Brief];

/// Shows that many files in the left pane.
fn crowd(count: usize) -> Window {
    let mut window = Window::new(&[]);
    let place = Location::new(Arc::new(Crowd(count)), VPath::root());
    let context = egui::Context::default();
    window.app().panes[0].tab_mut().go(place, None, &context);
    window.settle();
    assert_eq!(window.names(0).len(), count);
    window
}

/// How long it usually takes to draw the window while the list scrolls.
fn frame(window: &mut Window) -> Duration {
    let mut times: Vec<_> = (0..40)
        .map(|_| {
            window.queue(Key::PageDown);
            let start = Instant::now();
            window.step();
            start.elapsed()
        })
        .collect();
    times.sort();
    times[times.len() / 2]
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
        let limit = 2 * frame(&mut short) + Duration::from_millis(5);
        let time = frame(&mut long);
        long.press_with(CTRL, Key::A);
        let marked = frame(&mut long);
        println!("{view:?}: {time:?}, everything marked {marked:?}, limit {limit:?}");
        assert!(time < limit, "{time:?} instead of {limit:?}");
        assert!(
            marked < limit,
            "{marked:?} instead of {limit:?}, all marked"
        );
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
    assert_eq!(saved[0].views, [View::Brief, View::Details]);
    assert_eq!(saved[1].views, [View::Brief]);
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
    // There is nothing at the sides.
    window.press(Key::ArrowLeft);
    window.press(Key::ArrowRight);
    assert_eq!(window.cursor(), "file 500.txt");
    window.press(Key::Home);
    assert!(window.has("file 1.txt"));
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
    assert_eq!(chosen(&mut window), ["file 5.txt", "file 7.txt"]);
    window.click_with(CTRL, "file 5.txt");
    assert_eq!(chosen(&mut window), ["file 7.txt"]);
    window.click_with(SHIFT, "file 9.txt");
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
    window.right_click_last("file 2.txt");
    window.press(Key::Escape);
    assert_eq!(chosen(&mut window), ["file 2.txt"]);
}
