//! Other programs and the desktop.

use std::{
    ffi::{OsStr, OsString},
    io,
    path::Path,
    process::{Child, Command},
};

/// Starts a program that outlives this one.
#[cfg(not(windows))]
fn launch(command: &mut Command) -> io::Result<()> {
    use std::process::Stdio;
    let command = command.stdin(Stdio::null());
    let child = command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    reap(child);
    Ok(())
}

/// Starts a program that outlives this one. If it belongs into a console, it gets
/// one of its own.
#[cfg(windows)]
fn launch(command: &mut Command) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x10;
    reap(command.creation_flags(CREATE_NEW_CONSOLE).spawn()?);
    Ok(())
}

/// Lets the system forget the program when it ends.
fn reap(mut child: Child) {
    std::thread::spawn(move || child.wait());
}

/// Whether the windows of this program are on Wayland, and not on X11. This is how the library
/// for windows decides between both.
#[cfg(target_os = "linux")]
pub fn is_wayland() -> bool {
    let is_set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
        .into_iter()
        .any(is_set)
}

/// Protects a file from being changed by mistake.
pub fn prevent_changes(path: &Path) {
    let result = path.metadata().and_then(|found| {
        let mut permissions = found.permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(path, permissions)
    });
    if let Err(error) = result {
        log::info!("{}: {error}", path.display());
    }
}

/// Whether a program has this file open, as far as the system tells. Windows only tells when
/// somebody removes it.
pub fn is_open(path: &Path) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    let Ok(path) = path.canonicalize() else {
        return false;
    };
    let entries = |folder: &Path| std::fs::read_dir(folder).into_iter().flatten().flatten();
    // Everything else in this folder does not have files.
    entries(Path::new("/proc")).any(|process| {
        let mut files = entries(&process.path().join("fd"));
        files.any(|file| std::fs::read_link(file.path()).is_ok_and(|open| open == path))
    })
}

/// Windows does not remove files that cannot be changed.
#[cfg(windows)]
pub fn allow_changes(path: &Path) {
    if let Ok(found) = path.metadata() {
        let mut permissions = found.permissions();
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "this is only about Windows"
        )]
        permissions.set_readonly(false);
        let _ = std::fs::set_permissions(path, permissions);
    }
}

/// Whether new files are possible in a folder, as far as it can be told without trying.
pub fn is_writable(folder: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let Ok(folder) = CString::new(folder.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: the text is NUL-terminated.
        unsafe { libc::access(folder.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
    }
    #[cfg(not(unix))]
    folder.is_dir()
}

/// Opens a file with the program that the desktop has for it.
pub fn open(path: &Path) -> io::Result<()> {
    let root = if cfg!(windows) { path } else { Path::new("/") };
    open_in(path.as_os_str(), path.parent().unwrap_or(root))
}

/// How long after a click another one makes it a double click, in seconds.
pub fn double_click_time() -> f64 {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
        // SAFETY: only reads a setting.
        f64::from(unsafe { GetDoubleClickTime() }) / 1000.0
    }
    // Each desktop has its own setting for it.
    #[cfg(not(windows))]
    0.5
}

/// Opens a page in the browser.
pub fn browse(address: &str) -> io::Result<()> {
    open_in(OsStr::new(address), &std::env::temp_dir())
}

/// Opens a file or an address. Whatever that starts is in the folder.
#[cfg(windows)]
fn open_in(target: &OsStr, folder: &Path) -> io::Result<()> {
    ask_shell(target, OsStr::new(""), Some(folder))
}

/// The same for other systems.
#[cfg(not(windows))]
fn open_in(target: &OsStr, folder: &Path) -> io::Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    launch(Command::new(opener).arg(target).current_dir(folder))
}

/// Lets Windows open something, with a line of arguments if it is a program.
#[cfg(windows)]
fn ask_shell(target: &OsStr, line: &OsStr, folder: Option<&Path>) -> io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, ptr::null};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide = |text: &OsStr| -> Vec<u16> { text.encode_wide().chain([0]).collect() };
    let (target, line) = (wide(target), wide(line));
    let folder = folder.map(|folder| wide(folder.as_os_str()));
    // SAFETY: the strings are NUL-terminated and outlive the call.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            null(),
            target.as_ptr(),
            line.as_ptr(),
            folder.as_ref().map_or(null(), |folder| folder.as_ptr()),
            SW_SHOWNORMAL,
        )
    };
    // Larger values are no handle, but mean success.
    if result as usize > 32 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(result as i32))
    }
}

/// Starts a program with arguments in a folder, or in the current one.
pub fn start(words: &[OsString], folder: Option<&Path>) -> io::Result<()> {
    let (program, arguments) = words.split_first().ok_or(io::ErrorKind::NotFound)?;
    let mut command = Command::new(program);
    if let Some(folder) = folder {
        command.current_dir(folder);
    }
    let result = launch(command.args(arguments));
    #[cfg(windows)]
    if let Err(error) = &result {
        use windows_sys::Win32::Foundation::{ERROR_BAD_EXE_FORMAT, ERROR_ELEVATION_REQUIRED};
        // Shortcuts are no programs, and some programs need more rights than this one has.
        // Windows knows what to do, and asks the user if it has to.
        let code = error.raw_os_error().unwrap_or_default().cast_unsigned();
        if [ERROR_BAD_EXE_FORMAT, ERROR_ELEVATION_REQUIRED].contains(&code) {
            return ask_shell(program, &joined(arguments), folder);
        }
    }
    result
}

/// Arguments as one line, written so that programs find the same words again.
#[cfg(windows)]
fn joined(arguments: &[OsString]) -> OsString {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    let mut line: Vec<u16> = Vec::new();
    for word in arguments {
        if !line.is_empty() {
            line.push(b' '.into());
        }
        line.push(QUOTE);
        // Backslashes mean something in front of a quotation mark, so there they are doubled.
        let mut backslashes = 0;
        for letter in word.encode_wide().chain([QUOTE]) {
            if letter == QUOTE {
                line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
            }
            backslashes = if letter == BACKSLASH {
                backslashes + 1
            } else {
                0
            };
            line.push(letter);
        }
        // The last one is the end of the word.
        line.truncate(line.len() - 2);
        line.push(QUOTE);
    }
    OsString::from_wide(&line)
}

/// Starts a program whose arguments are already one line, in the way that this
/// program expects.
#[cfg(windows)]
pub fn start_raw(program: &OsString, line: &OsString, folder: Option<&Path>) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    let mut command = Command::new(program);
    if let Some(folder) = folder {
        command.current_dir(folder);
    }
    launch(command.raw_arg(line))
}

/// Starts a player with an address of this computer among its arguments.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn play(words: &[OsString]) -> io::Result<()> {
    let (program, arguments) = words.split_first().ok_or(io::ErrorKind::NotFound)?;
    play_with(Command::new(program).args(arguments))
}

/// The same with arguments that are already one line.
#[cfg(windows)]
pub fn play_raw(program: &OsString, line: &OsString) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    play_with(Command::new(program).raw_arg(line))
}

/// There is no folder that has to do with an address.
#[cfg(not(target_os = "macos"))]
fn play_with(command: &mut Command) -> io::Result<()> {
    let [small, large] = NO_PROXY.map(|name| std::env::var(name).ok());
    command.envs(without_proxy(small, large));
    launch(command.current_dir(std::env::temp_dir()))
}

/// Variables with the addresses that programs do not ask a proxy server for. Some programs read
/// only one of them.
const NO_PROXY: [&str; 2] = ["no_proxy", "NO_PROXY"];

/// What they have to be for a program that gets an address of this computer. A proxy server would
/// look for it on its own one.
#[cfg_attr(
    target_os = "macos",
    allow(dead_code, reason = "no program is started")
)]
fn without_proxy(small: Option<String>, large: Option<String>) -> [(&'static str, String); 2] {
    const HERE: &str = "127.0.0.1";
    let with = |list: &str| {
        let list = list.trim();
        let mut known = list.split([',', ' ']);
        match known.any(|host| [HERE, "*"].contains(&host)) {
            true => list.to_owned(),
            false if list.is_empty() => HERE.to_owned(),
            false => format!("{list},{HERE}"),
        }
    };
    // A new one would make programs forget what stands in the other.
    let lists = [
        small.as_ref().or(large.as_ref()),
        large.as_ref().or(small.as_ref()),
    ];
    let [small, large] = lists.map(|list| with(list.map_or("", String::as_str)));
    [(NO_PROXY[0], small), (NO_PROXY[1], large)]
}

/// Opens the terminal of the system in a folder. Returns the name of the program
/// if it could not be started.
#[cfg(windows)]
pub fn open_terminal(folder: &Path) -> Result<(), (String, io::Error)> {
    let program = std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".to_owned());
    launch(Command::new(&program).current_dir(folder)).map_err(|error| (program, error))
}

/// The same on a Mac.
#[cfg(target_os = "macos")]
pub fn open_terminal(folder: &Path) -> Result<(), (String, io::Error)> {
    launch(Command::new("open").args(["-a", "Terminal"]).arg(folder))
        .map_err(|error| ("Terminal".to_owned(), error))
}

/// The same on other systems, which have no fixed one.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn open_terminal(folder: &Path) -> Result<(), (String, io::Error)> {
    // The first is what the user or distribution prefers.
    const TERMINALS: [&str; 8] = [
        "x-terminal-emulator",
        "gnome-terminal",
        "konsole",
        "xfce4-terminal",
        "mate-terminal",
        "lxterminal",
        "alacritty",
        "xterm",
    ];
    for program in TERMINALS {
        match launch(Command::new(program).current_dir(folder)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            result => return result.map_err(|error| (program.to_owned(), error)),
        }
    }
    let error = io::Error::from(io::ErrorKind::NotFound);
    Err((TERMINALS[0].to_owned(), error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, thread::sleep, time::Duration};

    #[test]
    fn players_do_not_ask_a_proxy_server() {
        let lists = |small: Option<&str>, large: Option<&str>| {
            let lists = without_proxy(small.map(Into::into), large.map(Into::into));
            lists.map(|(_, list)| list).join(" | ")
        };
        let here = "127.0.0.1 | 127.0.0.1";
        assert_eq!(lists(None, None), here);
        assert_eq!(lists(Some(""), None), here);
        let more = "a.example,.lan,127.0.0.1 | a.example,.lan,127.0.0.1";
        assert_eq!(lists(Some("a.example,.lan"), None), more);
        assert_eq!(lists(None, Some("a.example,.lan")), more);
        assert_eq!(lists(Some("a"), Some("b")), "a,127.0.0.1 | b,127.0.0.1");
        assert_eq!(lists(Some("*"), Some("b, 127.0.0.1")), "* | b, 127.0.0.1");
        assert_eq!(
            lists(Some("127.0.0.10"), Some("*")),
            "127.0.0.10,127.0.0.1 | *"
        );
    }

    /// Is the player of the next test as well, which starts it again with a file and an address.
    #[test]
    #[cfg(not(target_os = "macos"))]
    fn a_player_writes_what_it_gets() {
        let words: Vec<String> = std::env::args().collect();
        let [.., file, address] = &words[..] else {
            return;
        };
        if address.starts_with("http:") {
            let others = std::env::var("no_proxy").unwrap();
            let unfinished = format!("{file}.part");
            fs::write(&unfinished, format!("{address} {others}")).unwrap();
            fs::rename(unfinished, file).unwrap();
        }
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn players_get_the_address_as_it_is() {
        const ADDRESS: &str = "http://127.0.0.1:1/x/a%20b%25PATH%25.mp4";
        const PLAYER: [&str; 2] = ["--exact", "system::tests::a_player_writes_what_it_gets"];
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("got");
        let program: OsString = std::env::current_exe().unwrap().into();
        #[cfg(unix)]
        {
            let mut words = vec![program];
            words.extend(PLAYER.map(OsString::from));
            words.extend([file.clone().into(), ADDRESS.into()]);
            play(&words).unwrap();
        }
        #[cfg(windows)]
        {
            let player = PLAYER.join(" ");
            let line = format!("{player} \"{}\" \"{ADDRESS}\"", file.display());
            play_raw(&program, &line.into()).unwrap();
        }
        for _ in 0..6000 {
            if file.exists() {
                break;
            }
            sleep(Duration::from_millis(10));
        }
        let got = fs::read_to_string(file).unwrap();
        let (address, others) = got.trim().split_once(' ').unwrap();
        assert_eq!(address, ADDRESS);
        assert!(
            others.split(',').any(|host| host == "127.0.0.1"),
            "{others}"
        );
    }

    #[test]
    fn programs_are_started_in_a_folder() {
        let folder = tempfile::tempdir().unwrap();
        let line = if cfg!(windows) {
            ["cmd", "/c", "echo done > started"]
        } else {
            ["sh", "-c", "echo done > started"]
        };
        start(&line.map(OsString::from), Some(folder.path())).unwrap();
        let has_ended = || {
            let text = fs::read_to_string(folder.path().join("started"));
            text.is_ok_and(|text| text.trim() == "done")
        };
        for _ in 0..1000 {
            if has_ended() {
                break;
            }
            sleep(Duration::from_millis(10));
        }
        assert!(has_ended());

        let missing = [OsString::from("no such program")];
        let error = start(&missing, None).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(start(&[], None).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn programs_find_the_same_arguments_in_one_line() {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::{Foundation::LocalFree, UI::Shell::CommandLineToArgvW};
        let words = ["a", "a b", "", r"C:\a b\", r#"say "hi""#, r#"\\"x\"#];
        let mut line = OsString::from("program ");
        line.push(joined(&words.map(OsString::from)));
        let line: Vec<u16> = line.encode_wide().chain([0]).collect();
        let mut count = 0;
        // SAFETY: the line ends with zero, and the result has as many texts as it says, which
        // also end with zero.
        let found = unsafe {
            let list = CommandLineToArgvW(line.as_ptr(), &mut count);
            let texts = (1..count as usize).map(|index| {
                let text = *list.add(index);
                let length = (0..).position(|at| *text.add(at) == 0).unwrap();
                String::from_utf16(std::slice::from_raw_parts(text, length)).unwrap()
            });
            let texts: Vec<_> = texts.collect();
            LocalFree(list.cast());
            texts
        };
        assert_eq!(found, words);
    }

    #[cfg(windows)]
    #[test]
    fn shortcuts_are_started_as_well() {
        use crate::icons::windows::{Com, shortcut};
        let _com = Com::start();
        let dir = tempfile::tempdir().unwrap();
        let (link, trace) = (dir.path().join("a.lnk"), dir.path().join("trace"));
        let shell = std::env::var_os("ComSpec").unwrap();
        let line = format!("/c echo x> \"{}\"", trace.display());
        shortcut(&link, Path::new(&shell), None, &line);
        start(&[link.into()], Some(dir.path())).unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !trace.exists() {
            assert!(std::time::Instant::now() < end, "nothing was started");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}
