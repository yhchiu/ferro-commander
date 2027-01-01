//! Everything the user can tell the program to do, and the keys for it.

use crate::i18n::t;
use egui::{Context, Event, Id, Key, KeyboardShortcut, Modifiers};
use egui_phosphor::regular as icon;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt, str::FromStr, sync::Arc};

macro_rules! commands {
    ($($command:ident: $text:ident, $icon:expr;)*) => {
        /// The names are used in the settings, so they must not change.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Command { $($command,)* }

        impl Command {
            pub const ALL: &[Command] = &[$(Command::$command,)*];

            pub fn name(self) -> &'static str {
                match self { $(Self::$command => stringify!($command),)* }
            }

            /// The command with this name.
            pub fn named(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|command| command.name() == name)
            }

            pub fn title(self) -> &'static str {
                match self { $(Self::$command => t().$text,)* }
            }

            pub fn icon(self) -> &'static str {
                match self { $(Self::$command => $icon,)* }
            }
        }
    };
}

commands! {
    Open: cmd_open, icon::ARROW_SQUARE_OUT;
    OpenUsual: cmd_open_usual, icon::APP_WINDOW;
    OpenWith: cmd_open_with, icon::SQUARES_FOUR;
    OpenCopy: cmd_open_copy, icon::DOWNLOAD_SIMPLE;
    Pack: cmd_pack, icon::BOX_ARROW_DOWN;
    Extract: cmd_extract, icon::BOX_ARROW_UP;
    TestArchive: cmd_test_archive, icon::SEAL_CHECK;
    ListFiles: cmd_list_files, icon::LIST_DASHES;
    Checksums: cmd_checksums, icon::HASH;
    Verify: cmd_verify, icon::SHIELD_CHECK;
    Split: cmd_split, icon::ARROWS_SPLIT;
    Combine: cmd_combine, icon::ARROWS_MERGE;
    OpenArchive: cmd_open_archive, icon::FILE_ZIP;
    ArchiveOptions: cmd_archive_options, icon::TRANSLATE;
    View: cmd_view, icon::EYE;
    Edit: cmd_edit, icon::PENCIL_SIMPLE;
    QuickView: cmd_quick_view, icon::APP_WINDOW;
    Copy: cmd_copy, icon::COPY;
    Move: cmd_move, icon::ARROW_FAT_RIGHT;
    Rename: cmd_rename, icon::TEXTBOX;
    MultiRename: cmd_multi_rename, icon::TEXT_AA;
    NewFolder: cmd_new_folder, icon::FOLDER_PLUS;
    NewFile: cmd_new_file, icon::FILE_PLUS;
    CreateLink: cmd_create_link, icon::LINK_SIMPLE;
    Trash: cmd_trash, icon::TRASH;
    Delete: cmd_delete, icon::X_CIRCLE;
    Properties: cmd_properties, icon::INFO;
    ClipCopy: cmd_clip_copy, icon::CLIPBOARD;
    ClipCut: cmd_clip_cut, icon::SCISSORS;
    ClipPaste: cmd_clip_paste, icon::CLIPBOARD_TEXT;
    CopyNames: cmd_copy_names, icon::LIST_DASHES;
    CopyPaths: cmd_copy_paths, icon::PATH;

    Mark: cmd_mark, icon::CHECK;
    MarkAll: cmd_mark_all, icon::CHECK_SQUARE;
    MarkFiles: cmd_mark_files, icon::FILES;
    UnmarkAll: cmd_unmark_all, icon::SQUARE;
    InvertMarks: cmd_invert_marks, icon::SELECTION_INVERSE;
    InvertFiles: cmd_invert_files, icon::FILE_DASHED;
    MarkPattern: cmd_mark_pattern, icon::SELECTION_PLUS;
    UnmarkPattern: cmd_unmark_pattern, icon::SELECTION_SLASH;
    MarkAlike: cmd_mark_alike, icon::SELECTION_ALL;
    UnmarkAlike: cmd_unmark_alike, icon::SELECTION;
    RestoreMarks: cmd_restore_marks, icon::ARROW_COUNTER_CLOCKWISE;
    Compare: cmd_compare, icon::GIT_DIFF;
    CompareFiles: cmd_compare_files, icon::GIT_DIFF;
    Sync: cmd_sync, icon::ARROWS_CLOCKWISE;
    Duplicates: cmd_duplicates, icon::COPY_SIMPLE;
    Sizes: cmd_sizes, icon::RULER;

    Parent: cmd_parent, icon::ARROW_UP;
    Back: cmd_back, icon::ARROW_LEFT;
    Forward: cmd_forward, icon::ARROW_RIGHT;
    Root: cmd_root, icon::TREE_STRUCTURE;
    Home: cmd_home, icon::HOUSE;
    GoTo: cmd_go_to, icon::SIGNPOST;
    History: cmd_history, icon::CLOCK_COUNTER_CLOCKWISE;
    OpenTrash: trash, icon::TRASH;
    Refresh: cmd_refresh, icon::ARROW_CLOCKWISE;
    Filter: cmd_filter, icon::FUNNEL;
    Favorite: cmd_favorite, icon::STAR;

    OtherPane: cmd_other_pane, icon::ARROWS_LEFT_RIGHT;
    Swap: cmd_swap, icon::SWAP;
    SameFolder: cmd_same_folder, icon::EQUALS;
    Together: cmd_together, icon::LINK;
    OpenOther: cmd_open_other, icon::ARROW_LINE_RIGHT;
    NewTab: cmd_new_tab, icon::PLUS;
    CloseTab: cmd_close_tab, icon::X;
    NextTab: cmd_next_tab, icon::CARET_RIGHT;
    PreviousTab: cmd_previous_tab, icon::CARET_LEFT;
    MoveTabLeft: cmd_move_tab_left, icon::ARROW_LEFT;
    MoveTabRight: cmd_move_tab_right, icon::ARROW_RIGHT;
    RenameTab: cmd_rename_tab, icon::TAG;
    LockTab: cmd_lock_tab, icon::LOCK_SIMPLE;

    Search: cmd_search, icon::MAGNIFYING_GLASS;
    Connect: cmd_connect, icon::PLUGS_CONNECTED;
    Terminal: cmd_terminal, icon::TERMINAL_WINDOW;
    Details: cmd_details, icon::ROWS;
    Brief: cmd_brief, icon::COLUMNS;
    Thumbnails: cmd_thumbnails, icon::SQUARES_FOUR;
    Flat: cmd_flat, icon::STACK;
    UsualOrder: usual_order, icon::SORT_ASCENDING;
    Hidden: cmd_hidden, icon::EYE_SLASH;
    Sidebar: cmd_sidebar, icon::SIDEBAR_SIMPLE;
    Toolbar: cmd_toolbar, icon::SQUARE_SPLIT_VERTICAL;
    Theme: cmd_theme, icon::MOON;
    Settings: cmd_settings, icon::GEAR_SIX;
    Keys: cmd_keys, icon::KEYBOARD;
    About: cmd_about, icon::INFO;
    Quit: cmd_quit, icon::SIGN_OUT;
}

const NONE: Modifiers = Modifiers::NONE;
const ALT: Modifiers = Modifiers::ALT;
const SHIFT: Modifiers = Modifiers::SHIFT;
/// The Command key on a Mac.
const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_SHIFT: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
const ALT_SHIFT: Modifiers = Modifiers::ALT.plus(Modifiers::SHIFT);

/// The keys as long as the user has not changed them. The first one of a command
/// is what menus show.
const USUAL: &[(Modifiers, Key, Command)] = &[
    (NONE, Key::Enter, Command::Open),
    (SHIFT, Key::Enter, Command::OpenWith),
    (CTRL, Key::PageDown, Command::OpenArchive),
    (NONE, Key::F3, Command::View),
    (NONE, Key::F4, Command::Edit),
    (NONE, Key::F5, Command::Copy),
    (NONE, Key::F6, Command::Move),
    (NONE, Key::F2, Command::Rename),
    (SHIFT, Key::F6, Command::Rename),
    (CTRL, Key::M, Command::MultiRename),
    (NONE, Key::F7, Command::NewFolder),
    (SHIFT, Key::F4, Command::NewFile),
    (NONE, Key::F8, Command::Trash),
    (NONE, Key::Delete, Command::Trash),
    (SHIFT, Key::F8, Command::Delete),
    (SHIFT, Key::Delete, Command::Delete),
    (ALT, Key::Enter, Command::Properties),
    // egui turns the usual clipboard keys into events of their own.
    (CTRL, Key::C, Command::ClipCopy),
    (CTRL, Key::X, Command::ClipCut),
    (CTRL, Key::V, Command::ClipPaste),
    (CTRL, Key::Insert, Command::ClipCopy),
    (SHIFT, Key::Insert, Command::ClipPaste),
    (CTRL_SHIFT, Key::N, Command::CopyNames),
    (CTRL_SHIFT, Key::P, Command::CopyPaths),
    (NONE, Key::Insert, Command::Mark),
    (CTRL, Key::A, Command::MarkAll),
    (CTRL_SHIFT, Key::A, Command::MarkFiles),
    (CTRL, Key::D, Command::UnmarkAll),
    (CTRL, Key::I, Command::InvertMarks),
    (CTRL_SHIFT, Key::I, Command::InvertFiles),
    (ALT, Key::Plus, Command::MarkAlike),
    (ALT, Key::Minus, Command::UnmarkAlike),
    (SHIFT, Key::F2, Command::Compare),
    (SHIFT, Key::F3, Command::CompareFiles),
    (CTRL_SHIFT, Key::S, Command::Sync),
    (ALT, Key::S, Command::Sizes),
    (NONE, Key::Backspace, Command::Parent),
    (CTRL, Key::PageUp, Command::Parent),
    (ALT, Key::ArrowUp, Command::Parent),
    (ALT, Key::ArrowLeft, Command::Back),
    (ALT, Key::ArrowRight, Command::Forward),
    (CTRL, Key::Backslash, Command::Root),
    (ALT, Key::Home, Command::Home),
    (CTRL, Key::L, Command::GoTo),
    (ALT, Key::ArrowDown, Command::History),
    (CTRL, Key::R, Command::Refresh),
    (CTRL, Key::S, Command::Filter),
    (CTRL, Key::B, Command::Favorite),
    (NONE, Key::Tab, Command::OtherPane),
    (SHIFT, Key::Tab, Command::OtherPane),
    (CTRL, Key::U, Command::Swap),
    (ALT, Key::Z, Command::SameFolder),
    (CTRL, Key::O, Command::OpenOther),
    (CTRL, Key::T, Command::NewTab),
    (CTRL, Key::W, Command::CloseTab),
    (CTRL, Key::Tab, Command::NextTab),
    (CTRL_SHIFT, Key::Tab, Command::PreviousTab),
    (CTRL_SHIFT, Key::PageUp, Command::MoveTabLeft),
    (CTRL_SHIFT, Key::PageDown, Command::MoveTabRight),
    (ALT, Key::F7, Command::Search),
    (ALT, Key::F5, Command::Pack),
    (ALT, Key::F9, Command::Extract),
    (ALT_SHIFT, Key::F9, Command::TestArchive),
    (CTRL, Key::F, Command::Search),
    (CTRL, Key::N, Command::Connect),
    (NONE, Key::F9, Command::Terminal),
    (CTRL, Key::F2, Command::Details),
    (CTRL, Key::F1, Command::Brief),
    (CTRL_SHIFT, Key::F1, Command::Thumbnails),
    (CTRL_SHIFT, Key::B, Command::Flat),
    (CTRL_SHIFT, Key::Q, Command::QuickView),
    (CTRL, Key::H, Command::Hidden),
    (CTRL, Key::E, Command::Sidebar),
    (CTRL, Key::Comma, Command::Settings),
    (NONE, Key::F1, Command::Keys),
    (CTRL, Key::Q, Command::Quit),
];

/// Characters, wherever they are on the keyboard.
const USUAL_CHARACTERS: &[(char, Command)] = &[
    ('+', Command::MarkPattern),
    ('-', Command::UnmarkPattern),
    ('*', Command::InvertMarks),
    ('/', Command::RestoreMarks),
];

/// What the user presses for a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Keys {
    /// A key together with others. `ctrl` and `mac_cmd` are never set in these,
    /// only `command`.
    Press(Modifiers, Key),
    /// A character.
    Type(char),
}

impl Keys {
    /// The keys of an event, whether or not they mean something.
    pub fn of(event: &Event, held: Modifiers) -> Option<Self> {
        // The library for windows has events of their own for these. On Windows it
        // also takes other keys that were common once.
        let is_old_key = held.shift && !held.command;
        let clipboard = |usual| Some(Self::Press(CTRL, usual));
        match event {
            Event::Cut if is_old_key => Some(Self::Press(SHIFT, Key::Delete)),
            Event::Paste(_) if is_old_key => Some(Self::Press(SHIFT, Key::Insert)),
            Event::Copy => clipboard(Key::C),
            Event::Cut => clipboard(Key::X),
            Event::Paste(_) => clipboard(Key::V),
            Event::Text(text) => {
                let mut characters = text.chars();
                match (characters.next(), characters.next()) {
                    (Some(character), None) => Some(Self::Type(character)),
                    _ => None,
                }
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                // The Control key of a Mac.
                let is_strange = modifiers.ctrl && !modifiers.command;
                let modifiers = Modifiers {
                    alt: modifiers.alt,
                    shift: modifiers.shift,
                    command: modifiers.command,
                    ..NONE
                };
                (!is_strange).then_some(Self::Press(modifiers, *key))
            }
            _ => None,
        }
    }

    /// Whether these can stand for a command. Others are needed for typing or to
    /// move in the list.
    pub fn is_possible(self) -> bool {
        match self {
            Self::Type(character) => character.is_ascii_punctuation(),
            Self::Press(_, Key::Escape) => false,
            Self::Press(modifiers, _) if modifiers.command || modifiers.alt => true,
            Self::Press(_, key) => is_never_text(key) || is_for_editing(key),
        }
    }

    /// As the system writes them, for the user.
    pub fn show(self, context: &Context) -> String {
        match self {
            Self::Press(modifiers, key) => {
                context.format_shortcut(&KeyboardShortcut::new(modifiers, key))
            }
            Self::Type(character) => character.to_string(),
        }
    }
}

fn is_never_text(key: Key) -> bool {
    let is_function_key = key != Key::F && key.name().starts_with('F');
    is_function_key || matches!(key, Key::Enter | Key::Tab)
}

fn is_for_editing(key: Key) -> bool {
    matches!(key, Key::Backspace | Key::Insert | Key::Delete)
}

/// As in the settings, the same on every system.
impl fmt::Display for Keys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Type(character) => write!(f, "{character}"),
            Self::Press(modifiers, key) => {
                let names = [
                    (modifiers.command, "Ctrl+"),
                    (modifiers.alt, "Alt+"),
                    (modifiers.shift, "Shift+"),
                ];
                for (_, name) in names.iter().filter(|(is_held, _)| *is_held) {
                    f.write_str(name)?;
                }
                f.write_str(key.name())
            }
        }
    }
}

impl FromStr for Keys {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let text = text.trim();
        let mut characters = text.chars();
        let keys = match (characters.next(), characters.next()) {
            (Some(character), None) => Self::Type(character),
            _ => {
                let (held, key) = text.rsplit_once('+').unwrap_or(("", text));
                let mut modifiers = NONE;
                for name in held.split('+').filter(|_| !held.is_empty()) {
                    match name.trim().to_lowercase().as_str() {
                        "ctrl" | "cmd" => modifiers.command = true,
                        "alt" => modifiers.alt = true,
                        "shift" => modifiers.shift = true,
                        _ => return Err(()),
                    }
                }
                let key = key.trim();
                let known = Key::from_name(key).or_else(|| {
                    let all = Key::ALL.iter().copied();
                    all.into_iter()
                        .find(|known| known.name().eq_ignore_ascii_case(key))
                });
                Self::Press(modifiers, known.ok_or(())?)
            }
        };
        if keys.is_possible() {
            Ok(keys)
        } else {
            Err(())
        }
    }
}

/// The keys of one command in the settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Wanted {
    Several(Vec<String>),
    /// Written by hand.
    One(String),
}

impl Wanted {
    fn texts(&self) -> &[String] {
        match self {
            Self::Several(texts) => texts,
            Self::One(text) => std::slice::from_ref(text),
        }
    }
}

/// Keys that the user has changed, by the names of the commands. All others stay
/// as they are, so that new versions can change them.
pub type Changes = BTreeMap<String, Wanted>;

/// Something in the settings that cannot be as it is written there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The command does not exist. It can be from a newer version.
    Unknown(String),
    Unreadable(Command, String),
    /// The first command keeps the keys.
    Twice(Keys, Command, Command),
}

/// Which keys stand for which commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    /// Every one is there once. The first ones of a command are more important.
    keys: Vec<(Keys, Command)>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::new(&Changes::new()).0
    }
}

impl Keymap {
    /// What the user wants comes before what is usual.
    pub fn new(changes: &Changes) -> (Self, Vec<Problem>) {
        let mut map = Self { keys: Vec::new() };
        let mut problems = Vec::new();
        for (name, wanted) in changes {
            let Some(command) = Command::named(name) else {
                problems.push(Problem::Unknown(name.clone()));
                continue;
            };
            for text in wanted.texts() {
                let Ok(keys) = text.parse() else {
                    problems.push(Problem::Unreadable(command, text.clone()));
                    continue;
                };
                match map.command(keys) {
                    None => map.keys.push((keys, command)),
                    Some(other) if other == command => {}
                    Some(other) => problems.push(Problem::Twice(keys, other, command)),
                }
            }
        }
        for (keys, command) in usual() {
            if !changes.contains_key(command.name()) && map.command(keys).is_none() {
                map.keys.push((keys, command));
            }
        }
        (map, problems)
    }

    pub fn command(&self, keys: Keys) -> Option<Command> {
        let mut all = self.keys.iter();
        all.find(|(other, _)| *other == keys)
            .map(|(_, command)| *command)
    }

    pub fn keys(&self, command: Command) -> impl Iterator<Item = Keys> {
        let of_command = self.keys.iter().filter(move |(_, other)| *other == command);
        of_command.map(|(keys, _)| *keys)
    }

    /// Which of these keys belong to other commands now.
    pub fn taken(&self, command: Command, keys: &[Keys]) -> Vec<(Keys, Command)> {
        let owner = |&keys: &Keys| Some((keys, self.command(keys)?));
        let mut taken: Vec<_> = keys.iter().filter_map(owner).collect();
        taken.retain(|(_, owner)| *owner != command);
        taken
    }

    /// The command of an event, if it is one. Where the user types text, keys
    /// that belong to text are none.
    pub fn command_of(&self, event: &Event, held: Modifiers, typing: bool) -> Option<Command> {
        let keys = Keys::of(event, held)?;
        let is_for_text = match keys {
            Keys::Type(_) => true,
            Keys::Press(modifiers, key) => !modifiers.alt && !is_never_text(key),
        };
        if typing && is_for_text {
            return None;
        }
        self.command(keys)
    }

    /// Makes these the keys that menus show.
    pub fn install(self: &Arc<Self>, context: &Context) {
        context.data_mut(|data| data.insert_temp(Id::NULL, self.clone()));
    }

    pub fn installed(context: &Context) -> Arc<Self> {
        let map = context.data(|data| data.get_temp::<Arc<Self>>(Id::NULL));
        map.unwrap_or_default()
    }
}

fn usual() -> impl Iterator<Item = (Keys, Command)> {
    let pressed = USUAL.iter();
    let pressed = pressed.map(|&(modifiers, key, command)| (Keys::Press(modifiers, key), command));
    let typed = USUAL_CHARACTERS.iter();
    pressed.chain(typed.map(|&(character, command)| (Keys::Type(character), command)))
}

/// Gives a command these keys and no others. Commands that had them lose them.
pub fn change(changes: &mut Changes, command: Command, keys: &[Keys]) {
    for wanted in changes.values_mut() {
        let is_free = |text: &String| text.parse().is_ok_and(|other| !keys.contains(&other));
        let rest = wanted.texts().iter().filter(|text| is_free(text)).cloned();
        *wanted = Wanted::Several(rest.collect());
    }
    if keys == command.usual_keys() {
        changes.remove(command.name());
    } else {
        let texts = keys.iter().map(Keys::to_string).collect();
        changes.insert(command.name().to_owned(), Wanted::Several(texts));
    }
}

impl Command {
    /// The keys as long as the user has not changed them.
    pub fn usual_keys(self) -> Vec<Keys> {
        let of_command = usual().filter(|(_, command)| *command == self);
        of_command.map(|(keys, _)| keys).collect()
    }

    /// The keys to show next to the command. Empty if there are none.
    pub fn keys(self, context: &Context) -> String {
        let map = Keymap::installed(context);
        let first = map.keys(self).next();
        first.map_or(String::new(), |keys| keys.show(context))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// Modifiers as the system tells them.
    const REAL_CTRL: Modifiers = Modifiers {
        ctrl: true,
        command: true,
        ..NONE
    };

    fn press(modifiers: Modifiers, key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn command(event: &Event, typing: bool) -> Option<Command> {
        Keymap::default().command_of(event, NONE, typing)
    }

    fn changes(text: &str) -> Changes {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn no_key_has_two_meanings() {
        let mut seen = HashSet::new();
        for (keys, command) in usual() {
            assert!(seen.insert(keys), "{command:?} {keys}");
            assert!(keys.is_possible(), "{command:?} {keys}");
            assert_eq!(keys.to_string().parse(), Ok(keys));
        }
    }

    #[test]
    fn keys_are_recognised() {
        assert_eq!(command(&press(NONE, Key::F5), false), Some(Command::Copy));
        assert_eq!(
            command(&press(SHIFT, Key::F6), false),
            Some(Command::Rename)
        );
        assert_eq!(
            command(&press(REAL_CTRL, Key::T), false),
            Some(Command::NewTab)
        );
        assert_eq!(command(&press(ALT, Key::F6), false), None);
        assert_eq!(
            command(&Event::Text("+".into()), false),
            Some(Command::MarkPattern)
        );
    }

    #[test]
    fn clipboard_keys_of_the_system_are_recognised() {
        let map = Keymap::default();
        let command = |event: Event, held| map.command_of(&event, held, false);
        let paste = || Event::Paste("text".into());
        assert_eq!(command(Event::Copy, REAL_CTRL), Some(Command::ClipCopy));
        assert_eq!(command(Event::Cut, REAL_CTRL), Some(Command::ClipCut));
        assert_eq!(command(paste(), REAL_CTRL), Some(Command::ClipPaste));
        // What Windows says for Shift+Delete and Shift+Insert.
        assert_eq!(command(Event::Cut, SHIFT), Some(Command::Delete));
        assert_eq!(command(paste(), SHIFT), Some(Command::ClipPaste));
    }

    #[test]
    fn typing_is_not_disturbed() {
        for key in [Key::Backspace, Key::Delete, Key::Insert, Key::F] {
            assert_eq!(command(&press(NONE, key), true), None, "{key:?}");
        }
        assert_eq!(
            command(&press(REAL_CTRL, Key::A), true),
            None,
            "marks all text"
        );
        assert_eq!(command(&Event::Copy, true), None);
        assert_eq!(command(&Event::Text("+".into()), true), None);
        for (key, wanted) in [(Key::F5, Command::Copy), (Key::Enter, Command::Open)] {
            assert_eq!(command(&press(NONE, key), true), Some(wanted));
        }
    }

    #[test]
    fn keys_are_read_from_text() {
        let read = |text: &str| text.parse::<Keys>().map(|keys| keys.to_string());
        for text in ["F5", "Ctrl+Shift+N", "Alt+Up", "Ctrl+Plus", "+", "/"] {
            assert_eq!(read(text), Ok(text.to_owned()));
        }
        assert_eq!(read(" shift + CTRL + f5 "), Ok("Ctrl+Shift+F5".to_owned()));
        assert_eq!(read("Ctrl+,"), Ok("Ctrl+Comma".to_owned()));
        // Needed for the filter, the list and windows, or no keys at all.
        for text in [
            "a",
            "A",
            " ",
            "Shift+A",
            "Up",
            "Shift+Down",
            "Escape",
            "Ctrl+Escape",
        ] {
            assert_eq!(read(text), Err(()), "{text}");
        }
        for text in ["", "Ctrl+", "Ctrl", "Hyper+A", "F99", "Ctrl++A"] {
            assert_eq!(read(text), Err(()), "{text}");
        }
    }

    #[test]
    fn the_user_can_change_keys() {
        let (map, problems) = Keymap::new(&changes(
            r#"{"Copy": ["Ctrl+T", "F5"], "Terminal": [], "Swap": "Alt+U"}"#,
        ));
        assert_eq!(problems, []);
        let keys = |command| {
            let keys: Vec<_> = map.keys(command).map(|keys| keys.to_string()).collect();
            keys.join(" ")
        };
        assert_eq!(keys(Command::Copy), "Ctrl+T F5");
        assert_eq!(keys(Command::NewTab), "", "its key was taken");
        assert_eq!(keys(Command::Terminal), "");
        assert_eq!(keys(Command::Swap), "Alt+U", "without the usual one");
        assert_eq!(keys(Command::Move), "F6");
        let pressed = map.command_of(&press(REAL_CTRL, Key::T), REAL_CTRL, false);
        assert_eq!(pressed, Some(Command::Copy));
        assert_eq!(map.command_of(&press(NONE, Key::F9), NONE, false), None);
    }

    #[test]
    fn keys_go_from_one_command_to_another() {
        let mut settings = changes(r#"{"Swap": "Alt+U", "FromTheFuture": ["Alt+F"]}"#);
        let parse = |texts: &[&str]| -> Vec<Keys> {
            texts.iter().map(|text| text.parse().unwrap()).collect()
        };
        let wanted = parse(&["F5", "Alt+U", "Ctrl+T"]);
        let map = |settings: &Changes| Keymap::new(settings).0;
        assert_eq!(
            map(&settings).taken(Command::Copy, &wanted),
            [(wanted[1], Command::Swap), (wanted[2], Command::NewTab)]
        );
        change(&mut settings, Command::Copy, &wanted);
        let (now, problems) = Keymap::new(&settings);
        assert_eq!(problems, [Problem::Unknown("FromTheFuture".into())]);
        assert!(now.keys(Command::Copy).eq(wanted.iter().copied()));
        assert_eq!(now.keys(Command::Swap).count(), 0);
        assert_eq!(now.keys(Command::NewTab).count(), 0);

        // The usual keys come back to both.
        change(&mut settings, Command::Copy, &Command::Copy.usual_keys());
        assert!(!settings.contains_key("Copy"));
        let now = map(&settings);
        assert!(now.keys(Command::NewTab).eq(parse(&["Ctrl+T"])));
        change(&mut settings, Command::Swap, &Command::Swap.usual_keys());
        assert_eq!(settings, changes(r#"{"FromTheFuture": ["Alt+F"]}"#));
    }

    #[test]
    fn problems_in_the_settings_are_found() {
        let (map, problems) = Keymap::new(&changes(
            r#"{"Copy": ["F5", "F5", "F5+F6"], "FromTheFuture": ["F6"], "Move": ["F5", "Alt+M"]}"#,
        ));
        let f5 = Keys::Press(NONE, Key::F5);
        assert_eq!(
            problems,
            [
                Problem::Unreadable(Command::Copy, "F5+F6".into()),
                Problem::Unknown("FromTheFuture".into()),
                Problem::Twice(f5, Command::Copy, Command::Move),
            ]
        );
        assert_eq!(map.command(f5), Some(Command::Copy));
        assert_eq!(map.keys(Command::Move).count(), 1);
        assert_eq!(map.keys(Command::Copy).count(), 1);
    }
}
