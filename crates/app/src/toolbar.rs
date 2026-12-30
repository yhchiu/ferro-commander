//! What the user has in the bar above the panes, and the programs in it.

use crate::keys::Command;
use egui_phosphor::regular as icon;
use ferro_vfs::{LocalFs, VPath};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::LazyLock,
};

/// Texts that are empty mean the usual title or icon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Item {
    /// Something this program can do. The name can come from a newer version.
    Command {
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        icon: String,
    },
    /// A folder of this computer, the way the user writes it.
    Folder {
        path: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        title: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        icon: String,
    },
    /// Another program with its arguments, see [`arguments`].
    Program {
        line: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        title: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        icon: String,
    },
    Separator,
    /// Takes the room that is left, so that what follows is at the right.
    Space,
    /// Kept for the newer version that wrote it.
    #[serde(untagged)]
    Unknown(serde_json::Value),
}

impl Item {
    pub fn command(command: Command) -> Self {
        Self::Command {
            name: command.name().to_owned(),
            icon: String::new(),
        }
    }

    /// The icon to show. `None` for what this version does not know, and for
    /// what has no icon.
    pub fn icon(&self) -> Option<&'static str> {
        let (chosen, usual) = match self {
            Self::Command { name, icon } => (icon, Command::named(name)?.icon()),
            Self::Folder { icon, .. } => (icon, icon::FOLDER_SIMPLE),
            Self::Program { icon, .. } => (icon, icon::APP_WINDOW),
            Self::Separator | Self::Space | Self::Unknown(_) => return None,
        };
        Some(chosen_icon(chosen).unwrap_or(usual))
    }

    /// The command line of a program whose own icon the button has if there is one, because
    /// the user has not chosen another one.
    pub fn with_own_icon(&self) -> Option<&str> {
        match self {
            Self::Program { line, icon, .. } if chosen_icon(icon).is_none() => Some(line),
            _ => None,
        }
    }

    /// What the button is called.
    pub fn title(&self) -> String {
        let title = match self {
            Self::Folder { title, .. } | Self::Program { title, .. } => title.as_str(),
            _ => "",
        };
        if !title.is_empty() {
            return title.to_owned();
        }
        match self {
            Self::Command { name, .. } => {
                let known = Command::named(name).map(Command::title);
                known.unwrap_or(name).to_owned()
            }
            Self::Folder { path, .. } => match folder(path).name() {
                Some(name) => ferro_vfs::names::display(name).into_owned(),
                None => path.clone(),
            },
            Self::Program { line, .. } => {
                let program = words(line).and_then(|words| words.into_iter().next());
                let program = program.unwrap_or_else(|| line.clone());
                let name = Path::new(&program).file_name();
                name.map_or_else(String::new, |name| name.to_string_lossy().into_owned())
            }
            Self::Separator | Self::Space | Self::Unknown(_) => String::new(),
        }
    }

    /// Whether both open the same folder, or start the same with the same arguments.
    fn leads_where(&self, other: &Self) -> bool {
        let is_same = |a: &str, b: &str| match cfg!(windows) {
            true => a.eq_ignore_ascii_case(b),
            false => a == b,
        };
        match (self, other) {
            (Self::Folder { path: a, .. }, Self::Folder { path: b, .. }) => {
                is_same(folder(a).as_str(), folder(b).as_str())
            }
            (Self::Program { line: a, .. }, Self::Program { line: b, .. }) => {
                words(a).is_some_and(|a| {
                    let b = words(b).unwrap_or_default();
                    a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| is_same(a, b))
                })
            }
            _ => false,
        }
    }
}

/// `None` for the usual one, and for what only a newer version knows.
fn chosen_icon(name: &str) -> Option<&'static str> {
    let known = ICONS.iter().find(|(known, _)| *known == name);
    known.map(|(_, glyph)| *glyph)
}

/// Puts new items in front of the one at this place, or at the end. What is in the bar already
/// moves there and stays as it is.
pub fn add(items: &mut Vec<Item>, new: Vec<Item>, to: usize) {
    let mut to = to.min(items.len());
    for item in new {
        let known = items.iter().position(|known| known.leads_where(&item));
        let item = match known {
            Some(known) => {
                to -= usize::from(known < to);
                items.remove(known)
            }
            None => item,
        };
        items.insert(to, item);
        to += 1;
    }
}

/// The folder that a text means.
pub fn folder(path: &str) -> VPath {
    LocalFs::parse(path.trim(), &VPath::root())
}

/// The bar as long as the user has not changed it.
pub fn usual() -> &'static [Item] {
    static USUAL: LazyLock<Vec<Item>> = LazyLock::new(|| {
        let mut items = vec![Item::command(Command::Sidebar), Item::Separator];
        let left = [
            Command::NewFolder,
            Command::NewFile,
            Command::Swap,
            Command::SameFolder,
            Command::Search,
            Command::MultiRename,
            Command::Connect,
            Command::Terminal,
        ];
        items.extend(left.map(Item::command));
        items.push(Item::Space);
        let right = [Command::Hidden, Command::Theme, Command::Settings];
        items.extend(right.map(Item::command));
        items
    });
    &USUAL
}

/// Icons to choose from. The names are used in the settings.
pub const ICONS: &[(&str, &str)] = &[
    ("folder", icon::FOLDER_SIMPLE),
    ("folder-star", icon::FOLDER_STAR),
    ("folder-lock", icon::FOLDER_LOCK),
    ("folder-user", icon::FOLDER_USER),
    ("house", icon::HOUSE),
    ("briefcase", icon::BRIEFCASE),
    ("archive", icon::ARCHIVE),
    ("trash", icon::TRASH),
    ("drive", icon::HARD_DRIVE),
    ("usb", icon::USB),
    ("cloud", icon::CLOUD),
    ("server", icon::HARD_DRIVES),
    ("globe", icon::GLOBE),
    ("download", icon::DOWNLOAD_SIMPLE),
    ("upload", icon::UPLOAD_SIMPLE),
    ("image", icon::IMAGE),
    ("camera", icon::CAMERA),
    ("palette", icon::PALETTE),
    ("music", icon::MUSIC_NOTE),
    ("video", icon::VIDEO_CAMERA),
    ("play", icon::PLAY),
    ("book", icon::BOOK_OPEN),
    ("file", icon::FILE),
    ("text", icon::FILE_TEXT),
    ("code", icon::CODE),
    ("terminal", icon::TERMINAL_WINDOW),
    ("app", icon::APP_WINDOW),
    ("wrench", icon::WRENCH),
    ("gear", icon::GEAR_SIX),
    ("package", icon::PACKAGE),
    ("bug", icon::BUG),
    ("git", icon::GIT_BRANCH),
    ("database", icon::DATABASE),
    ("calculator", icon::CALCULATOR),
    ("chart", icon::CHART_BAR),
    ("mail", icon::ENVELOPE),
    ("chat", icon::CHAT_CIRCLE),
    ("printer", icon::PRINTER),
    ("lock", icon::LOCK),
    ("star", icon::STAR),
    ("heart", icon::HEART),
    ("flag", icon::FLAG),
    ("bookmark", icon::BOOKMARK_SIMPLE),
    ("lightning", icon::LIGHTNING),
];

/// Splits a command line into words. Quotation marks keep words with spaces
/// together. `None` if one is missing.
///
/// A backslash means nothing special, because Windows uses it for paths. There,
/// names may also contain the single quotation mark.
pub fn words(line: &str) -> Option<Vec<String>> {
    let quotes: &[char] = if cfg!(windows) { &['"'] } else { &['"', '\''] };
    let mut words = Vec::new();
    // `None` between words, since "" is a word too.
    let mut word: Option<String> = None;
    let mut open = None;
    for letter in line.chars() {
        if open == Some(letter) {
            open = None;
        } else if open.is_none() && quotes.contains(&letter) {
            open = Some(letter);
            word.get_or_insert_default();
        } else if open.is_none() && letter.is_whitespace() {
            words.extend(word.take());
        } else {
            word.get_or_insert_default().push(letter);
        }
    }
    words.extend(word);
    open.is_none().then_some(words)
}

/// Writes a word so that [`words`] finds it again. `None` if there is no way.
pub fn quoted(word: &str) -> Option<String> {
    let is_special = |letter: char| letter.is_whitespace() || letter == '"' || letter == '\'';
    if !word.is_empty() && !word.contains(is_special) {
        return Some(word.to_owned());
    }
    if cfg!(windows) && word.contains('"') {
        return None;
    }
    // Parts next to each other are one word, so every sort of quotation mark has the other one
    // around it.
    let parts = word.split('"').map(|part| match part.is_empty() {
        true => String::new(),
        false => format!("\"{part}\""),
    });
    let line = parts.collect::<Vec<_>>().join("'\"'");
    Some(if line.is_empty() {
        "\"\"".to_owned()
    } else {
        line
    })
}

/// What a program can be told about the panes. On servers there are no paths
/// that other programs understand.
#[derive(Debug, Default, Clone)]
pub struct Places {
    /// The folder of the active pane.
    pub folder: Option<PathBuf>,
    /// The folder of the other one.
    pub other: Option<PathBuf>,
    /// The item under the cursor.
    pub file: Option<PathBuf>,
    /// The marked items, or the one under the cursor.
    pub files: Vec<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Problem {
    /// Nothing to start
    Empty,
    /// A quotation mark is missing.
    Quote,
    /// The files are on a server.
    NotLocal,
}

/// The command line of a program that gets files, at the end if the line does not say
/// where.
pub fn with_files(line: &str, places: &Places) -> Result<Vec<OsString>, Problem> {
    let mut words = words(line).ok_or(Problem::Quote)?;
    if words.is_empty() {
        return Err(Problem::Empty);
    }
    let has_place = |word: &String| word.contains("{file}") || word.contains("{files}");
    if !words.iter().any(has_place) {
        words.push("{files}".to_owned());
    }
    fill_words(&words, places)
}

/// Turns the command line of a program into the program and its arguments.
///
/// `{folder}` and `{other}` are the folders of the panes, `{file}` is the item
/// under the cursor. A word with `{files}` is repeated for each chosen item. Words
/// for files are left out if there is none.
pub fn arguments(line: &str, places: &Places) -> Result<Vec<OsString>, Problem> {
    fill_words(&words(line).ok_or(Problem::Quote)?, places)
}

fn fill_words(words: &[String], places: &Places) -> Result<Vec<OsString>, Problem> {
    let mut all = Vec::new();
    for word in words {
        let has = |name: &str| word.contains(name);
        let is_local =
            places.folder.is_some() || !(has("{folder}") || has("{file}") || has("{files}"));
        if !is_local || has("{other}") && places.other.is_none() {
            return Err(Problem::NotLocal);
        }
        if has("{file}") && places.file.is_none() {
            continue;
        }
        if has("{files}") {
            let files = places.files.iter();
            all.extend(files.map(|file| fill(word, places, Some(file))));
        } else {
            all.push(fill(word, places, None));
        }
    }
    match all.first() {
        Some(program) if !program.is_empty() => Ok(all),
        _ => Err(Problem::Empty),
    }
}

/// Puts paths into a word. They are not always valid Unicode.
fn fill(word: &str, places: &Places, one: Option<&PathBuf>) -> OsString {
    let known = [
        ("{folder}", places.folder.as_ref()),
        ("{other}", places.other.as_ref()),
        ("{file}", places.file.as_ref()),
        ("{files}", one),
    ];
    let mut filled = OsString::new();
    let mut rest = word;
    while let Some(start) = rest.find('{') {
        let (before, from) = rest.split_at(start);
        filled.push(before);
        let found = known.iter().find(|(name, _)| from.starts_with(name));
        let length = if let Some((name, Some(path))) = found {
            filled.push(path);
            name.len()
        } else {
            filled.push("{");
            1
        };
        rest = &from[length..];
    }
    filled.push(rest);
    filled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_split_into_words() {
        let split = |line: &str| words(line).unwrap();
        assert_eq!(split("  gimp  -n\ta.png "), ["gimp", "-n", "a.png"]);
        assert_eq!(split(r#""a b" --x="c d"e """#), ["a b", "--x=c de", ""]);
        assert_eq!(split(r"C:\Tools\x.exe \n"), [r"C:\Tools\x.exe", r"\n"]);
        assert!(split(" ").is_empty());
        assert_eq!(words(r#"a "b c"#), None);
        if cfg!(windows) {
            assert_eq!(split(r"C:\Bob's\x.exe"), [r"C:\Bob's\x.exe"]);
        } else {
            assert_eq!(
                split(r#"sh -c 'echo "a b"'"#),
                ["sh", "-c", r#"echo "a b""#]
            );
        }
    }

    #[test]
    fn quoted_words_are_found_again() {
        assert_eq!(quoted("/usr/bin/gimp").as_deref(), Some("/usr/bin/gimp"));
        assert_eq!(quoted("/a b").as_deref(), Some("\"/a b\""));
        for word in ["a", "a b", "it's", "", "\"", "a \"b\" c's", "\"\"'"] {
            let Some(line) = quoted(word) else {
                assert!(cfg!(windows) && word.contains('"'), "{word}");
                continue;
            };
            assert_eq!(words(&line).unwrap(), [word], "{line}");
            assert_eq!(words(&format!("x {line} y")).unwrap().len(), 3);
        }
    }

    #[test]
    fn new_items_go_between_others() {
        let folder = |path: &str, title: &str| Item::Folder {
            path: path.into(),
            title: title.into(),
            icon: String::new(),
        };
        let program = |line: &str| Item::Program {
            line: line.into(),
            title: String::new(),
            icon: String::new(),
        };
        let names = |items: &[Item]| {
            let names = items.iter().map(Item::title);
            names.collect::<Vec<_>>().join(" ")
        };
        let old = [folder("/a", "A"), program("b"), folder("/c", "C")];
        let after = |new: Vec<Item>, to: usize| {
            let mut items = old.to_vec();
            add(&mut items, new, to);
            names(&items)
        };
        assert_eq!(after(vec![program("x"), folder("/y", "")], 1), "A x y b C");
        assert_eq!(after(vec![program("x")], 0), "x A b C");
        // The bar has become shorter meanwhile.
        assert_eq!(after(vec![program("x")], 9), "A b C x");
        // These are there already, and keep the names from the user.
        assert_eq!(after(vec![folder("/c", ""), program("x")], 0), "C x A b");
        assert_eq!(after(vec![folder("/a/", ""), program("x")], 3), "b C A x");
        assert_eq!(after(vec![program("  b ")], 1), "A b C");
        assert_eq!(after(vec![program("b")], 2), "A b C");
        assert_eq!(after(vec![program("b -x")], 3), "A b C b");
        assert_eq!(after(vec![program("x"), program("x")], 3), "A b C x");
        // Something without an address is never the same.
        let mut lines = vec![Item::Separator];
        add(&mut lines, vec![Item::Separator], 1);
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn placeholders_become_paths() {
        let places = Places {
            folder: Some("/here it is".into()),
            other: Some("/there".into()),
            file: Some("/here it is/{folder}".into()),
            files: vec!["/a b".into(), "/c".into()],
        };
        let fill = |line: &str| arguments(line, &places).unwrap();
        assert_eq!(fill("x"), ["x"]);
        assert_eq!(
            fill("x {folder} -o{other}/y"),
            ["x", "/here it is", "-o/there/y"]
        );
        // What is filled in is not looked at again.
        assert_eq!(fill("x {file}"), ["x", "/here it is/{folder}"]);
        assert_eq!(fill("x {files} -y"), ["x", "/a b", "/c", "-y"]);
        assert_eq!(fill("x --in={files}"), ["x", "--in=/a b", "--in=/c"]);
        assert_eq!(fill("x {a} {} { }"), ["x", "{a}", "{}", "{", "}"]);

        let nothing_chosen = Places {
            file: None,
            files: Vec::new(),
            ..places.clone()
        };
        let line = "x {file} --in={files} {folder}";
        assert_eq!(
            arguments(line, &nothing_chosen).unwrap(),
            ["x", "/here it is"]
        );
        assert_eq!(arguments("{file}", &nothing_chosen), Err(Problem::Empty));
        assert_eq!(arguments("", &places), Err(Problem::Empty));
        assert_eq!(arguments("x 'a", &places).is_err(), !cfg!(windows));
        assert_eq!(arguments("x \"a", &places), Err(Problem::Quote));
    }

    #[test]
    fn files_go_to_the_end_unless_a_line_says_where() {
        let places = Places {
            folder: Some("/a b".into()),
            other: None,
            file: Some("/a b/c d.txt".into()),
            files: vec!["/a b/c d.txt".into()],
        };
        let filled = |line: &str| with_files(line, &places);
        let words = |words: &[&str]| Ok(words.iter().map(OsString::from).collect::<Vec<_>>());
        assert_eq!(filled("gedit"), words(&["gedit", "/a b/c d.txt"]));
        assert_eq!(
            filled(r#" "/opt/my editor/run"  --wait "#),
            words(&["/opt/my editor/run", "--wait", "/a b/c d.txt"])
        );
        assert_eq!(
            filled("vi --file={file} -R"),
            words(&["vi", "--file=/a b/c d.txt", "-R"])
        );
        assert_eq!(filled("vi {files}"), words(&["vi", "/a b/c d.txt"]));
        assert_eq!(filled("  "), Err(Problem::Empty));
        assert_eq!(filled(r#""vi"#), Err(Problem::Quote));
    }

    #[test]
    fn programs_cannot_have_paths_of_servers() {
        let server = Places::default();
        assert_eq!(arguments("x -y", &server).unwrap(), ["x", "-y"]);
        for line in ["x {file}", "x {files}", "x {folder}", "x {other}"] {
            assert_eq!(arguments(line, &server), Err(Problem::NotLocal), "{line}");
        }
    }

    #[test]
    fn every_command_has_a_name() {
        for &command in Command::ALL {
            assert_eq!(Command::named(command.name()), Some(command));
        }
        // These are in the files of users and must not change.
        assert_eq!(Command::named("NewFolder"), Some(Command::NewFolder));
        assert_eq!(Command::named("newfolder"), None);
    }

    #[test]
    fn what_newer_versions_know_is_kept() {
        let text = r#"[
            {"kind":"command","name":"Copy"},
            {"kind":"command","name":"FlyToTheMoon"},
            {"kind":"separator"},
            {"kind":"space"},
            {"kind":"folder","path":"/a/b","icon":"star"},
            {"kind":"program","line":"\"/opt/x y/gimp\" {files}","title":"","icon":"from the future"},
            {"kind":"menu","items":[1,2]},
            {"kind":"folder"},
            7
        ]"#;
        let items: Vec<Item> = serde_json::from_str(text).unwrap();
        let icons: Vec<_> = items.iter().map(Item::icon).collect();
        assert_eq!(icons[0], Some(Command::Copy.icon()));
        assert_eq!(icons[1..4], [None; 3]);
        assert_eq!(icons[4..6], [Some(icon::STAR), Some(icon::APP_WINDOW)]);
        assert_eq!(icons[6..], [None; 3]);
        let titles: Vec<_> = items.iter().map(Item::title).collect();
        assert_eq!(titles[1], "FlyToTheMoon");
        assert_eq!(titles[4..6], ["b", "gimp"]);
        assert!(matches!(items[6], Item::Unknown(_)));

        let saved = serde_json::to_value(&items).unwrap();
        let mut before: serde_json::Value = serde_json::from_str(text).unwrap();
        before[5].as_object_mut().unwrap().remove("title");
        assert_eq!(saved, before);
    }

    #[test]
    fn the_usual_bar_is_complete() {
        for item in usual() {
            let has_icon = item.icon().is_some();
            assert_eq!(has_icon, matches!(item, Item::Command { .. }), "{item:?}");
        }
        let mut names: Vec<_> = ICONS.iter().map(|(name, _)| name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ICONS.len());
    }
}
