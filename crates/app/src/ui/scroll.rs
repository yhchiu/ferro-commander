//! Scrolling through more rows than the ordinary scroll area can deal with.

use crate::theme::{self, palette};
use egui::{Rect, Sense, Ui, vec2};
use std::ops::Range;

/// Space for the bar and for the marks next to it.
const BAR: f32 = theme::BAR_HELD + 4.0;

/// Where a list of rows is scrolled to.
#[derive(Default)]
pub struct Scroll {
    /// The row at the top.
    pub top: u64,
    /// Scrolling less than a row.
    rest: f32,
}

impl Scroll {
    pub fn by(&mut self, rows: i64) {
        self.top = self.top.saturating_add_signed(rows);
        self.rest = 0.0;
    }

    /// Takes the space for rows, reacts to the mouse, and draws the bar on the right.
    /// `last` is the largest value for the top. Returns the place for the rows.
    pub fn show(&mut self, ui: &mut Ui, last: u64, height: f32) -> Rect {
        let area = ui.available_rect_before_wrap();
        let visible = (area.height() / height).floor().max(1.0);
        let rows = turned(ui, area, &mut self.rest, height);
        self.top = self.top.saturating_add_signed(rows);
        let (content, bar) = area.split_left_right_at_x(area.right() - BAR);
        self.top = self.top.min(last);
        drag(ui, bar, true, &mut self.top, visible, last);
        content.with_max_x(content.right() - 4.0)
    }

    /// Draws where something is among all rows, next to the bar of an area.
    pub fn mark(ui: &Ui, rows: Rect, places: impl Iterator<Item = Range<u64>>, count: u64) {
        let bar = rows
            .with_min_x(rows.right() + 4.0)
            .with_max_x(rows.right() + 8.0);
        let color = palette(ui).accent.gamma_multiply(0.8);
        let part = |row: u64| bar.top() + bar.height() * (row as f64 / count.max(1) as f64) as f32;
        let mut drawn = f32::MIN;
        for place in places {
            let (start, end) = (part(place.start).max(drawn), part(place.end));
            let end = end.max(start + 2.0);
            // Many places can be on the same spot.
            if end > drawn && start + 2.0 <= bar.bottom() + 1.0 {
                let mark = Rect::from_x_y_ranges(bar.x_range(), start..=end);
                ui.painter().rect_filled(mark, 1.0, color);
                drawn = end;
            }
        }
    }
}

/// How many rows the wheel was turned. `rest` is for less than a row.
fn turned(ui: &Ui, area: Rect, rest: &mut f32, height: f32) -> i64 {
    if ui.rect_contains_pointer(area) {
        *rest -= ui.input(|input| input.smooth_scroll_delta().y) / height;
    }
    let rows = rest.trunc();
    *rest -= rows;
    rows as i64
}

/// The same as [`Scroll::show`] for rows that nobody has counted. The bar changes `at`,
/// which is a place in something else than rows, `visible` of which is on the screen. Also
/// returns how many rows the wheel was turned.
pub fn places(
    ui: &mut Ui,
    rest: &mut f32,
    at: &mut u64,
    visible: f32,
    last: u64,
    height: f32,
) -> (Rect, i64) {
    let area = ui.available_rect_before_wrap();
    let rows = turned(ui, area, rest, height);
    let (content, bar) = area.split_left_right_at_x(area.right() - BAR);
    drag(ui, bar, true, at, visible, last);
    (content.with_max_x(content.right() - 4.0), rows)
}

/// Scrolls sideways with the mouse, and draws a bar at the bottom of `area` if there is
/// more than fits. `at` and `width` are in characters. Returns the rest of the area.
pub fn sideways(ui: &mut Ui, area: Rect, at: &mut u64, visible: f32, width: u64) -> Rect {
    let last = width.saturating_sub(visible as u64);
    if last == 0 {
        *at = 0;
        return area;
    }
    if ui.rect_contains_pointer(area) {
        let moved = ui.input(|input| input.smooth_scroll_delta().x) / 8.0;
        *at = at.saturating_add_signed(-moved.round() as i64);
    }
    let (rest, bar) = area.split_top_bottom_at_y(area.bottom() - BAR);
    *at = (*at).min(last);
    drag(ui, bar, false, at, visible, last);
    rest
}

/// A bar with a handle that can be moved.
fn drag(ui: &mut Ui, bar: Rect, is_vertical: bool, at: &mut u64, visible: f32, last: u64) {
    if last == 0 {
        return;
    }
    let id = ui.id().with(("bar", is_vertical));
    let response = ui.interact(bar, id, Sense::click_and_drag());
    let (start, size) = match is_vertical {
        true => (bar.top(), bar.height()),
        false => (bar.left(), bar.width()),
    };
    let length = (size * visible / (visible + last as f32)).max(theme::BAR_SHORTEST);
    let room = size - length;
    if let Some(pointer) = response.interact_pointer_pos() {
        let pointer = if is_vertical { pointer.y } else { pointer.x };
        let part = f64::from((pointer - start - length / 2.0) / room);
        *at = (part.clamp(0.0, 1.0) * last as f64).round() as u64;
    }
    let along = room * (*at as f64 / last as f64) as f32;
    let is_held = response.hovered() || response.dragged();
    let animated = ui.ctx().animate_bool_responsive(id, is_held);
    let width = egui::lerp(theme::BAR..=theme::BAR_HELD, animated);
    let handle = match is_vertical {
        true => Rect::from_min_size(bar.right_top() + vec2(-width, along), vec2(width, length)),
        false => Rect::from_min_size(bar.left_bottom() + vec2(along, -width), vec2(length, width)),
    };
    let color = theme::bar_color(palette(ui), is_held);
    ui.painter().rect_filled(handle, width / 2.0, color);
}
