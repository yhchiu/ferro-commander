//! Changing archives on servers, which moves all of an archive twice.

mod common;

use common::{CTRL, Window, noise, zip};
use egui::{Key, Modifiers};
use ferro_app::settings::{Settings, Theme};
use ferro_core::Location;
use ferro_vfs::*;
use std::{
    fs,
    io::{self, Write},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

const TITLE: &str = "Change the archive on the server?";
const CHANGE: &str = "Change it";
const NEVER: &str = "Do not ask again until the program ends";
const MB: u64 = 1 << 20;

/// All windows of this program have the same place for temporary files, so there is one
/// test at a time.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The local files, but as if they were on a server, which counts what is written.
#[derive(Default)]
struct Server {
    written: AtomicU64,
    is_broken: AtomicBool,
    /// Breaks as soon as somebody writes.
    is_weak: AtomicBool,
}

impl Server {
    fn check(&self) -> Result<()> {
        match self.is_broken.load(Relaxed) {
            true => Err(ErrorKind::ConnectionFailed.into()),
            false => Ok(()),
        }
    }
}

struct Writer(Box<dyn WriteStream>, Arc<Server>);

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.1.is_weak.load(Relaxed) && self.1.written.load(Relaxed) > MB {
            self.1.is_broken.store(true, Relaxed);
        }
        self.1.check()?;
        let count = self.0.write(data)?;
        self.1.written.fetch_add(count as u64, Relaxed);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl WriteStream for Writer {
    fn finish(self: Box<Self>) -> Result<()> {
        self.1.check()?;
        self.0.finish()
    }
}

struct Remote(Arc<Server>);

#[rustfmt::skip]
impl Vfs for Remote {
    fn label(&self) -> String { "server.example".into() }
    fn caps(&self) -> Caps { Caps::WRITE | Caps::RENAME | Caps::SET_MODIFIED }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> { self.0.check()?; LocalFs.list(dir) }
    fn stat(&self, path: &VPath) -> Result<Entry> { self.0.check()?; LocalFs.stat(path) }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> { self.0.check()?; LocalFs.open_read(path, offset) }
    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        self.0.check()?;
        Ok(Box::new(Writer(LocalFs.open_write(path, options)?, self.0.clone())))
    }
    fn create_dir(&self, path: &VPath) -> Result<()> { self.0.check()?; LocalFs.create_dir(path) }
    fn remove_file(&self, path: &VPath) -> Result<()> { self.0.check()?; LocalFs.remove_file(path) }
    fn remove_dir(&self, path: &VPath) -> Result<()> { self.0.check()?; LocalFs.remove_dir(path) }
    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> { self.0.check()?; LocalFs.rename(from, to, overwrite) }
    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> { self.0.check()?; LocalFs.set_meta(path, change) }
}

/// Shows an archive on a server in the left pane, and files on this computer in the other.
fn window(settings: Settings, data: &[u8]) -> (Window, Arc<Server>) {
    let mut window = Window::with_settings(&[], settings);
    for (name, text) in [("one", "1"), ("two", "2"), ("three", "3")] {
        fs::write(window.path(&format!("right/{name}.txt")), text).unwrap();
    }
    fs::write(window.path("left/big.zip"), data).unwrap();
    let server = Arc::<Server>::default();
    let folder = LocalFs::from_native(&window.path("left"));
    let place = Location::new(Arc::new(Remote(server.clone())), folder);
    let context = egui::Context::default();
    window.app().panes[0].tab_mut().go(place, None, &context);
    window.settle();
    window.select("big.zip");
    window.press(Key::Enter);
    assert!(!window.names(0).is_empty(), "{}", window.text());
    (window, server)
}

/// Asks from 2 MB on.
fn settings() -> Settings {
    Settings {
        large_copy: 2,
        ..Settings::default()
    }
}

fn archive(megabytes: u64) -> Vec<u8> {
    let noise = noise((megabytes * MB) as usize - 512);
    zip(&[("a.txt", b"first"), ("b.txt", b"second"), ("noise", &noise)])
}

/// Answers the question, which has to be there.
fn answer(window: &mut Window, label: &str) {
    assert!(window.has(TITLE), "{}", window.text());
    window.answer(label);
    assert!(!window.has(TITLE), "{}", window.text());
}

#[test]
fn every_change_says_how_much_it_moves() {
    let _alone = alone();
    let (mut window, server) = window(settings(), &archive(3));
    let before = ["a.txt", "b.txt", "noise"];
    assert_eq!(window.names(0), before);

    type Change = fn(&mut Window);
    // What the change does, what is there after it, and whether it leaves a dialog.
    let changes: [(&str, Change, &[&str]); 6] = [
        (
            "deleting",
            |window| {
                window.select("a.txt");
                window.press(Key::F8);
                window.press(Key::Enter);
            },
            &["b.txt", "noise"],
        ),
        (
            "a new folder",
            |window| {
                window.press(Key::F7);
                window.type_text("new");
                window.press(Key::Enter);
            },
            &["new", "b.txt", "noise"],
        ),
        (
            "another name",
            |window| {
                window.select("b.txt");
                window.press(Key::F2);
                window.press_with(CTRL, Key::A);
                window.type_text("c.txt");
                window.press(Key::Enter);
            },
            &["new", "c.txt", "noise"],
        ),
        (
            "the editor",
            |window| {
                window.select("c.txt");
                window.press(Key::F4);
                window.press_with(CTRL, Key::Home);
                window.type_text("the ");
                window.press_with(CTRL, Key::S);
            },
            &["new", "c.txt", "noise"],
        ),
        (
            "adding",
            |window| {
                window.press(Key::Tab);
                window.select("one.txt");
                window.press(Key::F5);
                window.press(Key::Enter);
            },
            &["new", "c.txt", "noise", "one.txt"],
        ),
        (
            "moving files out",
            |window| {
                window.select("one.txt");
                window.press(Key::F6);
                window.press(Key::Enter);
            },
            &["new", "c.txt", "noise"],
        ),
    ];
    for (what, change, after) in changes {
        let before = window.names(0);
        server.written.store(0, Relaxed);
        change(&mut window);
        let text = window.text();
        assert!(window.has(TITLE), "{what}: {text}");
        assert!(text.contains("“big.zip” has 3.00 MB"), "{what}: {text}");
        assert!(text.contains("moves 6.00 MB over"), "{what}: {text}");
        if what == "adding" {
            window.picture("rewriting-question");
        }
        answer(&mut window, "Cancel");
        assert_eq!(server.written.load(Relaxed), 0, "{what}");
        assert_eq!(window.names(0), before, "{what}");
        assert!(!window.text().contains("ancelled"), "{}", window.text());
        for _ in 0..2 {
            // Dialogs stay open, so that the user can try again.
            if window.has("Cancel") {
                window.press(Key::Escape);
            }
        }
        if what == "the editor" {
            assert!(window.has("• changed"), "{}", window.text());
            window.press_with(CTRL, Key::S);
        } else {
            if window.app().active == 1 {
                window.press(Key::Tab);
            }
            if what == "moving files out" {
                fs::remove_file(window.path("right/one.txt")).unwrap();
                window.settle();
            }
            change(&mut window);
        }
        answer(&mut window, CHANGE);
        if what == "the editor" {
            window.press(Key::Escape);
        }
        if window.app().active == 1 {
            window.press(Key::Tab);
        }
        assert_eq!(window.names(0), after, "{what}: {}", window.text());
        let written = server.written.load(Relaxed);
        assert!((3 * MB..4 * MB).contains(&written), "{what}: {written}");
    }
    assert_eq!(window.read("right/one.txt"), "1");
    window.select("c.txt");
    window.press(Key::F3);
    assert!(window.has("the second"), "{}", window.text());
}

#[test]
fn many_new_names_are_one_question() {
    let _alone = alone();
    let (mut window, server) = window(settings(), &archive(3));
    window.press_with(CTRL, Key::A);
    window.press_with(CTRL, Key::M);
    window.type_text("new [N]");
    window.press(Key::Enter);
    answer(&mut window, "Cancel");
    // Everything is still there for another attempt.
    assert_eq!(window.names(0), ["a.txt", "b.txt", "noise"]);
    assert!(!window.text().contains("ancelled"), "{}", window.text());
    assert_eq!(server.written.load(Relaxed), 0);
    window.press(Key::Enter);
    answer(&mut window, CHANGE);
    window.press(Key::Escape);
    let names = ["new a.txt", "new b.txt", "new noise"];
    assert_eq!(window.names(0), names, "{}", window.text());
    assert!(server.written.load(Relaxed) < 4 * MB);
}

#[test]
fn the_question_can_be_turned_off() {
    let _alone = alone();
    let delete = |window: &mut Window, name: &str| {
        window.select(name);
        window.press(Key::F8);
        window.press(Key::Enter);
    };
    let (mut window, _) = window(settings(), &archive(3));
    delete(&mut window, "a.txt");
    window.click(NEVER);
    answer(&mut window, CHANGE);
    delete(&mut window, "b.txt");
    assert_eq!(window.names(0), ["noise"], "{}", window.text());
    drop(window);

    let quiet = Settings {
        ask_before_copying: false,
        ..settings()
    };
    for (settings, data) in [(quiet, archive(3)), (settings(), archive(1))] {
        let (mut window, _) = self::window(settings, &data);
        delete(&mut window, "a.txt");
        assert_eq!(window.names(0), ["b.txt", "noise"], "{}", window.text());
    }
}

#[test]
fn the_question_is_about_the_file_on_the_server() {
    let _alone = alone();
    let inner = zip(&[("a.txt", b"first"), ("b.txt", b"second")]);
    let noise = noise(3 << 20);
    let outer = zip(&[("inner.zip", &inner), ("noise", &noise)]);
    let dark = Settings {
        theme: Theme::Dark,
        ..settings()
    };
    let (mut window, _) = window(dark, &outer);
    window.select("inner.zip");
    window.press(Key::Enter);
    window.select("a.txt");
    window.press(Key::F8);
    window.press(Key::Enter);
    assert!(
        window.text().contains("“big.zip” has 3."),
        "{}",
        window.text()
    );
    window.picture("rewriting-question-dark");
    // One answer is enough for both.
    answer(&mut window, CHANGE);
    assert_eq!(window.names(0), ["b.txt"], "{}", window.text());
}

#[test]
fn files_that_come_one_after_the_other_are_added_together() {
    let _alone = alone();
    // So much that waiting for more is worth it.
    let (mut window, server) = window(settings(), &archive(17));
    window.app().archives.gathering = Duration::from_millis(1500);
    // The job goes on meanwhile, so nothing waits for its end.
    let press = |window: &mut Window, modifiers, key| {
        window.queue_with(modifiers, key);
        (0..3).for_each(|_| window.step());
    };
    window.press(Key::Tab);
    window.press_with(CTRL, Key::R);
    for name in ["one.txt", "two.txt", "three.txt", "two.txt"] {
        window.app().panes[1].tab_mut().select(name);
        assert_eq!(window.cursor(), name);
        press(&mut window, CTRL, Key::C);
        press(&mut window, Modifiers::NONE, Key::Tab);
        window.queue_release_of_v();
        (0..3).for_each(|_| window.step());
        assert_eq!(window.app().jobs.list.len(), 1, "{name}");
        press(&mut window, Modifiers::NONE, Key::Tab);
    }
    let drawn = window.drawn();
    assert!(
        drawn
            .iter()
            .any(|(text, _)| text == "Waiting for more files")
    );
    window.picture("rewriting-gathering");
    window.settle();
    answer(&mut window, CHANGE);
    let names = ["a.txt", "b.txt", "noise", "one.txt", "three.txt", "two.txt"];
    assert_eq!(window.names(0), names, "{}", window.text());
    let written = server.written.load(Relaxed);
    assert!(written < 18 * MB, "{written}");
}

#[test]
fn the_old_archive_stays_if_the_connection_breaks() {
    let _alone = alone();
    let data = archive(3);
    let (mut window, server) = window(settings(), &data);
    server.is_weak.store(true, Relaxed);
    window.select("a.txt");
    window.press(Key::F8);
    window.press(Key::Enter);
    window.harness_answer(CHANGE);
    window.wait("the problem", |window| window.has("Skip"));
    assert!(server.is_broken.load(Relaxed), "{}", window.text());
    assert_eq!(fs::read(window.path("left/big.zip")).unwrap(), data);
    server.is_broken.store(false, Relaxed);
    server.is_weak.store(false, Relaxed);
    window.answer("Skip");
    window.press_with(CTRL, Key::R);
    assert_eq!(window.names(0), ["a.txt", "b.txt", "noise"]);
}
