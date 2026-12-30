//! The page of the settings that changes the bar above the panes.

use super::{bars, complaint, dialogs::field, icon_button, line, note};
use crate::{
    i18n::t,
    keys::Command,
    settings::Settings,
    theme::{self, palette},
    toolbar::{self, ICONS, Item},
};
use egui::{
    Align, Button, CornerRadius, CursorIcon, EventFilter, FontId, Frame, Id, Key, Margin,
    Modifiers, Popup, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
    WidgetInfo, WidgetType, pos2, style::ScrollAnimation, vec2,
};
use egui_phosphor::regular as icon;

const ROW: f32 = 32.0;

/// What the page remembers while the dialog is open.
#[derive(Clone, Default)]
struct State {
    /// The item whose details are shown.
    chosen: Option<usize>,
    /// The item that is being moved with the mouse.
    dragged: Option<usize>,
    /// The bar before it was reset.
    before: Option<Vec<Item>>,
    /// Whether the chosen item was just added, so that it gets the keyboard.
    is_new: bool,
    /// Whether all of the chosen item has to come into sight.
    reveal: bool,
}

/// What a row or its buttons want.
enum Change {
    Choose(Option<usize>),
    /// Gives an item the keyboard.
    Focus(usize),
    Move(usize, usize),
    Remove(usize),
}

pub fn show(ui: &mut Ui, id: Id, settings: &mut Settings, here: Option<&str>) {
    let id = id.with("toolbar");
    let mut state: State = ui.data(|data| data.get_temp(id)).unwrap_or_default();
    let mut items = settings.toolbar_items().to_vec();

    ui.checkbox(&mut settings.toolbar, t().show_toolbar);
    ui.horizontal(|ui| {
        let add = ui.button(format!("{}  {}", icon::PLUS, t().add_button));
        Popup::menu(&add).show(|ui| {
            let mut added = None;
            bars::long_menu(ui, |ui| added = add_menu(ui, here));
            if let Some(item) = added {
                // Behind the chosen one, or at the end
                let at = state.chosen.map_or(items.len(), |chosen| chosen + 1);
                items.insert(at.min(items.len()), item);
                state.chosen = Some(at.min(items.len() - 1));
                (state.is_new, state.reveal) = (true, true);
            }
        });
        if settings.toolbar_items.is_some() {
            if ui.button(t().restore_usual).clicked() {
                state = State {
                    before: Some(std::mem::replace(&mut items, toolbar::usual().to_vec())),
                    ..State::default()
                };
            }
        } else if state.before.is_some()
            && ui.button(t().undo_restoring).clicked()
            && let Some(before) = state.before.take()
        {
            items = before;
        }
    });
    note(ui, t().toolbar_note);
    // The buttons above stay in sight.
    ScrollArea::vertical()
        .id_salt("toolbar")
        .auto_shrink(false)
        .show(ui, |ui| list(ui, id, &mut state, &mut items));

    if items != settings.toolbar_items() {
        // Whoever puts everything back has the usual bar again.
        settings.toolbar_items = (items != toolbar::usual()).then_some(items);
    }
    ui.data_mut(|data| data.insert_temp(id, state));
}

fn add_menu(ui: &mut Ui, here: Option<&str>) -> Option<Item> {
    ui.spacing_mut().item_spacing.y = 2.0;
    let mut added = None;
    let folder = Item::Folder {
        path: here.unwrap_or("~").to_owned(),
        title: String::new(),
        icon: String::new(),
    };
    let program = Item::Program {
        line: String::new(),
        title: String::new(),
        icon: String::new(),
    };
    for item in [folder, program, Item::Separator, Item::Space] {
        let (symbol, title) = kind(&item);
        if bars::entry(ui, symbol, title, "").clicked() {
            added = Some(item);
        }
    }
    ui.separator();
    for (symbol, title, commands) in bars::menus() {
        let label = (RichText::new(symbol).size(16.0), format!(" {title}"));
        ui.menu_button(label, |ui| {
            bars::long_menu(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for &command in commands.iter().flatten() {
                    added = add_command(ui, command).or(added.take());
                }
            });
        });
    }
    for command in bars::PROGRAM {
        added = add_command(ui, command).or(added.take());
    }
    added
}

fn add_command(ui: &mut Ui, command: Command) -> Option<Item> {
    let entry = bars::entry(ui, command.icon(), command.title(), "");
    entry.clicked().then(|| Item::command(command))
}

/// Icon and name of a kind of item.
fn kind(item: &Item) -> (&'static str, &'static str) {
    match item {
        Item::Command { .. } | Item::Unknown(_) => (icon::QUESTION, t().unknown_button),
        Item::Folder { .. } => (icon::FOLDER_SIMPLE, t().folder),
        Item::Program { .. } => (icon::APP_WINDOW, t().program),
        Item::Separator => (icon::LINE_VERTICAL, t().separator),
        Item::Space => (icon::ARROWS_HORIZONTAL, t().space),
    }
}

fn list(ui: &mut Ui, id: Id, state: &mut State, items: &mut Vec<Item>) {
    let mut change = None;
    let mut rows = Vec::new();
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (index, item) in items.iter_mut().enumerate() {
            let is_chosen = state.chosen == Some(index);
            let area = row(ui, id, state, index, item, &mut change);
            rows.push(area);
            if is_chosen {
                let below = details(ui, id.with(index), item, state.is_new);
                if std::mem::take(&mut state.reveal) {
                    ui.scroll_to_rect(area.union(below), None);
                }
            }
        }
    });
    state.is_new = false;
    if let Some(from) = state.dragged {
        drag(ui, state, from, &rows, &mut change);
    }

    let focus = |ui: &Ui, index: usize| {
        ui.memory_mut(|memory| memory.request_focus(row_id(id, index)));
    };
    match change {
        Some(Change::Choose(chosen)) => {
            state.chosen = chosen;
            state.reveal = true;
            // Things have moved.
            ui.ctx().request_repaint();
        }
        Some(Change::Focus(index)) if index < items.len() => focus(ui, index),
        Some(Change::Move(from, to)) if to < items.len() => {
            let item = items.remove(from);
            items.insert(to, item);
            state.chosen = state.chosen.map(|chosen| follow(chosen, from, to));
            focus(ui, to);
        }
        // Already at the end. The click has taken the keyboard away.
        Some(Change::Move(from, _)) => focus(ui, from),
        Some(Change::Remove(index)) => {
            items.remove(index);
            state.chosen = None;
            if !items.is_empty() {
                focus(ui, index.min(items.len() - 1));
            }
        }
        _ => {}
    }
}

fn row_id(id: Id, index: usize) -> Id {
    id.with(("row", index))
}

/// Where an item is after another one, or itself, was moved.
fn follow(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

/// Draws one item. Returns where it is.
fn row(
    ui: &mut Ui,
    id: Id,
    state: &mut State,
    index: usize,
    item: &Item,
    change: &mut Option<Change>,
) -> Rect {
    let p = palette(ui);
    let is_chosen = state.chosen == Some(index);
    let (_, area) = ui.allocate_space(vec2(ui.available_width(), ROW));
    let id = row_id(id, index);
    let response = ui.interact(area, id, Sense::click_and_drag());
    let (symbol, title, details) = describe(item);
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, is_chosen, &title));

    let radius = CornerRadius::same(theme::RADIUS);
    if is_chosen || state.dragged == Some(index) {
        ui.painter().rect_filled(area, radius, p.accent_fill());
    } else if response.hovered() {
        ui.painter().rect_filled(area, radius, p.hover);
    }
    if response.has_focus() {
        let stroke = Stroke::new(1.0_f32, p.accent);
        ui.painter()
            .rect_stroke(area, radius, stroke, StrokeKind::Inside);
    }
    if is_chosen && state.is_new {
        // Programs have a field that needs it more.
        if !matches!(item, Item::Program { .. }) {
            response.request_focus();
        }
    }

    // Buttons at the end of the chosen item
    let mut right = area.right() - 4.0;
    if is_chosen {
        let buttons = [
            (icon::X, t().remove, Some(Change::Remove(index))),
            (
                icon::ARROW_DOWN,
                t().move_down,
                Some(Change::Move(index, index + 1)),
            ),
            (
                icon::ARROW_UP,
                t().move_up,
                Some(Change::Move(index, index.saturating_sub(1))),
            ),
        ];
        for (symbol, label, wanted) in buttons {
            let place =
                Rect::from_center_size(pos2(right - 13.0, area.center().y), Vec2::splat(26.0));
            let mut ui = ui.new_child(UiBuilder::new().max_rect(place));
            if icon_button(&mut ui, symbol, label, 26.0).clicked() {
                *change = wanted;
            }
            right -= 28.0;
        }
    }

    let part = |left: f32, right: f32| Rect::from_x_y_ranges(left..=right, area.y_range());
    let left = area.left();
    let small = FontId::proportional(14.0);
    let handle = icon::DOTS_SIX_VERTICAL;
    line(
        ui,
        part(left + 4.0, left + 20.0),
        handle,
        small,
        p.faint,
        Align::Center,
    );
    let glyph = FontId::proportional(17.0);
    line(
        ui,
        part(left + 26.0, left + 46.0),
        symbol,
        glyph,
        p.dim,
        Align::Center,
    );
    let color = if is_chosen { p.accent_text } else { p.text };
    let place = part(left + 56.0, right - 4.0);
    let shown = line(ui, place, &title, theme::medium(13.5), color, Align::Min);
    let rest = part(shown.right() + 14.0, right - 4.0);
    if rest.width() > 40.0 {
        line(
            ui,
            rest,
            &details,
            FontId::proportional(12.0),
            p.faint,
            Align::Min,
        );
    }

    let response = response.on_hover_cursor(CursorIcon::Grab);
    if response.drag_started() {
        state.dragged = Some(index);
    }
    if response.clicked() {
        *change = Some(Change::Choose((!is_chosen).then_some(index)));
        response.request_focus();
    }
    if response.has_focus() {
        keys(ui, id, index, change);
    }
    area
}

/// What to show for an item: icon, title and details.
fn describe(item: &Item) -> (&'static str, String, String) {
    let (symbol, name) = kind(item);
    let symbol = item.icon().unwrap_or(symbol);
    let title = item.title();
    let is_known = item.icon().is_some();
    match item {
        Item::Command { .. } if !is_known => (symbol, title, name.to_owned()),
        Item::Command { .. } => (symbol, title, String::new()),
        Item::Folder { path, .. } => (symbol, title, path.clone()),
        Item::Program { line, .. } if title.is_empty() => (symbol, name.to_owned(), line.clone()),
        Item::Program { line, .. } => (symbol, title, line.clone()),
        Item::Separator | Item::Space | Item::Unknown(_) => (symbol, name.to_owned(), title),
    }
}

/// Up and Down go to other items, and move this one together with Alt.
fn keys(ui: &Ui, id: Id, index: usize, change: &mut Option<Change>) {
    let filter = EventFilter {
        vertical_arrows: true,
        ..Default::default()
    };
    ui.memory_mut(|memory| memory.set_focus_lock_filter(id, filter));
    let pressed = |modifiers: Modifiers, key: Key| {
        ui.input(|input| input.modifiers.matches_exact(modifiers) && input.key_pressed(key))
    };
    if pressed(Modifiers::ALT, Key::ArrowUp) && index > 0 {
        *change = Some(Change::Move(index, index - 1));
    } else if pressed(Modifiers::ALT, Key::ArrowDown) {
        *change = Some(Change::Move(index, index + 1));
    } else if pressed(Modifiers::NONE, Key::Delete) {
        *change = Some(Change::Remove(index));
    } else {
        for (key, to) in [
            (Key::ArrowUp, index.checked_sub(1)),
            (Key::ArrowDown, Some(index + 1)),
        ] {
            if pressed(Modifiers::NONE, key) {
                *change = to.map(Change::Focus);
            }
        }
    }
}

/// Shows where the item goes, and puts it there in the end.
fn drag(ui: &mut Ui, state: &mut State, from: usize, rows: &[Rect], change: &mut Option<Change>) {
    let Some(pointer) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    ui.set_cursor_icon(CursorIcon::Grabbing);
    // The gap that is nearest
    let gap = rows
        .iter()
        .take_while(|row| row.center().y < pointer.y)
        .count();
    if ui.input(|input| input.pointer.any_down()) {
        let y = match rows.get(gap) {
            Some(row) => row.top() - 1.0,
            None => rows.last().map_or(0.0, |row| row.bottom() + 1.0),
        };
        let stroke = Stroke::new(2.0_f32, palette(ui).accent);
        let range = rows
            .first()
            .map_or_else(|| ui.max_rect().x_range(), |row| row.x_range());
        ui.painter().hline(range, y, stroke);
        // Items that are out of sight come closer.
        let clip = ui.clip_rect();
        let near = 24.0;
        let direction = if pointer.y < clip.top() + near {
            1.0
        } else if pointer.y > clip.bottom() - near {
            -1.0
        } else {
            return;
        };
        // Points per second, whatever the speed of the screen
        let step = 400.0 * ui.input(|input| input.stable_dt).min(0.1);
        let now = ScrollAnimation::none();
        ui.scroll_with_delta_animation(vec2(0.0, direction * step), now);
        ui.ctx().request_repaint();
        return;
    }
    state.dragged = None;
    let to = if gap > from { gap - 1 } else { gap };
    if to != from {
        *change = Some(Change::Move(from, to));
    }
}

/// What can be changed about an item. Returns the area for it.
fn details(ui: &mut Ui, id: Id, item: &mut Item, is_new: bool) -> Rect {
    if matches!(item, Item::Separator | Item::Space | Item::Unknown(_)) {
        return Rect::NOTHING;
    }
    let usual = usual_icon(item);
    let shown = item.icon();
    let frame = Frame::new().inner_margin(Margin {
        left: 56,
        right: 8,
        top: 2,
        bottom: 10,
    });
    let shown = frame.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        let chosen = match item {
            Item::Command { icon, .. } => icon,
            Item::Folder { path, title, icon } => {
                field(ui, id.with("path"), t().path, path, false, None);
                field(ui, id.with("title"), t().button_title, title, false, None);
                icon
            }
            Item::Program { line, title, icon } => {
                let label = t().command_line;
                field(ui, id.with("line"), label, line, is_new, None);
                if toolbar::words(line).is_none() {
                    complaint(ui, t().quote_missing);
                }
                note(ui, t().program_note);
                field(ui, id.with("title"), t().button_title, title, false, None);
                icon
            }
            Item::Separator | Item::Space | Item::Unknown(_) => return,
        };
        if let (Some(usual), Some(shown)) = (usual, shown) {
            choose_icon(ui, chosen, usual, shown);
        }
    });
    shown.response.rect
}

/// The icon of an item that has no other one.
fn usual_icon(item: &Item) -> Option<&'static str> {
    let mut item = item.clone();
    match &mut item {
        Item::Command { icon, .. } | Item::Folder { icon, .. } | Item::Program { icon, .. } => {
            icon.clear();
        }
        Item::Separator | Item::Space | Item::Unknown(_) => {}
    }
    item.icon()
}

fn choose_icon(ui: &mut Ui, chosen: &mut String, usual: &'static str, shown: &'static str) {
    const PER_ROW: usize = 9;
    ui.horizontal(|ui| {
        let label = (RichText::new(shown).size(18.0), t().choose_icon);
        let button = ui.add(Button::new(label));
        Popup::menu(&button).show(|ui| {
            bars::long_menu(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(2.0);
                if bars::entry(ui, usual, t().usual_icon, "").clicked() {
                    chosen.clear();
                }
                for icons in ICONS.chunks(PER_ROW) {
                    ui.horizontal(|ui| {
                        for (name, symbol) in icons {
                            if icon_button(ui, symbol, name, 32.0).clicked() {
                                *chosen = (*name).to_owned();
                                ui.close();
                            }
                        }
                    });
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chosen_item_stays_chosen_when_others_move() {
        let names = ["a", "b", "c", "d"];
        for from in 0..4 {
            for to in 0..4 {
                let mut moved = names.to_vec();
                let name = moved.remove(from);
                moved.insert(to, name);
                for (index, name) in names.iter().enumerate() {
                    assert_eq!(moved[follow(index, from, to)], *name, "{from} {to}");
                }
            }
        }
    }
}
