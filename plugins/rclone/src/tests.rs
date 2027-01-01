//! Uses a real rclone with folders of this computer in place of a service. Run with
//! `scripts/integration-tests.sh`.

#[cfg(target_os = "linux")]
#[path = "../../../crates/app/tests/common/usage.rs"]
mod usage;

use crate::{
    find,
    fs::{Habits, RcloneFs},
    login::Keeping,
    remote::Remote,
};
use ferro_plugin::{Nobody, vfs::*};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    path::Path,
    sync::Arc,
};

fn start() -> Remote {
    let program = find::find(&Nobody).expect("rclone is needed for this");
    Remote::start(&program, "").unwrap()
}

fn set_up(kind: &str, parameters: Value) -> Remote {
    let remote = start();
    let options = json!({ "nonInteractive": true });
    let parameters = parameters.as_object().unwrap();
    let answer = remote.http.wait(remote.set_up(kind, parameters, options));
    answer.unwrap();
    remote
}

fn show(remote: Remote, root: &str, habits: Habits) -> RcloneFs {
    let keeping = Keeping::new(&Nobody);
    RcloneFs::new(Arc::new(remote), "gdrive:/", root, habits, keeping)
}

fn with_habits(folder: &Path, root: &str, habits: Habits) -> Arc<RcloneFs> {
    let remote = set_up("alias", json!({ "remote": folder }));
    Arc::new(show(remote, root, habits))
}

fn open(folder: &Path) -> Arc<RcloneFs> {
    with_habits(folder, "", Habits::default())
}

fn write(fs: &dyn Vfs, path: &str, data: &[u8], options: WriteOptions) -> Result<()> {
    let mut stream = fs.open_write(&VPath::new(path), &options)?;
    for block in data.chunks(300_000) {
        stream.write_all(block)?;
    }
    stream.finish()
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|index| (index * 7 / 5) as u8).collect()
}

#[test]
#[ignore = "needs rclone"]
fn it_does_what_every_file_system_does() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("the folder")).unwrap();
    for root in ["", "/the folder/"] {
        let fs = with_habits(folder.path(), root, Habits::default());
        fs.greet().unwrap();
        if root.is_empty() {
            fs.remove_dir(&VPath::new("/the folder")).unwrap();
            conformance::check(&*fs, &VPath::root());
            fs.create_dir(&VPath::new("/the folder")).unwrap();
        } else {
            assert_eq!(fs.label(), "gdrive://the folder");
            conformance::check(&*fs, &VPath::root());
        }
    }
}

#[test]
#[ignore = "needs rclone"]
fn files_keep_their_time_and_have_the_right_size() {
    let folder = tempfile::tempdir().unwrap();
    let fs = open(folder.path());
    for (len, size) in [
        (0, None),
        (10, None),
        (10, Some(10)),
        // Files that change all the time.
        (10, Some(20)),
        (20, Some(10)),
        (3_000_000, Some(3_000_000)),
        (3_000_000, Some(0)),
        (3_000_000, None),
    ] {
        let options = WriteOptions {
            size,
            meta: MetaChange {
                modified: Some(1_234_567_890_000),
                ..MetaChange::default()
            },
            ..WriteOptions::new(WriteMode::Overwrite)
        };
        write(&*fs, "/dated", &pattern(len), options).unwrap();
        let entry = fs.stat(&VPath::new("/dated")).unwrap();
        assert_eq!(
            (entry.size, entry.modified),
            (len as u64, Some(1_234_567_890_000))
        );
        let there = std::fs::read(folder.path().join("dated")).unwrap();
        assert!(there == pattern(len), "{len} {size:?}");
    }
}

#[test]
#[ignore = "needs rclone"]
fn a_file_that_is_not_complete_does_not_appear() {
    // Like the services, this one stores a file at once. A folder would not.
    let remote = set_up("memory", json!({}));
    let fs = show(remote, "box", Habits::default());
    let path = VPath::new("/file");
    let there = || {
        let mut data = Vec::new();
        let mut stream = fs.open_read(&path, 0).ok()?;
        stream.read_to_end(&mut data).unwrap();
        Some(data)
    };
    for old in [None, Some(b"old")] {
        if let Some(old) = old {
            let options = WriteOptions::new(WriteMode::CreateNew);
            write(&fs, "/file", old, options).unwrap();
        }
        for (len, size) in [
            (3_000_000, Some(4_000_000)),
            (3_000_000, Some(2_000_000)),
            (3_000_000, None),
            (10, Some(20)),
        ] {
            let options = WriteOptions {
                size,
                ..WriteOptions::new(WriteMode::Overwrite)
            };
            let mut stream = fs.open_write(&path, &options).unwrap();
            let written = pattern(len)
                .chunks(300_000)
                .try_for_each(|block| stream.write_all(block));
            assert_eq!(written.is_err(), size == Some(2_000_000), "{written:?}");
            match size {
                // Nobody would notice otherwise.
                Some(4_000_000) => {
                    let error = stream.finish().unwrap_err();
                    assert!(error.message.contains("shorter"), "{error}");
                }
                _ => drop(stream),
            }
            assert_eq!(there(), old.map(|old| old.to_vec()), "{size:?}");
        }
    }
}

#[test]
#[ignore = "needs rclone"]
fn renaming_loses_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let native = |name: &str| folder.path().join(name);
    let fs = with_habits(
        folder.path(),
        "",
        Habits {
            ignores_case: true,
            ..Habits::default()
        },
    );
    let path = |name: &str| VPath::root().resolve(name);
    // Files with the same size and time are not the same.
    let options = |mode| WriteOptions {
        meta: MetaChange {
            modified: Some(1_234_567_890_000),
            ..MetaChange::default()
        },
        ..WriteOptions::new(mode)
    };
    write(&*fs, "/one", b"one", options(WriteMode::CreateNew)).unwrap();
    write(&*fs, "/two", b"two", options(WriteMode::CreateNew)).unwrap();
    fs.rename(&path("one"), &path("two"), true).unwrap();
    assert_eq!(std::fs::read(native("two")).unwrap(), b"one");
    // Only the case changes.
    fs.rename(&path("two"), &path("TWO"), false).unwrap();
    let names = std::fs::read_dir(folder.path()).unwrap();
    let names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(names, ["TWO"]);

    // rclone knows folders by the names that they had.
    for name in ["a", "b", "b/in"] {
        std::fs::create_dir(native(name)).unwrap();
    }
    std::fs::write(native("a/x"), "x").unwrap();
    assert_eq!(fs.list(&path("a")).unwrap().len(), 1);
    let error = fs.rename(&path("a"), &path("b"), true).unwrap_err();
    assert_eq!(error.kind, ErrorKind::AlreadyExists);
    fs.rename(&path("a"), &path("b/in/c"), false).unwrap();
    fs.rename(&path("b"), &path("d"), false).unwrap();
    fs.create_dir(&path("a")).unwrap();
    assert_eq!(fs.list(&path("a")).unwrap(), []);
    fs.rename(&path("a"), &path("e"), false).unwrap();
    assert!(native("e").is_dir() && !native("a").exists() && !native("b").exists());
    assert_eq!(std::fs::read(native("d/in/c/x")).unwrap(), b"x");
    // A folder does not disappear in itself.
    fs.rename(&path("d"), &path("d/deeper"), false).unwrap_err();
    assert_eq!(std::fs::read(native("d/in/c/x")).unwrap(), b"x");
}

#[test]
#[ignore = "needs rclone"]
fn nobody_else_gets_in() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("secret"), "secret").unwrap();
    let remote = start();
    let address = remote.address.clone();
    let http = remote.http.clone();
    for (user, password) in [("", ""), ("ferro", ""), ("ferro", "wrong")] {
        for path in [
            "rc/noop",
            "core/version",
            "[cloud:]/secret",
            "config/get",
            "",
        ] {
            let request = http.request(reqwest::Method::POST, address.join(path).unwrap());
            let request = match user {
                "" => request,
                user => request.basic_auth(user, Some(password)),
            };
            let request = request.build().unwrap();
            let answer = http.wait(http.send(request, std::time::Duration::from_secs(10)));
            assert_eq!(answer.unwrap().status(), 401, "{path}");
        }
    }
    let version = remote.http.wait(remote.order("core/version", json!({})));
    assert!(version.unwrap()["version"].is_string());
}

/// Whether somebody listens there.
fn is_open(address: &str) -> bool {
    let address = address.trim_start_matches("http://").trim_end_matches('/');
    std::net::TcpStream::connect(address).is_ok()
}

#[test]
#[ignore = "needs rclone"]
fn it_ends_with_the_connection() {
    let remote = start();
    let address = remote.address.to_string();
    assert!(is_open(&address));
    drop(remote);
    assert!(!is_open(&address));
}

/// The name of a variable that makes the next test the program that ends.
const VICTIM: &str = "FERRO_TEST_VICTIM";

#[test]
#[ignore = "needs rclone"]
#[cfg(any(windows, target_os = "linux"))]
fn it_ends_when_the_program_crashes() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    if std::env::var_os(VICTIM).is_some() {
        let remote = start();
        // The other one waits for this, and stdout is where the tests write.
        eprintln!("address {}", remote.address);
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        std::process::abort();
    }
    let name = "tests::it_ends_when_the_program_crashes";
    let mut victim = Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--ignored", "--nocapture"])
        .env(VICTIM, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = BufReader::new(victim.stderr.take().unwrap()).lines();
    let mut lines = lines.map(std::result::Result::unwrap);
    let address = lines.find_map(|line| Some(line.strip_prefix("address ")?.to_owned()));
    let address = address.unwrap();
    assert!(is_open(&address));
    drop(victim.stdin.take());
    assert!(!victim.wait().unwrap().success());
    let until = Instant::now() + Duration::from_secs(10);
    while is_open(&address) {
        assert!(Instant::now() < until, "rclone is still there");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// As `crates/app/tests/large_files.rs` does it with the other servers. The large file is not
/// kept in the memory of this program.
#[test]
#[cfg(target_os = "linux")]
#[ignore = "needs rclone"]
fn large_files_need_little() {
    use usage::{Usage, Watch, size, write_log};
    let folder = tempfile::tempdir().unwrap();
    let fs = open(folder.path());
    let here = folder.path().join("here");
    write_log(&here, size());
    let options = WriteOptions {
        size: Some(size()),
        ..WriteOptions::new(WriteMode::Overwrite)
    };
    println!("\n{}", Usage::heading());
    // What arrives in the folder of the service is no temporary file.
    let check = |task: &str, arrives: u64, work: &mut dyn FnMut() -> u64| {
        let watch = Watch::begin(&std::env::temp_dir());
        assert_eq!(work(), size());
        let mut usage = watch.end();
        usage.temporary = usage.temporary.saturating_sub(arrives);
        println!("{}", usage.row(task));
        assert!(usage.memory < 100 << 20, "{} bytes", usage.memory);
        assert!(usage.temporary < 4 << 20, "{} bytes", usage.temporary);
    };
    check("rclone: copying there", size(), &mut || {
        let mut from = std::fs::File::open(&here).unwrap();
        let mut to = fs.open_write(&VPath::new("/there"), &options).unwrap();
        let count = std::io::copy(&mut from, &mut to).unwrap();
        to.finish().unwrap();
        count
    });
    check("rclone: copying back", 0, &mut || {
        let mut from = fs.open_read(&VPath::new("/there"), 0).unwrap();
        std::io::copy(&mut from, &mut std::io::sink()).unwrap()
    });
}
