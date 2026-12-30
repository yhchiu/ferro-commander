//! The bar above the panes.

use super::{bars, icon_button_at, icon_button_with, settings::Category, shortened, text_width};
use crate::{
    app::{Act, Shared},
    i18n::t,
    keys::Command,
    pane,
    settings::View,
    theme::palette,
    toolbar::{self, Item},
};
use egui::{
    Button, Popup, RichText, Sense, TextStyle, TextWrapMode, Ui, Vec2, WidgetInfo, WidgetType,
    containers::menu::MenuButton, vec2,
};
use egui_phosphor::regular as icon;

const BUTTON: f32 = 32.0;
const SEPARATOR: f32 = 13.0;
const GAP: f32 = 2.0;

/// The menu of the program. Without the bar it is next to the tabs, because
/// there must be a way to it.
pub fn menu_button(ui: &mut Ui, size: f32, acts: &mut Vec<Act>) {
    let symbol = RichText::new(icon::LIST).size(size * 0.6);
    let button = Button::new(symbol.color(palette(ui).dim))
        .min_size(Vec2::splat(size))
        .frame_when_inactive(false);
    let (menu, _) = MenuButton::from_button(button).ui(ui, |ui| bars::main_menu(ui, acts));
    menu.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, t().menu));
}

pub fn show(ui: &mut Ui, shared: &Shared, acts: &mut Vec<Act>) {
    ui.spacing_mut().item_spacing.x = GAP;
    let background = ui.interact(ui.max_rect(), ui.id().with("free"), Sense::click());
    background.context_menu(|ui| own_menu(ui, acts));
    ui.horizontal_centered(|ui| {
        menu_button(ui, BUTTON, acts);
        let items: Vec<&Item> = shared
            .settings
            .toolbar_items()
            .iter()
            // Buttons of newer versions
            .filter(|item| matches!(item, Item::Separator | Item::Space) || item.icon().is_some())
            .collect();
        let room = ui.available_width();
        let (count, space) = arrange(&items, room);
        for item in &items[..count] {
            match item {
                Item::Separator => separator(ui),
                Item::Space => {
                    ui.allocate_exact_size(vec2(space, BUTTON), Sense::hover());
                }
                _ => button(ui, item, shared, acts),
            }
        }
        if count < items.len() {
            let more = icon_button_at(ui, icon::CARET_DOUBLE_RIGHT, t().more, BUTTON, false);
            Popup::menu(&more).show(|ui| {
                bars::long_menu(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for item in &items[count..] {
                        entry(ui, item, acts);
                    }
                });
            });
        }
    });
}

/// How many items fit, and how wide a space between them is.
fn arrange(items: &[&Item], room: f32) -> (usize, f32) {
    let width = |item: &&Item| match item {
        Item::Separator => SEPARATOR + GAP,
        Item::Space => GAP,
        _ => BUTTON + GAP,
    };
    let all: f32 = items.iter().map(width).sum();
    if all <= room {
        let is_space = |item: &&&Item| matches!(item, Item::Space);
        let spaces = items.iter().filter(is_space).count();
        return (items.len(), (room - all) / spaces.max(1) as f32);
    }
    // One button for the others
    let mut left = room - BUTTON - GAP;
    let fits = |item: &&&Item| {
        left -= width(item);
        left >= 0.0
    };
    (items.iter().take_while(fits).count(), 0.0)
}

fn button(ui: &mut Ui, item: &Item, shared: &Shared, acts: &mut Vec<Act>) {
    let Some(symbol) = item.icon() else { return };
    let title = item.title();
    let (label, target, is_on) = match item {
        Item::Command { name, .. } => {
            let Some(command) = Command::named(name) else {
                return;
            };
            let hint = bars::hint(ui, command);
            (hint, String::new(), is_on(command, shared))
        }
        Item::Folder { path, .. } => {
            let is_here =
                shared.here.fs.label().is_empty() && shared.here.path == toolbar::folder(path);
            (title, path.clone(), is_here)
        }
        Item::Program { line, .. } => (title, line.clone(), false),
        _ => return,
    };
    let hint = |ui: &mut Ui| {
        ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
        ui.label(hint(ui, &label, &target));
    };
    let response = icon_button_with(ui, symbol, &label, hint, BUTTON, is_on);
    if response.clicked() {
        acts.extend(act(item));
    }
    response.context_menu(|ui| own_menu(ui, acts));
    if response.middle_clicked()
        && let Item::Folder { path, .. } = item
    {
        acts.push(Act::NewTabHere(pane::local(toolbar::folder(path))));
    }
}

/// Name and target of a button in one line, as in `Notes (C:\\Tools\\notes.exe)`. If there is not
/// enough room for both, the name and the end of the target matter most.
fn hint(ui: &Ui, title: &str, target: &str) -> String {
    let room = ui.ctx().content_rect().width() - 48.0;
    let font = TextStyle::Body.resolve(ui.style());
    if target.is_empty() || target == title {
        return shortened(ui, title, font, room).into_owned();
    }
    let around = text_width(ui, " ()", font.clone());
    let title = shortened(ui, title, font.clone(), (room - around) / 2.0);
    let rest = room - around - text_width(ui, &title, font.clone());
    format!("{title} ({})", shortened(ui, target, font, rest))
}

/// What can be done with the bar itself.
fn own_menu(ui: &mut Ui, acts: &mut Vec<Act>) {
    if bars::entry(ui, icon::SLIDERS, t().change_toolbar, "").clicked() {
        acts.push(Act::OpenSettings(Category::Toolbar));
    }
    if bars::entry(ui, icon::EYE_SLASH, t().hide_toolbar, "").clicked() {
        acts.push(Act::Run(Command::Toolbar));
    }
}

/// The same as an entry of a menu.
fn entry(ui: &mut Ui, item: &Item, acts: &mut Vec<Act>) {
    match item {
        Item::Separator => {
            ui.separator();
        }
        Item::Command { name, .. } => {
            if let Some(command) = Command::named(name) {
                bars::command_item(ui, command, acts);
            }
        }
        _ => {
            let Some(symbol) = item.icon() else { return };
            if bars::entry(ui, symbol, &item.title(), "").clicked() {
                acts.extend(act(item));
            }
        }
    }
}

fn act(item: &Item) -> Option<Act> {
    match item {
        Item::Command { name, .. } => Command::named(name).map(Act::Run),
        Item::Folder { path, .. } => Some(Act::GoHere(pane::local(toolbar::folder(path)))),
        Item::Program { line, .. } => Some(Act::StartProgram(line.clone())),
        _ => None,
    }
}

/// Whether the button of a command that turns something on is highlighted.
fn is_on(command: Command, shared: &Shared) -> bool {
    match command {
        Command::Sidebar => shared.settings.sidebar,
        Command::Hidden => shared.settings.show_hidden,
        Command::Details => shared.view == View::Details,
        Command::Brief => shared.view == View::Brief,
        Command::Thumbnails => shared.view == View::Thumbnails,
        Command::Flat => shared.is_flat,
        Command::QuickView => shared.has_quick_view,
        Command::Together => shared.is_together,
        _ => false,
    }
}

fn separator(ui: &mut Ui) {
    let (area, _) = ui.allocate_exact_size(vec2(SEPARATOR, 18.0), Sense::hover());
    let stroke = egui::Stroke::new(1.0_f32, palette(ui).border);
    ui.painter().vline(area.center().x, area.y_range(), stroke);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_that_do_not_fit_go_into_a_menu() {
        let command = Item::command(Command::Copy);
        let items = [&command, &Item::Separator, &command, &Item::Space, &command];
        let all = 3.0 * 34.0 + 15.0 + 2.0;
        assert_eq!(arrange(&items, all), (5, 0.0));
        assert_eq!(arrange(&items, all + 100.0), (5, 100.0));
        // Room for the button that leads to the others
        assert_eq!(arrange(&items, all - 1.0), (3, 0.0));
        assert_eq!(arrange(&items, 34.0 + 34.0 + 15.0), (2, 0.0));
        assert_eq!(arrange(&items, 10.0), (0, 0.0));
        assert_eq!(arrange(&[], 10.0), (0, 10.0));
    }
}
