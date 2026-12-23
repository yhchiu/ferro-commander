//! The bars above and below the panes, and the menus.

use super::{icon_button, icon_button_at, line};
use crate::{
    app::{Act, PaneMenu, Shared},
    i18n::t,
    keys::Command,
    theme::{self, palette},
};
use egui::{
    Align, Button, CornerRadius, FontId, Layout, Rect, RichText, Sense, Ui, Vec2, WidgetInfo,
    WidgetType, containers::menu::MenuButton, vec2,
};
use egui_phosphor::regular as icon;

/// An entry of a menu.
pub fn command_item(ui: &mut Ui, command: Command, acts: &mut Vec<Act>) {
    let keys = RichText::new(command.keys(ui.ctx()))
        .color(palette(ui).faint)
        .size(12.0);
    let button = Button::new((
        RichText::new(command.icon()).size(16.0),
        format!(" {}", command.title()),
    ))
    .right_text(keys)
    .min_size(vec2(230.0, 0.0));
    if ui.add(button).clicked() {
        acts.push(Act::Run(command));
    }
}

/// Commands of a menu. `None` is a line.
type Items = &'static [Option<Command>];

const ITEM: Items = &[
    Some(Command::Open),
    Some(Command::OpenOther),
    Some(Command::View),
    Some(Command::Edit),
    None,
    Some(Command::Copy),
    Some(Command::Move),
    Some(Command::Rename),
    Some(Command::MultiRename),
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
    Some(Command::Refresh),
    Some(Command::Hidden),
    Some(Command::Terminal),
];

pub fn menu_items(ui: &mut Ui, menu: PaneMenu, acts: &mut Vec<Act>) {
    items(
        ui,
        match menu {
            PaneMenu::Item => ITEM,
            PaneMenu::Folder => FOLDER,
        },
        acts,
    );
}

fn items(ui: &mut Ui, items: Items, acts: &mut Vec<Act>) {
    ui.spacing_mut().item_spacing.y = 2.0;
    for item in items {
        match item {
            Some(command) => command_item(ui, *command, acts),
            None => {
                ui.separator();
            }
        }
    }
}

const FILES: Items = &[
    Some(Command::Open),
    Some(Command::View),
    Some(Command::Edit),
    Some(Command::Copy),
    Some(Command::Move),
    Some(Command::Rename),
    Some(Command::MultiRename),
    Some(Command::NewFolder),
    Some(Command::NewFile),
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
    Some(Command::UnmarkAll),
    Some(Command::InvertMarks),
    Some(Command::MarkPattern),
    Some(Command::UnmarkPattern),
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
    Some(Command::Favorite),
    None,
    Some(Command::OtherPane),
    Some(Command::Swap),
    Some(Command::SameFolder),
    Some(Command::OpenOther),
    None,
    Some(Command::NewTab),
    Some(Command::CloseTab),
    Some(Command::NextTab),
    Some(Command::PreviousTab),
];

const VIEW: Items = &[
    Some(Command::Details),
    Some(Command::Brief),
    Some(Command::Thumbnails),
    None,
    Some(Command::Refresh),
    Some(Command::Filter),
    Some(Command::Hidden),
    Some(Command::Sidebar),
    Some(Command::Theme),
];

const TOOLS: Items = &[
    Some(Command::Search),
    Some(Command::MultiRename),
    Some(Command::Compare),
    Some(Command::Connect),
    Some(Command::Terminal),
];

fn main_menu(ui: &mut Ui, acts: &mut Vec<Act>) {
    ui.spacing_mut().item_spacing.y = 2.0;
    let menus = [
        (icon::FILES, t().menu_files, FILES),
        (icon::CHECK_SQUARE, t().menu_marks, MARKS),
        (icon::SIGNPOST, t().menu_go, GO),
        (icon::LAYOUT, t().menu_view, VIEW),
        (icon::WRENCH, t().menu_tools, TOOLS),
    ];
    for (symbol, title, entries) in menus {
        let label = (RichText::new(symbol).size(16.0), format!(" {title}"));
        ui.menu_button(label, |ui| items(ui, entries, acts));
    }
    ui.separator();
    for command in [
        Command::Settings,
        Command::Keys,
        Command::About,
        Command::Quit,
    ] {
        command_item(ui, command, acts);
    }
}

pub fn toolbar(ui: &mut Ui, shared: &Shared, acts: &mut Vec<Act>) {
    ui.spacing_mut().item_spacing.x = 2.0;
    const SIZE: f32 = 32.0;
    ui.horizontal_centered(|ui| {
        let symbol = RichText::new(icon::LIST).size(19.0).color(palette(ui).dim);
        let button = Button::new(symbol)
            .min_size(Vec2::splat(SIZE))
            .frame_when_inactive(false);
        let (menu, _) = MenuButton::from_button(button).ui(ui, |ui| main_menu(ui, acts));
        menu.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, t().menu));
        let mut button = |ui: &mut Ui, command: Command, on: bool| {
            if icon_button_at(ui, command.icon(), &hint(ui, command), SIZE, on).clicked() {
                acts.push(Act::Run(command));
            }
        };
        button(ui, Command::Sidebar, shared.settings.sidebar);
        separator(ui);
        for command in LEFT {
            button(ui, *command, false);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for command in RIGHT {
                let on = *command == Command::Hidden && shared.settings.show_hidden;
                button(ui, *command, on);
            }
        });
    });
}

const LEFT: &[Command] = &[
    Command::NewFolder,
    Command::NewFile,
    Command::Swap,
    Command::SameFolder,
    Command::Search,
    Command::MultiRename,
    Command::Connect,
    Command::Terminal,
];

const RIGHT: &[Command] = &[Command::Settings, Command::Theme, Command::Hidden];

fn separator(ui: &mut Ui) {
    let (area, _) = ui.allocate_exact_size(vec2(13.0, 18.0), Sense::hover());
    let stroke = egui::Stroke::new(1.0_f32, palette(ui).border);
    ui.painter().vline(area.center().x, area.y_range(), stroke);
}

/// Name of a command and its keys.
fn hint(ui: &Ui, command: Command) -> String {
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

/// Everything the keyboard can do.
pub fn key_list(ui: &mut Ui) {
    let p = palette(ui);
    let titles = [
        (t().menu_files, FILES),
        (t().menu_marks, MARKS),
        (t().menu_go, GO),
        (t().menu_view, VIEW),
        (t().menu_tools, TOOLS),
    ];
    ui.columns(2, |columns| {
        for (index, (title, commands)) in titles.into_iter().enumerate() {
            let ui = &mut columns[[0, 1, 1, 0, 0][index]];
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(
                RichText::new(title)
                    .font(theme::semibold(13.0))
                    .color(p.accent_text),
            );
            for command in commands.iter().flatten() {
                let keys = command.keys(ui.ctx());
                if keys.is_empty() {
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new(command.title()).size(13.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(keys).monospace().size(12.0).color(p.dim));
                    });
                });
            }
            ui.add_space(12.0);
        }
    });
}

/// A button for a bar inside a page.
pub fn close_button(ui: &mut Ui) -> bool {
    icon_button(ui, icon::X, t().close, 28.0).clicked()
}
