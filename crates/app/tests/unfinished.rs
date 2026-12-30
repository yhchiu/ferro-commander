//! What is left of a program that ended suddenly. Another process is that program.

mod common;

use common::Window;
use egui::Key;
use ferro_app::unfinished::Notes;
use ferro_core::{
    Location,
    jobs::{Action, CopyOptions, Job, Queue, State, Transfer},
};
use ferro_temporary::{Choice, Folder, Store};
use ferro_vfs::{unfinished, *};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

const SIZE: usize = 3 << 20;

/// The local file system, but the program ends while a file is read.
struct Ending {
    /// After so many bytes. More than there are for never.
    after: usize,
    /// It hangs instead, and says so.
    waits: bool,
}

struct EndingReader {
    file: ReadStream,
    left: usize,
    waits: bool,
}

impl Read for EndingReader {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 && self.waits {
            println!("waiting");
            io::stdout().flush()?;
            loop {
                std::thread::sleep(Duration::from_secs(60));
            }
        } else if self.left == 0 {
            std::process::abort();
        }
        let most = data.len().min(self.left);
        let count = self.file.read(&mut data[..most])?;
        self.left -= count;
        Ok(count)
    }
}

impl Vfs for Ending {
    fn label(&self) -> String {
        "ftp.server.example".into()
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
        Ok(Box::new(EndingReader {
            file: LocalFs.open_read(path, offset)?,
            left: self.after,
            waits: self.waits,
        }))
    }
    fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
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

const ROOT: &str = "FERRO_TEST_ROOT";
const END: &str = "FERRO_TEST_END";
const WAITS: &str = "FERRO_TEST_WAITS";

#[test]
#[ignore = "the other tests start this as another program"]
fn another_program() {
    let Some(root) = std::env::var_os(ROOT).map(PathBuf::from) else {
        return;
    };
    let source = Ending {
        after: std::env::var(END).unwrap().parse().unwrap(),
        waits: std::env::var_os(WAITS).is_some(),
    };
    let store = Arc::new(store(&root));
    ferro_temporary::install(store.clone());
    let copies = Folder::new().unwrap();
    copies
        .create("copy.txt")
        .unwrap()
        .write_all(b"abc")
        .unwrap();
    let notes = Arc::new(Notes::new(root.join("config/unfinished")));
    watch_unfinished(notes.clone());

    // It was also writing to a server.
    let folder = VPath::root().child("upload");
    let options = WriteOptions {
        part_of: Some(folder.child("video.mp4")),
        ..WriteOptions::new(WriteMode::CreateNew)
    };
    unfinished::begins(&source, &folder.child(".1-2-3.ferro-part"), &options);

    let items =
        ["small.txt", "large.bin"].map(|name| LocalFs::from_native(&root.join("left").join(name)));
    let action = Action::Copy(Transfer {
        from: Arc::new(source),
        items: items.into(),
        to: Location::new(Arc::new(LocalFs), LocalFs::from_native(&root.join("right"))),
        new_name: None,
        options: CopyOptions::default(),
    });
    let job = Job::start(action, &Queue::new(1), || ());
    let start = Instant::now();
    while job.snapshot().state != State::Finished {
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(1));
    }
    std::process::abort();
}

fn store(root: &Path) -> Store {
    let store = Store::default();
    store.choose(Choice {
        folder: Some(root.join("temporary")),
        limit: None,
    });
    store
}

/// Copies files in another process, which ends or hangs after so many bytes of each.
fn start(window: &Window, end: usize, waits: bool) -> Child {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--ignored", "--exact", "another_program", "--nocapture"])
        .env(ROOT, window.path(""))
        .env(END, end.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if waits {
        command.env(WAITS, "1");
    }
    command.spawn().unwrap()
}

fn window() -> Window {
    let window = Window::new(&[("small.txt", "small")]);
    fs::write(window.path("left/large.bin"), vec![7; SIZE]).unwrap();
    fs::create_dir(window.path("temporary")).unwrap();
    window
}

/// How many files and folders there are, and how many of them are not complete.
fn count(folder: &Path) -> (usize, usize) {
    let names = folder.read_dir().unwrap();
    let names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
    let is_part = |name: &std::ffi::OsString| name.to_str().unwrap().ends_with(".ferro-part");
    (
        names.len(),
        names.iter().filter(|name| is_part(name)).count(),
    )
}

const TITLE: &str = "Unfinished files";

#[test]
fn what_is_left_after_a_sudden_end_can_be_deleted() {
    // Before anything is written, at the end of the first file, in the middle of the second
    // one, at its end and after everything.
    for (end, parts) in [(0, 0), (5, 1), (1 << 20, 1), (SIZE, 1), (SIZE + 1, 0)] {
        let mut window = window();
        let status = start(&window, end, false).wait().unwrap();
        assert!(!status.success());
        let right = window.path("right");
        assert_eq!(count(&right).1, parts, "{end}");
        assert_eq!(count(&window.path("temporary")).0, 1);
        store(&window.path("")).clear_up();
        assert_eq!(count(&window.path("temporary")).0, 0);

        window = window.restart();
        assert!(window.has(TITLE), "{end}: {}", window.text());
        let server = "ftp.server.example/upload/.1-2-3.ferro-part";
        assert!(window.has(server), "{}", window.text());
        let name = if end == 5 { "small.txt" } else { "large.bin" };
        let row = format!("{name}, {}", right.display());
        assert_eq!(window.has(&row), parts == 1, "{}", window.text());
        assert_eq!(window.is_enabled("Delete all"), parts == 1);
        if end == 1 << 20 {
            window.picture("unfinished");
        }
        if parts == 1 {
            window.click("Delete all");
            assert_eq!(count(&right).1, 0);
            assert!(window.has("There are none on this computer"));
        }
        window.press(Key::Escape);
        // It is not told again.
        assert!(!window.has(TITLE), "{}", window.text());
        window = window.restart();
        assert!(!window.has(TITLE), "{}", window.text());
    }
}

#[test]
fn programs_leave_the_files_of_each_other_alone() {
    let mut window = window();
    let mut other = start(&window, 1 << 20, true);
    let mut line = String::new();
    let mut output = io::BufReader::new(other.stdout.take().unwrap());
    while !line.contains("waiting") {
        line.clear();
        assert_ne!(io::BufRead::read_line(&mut output, &mut line).unwrap(), 0);
    }
    let (right, temporary) = (window.path("right"), window.path("temporary"));
    let look = |window: &mut Window| {
        store(&window.path("")).clear_up();
        assert_eq!((count(&right), count(&temporary).0), ((2, 1), 1));
    };
    window = window.restart();
    assert!(!window.has(TITLE), "{}", window.text());
    look(&mut window);

    // The user can keep the file, and is not asked again.
    other.kill().unwrap();
    other.wait().unwrap();
    window = window.restart();
    assert!(window.has(TITLE), "{}", window.text());
    window.press(Key::Escape);
    window = window.restart();
    assert!(window.has(TITLE), "it was only closed: {}", window.text());
    window.click("Keep them");
    window = window.restart();
    assert!(!window.has(TITLE), "{}", window.text());
    assert_eq!(count(&right), (2, 1));
}

#[test]
fn some_can_be_deleted_and_others_kept() {
    let mut window = window();
    let notes = Notes::new(window.path("config/unfinished"));
    let part = |number: usize| {
        window
            .path("right")
            .join(format!(".1-1-{number}.ferro-part"))
    };
    let name = |number: usize| window.path("right").join(format!("{number}.iso"));
    for number in 0..4 {
        let options = WriteOptions {
            part_of: Some(LocalFs::from_native(&name(number))),
            ..WriteOptions::new(WriteMode::CreateNew)
        };
        // The user has deleted one of them.
        if number < 3 {
            fs::write(part(number), vec![0; 1000 * number]).unwrap();
        }
        notes.begins(&LocalFs, &LocalFs::from_native(&part(number)), &options);
    }
    drop(notes);
    let row = |number: usize| format!("{number}.iso, {}", window.path("right").display());
    let rows = [0, 1, 2, 3].map(row);
    window = window.restart();
    assert!(
        window.has(TITLE) && window.has("3 items, 2.93 KB"),
        "{}",
        window.text()
    );
    window.click(&rows[1]);
    window.press(Key::Delete);
    assert!(!window.has(&rows[1]) && window.has(&rows[0]) && window.has(&rows[2]));
    assert_eq!(count(&window.path("right")).1, 2);
    window.click("Delete all");
    assert!(!window.has(TITLE), "{}", window.text());
    assert_eq!(count(&window.path("right")).1, 0);
}
