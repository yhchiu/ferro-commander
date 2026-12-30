//! Folders and programs that become buttons of the toolbar.

use crate::toolbar::{Item, quoted};
use ferro_vfs::{Entry, Kind, LocalFs};
use std::path::{Path, PathBuf};

/// Whether an item of a list can be a button, as far as the list knows.
pub fn is_possible(item: &Entry) -> bool {
    match item.kind {
        Kind::Dir | Kind::LinkToDir => true,
        Kind::File | Kind::LinkToFile => {
            let ending = item.split_name().1.to_lowercase();
            is_program(&ending, item.mode) || BY_SYSTEM.contains(&&*ending)
        }
        Kind::Other => false,
    }
}

/// Files that have to be read, or that only the system can open. Without the dots.
const BY_SYSTEM: &[&str] = match cfg!(windows) {
    true => &["lnk", "url", "appref-ms"],
    false => &["desktop"],
};

/// Whether a file can be started, by its name on Windows, and by its permissions elsewhere.
fn is_program(ending: &str, mode: Option<u32>) -> bool {
    match cfg!(windows) {
        true => ["exe", "com", "bat", "cmd"].contains(&ending),
        false => mode.is_some_and(|mode| mode & 0o111 != 0),
    }
}

/// What has become of files.
#[derive(Debug, Default, PartialEq)]
pub struct Made {
    pub buttons: Vec<Item>,
    /// The names of those that cannot be buttons.
    pub others: Vec<String>,
}

/// Turns files into buttons. Reads some of them, so it can take a while.
pub fn make(files: &[PathBuf]) -> Made {
    let mut made = Made::default();
    // For the shortcuts
    #[cfg(windows)]
    let _com = crate::icons::windows::Com::start();
    for file in files {
        match button(file) {
            Some(item) => made.buttons.push(item),
            None => {
                let name = file.file_name().unwrap_or(file.as_os_str());
                made.others.push(name.to_string_lossy().into_owned());
            }
        }
    }
    made
}

fn button(file: &Path) -> Option<Item> {
    if file.is_dir() {
        return Some(folder(file, String::new()));
    }
    let ending = file.extension().unwrap_or_default();
    let ending = ending.to_string_lossy().to_lowercase();
    match BY_SYSTEM.contains(&&*ending) {
        true => described(file),
        false if can_start(file, &ending) => program(quoted(file.to_str()?)?, String::new()),
        false => None,
    }
}

fn folder(path: &Path, title: String) -> Item {
    Item::Folder {
        path: LocalFs::show(&LocalFs::from_native(path)),
        title,
        icon: String::new(),
    }
}

/// `None` if the line cannot be understood later.
fn program(line: String, title: String) -> Option<Item> {
    let words = crate::toolbar::words(&line)?;
    (!words.is_empty()).then_some(Item::Program {
        line,
        title,
        icon: String::new(),
    })
}

#[cfg(windows)]
fn can_start(file: &Path, ending: &str) -> bool {
    is_program(ending, None) && file.is_file()
}

/// Some drives say about every file that it can be started, so this looks at the first bytes.
#[cfg(unix)]
fn can_start(file: &Path, ending: &str) -> bool {
    use std::{fs::File, io::Read, os::unix::fs::MetadataExt};
    let Ok(found) = file.metadata() else {
        return false;
    };
    if !found.is_file() || !is_program(ending, Some(found.mode())) {
        return false;
    }
    let mut start = [0; 4];
    let is_read = File::open(file).and_then(|mut file| file.read_exact(&mut start));
    match is_read {
        // The last ones are for macOS.
        Ok(()) => {
            start.starts_with(b"#!")
                || start == *b"\x7fELF"
                || start == [0xCA, 0xFE, 0xBA, 0xBE]
                || start == [0xCF, 0xFA, 0xED, 0xFE]
        }
        // Whoever may not read a program can still start it.
        Err(error) => error.kind() == std::io::ErrorKind::PermissionDenied,
    }
}

/// The button for a file that says which program to start.
#[cfg(all(unix, not(target_os = "macos")))]
fn described(file: &Path) -> Option<Item> {
    use crate::programs::desktop;
    let text = std::fs::read_to_string(file).ok()?;
    let (name, words) = desktop::launcher(&text, &desktop::languages())?;
    let words: Option<Vec<_>> = words.iter().map(|word| quoted(word)).collect();
    program(words?.join(" "), name)
}

#[cfg(target_os = "macos")]
fn described(_: &Path) -> Option<Item> {
    None
}

/// The button for a shortcut.
#[cfg(windows)]
fn described(file: &Path) -> Option<Item> {
    use crate::icons::windows::Shortcut;
    let title = file.file_stem()?.to_string_lossy().into_owned();
    // Only the system knows apps of the store, and programs that are installed when somebody
    // needs them. The same goes for documents, and for arguments that a line cannot have.
    let by_system = program(quoted(file.to_str()?)?, title.clone());
    let Some(shortcut) = Shortcut::read(file) else {
        return by_system;
    };
    let Some(target) = shortcut.target() else {
        return by_system;
    };
    if target.is_dir() {
        return Some(folder(target, title));
    }
    let ending = target.extension().unwrap_or_default();
    let ending = ending.to_string_lossy().to_lowercase();
    if !can_start(target, &ending) || is_placeholder(target) {
        return by_system;
    }
    let arguments = shortcut.arguments().trim();
    if arguments.contains("\"\"") || arguments.contains("\\\"") {
        return by_system;
    }
    let line = format!("{} {arguments}", quoted(target.to_str()?)?);
    program(line.trim_end().to_owned(), title).or(by_system)
}

/// Programs from the installer of Windows have shortcuts that lead to a file with nothing but
/// their icon.
#[cfg(any(windows, test))]
fn is_placeholder(target: &Path) -> bool {
    let target = target.to_string_lossy().to_lowercase();
    target.contains("\\installer\\{")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn entry(name: &str, kind: Kind, mode: u32) -> Entry {
        Entry {
            mode: cfg!(unix).then_some(mode),
            ..Entry::new(name, kind)
        }
    }

    #[test]
    fn only_folders_and_programs_are_possible() {
        assert!(is_possible(&entry("a", Kind::Dir, 0o755)));
        assert!(is_possible(&entry("a.txt", Kind::LinkToDir, 0o777)));
        assert!(!is_possible(&entry("a.txt", Kind::File, 0o644)));
        assert!(!is_possible(&entry("null", Kind::Other, 0o666)));
        for name in ["a.exe", "a b.COM", "a.Bat", "a.cmd", "a.lnk", "Game.url"] {
            let item = entry(name, Kind::File, 0o644);
            assert_eq!(is_possible(&item), cfg!(windows), "{name}");
        }
        for (name, mode) in [("run", 0o755), ("run.sh", 0o744), ("A.desktop", 0o644)] {
            let item = entry(name, Kind::File, mode);
            assert_eq!(is_possible(&item), cfg!(unix), "{name}");
        }
        assert!(is_placeholder(Path::new(
            r"C:\Windows\Installer\{90110409-6000-11D3-8CFE-0150048383C9}\icon.exe"
        )));
        assert!(!is_placeholder(Path::new(r"C:\Installer\setup.exe")));
    }

    fn program(line: String, title: &str) -> Item {
        Item::Program {
            line,
            title: title.into(),
            icon: String::new(),
        }
    }

    #[cfg(unix)]
    #[test]
    fn files_become_buttons() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, text: &[u8], mode: u32| {
            let path = dir.path().join(name);
            fs::write(&path, text).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            path
        };
        let show = |name: &str| dir.path().join(name).display().to_string();
        fs::create_dir(dir.path().join("a folder")).unwrap();
        let desktop = "[Desktop Entry]\nType=Application\nName=My notes\n\
                       Exec=\"/opt/my notes/run\" --title %c --open=%f %U\n";
        let files = [
            dir.path().join("a folder"),
            file("tool", b"\x7fELF....", 0o755),
            file("it's a \"tool\"", b"#!/bin/sh\n", 0o755),
            file("notes.desktop", desktop.as_bytes(), 0o644),
            // Some drives say this about all files.
            file("picture.png", b"\x89PNG....", 0o777),
            file("script", b"#!/bin/sh\n", 0o644),
            file(
                "broken.desktop",
                b"[Desktop Entry]\nType=Application\n",
                0o644,
            ),
            dir.path().join("nothing"),
        ];
        let made = make(&files);
        let expected = [
            Item::Folder {
                path: show("a folder"),
                title: String::new(),
                icon: String::new(),
            },
            program(show("tool"), ""),
            program(quoted(&show("it's a \"tool\"")).unwrap(), ""),
            program(
                r#""/opt/my notes/run" --title "My notes""#.to_owned(),
                "My notes",
            ),
        ];
        assert_eq!(made.buttons, expected);
        assert_eq!(
            made.others,
            ["picture.png", "script", "broken.desktop", "nothing"]
        );
        // The line leads back to the file.
        let Item::Program { line, .. } = &made.buttons[2] else {
            unreachable!()
        };
        let words = crate::toolbar::words(line).unwrap();
        assert_eq!(words, [show("it's a \"tool\"")]);
    }

    #[cfg(windows)]
    #[test]
    fn files_become_buttons() {
        use crate::icons::windows::{Com, shortcut};
        let _com = Com::start();
        let dir = tempfile::tempdir().unwrap();
        // Without a short name such as `RUNNER~1`
        let dir = fs::canonicalize(dir.path()).unwrap();
        let dir = dir.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
        let dir = Path::new(&dir);
        let file = |name: &str| {
            let path = dir.join(name);
            fs::write(&path, "").unwrap();
            path
        };
        let show = |name: &str| dir.join(name).display().to_string();
        let link = |name: &str, target: &Path, arguments: &str| {
            let path = dir.join(name);
            shortcut(&path, target, None, arguments);
            path
        };
        fs::create_dir(dir.join("a folder")).unwrap();
        let (tool, text) = (file("my tool.exe"), file("a.txt"));
        let files = [
            dir.join("a folder"),
            tool.clone(),
            file("run.CMD"),
            link("Tool.lnk", &tool, r#"--to "C:\a b" -x "#),
            link("Folder.lnk", &dir.join("a folder"), ""),
            link("Text.lnk", &text, ""),
            link("Quotes.lnk", &tool, r#"/k ""C:\a b\c.bat"""#),
            file("Broken.lnk"),
            file("Game.url"),
            text,
            dir.join("nothing.exe"),
        ];
        let made = make(&files);
        let quoted = |name: &str| quoted(&show(name)).unwrap();
        let folder = |title: &str| Item::Folder {
            path: show("a folder"),
            title: title.into(),
            icon: String::new(),
        };
        let expected = [
            folder(""),
            program(quoted("my tool.exe"), ""),
            program(quoted("run.CMD"), ""),
            program(
                format!(r#"{} --to "C:\a b" -x"#, quoted("my tool.exe")),
                "Tool",
            ),
            folder("Folder"),
            program(quoted("Text.lnk"), "Text"),
            program(quoted("Quotes.lnk"), "Quotes"),
            program(quoted("Broken.lnk"), "Broken"),
            program(quoted("Game.url"), "Game"),
        ];
        assert_eq!(made.buttons, expected);
        assert_eq!(made.others, ["a.txt", "nothing.exe"]);
    }
}
