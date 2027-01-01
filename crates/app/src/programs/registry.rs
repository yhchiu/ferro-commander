//! Programs as Windows registers them. The endings of names lead to classes of
//! files, which have command lines for what can be done with them.

use super::{Offer, Player, Registered};
use std::{collections::HashSet, ffi::OsString, path::Path};

/// Reading in the registry. Paths begin with `HKCR\` for the classes, with `HKCU\` for what
/// belongs to the user, and with `HKLM\` for what belongs to the computer.
pub trait Registry {
    /// A text, with its variables replaced. An empty name means the value that
    /// has none.
    fn text(&self, key: &str, name: &str) -> Option<String>;
    fn number(&self, key: &str, name: &str) -> Option<u32>;
    fn value_names(&self, key: &str) -> Vec<String>;
    fn keys(&self, key: &str) -> Vec<String>;
    /// What a program says about itself, and only if it exists.
    fn description(&self, program: &Path) -> Option<String>;
    fn exists(&self, program: &Path) -> bool;
}

const EXTENSIONS: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts";
const PROGRAMS: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";

/// Players that can read from the web without saying so there, as their code shows.
const PLAYERS: [&str; 4] = ["vlc.exe", "mpv.exe", "mpc-hc.exe", "mpc-hc64.exe"];

/// The programs for a file.
pub fn offer(registry: &dyn Registry, name: &str) -> Offer {
    let extension = name.rfind('.').map(|dot| name[dot..].to_lowercase());
    let mut found = Found::new(registry);
    if let Some(extension) = &extension {
        found.add_fitting(extension);
    }
    found.with_others(extension)
}

/// The programs for a folder. There is always the one that belongs to the system.
pub fn offer_for_folders(registry: &dyn Registry, explorer: &str) -> Offer {
    let mut found = Found::new(registry);
    // The user can have another one for all folders.
    found.add(r"HKCR\Folder", true);
    if registry.exists(Path::new(explorer)) && found.known.insert(explorer.to_lowercase()) {
        let name = registry.description(Path::new(explorer));
        found.programs.push(Registered {
            name: name.unwrap_or_else(|| stem(explorer)),
            is_usual: found.programs.is_empty(),
            fits: true,
            line: format!("\"{explorer}\""),
            in_terminal: false,
            takes_addresses: false,
            id: String::new(),
        });
    }
    found.with_others(None)
}

struct Found<'a> {
    registry: &'a dyn Registry,
    programs: Vec<Registered>,
    /// Programs by their paths in small letters.
    known: HashSet<String>,
}

impl<'a> Found<'a> {
    fn new(registry: &'a dyn Registry) -> Self {
        Self {
            registry,
            programs: Vec::new(),
            known: HashSet::new(),
        }
    }

    /// The programs that were found, and then all others.
    fn with_others(mut self, kind: Option<String>) -> Offer {
        let fitting = self.programs.len();
        for program in self.registry.keys(r"HKCR\Applications") {
            let key = format!(r"HKCR\Applications\{program}");
            // Such as programs that remove others.
            if self.registry.text(&key, "NoOpenWith").is_none() {
                self.add(&key, false);
            }
        }
        let others = &mut self.programs[fitting..];
        others.sort_by_key(|program| program.name.to_lowercase());
        for other in others {
            other.fits = false;
        }
        Offer {
            programs: self.programs,
            kind,
        }
    }

    fn add_fitting(&mut self, extension: &str) {
        let registry = self.registry;
        let of_user = format!(r"{EXTENSIONS}\{extension}");
        let of_all = format!(r"HKCR\{extension}");
        let chosen = registry.text(&format!(r"{of_user}\UserChoice"), "ProgId");
        let usual = chosen.or_else(|| registry.text(&of_all, ""));
        if let Some(class) = usual.filter(|class| !class.is_empty()) {
            self.add(&format!(r"HKCR\{class}"), true);
        }
        for key in [&of_user, &of_all] {
            for class in registry.value_names(&format!(r"{key}\OpenWithProgids")) {
                self.add(&format!(r"HKCR\{class}"), false);
            }
        }
        // The user's list has letters as names, and their order in another value.
        let list = format!(r"{of_user}\OpenWithList");
        let order = registry.text(&list, "MRUList").unwrap_or_default();
        let mut programs: Vec<_> = order
            .chars()
            .filter_map(|letter| registry.text(&list, letter.encode_utf8(&mut [0; 4])))
            .collect();
        programs.extend(registry.keys(&format!(r"{of_all}\OpenWithList")));
        if let Some(kind) = registry.text(&of_all, "PerceivedType") {
            let list = format!(r"HKCR\SystemFileAssociations\{kind}\OpenWithList");
            programs.extend(registry.keys(&list));
        }
        for program in programs {
            self.add(&format!(r"HKCR\Applications\{program}"), false);
        }
    }

    /// Adds the program of a class, or one from the list of programs.
    fn add(&mut self, key: &str, is_usual: bool) {
        let registry = self.registry;
        let shell = format!(r"{key}\shell");
        let first = registry.text(&shell, "").unwrap_or_default();
        // Several can stand there with commas in between.
        let first = first
            .split([',', ' '])
            .next()
            .unwrap_or_default()
            .to_owned();
        let verbs = [first.as_str(), "open", "edit", "read"];
        let verbs = verbs.into_iter().filter(|verb| !verb.is_empty());
        let mut lines = verbs.filter_map(|verb| {
            let line = registry.text(&format!(r"{shell}\{verb}\command"), "")?;
            (!line.trim().is_empty()).then_some(line)
        });
        let Some(line) = lines.next() else { return };
        let (program, _) = divide(&line, &|path| registry.exists(path));
        // Scripts and programs are "opened" by themselves.
        if program.contains('%') || !self.known.insert(program.to_lowercase()) {
            return;
        }
        let path = Path::new(&program);
        let said = [
            ("", "FriendlyAppName"),
            (r"\Application", "ApplicationName"),
        ];
        let said = said.into_iter().find_map(|(below, value)| {
            let text = registry.text(&format!("{key}{below}"), value)?;
            // Some refer to a text in a library.
            (!text.is_empty() && !text.starts_with('@')).then_some(text)
        });
        let name = said.or_else(|| registry.description(path));
        self.programs.push(Registered {
            name: name.unwrap_or_else(|| stem(&program)),
            is_usual,
            fits: true,
            id: key.to_owned(),
            line,
            in_terminal: false,
            takes_addresses: takes_addresses(registry, &program),
        });
    }
}

/// Whether a program can read from the web.
fn takes_addresses(registry: &dyn Registry, program: &str) -> bool {
    let name = file_name(program).to_ascii_lowercase();
    // Scripts would understand the signs in an address as their own.
    if !name.ends_with(".exe") {
        return false;
    }
    PLAYERS.contains(&&*name)
        || ["HKCU", "HKLM"].iter().any(|root| {
            let key = format!(r"{root}\{PROGRAMS}\{name}");
            // It should be a number, but some write a text.
            let is_said = registry.number(&key, "UseUrl") == Some(1)
                || registry.text(&key, "UseUrl").as_deref() == Some("1");
            let protocols = registry.text(&key, "SupportedProtocols");
            let mut protocols = protocols.iter().flat_map(|list| list.split([':', ';']));
            is_said || protocols.any(|protocol| protocol.trim().eq_ignore_ascii_case("http"))
        })
}

/// The last part of a path, on every system.
fn file_name(program: &str) -> &str {
    program.rsplit(['\\', '/']).next().unwrap_or_default()
}

/// The name of a program without folder and ending.
fn stem(program: &str) -> String {
    let name = file_name(program);
    let end = name.len().saturating_sub(4);
    match name.get(end..) {
        Some(ending) if ending.eq_ignore_ascii_case(".exe") => name[..end].to_owned(),
        _ => name.to_owned(),
    }
}

/// Divides a command line into the program and the rest. Not everybody writes
/// quotation marks around paths with spaces, then the longest existing one with
/// the ending of a program is meant.
fn divide(line: &str, exists: &dyn Fn(&Path) -> bool) -> (String, String) {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix('"') {
        let (program, rest) = rest.split_once('"').unwrap_or((rest, ""));
        return (program.to_owned(), rest.trim_start().to_owned());
    }
    let is_end = |&end: &usize| end == line.len() || line[end..].starts_with(' ');
    let ends = line
        .char_indices()
        .map(|(index, _)| index)
        .chain([line.len()]);
    let ends: Vec<_> = ends.filter(is_end).collect();
    let end = ends.iter().find(|&&end| {
        let program = &line[..end];
        program.to_ascii_lowercase().ends_with(".exe") && exists(Path::new(program))
    });
    let end = *end.or(ends.first()).unwrap_or(&line.len());
    (line[..end].to_owned(), line[end..].trim_start().to_owned())
}

/// The program and the rest of its command line for a file, or for an address.
pub fn command(line: &str, file: &Path, exists: &dyn Fn(&Path) -> bool) -> (OsString, OsString) {
    let (program, template) = divide(line, exists);
    let mut filled = OsString::new();
    let mut has_file = false;
    let mut rest = template.as_str();
    while let Some(start) = rest.find('%') {
        filled.push(&rest[..start]);
        let code = rest[start + 1..].chars().next();
        match code {
            Some('1' | 'L' | 'l' | 'V' | 'v' | 'D' | 'd') => {
                filled.push(file);
                has_file = true;
            }
            // Further files, of which there are none.
            Some('*' | '2'..='9') => {}
            _ => {
                filled.push("%");
                rest = &rest[start + 1..];
                continue;
            }
        }
        rest = &rest[start + 2..];
    }
    filled.push(rest);
    if !has_file {
        if !filled.is_empty() {
            filled.push(" ");
        }
        // A backslash at the end is only that of a drive. It would make the quotation mark
        // a part of the path.
        let mark = match file.as_os_str().as_encoded_bytes().ends_with(b"\\") {
            true => "",
            false => "\"",
        };
        filled.push(mark);
        filled.push(file);
        filled.push(mark);
    }
    (program.into(), filled)
}

/// The same for an address, and for those of subtitles if the player takes them.
pub fn command_to_play(
    line: &str,
    address: &str,
    subtitles: &[String],
    exists: &dyn Fn(&Path) -> bool,
) -> (OsString, OsString) {
    let (program, rest) = command(line, Path::new(address), exists);
    let player = program.to_str().and_then(Player::of);
    let (arguments, is_before) =
        player.map_or_else(Default::default, |player| player.arguments(subtitles));
    if arguments.is_empty() {
        return (program, rest);
    }
    let arguments = OsString::from(arguments.join(" "));
    let (mut all, second) = match is_before {
        true => (arguments, rest),
        false => (rest, arguments),
    };
    all.push(" ");
    all.push(second);
    (program, all)
}

/// Where files of a type have an icon of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnIcon {
    /// In the file, with this number
    Inside(i32),
    /// Only a part of some program knows.
    Elsewhere,
}

/// `None` if all files with this ending have the same icon.
pub fn own_icon(registry: &dyn Registry, ending: &str) -> Option<OwnIcon> {
    let text = |key: &str| registry.text(&format!(r"HKCR\{key}"), "");
    let class = text(ending).filter(|class| !class.is_empty());
    let mut keys = class.into_iter().chain([ending.to_owned()]);
    keys.find_map(|key| {
        if text(&format!(r"{key}\ShellEx\IconHandler")).is_some() {
            return Some(OwnIcon::Elsewhere);
        }
        // This stands for the file.
        let place = text(&format!(r"{key}\DefaultIcon")).filter(|place| place.contains("%1"))?;
        let number = place
            .rsplit_once(',')
            .map(|(_, number)| number.trim().parse());
        Some(OwnIcon::Inside(number.and_then(Result::ok).unwrap_or(0)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Keys with their values.
    struct Sample(BTreeMap<String, BTreeMap<String, String>>);

    impl Sample {
        /// Takes lines like those of exported files.
        fn new(text: &str) -> Self {
            let mut keys: BTreeMap<_, BTreeMap<_, _>> = BTreeMap::new();
            let mut key = String::new();
            for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
                if let Some(name) = line.strip_prefix('[') {
                    key = name.trim_end_matches(']').to_owned();
                    keys.entry(key.clone()).or_default();
                } else {
                    let (name, value) = line.split_once('=').unwrap();
                    let values = keys.entry(key.clone()).or_default();
                    values.insert(name.trim_matches('@').to_owned(), value.to_owned());
                }
            }
            Self(keys)
        }
    }

    impl Registry for Sample {
        fn text(&self, key: &str, name: &str) -> Option<String> {
            self.0.get(key)?.get(name).cloned()
        }
        fn number(&self, key: &str, name: &str) -> Option<u32> {
            let digits = self.0.get(key)?.get(name)?.strip_prefix("dword:")?;
            u32::from_str_radix(digits, 16).ok()
        }
        fn value_names(&self, key: &str) -> Vec<String> {
            let values = self.0.get(key);
            values.map_or(Vec::new(), |values| values.keys().cloned().collect())
        }
        fn keys(&self, key: &str) -> Vec<String> {
            let start = format!(r"{key}\");
            let below = self.0.keys().filter_map(|name| name.strip_prefix(&start));
            let mut keys: Vec<_> = below
                .map(|name| name.split('\\').next().unwrap().to_owned())
                .collect();
            keys.dedup();
            keys
        }
        fn description(&self, program: &Path) -> Option<String> {
            let name = program.to_str()?;
            name.ends_with("word.exe")
                .then(|| "Writer of Words".to_owned())
        }
        fn exists(&self, _: &Path) -> bool {
            true
        }
    }

    const SAMPLE: &str = r#"
        [HKCR\.txt]
        @=txtfile
        PerceivedType=text
        [HKCR\.txt\OpenWithProgids]
        Word.Text=
        Gone.Class=
        [HKCR\.txt\OpenWithList\wordpad.exe]
        [HKCR\txtfile\shell\open\command]
        @=C:\Windows\system32\NOTEPAD.EXE %1
        [HKCR\Word.Text\shell]
        @=print,open
        [HKCR\Word.Text\shell\open\command]
        @="C:\Program Files\Word\word.exe" /n "%1"
        [HKCR\Applications\wordpad.exe\shell\open\command]
        @="C:\Program Files\Accessories\wordpad.exe" "%1"
        [HKCR\Applications\notepad.exe\shell\edit\command]
        @=C:\Windows\System32\notepad.exe %1
        [HKCR\Applications\zebra.exe]
        FriendlyAppName=A Zebra
        [HKCR\Applications\zebra.exe\shell\open\command]
        @=D:\My Tools\zebra.exe %1
        [HKCR\Applications\remove.exe]
        NoOpenWith=
        [HKCR\Applications\remove.exe\shell\open\command]
        @=remove.exe
        [HKCR\SystemFileAssociations\text\OpenWithList\zebra.exe]
        [HKCR\.bat]
        @=batfile
        [HKCR\batfile\shell\open\command]
        @="%1" %*
        [HKCR\batfile\shell\edit\command]
        @=notepad.exe %1
    "#;

    fn names(offer: &Offer) -> String {
        let name = |program: &Registered| {
            let mark = if program.is_usual { "*" } else { "" };
            let end = if program.fits { "" } else { "?" };
            format!("{mark}{}{end}", program.name)
        };
        let names: Vec<_> = offer.programs.iter().map(name).collect();
        names.join(", ")
    }

    #[test]
    fn programs_for_an_ending_come_first() {
        let registry = Sample::new(SAMPLE);
        assert_eq!(
            names(&offer(&registry, "a.TXT")),
            "*NOTEPAD, Writer of Words, wordpad, A Zebra"
        );
        assert_eq!(
            names(&offer(&registry, "a")),
            "A Zebra?, notepad?, wordpad?"
        );
        assert_eq!(offer(&registry, "a").kind, None);
        // Opening a script means to run it.
        assert_eq!(
            names(&offer(&registry, "a.bat")),
            "A Zebra?, notepad?, wordpad?"
        );
    }

    #[test]
    fn the_choice_of_the_user_counts() {
        let of_user = format!(
            "{SAMPLE}
            [{EXTENSIONS}\\.txt\\UserChoice]
            ProgId=Word.Text
            [{EXTENSIONS}\\.txt\\OpenWithList]
            a=wordpad.exe
            b=zebra.exe
            MRUList=ba"
        );
        let registry = Sample::new(&of_user);
        assert_eq!(
            names(&offer(&registry, "a.txt")),
            "*Writer of Words, A Zebra, wordpad, notepad?"
        );
    }

    #[test]
    fn folders_have_programs_as_well() {
        const EXPLORER: &str = r"C:\Windows\explorer.exe";
        let find = |more: &str| {
            let registry = Sample::new(&format!("{SAMPLE}\n{more}"));
            offer_for_folders(&registry, EXPLORER)
        };
        let others = "A Zebra?, notepad?, wordpad?";
        let of_system = r"
            [HKCR\Folder\shell\open\command]
            @=C:\Windows\Explorer.exe";
        for more in ["", of_system] {
            let offer = find(more);
            assert_eq!(
                names(&offer).to_lowercase(),
                format!("*explorer, {others}").to_lowercase()
            );
            let line = &offer.programs[0].line;
            let (program, rest) = command(line, Path::new(r"D:\a b"), &|_| true);
            assert_eq!(
                program.to_str().unwrap().to_lowercase(),
                EXPLORER.to_lowercase()
            );
            assert_eq!(rest, r#""D:\a b""#);
            let (_, rest) = command(line, Path::new(r"D:\"), &|_| true);
            assert_eq!(rest, r"D:\");
        }
        let of_user = r#"
            [HKCR\Folder\shell]
            @=browse
            [HKCR\Folder\shell\browse\command]
            @="C:\Other\files.exe" "%1"
            [HKCR\Folder\shell\open\command]
            @=C:\Windows\Explorer.exe"#;
        assert_eq!(names(&find(of_user)), format!("*files, explorer, {others}"));
    }

    #[test]
    fn lines_get_the_file() {
        let filled = |line: &str| {
            let exists = |path: &Path| path != Path::new(r"C:\My.exe");
            let (program, rest) = command(line, Path::new(r"D:\a b.txt"), &exists);
            format!("{}|{}", program.to_str().unwrap(), rest.to_str().unwrap())
        };
        assert_eq!(
            filled(r#""C:\a b\x.exe" /n "%1""#),
            r#"C:\a b\x.exe|/n "D:\a b.txt""#
        );
        assert_eq!(filled(r"notepad.exe %1 %*"), r"notepad.exe|D:\a b.txt ");
        assert_eq!(
            filled(r"C:\My.exe Tools\x.exe -a %L"),
            r"C:\My.exe Tools\x.exe|-a D:\a b.txt"
        );
        assert_eq!(filled("viewer"), r#"viewer|"D:\a b.txt""#);
        assert_eq!(filled("x.exe 100% -o"), r#"x.exe|100% -o "D:\a b.txt""#);
        assert_eq!(
            filled(r#"C:\rundll32.exe "C:\p.dll", View %1"#),
            r#"C:\rundll32.exe|"C:\p.dll", View D:\a b.txt"#
        );
    }

    #[test]
    fn programs_say_whether_they_take_addresses() {
        // What the installers of VLC and mpv write, and what a player of Windows has.
        let registry = Sample::new(
            r#"
            [HKCR\.mkv]
            @=VLC.mkv
            [HKCR\.mkv\OpenWithProgids]
            io.mpv.file=
            WMP.Film=
            Number=
            Zero=
            Word=
            Protocols=
            Others=
            Script=
            [HKCR\VLC.mkv\shell\Open\command]
            [HKCR\VLC.mkv\shell]
            @=Open
            [HKCR\VLC.mkv\shell\Open\command]
            @="C:\Program Files\VideoLAN\VLC\vlc.exe" --started-from-file "%1"
            [HKCR\io.mpv.file\shell\open\command]
            @="C:\mpv\MPV.EXE" --player-operation-mode=pseudo-gui -- "%L"
            [HKCR\WMP.Film\shell\open\command]
            @="C:\Program Files\Windows Media Player\wmplayer.exe" /prefetch:6 /Open "%L"
            [HKCR\Number\shell\open\command]
            @=C:\number.exe "%1"
            [HKLM\Software\Microsoft\Windows\CurrentVersion\App Paths\number.exe]
            UseUrl=dword:00000001
            [HKCR\Zero\shell\open\command]
            @=C:\zero.exe "%1"
            [HKLM\Software\Microsoft\Windows\CurrentVersion\App Paths\zero.exe]
            UseUrl=dword:00000000
            [HKCR\Word\shell\open\command]
            @=C:\word.exe "%1"
            [HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths\word.exe]
            UseUrl=1
            [HKCR\Protocols\shell\open\command]
            @=C:\protocols.exe "%1"
            [HKLM\Software\Microsoft\Windows\CurrentVersion\App Paths\protocols.exe]
            SupportedProtocols=HTTP:https
            [HKCR\Others\shell\open\command]
            @=C:\others.exe "%1"
            [HKLM\Software\Microsoft\Windows\CurrentVersion\App Paths\others.exe]
            SupportedProtocols=rtsp:https
            [HKCR\Script\shell\open\command]
            @=C:\script.bat "%1"
            [HKLM\Software\Microsoft\Windows\CurrentVersion\App Paths\script.bat]
            UseUrl=dword:00000001
            "#,
        );
        let programs = offer(&registry, "film.mkv").programs;
        assert_eq!(programs.len(), 9);
        let taking = programs.iter().filter(|program| program.takes_addresses);
        let mut taking: Vec<_> = taking
            .map(|program| stem(&divide(&program.line, &|_| true).0))
            .collect();
        taking.sort();
        assert_eq!(taking, ["MPV", "number", "protocols", "vlc", "word"]);

        // They get it where the file would be, and it stays as it is.
        let play = |player: &str, subtitles: &[&str]| {
            let mut players = programs.iter();
            let player = players.find(|program| program.line.contains(player));
            let subtitles: Vec<_> = subtitles.iter().map(|&it| it.to_owned()).collect();
            let address = "http://127.0.0.1:1/x/a%20b%251.mp4";
            let line = &player.unwrap().line;
            let (program, rest) = command_to_play(line, address, &subtitles, &|_| true);
            format!("{}|{}", program.display(), rest.display())
        };
        assert_eq!(
            play("vlc", &[]),
            r#"C:\Program Files\VideoLAN\VLC\vlc.exe|--started-from-file "http://127.0.0.1:1/x/a%20b%251.mp4""#
        );
        assert!(play("vlc", &["A", "B"]).ends_with(r#"b%251.mp4" :input-slave=A#B"#));
        assert_eq!(
            play("MPV", &["A", "B"]),
            r#"C:\mpv\MPV.EXE|--sub-file=A --sub-file=B --player-operation-mode=pseudo-gui -- "http://127.0.0.1:1/x/a%20b%251.mp4""#
        );
        assert!(!play("number", &["A"]).contains('A'));
    }

    #[test]
    fn some_files_have_icons_in_them() {
        let registry = Sample::new(
            r#"
            [HKCR\.exe]
            @=exefile
            [HKCR\exefile\DefaultIcon]
            @=%1
            [HKCR\.lnk]
            @=lnkfile
            [HKCR\lnkfile\ShellEx\IconHandler]
            @={00021401-0000-0000-C000-000000000046}
            [HKCR\.scr]
            @=
            [HKCR\.scr\DefaultIcon]
            @="%1",-5
            [HKCR\.txt]
            @=txtfile
            [HKCR\txtfile\DefaultIcon]
            @=C:\Windows\system32\imageres.dll,-102
            [HKCR\.gone]
            @=nothing
            "#,
        );
        let own = |ending| own_icon(&registry, ending);
        assert_eq!(own(".exe"), Some(OwnIcon::Inside(0)));
        assert_eq!(own(".scr"), Some(OwnIcon::Inside(-5)));
        assert_eq!(own(".lnk"), Some(OwnIcon::Elsewhere));
        for ending in [".txt", ".gone", ".unknown", ""] {
            assert_eq!(own(ending), None, "{ending}");
        }
    }
}
