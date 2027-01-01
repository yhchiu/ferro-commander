//! The bars above and below the panes, and the menus.

use super::{dialogs::follow_focus, icon_button, line, symbol::Symbol};
use crate::{
    app::{Act, PaneMenu},
    i18n::t,
    keys::Command,
    tab::Tab,
    theme::{self, palette},
};
use egui::{
    Align, Button, CornerRadius, FontId, Rect, Response, RichText, ScrollArea, Sense, TextWrapMode,
    Ui, WidgetInfo, WidgetType, vec2,
};
use egui_phosphor::regular as icon;

/// Whether a command can do something with what is chosen in a list, or with its folder. Others
/// are grey in the menus of the list, as far as the commands themselves do not say what is
/// missing.
fn is_possible(command: Command, tab: &Tab) -> bool {
    let current = tab.current();
    let is_folder = current.is_some_and(|item| item.kind.is_dir_like());
    match command {
        Command::View | Command::Rename => current.is_some(),
        Command::Edit | Command::OpenCopy => current.is_some() && !is_folder,
        // Other programs get copies of files, but not of folders.
        Command::OpenUsual | Command::OpenWith => {
            current.is_some() && (!is_folder || tab.is_known_to_others(current))
        }
        Command::Terminal => tab.is_known_to_others(None),
        Command::Pack
        | Command::Extract
        | Command::TestArchive
        | Command::Copy
        | Command::Move
        | Command::MultiRename
        | Command::CreateLink
        | Command::Trash
        | Command::Delete
        | Command::ClipCopy
        | Command::ClipCut
        | Command::CopyNames
        | Command::CopyPaths
        | Command::Properties => current.is_some() || tab.marked_count() > 0,
        _ => true,
    }
}

/// An entry of a menu.
pub fn command_item(ui: &mut Ui, command: Command, acts: &mut Vec<Act>) {
    let keys = command.keys(ui.ctx());
    if entry(ui, command.icon(), command.title(), &keys).clicked() {
        acts.push(Act::Run(command));
    }
}

/// Anything in a menu, with keys at the right.
pub fn entry<'a>(ui: &mut Ui, symbol: impl Into<Symbol<'a>>, title: &str, keys: &str) -> Response {
    let keys = RichText::new(keys).color(palette(ui).faint).size(12.0);
    symbol.into().button(ui, 16.0, |symbol| {
        Button::new((symbol, format!(" {title}")))
            .right_text(keys)
            .min_size(vec2(230.0, 0.0))
    })
}

/// Commands of a menu. `None` is a line.
pub type Items = &'static [Option<Command>];

const ITEM: Items = &[
    Some(Command::Open),
    Some(Command::OpenUsual),
    Some(Command::OpenWith),
    Some(Command::OpenCopy),
    Some(Command::OpenOther),
    Some(Command::View),
    Some(Command::Edit),
    None,
    Some(Command::Pack),
    Some(Command::Extract),
    Some(Command::TestArchive),
    None,
    Some(Command::Copy),
    Some(Command::Move),
    Some(Command::Rename),
    Some(Command::MultiRename),
    Some(Command::CreateLink),
    Some(Command::Trash),
    Some(Command::Delete),
    None,
    Some(Command::ClipCopy),
    Some(Command::ClipCut),
    Some(Command::CopyNames),
    Some(Command::CopyPaths),
    None,
    Some(Command::Properties),
];

const FOLDER: Items = &[
    Some(Command::NewFolder),
    Some(Command::NewFile),
    Some(Command::ClipPaste),
    None,
    Some(Command::MarkAll),
    Some(Command::MarkFiles),
    Some(Command::InvertMarks),
    Some(Command::InvertFiles),
    None,
    Some(Command::UsualOrder),
    Some(Command::Refresh),
    Some(Command::Hidden),
    Some(Command::Terminal),
];

/// `is_for_viewer` tells whether the item opens there, so that there must be another way to its
/// program. `is_played` tells whether its program would not get a copy.
pub fn menu_items(
    ui: &mut Ui,
    menu: PaneMenu,
    tab: &Tab,
    is_for_viewer: bool,
    is_played: bool,
    acts: &mut Vec<Act>,
) {
    let entries = match menu {
        PaneMenu::Item => ITEM,
        PaneMenu::Folder => FOLDER,
    };
    let entries = entries.iter().copied();
    let entries = entries.filter(|entry| match entry {
        Some(Command::OpenUsual) => is_for_viewer,
        Some(Command::OpenCopy) => is_played,
        _ => true,
    });
    items(ui, entries, |command| is_possible(command, tab), acts);
}

/// Long menus do not fit into small windows.
pub fn long_menu(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    long_menu_above(ui, 0.0, content);
}

/// The same if something with this height stays in sight below it.
pub fn long_menu_above(ui: &mut Ui, rest: f32, content: impl FnOnce(&mut Ui)) {
    let height = ui.ctx().content_rect().height() - 32.0;
    // Menus have a smaller limit of their own.
    ui.set_max_height(height);
    // The bar takes room, but does not break names in two.
    ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
    let id = ui.id().with("long menu");
    let area = ScrollArea::vertical().max_height(height - rest);
    area.show(ui, |ui| {
        content(ui);
        follow_focus(ui, id);
    });
}

fn items(
    ui: &mut Ui,
    items: impl IntoIterator<Item = Option<Command>>,
    is_possible: impl Fn(Command) -> bool,
    acts: &mut Vec<Act>,
) {
    ui.spacing_mut().item_spacing.y = 2.0;
    for item in items {
        match item {
            Some(command) => {
                ui.add_enabled_ui(is_possible(command), |ui| command_item(ui, command, acts));
            }
            None => {
                ui.separator();
            }
        }
    }
}

const FILES: Items = &[
    Some(Command::Open),
    Some(Command::OpenUsual),
    Some(Command::OpenWith),
    Some(Command::OpenCopy),
    Some(Command::View),
    Some(Command::Edit),
    Some(Command::Copy),
    Some(Command::Move),
    Some(Command::Rename),
    Some(Command::MultiRename),
    Some(Command::NewFolder),
    Some(Command::NewFile),
    Some(Command::CreateLink),
    Some(Command::Trash),
    Some(Command::Delete),
    None,
    Some(Command::ClipCopy),
    Some(Command::ClipCut),
    Some(Command::ClipPaste),
    Some(Command::CopyNames),
    Some(Command::CopyPaths),
    None,
    Some(Command::Properties),
];

const MARKS: Items = &[
    Some(Command::Mark),
    Some(Command::MarkAll),
    Some(Command::MarkFiles),
    Some(Command::UnmarkAll),
    Some(Command::InvertMarks),
    Some(Command::InvertFiles),
    Some(Command::MarkPattern),
    Some(Command::UnmarkPattern),
    Some(Command::MarkAlike),
    Some(Command::UnmarkAlike),
    Some(Command::RestoreMarks),
    Some(Command::Compare),
    None,
    Some(Command::Sizes),
];

const GO: Items = &[
    Some(Command::Back),
    Some(Command::Forward),
    Some(Command::Parent),
    Some(Command::Root),
    Some(Command::Home),
    Some(Command::GoTo),
    Some(Command::History),
    Some(Command::OpenTrash),
    Some(Command::Favorite),
    None,
    Some(Command::OtherPane),
    Some(Command::Swap),
    Some(Command::SameFolder),
    Some(Command::Together),
    Some(Command::OpenOther),
    None,
    Some(Command::NewTab),
    Some(Command::CloseTab),
    Some(Command::NextTab),
    Some(Command::PreviousTab),
    Some(Command::MoveTabLeft),
    Some(Command::MoveTabRight),
    Some(Command::RenameTab),
    Some(Command::LockTab),
];

const VIEW: Items = &[
    Some(Command::Details),
    Some(Command::Brief),
    Some(Command::Thumbnails),
    Some(Command::Flat),
    Some(Command::QuickView),
    None,
    Some(Command::UsualOrder),
    Some(Command::Refresh),
    Some(Command::Filter),
    Some(Command::Hidden),
    Some(Command::Toolbar),
    Some(Command::Sidebar),
    Some(Command::Theme),
];

const ARCHIVES: Items = &[
    Some(Command::Pack),
    Some(Command::Extract),
    Some(Command::TestArchive),
    None,
    Some(Command::OpenArchive),
    Some(Command::ArchiveOptions),
];

const TOOLS: Items = &[
    Some(Command::Search),
    Some(Command::Duplicates),
    Some(Command::MultiRename),
    None,
    Some(Command::CompareFiles),
    Some(Command::Compare),
    Some(Command::Sync),
    None,
    Some(Command::ListFiles),
    Some(Command::Checksums),
    Some(Command::Verify),
    None,
    Some(Command::Split),
    Some(Command::Combine),
    None,
    Some(Command::Connect),
    Some(Command::Terminal),
];

/// The menus inside the menu of the program: icon, title and commands.
pub fn menus() -> [(&'static str, &'static str, Items); 6] {
    [
        (icon::FILES, t().menu_files, FILES),
        (icon::CHECK_SQUARE, t().menu_marks, MARKS),
        (icon::SIGNPOST, t().menu_go, GO),
        (icon::LAYOUT, t().menu_view, VIEW),
        (icon::FILE_ZIP, t().menu_archives, ARCHIVES),
        (icon::WRENCH, t().menu_tools, TOOLS),
    ]
}

/// Commands that are about the program itself.
pub const PROGRAM: [Command; 4] = [
    Command::Settings,
    Command::Keys,
    Command::About,
    Command::Quit,
];

/// `plays` tells whether programs may get something else than a copy.
pub fn main_menu(ui: &mut Ui, plays: bool, acts: &mut Vec<Act>) {
    long_menu(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (symbol, title, entries) in menus() {
            let label = (RichText::new(symbol).size(16.0), format!(" {title}"));
            let entries = entries.iter().copied();
            let entries = entries.filter(|entry| plays || *entry != Some(Command::OpenCopy));
            ui.menu_button(label, |ui| {
                long_menu(ui, |ui| items(ui, entries, |_| true, acts))
            });
        }
        ui.separator();
        for command in PROGRAM {
            command_item(ui, command, acts);
        }
    });
}

/// Name of a command and its keys.
pub fn hint(ui: &Ui, command: Command) -> String {
    let keys = command.keys(ui.ctx());
    if keys.is_empty() {
        command.title().to_owned()
    } else {
        format!("{}  ({keys})", command.title())
    }
}

const FUNCTION_KEYS: &[Command] = &[
    Command::Rename,
    Command::View,
    Command::Edit,
    Command::Copy,
    Command::Move,
    Command::NewFolder,
    Command::Trash,
    Command::Terminal,
];

/// The commands behind F2 to F9 as buttons.
pub fn function_keys(ui: &mut Ui, acts: &mut Vec<Act>) {
    let p = palette(ui);
    let area = ui.available_rect_before_wrap();
    let width =
        (area.width() - 6.0 * (FUNCTION_KEYS.len() - 1) as f32) / FUNCTION_KEYS.len() as f32;
    for (index, command) in FUNCTION_KEYS.iter().enumerate() {
        let left = area.left() + (width + 6.0) * index as f32;
        let place = Rect::from_min_size(egui::pos2(left, area.top()), vec2(width, area.height()));
        let response = ui.interact(place, ui.id().with(index), Sense::click());
        let title = command.title();
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, title));
        let fill = if response.hovered() {
            p.hover
        } else {
            p.surface
        };
        ui.painter()
            .rect_filled(place, CornerRadius::same(theme::RADIUS), fill);
        let keys = command.keys(ui.ctx());
        let small = FontId::monospace(11.0);
        let gap = 7.0;
        let key_width = super::text_width(ui, &keys, small.clone());
        let title_width = super::text_width(ui, title, FontId::proportional(13.0));
        let all = (key_width + gap + title_width).min(width - 12.0);
        let left = place.center().x - all / 2.0;
        let whole = Rect::from_x_y_ranges(left..=place.right() - 6.0, place.y_range());
        let keys = line(ui, whole, &keys, small, p.accent_text, Align::Min);
        let rest = whole.with_min_x(keys.right() + gap);
        line(
            ui,
            rest,
            title,
            FontId::proportional(13.0),
            p.dim,
            Align::Min,
        );
        if response.clicked() {
            acts.push(Act::Run(*command));
        }
    }
}

/// A button for a bar inside a page.
pub fn close_button(ui: &mut Ui) -> bool {
    icon_button(ui, icon::X, t().close, 28.0).clicked()
}
