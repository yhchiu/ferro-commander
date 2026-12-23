//! The list of files in a pane.
//!
//! What all views have in common is here: scrolling, the cursor, marks and the
//! mouse. A view says how its items are arranged and draws what is in them.

mod details;
mod icons;

pub use details::header;
pub use icons::file_icon;

use super::{line, text_width};
use crate::{
    app::{Act, PaneMenu},
    format,
    grid::Flow,
    i18n::{fill, t},
    settings::Settings,
    tab::{Row, Tab},
    theme::{self, palette},
};
use egui::{
    Align, CornerRadius, EventFilter, FontId, Id, Key, Modifiers, PointerButton, Rect, ScrollArea,
    Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, WidgetType,
};

/// What is being dragged: the chosen items of this pane.
pub struct Dragged {
    pub side: usize,
}

/// The widget that has the keyboard while a pane is active.
pub fn list_id(side: usize) -> Id {
    Id::new(("files", side))
}

pub fn list(
    ui: &mut Ui,
    side: usize,
    tab: &mut Tab,
    is_active: bool,
    settings: &Settings,
    acts: &mut Vec<Act>,
) {
    let p = palette(ui);
    let area = ui.available_rect_before_wrap();
    let id = list_id(side);

    // Lies behind the items and takes what they leave.
    let background = ui.interact(area, id, Sense::click());
    background.widget_info(|| {
        let title = [t().left_pane, t().right_pane][side];
        WidgetInfo::labeled(WidgetType::Other, true, title)
    });
    ui.memory_mut(|memory| {
        let filter = EventFilter {
            tab: true,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
        };
        memory.set_focus_lock_filter(id, filter);
    });
    if background.clicked() || background.secondary_clicked() {
        acts.push(Act::Activate(side));
    }
    background.context_menu(|ui| folder_menu(ui, acts));

    if tab.row_count() == usize::from(!tab.location.path.is_root()) {
        let message = match (tab.is_loaded, tab.filter().is_empty()) {
            (false, _) => t().loading,
            (true, true) => t().empty_folder,
            (true, false) => t().nothing_matches,
        };
        let middle = Rect::from_center_size(area.center(), Vec2::new(area.width(), 20.0));
        line(
            ui,
            middle,
            message,
            FontId::proportional(13.5),
            p.faint,
            Align::Center,
        );
    }

    let grid = details::grid(area, settings);
    tab.grid = grid;
    let count = tab.row_count();
    ScrollArea::new([grid.flow == Flow::Right, grid.flow == Flow::Down])
        .id_salt((side, "rows"))
        .auto_shrink(false)
        .show_viewport(ui, |ui, viewport| {
            match grid.flow {
                Flow::Down => ui.set_height(grid.length(count)),
                Flow::Right => ui.set_width(grid.length(count)),
            }
            let place = |index| grid.place(index, area, viewport.min.to_vec2());
            for index in grid.visible(viewport, count) {
                item(ui, place(index), side, index, tab, is_active, acts);
            }
            if std::mem::take(&mut tab.reveal) {
                ui.scroll_to_rect(place(tab.cursor()), None);
            }
        });
    // Dropping between the items means this folder.
    if let Some(dragged) = background.dnd_release_payload::<Dragged>() {
        acts.push(Act::Dropped(dragged.side, tab.location.clone()));
    }
}

/// One item of the list, whatever the view shows of it.
fn item(
    ui: &mut Ui,
    area: Rect,
    side: usize,
    index: usize,
    tab: &mut Tab,
    is_active: bool,
    acts: &mut Vec<Act>,
) {
    let p = palette(ui);
    let is_cursor = index == tab.cursor();
    let Some(row) = tab.row(index) else { return };
    let (name, is_marked) = match row {
        Row::Parent => (t().parent_row.to_owned(), false),
        Row::Entry(entry) => (format::name(entry), tab.is_marked(&entry.name)),
    };
    let id = Id::new(("row", side, index));
    let response = ui.interact(area, id, Sense::click_and_drag());
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, is_marked, &name));

    // Background
    let shape = area.shrink2(Vec2::new(4.0, 0.5));
    let radius = CornerRadius::same(theme::RADIUS);
    let fill = match (is_marked, is_cursor && is_active) {
        (true, true) => Some(p.accent.gamma_multiply(0.32)),
        (true, false) => Some(p.accent.gamma_multiply(0.16)),
        (false, true) => Some(p.hover),
        (false, false) if response.hovered() => Some(p.hover.gamma_multiply(0.5)),
        _ => None,
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(shape, radius, fill);
    }
    if is_cursor {
        let color = if is_active { p.accent } else { p.border };
        let stroke = Stroke::new(1.0_f32, color);
        ui.painter()
            .rect_stroke(shape, radius, stroke, StrokeKind::Inside);
    }

    details::draw(ui, area, tab, row, is_marked);

    // Folders take what is dropped on them.
    let folder = match row {
        Row::Parent => tab.location.path.parent(),
        Row::Entry(entry) if entry.kind.is_dir_like() => Some(tab.location.path.child(&entry.name)),
        Row::Entry(_) => None,
    };
    let target = ferro_core::Location::new(
        tab.location.fs.clone(),
        folder.clone().unwrap_or_else(|| tab.location.path.clone()),
    );
    if response.dnd_hover_payload::<Dragged>().is_some() && folder.is_some() {
        let stroke = Stroke::new(2.0_f32, p.accent);
        ui.painter()
            .rect_stroke(shape, radius, stroke, StrokeKind::Inside);
    }
    if let Some(dragged) = response.dnd_release_payload::<Dragged>() {
        acts.push(Act::Dropped(dragged.side, target.clone()));
    }

    // Mouse
    let modifiers = ui.input(|input| input.modifiers);
    if response.drag_started_by(PointerButton::Primary) && row != Row::Parent {
        acts.push(Act::Activate(side));
        tab.set_cursor(index);
        response.dnd_set_drag_payload(Dragged { side });
    }
    if response.dragged() && response.dnd_hover_payload::<Dragged>().is_none() {
        drag_hint(ui, tab);
    }
    if response.clicked() {
        click(tab, index, modifiers);
        acts.push(Act::Activate(side));
    }
    if response.double_clicked() {
        acts.push(Act::Activate(side));
        acts.push(Act::Run(crate::keys::Command::Open));
    }
    if response.middle_clicked() && folder.is_some() {
        acts.push(Act::NewTab(side, target));
    }
    if response.secondary_clicked() {
        // Right-clicking something else than the marked items is about that.
        if !is_marked {
            tab.unmark_all();
        }
        tab.set_cursor(index);
        acts.push(Act::Activate(side));
    }
    response.context_menu(|ui| item_menu(ui, acts));
}

fn click(tab: &mut Tab, index: usize, modifiers: Modifiers) {
    if modifiers.command {
        tab.toggle_mark(index);
        tab.set_cursor(index);
    } else if modifiers.shift {
        let (from, to) = (tab.cursor().min(index), tab.cursor().max(index));
        tab.mark_rows(from..to + 1, true);
        tab.set_cursor(index);
    } else {
        tab.set_cursor(index);
    }
}

/// Shows next to the pointer what is being dragged.
fn drag_hint(ui: &Ui, tab: &Tab) {
    let Some(position) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    let text = match tab.marked_count() {
        0 | 1 => match tab.chosen().first() {
            Some(entry) => format::name(entry),
            None => return,
        },
        many => fill(t().items, &[&many]),
    };
    let p = palette(ui);
    let font = theme::medium(13.0);
    let width = text_width(ui, &text, font.clone()) + 20.0;
    let area = Rect::from_min_size(position + Vec2::splat(12.0), Vec2::new(width, 26.0));
    let painter = ui
        .ctx()
        .layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("dragged")));
    painter.rect_filled(area, 6.0, p.accent);
    let center = egui::Align2::CENTER_CENTER;
    painter.text(area.center(), center, text, font, p.on_accent);
}

/// The keys that move the cursor. Returns whether the event was one of them.
pub fn navigate(tab: &mut Tab, key: Key, modifiers: Modifiers) -> bool {
    if modifiers.command || modifiers.alt {
        return false;
    }
    let Some(to) = tab.grid.step(key, tab.cursor(), tab.row_count()) else {
        return false;
    };
    tab.move_cursor(to, modifiers.shift);
    true
}

fn item_menu(ui: &mut Ui, acts: &mut Vec<Act>) {
    super::bars::menu_items(ui, PaneMenu::Item, acts);
}

fn folder_menu(ui: &mut Ui, acts: &mut Vec<Act>) {
    super::bars::menu_items(ui, PaneMenu::Folder, acts);
}
