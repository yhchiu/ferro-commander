//! Programs as desktops that follow freedesktop.org register them: every program
//! has a file that says how to start it and which types of files it opens. Other
//! files know the types, and which programs the user prefers.

use super::{Offer, Player, Registered};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

/// Where the files are. The first ones are more important, and the user's own.
#[derive(Clone)]
pub struct Dirs {
    pub config: Vec<PathBuf>,
    pub data: Vec<PathBuf>,
    /// Names of the running desktop in small letters, which can have preferences
    /// of its own.
    pub desktops: Vec<String>,
}

impl Dirs {
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "only the tests are for all systems")
    )]
    pub fn of_the_system() -> Self {
        let list = |name: &str, usual: &str| -> Vec<PathBuf> {
            let value = std::env::var(name).ok().filter(|value| !value.is_empty());
            let value = value.unwrap_or_else(|| usual.to_owned());
            std::env::split_paths(&value).collect()
        };
        let home = std::env::var("HOME").unwrap_or_default();
        let mut config = list("XDG_CONFIG_HOME", &format!("{home}/.config"));
        config.truncate(1);
        config.extend(list("XDG_CONFIG_DIRS", "/etc/xdg"));
        let mut data = list("XDG_DATA_HOME", &format!("{home}/.local/share"));
        data.truncate(1);
        data.extend(list("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
        let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        Self {
            config,
            data,
            desktops: desktops.split(':').map(str::to_lowercase).collect(),
        }
    }

    /// The files with preferences, beginning with the most important.
    fn preferences(&self) -> Vec<PathBuf> {
        let data = self.data.iter().map(|dir| dir.join("applications"));
        let mut files = Vec::new();
        for dir in self.config.iter().cloned().chain(data) {
            let of_desktops = self.desktops.iter().filter(|name| !name.is_empty());
            files.extend(of_desktops.map(|name| dir.join(format!("{name}-mimeapps.list"))));
            files.push(dir.join("mimeapps.list"));
        }
        files
    }

    /// Lines of the files about types that have this name.
    fn lines_about_types(&self, name: &str) -> Vec<String> {
        let files = self.data.iter().map(|dir| dir.join("mime").join(name));
        let texts = files.filter_map(|file| fs::read_to_string(file).ok());
        let texts: Vec<_> = texts.collect();
        let lines = texts.iter().flat_map(|text| text.lines());
        lines
            .filter(|line| !line.starts_with('#'))
            .map(str::to_owned)
            .collect()
    }

    /// Lines such as `type:value`. The first one counts if there are several.
    #[cfg(target_os = "linux")]
    pub fn values_of_types(&self, name: &str) -> HashMap<String, String> {
        let mut values = HashMap::new();
        for line in self.lines_about_types(name) {
            if let Some((kind, value)) = line.split_once(':') {
                let value = || value.trim_end().to_owned();
                values.entry(kind.to_owned()).or_insert_with(value);
            }
        }
        values
    }
}

/// Values by group and key.
pub type Groups = HashMap<String, HashMap<String, String>>;

pub fn groups(text: &str) -> Groups {
    let mut groups = Groups::new();
    let mut name = String::new();
    for line in text.lines().map(str::trim) {
        if let Some(title) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            name = title.to_owned();
        } else if !line.starts_with('#')
            && let Some((key, value)) = line.split_once('=')
        {
            let group = groups.entry(name.clone()).or_default();
            let key = key.trim_end().to_owned();
            // The first one counts if there are several.
            group
                .entry(key)
                .or_insert_with(|| value.trim_start().to_owned());
        }
    }
    groups
}

fn list(text: &str) -> impl Iterator<Item = &str> {
    text.split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
}

/// Names of files, and the types that they stand for.
pub struct Types {
    patterns: Vec<Pattern>,
    /// Types with those that they also belong to.
    parents: Vec<String>,
}

struct Pattern {
    weight: u32,
    kind: String,
    glob: String,
    is_exact: bool,
}

impl Pattern {
    fn read(line: &str) -> Option<Self> {
        let mut parts = line.splitn(4, ':');
        let (weight, kind, glob) = (parts.next()?, parts.next()?, parts.next()?);
        let is_exact = parts.next().is_some_and(|flags| flags.contains("cs"));
        Some(Self {
            weight: weight.parse().unwrap_or(50),
            kind: kind.to_owned(),
            glob: match is_exact {
                true => glob.to_owned(),
                false => glob.to_lowercase(),
            },
            is_exact,
        })
    }
}

impl Types {
    pub fn read(dirs: &Dirs) -> Self {
        let lines = dirs.lines_about_types("globs2");
        let patterns = lines.iter().filter_map(|line| Pattern::read(line));
        Self {
            patterns: patterns.collect(),
            parents: dirs.lines_about_types("subclasses"),
        }
    }

    /// The type of files with this name, if it says something about that.
    pub fn of(&self, name: &str) -> Option<String> {
        let small = name.to_lowercase();
        let mut best: Option<&Pattern> = None;
        for pattern in &self.patterns {
            let name = if pattern.is_exact { name } else { &small };
            let rank = |pattern: &Pattern| (pattern.weight, pattern.glob.len());
            if best.is_none_or(|best| rank(pattern) > rank(best)) && is_match(&pattern.glob, name) {
                best = Some(pattern);
            }
        }
        best.map(|pattern| pattern.kind.clone())
    }

    /// A type followed by those that it also belongs to, such as a program text,
    /// which is a text.
    pub fn with_parents(&self, kind: String) -> Vec<String> {
        let mut kinds = vec![kind];
        let mut index = 0;
        while index < kinds.len() {
            for line in &self.parents {
                if let Some((child, parent)) = line.split_once(' ')
                    && child == kinds[index]
                    && !kinds.iter().any(|kind| kind == parent)
                {
                    kinds.push(parent.to_owned());
                }
            }
            index += 1;
        }
        let text = "text/plain";
        if kinds.iter().any(|kind| kind.starts_with("text/")) && !kinds.iter().any(|k| k == text) {
            kinds.push(text.to_owned());
        }
        // This is said about everything.
        kinds.retain(|kind| kind != "application/octet-stream");
        kinds
    }
}

/// Nearly all patterns are endings or whole names.
fn is_match(glob: &str, name: &str) -> bool {
    match glob.strip_prefix('*') {
        Some(end) if !end.contains(['*', '?', '[']) => name.ends_with(end),
        _ if !glob.contains(['*', '?', '[']) => glob == name,
        _ => ferro_core::pattern::Pattern::new(glob).matches(name),
    }
}

struct App {
    id: String,
    name: String,
    exec: String,
    in_terminal: bool,
    takes_addresses: bool,
    is_shown: bool,
    kinds: Vec<String>,
}

/// Ids and texts of the files of all programs, in no order.
fn files(dirs: &Dirs) -> Vec<(String, String)> {
    let mut known = HashSet::new();
    let mut files = Vec::new();
    for dir in &dirs.data {
        let root = dir.join("applications");
        let mut folders = vec![(root, String::new())];
        while let Some((folder, prefix)) = folders.pop() {
            let entries = fs::read_dir(folder).into_iter().flatten().flatten();
            for entry in entries {
                let name = entry.file_name().to_string_lossy().into_owned();
                let id = format!("{prefix}{name}");
                if entry.path().is_dir() {
                    folders.push((entry.path(), format!("{id}-")));
                } else if name.ends_with(".desktop")
                    // The user can replace the file of the system.
                    && known.insert(id.clone())
                    && let Ok(text) = fs::read_to_string(entry.path())
                {
                    files.push((id, text));
                }
            }
        }
    }
    files
}

/// All programs, in no order.
fn apps(dirs: &Dirs, languages: &[String]) -> Vec<App> {
    let aliases = dirs.lines_about_types("aliases");
    let aliases: HashMap<_, _> = aliases
        .iter()
        .filter_map(|line| line.split_once(' '))
        .collect();
    let files = files(dirs).into_iter();
    let apps = files.filter_map(|(id, text)| app(id, &text, languages, &aliases));
    apps.collect()
}

/// How the menu of the desktop starts a program, and its icon there.
#[cfg(target_os = "linux")]
pub struct Starter {
    /// The program and its arguments, without those for files.
    pub words: Vec<String>,
    /// The name in the theme, or a path.
    pub icon: String,
    /// Whether the menu shows it.
    pub is_shown: bool,
}

/// All programs with icons, in no order.
#[cfg(target_os = "linux")]
pub fn starters(dirs: &Dirs) -> Vec<Starter> {
    let read = |(_, text): (String, String)| {
        let mut groups = groups(&text);
        let values = groups.remove("Desktop Entry")?;
        let is = |key: &str| values.get(key).is_some_and(|value| value == "true");
        let icon = values.get("Icon").filter(|icon| !icon.is_empty())?;
        let is_program = values.get("Type").is_some_and(|kind| kind == "Application");
        let (_, words) = launcher(&text, &[]).filter(|_| is_program && !is("Hidden"))?;
        Some(Starter {
            words,
            icon: unescape(icon),
            is_shown: !is("NoDisplay"),
        })
    };
    files(dirs).into_iter().filter_map(read).collect()
}

fn app(id: String, text: &str, languages: &[String], aliases: &HashMap<&str, &str>) -> Option<App> {
    let mut groups = groups(text);
    let values = groups.remove("Desktop Entry")?;
    let get = |key: &str| values.get(key).map(String::as_str);
    let is = |key: &str| get(key) == Some("true");
    if get("Type") != Some("Application") || is("Hidden") {
        return None;
    }
    if let Some(program) = get("TryExec")
        && !exists(program)
    {
        return None;
    }
    let translated = |language: &String| get(&format!("Name[{language}]"));
    let name = languages.iter().find_map(translated).or(get("Name"))?;
    let kinds = list(get("MimeType").unwrap_or_default());
    let kinds = kinds.map(|kind| (*aliases.get(kind).unwrap_or(&kind)).to_owned());
    let exec = unescape(get("Exec")?);
    Some(App {
        name: unescape(name),
        takes_addresses: takes_addresses(&exec, get("X-KDE-Protocols")),
        exec,
        in_terminal: is("Terminal"),
        is_shown: !is("NoDisplay"),
        kinds: kinds.collect(),
        id,
    })
}

/// Whether a program can read from the web. Some say what else they know besides files.
fn takes_addresses(exec: &str, protocols: Option<&str>) -> bool {
    let has_place = |word: &String| {
        // Two of them mean one that is meant as it is.
        let word = word.replace("%%", "");
        word.contains("%u") || word.contains("%U")
    };
    let mut protocols = protocols.map(|list| list.split([',', ';']).map(str::trim));
    split(exec).iter().any(has_place)
        && protocols
            .as_mut()
            .is_none_or(|list| list.any(|protocol| protocol == "http"))
}

fn exists(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).exists();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| dir.join(program).exists())
}

/// Texts in these files write some characters in another way.
fn unescape(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text.chars();
    while let Some(character) = rest.next() {
        if character != '\\' {
            plain.push(character);
            continue;
        }
        match rest.next() {
            Some('s') => plain.push(' '),
            Some('n') => plain.push('\n'),
            Some('t') => plain.push('\t'),
            Some('r') => plain.push('\r'),
            Some('\\') | None => plain.push('\\'),
            Some(other) => plain.extend(['\\', other]),
        }
    }
    plain
}

/// The languages of the user as these files write them, the best ones first.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn languages() -> Vec<String> {
    let locales = sys_locale::get_locales().flat_map(|locale| {
        let locale = locale.replace('-', "_");
        let language = locale.split('_').next().map(str::to_owned);
        [Some(locale), language]
    });
    locales.flatten().collect()
}

/// The programs that show folders, without the one that has this file.
pub fn offer_for_folders(dirs: &Dirs, languages: &[String], without: &str) -> Offer {
    let mut programs = programs(dirs, languages, &["inode/directory".to_owned()]);
    programs.retain(|program| {
        let words = split(&program.line);
        let file = words.first().and_then(|word| Path::new(word).file_name());
        file.is_none_or(|file| file != without)
    });
    Offer {
        programs,
        kind: None,
    }
}

/// The programs for a file. `is_text` helps if the name says nothing.
pub fn offer(
    dirs: &Dirs,
    languages: &[String],
    name: &str,
    is_text: impl FnOnce() -> bool,
) -> Offer {
    let types = Types::read(dirs);
    let kind = types
        .of(name)
        .or_else(|| is_text().then(|| "text/plain".to_owned()));
    let kinds = kind.clone().map(|kind| types.with_parents(kind));
    Offer {
        programs: programs(dirs, languages, &kinds.unwrap_or_default()),
        kind,
    }
}

/// All programs, beginning with the best for files of these types.
fn programs(dirs: &Dirs, languages: &[String], kinds: &[String]) -> Vec<Registered> {
    let preferences = dirs.preferences().into_iter();
    let preferences: Vec<_> = preferences
        .filter_map(|file| fs::read_to_string(file).ok())
        .map(|text| groups(&text))
        .collect();
    let apps = apps(dirs, languages);

    // Ids of programs, beginning with the best.
    let mut fitting: Vec<&str> = Vec::new();
    let mut usual = None;
    for kind in kinds {
        let mut removed = HashSet::new();
        let mut found = Vec::new();
        let said = |group: &str, preferences: &'_ Groups| -> Vec<String> {
            let ids = preferences.get(group).and_then(|group| group.get(kind));
            list(ids.map_or("", String::as_str))
                .map(str::to_owned)
                .collect()
        };
        for preferences in &preferences {
            found.extend(said("Default Applications", preferences));
        }
        let count = found.len();
        for preferences in &preferences {
            let added = said("Added Associations", preferences);
            found.extend(added.into_iter().filter(|id| !removed.contains(id)));
            removed.extend(said("Removed Associations", preferences));
        }
        let exists = |id: &String| apps.iter().position(|app| app.id == *id);
        let default = found[..count].iter().find_map(exists);
        if usual.is_none() && default.is_some() {
            usual = default;
        }
        let of_kind = apps.iter().filter(|app| {
            app.kinds.iter().any(|other| other == kind) && !removed.contains(&app.id)
        });
        let mut declared: Vec<_> = of_kind.collect();
        declared.sort_by_key(|app| app.name.to_lowercase());
        let found = default
            .into_iter()
            .chain(found[count..].iter().filter_map(exists));
        let found = found.map(|index| &apps[index]).chain(declared);
        for app in found {
            if !fitting.contains(&app.id.as_str()) {
                fitting.push(&app.id);
            }
        }
    }

    let rank = |app: &App| fitting.iter().position(|id| *id == app.id);
    let shown = apps
        .iter()
        .filter(|app| app.is_shown || rank(app).is_some());
    let mut shown: Vec<_> = shown.collect();
    shown.sort_by_key(|app| (rank(app).unwrap_or(usize::MAX), app.name.to_lowercase()));
    let usual = usual.map(|index| apps[index].id.clone());
    let programs = shown.into_iter().map(|app| Registered {
        name: app.name.clone(),
        is_usual: usual.as_ref() == Some(&app.id),
        fits: rank(app).is_some(),
        line: app.exec.clone(),
        in_terminal: app.in_terminal,
        takes_addresses: app.takes_addresses,
        id: app.id.clone(),
    });
    programs.collect()
}

/// The program and its arguments for a file, or for an address if it takes them.
pub fn words(program: &Registered, file: &Path) -> Vec<OsString> {
    let (mut words, has_file) = fill(&program.line, &program.name, Some(file));
    if !has_file {
        words.push(file.into());
    }
    if program.in_terminal {
        words.splice(0..0, TERMINAL.map(Into::into));
    }
    words
}

/// The same for an address, and for those of subtitles if the player takes them.
pub fn words_to_play(program: &Registered, address: &str, subtitles: &[String]) -> Vec<OsString> {
    let mut words = words(program, Path::new(address));
    // Flatpak and others come before the player.
    let player = words.iter().enumerate();
    let player = player.filter_map(|(index, word)| Some((index, Player::of(word.to_str()?)?)));
    if let Some((index, player)) = { player }.next() {
        let (arguments, is_before) = player.arguments(subtitles);
        let at = if is_before { index + 1 } else { words.len() };
        words.splice(at..at, arguments.into_iter().map(OsString::from));
    }
    words
}

/// Name, program and arguments from the file of a program, without those for files. `None` if
/// there is nothing to start.
pub fn launcher(text: &str, languages: &[String]) -> Option<(String, Vec<String>)> {
    let mut groups = groups(text);
    let values = groups.remove("Desktop Entry")?;
    let get = |key: &str| values.get(key).map(String::as_str);
    let translated = |language: &String| get(&format!("Name[{language}]"));
    let name = languages.iter().find_map(translated).or(get("Name"));
    let name = unescape(name.unwrap_or_default());
    let mut words: Vec<String> = match get("Type") {
        Some("Application") => {
            let (words, _) = fill(&unescape(get("Exec")?), &name, None);
            let words = words.into_iter().map(OsString::into_string);
            words.collect::<Result<_, _>>().ok()?
        }
        // Mostly a page
        Some("Link") => vec!["xdg-open".to_owned(), unescape(get("URL")?)],
        _ => return None,
    };
    if words.is_empty() {
        return None;
    }
    if get("Terminal") == Some("true") {
        words.splice(0..0, TERMINAL.map(str::to_owned));
    }
    Some((name, words))
}

/// What starts a program in a terminal.
pub const TERMINAL: [&str; 2] = ["x-terminal-emulator", "-e"];

/// Splits the line of a program with this name into words, and fills in the file. Also returns
/// whether there was a place for one. Without a file, words with such a place are left out.
fn fill(line: &str, name: &str, file: Option<&Path>) -> (Vec<OsString>, bool) {
    let mut words = Vec::new();
    let mut has_file = false;
    for word in split(line) {
        match word.as_str() {
            "%f" | "%F" | "%u" | "%U" => {
                has_file = true;
                words.extend(file.map(OsString::from));
                continue;
            }
            // Its icon, and codes that were in use once.
            "%i" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => continue,
            _ => {}
        }
        let mut filled = OsString::new();
        let mut is_complete = true;
        let mut rest = word.chars();
        while let Some(character) = rest.next() {
            if character != '%' {
                filled.push(character.encode_utf8(&mut [0; 4]));
                continue;
            }
            match rest.next() {
                Some('f' | 'F' | 'u' | 'U') => {
                    has_file = true;
                    is_complete &= file.is_some();
                    filled.push(file.unwrap_or(Path::new("")));
                }
                Some('c') => filled.push(name),
                Some('%') => filled.push("%"),
                _ => {}
            }
        }
        if is_complete {
            words.push(filled);
        }
    }
    (words, has_file)
}

/// Splits a line at spaces outside of quotation marks. In these, a backslash
/// makes the next character an ordinary one.
fn split(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut is_quoted = false;
    let mut rest = line.chars();
    while let Some(character) = rest.next() {
        match character {
            '"' => {
                is_quoted ^= true;
                word.get_or_insert_default();
            }
            '\\' if is_quoted => word.get_or_insert_default().extend(rest.next()),
            ' ' if !is_quoted => words.extend(word.take()),
            _ => word.get_or_insert_default().push(character),
        }
    }
    words.extend(word);
    words
}

/// Makes a program the one that opens files of this type.
pub fn make_usual(dirs: &Dirs, kind: &str, id: &str) -> io::Result<()> {
    let folder = dirs.config.first().ok_or(io::ErrorKind::NotFound)?;
    fs::create_dir_all(folder)?;
    let file = folder.join("mimeapps.list");
    // Some keep their settings elsewhere and have links here.
    let file = fs::canonicalize(&file).unwrap_or(file);
    let old = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let new = with_usual(&old, kind, id);
    // The file has the preferences of all programs, so it is never half written.
    let draft = file.with_extension(format!("ferro-{}", std::process::id()));
    fs::write(&draft, new)?;
    fs::rename(draft, file)
}

/// The preferences with a new program for a type. Everything else stays.
fn with_usual(text: &str, kind: &str, id: &str) -> String {
    let others = groups(text);
    let others = others
        .get("Added Associations")
        .and_then(|group| group.get(kind));
    let others = list(others.map_or("", String::as_str)).filter(|other| *other != id);
    let added: String = std::iter::once(id)
        .chain(others)
        .map(|id| format!("{id};"))
        .collect();
    let text = with_value(text, "Default Applications", kind, &format!("{id};"));
    with_value(&text, "Added Associations", kind, &added)
}

fn with_value(text: &str, group: &str, key: &str, value: &str) -> String {
    let title = format!("[{group}]");
    let new = format!("{key}={value}");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let Some(start) = lines.iter().position(|line| line.trim() == title) else {
        if lines.last().is_some_and(|line| !line.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.extend([title, new]);
        return lines.join("\n") + "\n";
    };
    let is_title = |line: &String| line.trim_start().starts_with('[');
    let length = lines[start + 1..].iter().position(is_title);
    let end = length.map_or(lines.len(), |length| start + 1 + length);
    let is_old = |line: &String| {
        line.split_once('=')
            .is_some_and(|(old, _)| old.trim() == key)
    };
    match lines[start + 1..end].iter().position(is_old) {
        Some(index) => lines[start + 1 + index] = new,
        None => lines.insert(start + 1, new),
    }
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    const GEDIT: &str = "\
[Desktop Entry]
Type=Application
Name=Text Editor
Name[zh_TW]=文字編輯器
# A comment
Exec=gedit --name=%c %U
MimeType=text/plain;application/x-old-script;
Actions=new;

[Desktop Action new]
Name=New Window
Exec=gedit --new
";

    fn sample() -> (tempfile::TempDir, Dirs) {
        let folder = tempfile::tempdir().unwrap();
        let files = [
            (
                "system/mime/globs2",
                "# types\n50:text/plain:*.txt\n50:application/x-script:*.sc\n60:text/x-readme:readme*\n50:image/png:*.png\n50:text/x-c++src:*.C:cs\n50:text/x-csrc:*.c:cs\n50:application/gzip:*.gz\n50:application/x-tar-gz:*.tar.gz\n",
            ),
            (
                "system/mime/subclasses",
                "application/x-script text/x-source\n",
            ),
            (
                "system/mime/aliases",
                "application/x-old-script application/x-script\n",
            ),
            ("system/applications/gedit.desktop", GEDIT),
            (
                "system/applications/kde/kate.desktop",
                "[Desktop Entry]\nType=Application\nName=Kate\nExec=\"/opt/my kate/kate\" -b %f\nMimeType=text/plain;\n",
            ),
            (
                "system/applications/vim.desktop",
                "[Desktop Entry]\nType=Application\nName=Vim\nExec=vim %F\nTerminal=true\nMimeType=text/plain;\n",
            ),
            (
                "system/applications/hidden.desktop",
                "[Desktop Entry]\nType=Application\nName=Helper\nExec=helper\nNoDisplay=true\n",
            ),
            (
                "system/applications/paint.desktop",
                "[Desktop Entry]\nType=Application\nName=Paint\nExec=paint\nMimeType=image/png;\n",
            ),
            (
                "system/applications/gone.desktop",
                "[Desktop Entry]\nType=Application\nName=Gone\nTryExec=/no/such/program\nExec=gone\nMimeType=text/plain;\n",
            ),
            (
                "user/applications/removed.desktop",
                "[Desktop Entry]\nHidden=true\n",
            ),
            (
                "system/applications/removed.desktop",
                "[Desktop Entry]\nType=Application\nName=Removed\nExec=removed\nMimeType=text/plain;\n",
            ),
            (
                "system/applications/mimeapps.list",
                "[Default Applications]\ntext/plain=missing.desktop;gedit.desktop\n",
            ),
        ];
        for (name, content) in files {
            let path = folder.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        let dirs = Dirs {
            config: vec![folder.path().join("config")],
            data: vec![folder.path().join("user"), folder.path().join("system")],
            desktops: vec!["gnome".into()],
        };
        (folder, dirs)
    }

    fn names(offer: &Offer) -> String {
        let name = |program: &Registered| {
            let mark = if program.is_usual { "*" } else { "" };
            let end = if program.fits { "" } else { "?" };
            format!("{mark}{}{end}", program.name)
        };
        let names: Vec<_> = offer.programs.iter().map(name).collect();
        names.join(" ")
    }

    #[test]
    fn names_tell_the_type() {
        let (_folder, dirs) = sample();
        let types = Types::read(&dirs);
        let kind = |name: &str| types.of(name).unwrap_or_default();
        assert_eq!(kind("a.TXT"), "text/plain");
        assert_eq!(kind("a.tar.gz"), "application/x-tar-gz");
        assert_eq!(kind("readme.txt"), "text/x-readme", "more weight");
        assert_eq!(kind("a.c"), "text/x-csrc");
        assert_eq!(kind("a.C"), "text/x-c++src");
        assert_eq!(kind("txt"), "");
        assert_eq!(
            types.with_parents(kind("a.sc")),
            ["application/x-script", "text/x-source", "text/plain"]
        );
    }

    #[test]
    fn programs_for_a_type_come_first() {
        let (_folder, dirs) = sample();
        let offer = |name: &str, is_text| offer(&dirs, &["zh_TW".into()], name, || is_text);
        assert_eq!(names(&offer("a.txt", false)), "*文字編輯器 Kate Vim Paint?");
        assert_eq!(names(&offer("a.sc", false)), "*文字編輯器 Kate Vim Paint?");
        assert_eq!(
            names(&offer("a.png", false)),
            "Paint Kate? Vim? 文字編輯器?"
        );
        assert_eq!(
            names(&offer("LICENSE", true)),
            "*文字編輯器 Kate Vim Paint?"
        );
        assert_eq!(
            names(&offer("LICENSE", false)),
            "Kate? Paint? Vim? 文字編輯器?"
        );
        assert_eq!(offer("LICENSE", false).kind, None);
    }

    #[test]
    fn folders_have_programs_as_well() {
        let (folder, dirs) = sample();
        let find = || offer_for_folders(&dirs, &[], super::super::OWN_FILE);
        // Nobody shows folders here. Others can still be asked to.
        assert_eq!(names(&find()), "Kate? Paint? Text Editor? Vim?");
        let program = |file: &str, name: &str, line: &str| {
            let text = format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec={line}\nNoDisplay=true\nMimeType=inode/directory;\n"
            );
            fs::write(folder.path().join("system/applications").join(file), text).unwrap();
        };
        program("thunar.desktop", "Thunar", "thunar %F");
        program("nautilus.desktop", "Files", "nautilus --new-window %U");
        program("ferro-commander.desktop", "Ferro Commander", "ferrocmd %f");
        program(
            "mine.desktop",
            "Mine",
            "\"/opt/my tools/ferrocmd\" --portable %f",
        );
        assert_eq!(
            names(&find()),
            "Files Thunar Kate? Paint? Text Editor? Vim?"
        );
        // Each desktop has its own.
        let file = folder
            .path()
            .join("system/applications/gnome-mimeapps.list");
        let text =
            "[Default Applications]\ninode/directory=ferro-commander.desktop;thunar.desktop\n";
        fs::write(&file, text).unwrap();
        assert_eq!(
            names(&find()),
            "Files Thunar Kate? Paint? Text Editor? Vim?"
        );
        let text = "[Default Applications]\ninode/directory=thunar.desktop\n";
        fs::write(&file, text).unwrap();
        assert_eq!(
            names(&find()),
            "*Thunar Files Kate? Paint? Text Editor? Vim?"
        );
        assert_eq!(find().kind, None, "that would be a change for all programs");
    }

    #[test]
    fn the_user_can_prefer_another_program() {
        let (folder, dirs) = sample();
        make_usual(&dirs, "text/plain", "kde-kate.desktop").unwrap();
        let find = |name| offer(&dirs, &[], name, || false);
        assert_eq!(names(&find("a.txt")), "*Kate Text Editor Vim Paint?");
        // Programs that never spoke of a type are possible too.
        make_usual(&dirs, "text/plain", "paint.desktop").unwrap();
        assert_eq!(names(&find("a.txt")), "*Paint Kate Text Editor Vim");
        // The desktop has the last word.
        let file = folder.path().join("config/gnome-mimeapps.list");
        let text = "[Default Applications]\ntext/plain=vim.desktop\n[Removed Associations]\ntext/plain=paint.desktop;gedit.desktop\n";
        fs::write(file, text).unwrap();
        assert_eq!(names(&find("a.txt")), "*Vim Kate Paint? Text Editor?");
    }

    #[test]
    fn other_preferences_stay() {
        let old = "# mine\n[Added Associations]\ntext/plain=a.desktop;b.desktop;\n\n[Default Applications]\nimage/png=c.desktop\ntext/plain=a.desktop\n";
        let new = "# mine\n[Added Associations]\ntext/plain=b.desktop;a.desktop;\n\n[Default Applications]\nimage/png=c.desktop\ntext/plain=b.desktop;\n";
        assert_eq!(with_usual(old, "text/plain", "b.desktop"), new);
        assert_eq!(
            with_usual("", "text/plain", "b.desktop"),
            "[Default Applications]\ntext/plain=b.desktop;\n\n[Added Associations]\ntext/plain=b.desktop;\n"
        );
    }

    #[test]
    fn lines_get_the_file() {
        let words = |line: &str| {
            let program = Registered {
                name: "My Editor".into(),
                is_usual: false,
                fits: true,
                line: unescape(line),
                in_terminal: line.starts_with("top"),
                takes_addresses: false,
                id: String::new(),
            };
            let words = words(&program, Path::new("/a b.txt"));
            let words = words.iter().map(|word| word.to_string_lossy().into_owned());
            words.collect::<Vec<_>>().join("|")
        };
        assert_eq!(words("top %f"), "x-terminal-emulator|-e|top|/a b.txt");
        assert_eq!(
            words("gedit --name=%c %U"),
            "gedit|--name=My Editor|/a b.txt"
        );
        assert_eq!(
            words("\"/opt/my kate/kate\" -b %f"),
            "/opt/my kate/kate|-b|/a b.txt"
        );
        assert_eq!(words("paint"), "paint|/a b.txt");
        assert_eq!(words("run  --file=%f 100%% %i"), "run|--file=/a b.txt|100%");
        assert_eq!(
            words(r#"sh -c "echo \\$1 \\\\ \\"x\\"" "" %f"#),
            r#"sh|-c|echo $1 \ "x"||/a b.txt"#
        );
    }

    #[test]
    fn known_players_get_subtitles() {
        let words = |line: &str, subtitles: &[&str]| {
            let program = Registered {
                name: "Player".into(),
                is_usual: false,
                fits: true,
                line: line.into(),
                in_terminal: false,
                takes_addresses: true,
                id: String::new(),
            };
            let subtitles: Vec<_> = subtitles.iter().map(|&it| it.to_owned()).collect();
            let words = words_to_play(&program, "FILM", &subtitles);
            let words: Vec<_> = words.iter().map(|word| word.to_str().unwrap()).collect();
            words.join(" ")
        };
        const MPV: &str = "mpv --player-operation-mode=pseudo-gui -- %U";
        assert_eq!(
            words(MPV, &["A", "B"]),
            "mpv --sub-file=A --sub-file=B --player-operation-mode=pseudo-gui -- FILM"
        );
        assert_eq!(
            words(MPV, &[]),
            "mpv --player-operation-mode=pseudo-gui -- FILM"
        );
        assert_eq!(
            words("/usr/bin/vlc --started-from-file %U", &["A", "B"]),
            "/usr/bin/vlc --started-from-file FILM :input-slave=A#B"
        );
        assert_eq!(
            words(
                "/usr/bin/flatpak run --command=/app/bin/mpv --file-forwarding io.mpv.Mpv -- \
                 @@u %U @@",
                &["A"]
            ),
            "/usr/bin/flatpak run --command=/app/bin/mpv --file-forwarding io.mpv.Mpv \
             --sub-file=A -- @@u FILM @@"
        );
        assert_eq!(
            words(
                "/usr/bin/flatpak run --command=/app/bin/vlc --file-forwarding org.videolan.VLC \
                 --started-from-file @@u %U @@",
                &["A"]
            ),
            "/usr/bin/flatpak run --command=/app/bin/vlc --file-forwarding org.videolan.VLC \
             --started-from-file @@u FILM @@ :input-slave=A"
        );
        assert_eq!(words("totem %U", &["A"]), "totem FILM");
    }

    #[test]
    fn programs_say_whether_they_take_addresses() {
        const WEB: Option<&str> = Some("ftp,http,https,mms,rtmp,rtsp,sftp,smb");
        for (line, protocols, is_taken) in [
            // mpv, VLC, Videos of GNOME, and mpv from Flatpak
            ("mpv --player-operation-mode=pseudo-gui -- %U", WEB, true),
            ("/usr/bin/vlc --started-from-file %U", WEB, true),
            ("totem %U", None, true),
            (
                "/usr/bin/flatpak run --branch=stable --command=mpv --file-forwarding io.mpv.Mpv \
                 --player-operation-mode=pseudo-gui -- @@u %U @@",
                WEB,
                true,
            ),
            ("player --open=%u", Some("http;https;"), true),
            // Only files, and only others than those from the web
            ("player %F", WEB, false),
            ("player %f", None, false),
            ("player", None, false),
            ("player %U", Some("ftp, smb"), false),
            ("player %U", Some("https"), false),
            ("player %U", Some(""), false),
            ("player 100%%U", None, false),
        ] {
            assert_eq!(takes_addresses(line, protocols), is_taken, "{line}");
        }
        // They get it where the file would be.
        let (words, _) = fill(
            "mpv --name=%c -- %U",
            "a player",
            Some(Path::new("http://127.0.0.1:1/x/a%20b%25.mp4")),
        );
        let expected = [
            "mpv",
            "--name=a player",
            "--",
            "http://127.0.0.1:1/x/a%20b%25.mp4",
        ];
        assert_eq!(words, expected);
    }

    #[test]
    fn files_of_programs_say_how_to_start_them() {
        let read = |lines: &str| {
            let text = format!("[Desktop Entry]\n{lines}\n[Desktop Action new]\nExec=other\n");
            let (name, words) = launcher(&text, &["de".to_owned()])?;
            Some(format!("{name}: {}", words.join("|")))
        };
        let app = "Type=Application\nName=Paint\nName[de]=Malen\n";
        let read_app = |lines: &str| read(&format!("{app}{lines}"));
        assert_eq!(read_app("Exec=paint %F").unwrap(), "Malen: paint");
        assert_eq!(
            read_app("Exec=\"/opt/my paint/run\" --icon %i --name=%c --open=%f 100%% %U").unwrap(),
            "Malen: /opt/my paint/run|--icon|--name=Malen|100%"
        );
        assert_eq!(
            read_app("Exec=top\nTerminal=true").unwrap(),
            "Malen: x-terminal-emulator|-e|top"
        );
        assert_eq!(
            read("Type=Link\nName=Page\nURL=https://page.example/a b").unwrap(),
            "Page: xdg-open|https://page.example/a b"
        );
        assert_eq!(read("Type=Application\nExec=run").unwrap(), ": run");
        for nothing in ["", "Exec=%U"] {
            assert_eq!(read_app(nothing), None, "{nothing}");
        }
        assert_eq!(read("Type=Directory\nName=Games"), None);
        assert_eq!(launcher("Name=x", &[]), None);
    }
}
