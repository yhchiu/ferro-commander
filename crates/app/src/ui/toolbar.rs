//! The bar above the panes.

use super::{
    bars, icon_button_at, icon_button_with, settings::Category, shortened, symbol::Symbol,
    text_width,
};
use crate::{
    app::{Act, Shared},
    dragging::Dragged,
    i18n::t,
    keys::Command,
    pane,
    settings::View,
    theme::palette,
    toolbar::{self, Item},
};
use egui::{
    Button, CursorIcon, DragAndDrop, PointerButton, Popup, Rect, Response, RichText, Sense, Stroke,
    TextStyle, TextWrapMode, Ui, Vec2, WidgetInfo, WidgetType, containers::menu::MenuButton, vec2,
};
use egui_phosphor::regular as icon;

const BUTTON: f32 = 32.0;
const SEPARATOR: f32 = 13.0;
const GAP: f32 = 2.0;

/// The menu of the program. Without the bar it is next to the tabs, because
/// there must be a way to it. `plays` is the setting, see [`bars::main_menu`].
pub fn menu_button(ui: &mut Ui, size: f32, plays: bool, acts: &mut Vec<Act>) {
    let symbol = RichText::new(icon::LIST).size(size * 0.6);
    let button = Button::new(symbol.color(palette(ui).dim))
        .min_size(Vec2::splat(size))
        .frame_when_inactive(false);
    let (menu, _) = MenuButton::from_button(button).ui(ui, |ui| bars::main_menu(ui, plays, acts));
    menu.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, t().menu));
}

/// `can_be_button` is whether files that are dragged from a list can be in the bar.
pub fn show(ui: &mut Ui, shared: &Shared, can_be_button: bool, acts: &mut Vec<Act>) {
    ui.spacing_mut().item_spacing.x = GAP;
    let background = ui.interact(ui.max_rect(), ui.id().with("free"), Sense::click());
    background.context_menu(|ui| own_menu(ui, acts));
    let bar = ui.interact(ui.max_rect(), ui.id().with("bar"), Sense::hover());
    ui.horizontal_centered(|ui| {
        menu_button(ui, BUTTON, shared.settings.play_from_servers, acts);
        let items = shared.settings.toolbar_items().iter().enumerate();
        let is_known =
            |item: &Item| matches!(item, Item::Separator | Item::Space) || item.icon().is_some();
        // Buttons of newer versions are left out, and stay where they are.
        let (places, items): (Vec<_>, Vec<_>) = items.filter(|(_, item)| is_known(item)).unzip();
        let room = ui.available_width();
        let (count, space) = arrange(&items, room);
        let mut areas = Vec::new();
        for (item, &place) in items[..count].iter().zip(&places) {
            let response = match item {
                Item::Separator => Some(separator(ui)),
                Item::Space => {
                    let size = vec2(space, BUTTON);
                    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
                    areas.push(area);
                    continue;
                }
                _ => button(ui, item, shared, acts),
            };
            let Some(response) = response else { continue };
            areas.push(response.rect);
            if response.drag_started_by(PointerButton::Primary) {
                response.dnd_set_drag_payload(DraggedButton(place));
            }
        }
        take_drops(ui, &bar, &areas, &places, can_be_button, acts);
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

/// The place in the settings of an item that the mouse is moving.
struct DraggedButton(usize);

/// Shows where a dragged button, or one that is made of files, goes, and puts it there in the
/// end. The shown items are in these areas and have these places in the settings. There can be
/// more places for those that do not fit. `can_be_button` is about the files.
fn take_drops(
    ui: &Ui,
    bar: &Response,
    areas: &[Rect],
    places: &[usize],
    can_be_button: bool,
    acts: &mut Vec<Act>,
) {
    let Some(pointer) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    let gap = nearest_gap(areas, pointer.x);
    let last = places.last().map_or(0, |last| last + 1);
    let to = places.get(gap).copied().unwrap_or(last);
    let mut show_line = false;
    // Asking for something else than what is dragged would lose it.
    if DragAndDrop::has_payload_of_type::<DraggedButton>(ui.ctx()) {
        // Next to itself is where it is already.
        let is_change = |from: usize| {
            let own = places.iter().position(|place| *place == from);
            own.is_none_or(|own| gap != own && gap != own + 1)
        };
        if let Some(from) = bar.dnd_release_payload::<DraggedButton>() {
            if is_change(from.0) {
                acts.push(Act::MoveButton(from.0, to));
            }
        } else if let Some(from) = bar.dnd_hover_payload::<DraggedButton>() {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            show_line = is_change(from.0);
        }
    } else if DragAndDrop::has_payload_of_type::<Dragged>(ui.ctx()) {
        if let Some(dragged) = bar.dnd_release_payload::<Dragged>() {
            if can_be_button {
                acts.push(Act::AddButtons(dragged, to));
            }
        } else if bar.dnd_hover_payload::<Dragged>().is_some() {
            show_line = can_be_button;
            ui.ctx().set_cursor_icon(match show_line {
                true => CursorIcon::Copy,
                false => CursorIcon::NoDrop,
            });
        }
    }
    if show_line && let Some(x) = place_of_gap(areas, gap) {
        let stroke = Stroke::new(2.0_f32, palette(ui).accent);
        let height = bar.rect.shrink2(vec2(0.0, 4.0)).y_range();
        ui.painter().vline(x, height, stroke);
    }
}

/// Where the line for a gap is: in front of the first area, between two of them, or behind the
/// last one.
fn place_of_gap(areas: &[Rect], gap: usize) -> Option<f32> {
    match areas.get(gap) {
        Some(next) => Some(next.left() - GAP / 2.0),
        None => areas.last().map(|last| last.right() + GAP / 2.0),
    }
}

fn nearest_gap(areas: &[Rect], x: f32) -> usize {
    let distance = |gap: &usize| place_of_gap(areas, *gap).map_or(0.0, |place| (place - x).abs());
    let gaps = 0..=areas.len();
    let nearest = gaps.min_by(|a, b| distance(a).total_cmp(&distance(b)));
    nearest.unwrap_or_default()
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

fn button(ui: &mut Ui, item: &Item, shared: &Shared, acts: &mut Vec<Act>) -> Option<Response> {
    let symbol = symbol(item)?;
    let title = item.title();
    let (label, target, is_on) = match item {
        Item::Command { name, .. } => {
            let command = Command::named(name)?;
            let hint = bars::hint(ui, command);
            (hint, String::new(), is_on(command, shared))
        }
        Item::Folder { path, .. } => {
            let is_here =
                shared.here.fs.label().is_empty() && shared.here.path == toolbar::folder(path);
            (title, path.clone(), is_here)
        }
        Item::Program { line, .. } => (title, line.clone(), false),
        _ => return None,
    };
    let hint = |ui: &mut Ui| {
        ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
        ui.label(hint(ui, &label, &target));
    };
    let response = icon_button_with(ui, symbol, &label, hint, BUTTON, is_on);
    let response = response.interact(Sense::drag());
    if response.clicked() {
        acts.extend(act(item));
    }
    response.context_menu(|ui| own_menu(ui, acts));
    if response.middle_clicked()
        && let Item::Folder { path, .. } = item
    {
        acts.push(Act::NewTabHere(pane::local(toolbar::folder(path))));
    }
    Some(response)
}

/// What a button shows. `None` for what this version does not know.
pub fn symbol(item: &Item) -> Option<Symbol<'_>> {
    Some(Symbol {
        glyph: item.icon()?,
        program: item.with_own_icon(),
    })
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
            let Some(symbol) = symbol(item) else { return };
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

/// Only the mouse sees that there is more than a line.
fn separator(ui: &mut Ui) -> Response {
    let (area, response) = ui.allocate_exact_size(vec2(SEPARATOR, BUTTON), Sense::drag());
    let color = match response.dragged() {
        true => palette(ui).dim,
        false => palette(ui).border,
    };
    let line = area.shrink2(vec2(0.0, (BUTTON - 18.0) / 2.0));
    let stroke = Stroke::new(1.0_f32, color);
    ui.painter().vline(area.center().x, line.y_range(), stroke);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_goes_to_the_nearest_gap() {
        let area = |x: f32, width: f32| Rect::from_min_size(egui::pos2(x, 0.0), vec2(width, 32.0));
        // A button, a separator, a wide space and a button
        let areas = [
            area(10.0, 32.0),
            area(44.0, 13.0),
            area(59.0, 300.0),
            area(361.0, 32.0),
        ];
        for (x, gap, place) in [
            (-50.0, 0, 9.0),
            (25.0, 0, 9.0),
            (27.0, 1, 43.0),
            (57.0, 2, 58.0),
            // Both ends of the space
            (200.0, 2, 58.0),
            (220.0, 3, 360.0),
            (370.0, 3, 360.0),
            (380.0, 4, 394.0),
            (999.0, 4, 394.0),
        ] {
            assert_eq!(nearest_gap(&areas, x), gap, "{x}");
            assert_eq!(place_of_gap(&areas, gap), Some(place));
        }
        assert_eq!(nearest_gap(&[], 5.0), 0);
        assert_eq!(place_of_gap(&[], 0), None);
    }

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
