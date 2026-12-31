//! Programs that end suddenly, and what the next one says about it. These are real programs,
//! since nothing is left of one without memory: this one, with another task.

#![cfg(target_os = "linux")]

mod common;

use common::{ALT, CTRL, Window, noise};
use egui::Key;
use ferro_app::{
    ending,
    i18n::Language,
    settings::{Settings, Storage, Theme},
};
use std::{
    fs,
    io::{BufRead, BufReader, Cursor},
    os::unix::process::ExitStatusExt,
    process::{Child, Command, Stdio},
    time::Duration,
};

#[global_allocator]
static MEMORY: ferro_memory::Watched = ferro_memory::Watched;

const TASK: &str = "FERRO_TEST_TASK";
const READY: &str = "ready";

/// Lets the program have only so many megabytes more than it has.
fn limit(megabytes: u64) {
    let sizes = fs::read_to_string("/proc/self/statm").unwrap();
    let pages: u64 = sizes.split(' ').next().unwrap().parse().unwrap();
    // SAFETY: this only returns a number.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    let most = pages * page + (megabytes << 20);
    let limit = libc::rlimit {
        rlim_cur: most,
        rlim_max: most,
    };
    // SAFETY: the limit is valid for the call.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_AS, &limit) }, 0);
}

/// What the other program does.
#[test]
#[ignore = "only for the other tests here"]
fn other_program() {
    let Ok(task) = std::env::var(TASK) else {
        return;
    };
    let mut window = Window::new(&[("a.txt", "")]);
    ending::begin(&Storage::new(window.path("config")));
    let add = |window: &mut Window, name: &str, data: &[u8]| {
        fs::write(window.path("left").join(name), data).unwrap();
        window.press_with(CTRL, Key::R);
        window.select(name);
    };
    match &*task {
        // This type is read as a whole, others row by row.
        "picture" => {
            let mut data = Cursor::new(Vec::new());
            image::RgbImage::new(9000, 9000)
                .write_to(&mut data, image::ImageFormat::WebP)
                .unwrap();
            add(&mut window, "large.webp", &data.into_inner());
            limit(100);
            window.press(Key::F3);
        }
        "editor" => {
            let line = "a line of a text that is as large as the editor allows\n";
            let text = line.repeat((8 << 20) / line.len());
            add(&mut window, "large.txt", text.as_bytes());
            limit(20);
            window.press(Key::F4);
        }
        // A plugin does this, on a thread of its own.
        "packing" => {
            add(&mut window, "large.bin", &noise(20 << 20));
            window.press_with(ALT, Key::F5);
            window.click_combo("Type");
            window.click_last("7z");
            limit(100);
            window.answer("Pack");
        }
        "careless" => {
            // More than there is, but without it is fine too.
            limit(100);
            assert!(Vec::<u8>::new().try_reserve_exact(1 << 30).is_err());
        }
        _ => {}
    }
    window.settle();
    match &*task {
        "exit" => std::process::exit(3),
        "careless" | "wait" => {
            println!("{READY}");
            loop {
                window.step();
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        "close" => {
            ending::close();
            println!("{READY}");
        }
        _ => panic!("this is still here:\n{}", window.text()),
    }
}

struct Other {
    program: Child,
    folder: tempfile::TempDir,
}

impl Other {
    fn start(task: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let program = Command::new(std::env::current_exe().unwrap())
            .args(["other_program", "--exact", "--ignored", "--nocapture"])
            .env(TASK, task)
            .env("TMPDIR", folder.path())
            // Otherwise the library of the system reserves much for each thread, and keeps what
            // is not needed anymore.
            .env("MALLOC_ARENA_MAX", "1")
            .env("MALLOC_MMAP_THRESHOLD_", "131072")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Self { program, folder }
    }

    /// Waits until it has done its task.
    fn wait(&mut self) {
        let lines = BufReader::new(self.program.stdout.as_mut().unwrap()).lines();
        let mut lines = lines.map(Result::unwrap);
        assert!(lines.any(|line| line.ends_with(READY)));
    }

    fn signal(&self, signal: i32) {
        // SAFETY: the program is one of ours, and nobody has waited for its end.
        unsafe { libc::kill(self.program.id() as i32, signal) };
    }

    /// Starts the program again after the end of this one, with the same settings.
    fn next(self, settings: Settings) -> (Window, Option<i32>, String) {
        let output = self.program.wait_with_output().unwrap();
        let there = self.folder.path().read_dir().unwrap();
        let mut notes = there.map(|entry| entry.unwrap().path().join("config/running"));
        let notes = notes.find(|path| path.is_dir());
        let mut window = Window::with_settings(&[], settings);
        if let Some(notes) = notes {
            let to = window.path("config/running");
            fs::rename(notes, to).unwrap();
        }
        window = window.restart();
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        (window, output.status.signal(), error)
    }
}

#[test]
fn the_next_start_tells_what_needed_the_memory() {
    let tasks = [
        ("picture", "It was showing pictures."),
        ("editor", "It was changing a text."),
        ("packing", "It was making an archive."),
    ];
    for (task, text) in tasks {
        let (mut window, signal, error) = Other::start(task).next(Settings::default());
        assert_eq!(signal, Some(libc::SIGABRT), "{task}: {error}");
        assert!(window.has("There was not enough memory"), "{task}: {error}");
        let all = window.text();
        assert!(all.contains(text), "{task}: {all}\n{error}");
        assert!(!all.contains("large."), "{task}: {all}");
        // Once is enough.
        window.click("Close");
        assert!(!window.has("There was not enough memory"));
        window = window.restart();
        assert!(!window.has("There was not enough memory"));
    }
}

#[test]
fn whoever_is_stopped_can_only_be_missed() {
    let title = "Ferro Commander was stopped last time";
    let is_told = |mut other: Other, signal: Option<i32>| {
        if let Some(signal) = signal {
            other.wait();
            other.signal(signal);
        }
        let (mut window, end, error) = other.next(Settings::default());
        assert!(end == signal, "{end:?}: {error}");
        assert!(!window.has("There was not enough memory"));
        let is_told = window.has(title);
        if is_told {
            window.press(Key::Enter);
            assert!(!window.has(title), "{}", window.text());
        }
        is_told
    };
    assert!(is_told(Other::start("wait"), Some(libc::SIGKILL)));
    // The system does this when it shuts down.
    assert!(!is_told(Other::start("wait"), Some(libc::SIGTERM)));
    assert!(!is_told(Other::start("wait"), Some(libc::SIGHUP)));
    assert!(!is_told(Other::start("exit"), None));
    assert!(!is_told(Other::start("close"), None));
}

#[test]
fn memory_that_was_not_needed_is_no_reason() {
    let mut other = Other::start("careless");
    other.wait();
    std::thread::sleep(Duration::from_secs(3));
    other.signal(libc::SIGKILL);
    let (window, ..) = other.next(Settings::default());
    assert!(!window.has("There was not enough memory"));
    assert!(window.has("Ferro Commander was stopped last time"));
}

#[test]
fn a_program_that_runs_is_left_alone() {
    let mut other = Other::start("wait");
    other.wait();
    let there = other.folder.path().read_dir().unwrap().next().unwrap();
    let running = there.unwrap().path().join("config/running");
    let window = Window::new(&[]);
    std::os::unix::fs::symlink(&running, window.path("config/running")).unwrap();
    let window = window.restart();
    assert!(!window.has("Ferro Commander was stopped last time"));
    assert_eq!(running.read_dir().unwrap().count(), 1);
    other.signal(libc::SIGKILL);
    other.program.wait().unwrap();
    let window = window.restart();
    assert!(window.has("Ferro Commander was stopped last time"));
}

#[test]
fn a_report_says_more() {
    let mut window = Window::new(&[]);
    let settings = |theme, language| Settings {
        theme,
        language,
        ..Settings::default()
    };
    let line = |text: &str| format!("{text:39}\n");
    fs::create_dir(window.path("config/running")).unwrap();
    let note = window.path("config/running/running-1.txt");
    fs::write(&note, line("running")).unwrap();
    fs::write(window.path("config/crash-new.txt"), "a report").unwrap();
    window = window.restart();
    assert!(window.has("Something went wrong last time"));
    window.press(Key::Escape);
    assert!(!window.has("Ferro Commander was stopped last time") && !note.exists());

    for (theme, language, text) in [
        (Theme::Light, Language::English, "It needed 3.00 GB more."),
        (
            Theme::Dark,
            Language::TraditionalChinese,
            "還缺 3.00 GB。當時正在製作壓縮檔。",
        ),
    ] {
        Storage::new(window.path("config"))
            .save("settings.json", &settings(theme, language))
            .unwrap();
        for (name, state) in [("stopped", "running"), ("memory", "memory 3221225472 7")] {
            fs::write(&note, line(state)).unwrap();
            window = window.restart_with(["left", "right"]);
            window.picture(&format!("ending-{name}-{theme:?}"));
        }
        assert!(window.text().contains(text), "{}", window.text());
        window.press(Key::Escape);
    }
}
