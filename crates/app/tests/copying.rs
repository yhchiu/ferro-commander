//! Archives that have to be copied to this computer before they can be opened.

mod common;

use common::{ALT, CTRL, SHIFT, Window, noise, tar, tar_zst, zip, zip_with};
use egui::Key;
use ferro_app::{
    i18n::Language,
    settings::{Settings, Theme},
};
use ferro_core::Location;
use ferro_vfs::{
    Caps, Entry, ErrorKind, LocalFs, ReadStream, Result, VPath, Vfs, WriteOptions, WriteStream,
};
use std::{
    fs,
    io::{self, Read},
    path::Path,
    process::Command,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use zip::{AesMode, CompressionMethod, write::SimpleFileOptions};

const TITLE: &str = "Copy the archive to this computer?";
const COPY: &str = "Copy and open";

/// All windows of this program have the same place for temporary files, so there is one
/// test at a time.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An archive with a text and enough else to be so many megabytes large.
fn archive(text: &str, megabytes: usize) -> Vec<u8> {
    let noise = noise((megabytes << 20) - 512);
    zip(&[("a.txt", text.as_bytes()), ("noise", &noise)])
}

/// Archives from 2 MB on count as large.
fn settings() -> Settings {
    Settings {
        large_copy: 2,
        ..Settings::default()
    }
}

/// Shows an archive with these files, and nothing else.
fn window(settings: Settings, files: &[(&str, &[u8])]) -> Window {
    let mut window = Window::with_settings(&[], settings);
    fs::write(window.path("left/outer.zip"), zip(files)).unwrap();
    window.press_with(CTRL, Key::R);
    window.select("outer.zip");
    window.press(Key::Enter);
    window
}

fn enter(window: &mut Window, name: &str) {
    window.select(name);
    window.press(Key::Enter);
}

fn used() -> u64 {
    common::temporary().state().unwrap().used
}

const CONTENTS: [&str; 2] = ["a.txt", "noise"];

#[test]
fn only_large_archives_are_asked_about() {
    let _alone = alone();
    let files = [
        ("large.zip", &*archive("first", 3)),
        ("small.zip", &*archive("second", 1)),
    ];
    let mut window = window(settings(), &files);
    enter(&mut window, "small.zip");
    assert_eq!(window.names(0), CONTENTS, "{}", window.text());
    window.press(Key::Backspace);
    let before = used();

    enter(&mut window, "large.zip");
    assert!(window.has(TITLE), "{}", window.text());
    let text = window.text();
    assert!(
        text.contains("To open “large.zip”, 3.00 MB have to be copied"),
        "{text}"
    );
    let folder = common::temporary().state().unwrap().folder;
    let place = format!("The copy goes to {}, where", folder.display());
    assert!(text.contains(&place), "{text}");
    window.click("Cancel");
    assert_eq!(window.names(0), ["large.zip", "small.zip"]);
    assert!(!window.has(TITLE) && used() == before);

    enter(&mut window, "large.zip");
    window.click(COPY);
    assert_eq!(window.names(0), CONTENTS, "{}", window.text());
    let with_copy = used();
    assert!(with_copy >= before + (3 << 20), "{with_copy}");
    // There is one copy for everything that happens in there.
    window.select("a.txt");
    window.press(Key::F3);
    assert!(window.has("first"), "{}", window.text());
    window.press(Key::Escape);
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.names(1), CONTENTS, "{}", window.text());
    window.press(Key::Backspace);
    enter(&mut window, "large.zip");
    assert!(!window.has(TITLE));
    assert_eq!(used(), with_copy);
    drop(window);
    assert_eq!(used(), 0);
}

#[test]
fn whoever_had_enough_of_the_questions_can_end_them() {
    let _alone = alone();
    let files = [
        ("a.zip", &*archive("first", 3)),
        ("b.zip", &*archive("second", 4)),
    ];
    let mut asking = window(settings(), &files);
    enter(&mut asking, "a.zip");
    asking.click_check_box("Do not ask again until the program ends");
    asking.click(COPY);
    asking.press(Key::Backspace);
    enter(&mut asking, "b.zip");
    assert_eq!(asking.names(0), CONTENTS, "{}", asking.text());
    drop(asking);

    let never = Settings {
        ask_before_copying: false,
        ..settings()
    };
    let mut window = window(never, &files);
    enter(&mut window, "b.zip");
    assert_eq!(window.names(0), CONTENTS, "{}", window.text());
}

#[test]
fn a_question_that_nobody_can_say_yes_to_is_not_asked() {
    let _alone = alone();
    let little = Settings {
        limit_temporary: true,
        temporary_limit: 2,
        ..settings()
    };
    let mut window = window(little, &[("large.zip", &archive("first", 3))]);
    enter(&mut window, "large.zip");
    assert!(!window.has(TITLE));
    let text = window.text();
    assert!(
        text.contains("There is not enough room for temporary files"),
        "{text}"
    );
    assert_eq!((used(), window.names(0)), (0, vec!["large.zip".to_owned()]));
    window.picture("copying-no-room");
    window.click("Settings for temporary files");
    assert!(window.has("Never more than"), "{}", window.text());
    assert!(!window.text().contains("There is not enough room"));
}

#[test]
fn all_parts_of_an_archive_are_one_question() {
    let _alone = alone();
    let archive = archive("first", 6);
    let parts: Vec<_> = archive.chunks(5 << 19).collect();
    let names = ["a.zip.001", "a.zip.002", "a.zip.003"];
    let mut files: Vec<_> = names.into_iter().zip(parts).collect();
    files.push(("a.zip.txt", b"something else"));
    let mut window = window(settings(), &files);
    enter(&mut window, "a.zip.001");
    let text = window.text();
    assert!(
        text.contains("To open “a.zip.001”, 6.00 MB have to be copied"),
        "{text}"
    );
    window.click(COPY);
    assert_eq!(window.names(0), CONTENTS, "{}", window.text());
    window.select("a.txt");
    window.press(Key::F3);
    assert!(window.has("first"), "{}", window.text());
    assert!(used() >= 6 << 20);
}

#[test]
fn tabs_of_the_last_time_copy_nothing_by_themselves() {
    let _alone = alone();
    let files = [
        ("large.zip", &*archive("first", 3)),
        ("small.zip", &*archive("second", 1)),
    ];
    let mut before = window(settings(), &files);
    enter(&mut before, "large.zip");
    before.click(COPY);
    let mut window = before.restart_as_it_was();
    assert!(!window.has(TITLE));
    let text = window.text();
    assert!(
        text.contains("has to be copied to this computer before it can be opened: 3.00 MB"),
        "{text}"
    );
    window.picture("copying-last-time");
    window.press_with(CTRL, Key::Tab);
    assert_eq!(used(), 0);
    window.click("Open");
    assert!(window.has(TITLE), "{}", window.text());
    window.click(COPY);
    assert_eq!(window.names(0), CONTENTS, "{}", window.text());
}

#[test]
fn searches_ask_about_all_archives_at_once() {
    let _alone = alone();
    let nested = zip(&[
        ("deep.zip", &archive("the word", 4)),
        ("b.txt", b"the word"),
    ]);
    let files = [
        ("large.zip", &*nested),
        ("small.zip", &*archive("the word", 1)),
        ("third.zip", &*archive("the word", 3)),
    ];
    let mut window = window(settings(), &files);
    let search = |window: &mut Window| {
        window.press_with(ALT, Key::F7);
        window.click_field("Text in the file");
        window.press_with(CTRL, Key::A);
        window.type_text("the word");
        if !window.is_checked("Archives too") {
            window.click("Archives too");
        }
        window.harness_answer("Search");
        window.wait("the question", |window| {
            window
                .text()
                .contains("have to be copied to this computer to look into them: 2")
        });
    };
    search(&mut window);
    let text = window.text();
    assert!(text.contains("Together they have 7.00 MB"), "{text}");
    assert!(text.contains("1 found in"), "{text}");
    window.picture("copying-search");
    window.harness_answer("Leave them out");
    window.settle();
    assert!(
        window.has("Archives that were not copied, left out: 2"),
        "{}",
        window.text()
    );
    assert!(!window.has(TITLE));

    search(&mut window);
    window.harness_answer("Continue");
    window.settle();
    // Nobody asks once more because of the one in the other.
    assert!(window.text().contains("4 found in"), "{}", window.text());
    assert!(!window.has("could not be read"));

    // The archives are closed again, so the user is asked when they want to see a file, but
    // not because one comes next.
    window.press(Key::ArrowDown);
    window.press(Key::End);
    let mut asked = Vec::new();
    for step in [Key::F3, Key::ArrowLeft, Key::ArrowLeft, Key::ArrowLeft] {
        window.press(step);
        assert!(used() < 2 << 20, "only the small one is copied");
        let text = window.text();
        if window.has(TITLE) {
            let name = text.split_once("To open “").unwrap().1;
            asked.push(name.split_once('”').unwrap().0.to_owned());
            window.click("Cancel");
            assert!(!window.has(TITLE), "{}", window.text());
        } else {
            assert!(window.has("the word"), "{text}");
        }
    }
    asked.sort();
    assert_eq!(asked, ["large.zip", "large.zip", "third.zip"]);
    window.press(Key::Escape);
    window.answer("Show in pane");
    assert!(!window.has(TITLE), "{}", window.text());
}

/// Looks for a text in archives, too.
fn search(window: &mut Window, text: &str) {
    window.press_with(ALT, Key::F7);
    window.click_field("Text in the file");
    window.type_text(text);
    window.click("Archives too");
    window.harness_answer("Search");
}

#[test]
fn a_search_reads_each_archive_once() {
    let _alone = alone();
    let files = [
        ("b.zip", &*archive("the word", 4)),
        (
            "c.tar",
            &*tar(&[("c.txt", b"the word"), ("noise", &noise(3 << 20))]),
        ),
        ("d.txt", b"the word"),
    ];
    for (name, data) in [("a.zip", zip(&files)), ("a.tar.zst", tar_zst(&files))] {
        let server = Slow::new(false);
        let settings = Settings {
            ask_before_copying: false,
            ..settings()
        };
        let mut window = server.window(settings, name, &data);
        server.read.store(0, Relaxed);
        search(&mut window, "the word");
        window.settle();
        assert!(window.text().contains("3 found in"), "{}", window.text());
        let read = server.read.load(Relaxed);
        // To see what they are takes a little more.
        let most = data.len() as u64 + (3 << 20);
        assert!(read <= most, "{name}: {read} of {}", data.len());
        assert_eq!(used(), 0, "{name}");
    }
}

#[test]
fn many_small_archives_are_large_together() {
    let _alone = alone();
    let small = archive("the word", 2);
    let files = [("1.zip", &*small), ("2.zip", &*small), ("3.zip", &*small)];
    let settings = Settings {
        large_copy: 5,
        ..settings()
    };
    let server = Slow::new(false);
    let mut window = server.window(settings, "a.zip", &zip(&files));
    let ask = |window: &mut Window| {
        window.wait("the question", |window| {
            window
                .text()
                .contains("have to be copied to this computer to look into them: 1")
        });
        assert!(window.text().contains("2 found in"), "{}", window.text());
        assert_eq!(used(), 0, "the others are not needed anymore");
    };
    search(&mut window, "the word");
    ask(&mut window);
    window.harness_answer("Leave them out");
    window.settle();
    assert!(window.text().contains("2 found in"), "{}", window.text());
    window.harness_answer("Search");
    ask(&mut window);

    // It stops in the middle of an archive.
    server.left.store(1 << 20, Relaxed);
    window.harness_answer("Continue");
    window.wait("the copy", |_| used() > 0);
    window.harness_answer("Stop");
    let mut more = 0;
    window.wait("the end", |_| {
        more += server.left.fetch_add(64 << 10, Relaxed);
        used() == 0
    });
    assert!(more < 1 << 20, "{more}");
    std::thread::sleep(Duration::from_millis(100));
    let left = server.left.load(Relaxed);
    std::thread::sleep(Duration::from_millis(100));
    assert!(left > 0 && left == server.left.load(Relaxed));
}

/// A server whose files arrive only as far as somebody lets them. The files are packed,
/// as if they were in an archive.
struct Slow {
    /// How many bytes may still be read.
    left: AtomicU64,
    /// How many bytes were read.
    read: AtomicU64,
    is_packed: bool,
    was_read: AtomicBool,
}

impl Slow {
    fn new(is_packed: bool) -> Arc<Self> {
        Arc::new(Self {
            left: AtomicU64::new(u64::MAX),
            read: AtomicU64::default(),
            is_packed,
            was_read: AtomicBool::default(),
        })
    }

    /// Shows the files in the left pane.
    fn window(self: &Arc<Self>, settings: Settings, name: &str, data: &[u8]) -> Window {
        let mut window = Window::with_settings(&[], settings);
        fs::write(window.path("left").join(name), data).unwrap();
        let folder = LocalFs::from_native(&window.path("left"));
        let place = Location::new(self.clone(), folder);
        let context = egui::Context::default();
        window.app().panes[0].tab_mut().go(place, None, &context);
        window.settle();
        window.select(name);
        window
    }
}

struct Trickle(ReadStream, *const Slow);

// SAFETY: the server lives until the end of the test.
unsafe impl Send for Trickle {}

impl Read for Trickle {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        // SAFETY: as above.
        let server = unsafe { &*self.1 };
        server.was_read.store(true, Relaxed);
        let left = server.left.load(Relaxed);
        if left == 0 {
            std::thread::sleep(Duration::from_millis(5));
            return Err(io::ErrorKind::Interrupted.into());
        }
        let most = data.len().min(left as usize);
        let count = self.0.read(&mut data[..most])?;
        server.left.fetch_sub(count as u64, Relaxed);
        server.read.fetch_add(count as u64, Relaxed);
        Ok(count)
    }
}

impl Vfs for Slow {
    fn label(&self) -> String {
        "slow.example".into()
    }
    fn caps(&self) -> Caps {
        Caps::default()
    }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        LocalFs.list(dir)
    }
    fn stat(&self, path: &VPath) -> Result<Entry> {
        LocalFs.stat(path)
    }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        Ok(Box::new(Trickle(LocalFs.open_read(path, offset)?, self)))
    }
    fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        Err(ErrorKind::ReadOnly.into())
    }
    fn create_dir(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::ReadOnly.into())
    }
    fn remove_file(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::ReadOnly.into())
    }
    fn remove_dir(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::ReadOnly.into())
    }
    fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
        Err(ErrorKind::ReadOnly.into())
    }
    fn origin(&self) -> Option<(Arc<dyn Vfs>, VPath)> {
        let server: Arc<dyn Vfs> = Arc::new(LocalFs);
        self.is_packed.then(|| (server, VPath::root()))
    }
}

/// Copies the first 5 MB of an archive, and looks at the progress.
fn copy_half(window: &mut Window, server: &Slow, [title, copy, sizes]: [&str; 3]) {
    window.queue(Key::Enter);
    window.wait("the question", |window| window.has(title));
    window.picture(&format!("copying-question-{copy}"));
    server.left.store(5 << 20, Relaxed);
    window.harness_answer(copy);
    window.wait("the progress", |window| {
        window.drawn().iter().any(|(text, _)| text.contains(sizes))
    });
    assert!(used() > 0);
}

#[test]
fn the_pane_shows_how_far_the_copy_is() {
    let _alone = alone();
    for (theme, language, [title, copy, sizes, stop]) in [
        (
            Theme::Light,
            Language::English,
            [TITLE, COPY, "5.00 MB of 8.00 MB copied", "Stop"],
        ),
        (
            Theme::Dark,
            Language::TraditionalChinese,
            [
                "要把壓縮檔複製到這台電腦嗎？",
                "複製並開啟",
                "已複製 5.00 MB，共 8.00 MB",
                "停止",
            ],
        ),
    ] {
        let server = Slow::new(true);
        let settings = Settings {
            theme,
            language,
            ..settings()
        };
        let mut window = server.window(settings, "large.zip", &archive("first", 8));
        copy_half(&mut window, &server, [title, copy, sizes]);
        window.picture(&format!("copying-{theme:?}"));
        window.click_last(stop);
        window.wait("the end", |_| used() == 0);
        assert_eq!(window.names(0), ["large.zip"]);

        // Now somebody has agreed already.
        server.left.store(u64::MAX, Relaxed);
        window.press(Key::Enter);
        assert!(!window.has(title));
        assert_eq!(window.names(0), CONTENTS, "{}", window.text());
    }
}

/// Opens one archive after the other, and then shows a text in the last one.
fn look_into(window: &mut Window, archives: &[&str], text: &str) {
    for name in archives {
        enter(window, name);
        assert!(!window.has(TITLE), "{name}: {}", window.text());
    }
    assert_eq!(window.names(0), CONTENTS, "{}", window.text());
    window.select("a.txt");
    window.press(Key::F3);
    assert!(window.has(text), "{}", window.text());
    window.press(Key::Escape);
}

#[test]
fn archives_that_others_only_store_are_read_where_they_are() {
    let _alone = alone();
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let inner = archive("a text", 8);
    let one = |name, data: &[u8]| zip_with(&[(name, data)], stored);
    let levels = one("middle.tar", &tar(&[("inner.zip", &inner)]));
    let archives: [(_, _, &[&str]); 3] = [
        ("outer.zip", one("inner.zip", &inner), &["inner.zip"]),
        ("outer.tar", tar(&[("inner.zip", &inner)]), &["inner.zip"]),
        ("levels.zip", levels, &["middle.tar", "inner.zip"]),
    ];
    for (name, data, others) in archives {
        // On this computer
        let mut window = Window::with_settings(&[], settings());
        fs::write(window.path("left").join(name), &data).unwrap();
        window.press_with(CTRL, Key::R);
        enter(&mut window, name);
        look_into(&mut window, others, "a text");
        assert_eq!(used(), 0, "{name}");
        // What is in the middle of the inner one is right as well.
        window.select("noise");
        window.press(Key::F5);
        window.press(Key::Enter);
        let copy = fs::read(window.path("right/noise")).unwrap();
        assert!(copy == noise((8 << 20) - 512), "{name}");
        drop(window);

        // On a server
        let server = Slow::new(false);
        let mut window = server.window(settings(), name, &data);
        window.press(Key::Enter);
        look_into(&mut window, others, "a text");
        assert_eq!(used(), 0, "{name}");
        let read = server.read.load(Relaxed);
        assert!(read < 3 << 20, "{read} bytes of {name}");
    }
}

#[test]
fn encrypted_archives_in_others_are_copied() {
    let _alone = alone();
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let stored = stored.with_aes_encryption(AesMode::Aes256, "geheim");
    let inner = archive("a text", 3);
    let mut window = Window::with_settings(&[], settings());
    let outer = zip_with(&[("inner.zip", &inner)], stored);
    fs::write(window.path("left/outer.zip"), outer).unwrap();
    window.press_with(CTRL, Key::R);
    enter(&mut window, "outer.zip");
    window.type_text("geheim");
    window.press(Key::Enter);
    enter(&mut window, "inner.zip");
    assert!(window.has(TITLE), "{}", window.text());
    window.click(COPY);
    look_into(&mut window, &[], "a text");
    assert!(used() >= 3 << 20);
}

#[test]
fn a_damaged_archive_in_another_one_is_noticed() {
    let _alone = alone();
    let mut inner = archive("a text", 1);
    inner.truncate(700 << 10);
    for outer in [tar(&[("cut.zip", &inner)]), tar_zst(&[("cut.zip", &inner)])] {
        let mut window = Window::with_settings(&[], settings());
        // Alone, and in another one.
        fs::write(window.path("left/cut.zip"), &inner).unwrap();
        fs::write(window.path("left/outer.tar"), &outer).unwrap();
        window.press_with(CTRL, Key::R);
        let complaint = |window: &mut Window| {
            enter(window, "cut.zip");
            let text = window.text();
            let found = text.lines().find(|line| line.contains("damaged"));
            found.unwrap_or_else(|| panic!("{text}")).trim().to_owned()
        };
        let alone = complaint(&mut window);
        window.press(Key::Escape);
        enter(&mut window, "outer.tar");
        assert_eq!(complaint(&mut window), alone);
    }
}

const SLOW: &str = "Going back takes long, because temporary files may take at most 20.0 MB";

#[test]
fn the_user_knows_why_it_takes_long_to_go_back() {
    let _alone = alone();
    let little = Settings {
        limit_temporary: true,
        temporary_limit: 20,
        ..settings()
    };
    let mut window = Window::with_settings(&[], little);
    let files: [(&str, &[u8]); 3] = [
        ("a.bin", &vec![1; 40 << 20]),
        ("b.txt", b"second"),
        ("c.txt", b"third"),
    ];
    fs::write(window.path("left/a.tar.zst"), tar_zst(&files)).unwrap();
    window.press_with(CTRL, Key::R);
    enter(&mut window, "a.tar.zst");
    let count = |window: &Window| window.text().matches(SLOW).count();
    let look = |window: &mut Window, name: &str, text: &str| {
        window.select(name);
        window.press(Key::F3);
        assert!(window.has(text), "{}", window.text());
    };
    look(&mut window, "b.txt", "second");
    assert_eq!(count(&window), 0);
    window.press(Key::Escape);
    for _ in 0..2 {
        look(&mut window, "c.txt", "third");
        window.press(Key::Escape);
        look(&mut window, "b.txt", "second");
        window.press(Key::Escape);
    }
    // In the list, and then in the viewer instead.
    assert_eq!(count(&window), 1, "{}", window.text());
    window.picture("slow-list");
    look(&mut window, "b.txt", "second");
    assert_eq!(count(&window), 1, "{}", window.text());
    window.picture("slow-viewer");
    window.press(Key::Escape);
    // Only this archive is slow.
    window.press(Key::Backspace);
    assert_eq!(count(&window), 0, "{}", window.text());
    enter(&mut window, "a.tar.zst");
    assert_eq!(count(&window), 1);
    window.click("Settings for temporary files");
    window.click_check_box("Never more than");
    window.press(Key::Escape);
    assert_eq!(count(&window), 0, "{}", window.text());
    let before = used();
    for _ in 0..2 {
        look(&mut window, "b.txt", "second");
        window.press(Key::Escape);
        look(&mut window, "c.txt", "third");
        window.press(Key::Escape);
    }
    assert_eq!(count(&window), 0, "{}", window.text());
    assert!(used() >= before + (40 << 20), "there is room now");
}

/// A disc with a text and so many megabytes.
fn disc(megabytes: usize) -> Vec<u8> {
    let folder = tempfile::tempdir().unwrap();
    let files = folder.path().join("files");
    fs::create_dir(&files).unwrap();
    fs::write(files.join("a.txt"), "first").unwrap();
    fs::write(files.join("noise"), noise(megabytes << 20)).unwrap();
    let disc = folder.path().join("disc.iso");
    let made = Command::new("genisoimage")
        .args(["-quiet", "-r", "-o"])
        .args([&disc, &files])
        .status();
    assert!(made.unwrap().success());
    fs::read(disc).unwrap()
}

#[test]
#[ignore = "needs 7-Zip and genisoimage"]
fn discs_on_servers_are_copied_as_well() {
    let _alone = alone();
    let data = disc(7);
    // One is on a server, and the other one is in an archive there.
    for is_packed in [false, true] {
        let server = Slow::new(is_packed);
        let mut window = server.window(settings(), "disc.iso", &data);
        copy_half(&mut window, &server, [TITLE, COPY, "5.00 MB of 7."]);
        assert!(used() <= 9 << 20, "there is only one copy: {}", used());
        window.press(Key::Escape);
        window.wait("the end", |_| used() == 0);

        server.left.store(u64::MAX, Relaxed);
        window.press(Key::Enter);
        assert_eq!(window.names(0), CONTENTS, "{}", window.text());
        let size = data.len() as u64;
        assert!((size..size + (1 << 20)).contains(&used()), "{}", used());
        window.select("a.txt");
        server.was_read.store(false, Relaxed);
        window.press(Key::F3);
        assert!(window.has("first"), "{}", window.text());
        assert!(!server.was_read.load(Relaxed), "the copy has everything");
        window.press(Key::Escape);
        drop(window);
        assert_eq!(used(), 0);
    }
}

/// Archives close so soon after nobody needs them.
const PATIENCE: Duration = Duration::from_millis(300);

/// How many copies of archives with three megabytes there are.
fn copies() -> u64 {
    (used() >> 20) / 3
}

/// Goes on for longer than an archive stays open.
fn wait_in_vain(window: &mut Window) {
    let start = Instant::now();
    window.wait("nothing", |_| start.elapsed() > 4 * PATIENCE);
}

#[test]
fn archives_close_when_nobody_needs_them() {
    let _alone = alone();
    let contents = ["first", "second", "third"].map(|text| archive(text, 3));
    let names = ["a.zip", "b.zip", "c.zip"];
    let files: Vec<_> = names.into_iter().zip(contents.iter()).collect();
    let files: Vec<_> = files
        .into_iter()
        .map(|(name, data)| (name, &**data))
        .collect();
    let never = Settings {
        ask_before_copying: false,
        ..settings()
    };
    let mut window = window(never, &files);
    window.app().archives.patience = PATIENCE;
    for name in names {
        enter(&mut window, name);
        assert_eq!(window.names(0), CONTENTS, "{}", window.text());
        window.wait("only one copy", |_| copies() == 1);
        window.press(Key::Backspace);
    }
    window.wait("no copy", |_| used() == 0);

    // The history leads back to them.
    for text in ["third", "second", "first"] {
        window.press_with(ALT, Key::ArrowLeft);
        assert_eq!(window.names(0), CONTENTS, "{}", window.text());
        window.select("a.txt");
        window.press(Key::F3);
        assert!(window.has(text), "{}", window.text());
        window.press(Key::Escape);
        window.press_with(ALT, Key::ArrowLeft);
        assert_eq!(window.names(0), names);
    }

    // Somebody still sees it in another tab, even if that is not in front.
    window.wait("no copy", |_| used() == 0);
    enter(&mut window, "a.zip");
    window.press_with(CTRL, Key::T);
    window.press(Key::Backspace);
    window.select("b.zip");
    wait_in_vain(&mut window);
    assert_eq!(
        (copies(), window.names(0)),
        (1, names.map(String::from).to_vec())
    );
    window.press_with(CTRL, Key::Tab);
    assert_eq!(window.names(0), CONTENTS, "{}", window.text());
    window.press(Key::Backspace);
    window.wait("no copy", |_| used() == 0);

    // The archive around them is closed after them.
    window.press(Key::Backspace);
    #[cfg(target_os = "linux")]
    {
        let archive = window.path("left/outer.zip");
        window.wait("the archive to close", |_| !common::is_in_use(&archive));
    }
}

#[test]
fn what_a_viewer_or_a_job_reads_stays_open() {
    let _alone = alone();
    let server = Slow::new(true);
    let never = Settings {
        ask_before_copying: false,
        ..settings()
    };
    let mut window = server.window(never, "large.zip", &archive("first", 3));
    window.app().archives.patience = PATIENCE;
    // Found by a search, so no tab shows it.
    window.press_with(ALT, Key::F7);
    window.type_text("a.txt");
    window.click("Archives too");
    window.answer("Search");
    window.press(Key::ArrowDown);
    window.press(Key::F3);
    assert!(window.has("first"), "{}", window.text());
    wait_in_vain(&mut window);
    assert_eq!(copies(), 1);
    window.press(Key::Escape);
    window.wait("no copy", |_| used() == 0);
    window.press(Key::Escape);

    // The copy is on this computer, so a question stops the job in the middle.
    fs::write(window.path("right/noise"), "old").unwrap();
    enter(&mut window, "large.zip");
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.queue(Key::Enter);
    window.wait("the question", |window| window.has("Overwrite"));
    window.app().panes[0]
        .tab_mut()
        .back(&egui::Context::default());
    window.wait("the folder", |window| window.names(0) == ["large.zip"]);
    wait_in_vain(&mut window);
    window.harness_answer("Overwrite");
    window.settle();
    let size = fs::metadata(window.path("right/noise")).unwrap().len();
    assert_eq!(size, (3 << 20) - 512);
    window.wait("no copy", |_| used() == 0);
}

#[test]
fn archives_make_room_for_others() {
    let _alone = alone();
    let files = [
        ("a.zip", &*archive("first", 3)),
        ("b.zip", &*archive("second", 3)),
    ];
    let little = Settings {
        ask_before_copying: false,
        limit_temporary: true,
        temporary_limit: 5,
        ..settings()
    };
    let mut window = window(little, &files);
    enter(&mut window, "a.zip");
    assert_eq!(window.names(0), CONTENTS, "{}", window.text());
    window.press(Key::Backspace);
    // Many go back at once, so it stays for the moment.
    enter(&mut window, "b.zip");
    let is_full = |window: &Window| window.text().contains("There is not enough room");
    assert!(is_full(&window), "{}", window.text());
    std::thread::sleep(Duration::from_secs(10));
    enter(&mut window, "b.zip");
    assert_eq!(window.names(0), CONTENTS, "{}", window.text());
    assert_eq!(copies(), 1);
}

#[test]
#[ignore = "needs servers"]
fn archives_on_a_samba_share() {
    let _alone = alone();
    let samples = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../plugins/archive/tests/rar"
    );
    let sample = |name: &str| fs::read(Path::new(samples).join(name)).unwrap();
    // Every size is large.
    let settings = Settings {
        large_copy: 0,
        ..settings()
    };
    let name = &format!("e2e large {}", std::process::id());
    let mut window = Window::with_settings(&[(&format!("{name}/"), "")], settings);
    let folder = window.path("left").join(name);
    let parts = [1, 2, 3].map(|part| format!("rar5-parts.part{part}.rar"));
    let mut sizes = [0; 2];
    for part in &parts {
        let data = sample(part);
        sizes[0] += data.len();
        fs::write(folder.join(part), data).unwrap();
    }
    let data = disc(3);
    sizes[1] = data.len();
    fs::write(folder.join("disc.iso"), data).unwrap();
    fs::write(folder.join("plain.zip"), archive("first", 3)).unwrap();

    let server = std::env::var("FERRO_TEST_SERVER").expect("run scripts/integration-tests.sh");
    window.press(Key::Tab);
    window.press_with(CTRL, Key::L);
    window.type_text(&format!("smb://tester@{server}:4455/files"));
    window.press(Key::Enter);
    window.type_text("not-a-secret");
    window.press(Key::Enter);
    let button = format!("Disconnect tester@{server}");
    window.wait("the connection", |w| w.has(&button));
    window.press(Key::Tab);
    window.select(name);
    window.press(Key::F6);
    window.press(Key::Enter);
    window.press(Key::Tab);
    enter(&mut window, name);

    // Only as much of this one is read as somebody wants to see.
    enter(&mut window, "plain.zip");
    assert_eq!(window.names(1), CONTENTS, "{}", window.text());
    assert_eq!(used(), 0);
    window.press(Key::Backspace);
    let sample = ["hollow", "sub", "-dash", "@at", "a.txt", "empty"];
    let all = [(&*parts[1], &sample[..]), ("disc.iso", &CONTENTS)];
    for ((name, names), size) in all.into_iter().zip(sizes) {
        enter(&mut window, name);
        let text = window.text();
        let kilobytes = match size as f64 / 1024.0 {
            size if size < 10.0 => format!("{size:.2} KB"),
            size if size < 1024.0 => format!("{size:.0} KB"),
            size => format!("{:.2} MB", size / 1024.0),
        };
        let expected = format!("{kilobytes} have to be copied");
        assert!(text.contains(&expected), "{expected}, and not {text}");
        window.click(COPY);
        assert_eq!(window.names(1), names, "{}", window.text());
        let before = used();
        window.select("a.txt");
        window.press(Key::F3);
        assert!(window.has("first"), "{}", window.text());
        window.press(Key::Escape);
        assert_eq!(used(), before);
        window.press(Key::Backspace);
    }

    // Open files would be in the way.
    window.press(Key::Backspace);
    window.select(name);
    window.press_with(SHIFT, Key::Delete);
    window.press(Key::Enter);
    assert!(!window.names(1).contains(name), "{}", window.text());
    assert_eq!(used(), 0);
}
