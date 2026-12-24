//! A list of many rows that fills the rest of a page and is moved through with the
//! keyboard.

use super::line;
use crate::theme::{self, palette};
use egui::{
    Align, CornerRadius, EventFilter, FontId, Id, Key, Modifiers, Rect, Response, ScrollArea,
    Sense, Stroke, StrokeKind, Ui, WidgetInfo, WidgetType, pos2, vec2,
};
use std::ops::RangeInclusive;

pub const HEIGHT: f32 = 27.0;

pub struct List {
    id: Id,
    /// The row that the keys work on.
    pub cursor: usize,
    /// The other end of what is chosen with Shift.
    pub anchor: usize,
    /// Whether to scroll to the cursor.
    pub reveal: bool,
    /// Rows that fit on the screen.
    room: usize,
}

impl List {
    pub fn new(name: &str) -> Self {
        Self {
            id: Id::new(name),
            cursor: 0,
            anchor: 0,
            reveal: false,
            room: 1,
        }
    }

    pub fn restart(&mut self) {
        (self.cursor, self.anchor, self.reveal) = (0, 0, true);
    }

    pub fn take_keyboard(&self, ui: &Ui) {
        ui.memory_mut(|memory| memory.request_focus(self.id));
    }

    /// Whether keys such as arrows are for the list, and not for a field.
    pub fn has_keyboard(&self, ui: &Ui) -> bool {
        let focused = ui.memory(|memory| memory.focused());
        focused.is_none_or(|id| id == self.id)
    }

    pub fn chosen(&self) -> RangeInclusive<usize> {
        let (a, b) = (self.cursor, self.anchor);
        a.min(b)..=a.max(b)
    }

    pub fn go_to(&mut self, row: usize) {
        (self.cursor, self.anchor, self.reveal) = (row, row, true);
    }

    /// Moves the cursor with the usual keys. With Shift, the anchor stays.
    pub fn keys(&mut self, ui: &mut Ui, count: usize) {
        let steps = [
            (Key::ArrowUp, -1),
            (Key::ArrowDown, 1),
            (Key::PageUp, -(self.room as isize)),
            (Key::PageDown, self.room as isize),
            (Key::Home, isize::MIN),
            (Key::End, isize::MAX),
        ];
        for (key, step) in steps {
            for modifiers in [Modifiers::SHIFT, Modifiers::NONE] {
                if ui.input_mut(|input| input.consume_key(modifiers, key)) {
                    let last = count.saturating_sub(1);
                    self.cursor = self.cursor.saturating_add_signed(step).min(last);
                    if modifiers == Modifiers::NONE {
                        self.anchor = self.cursor;
                    }
                    self.reveal = true;
                }
            }
        }
    }

    /// Draws the rows that can be seen. `label` is the name of the list, and `empty` is
    /// what there is to say if it has no rows.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        label: &str,
        empty: Option<&str>,
        count: usize,
        mut row: impl FnMut(&mut Self, &mut Ui, Rect, usize),
    ) {
        let area = ui.available_rect_before_wrap();
        let list = ui.interact(area, self.id, Sense::click());
        let empty = empty.filter(|_| count == 0);
        let label = empty.unwrap_or(label);
        list.widget_info(|| WidgetInfo::labeled(WidgetType::Other, true, label));
        ui.memory_mut(|memory| {
            let filter = EventFilter {
                vertical_arrows: true,
                horizontal_arrows: true,
                ..Default::default()
            };
            memory.set_focus_lock_filter(self.id, filter);
        });
        if count == 0 {
            let place = Rect::from_center_size(area.center(), vec2(area.width(), 20.0));
            let (font, color) = (FontId::proportional(13.5), palette(ui).faint);
            let text = empty.unwrap_or_default();
            line(ui, place, text, font, color, Align::Center);
            return;
        }
        self.room = ((area.height() / HEIGHT) as usize).max(2) - 1;
        let scroll = ScrollArea::vertical().auto_shrink(false);
        scroll.show_viewport(ui, |ui, viewport| {
            ui.set_height(HEIGHT * count as f32);
            let start = ui.max_rect().min;
            let width = ui.max_rect().width();
            let row_area = |index: usize| {
                let min = pos2(start.x, start.y + HEIGHT * index as f32);
                Rect::from_min_size(min, vec2(width, HEIGHT))
            };
            let first = (viewport.top() / HEIGHT).max(0.0) as usize;
            let last = ((viewport.bottom() / HEIGHT).ceil() as usize).min(count);
            for index in first..last {
                row(self, ui, row_area(index), index);
            }
            if std::mem::take(&mut self.reveal) {
                ui.scroll_to_rect(row_area(self.cursor), None);
            }
        });
    }

    /// Draws what is behind a row.
    pub fn draw_row(&self, ui: &Ui, area: Rect, index: usize, response: &Response) {
        let p = palette(ui);
        let shape = area.shrink2(vec2(0.0, 0.5));
        let radius = CornerRadius::same(theme::RADIUS);
        let is_chosen = self.chosen().contains(&index);
        if is_chosen || response.hovered() {
            let fill = p.hover.gamma_multiply(if is_chosen { 1.0 } else { 0.5 });
            ui.painter().rect_filled(shape, radius, fill);
        }
        if index == self.cursor {
            let has_keyboard = ui.memory(|memory| memory.has_focus(self.id));
            let color = if has_keyboard { p.accent } else { p.border };
            let stroke = Stroke::new(1.0_f32, color);
            ui.painter()
                .rect_stroke(shape, radius, stroke, StrokeKind::Inside);
        }
    }

    /// Moves the cursor to a row that was clicked. What is chosen stays if `keeps` says so
    /// and the row is a part of it.
    pub fn click(&mut self, ui: &Ui, index: usize, keeps: bool) {
        if !(keeps && self.chosen().contains(&index)) {
            self.cursor = index;
            if !ui.input(|input| input.modifiers.shift) {
                self.anchor = index;
            }
        }
        self.take_keyboard(ui);
    }
}
