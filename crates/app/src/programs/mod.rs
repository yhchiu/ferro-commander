//! Programs that the system knows for a type of file.

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) mod desktop;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(any(windows, test))]
pub(crate) mod registry;
#[cfg(windows)]
pub(crate) mod windows;

use std::{io, path::Path};

/// A program that can open files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    pub name: String,
    /// Whether it opens files of the type unless the user says something else.
    pub is_usual: bool,
    /// Whether it is said to open files of the type.
    pub fits: bool,
    /// The command line as the system writes it.
    pub line: String,
    pub in_terminal: bool,
    /// Whether it can read from the web, and not only from files.
    pub takes_addresses: bool,
    /// What the system calls it.
    pub id: String,
}

/// The programs for a file, the best ones first.
#[derive(Debug, Clone, Default)]
pub struct Offer {
    pub programs: Vec<Registered>,
    /// The type of the file as the system calls it, if it is known.
    pub kind: Option<String>,
}

/// Where the programs are from.
pub trait Provider: Send + Sync {
    /// The programs for a file with this name. `is_text` helps if the name says
    /// nothing. Can take a while.
    fn offer(&self, name: &str, is_text: &dyn Fn() -> bool) -> Offer;

    /// The programs that show folders, without this one. None of them can become the usual one,
    /// because that would be a change for the whole desktop. Can take a while.
    fn offer_for_folders(&self) -> Offer;

    fn start(&self, program: &Registered, file: &Path) -> io::Result<()>;

    /// Starts a program with an address of this computer. Only for those that take them.
    fn play(&self, program: &Registered, address: &str) -> io::Result<()>;

    /// Whether the system has a dialog of its own to choose a program. Can take a while.
    fn has_dialog(&self) -> bool;

    /// Opens a file with what the user chooses in that dialog, and waits until it is closed.
    /// `window` is the number of the one below it.
    fn ask(&self, file: &Path, window: Option<usize>) -> io::Result<()>;

    /// Opens a file with the usual program for it.
    fn open(&self, file: &Path) -> io::Result<()> {
        crate::system::open(file)
    }

    /// Opens a page in the browser.
    fn browse(&self, address: &str) -> io::Result<()> {
        crate::system::browse(address)
    }

    /// Whether another program can become the usual one.
    fn can_change_usual(&self) -> bool;

    /// Makes a program the usual one for a type.
    fn make_usual(&self, kind: &str, program: &Registered) -> io::Result<()>;
}

/// The programs of this computer.
pub struct Installed;

/// What this program is called as a file, without an ending.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
const OWN_FILE: &str = "ferrocmd";

#[cfg(all(unix, not(target_os = "macos")))]
impl Provider for Installed {
    fn offer(&self, name: &str, is_text: &dyn Fn() -> bool) -> Offer {
        let dirs = desktop::Dirs::of_the_system();
        desktop::offer(&dirs, &desktop::languages(), name, is_text)
    }

    fn offer_for_folders(&self) -> Offer {
        let dirs = desktop::Dirs::of_the_system();
        desktop::offer_for_folders(&dirs, &desktop::languages(), OWN_FILE)
    }

    fn start(&self, program: &Registered, file: &Path) -> io::Result<()> {
        crate::system::start(&desktop::words(program, file), file.parent())
    }

    fn play(&self, program: &Registered, address: &str) -> io::Result<()> {
        crate::system::play(&desktop::words(program, Path::new(address)))
    }

    #[cfg(target_os = "linux")]
    fn has_dialog(&self) -> bool {
        portal::exists()
    }

    #[cfg(target_os = "linux")]
    fn ask(&self, file: &Path, window: Option<usize>) -> io::Result<()> {
        portal::ask(file, window)
    }

    #[cfg(not(target_os = "linux"))]
    fn has_dialog(&self) -> bool {
        false
    }

    #[cfg(not(target_os = "linux"))]
    fn ask(&self, _: &Path, _: Option<usize>) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn can_change_usual(&self) -> bool {
        true
    }

    fn make_usual(&self, kind: &str, program: &Registered) -> io::Result<()> {
        desktop::make_usual(&desktop::Dirs::of_the_system(), kind, &program.id)
    }
}

#[cfg(windows)]
impl Provider for Installed {
    fn offer(&self, name: &str, _: &dyn Fn() -> bool) -> Offer {
        registry::offer(&windows::Real, name)
    }

    fn offer_for_folders(&self) -> Offer {
        let windows = std::env::var_os("windir").unwrap_or_else(|| r"C:\Windows".into());
        let explorer = Path::new(&windows).join("explorer.exe");
        registry::offer_for_folders(&windows::Real, &explorer.to_string_lossy())
    }

    fn start(&self, program: &Registered, file: &Path) -> io::Result<()> {
        let exists = |path: &Path| registry::Registry::exists(&windows::Real, path);
        let (program, rest) = registry::command(&program.line, file, &exists);
        crate::system::start_raw(&program, &rest, file.parent())
    }

    fn play(&self, program: &Registered, address: &str) -> io::Result<()> {
        let exists = |path: &Path| registry::Registry::exists(&windows::Real, path);
        let (program, rest) = registry::command(&program.line, Path::new(address), &exists);
        crate::system::play_raw(&program, &rest)
    }

    fn has_dialog(&self) -> bool {
        true
    }

    fn ask(&self, file: &Path, window: Option<usize>) -> io::Result<()> {
        windows::ask(file, window)
    }

    /// Only the dialog of the system can do that.
    fn can_change_usual(&self) -> bool {
        false
    }

    fn make_usual(&self, _: &str, _: &Registered) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// The system has no list that can be read.
#[cfg(target_os = "macos")]
impl Provider for Installed {
    fn offer(&self, _: &str, _: &dyn Fn() -> bool) -> Offer {
        Offer::default()
    }

    fn offer_for_folders(&self) -> Offer {
        Offer::default()
    }

    fn start(&self, _: &Registered, _: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn play(&self, _: &Registered, _: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn has_dialog(&self) -> bool {
        false
    }

    fn ask(&self, _: &Path, _: Option<usize>) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn can_change_usual(&self) -> bool {
        false
    }

    fn make_usual(&self, _: &str, _: &Registered) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}
