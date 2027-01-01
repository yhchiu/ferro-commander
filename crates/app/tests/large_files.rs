//! What the program needs for large files: each task is done by a program of its own, which
//! tells how much memory, room for temporary files and network it took. The limits are the
//! same for all sizes. `scripts/large-files-tests.sh` does this with files of 5 GB.

#![cfg(target_os = "linux")]

mod common;
#[path = "common/usage.rs"]
mod usage;

use common::{CTRL, SHIFT, Window, player::Player};
use egui::Key;
use ferro_app::archives::Archives;
use ferro_core::{
    Location, checksum, diff, duplicates,
    jobs::*,
    search,
    steady::{Steady, WAITS},
    sync::{self, Pair},
};
use ferro_net::service::Service;
use ferro_plugin::{ConnectRequest, FileMode, User, host::LoadedPlugin};
use ferro_vfs::*;
use std::{
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    thread::sleep,
    time::{Duration, Instant},
};
use usage::{LAST, Usage, Watch, size, write_log};

#[global_allocator]
static MEMORY: ferro_memory::Watched = ferro_memory::Watched;

const MB: u64 = 1 << 20;
/// What the program that does a task has to know.
const TASK: &str = "FERRO_TEST_TASK";
const FOLDER: &str = "FERRO_TEST_FOLDER";
/// The files that are always there, and where that program puts what it needed.
const LOG: &str = "log.txt";
const RESULT: &str = "result";

/// The most that a task may need. The memory is that of the whole program in MiB, the rest
/// are parts of the large file.
struct Most {
    memory: u64,
    temporary: f64,
    network: f64,
}

/// The program needs about 30 MiB for its window, and some for what it reads and writes.
/// Whoever keeps a whole file needs much more, even if it is a small one.
const LITTLE: Most = Most {
    memory: 128,
    temporary: 0.0,
    network: 0.0,
};

struct Task {
    name: String,
    most: Most,
    /// Gets everything ready, which does not count.
    prepare: Box<dyn Fn(&Files) -> Work>,
}

type Work = Box<dyn FnOnce()>;
/// Each group begins with nothing but the large file.
type Groups = Vec<Vec<Task>>;

fn task(name: &str, most: Most, prepare: impl Fn(&Files) -> Work + 'static) -> Task {
    Task {
        name: name.to_owned(),
        most,
        prepare: Box::new(prepare),
    }
}

impl Task {
    /// Tells what was too much.
    fn check(&self, used: &Usage) -> Vec<String> {
        // Settings, lists of files and the like take a little of everything.
        let part = |part: f64| (size() as f64 * part) as u64 / MB + 4;
        let all = [
            ("memory", used.memory, self.most.memory),
            ("temporary files", used.temporary, part(self.most.temporary)),
            ("network", used.network, part(self.most.network)),
        ];
        let too_much = all.into_iter().filter_map(|(what, used, most)| {
            let used = used / MB;
            let name = &self.name;
            (used > most).then(|| format!("{name}: {used} MiB of {what}, not {most} MiB"))
        });
        too_much.collect()
    }
}

/// The files of all tasks. What one leaves can be used by others of the same group.
struct Files(PathBuf);

impl Files {
    fn native(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn here(&self, name: &str) -> Location {
        let path = LocalFs::from_native(&self.0).resolve(name);
        Location::new(Arc::new(LocalFs), path)
    }

    fn folder(&self, name: &str) -> Location {
        fs::create_dir_all(self.native(name)).unwrap();
        self.here(name)
    }

    /// A folder with a file that has the same contents.
    fn copy(&self) -> Location {
        if !self.native("copy").join(LOG).exists() {
            self.leave_to_another("copying and comparing with the original");
        }
        self.here("copy")
    }

    /// The large file in an archive.
    fn archive(&self, ending: &str) -> Location {
        let name = format!("log.{ending}");
        if !self.native(&name).exists() {
            self.leave_to_another(&format!("{ending}: making it"));
        }
        self.here(&name)
    }

    /// Does a task that others need first, if it was not among those that were wanted. This
    /// program would keep some of the memory for that.
    fn leave_to_another(&self, task: &str) {
        let program = program(task, self).status();
        assert!(program.unwrap().success(), "{task}");
    }

    /// Removes what nobody needs anymore.
    fn clean(&self, is_end_of_group: bool) {
        for entry in fs::read_dir(&self.0).unwrap() {
            let (path, name) = entry.map(|it| (it.path(), it.file_name())).unwrap();
            if path.is_dir() && (is_end_of_group || name != "copy") {
                fs::remove_dir_all(path).unwrap();
            } else if path.is_file() && is_end_of_group && name != LOG {
                fs::remove_file(path).unwrap();
            }
        }
    }
}

fn plugin(name: &str) -> Arc<LoadedPlugin> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let program = std::env::current_exe().unwrap();
    let name = format!("{DLL_PREFIX}ferro_plugin_{name}{DLL_SUFFIX}");
    // SAFETY: the library was built from this repository.
    unsafe { LoadedPlugin::load(&program.with_file_name(name)) }.unwrap()
}

fn archives() -> Archives {
    let mut archives = Archives::new(&egui::Context::default(), common::temporary());
    archives.set_plugins(vec![plugin("archive")]);
    archives
}

// --- What is done ---

/// Does a job that has no reason to ask anything.
fn run(action: Action) -> Job {
    let job = Job::start(action, &Queue::new(1), || {});
    loop {
        let snapshot = job.snapshot();
        if let Some(question) = snapshot.question {
            panic!("{question:?}");
        }
        if snapshot.state.is_over() {
            assert_eq!(snapshot.state, State::Finished);
            assert_eq!(snapshot.progress.skipped, 0);
            let problems = job.problems();
            assert!(problems.is_empty(), "{problems:?}");
            return job;
        }
        sleep(Duration::from_millis(10));
    }
}

fn copy(from: Location, to: Location, verify: bool) {
    let options = CopyOptions {
        verify,
        // A server still has what an earlier test did not get to remove.
        overwrite: true,
        ..CopyOptions::default()
    };
    run(Action::Copy(Transfer {
        from: from.fs,
        items: vec![from.path],
        to,
        new_name: None,
        options,
    }));
}

fn pack(files: &Files, ending: &str) {
    let kinds = archives().creatable();
    let mut kinds = kinds.iter();
    let kind = kinds.find(|kind| kind.ending() == ending).unwrap();
    let file = files.here(&format!("log.{ending}"));
    // More takes minutes for a 7z, and up to 1.5 GiB of memory on a computer with many
    // processors, no matter how large the files are.
    let values = [("level".to_owned(), "fast".to_owned())].into();
    let top = Archives::create(&file, kind, values, FileMode::Create).unwrap();
    copy(files.here(LOG), top, false);
}

fn extract(top: Location, to: Location) {
    let file = to.child(LOG);
    let packages = vec![Package { top, folder: None }];
    let options = CopyOptions::default();
    run(Action::Extract {
        packages,
        to,
        options,
    });
    assert_eq!(file.fs.stat(&file.path).unwrap().size, size());
}

/// Draws until a condition is met, for as long as it takes.
fn draw(window: &mut Window, mut condition: impl FnMut(&mut Window) -> bool) {
    while !condition(window) {
        window.step();
        sleep(Duration::from_millis(5));
    }
    window.step();
}

/// A window with the folder that has the large files.
fn window(files: &Files) -> Window {
    let mut window = Window::new(&[]);
    window.press_with(CTRL, Key::L);
    window.type_text(files.0.to_str().unwrap());
    window.press(Key::Enter);
    window.settle();
    window
}

fn open_archive(window: &mut Window, name: &str) {
    window.select(name);
    window.press(Key::Enter);
    window.settle();
    window.select(LOG);
}

/// Goes to the end of a text, from there back and to the start, and searches all of it.
fn look_around(window: &mut Window) {
    const FIRST: &str = "000000-00000 ";
    let is_shown = |text: &'static str| {
        move |window: &mut Window| window.drawn().iter().any(|(row, _)| row.contains(text))
    };
    window.queue(Key::F3);
    draw(window, is_shown(FIRST));
    for _ in 0..2 {
        window.queue(Key::End);
        draw(window, is_shown(LAST));
        for _ in 0..3 {
            window.queue(Key::PageUp);
            window.step();
        }
        window.queue(Key::Home);
        draw(window, is_shown(FIRST));
    }
    window.press_with(CTRL, Key::F);
    // Not all of it, as the field shows that too.
    window.type_text(&LAST[1..]);
    window.queue(Key::Enter);
    draw(window, is_shown(LAST));
}

// --- The tasks ---

fn on_this_computer() -> Groups {
    vec![
        splitting(),
        whole_files(),
        archive("zip", 0, 0.0),
        archive("tar.gz", 0, 0.0),
        // What is in it can only be unpacked from the beginning. Whoever goes back in it
        // again and again gets a file with what was unpacked.
        archive("7z", 32, 1.0),
        texts(),
    ]
}

fn splitting() -> Vec<Task> {
    vec![task(
        "splitting a file and putting it together",
        LITTLE,
        |files| {
            let (log, parts) = (files.here(LOG), files.folder("parts"));
            let (whole, part) = (files.folder("whole"), size() / 4 + 1);
            let first = files.here("parts/log.txt.001");
            let end = files.native("whole").join(LOG);
            Box::new(move || {
                run(Action::Split {
                    fs: log.fs,
                    items: vec![log.path],
                    to: parts,
                    part,
                    with_notes: true,
                });
                run(Action::Combine {
                    fs: first.fs,
                    items: vec![first.path],
                    to: whole,
                });
                assert_eq!(fs::metadata(end).unwrap().len(), size());
            })
        },
    )]
}

fn whole_files() -> Vec<Task> {
    let same = |files: &Files, folder: &str, name: &str| {
        let place = files.folder(folder);
        fs::hard_link(files.native(LOG), files.native(folder).join(name)).unwrap();
        place
    };
    vec![
        task("copying and comparing with the original", LITTLE, |files| {
            let (log, to) = (files.here(LOG), files.folder("copy"));
            Box::new(move || copy(log, to, true))
        }),
        task("checksums", LITTLE, |files| {
            let log = files.here(LOG);
            Box::new(move || {
                let job = run(Action::Sum {
                    fs: log.fs,
                    items: vec![log.path],
                    kind: checksum::Kind::Sha256,
                    save: Save::Nowhere,
                });
                assert_eq!(job.sums().len(), 1);
            })
        }),
        task("searching in files", LITTLE, |files| {
            let place = files.copy();
            Box::new(move || {
                let query = search::Query {
                    text: Some(search::Needle::new(LAST, true)),
                    ..search::Query::default()
                };
                let search = search::Search::start(place, query, None, || {});
                while !search.status().over {
                    sleep(Duration::from_millis(10));
                }
                assert_eq!(search.take().len(), 1);
            })
        }),
        task("finding duplicates", LITTLE, move |files| {
            let place = same(files, "duplicates", "1");
            files.copy();
            let other = files.native("copy").join(LOG);
            fs::hard_link(other, files.native("duplicates/2")).unwrap();
            Box::new(move || {
                let search = duplicates::Search::start(place, Default::default(), || {});
                while !search.status().over {
                    sleep(Duration::from_millis(10));
                }
                let found = search.take();
                assert!(found.len() == 1 && found[0].copies.len() == 2);
            })
        }),
        task("synchronising by contents", LITTLE, move |files| {
            let places = Pair::new(files.copy(), same(files, "other", LOG));
            Box::new(move || {
                let rules = sync::Rules {
                    by_content: true,
                    names: Default::default(),
                    hidden: true,
                };
                let comparison = sync::Comparison::start(places, rules, || {});
                let plan = loop {
                    if let Some(plan) = comparison.take() {
                        break plan.unwrap();
                    }
                    sleep(Duration::from_millis(10));
                };
                let relations = plan.items().iter().map(|item| &item.relation);
                let relations: Vec<_> = relations.collect();
                let is_same = matches!(relations[..], [sync::Relation::Same]);
                assert!(is_same, "{relations:?}");
            })
        }),
        task("comparing bytes", LITTLE, |files| {
            let places = Pair::new(files.here(LOG), files.copy().child(LOG));
            Box::new(move || {
                let sizes = Pair::new(size(), size());
                let search = diff::Search::start(places, sizes, || {});
                while !search.is_over() {
                    sleep(Duration::from_millis(10));
                }
                let runs = search.runs();
                assert!(runs.runs.is_empty() && runs.error.is_none());
                assert_eq!(runs.compared, size());
            })
        }),
        task("looking at a text", LITTLE, |files| {
            let mut window = window(files);
            window.select(LOG);
            Box::new(move || {
                look_around(&mut window);
                // All bytes of it.
                window.press(Key::Num2);
                window.press(Key::End);
            })
        }),
    ]
}

/// `threads` is how many can pack it at once, if each needs much memory. `kept` is how much
/// of the unpacked file is kept.
fn archive(ending: &'static str, threads: u64, kept: f64) -> Vec<Task> {
    let name = |what: &str| format!("{ending}: {what}");
    // Each thread looks for what was there before in the last megabyte.
    let to_pack = Most {
        memory: LITTLE.memory + 12 * threads,
        ..LITTLE
    };
    let to_look = Most {
        temporary: kept,
        ..LITTLE
    };
    vec![
        task(&name("making it"), to_pack, move |files| {
            let files = Files(files.0.clone());
            Box::new(move || pack(&files, ending))
        }),
        task(&name("testing it"), LITTLE, move |files| {
            let top = archives().contents(files.archive(ending));
            Box::new(move || {
                run(Action::Check(vec![top]));
            })
        }),
        task(&name("extracting it"), LITTLE, move |files| {
            let top = archives().contents(files.archive(ending));
            let to = files.folder("extracted");
            Box::new(move || extract(top, to))
        }),
        task(&name("looking at a text in it"), to_look, move |files| {
            let archive = files.archive(ending).path;
            let mut window = window(files);
            open_archive(&mut window, archive.name().unwrap());
            Box::new(move || look_around(&mut window))
        }),
    ]
}

/// The largest ones that can be used in the same way as small ones.
fn texts() -> Vec<Task> {
    // For both texts, and for what is known about each of their lines.
    let both = Most {
        memory: 400,
        ..LITTLE
    };
    vec![
        task("looking at 32 MB of empty lines", LITTLE, |files| {
            fs::write(files.native("empty.txt"), "\n".repeat(32 << 20)).unwrap();
            let mut window = window(files);
            window.select("empty.txt");
            Box::new(move || {
                window.queue(Key::F3);
                draw(&mut window, |w| w.text().contains("33554433 lines"));
                window.press(Key::End);
            })
        }),
        task("comparing two different texts of 32 MB", both, |_| {
            let window = Window::new(&[]);
            for (side, seed) in [("left", 3), ("right", 4)] {
                let mut text = String::new();
                let mut state: u64 = seed;
                while text.len() < (32 << 20) - 100 {
                    state = state
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1);
                    let number = (state >> 33) % (100_000 * seed);
                    writeln!(text, "line {number} of a text like many others").unwrap();
                }
                fs::write(window.path(side).join("a.txt"), text).unwrap();
            }
            let mut window = window.restart_with(["left", "right"]);
            window.select("a.txt");
            Box::new(move || {
                window.queue_with(SHIFT, Key::F3);
                draw(&mut window, |window| {
                    let text = window.text();
                    text.contains("differences") && !text.contains("so far")
                });
                assert!(window.has("Ignore case"), "compared byte by byte");
            })
        }),
    ]
}

// --- The same with servers ---

/// Name, port and folder of the servers in `scripts/test-servers`.
const SERVERS: [(&str, u16, &str); 6] = [
    ("smb", 4455, "/files"),
    ("ftp", 2121, ""),
    ("sftp", 2242, ""),
    ("nfs", 20490, "/open"),
    ("webdav", 8480, ""),
    ("s3", 7070, "/files"),
];

/// Trusts every server.
struct Trusting;

impl User for Trusting {
    fn ask(&self, _: &ferro_plugin::Question) -> Result<ferro_plugin::Answer> {
        Ok(ferro_plugin::Answer::default())
    }
}

/// A folder of its own on a server.
fn connect(name: &str, port: u16, folder: &str) -> Location {
    let mut request = ConnectRequest::default();
    let port = port.to_string();
    let host = match name {
        "webdav" => "http://127.0.0.1/dav",
        "s3" => "http://127.0.0.1",
        _ => "127.0.0.1",
    };
    for (key, value) in [
        ("host", host),
        ("port", &*port),
        ("user", "tester"),
        ("password", "not-a-secret"),
        ("security", "none"),
        ("version", "4.1"),
    ] {
        request.values.insert(key.into(), value.into());
    }
    let fs = plugin(name).connect(&request, &Trusting).unwrap();
    let folder = fs.home().resolve(folder).child("large-files");
    if fs.stat(&folder).is_err() {
        fs.create_dir(&folder).unwrap();
    }
    Location::new(fs, folder)
}

fn on_servers() -> Groups {
    let copying = SERVERS.map(|(name, port, folder)| copying(name, port, folder));
    copying.into_iter().chain([zip_on_server()]).collect()
}

fn copying(name: &'static str, port: u16, folder: &'static str) -> Vec<Task> {
    let once = || Most {
        network: 1.1,
        ..LITTLE
    };
    // For each place, the server sends some MiB that nobody takes anymore. That is the same for
    // all sizes.
    let little = || Most {
        network: 40.0 * MB as f64 / size() as f64,
        ..LITTLE
    };
    let on_server = move |files: &Files| {
        let there = connect(name, port, folder);
        let file = there.child(LOG);
        if file.fs.stat(&file.path).is_err() {
            copy(files.here(LOG), there, false);
        }
        file
    };
    vec![
        task(&format!("{name}: copying there"), once(), move |files| {
            let (log, to) = (files.here(LOG), connect(name, port, folder));
            Box::new(move || copy(log, to, false))
        }),
        task(
            &format!("{name}: playing it there"),
            little(),
            move |files| {
                let (file, log) = (on_server(files), files.native(LOG));
                Box::new(move || play(&file, &log))
            },
        ),
        task(&format!("{name}: copying back"), once(), move |files| {
            let (file, back) = (on_server(files), files.folder("back"));
            Box::new(move || {
                copy(file.clone(), back, false);
                file.fs.remove_file(&file.path).unwrap();
            })
        }),
    ]
}

/// The start and two other places, as players do it that somebody lets go somewhere else. They
/// ask for everything up to the end, and close the connection when they have enough.
fn play(film: &Location, same: &Path) {
    use std::os::unix::fs::FileExt;
    const PART: usize = MB as usize;
    let same = fs::File::open(same).unwrap();
    let steady = Steady::new(film.clone(), &film.fs.stat(&film.path).unwrap(), WAITS);
    let service = Service::start(|| {}).unwrap();
    let offered = service.offer("film.mkv", size(), Box::new(steady.opener()));
    let offered = offered.unwrap();
    for from in [0, size() / 3, size() - MB] {
        let mut player = Player::start(offered.address(), from).unwrap();
        let mut expected = vec![0; PART];
        same.read_exact_at(&mut expected, from).unwrap();
        assert!(player.take(PART).unwrap() == expected, "from {from}");
    }
    assert!(offered.take_failure().is_none());
}

fn zip_on_server() -> Vec<Task> {
    const ZIP: &str = "log.zip";
    let zip = |files: &Files| {
        let (name, port, folder) = SERVERS[0];
        let there = connect(name, port, folder);
        let file = there.child(ZIP);
        if file.fs.stat(&file.path).is_err() {
            copy(files.archive("zip"), there, false);
            fs::remove_file(files.native(ZIP)).unwrap();
        }
        file
    };
    // The archive is less than half as large as the file in it.
    let times = |times: f64| Most {
        network: times / 2.0,
        ..LITTLE
    };
    vec![
        task("smb: extracting a zip there", times(1.0), move |files| {
            let top = archives().contents(zip(files));
            let to = files.folder("extracted");
            Box::new(move || extract(top, to))
        }),
        // Once to get to the end, and once to search. Everything else needs nearly nothing.
        task("smb: looking at a zip there", times(2.2), move |files| {
            zip(files);
            let mut window = Window::new(&[]);
            window.press_with(CTRL, Key::L);
            window.type_text("smb://tester@127.0.0.1:4455/files/large-files");
            window.press(Key::Enter);
            window.press(Key::Enter);
            window.type_text("not-a-secret");
            window.press(Key::Enter);
            window.wait("the connection", |window| window.has(ZIP));
            window.settle();
            open_archive(&mut window, ZIP);
            Box::new(move || look_around(&mut window))
        }),
    ]
}

// --- Measuring ---

/// What the programs for the tasks do.
#[test]
#[ignore = "a part of the other tests"]
fn one_task() {
    let Ok(name) = std::env::var(TASK) else {
        return;
    };
    let files = Files(std::env::var_os(FOLDER).unwrap().into());
    let mut tasks = on_this_computer().into_iter().chain(on_servers()).flatten();
    let task = tasks.find(|task| task.name == name).unwrap();
    let work = (task.prepare)(&files);
    let watch = Watch::begin(&std::env::temp_dir());
    work();
    let Usage {
        memory,
        others,
        temporary,
        network,
        seconds,
    } = watch.end();
    let result = format!("{memory} {others} {temporary} {network} {seconds}");
    fs::write(files.native(RESULT), result).unwrap();
}

/// This program, but for one task.
fn program(task: &str, files: &Files) -> Command {
    let mut program = Command::new(std::env::current_exe().unwrap());
    program.args(["--ignored", "--exact", "one_task", "--nocapture"]);
    program.env(TASK, task).env(FOLDER, &files.0);
    program
}

fn in_own_program(task: &str, files: &Files) -> std::result::Result<Usage, String> {
    let temporary = files.folder("temporary").path;
    let output_file = files.native("output");
    let output = fs::File::create(&output_file).unwrap();
    let mut program = program(task, files)
        .env("TMPDIR", LocalFs.native_path(&temporary).unwrap())
        .stdout(output.try_clone().unwrap())
        .stderr(output)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let longest = Duration::from_secs(120 + size() / MB / 4);
    let status = loop {
        if let Some(status) = program.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > longest {
            program.kill().unwrap();
            program.wait().unwrap();
            return Err(format!("not done after {longest:?}"));
        }
        sleep(Duration::from_millis(20));
    };
    if !status.success() {
        let output = fs::read_to_string(&output_file).unwrap();
        return Err(format!("{status}\n{output}"));
    }
    let numbers = fs::read_to_string(files.native(RESULT)).unwrap();
    let numbers: Vec<f64> = numbers.split(' ').map(|it| it.parse().unwrap()).collect();
    let [memory, others, temporary, network, seconds] = numbers[..] else {
        panic!("{numbers:?}");
    };
    Ok(Usage {
        memory: memory as u64,
        others: others as u64,
        temporary: temporary as u64,
        network: network as u64,
        seconds,
    })
}

/// Does all tasks one after the other. `FERRO_TEST_ONLY` is a part of the names of those
/// that are wanted.
fn measure(mut groups: Groups) {
    let only = std::env::var("FERRO_TEST_ONLY").unwrap_or_default();
    for tasks in &mut groups {
        tasks.retain(|task| task.name.contains(&only));
    }
    groups.retain(|tasks| !tasks.is_empty());
    if groups.is_empty() {
        return;
    }
    let folder = tempfile::Builder::new().prefix("large").tempdir().unwrap();
    let files = Files(folder.path().to_owned());
    write_log(&files.native(LOG), size());
    println!("\n{}", Usage::heading());
    let mut problems = Vec::new();
    for tasks in groups {
        for task in tasks {
            match in_own_program(&task.name, &files) {
                Ok(used) => {
                    println!("{}", used.row(&task.name));
                    problems.extend(task.check(&used));
                }
                Err(problem) => problems.push(format!("{}: {problem}", task.name)),
            }
            files.clean(false);
        }
        files.clean(true);
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn large_files_need_little() {
    measure(on_this_computer());
}

#[test]
#[ignore = "needs servers"]
fn large_files_on_servers_need_little() {
    measure(on_servers());
}
