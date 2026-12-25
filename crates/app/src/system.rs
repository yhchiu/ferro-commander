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

/// Opens a file with the program that the desktop has for it.
pub fn open(path: &Path) -> io::Result<()> {
    let root = if cfg!(windows) { path } else { Path::new("/") };
    open_in(path.as_os_str(), path.parent().unwrap_or(root))
}

/// Opens a page in the browser.
pub fn browse(address: &str) -> io::Result<()> {
    open_in(OsStr::new(address), &std::env::temp_dir())
}

/// Opens a file or an address. Whatever that starts is in the folder.
#[cfg(not(windows))]
fn open_in(target: &OsStr, folder: &Path) -> io::Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    launch(Command::new(opener).arg(target).current_dir(folder))
}

#[cfg(windows)]
fn open_in(target: &OsStr, folder: &Path) -> io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, ptr::null};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide = |text: &OsStr| -> Vec<u16> { text.encode_wide().chain([0]).collect() };
    let (target, folder) = (wide(target), wide(folder.as_os_str()));
    // SAFETY: the strings are NUL-terminated and outlive the call.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            null(),
            target.as_ptr(),
            null(),
            folder.as_ptr(),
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
    launch(command.args(arguments))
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

/// Shows the dialog of the system with which the user chooses a program.
#[cfg(windows)]
pub fn choose_program(path: &Path) {
    use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::Shell::{
            OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OAIF_REGISTER_EXT, OPENASINFO, SHOpenWithDialog,
        },
    };
    let file: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // The dialog holds up the thread that it is on.
    std::thread::spawn(move || {
        let about = OPENASINFO {
            pcszFile: file.as_ptr(),
            pcszClass: std::ptr::null(),
            oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT | OAIF_EXEC,
        };
        // SAFETY: the path is NUL-terminated and outlives the call, and the thread
        // is prepared for the parts of the system that the dialog consists of.
        unsafe {
            let result = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            SHOpenWithDialog(null_mut(), &about);
            if result >= 0 {
                CoUninitialize();
            }
        }
    });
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
}
