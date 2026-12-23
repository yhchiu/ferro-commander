//! Everything the user can tell the program to do, and the keys for it.

use crate::i18n::t;
use egui::{Context, Event, Key, KeyboardShortcut, Modifiers};
use egui_phosphor::regular as icon;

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
    OpenWith: cmd_open_with, icon::SQUARES_FOUR;
    View: cmd_view, icon::EYE;
    Edit: cmd_edit, icon::PENCIL_SIMPLE;
    QuickView: cmd_quick_view, icon::APP_WINDOW;
    Copy: cmd_copy, icon::COPY;
    Move: cmd_move, icon::ARROW_FAT_RIGHT;
    Rename: cmd_rename, icon::TEXTBOX;
    MultiRename: cmd_multi_rename, icon::TEXT_AA;
    NewFolder: cmd_new_folder, icon::FOLDER_PLUS;
    NewFile: cmd_new_file, icon::FILE_PLUS;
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
    UnmarkAll: cmd_unmark_all, icon::SQUARE;
    InvertMarks: cmd_invert_marks, icon::SELECTION_INVERSE;
    MarkPattern: cmd_mark_pattern, icon::SELECTION_PLUS;
    UnmarkPattern: cmd_unmark_pattern, icon::SELECTION_SLASH;
    Compare: cmd_compare, icon::GIT_DIFF;
    Sizes: cmd_sizes, icon::RULER;

    Parent: cmd_parent, icon::ARROW_UP;
    Back: cmd_back, icon::ARROW_LEFT;
    Forward: cmd_forward, icon::ARROW_RIGHT;
    Root: cmd_root, icon::TREE_STRUCTURE;
    Home: cmd_home, icon::HOUSE;
    GoTo: cmd_go_to, icon::SIGNPOST;
    Refresh: cmd_refresh, icon::ARROW_CLOCKWISE;
    Filter: cmd_filter, icon::FUNNEL;
    Favorite: cmd_favorite, icon::STAR;

    OtherPane: cmd_other_pane, icon::ARROWS_LEFT_RIGHT;
    Swap: cmd_swap, icon::SWAP;
    SameFolder: cmd_same_folder, icon::EQUALS;
    OpenOther: cmd_open_other, icon::ARROW_LINE_RIGHT;
    NewTab: cmd_new_tab, icon::PLUS;
    CloseTab: cmd_close_tab, icon::X;
    NextTab: cmd_next_tab, icon::CARET_RIGHT;
    PreviousTab: cmd_previous_tab, icon::CARET_LEFT;

    Search: cmd_search, icon::MAGNIFYING_GLASS;
    Connect: cmd_connect, icon::PLUGS_CONNECTED;
    Terminal: cmd_terminal, icon::TERMINAL_WINDOW;
    Details: cmd_details, icon::ROWS;
    Brief: cmd_brief, icon::COLUMNS;
    Thumbnails: cmd_thumbnails, icon::SQUARES_FOUR;
    Flat: cmd_flat, icon::STACK;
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

/// The first key of a command is the one that menus show.
const KEYS: &[(Modifiers, Key, Command)] = &[
    (NONE, Key::Enter, Command::Open),
    (SHIFT, Key::Enter, Command::OpenWith),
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
    (CTRL_SHIFT, Key::N, Command::CopyNames),
    (CTRL_SHIFT, Key::P, Command::CopyPaths),
    (NONE, Key::Insert, Command::Mark),
    (CTRL, Key::A, Command::MarkAll),
    (CTRL, Key::D, Command::UnmarkAll),
    (CTRL, Key::I, Command::InvertMarks),
    (SHIFT, Key::F2, Command::Compare),
    (ALT, Key::S, Command::Sizes),
    (NONE, Key::Backspace, Command::Parent),
    (CTRL, Key::PageUp, Command::Parent),
    (ALT, Key::ArrowUp, Command::Parent),
    (ALT, Key::ArrowLeft, Command::Back),
    (ALT, Key::ArrowRight, Command::Forward),
    (CTRL, Key::Backslash, Command::Root),
    (ALT, Key::Home, Command::Home),
    (CTRL, Key::L, Command::GoTo),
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
    (ALT, Key::F7, Command::Search),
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

/// A command that the user typed rather than pressed.
const TYPED: &[(&str, Command)] = &[
    ("+", Command::MarkPattern),
    ("-", Command::UnmarkPattern),
    ("*", Command::InvertMarks),
];

impl Command {
    /// The keys to show next to the command. Empty if there are none.
    pub fn keys(self, context: &Context) -> String {
        let shortcut = KEYS.iter().find(|(_, _, command)| *command == self);
        if let Some(&(modifiers, key, _)) = shortcut {
            context.format_shortcut(&KeyboardShortcut::new(modifiers, key))
        } else {
            let typed = TYPED.iter().find(|(_, command)| *command == self);
            typed.map_or(String::new(), |(text, _)| (*text).to_owned())
        }
    }

    /// The command of an event, if it is one. Where the user types text, keys
    /// that belong to text are none.
    pub fn of(event: &Event, typing: bool) -> Option<Self> {
        match event {
            Event::Copy if !typing => Some(Self::ClipCopy),
            Event::Cut if !typing => Some(Self::ClipCut),
            Event::Paste(_) if !typing => Some(Self::ClipPaste),
            Event::Text(text) if !typing => TYPED
                .iter()
                .find(|(typed, _)| typed == text)
                .map(|(_, command)| *command),
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                let is_text_key = !modifiers.alt
                    && !matches!(key, Key::Enter | Key::Tab)
                    && !key.name().starts_with('F')
                    || *key == Key::F;
                if typing && is_text_key {
                    return None;
                }
                KEYS.iter()
                    .find(|(wanted, wanted_key, _)| {
                        wanted_key == key && modifiers.matches_exact(*wanted)
                    })
                    .map(|(_, _, command)| *command)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn press(modifiers: Modifiers, key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn no_key_has_two_meanings() {
        let mut seen = HashSet::new();
        for (modifiers, key, command) in KEYS {
            assert!(seen.insert((modifiers, key)), "{command:?} {key:?}");
        }
    }

    #[test]
    fn keys_are_recognised() {
        let ctrl = Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        assert_eq!(
            Command::of(&press(NONE, Key::F5), false),
            Some(Command::Copy)
        );
        assert_eq!(
            Command::of(&press(SHIFT, Key::F6), false),
            Some(Command::Rename)
        );
        assert_eq!(
            Command::of(&press(ctrl, Key::T), false),
            Some(Command::NewTab)
        );
        assert_eq!(Command::of(&press(ALT, Key::F5), false), None);
        assert_eq!(
            Command::of(&Event::Text("+".into()), false),
            Some(Command::MarkPattern)
        );
    }

    #[test]
    fn typing_is_not_disturbed() {
        for key in [Key::Backspace, Key::Delete, Key::Insert, Key::F] {
            assert_eq!(Command::of(&press(NONE, key), true), None, "{key:?}");
        }
        assert_eq!(
            Command::of(&press(CTRL, Key::A), true),
            None,
            "marks all text"
        );
        assert_eq!(Command::of(&Event::Copy, true), None);
        assert_eq!(Command::of(&Event::Text("+".into()), true), None);
        for (key, command) in [(Key::F5, Command::Copy), (Key::Enter, Command::Open)] {
            assert_eq!(Command::of(&press(NONE, key), true), Some(command));
        }
    }
}
