//! Looking at files in archives on servers: only what is on the screen is read, and nothing
//! anymore as soon as the user goes elsewhere.

mod common;

use common::{Window, tar_zst, zip};
use egui::Key;
use ferro_app::{
    i18n::Language,
    keys::Command,
    settings::{Settings, Theme, View},
};
use ferro_core::Location;
use ferro_vfs::*;
use std::{
    fmt::Write,
    fs,
    io::{self, Cursor, Read},
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    thread::sleep,
    time::Duration,
};

const MB: u64 = 1 << 20;

/// All windows of this program have the same place for temporary files, so there is one
/// test at a time.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The local files, but as if they were on a server, which counts what is read.
#[derive(Default)]
struct Server {
    read: AtomicU64,
    /// How many milliseconds it takes to read something.
    delay: AtomicU64,
}

struct Counted(ReadStream, Arc<Server>);

impl Read for Counted {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        sleep(Duration::from_millis(self.1.delay.load(Relaxed)));
        let count = self.0.read(data)?;
        self.1.read.fetch_add(count as u64, Relaxed);
        Ok(count)
    }
}

struct Around(Arc<Server>);

#[rustfmt::skip]
impl Vfs for Around {
    fn label(&self) -> String { "server.example".into() }
    fn caps(&self) -> Caps { Caps::default() }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> { LocalFs.list(dir) }
    fn stat(&self, path: &VPath) -> Result<Entry> { LocalFs.stat(path) }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        Ok(Box::new(Counted(LocalFs.open_read(path, offset)?, self.0.clone())))
    }
    fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> { Err(ErrorKind::ReadOnly.into()) }
    fn create_dir(&self, _: &VPath) -> Result<()> { Err(ErrorKind::ReadOnly.into()) }
    fn remove_file(&self, _: &VPath) -> Result<()> { Err(ErrorKind::ReadOnly.into()) }
    fn remove_dir(&self, _: &VPath) -> Result<()> { Err(ErrorKind::ReadOnly.into()) }
    fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> { Err(ErrorKind::ReadOnly.into()) }
}

const LINES: usize = 1_100_000;

fn line(number: usize) -> String {
    let noise = (number as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    format!("line {number:07} {noise:016x}")
}

/// So long that it is not read as a whole.
static LONG: LazyLock<String> = LazyLock::new(|| {
    let mut text = String::new();
    for number in 1..=LINES {
        writeln!(text, "{} and more", line(number)).unwrap();
    }
    assert!(text.len() > 40 << 20);
    text
});

fn picture() -> Vec<u8> {
    let mut picture = Cursor::new(Vec::new());
    let image = image::RgbImage::from_pixel(40, 30, image::Rgb([200, 60, 20]));
    image
        .write_to(&mut picture, image::ImageFormat::Png)
        .unwrap();
    picture.into_inner()
}

/// Shows an archive on a server.
fn window(settings: Settings, name: &str, data: &[u8]) -> (Window, Arc<Server>) {
    let settings = Settings {
        // Nobody is asked before the archive is read.
        ask_before_copying: false,
        ..settings
    };
    let mut window = Window::with_settings(&[], settings);
    fs::write(window.path("left").join(name), data).unwrap();
    let server = Arc::<Server>::default();
    let folder = LocalFs::from_native(&window.path("left"));
    let place = Location::new(Arc::new(Around(server.clone())), folder);
    let context = egui::Context::default();
    window.app().panes[0].tab_mut().go(place, None, &context);
    window.settle();
    window.select(name);
    window.press(Key::Enter);
    (window, server)
}

impl Server {
    /// Bytes that were read since the last time.
    fn read(&self) -> u64 {
        self.read.swap(0, Relaxed)
    }

    /// Fails if somebody still reads half a second from now.
    fn assert_calm(&self, window: &mut Window, about: &str) {
        for _ in 0..10 {
            window.step();
            sleep(Duration::from_millis(40));
        }
        self.read();
        for _ in 0..5 {
            window.step();
            sleep(Duration::from_millis(60));
        }
        assert_eq!(self.read(), 0, "{about}");
    }
}

fn used() -> u64 {
    common::temporary().state().unwrap().used
}

fn is_unpacking(window: &mut Window) -> bool {
    window.text().contains("unpacking: ")
}

#[test]
fn only_what_is_on_the_screen_is_read() {
    let _alone = alone();
    let archives = [
        ("a.zip", zip(&[("long.txt", LONG.as_bytes())])),
        ("a.tar.zst", tar_zst(&[("long.txt", LONG.as_bytes())])),
    ];
    for (name, data) in archives {
        assert!(data.len() as u64 > 10 * MB);
        let (mut window, server) = window(Settings::default(), name, &data);
        server.read();
        window.select("long.txt");
        window.press(Key::F3);
        let text = window.text();
        assert!(text.contains(&line(1)) && text.contains("at 0 %"), "{text}");
        for _ in 0..5 {
            window.press(Key::PageDown);
        }
        assert!(window.text().contains(&line(105)), "{}", window.text());
        let read = server.read();
        assert!(read < 3 * MB, "{name}: {read}");

        // The end is read once.
        window.press(Key::End);
        let text = window.text();
        assert!(text.contains(&line(LINES)), "{name}: {text}");
        assert!(text.contains("at 100 %"), "{text}");
        assert!(server.read() <= data.len() as u64 + MB);
        window.press(Key::Home);
        assert!(window.text().contains(&line(1)));
        window.press(Key::End);
        assert!(window.text().contains(&line(LINES)));
        window.press(Key::PageUp);
        let text = window.text();
        assert!(!text.contains(&line(LINES)) && !text.contains("at 100 %"));
        window.press(Key::PageDown);
        assert!(window.text().contains(&line(LINES)));
        let read = server.read();
        assert!(read < MB, "{name}: {read}");
        assert_eq!(used(), 0, "{name}: nothing is kept in a file");
    }
}

#[test]
fn the_end_is_found_however_long_the_last_line_is() {
    let _alone = alone();
    let long_line = "0123456789".repeat(200_000);
    let ends = [
        ("one\ntwo\n", "two"),
        ("one\ntwo", "two"),
        (&*format!("{long_line}the end"), "the end"),
        (&*format!("{long_line}the end\n\n\n"), "the end"),
    ];
    for (end, last) in ends {
        let text = LONG.clone() + end;
        let archive = zip(&[("long.txt", text.as_bytes())]);
        let (mut window, _) = window(Settings::default(), "a.zip", &archive);
        window.select("long.txt");
        window.press(Key::F3);
        // Once with a key, and once with the bar on the right, as if it had the length of
        // the file.
        for way in ["key", "bar"] {
            match way {
                "key" => window.press(Key::End),
                _ => {
                    let bar = window.bars()[0].center();
                    let below = egui::pos2(bar.x, window.screen().bottom() - 1.0);
                    window.drag_at(bar, below);
                }
            }
            window.settle();
            let text = window.text();
            assert!(text.contains(last), "{way}: {text}");
            assert!(text.contains("at 100 %"), "{way}: {text}");
            window.press(Key::ArrowDown);
            assert!(window.text().contains(last), "{way}");
            // Not only the last line is on the screen.
            let rows = window.places_with("");
            assert!(rows.len() > 10, "{way}: {}", window.text());
            window.press(Key::Home);
            assert!(window.text().contains(&line(5)), "{way}");
        }
    }
}

/// Packed files that take some seconds.
fn slow_archive(is_zip: bool) -> Vec<u8> {
    let picture = picture();
    let files = [
        ("a-long.txt", LONG.as_bytes()),
        ("b.txt", b"something short"),
        ("c.png", &*picture),
        ("d.txt", b"the last one"),
    ];
    if is_zip { zip(&files) } else { tar_zst(&files) }
}

#[test]
fn nothing_is_read_for_nobody() {
    let _alone = alone();
    let (mut window, server) = window(Settings::default(), "a.zip", &slow_archive(true));
    for leave in [Key::Escape, Key::Home, Key::ArrowRight] {
        window.select("a-long.txt");
        window.press(Key::F3);
        server.delay.store(20, Relaxed);
        window.queue(Key::End);
        window.wait("the way to the end", is_unpacking);
        assert!(window.text().contains(&line(1)), "the old rows stay");
        window.queue(leave);
        server.assert_calm(&mut window, &format!("{leave:?}"));
        assert!(!is_unpacking(&mut window), "{}", window.text());
        server.delay.store(0, Relaxed);
        window.settle();
        match leave {
            Key::Escape => assert!(window.has("Left pane")),
            Key::Home => assert!(window.text().contains("at 0 %")),
            _ => assert!(window.text().contains("something short")),
        }
        if leave != Key::Escape {
            window.press(Key::Escape);
        }
    }

    // The same for bytes.
    window.select("a-long.txt");
    window.press(Key::F3);
    window.click("Hex");
    server.delay.store(20, Relaxed);
    window.queue(Key::End);
    window.wait("the way to the end", is_unpacking);
    window.queue(Key::Home);
    server.assert_calm(&mut window, "bytes");
    assert!(!is_unpacking(&mut window));
    assert!(window.color_of("6c 69 6e 65").is_some());
}

#[test]
fn files_far_back_in_an_archive_are_not_read_for_nobody() {
    let _alone = alone();
    let settings = Settings {
        server_thumbnails: true,
        ..Settings::default()
    };
    let (mut window, server) = window(settings, "a.tar.zst", &slow_archive(false));
    // The viewer, before it knows what the file is.
    for (name, leave) in [("d.txt", Key::Escape), ("c.png", Key::Escape)] {
        window.select(name);
        server.delay.store(20, Relaxed);
        window.queue(Key::F3);
        window.wait("the way to the file", is_unpacking);
        window.queue(leave);
        server.assert_calm(&mut window, name);
        server.delay.store(0, Relaxed);
    }

    // The quick view goes with the cursor.
    window.select("b.txt");
    server.delay.store(20, Relaxed);
    window.app().run(Command::QuickView);
    window.wait("the way to the file", is_unpacking);
    window.select("a-long.txt");
    window.wait("the first lines", |window| window.text().contains(&line(1)));
    server.assert_calm(&mut window, "quick view");
    window.app().run(Command::QuickView);
    server.delay.store(0, Relaxed);
    window.settle();

    // Thumbnails are for what is on the screen.
    server.delay.store(20, Relaxed);
    server.read();
    window.app().panes[0].tab_mut().set_view(View::Thumbnails);
    window.wait("the thumbnail", |_| server.read.load(Relaxed) > MB);
    window.app().panes[0].tab_mut().set_view(View::Details);
    server.assert_calm(&mut window, "thumbnails");
}

#[test]
fn the_viewer_says_how_far_it_is() {
    let _alone = alone();
    for (theme, language, text) in [
        (Theme::Light, Language::English, "unpacking: "),
        (Theme::Dark, Language::TraditionalChinese, "解壓縮中："),
    ] {
        let settings = || Settings {
            theme,
            language,
            ..Settings::default()
        };
        let (mut window, server) = window(settings(), "a.tar.zst", &slow_archive(false));
        window.select("d.txt");
        server.delay.store(15, Relaxed);
        window.queue(Key::F3);
        let percent = |window: &Window| -> Option<u32> {
            let all = window.text();
            let (_, rest) = all.split_once(text)?;
            rest.split_once(" %")?.0.parse().ok()
        };
        window.wait("the first half", |window| {
            percent(window).is_some_and(|percent| (30..50).contains(&percent))
        });
        window.picture(&format!("looking-waiting-{theme:?}"));
        window.wait("the second half", |window| {
            percent(window).is_some_and(|percent| (60..90).contains(&percent))
        });
        window.wait("the file", |window| {
            window.text().contains("the last one") && percent(window).is_none()
        });
        window.press(Key::Escape);

        window.select("a-long.txt");
        window.press(Key::F3);
        window.queue(Key::End);
        window.wait("the way to the end", |window| percent(window).is_some());
        window.picture(&format!("looking-end-{theme:?}"));
    }
}
