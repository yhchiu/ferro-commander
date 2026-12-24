//! Two files of any kind, byte by byte.

use super::{File, HEIGHT, Mark, write};
use crate::{
    content::Blocks,
    format,
    i18n::{fill, t},
    theme::{Palette, palette},
    ui::{complaint, scroll::Scroll, text_width},
};
use egui::{
    Color32, Context, FontId, Rect, Sense, Ui, UiBuilder, WidgetInfo, WidgetType, pos2, vec2,
};
use ferro_core::{
    diff::{Runs, Search},
    sync::{Pair, Side},
};
use std::time::Duration;

/// Rows above a difference that help to understand it.
const ABOVE: u64 = 2;

pub struct ByteView {
    search: Option<Search>,
    runs: Runs,
    blocks: Pair<Blocks>,
    pub rows: Scroll,
    /// Bytes in a row.
    width: u64,
    /// Rows that fit on the screen.
    room: u64,
    /// The difference that the user is at.
    current: Option<usize>,
}

impl ByteView {
    pub fn new(files: &Pair<File>, context: &Context) -> Self {
        let places = Pair::of(|side| files[side].place.clone());
        let sizes = Pair::of(|side| files[side].entry.size);
        let repaint = context.clone();
        let notify = move || repaint.request_repaint();
        Self {
            blocks: Pair::of(|side| Blocks::new(places[side].clone())),
            search: Some(Search::start(places, sizes, notify)),
            runs: Runs::default(),
            rows: Scroll::default(),
            width: 16,
            room: 0,
            current: None,
        }
    }

    pub fn is_idle(&self) -> bool {
        self.search.is_none() && !self.blocks.left.is_loading() && !self.blocks.right.is_loading()
    }

    pub fn poll(&mut self, context: &Context) {
        self.blocks.left.poll();
        self.blocks.right.poll();
        let Some(search) = &self.search else { return };
        self.runs = search.runs();
        if self.runs.over {
            self.search = None;
        } else {
            context.request_repaint_after(Duration::from_millis(150));
        }
        if self.current.is_none() && !self.runs.runs.is_empty() {
            self.current = Some(0);
            self.reveal();
        }
    }

    pub fn position(&self) -> (Option<usize>, usize) {
        (self.current, self.runs.runs.len())
    }

    pub fn go(&mut self, step: isize) {
        let next = self.current.and_then(|at| at.checked_add_signed(step));
        if let Some(next) = next.filter(|&at| at < self.runs.runs.len()) {
            self.current = Some(next);
            self.reveal();
        }
    }

    fn reveal(&mut self) {
        let Some(run) = self.current.map(|at| &self.runs.runs[at]) else {
            return;
        };
        let (first, last) = (run.start / self.width, (run.end - 1) / self.width);
        if first < self.rows.top || last >= self.rows.top + self.room {
            self.rows.top = first.saturating_sub(ABOVE);
        }
    }

    pub fn summary(&self, p: &Palette) -> (String, Color32) {
        let runs = &self.runs;
        let count = runs.runs.len();
        if !runs.over {
            let sizes = [runs.compared, runs.total].map(format::size);
            let done = fill(t().of, &[&sizes[0], &sizes[1]]);
            return (format!("{} {done}", t().comparing), p.dim);
        }
        match count {
            0 => (t().same_files.to_owned(), p.success),
            _ if runs.is_cut => (fill(t().many_differences, &[&count]), p.warning),
            1 => (t().one_difference.to_owned(), p.dim),
            _ => (fill(t().differences_count, &[&count]), p.dim),
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let mut errors = Side::BOTH.into_iter();
        let error = errors.find_map(|side| self.blocks[side].error.as_ref());
        let error = error.or(self.runs.error.as_ref().map(|(_, error)| error));
        if let Some(error) = error {
            return complaint(ui, &format::error(error));
        }
        let font = FontId::monospace(13.0);
        let advance = text_width(ui, "0", font);
        let total = self.runs.total;
        let digits = format!("{total:x}").len().max(8);
        // Two characters and a space for each byte, and then one for each.
        let needed = |width: u64| (digits + 2 + 2 * (4 * width as usize + 1) + 3) as f32 * advance;
        let width = match needed(16) + 16.0 <= ui.available_width() {
            true => 16,
            false => 8,
        };
        if width != self.width {
            self.rows.top = self.rows.top * self.width / width;
            self.width = width;
        }
        let count = total.div_ceil(width);
        self.room = (ui.available_height() / HEIGHT).floor().max(1.0) as u64;
        let area = self.rows.show(ui, count.saturating_sub(self.room), HEIGHT);
        let runs = self.runs.runs.iter();
        let places = runs.map(|run| run.start / width..run.end.div_ceil(width));
        if count > self.room {
            Scroll::mark(ui, area, places, count);
        }

        let offset = self.rows.top * width;
        let wanted = total.saturating_sub(offset).min((self.room + 1) * width);
        let context = ui.ctx().clone();
        let data = Pair::of(|side| {
            let data = self.blocks[side].get(offset, wanted as usize, &context);
            data.unwrap_or_default()
        });
        let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
        ui.set_clip_rect(area);
        for row in 0..wanted.div_ceil(width) {
            let top = area.top() + HEIGHT * row as f32;
            let start = offset + row * width;
            let place = |column: usize, characters: usize| {
                let left = area.left() + column as f32 * advance;
                let size = vec2(characters as f32 * advance + 1.0, HEIGHT);
                Rect::from_min_size(pos2(left, top), size)
            };
            let faint = palette(&ui).faint;
            let font = FontId::monospace(13.0);
            let position = format!("{start:0digits$x}");
            let place_of_position = place(0, digits);
            let at = place_of_position.left_center();
            let anchor = egui::Align2::LEFT_CENTER;
            ui.painter_at(area).text(at, anchor, position, font, faint);
            let bytes = Pair::of(|side| {
                let from = (row * width) as usize;
                let to = data[side].len().min(from + width as usize);
                data[side].get(from..to).unwrap_or_default()
            });
            let half = 4 * width as usize + 1;
            let columns = Pair::new(digits + 2, digits + 2 + half + 3);
            for side in Side::BOTH {
                let area = place(columns[side], half);
                self.half(&mut ui, area, start, side, bytes, advance);
            }
        }
    }

    /// The bytes of one row on one side.
    fn half(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        start: u64,
        side: Side,
        bytes: Pair<&[u8]>,
        advance: f32,
    ) {
        let p = palette(ui);
        let color = match side {
            Side::Left => p.danger,
            Side::Right => p.success,
        };
        let color = color.gamma_multiply(0.38);
        let (own, other) = (bytes[side], bytes[side.other()]);
        let mut text = String::new();
        let mut marks = Vec::new();
        for (index, byte) in own.iter().enumerate() {
            if other.get(index) != Some(byte) {
                let range = text.len()..text.len() + 2;
                marks.push(Mark { range, color });
            }
            text += &format!("{byte:02x} ");
        }
        text += &" ".repeat(3 * (self.width as usize - own.len()) + 1);
        for (index, &byte) in own.iter().enumerate() {
            let before = text.len();
            let is_printable = (0x20..0x7f).contains(&byte);
            text.push(if is_printable { byte as char } else { '·' });
            if other.get(index) != Some(&byte) {
                let range = before..text.len();
                marks.push(Mark { range, color });
            }
        }
        let id = ui.id().with(("bytes", start, side));
        let response = ui.interact(area, id, Sense::click());
        let label = text.trim_end().to_owned();
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, &label));
        let row = start..start + self.width;
        let runs = &self.runs.runs;
        let is_here = |at: usize| runs[at].start < row.end && row.start < runs[at].end;
        if self.current.is_some_and(is_here) {
            let bar = area.translate(vec2(-7.0, 0.0));
            let bar = bar.with_max_x(bar.left() + 3.0);
            ui.painter().rect_filled(bar, 0.0, p.accent);
        }
        write(ui, area, &text, &marks, &[], 0, advance);
        if response.clicked() {
            let next = runs.partition_point(|run| run.end <= row.start);
            if next < runs.len() && is_here(next) {
                self.current = Some(next);
            }
        }
    }
}
