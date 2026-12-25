//! Files that are only in the cloud, in a folder that the program of the service keeps.

mod common;

use common::Window;
use egui::Key;
use ferro_app::{keys::Command, settings::View};
use ferro_core::Location;
use ferro_vfs::{
    Caps, Entry, Kind, LocalFs, ReadStream, Result, VPath, Vfs, WriteOptions, WriteStream,
};
use std::{
    collections::BTreeSet,
    io::Cursor,
    path::PathBuf,
    sync::{Arc, Mutex},
};

/// Files on this computer that count as only online until somebody reads them.
struct Cloud {
    /// The names of those that are here.
    here: Mutex<BTreeSet<String>>,
}

impl Cloud {
    fn here(&self) -> Vec<String> {
        self.here.lock().unwrap().iter().cloned().collect()
    }

    fn mark(&self, entry: Entry) -> Entry {
        let is_here = self.here.lock().unwrap().contains(&entry.name);
        Entry {
            online_only: entry.kind == Kind::File && !is_here,
            ..entry
        }
    }
}

impl Vfs for Cloud {
    fn label(&self) -> String {
        LocalFs.label()
    }
    fn caps(&self) -> Caps {
        LocalFs.caps()
    }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        let entries = LocalFs.list(dir)?.into_iter();
        Ok(entries.map(|entry| self.mark(entry)).collect())
    }
    fn stat(&self, path: &VPath) -> Result<Entry> {
        Ok(self.mark(LocalFs.stat(path)?))
    }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let name = path.name().unwrap().to_owned();
        self.here.lock().unwrap().insert(name);
        LocalFs.open_read(path, offset)
    }
    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        LocalFs.open_write(path, options)
    }
    fn create_dir(&self, path: &VPath) -> Result<()> {
        LocalFs.create_dir(path)
    }
    fn remove_file(&self, path: &VPath) -> Result<()> {
        LocalFs.remove_file(path)
    }
    fn remove_dir(&self, path: &VPath) -> Result<()> {
        LocalFs.remove_dir(path)
    }
    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        LocalFs.rename(from, to, overwrite)
    }
    fn native_path(&self, path: &VPath) -> Option<PathBuf> {
        LocalFs.native_path(path)
    }
}

/// Shows the files in the left pane. Only one of them is here.
fn window(files: &[(&str, &str)], here: &str) -> (Window, Arc<Cloud>) {
    let mut window = Window::new(files);
    let cloud = Arc::new(Cloud {
        here: Mutex::new([here.to_owned()].into()),
    });
    let place = Location::new(cloud.clone(), LocalFs::from_native(&window.path("left")));
    let context = egui::Context::default();
    window.app().panes[0].tab_mut().go(place, None, &context);
    window.settle();
    (window, cloud)
}

fn png(color: [u8; 3]) -> Vec<u8> {
    let mut data = Cursor::new(Vec::new());
    let picture = image::RgbImage::from_pixel(96, 72, image::Rgb(color));
    picture
        .write_to(&mut data, image::ImageFormat::Png)
        .unwrap();
    data.into_inner()
}

const HINT: &str = "Only in the cloud. Opening it downloads";

#[test]
fn files_in_the_cloud_are_marked_and_left_alone() {
    let (mut window, cloud) = window(&[("a.png", ""), ("b.png", ""), ("c.txt", "text")], "a.png");
    std::fs::write(window.path("left/a.png"), png([200, 60, 60])).unwrap();
    std::fs::write(window.path("left/b.png"), png([60, 60, 200])).unwrap();
    window.press_with(common::CTRL, Key::R);
    for (view, name) in [
        (View::Details, "details"),
        (View::Brief, "brief"),
        (View::Thumbnails, "thumbnails"),
    ] {
        window.app().panes[0].tab_mut().set_view(view);
        window.settle();
        for (file, is_marked) in [("a.png", false), ("b.png", true), ("c.txt", true)] {
            let place = window.place_of(file);
            window.hover(place.center());
            // Tooltips take a moment.
            for _ in 0..60 {
                window.step();
            }
            let is_told = window.text().contains(HINT);
            assert_eq!(is_told, is_marked, "{file}, {name}: {}", window.text());
        }
        window.picture(&format!("online-{name}"));
    }
    // Not even the thumbnails have fetched anything.
    assert_eq!(cloud.here(), ["a.png"]);
}

#[test]
fn quick_view_fetches_files_only_if_the_user_wants_it() {
    let files = [("a.txt", "first"), ("b.txt", "second"), ("c.txt", "third")];
    let (mut window, cloud) = window(&files, "a.txt");
    window.app().run(Command::QuickView);
    window.select("a.txt");
    window.settle();
    assert!(window.has("first"), "{}", window.text());
    window.select("b.txt");
    window.settle();
    assert!(window.has("Only in the cloud"), "{}", window.text());
    window.picture("online-quick-view");
    assert_eq!(cloud.here(), ["a.txt"]);

    window.click("Download 6 B and show it");
    window.settle();
    assert!(window.has("second"), "{}", window.text());
    // This was only about one file.
    window.select("c.txt");
    window.settle();
    assert!(window.has("Only in the cloud"), "{}", window.text());
    assert_eq!(cloud.here(), ["a.txt", "b.txt"]);
}

/// Three files with the same text, of which only the first one is here.
fn same_files() -> (Window, Arc<Cloud>) {
    let files = [
        ("a.txt", "a word"),
        ("b.txt", "a word"),
        ("c.txt", "a word"),
    ];
    window(&files, "a.txt")
}

const QUESTION: &str =
    "Files that have to be read, but are only in the cloud: 2. This downloads up to 12 B.";

#[test]
fn a_search_says_how_much_it_would_download() {
    let (mut window, cloud) = same_files();
    window.press_with(common::ALT, Key::F7);
    window.click_field("Text in the file");
    window.type_text("word");
    window.harness_answer("Search");
    window.wait("the question", |w| w.has(QUESTION));
    // What is here is found meanwhile.
    assert!(window.text().contains("1 found"), "{}", window.text());
    window.picture("online-search");
    window.click("Leave them out");
    window.settle();
    assert!(!window.has(QUESTION), "{}", window.text());
    assert!(window.has("Only in the cloud, left out: 2"));
    assert_eq!(cloud.here(), ["a.txt"]);

    window.harness_answer("Search");
    window.wait("the question", |w| w.has(QUESTION));
    window.click("Download them");
    window.settle();
    assert!(window.text().contains("3 found"), "{}", window.text());
    assert_eq!(cloud.here().len(), 3);
}

#[test]
fn looking_for_duplicates_says_how_much_it_would_download() {
    let (mut window, cloud) = same_files();
    window.choose("Tools", "Find duplicates");
    window.harness_press(Key::Enter);
    window.wait("the question", |w| w.has(QUESTION));
    window.picture("online-duplicates");
    window.click("Leave them out");
    window.settle();
    assert!(
        window.has("Only in the cloud, left out: 2"),
        "{}",
        window.text()
    );
    assert_eq!(cloud.here(), ["a.txt"]);
}

#[test]
fn checksums_say_how_much_they_would_download() {
    let (mut window, cloud) = same_files();
    window.press_with(common::CTRL, Key::A);
    window.choose("Tools", "Checksums…");
    window.harness_answer("Calculate");
    window.wait("the question", |w| w.has(QUESTION));
    assert!(window.has("Some files are only in the cloud"));
    window.picture("online-checksums");
    window.click("Leave them out");
    window.settle();
    assert_eq!(window.read("left/left.sha256").lines().count(), 1);
    assert_eq!(cloud.here(), ["a.txt"]);

    // Files that were not read do not count as intact.
    std::fs::write(
        window.path("left/b.md5"),
        "0cc175b9c0f1b6a831c399e269772661  b.txt\n",
    )
    .unwrap();
    window.press(Key::Escape);
    window.press_with(common::CTRL, Key::R);
    window.press_with(common::CTRL, Key::D);
    window.select("b.md5");
    window.app().run(Command::Verify);
    window.wait("the question", |w| w.has("Leave them out"));
    window.click("Leave them out");
    window.settle();
    let reason = "b.txt: This file was not read, because it is only in the cloud";
    assert!(window.text().contains(reason), "{}", window.text());
}

#[test]
fn synchronising_says_how_much_it_would_download() {
    let files = [
        ("a.txt", "a word"),
        ("b.txt", "a word"),
        ("c.txt", "a word"),
        ("d.txt", "alone"),
    ];
    let (mut window, cloud) = window(&files, "a.txt");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(window.path("right").join(name), "a word").unwrap();
    }
    window.press_with(common::CTRL_SHIFT, Key::S);
    window.click("Compare contents");
    window.harness_answer("Compare again");
    window.wait("the question", |w| w.has(QUESTION));
    window.picture("online-sync");
    window.click("Leave them out");
    window.settle();
    assert!(!window.has(QUESTION), "{}", window.text());
    assert!(window.has("b.txt: Only in the cloud"), "{}", window.text());
    assert!(window.text().contains("2 left out"), "{}", window.text());
    window.picture("online-sync-left-out");
    assert_eq!(cloud.here(), ["a.txt"]);

    // Copying a file fetches it as well.
    window.click("Synchronise…");
    let text = "Of these, only in the cloud and downloaded first: 1 (up to 5 B)";
    assert!(window.has(text), "{}", window.text());
    window.picture("online-sync-now");
    window.answer("Synchronise");
    window.settle();
    assert_eq!(window.read("right/d.txt"), "alone");
    assert_eq!(cloud.here(), ["a.txt", "d.txt"]);
}
