//! Icons of programs. The menu of the desktop has an entry for most of them, which says how
//! the program is started and which icon it has.

use super::theme::{self, Theme};
use crate::programs::desktop::{self, Dirs, Starter, TERMINAL};
use std::{
    cmp::Reverse,
    fs,
    path::{Path, PathBuf},
};

pub struct Programs {
    starters: Vec<(Starter, Program)>,
    /// Folders with programs that need no path.
    search: Vec<PathBuf>,
    themes: Vec<Theme>,
    /// Folders with icons that belong to no theme.
    others: Vec<PathBuf>,
}

/// Where a program is.
struct Program {
    path: PathBuf,
    /// The same without links.
    real: PathBuf,
}

impl Program {
    fn find(program: &str, search: &[PathBuf]) -> Option<Self> {
        let path = if program.contains('/') {
            PathBuf::from(program)
        } else {
            let mut paths = search.iter().map(|folder| folder.join(program));
            paths.find(|path| path.is_file())?
        };
        let real = fs::canonicalize(&path).ok()?;
        Some(Self { path, real })
    }

    /// How sure it is that both are the same. `None` if they are not.
    fn closeness(&self, other: &Self) -> Option<u32> {
        let [a, b] = [&self.path, &other.path].map(|path| path.file_name());
        if self.path == other.path {
            return Some(2);
        }
        // Some programs start many others, and all of these are links to them.
        let real = self.real.file_name();
        if self.real == other.real && (a == b || real == a || real == b) {
            return Some(1);
        }
        (a == b).then_some(0)
    }
}

impl Programs {
    /// `themes` has the names of those that the desktop may use.
    pub fn read(dirs: &Dirs, search: &[PathBuf], places: &[PathBuf], themes: &[String]) -> Self {
        let mut themes = theme::with_parents(places, themes, theme::ANY);
        if themes.is_empty() {
            themes.extend(Theme::read(places, theme::LAST, theme::ANY));
        }
        let starters = desktop::starters(dirs).into_iter();
        let starters = starters.filter_map(|mut starter| {
            starter.words = essential(&starter.words).to_vec();
            let program = Program::find(starter.words.first()?, search)?;
            Some((starter, program))
        });
        Self {
            starters: starters.collect(),
            search: search.to_vec(),
            themes,
            others: dirs.data.iter().map(|dir| dir.join("pixmaps")).collect(),
        }
    }

    /// The icon of the entry that fits best to the words of a command line.
    pub fn icon(&self, words: &[String]) -> Option<String> {
        let (program, arguments) = essential(words).split_first()?;
        let program = Program::find(program, &self.search)?;
        let fitting = self.starters.iter().filter_map(|(starter, other)| {
            let closeness = program.closeness(other)?;
            let (common, others) = compare(arguments, &starter.words[1..])?;
            let rank = (closeness, common, Reverse(others), starter.is_shown);
            Some((rank, &starter.icon))
        });
        let mut fitting: Vec<_> = fitting.collect();
        fitting.sort_by(|(a, _), (b, _)| b.cmp(a));
        fitting.into_iter().find_map(|(_, icon)| self.find(icon))
    }

    /// The files with an icon of a theme, the best one first.
    pub fn files(&self, theme: usize, name: &str, pixels: u32) -> impl Iterator<Item = PathBuf> {
        let theme = self.themes.get(theme).into_iter();
        theme.flat_map(move |theme| theme.files(name, pixels))
    }

    /// The icon that an entry names: a path, or the number of a theme and a name.
    fn find(&self, icon: &str) -> Option<String> {
        if icon.starts_with('/') {
            return Path::new(icon).is_file().then(|| icon.to_owned());
        }
        // Names of files are wrong here, but common.
        let endings = [".png", ".svg", ".xpm"].into_iter();
        let name = endings
            .filter_map(|ending| icon.strip_suffix(ending))
            .next();
        let name = name.unwrap_or(icon);
        let theme = self.themes.iter().position(|theme| theme.has(name));
        theme
            .map(|theme| format!("{theme}/{name}"))
            .or_else(|| self.find_other(name))
    }

    fn find_other(&self, name: &str) -> Option<String> {
        let names = ["png", "svg"].map(|ending| format!("{name}.{ending}"));
        let files = self
            .others
            .iter()
            .flat_map(|folder| names.iter().map(|name| folder.join(name)));
        let file = files.into_iter().find(|file| file.is_file())?;
        file.into_os_string().into_string().ok()
    }
}

/// A command line without what only leads to the program: the terminal that it runs in, and
/// variables that are set for it.
fn essential(words: &[String]) -> &[String] {
    let words = words
        .strip_prefix(&TERMINAL.map(str::to_owned))
        .unwrap_or(words);
    match words.split_first() {
        Some((first, rest)) if ["env", "/usr/bin/env"].contains(&first.as_str()) => {
            let start = rest.iter().position(|word| !word.contains('='));
            &rest[start.unwrap_or(rest.len())..]
        }
        _ => words,
    }
}

/// How many arguments of an entry a command line has, and how many it does not have. Those
/// can only be options, since other words often say which program is started by another one.
fn compare(line: &[String], entry: &[String]) -> Option<(usize, usize)> {
    let (common, others): (Vec<&String>, Vec<_>) =
        entry.iter().partition(|word| line.contains(word));
    // Flatpak has words of its own for files.
    let is_option = |word: &&String| word.starts_with(['-', '@']);
    others
        .iter()
        .all(is_option)
        .then_some((common.len(), others.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    /// A computer with these programs, entries and icons. `/bin` is searched.
    struct Computer(tempfile::TempDir);

    impl Computer {
        fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        fn write(&self, name: &str, text: &str) {
            let file = self.0.path().join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }

        /// `ROOT` in lines stands for the folder of this computer.
        fn entry(&self, id: &str, exec: &str, icon: &str) {
            let root = self.0.path().to_str().unwrap();
            let lines = format!("Type=Application\nName=x\nExec={exec}\nIcon={icon}");
            let text = format!("[Desktop Entry]\n{}\n", lines.replace("ROOT", root));
            self.write(&format!("share/applications/{id}.desktop"), &text);
        }

        fn icon(&self, line: &str) -> Option<String> {
            let root = self.0.path();
            let dirs = Dirs {
                config: Vec::new(),
                data: vec![root.join("share")],
                desktops: Vec::new(),
            };
            let places = [root.join("share/icons")];
            let names = ["main".to_owned()];
            let programs = Programs::read(&dirs, &[root.join("bin")], &places, &names);
            let line = line.replace("ROOT", root.to_str().unwrap());
            let words: Vec<_> = line.split(' ').map(str::to_owned).collect();
            let icon = programs.icon(&words)?;
            Some(icon.replace(root.to_str().unwrap(), "ROOT"))
        }
    }

    /// Entries whose icons are files with the names of the entries.
    fn computer(programs: &[&str], entries: &[(&str, &str)]) -> Computer {
        let computer = Computer::new();
        for program in programs {
            computer.write(program, "");
        }
        for (id, exec) in entries {
            computer.write(&format!("icons/{id}"), "");
            computer.entry(id, exec, &format!("ROOT/icons/{id}"));
        }
        computer
    }

    #[test]
    fn programs_are_found_with_and_without_a_path() {
        let entries = [("a", "a %U"), ("b", "ROOT/opt/b"), ("gone", "gone")];
        let programs = ["bin/a", "opt/b", "mine/a", "bin/c"];
        let computer = computer(&programs, &entries);
        symlink(
            computer.0.path().join("opt/b"),
            computer.0.path().join("bin/other"),
        )
        .unwrap();
        for (line, icon) in [
            ("a", Some("a")),
            ("ROOT/bin/a {files}", Some("a")),
            // The same name is good enough if there is nothing better.
            ("ROOT/mine/a", Some("a")),
            ("other", Some("b")),
            ("c", None),
            ("gone", None),
            ("", None),
        ] {
            let icon = icon.map(|icon| format!("ROOT/icons/{icon}"));
            assert_eq!(computer.icon(line), icon, "{line}");
        }
    }

    #[test]
    fn arguments_tell_programs_apart() {
        let computer = computer(
            &[
                "bin/office",
                "bin/run",
                "bin/editor",
                "bin/top",
                "opt/editor",
            ],
            &[
                ("office", "office %U"),
                ("writer", "office --writer %U"),
                ("sheets", "office --calc %U"),
                (
                    "paint",
                    "ROOT/bin/run app --branch=stable --file org.paint @@u %U @@",
                ),
                ("play", "run app org.play"),
                ("editor", "ROOT/opt/editor --new-window %F"),
                ("top", "env LANG=C A=b top"),
            ],
        );
        for (line, icon) in [
            ("office", Some("office")),
            ("office --writer letter.odt", Some("writer")),
            ("office --calc", Some("sheets")),
            ("office --other", Some("office")),
            ("run app org.paint", Some("paint")),
            ("run app org.play", Some("play")),
            // Nobody knows this one.
            ("run app org.unknown", None),
            ("run", None),
            ("editor {folder}", Some("editor")),
            ("x-terminal-emulator -e top", Some("top")),
            ("top", Some("top")),
        ] {
            let icon = icon.map(|icon| format!("ROOT/icons/{icon}"));
            assert_eq!(computer.icon(line), icon, "{line}");
        }
    }

    #[test]
    fn many_programs_can_be_links_to_one() {
        let entries = [("a", "ROOT/bin/a"), ("b", "ROOT/bin/b")];
        let computer = computer(&["opt/all"], &entries);
        let bin = computer.0.path().join("bin");
        fs::create_dir(&bin).unwrap();
        for name in ["a", "b", "c"] {
            symlink(computer.0.path().join("opt/all"), bin.join(name)).unwrap();
        }
        assert_eq!(computer.icon("b").unwrap(), "ROOT/icons/b");
        assert_eq!(computer.icon("c"), None);
    }

    #[test]
    fn icons_come_from_themes_and_other_folders() {
        let computer = Computer::new();
        let theme = |parents: &str| {
            format!(
                "[Icon Theme]\nName=x\nInherits={parents}\nDirectories=apps\n\
                 [apps]\nSize=16\nContext=Applications\n"
            )
        };
        computer.write("share/icons/main/index.theme", &theme(""));
        computer.write("share/icons/hicolor/index.theme", &theme(""));
        computer.write("share/icons/main/apps/a.png", "");
        for name in ["a", "b"] {
            computer.write(&format!("share/icons/hicolor/apps/{name}.svg"), "");
        }
        computer.write("share/pixmaps/c.png", "");
        for (program, icon) in [("a", "a"), ("b", "b.png"), ("c", "c.xpm"), ("d", "d")] {
            computer.write(&format!("bin/{program}"), "");
            computer.entry(program, program, icon);
        }
        assert_eq!(computer.icon("a").unwrap(), "0/a");
        assert_eq!(computer.icon("b").unwrap(), "1/b");
        assert_eq!(computer.icon("c").unwrap(), "ROOT/share/pixmaps/c.png");
        assert_eq!(computer.icon("d"), None);
        // Without a theme, the one for all programs is left.
        computer.write("share/icons/main/index.theme", "");
        assert_eq!(computer.icon("a").unwrap(), "0/a");
        assert_eq!(computer.icon("b").unwrap(), "0/b");
    }

    #[test]
    fn hidden_entries_do_not_count() {
        let computer = computer(&["bin/a", "bin/b"], &[]);
        for (program, more) in [("a", "Hidden=true"), ("b", "NoDisplay=true")] {
            computer.write(&format!("icons/{program}"), "");
            computer.entry(program, program, &format!("ROOT/icons/{program}\n{more}"));
        }
        assert_eq!(computer.icon("a"), None);
        assert_eq!(computer.icon("b").unwrap(), "ROOT/icons/b");
    }
}
