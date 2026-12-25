//! Finds the rclone that the user has installed, or tells how to get it.

use crate::{program, text};
use ferro_plugin::{
    Question, Text, User,
    vfs::{ErrorKind, Result, VfsError},
};
use std::{
    collections::BTreeMap,
    env,
    fmt::{self, Display},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version(u32, u32, u32);

/// Older ones do not tell which page the browser has to open, or have a hole there that
/// lets other pages log in: CVE-2026-116194.
const OLDEST: Version = Version(1, 75, 2);

impl Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// Reads the version from what rclone says about itself.
fn version(about: &str) -> Option<Version> {
    let text = about.lines().next()?.strip_prefix("rclone v")?;
    // Something like `-beta.1234` or `-DEV` can follow.
    let mut parts = text.split(|letter: char| !letter.is_ascii_digit());
    let mut part = || parts.next()?.parse().ok();
    Some(Version(part()?, part()?, part().unwrap_or(0)))
}

/// Why none can be used.
#[derive(Debug, Clone, PartialEq)]
enum Lack {
    Missing,
    /// The newest one that is there.
    Old(Version, PathBuf),
    /// It is locked in there, and would go on after this program has crashed.
    Snap,
}

/// Where rclone may be. The first one that is new enough is used.
fn places() -> Vec<PathBuf> {
    if let Some(path) = env::var_os("FERRO_RCLONE") {
        // An empty value says that there is none.
        let path = Some(path).filter(|path| !path.is_empty());
        return path.map(PathBuf::from).into_iter().collect();
    }
    let variable = |name: &str| env::var_os(name).map(PathBuf::from);
    let own = env::current_exe().ok();
    let own = own.and_then(|path| path.parent().map(Path::to_owned));
    let mut folders: Vec<PathBuf> = own.iter().map(|own| own.join("rclone")).collect();
    folders.extend(own);
    let search = env::var_os("PATH").unwrap_or_default();
    folders.extend(env::split_paths(&search));
    // A program that runs already does not learn when the installation changes `PATH`.
    let name = if cfg!(windows) {
        let local = variable("LOCALAPPDATA").map(|it| it.join(r"Microsoft\WinGet\Links"));
        let scoop = variable("USERPROFILE").map(|it| it.join(r"scoop\shims"));
        let chocolatey = variable("ProgramData").map(|it| it.join(r"chocolatey\bin"));
        let common = variable("ProgramFiles");
        let links = common.as_ref().map(|it| it.join(r"WinGet\Links"));
        let common = common.map(|it| it.join("rclone"));
        let others = [local, links, scoop, chocolatey, common];
        folders.extend(others.into_iter().flatten());
        "rclone.exe"
    } else {
        folders.extend(["/usr/local/bin", "/usr/bin"].map(PathBuf::from));
        let home = variable("HOME").into_iter();
        folders.extend(home.flat_map(|home| [home.join(".local/bin"), home.join("bin")]));
        "rclone"
    };
    folders.retain(|folder| folder.is_absolute());
    let mut places: Vec<PathBuf> = Vec::new();
    for path in folders.iter().map(|folder| folder.join(name)) {
        if path.is_file() && !places.contains(&path) {
            places.push(path);
        }
    }
    places
}

/// Asks a program for its version, once as long as it stays the same.
fn version_of(path: &Path) -> Option<Version> {
    type Known = BTreeMap<PathBuf, (SystemTime, u64, Option<Version>)>;
    static KNOWN: Mutex<Known> = Mutex::new(BTreeMap::new());
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let about = path.metadata().ok()?;
    let state = (about.modified().ok()?, about.len());
    if let Some((time, len, version)) = known().get(path)
        && (*time, *len) == state
    {
        return *version;
    }
    let version = version(&program::about(path));
    known().insert(path.to_owned(), (state.0, state.1, version));
    version
}

fn choose(
    places: Vec<PathBuf>,
    version_of: impl Fn(&Path) -> Option<Version>,
) -> Result<PathBuf, Lack> {
    let mut lack = Lack::Missing;
    for path in places {
        let real = path.canonicalize().unwrap_or_else(|_| path.clone());
        if cfg!(unix) && (path.starts_with("/snap") || real.ends_with("bin/snap")) {
            if lack == Lack::Missing {
                lack = Lack::Snap;
            }
            continue;
        }
        let Some(version) = version_of(&path) else {
            continue;
        };
        if version >= OLDEST {
            return Ok(path);
        }
        if !matches!(&lack, Lack::Old(newest, _) if *newest >= version) {
            lack = Lack::Old(version, path);
        }
    }
    Err(lack)
}

/// What to type to install rclone, or a newer one. `system` is the text of `os-release`,
/// and `None` on Windows.
fn installation(lack: &Lack, system: Option<&str>) -> String {
    let Some(system) = system else {
        let Lack::Old(_, path) = lack else {
            return "winget install Rclone.Rclone".into();
        };
        let place = path.to_string_lossy().to_ascii_lowercase();
        let is_in = |name| place.contains(name);
        return if is_in(r"\winget\") {
            "winget upgrade Rclone.Rclone".into()
        } else if is_in(r"\scoop\") {
            "scoop update rclone".into()
        } else if is_in(r"\chocolatey\") {
            "choco upgrade rclone".into()
        } else {
            format!("\"{}\" selfupdate", path.display())
        };
    };
    let mut lines = system.lines();
    let is_arch = lines.any(|line| matches!(line, "ID=arch" | "ID_LIKE=arch"));
    match is_arch {
        true => "sudo pacman -Syu rclone".into(),
        // Most others have versions that are years old.
        false => "sudo -v ; curl https://rclone.org/install.sh | sudo bash".into(),
    }
}

fn question(lack: &Lack, how: String) -> Question {
    let (english, chinese) = match lack {
        Lack::Missing => (
            "Google Drive, OneDrive and Dropbox are used through the free program rclone, \
             which is not installed. It can be found at rclone.org/downloads, or installed \
             with this command:"
                .to_owned(),
            "Google 雲端硬碟、OneDrive、Dropbox 要透過免費程式 rclone 使用，但這台電腦還沒有安裝。\
             可以到 rclone.org/downloads 下載，或用這個指令安裝："
                .to_owned(),
        ),
        Lack::Old(version, _) => (
            format!(
                "rclone {version} is too old. Version {OLDEST} or later is needed. It can be \
                 found at rclone.org/downloads, or installed with this command:"
            ),
            format!(
                "rclone {version} 太舊，需要 {OLDEST} 或更新的版本。\
                 可以到 rclone.org/downloads 下載，或用這個指令更新："
            ),
        ),
        Lack::Snap => (
            "The rclone from Snap cannot be used, because it is closed off from other \
             programs. This command installs the usual one:"
                .to_owned(),
            "Snap 版的 rclone 與其他程式隔離，無法使用。用這個指令可以安裝一般版本：".to_owned(),
        ),
    };
    Question {
        title: match lack {
            Lack::Old(..) => text("A newer rclone is needed", "需要較新的 rclone"),
            _ => text("rclone is needed", "需要 rclone"),
        },
        text: Text::new(&english).with("zh-TW", &chinese),
        detail: how,
        accept: text("Try again", "再試一次"),
        ..Question::default()
    }
}

/// Whether this is a Windows that rclone does not run on.
#[cfg(windows)]
fn is_too_old() -> bool {
    use windows_sys::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::System::SystemInformation::OSVERSIONINFOW,
    };
    // SAFETY: zero is valid for every field, and the size is right.
    unsafe {
        let mut version: OSVERSIONINFOW = std::mem::zeroed();
        version.dwOSVersionInfoSize = size_of::<OSVERSIONINFOW>() as u32;
        RtlGetVersion(&mut version) == 0 && version.dwMajorVersion < 10
    }
}

#[cfg(not(windows))]
fn is_too_old() -> bool {
    false
}

/// Finds rclone. If there is none, the user can install it now.
pub fn find(user: &dyn User) -> Result<PathBuf> {
    loop {
        let lack = match choose(places(), version_of) {
            Ok(path) => return Ok(path),
            Err(lack) => lack,
        };
        if is_too_old() {
            let text = "this needs rclone, which only runs on Windows 10 and later";
            return Err(VfsError::new(ErrorKind::Unsupported, text));
        }
        let system = (!cfg!(windows)).then(|| {
            let mut files = ["/etc/os-release", "/usr/lib/os-release"].iter();
            let system = files.find_map(|path| std::fs::read_to_string(path).ok());
            system.unwrap_or_default()
        });
        let how = installation(&lack, system.as_deref());
        user.ask(&question(&lack, how))
            .map_err(|error| match error.kind {
                ErrorKind::Cancelled => {
                    let text = match lack {
                        Lack::Old(version, _) => {
                            format!("rclone {version} is too old, {OLDEST} is needed")
                        }
                        _ => "this needs rclone, which is not installed".into(),
                    };
                    VfsError::new(ErrorKind::Unsupported, text)
                }
                _ => error,
            })?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_understood() {
        let read = |text: &str| version(text).map(|version| version.to_string());
        for (text, expected) in [
            ("rclone v1.76.1\n- os/version: debian 13\n", "1.76.1"),
            ("rclone v1.77.0-beta.9100.0123abcde\n", "1.77.0"),
            ("rclone v1.60.1-DEV\n", "1.60.1"),
            ("rclone v1.80\r\n", "1.80.0"),
        ] {
            assert_eq!(read(text).as_deref(), Some(expected), "{text}");
        }
        for text in ["", "another program v1.80", "rclone vX", "rclone v1"] {
            assert_eq!(read(text), None, "{text}");
        }
        assert!(Version(1, 100, 0) > OLDEST && Version(1, 75, 1) < OLDEST);
    }

    #[test]
    fn the_first_one_that_is_new_enough_is_used() {
        let choose = |names: &[&str]| {
            let places = names.iter().map(PathBuf::from).collect();
            choose(places, |path| match path.to_str().unwrap() {
                "/old/rclone" => Some(Version(1, 60, 1)),
                "/older/rclone" => Some(Version(1, 53, 3)),
                "/new/rclone" => Some(OLDEST),
                "/newer/rclone" => Some(Version(1, 80, 0)),
                "/broken/rclone" => None,
                other => panic!("{other} was asked"),
            })
        };
        let new = Ok(PathBuf::from("/new/rclone"));
        assert_eq!(choose(&["/new/rclone", "/newer/rclone"]), new);
        let others = ["/broken/rclone", "/old/rclone", "/new/rclone"];
        assert_eq!(choose(&others), new);
        let old = Lack::Old(Version(1, 60, 1), "/old/rclone".into());
        assert_eq!(choose(&["/old/rclone", "/older/rclone"]), Err(old.clone()));
        assert_eq!(choose(&["/older/rclone", "/old/rclone"]), Err(old));
        assert_eq!(choose(&["/broken/rclone"]), Err(Lack::Missing));
        #[cfg(unix)]
        {
            assert_eq!(choose(&["/snap/bin/rclone", "/new/rclone"]), new);
            assert_eq!(choose(&["/snap/bin/rclone"]), Err(Lack::Snap));
        }
    }

    #[test]
    fn the_command_fits_the_system() {
        let script = "sudo -v ; curl https://rclone.org/install.sh | sudo bash";
        let old = |path: &str| Lack::Old(Version(1, 60, 1), path.into());
        for (lack, system, expected) in [
            (Lack::Missing, Some("ID=debian\nVERSION_ID=\"13\""), script),
            (Lack::Snap, Some("ID=ubuntu\nID_LIKE=debian"), script),
            (old("/usr/bin/rclone"), Some(""), script),
            (Lack::Missing, Some("ID=arch"), "sudo pacman -Syu rclone"),
            (Lack::Missing, None, "winget install Rclone.Rclone"),
            (
                old(r"C:\Users\x\AppData\Local\Microsoft\WinGet\Links\rclone.exe"),
                None,
                "winget upgrade Rclone.Rclone",
            ),
            (
                old(r"C:\Users\x\scoop\shims\rclone.exe"),
                None,
                "scoop update rclone",
            ),
            (
                old(r"D:\My Tools\rclone.exe"),
                None,
                r#""D:\My Tools\rclone.exe" selfupdate"#,
            ),
        ] {
            assert_eq!(installation(&lack, system), expected, "{lack:?}");
        }
    }
}
