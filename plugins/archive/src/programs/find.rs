//! Finds programs that read archives, or tells how to get one.

use super::run;
use ferro_plugin::{
    Question, Text, User,
    vfs::{ErrorKind, Result, VfsError},
};
use std::{
    collections::BTreeSet,
    env,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    SevenZip,
    Unrar,
}

#[derive(Debug, Clone)]
pub struct Program {
    pub kind: Kind,
    pub path: PathBuf,
}

/// Where a program may be. The best one comes first.
fn places(kind: Kind) -> Vec<PathBuf> {
    let chosen = match kind {
        Kind::SevenZip => "FERRO_7ZIP",
        Kind::Unrar => "FERRO_UNRAR",
    };
    if let Some(path) = env::var_os(chosen) {
        // An empty value says that there is none.
        let path = Some(path).filter(|path| !path.is_empty());
        return path.map(PathBuf::from).into_iter().collect();
    }
    let folders = env::var_os("PATH").unwrap_or_default();
    let mut folders: Vec<_> = env::split_paths(&folders).collect();
    let names: &[&str] = match (kind, cfg!(windows)) {
        (Kind::SevenZip, false) => &["7zz", "7z"],
        (Kind::Unrar, false) => &["unrar", "unrar-nonfree", "rar"],
        (Kind::SevenZip, true) => &["7z.exe"],
        // 7-Zip can read RAR on Windows, and comes with this program.
        (Kind::Unrar, true) => &[],
    };
    if cfg!(windows) {
        let own = env::current_exe().ok();
        let own = own.and_then(|path| path.parent().map(Path::to_owned));
        folders.splice(0..0, own.map(|folder| folder.join("7-Zip")));
        let variables = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"];
        let common = variables.into_iter().filter_map(env::var_os);
        folders.extend(common.map(|folder| Path::new(&folder).join("7-Zip")));
    }
    folders.retain(|folder| folder.is_absolute());
    let places = folders.iter().flat_map(|folder| {
        let files = names.iter().map(|name| folder.join(name));
        files.filter(|path| path.is_file())
    });
    places.collect()
}

/// Several programs have the same name, and some versions of 7-Zip come without what is
/// necessary for RAR.
fn reads_rar(program: &Program) -> bool {
    static KNOWN: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if known().contains(&program.path) {
        return true;
    }
    let is_able = match program.kind {
        Kind::Unrar => run::output(&program.path, &[]).contains("Alexander Roshal"),
        Kind::SevenZip => {
            let about = run::output(&program.path, &["i"]);
            let methods = about.split("Codecs:").nth(1).unwrap_or_default();
            methods
                .lines()
                .any(|line| line.trim_end().ends_with("Rar3"))
        }
    };
    if is_able {
        known().insert(program.path.clone());
    }
    is_able
}

fn search(is_rar: bool) -> Option<Program> {
    let all = |kind| {
        let places = places(kind).into_iter();
        places.map(move |path| Program { kind, path })
    };
    if is_rar {
        let mut programs = all(Kind::Unrar).chain(all(Kind::SevenZip));
        programs.find(reads_rar)
    } else {
        all(Kind::SevenZip).next()
    }
}

/// What to type to install the program, on the system that `about` describes, which is
/// the text of `os-release`.
fn installation(is_rar: bool, about: &str) -> Option<String> {
    let value = |key: &str| {
        let mut lines = about.lines();
        let value = lines.find_map(|line| line.strip_prefix(key)?.strip_prefix('='));
        value
            .unwrap_or_default()
            .trim_matches(['"', '\''])
            .to_owned()
    };
    let (id, like, version) = (value("ID"), value("ID_LIKE"), value("VERSION_ID"));
    let is = |name: &str| id == name || like.split(' ').any(|other| other == name);
    let version: u32 = version.split('.').next()?.parse().unwrap_or(u32::MAX);
    let is_old = (id == "debian" && version < 12) || (id == "ubuntu" && version < 22);
    let command = if is("debian") || is("ubuntu") {
        match (is_rar, is_old) {
            // Both have to be allowed first.
            (true, _) if is("ubuntu") => "sudo apt install unrar  # multiverse",
            (true, _) => "sudo apt install unrar  # non-free",
            (false, true) => "sudo apt install p7zip-full",
            (false, false) => "sudo apt install 7zip",
        }
    } else if is("fedora") || is("rhel") {
        match is_rar {
            true => "sudo dnf install unrar  # RPM Fusion",
            false => "sudo dnf install 7zip",
        }
    } else if is("arch") {
        match is_rar {
            true => "sudo pacman -S unrar",
            false => "sudo pacman -S 7zip",
        }
    } else if is("suse") || is("opensuse") {
        match is_rar {
            true => "sudo zypper install unrar",
            false => "sudo zypper install 7zip",
        }
    } else {
        return None;
    };
    Some(command.to_owned())
}

fn question(is_rar: bool, detail: &str) -> Question {
    let text = match (cfg!(windows), is_rar) {
        (true, _) => Text::new(
            "The folder “7-Zip” is missing beside this program. 7-Zip can also be installed:",
        )
        .with(
            "zh-TW",
            "本程式旁邊的「7-Zip」資料夾不見了。也可以另外安裝 7-Zip：",
        ),
        (false, true) => Text::new("RAR archives can only be opened with the program unrar:").with(
            "zh-TW",
            "要有 unrar 這個程式才能開啟 RAR 壓縮檔，安裝方式：",
        ),
        (false, false) => Text::new("Archives of this kind can only be opened with 7-Zip:")
            .with("zh-TW", "要有 7-Zip 才能開啟這種檔案，安裝方式："),
    };
    Question {
        title: Text::new("Another program is needed").with("zh-TW", "需要另一個程式"),
        text,
        detail: detail.to_owned(),
        accept: Text::new("Try again").with("zh-TW", "再試一次"),
        ..Question::default()
    }
}

/// Finds a program. If there is none, the user can install it now.
pub fn find(is_rar: bool, user: &dyn User) -> Result<Program> {
    loop {
        if let Some(program) = search(is_rar) {
            return Ok(program);
        }
        let name = match is_rar && !cfg!(windows) {
            true => "unrar",
            false => "7-Zip",
        };
        let mut files = ["/etc/os-release", "/usr/lib/os-release"].iter();
        let about = files.find_map(|path| std::fs::read_to_string(path).ok());
        let how = match cfg!(windows) {
            true => Some("https://www.7-zip.org".to_owned()),
            false => installation(is_rar, &about.unwrap_or_default()),
        };
        let how = how.unwrap_or_else(|| name.to_owned());
        user.ask(&question(is_rar, &how))
            .map_err(|error| match error.kind {
                ErrorKind::Cancelled => {
                    let text = format!("this needs {name}, which is not installed");
                    VfsError::new(ErrorKind::Unsupported, text)
                }
                _ => error,
            })?;
    }
}

/// Whether there is a program for anything but RAR.
pub fn has_seven_zip() -> bool {
    search(false).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_fits_the_system() {
        let check = |about: &str, rar: &str, other: &str| {
            let found = [true, false].map(|is_rar| installation(is_rar, about));
            let found = found.map(Option::unwrap_or_default);
            assert_eq!(found, [rar, other].map(str::to_owned), "{about}");
        };
        check(
            "NAME=\"Debian GNU/Linux\"\nVERSION_ID=\"10\"\nID=debian\n",
            "sudo apt install unrar  # non-free",
            "sudo apt install p7zip-full",
        );
        check(
            "ID=debian\nVERSION_ID=\"13\"",
            "sudo apt install unrar  # non-free",
            "sudo apt install 7zip",
        );
        check(
            "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\nVERSION_ID=\"22.1\"",
            "sudo apt install unrar  # multiverse",
            "sudo apt install 7zip",
        );
        check(
            "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\nVERSION_ID=\"20261201\"",
            "sudo zypper install unrar",
            "sudo zypper install 7zip",
        );
        check("ID=arch", "sudo pacman -S unrar", "sudo pacman -S 7zip");
        check("ID=something\nVERSION_ID=3", "", "");
        check("", "", "");
    }
}
