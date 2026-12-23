//! Other programs and the desktop.

use std::{
    io,
    path::Path,
    process::{Child, Command, Stdio},
};

/// Starts a program that outlives this one.
fn launch(command: &mut Command) -> io::Result<()> {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    reap(child);
    Ok(())
}

/// Lets the system forget the program when it ends.
fn reap(mut child: Child) {
    std::thread::spawn(move || child.wait());
}

/// Opens a file with the program that the desktop has for it.
#[cfg(not(windows))]
pub fn open(path: &Path) -> io::Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let folder = path.parent().unwrap_or(Path::new("/"));
    launch(Command::new(opener).arg(path).current_dir(folder))
}

#[cfg(windows)]
pub fn open(path: &Path) -> io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, ptr::null};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide = |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
    let folder = wide(path.parent().unwrap_or(path));
    let file = wide(path);
    // SAFETY: the strings are NUL-terminated and outlive the call.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            null(),
            file.as_ptr(),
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

/// Opens a terminal in a folder. `custom` is the command of the user, if any.
/// Returns the name of the program that could not be started.
pub fn open_terminal(folder: &Path, custom: &str) -> Result<(), (String, io::Error)> {
    let mut words = custom.split_whitespace();
    if let Some(program) = words.next() {
        return launch(Command::new(program).args(words).current_dir(folder))
            .map_err(|error| (program.to_owned(), error));
    }
    default_terminal(folder)
}

#[cfg(windows)]
fn default_terminal(folder: &Path) -> Result<(), (String, io::Error)> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x10;
    let program = std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".to_owned());
    Command::new(&program)
        .current_dir(folder)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(reap)
        .map_err(|error| (program, error))
}

#[cfg(target_os = "macos")]
fn default_terminal(folder: &Path) -> Result<(), (String, io::Error)> {
    launch(Command::new("open").args(["-a", "Terminal"]).arg(folder))
        .map_err(|error| ("Terminal".to_owned(), error))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn default_terminal(folder: &Path) -> Result<(), (String, io::Error)> {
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
