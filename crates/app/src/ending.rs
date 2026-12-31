//! How the program has ended the last time, as far as it could not say so itself.
//!
//! A running program has a file for that, which is open all the time and gone after a usual
//! end. If there was no memory for something, the program ends at once: all it can do is to
//! write that into the file, for the next start. If the system or somebody else stops the
//! program, not even that is possible, but the file is still there.

use crate::{locks, settings::Storage};
use ferro_memory::Doing;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

/// The folder for these files, and how their names begin.
const FOLDER: &str = "running";
const START: &str = "running-";
/// The first line always has this length, so that it can be replaced.
const LINE: usize = 40;
/// Whoever has asked for too much memory without need goes on. Those who needed it are not
/// there anymore after so many milliseconds.
const SURVIVED: u64 = 2000;
/// Clocks are set right, so the time at which the computer was started is not always the same.
const TOLERANCE: i64 = 5 * 60 * 1000;

/// What the user should know about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// Somebody has stopped the program. That can have been the system, because there was no
    /// memory left.
    Stopped,
    /// There was no memory for so many bytes.
    NoMemory { bytes: u64, doing: Doing },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Running,
    /// The program ends itself, or the user's session is over.
    Closing,
    NoMemory {
        bytes: u64,
        doing: Doing,
    },
}

impl State {
    /// Needs no memory.
    fn line(self) -> [u8; LINE] {
        let mut line = [b' '; LINE];
        line[LINE - 1] = b'\n';
        let mut rest = &mut line[..LINE - 1];
        let _ = match self {
            State::Running => write!(rest, "running"),
            State::Closing => write!(rest, "closing"),
            State::NoMemory { bytes, doing } => write!(rest, "memory {bytes} {}", doing as u8),
        };
        line
    }

    fn parse(line: &str) -> Option<Self> {
        let mut words = line.split_whitespace();
        Some(match words.next()? {
            "running" => State::Running,
            "closing" => State::Closing,
            "memory" => {
                let bytes = words.next()?.parse().ok()?;
                let number: u8 = words.next()?.parse().ok()?;
                let mut all = Doing::ALL.into_iter();
                let doing = all.find(|doing| *doing as u8 == number);
                State::NoMemory {
                    bytes,
                    doing: doing.unwrap_or(Doing::Something),
                }
            }
            _ => return None,
        })
    }
}

/// The file of a running program.
struct Note {
    path: PathBuf,
    file: File,
    since: Instant,
    /// Milliseconds after `since` at which there was no memory, or 0.
    failed: AtomicU64,
}

impl Note {
    fn new(folder: &Path) -> io::Result<Self> {
        let (path, mut file) = locks::create(folder, START)?;
        file.write_all(&State::Running.line())?;
        if let Some(time) = system_start() {
            writeln!(file, "{time}")?;
        }
        Ok(Self {
            path,
            file,
            since: Instant::now(),
            failed: AtomicU64::new(0),
        })
    }

    /// Needs no memory, and can also be used while the system interrupts something.
    fn set(&self, state: State) {
        let line = state.line();
        // There is nobody to tell if this fails.
        #[cfg(unix)]
        let _ = std::os::unix::fs::FileExt::write_at(&self.file, &line, 0);
        #[cfg(windows)]
        let _ = std::os::windows::fs::FileExt::seek_write(&self.file, &line, 0);
    }

    fn age(&self) -> u64 {
        self.since.elapsed().as_millis() as u64
    }

    fn fails(&self, bytes: u64) {
        let doing = Doing::Something;
        self.set(State::NoMemory { bytes, doing });
        self.failed.store(self.age().max(1), Ordering::Relaxed);
        // On some systems, this can need memory.
        let doing = ferro_memory::likely();
        if doing != Doing::Something {
            self.set(State::NoMemory { bytes, doing });
        }
    }

    fn forget(&self, age: u64) {
        let failed = self.failed.load(Ordering::Relaxed);
        if failed > 0 && age > failed + SURVIVED {
            self.failed.store(0, Ordering::Relaxed);
            self.set(State::Running);
        }
    }

    fn close(&self) {
        // On Windows, it can still be there until nobody has it open.
        self.set(State::Closing);
        if let Err(error) = fs::remove_file(&self.path) {
            log::warn!("cannot remove the note about the running program: {error}");
        }
    }
}

static NOTE: OnceLock<Note> = OnceLock::new();

/// Remembers from now on that the program runs. Belongs into the thread with the window.
pub fn begin(storage: &Storage) {
    let Some(folder) = storage.folder() else {
        return;
    };
    match Note::new(&folder.join(FOLDER)) {
        Ok(note) => {
            if NOTE.set(note).is_ok() {
                // SAFETY: this works at any time, and what needs memory comes last.
                unsafe { ferro_memory::watch(missing) };
                system::watch_end();
            }
        }
        Err(error) => log::warn!("nobody will know if the program ends suddenly: {error}"),
    }
}

unsafe extern "C" fn missing(bytes: u64) {
    if let Some(note) = NOTE.get() {
        note.fails(bytes);
    }
}

/// The program still runs, so it did not need the memory that it did not get.
pub fn forget() {
    if let Some(note) = NOTE.get() {
        note.forget(note.age());
    }
}

/// The program ends as usual.
pub fn close() {
    if let Some(note) = NOTE.get() {
        note.close();
    }
}

/// How programs have ended since the last call, if the user should know that.
pub fn take(storage: &Storage) -> Option<Ending> {
    look(&storage.folder()?.join(FOLDER), system_start())
}

fn look(folder: &Path, started: Option<i64>) -> Option<Ending> {
    let mut found = None;
    for (path, mut file) in locks::left(folder, START) {
        if NOTE.get().is_some_and(|note| note.path == path) {
            continue;
        }
        let mut text = String::new();
        let _ = file.read_to_string(&mut text);
        let mut lines = text.lines();
        let state = lines.next().and_then(State::parse);
        let since = lines.next().and_then(|line| line.parse::<i64>().ok());
        let is_same_start = since.zip(started).is_none_or(|(before, now)| {
            // Everything ends with the computer, whatever the reason was.
            before.abs_diff(now) < TOLERANCE as u64
        });
        match state {
            Some(State::NoMemory { bytes, doing }) => {
                found = Some(Ending::NoMemory { bytes, doing });
            }
            Some(State::Running) if is_same_start => {
                found = found.or(Some(Ending::Stopped));
            }
            _ => {}
        }
        drop(file);
        if let Err(error) = fs::remove_file(&path) {
            log::warn!("cannot remove the note about a program that has ended: {error}");
        }
    }
    found
}

/// When the computer was started, in milliseconds since the Unix epoch.
fn system_start() -> Option<i64> {
    Some(locks::now() - system::up_time()?)
}

#[cfg(target_os = "linux")]
mod system {
    use super::{NOTE, State};
    use libc::{SIG_DFL, SIG_ERR, SIGHUP, SIGINT, SIGTERM, c_int};

    /// How long the system has been running, in milliseconds.
    pub fn up_time() -> Option<i64> {
        let text = std::fs::read_to_string("/proc/uptime").ok()?;
        let seconds: f64 = text.split_whitespace().next()?.parse().ok()?;
        Some((seconds * 1000.0) as i64)
    }

    /// Notices when somebody asks the program to end. The system does that when it shuts
    /// down. Also when a library ends the program, as the one for X11 does if there is no
    /// screen anymore.
    pub fn watch_end() {
        for signal in [SIGHUP, SIGINT, SIGTERM] {
            // SAFETY: the function only does what is allowed at any time.
            unsafe {
                let before = libc::signal(signal, end as extern "C" fn(c_int) as usize);
                // Others may want to have it ignored.
                if before != SIG_DFL && before != SIG_ERR {
                    libc::signal(signal, before);
                }
            }
        }
        // SAFETY: as above.
        unsafe { libc::atexit(exit) };
    }

    extern "C" fn end(signal: c_int) {
        exit();
        // SAFETY: both can be used here. The program ends as soon as this returns.
        unsafe {
            libc::signal(signal, SIG_DFL);
            libc::raise(signal);
        }
    }

    extern "C" fn exit() {
        if let Some(note) = NOTE.get() {
            note.set(State::Closing);
        }
    }
}

#[cfg(windows)]
mod system {
    use super::{NOTE, State};
    use windows_sys::Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        System::{SystemInformation::GetTickCount64, Threading::GetCurrentThreadId},
        UI::WindowsAndMessaging::{
            CWPSTRUCT, CallNextHookEx, SetWindowsHookExW, WH_CALLWNDPROC, WM_ENDSESSION,
        },
    };

    /// How long the system has been running, in milliseconds.
    pub fn up_time() -> Option<i64> {
        // SAFETY: this only returns a number.
        i64::try_from(unsafe { GetTickCount64() }).ok()
    }

    /// Notices when the windows of this thread get to know that the user signs out, or shuts
    /// down the computer. The system ends the program after that.
    pub fn watch_end() {
        // SAFETY: the function fits, and exists as long as the program.
        let hook = unsafe {
            SetWindowsHookExW(
                WH_CALLWNDPROC,
                Some(look),
                std::ptr::null_mut(),
                GetCurrentThreadId(),
            )
        };
        if hook.is_null() {
            log::warn!("cannot notice the end of the session");
        }
    }

    unsafe extern "system" fn look(code: i32, wide: WPARAM, long: LPARAM) -> LRESULT {
        if code >= 0 {
            // SAFETY: that is what the system passes.
            let message = unsafe { &*(long as *const CWPSTRUCT) };
            // Without the number, somebody was against it.
            if message.message == WM_ENDSESSION
                && message.wParam != 0
                && let Some(note) = NOTE.get()
            {
                note.set(State::Closing);
            }
        }
        // SAFETY: the same values, for whoever else wants to know.
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wide, long) }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod system {
    pub fn up_time() -> Option<i64> {
        None
    }

    pub fn watch_end() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_have_the_same_length_and_are_understood() {
        let bytes = u64::MAX;
        let missing = Doing::ALL.map(|doing| State::NoMemory { bytes, doing });
        for state in [State::Running, State::Closing].into_iter().chain(missing) {
            let line = String::from_utf8(state.line().to_vec()).unwrap();
            assert!(
                line.ends_with('\n') && line.lines().count() == 1,
                "{line:?}"
            );
            assert_eq!(State::parse(&line), Some(state));
        }
        let unknown = State::NoMemory {
            bytes: 5,
            doing: Doing::Something,
        };
        assert_eq!(State::parse("memory 5 200"), Some(unknown));
        for line in ["", "memory", "memory x 1", "memory 5", "other"] {
            assert_eq!(State::parse(line), None, "{line}");
        }
    }

    #[test]
    fn the_next_start_knows_how_it_ended() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().join("running");
        let start = system_start();
        assert!(start.is_some_and(|start| start < locks::now()) || cfg!(target_os = "macos"));
        let begin = || Note::new(&folder).unwrap();
        let look = || super::look(&folder, start);
        assert_eq!(look(), None);

        // A usual end, and one that is not over yet.
        let note = begin();
        assert_eq!(look(), None, "it still runs");
        note.close();
        drop(note);
        assert_eq!(folder.read_dir().unwrap().count(), 0);

        drop(begin());
        assert_eq!(look(), Some(Ending::Stopped));
        assert_eq!(look(), None, "once is enough");

        // The computer was started since.
        drop(begin());
        let later = start.map(|start| start + 2 * TOLERANCE);
        assert_eq!(super::look(&folder, later), None);
        assert_eq!(folder.read_dir().unwrap().count(), 0);

        let note = begin();
        note.set(State::Closing);
        drop(note);
        assert_eq!(look(), None);

        // Something else is not our business.
        fs::write(folder.join("running-1.txt"), "?").unwrap();
        fs::write(folder.join("other.txt"), "running").unwrap();
        assert_eq!(look(), None);
        assert_eq!(folder.read_dir().unwrap().count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn the_end_of_the_session_is_not_sudden() {
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, SendMessageW, WM_ENDSESSION,
        };

        let folder = tempfile::tempdir().unwrap();
        begin(&Storage::new(folder.path().to_owned()));
        let note = NOTE.get().unwrap();
        // Nobody else could read it. Wine reports an error although it works.
        let _ = note.file.unlock();
        let line = || {
            fs::read_to_string(&note.path)
                .unwrap()
                .lines()
                .next()
                .map(State::parse)
        };
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: the name of the class ends with a zero, and the rest is not needed.
        let window = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                null(),
                0,
                0,
                0,
                10,
                10,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        assert!(!window.is_null());
        // SAFETY: the window belongs to this thread.
        let tell = |is_over| unsafe { SendMessageW(window, WM_ENDSESSION, is_over, 0) };
        // Somebody was against it.
        tell(0);
        assert_eq!(line(), Some(Some(State::Running)));
        tell(1);
        assert_eq!(line(), Some(Some(State::Closing)));
        // SAFETY: as above.
        unsafe { DestroyWindow(window) };
    }

    #[test]
    fn missing_memory_matters_only_at_the_end() {
        let folder = tempfile::tempdir().unwrap();
        let begin = || Note::new(folder.path()).unwrap();
        let look = |started| super::look(folder.path(), started);
        let note = begin();
        let busy = ferro_memory::doing(Doing::Packing);
        note.fails(3 << 30);
        note.fails(5 << 20);
        drop((busy, note, begin()));
        let ending = Ending::NoMemory {
            bytes: 5 << 20,
            doing: Doing::Packing,
        };
        // It explains the end also if the computer was started since.
        assert_eq!(look(Some(0)), Some(ending));

        let note = begin();
        note.fails(1);
        let failed = note.failed.load(Ordering::Relaxed);
        note.forget(failed + SURVIVED);
        assert!(note.failed.load(Ordering::Relaxed) > 0);
        note.forget(failed + SURVIVED + 1);
        drop(note);
        assert_eq!(look(system_start()), Some(Ending::Stopped));
    }
}
