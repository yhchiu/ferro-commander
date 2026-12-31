//! A file as bytes, of which only a part is in memory.

use super::{
    rows::waiting,
    select::{Places, Selection, Text},
};
use crate::{
    background::Task,
    content::{BLOCK, Blocks, read_part},
    theme::palette,
    ui::{scroll::Scroll, zoom::Look},
};
use egui::{Color32, Context, Pos2, Rect, Response, Sense, Ui, pos2};
use ferro_core::{Location, seek::Wanted};
use ferro_vfs::{Entry, Result, VfsError};
use std::ops::Range;

/// The two sides of the screen. What is copied looks like the one where it was selected.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Form {
    #[default]
    Digits,
    Characters,
}

impl Form {
    /// How many characters a byte has.
    fn length(self) -> u64 {
        match self {
            Self::Digits => 3,
            Self::Characters => 1,
        }
    }

    /// Bytes that begin at `start`, in rows of `width`.
    fn text(self, data: &[u8], start: u64, width: u64) -> String {
        if self == Self::Characters {
            return data.iter().copied().map(printable).collect();
        }
        let mut text = String::with_capacity(data.len() * 3);
        for (place, byte) in (start..).zip(data) {
            if !text.is_empty() {
                text.push(if place % width == 0 { '\n' } else { ' ' });
            }
            let digit = |value: u8| char::from(b"0123456789abcdef"[usize::from(value)]);
            text.extend([digit(byte >> 4), digit(byte & 15)]);
        }
        text
    }
}

fn printable(byte: u8) -> char {
    match byte {
        0x20..0x7f => char::from(byte),
        _ => '·',
    }
}

/// Where bytes are on the screen.
struct Grid {
    area: Rect,
    /// The width of a character.
    advance: f32,
    /// The height of a row.
    height: f32,
    /// How many digits the places have.
    digits: usize,
    /// The first byte.
    start: u64,
    /// Bytes in a row.
    width: u64,
    size: u64,
    /// The side where something is selected.
    form: Form,
}

impl Grid {
    /// The column of a byte of a row, in characters.
    fn column(&self, byte: usize, form: Form) -> usize {
        let start = self.digits + 2;
        let digits = |byte: usize| byte * 3 + byte / 8;
        match form {
            Form::Digits => start + digits(byte),
            Form::Characters => start + digits(self.width as usize - 1) + 5 + byte,
        }
    }

    fn corner(&self, row: usize, column: usize) -> Pos2 {
        let left = self.area.left() + self.advance * column as f32;
        pos2(left, self.area.top() + self.height * row as f32)
    }

    fn left(&self, byte: usize) -> f32 {
        self.corner(0, self.column(byte, self.form)).x
    }

    /// The side on which the pointer is.
    fn form_at(&self, pointer: Pos2) -> Form {
        let middle = self.corner(0, self.column(0, Form::Characters) - 1);
        match pointer.x < middle.x {
            true => Form::Digits,
            false => Form::Characters,
        }
    }

    /// The first byte of the row at the pointer.
    fn row(&self, pointer: Pos2) -> u64 {
        let row = ((pointer.y - self.area.top()) / self.height).max(0.0);
        self.start + row as u64 * self.width
    }

    /// Marks some bytes on both sides. The first row on the screen has the index 0.
    fn mark(&self, ui: &Ui, row: usize, bytes: &Range<u64>, color: Color32) {
        let first = self.start + row as u64 * self.width;
        let at = |place: u64| place.saturating_sub(first).min(self.width) as usize;
        let (from, to) = (at(bytes.start), at(bytes.end));
        if from >= to {
            return;
        }
        for (form, width) in [(Form::Digits, 2), (Form::Characters, 1)] {
            let start = self.corner(row, self.column(from, form));
            let end = self.corner(row + 1, self.column(to - 1, form) + width);
            let place = Rect::from_min_max(start, end).translate(egui::vec2(0.0, -1.0));
            ui.painter_at(self.area).rect_filled(place, 0.0, color);
        }
    }
}

impl Places for Grid {
    fn place(&self, pointer: Pos2) -> u64 {
        let width = if self.form == Form::Digits { 2.0 } else { 1.0 };
        let half = self.advance * width / 2.0;
        let is_before = |byte: &usize| self.left(*byte) + half < pointer.x;
        let before = (0..self.width as usize).take_while(is_before).count();
        (self.row(pointer) + before as u64).min(self.size)
    }

    fn word(&self, pointer: Pos2) -> Range<u64> {
        let is_begun = |byte: &usize| self.left(*byte) <= pointer.x;
        let byte = (0..self.width as usize).rev().find(is_begun).unwrap_or(0);
        let place = self.row(pointer) + byte as u64;
        place.min(self.size)..(place + 1).min(self.size)
    }
}

pub struct Bytes {
    /// In a row.
    width: u64,
    place: Location,
    /// How large the file is, as far as is known.
    pub size: u64,
    blocks: Blocks,
    rows: Scroll,
    found: Option<Range<u64>>,
    seeking: Option<Task<Option<Range<u64>>>>,
    selection: Selection,
    form: Form,
}

impl Bytes {
    pub fn new(place: Location, entry: &Entry) -> Self {
        Self {
            width: 16,
            blocks: Blocks::new(place.clone(), entry),
            place,
            size: entry.size,
            rows: Scroll::default(),
            found: None,
            seeking: None,
            selection: Selection::default(),
            form: Form::default(),
        }
    }

    pub fn error(&self) -> Option<&VfsError> {
        self.blocks.error.as_ref()
    }

    pub fn is_loading(&self) -> bool {
        self.blocks.is_loading()
    }

    /// What was read by somebody else.
    pub fn know(&mut self, start: &[u8], size: u64) {
        self.blocks.insert_start(start);
        self.size = size;
    }

    /// How far the way to what the user wants to see is done, if it is a long one.
    pub fn percent(&self) -> Option<u8> {
        self.blocks.percent()
    }

    pub fn poll(&mut self) {
        self.blocks.poll();
    }

    pub fn scroll(&mut self, rows: i64) {
        self.rows.top = self.rows.top.saturating_add_signed(rows);
    }

    /// Looks for bytes in the whole file, which can take a while.
    pub fn seek(&mut self, wanted: Wanted, backwards: bool, context: &Context) {
        let from = match &self.found {
            Some(found) if backwards => found.start,
            Some(found) => found.end,
            None => self.rows.top * self.width,
        };
        let (place, size) = (self.place.clone(), self.size);
        self.seeking = Some(Task::start_with(context, move |wish| {
            wanted.seek(&place, size, from, backwards, &|| wish.is_gone())
        }));
    }

    pub fn is_seeking(&self) -> bool {
        self.seeking.is_some()
    }

    pub fn stop_seeking(&mut self) {
        self.seeking = None;
    }

    /// Whether something was found, once, as soon as this is known.
    pub fn take_answer(&mut self) -> Option<Result<bool>> {
        let result = self.seeking.as_ref()?.poll()?;
        self.seeking = None;
        Some(result.map(|found| {
            let is_found = found.is_some();
            self.found = found;
            self.reveal();
            is_found
        }))
    }

    fn reveal(&mut self) {
        if let Some(found) = &self.found {
            // Some rows above it help to understand it.
            self.rows.top = (found.start / self.width).saturating_sub(4);
        }
    }

    /// Goes to a position, which is written with 16 digits. Returns whether it is one.
    pub fn go_to(&mut self, position: &str) -> bool {
        let digits = position.strip_prefix("0x").unwrap_or(position);
        let Ok(position) = u64::from_str_radix(digits, 16) else {
            return false;
        };
        let position = position.min(self.size.saturating_sub(1));
        self.found = Some(position..position + 1);
        self.reveal();
        true
    }

    /// How much there would be to copy of what is selected, and of everything.
    pub fn amounts(&self) -> (u64, u64) {
        let selected = self.selection.range();
        let amount = |bytes: u64| bytes.saturating_mul(self.form.length());
        (amount(selected.end - selected.start), amount(self.size))
    }

    pub fn select_all(&mut self) {
        self.selection.set(0..self.size);
    }

    /// What is selected as text.
    pub fn text(&mut self, context: &Context) -> Text {
        let (part, form, width) = (self.selection.range(), self.form, self.width);
        let (start, length) = (part.start, part.end - part.start);
        if length <= BLOCK
            && let Ok(data) = self.blocks.find(start, length as usize)
            && data.len() as u64 == length
        {
            return Text::Here(form.text(&data, start, width));
        }
        let place = self.place.clone();
        Text::Loading(Task::start_with(context, move |wish| {
            let data = read_part(&place, part, &|| wish.is_gone())?;
            Ok(form.text(&data, start, width))
        }))
    }

    /// `None` if there is nothing on the screen yet.
    pub fn show(&mut self, ui: &mut Ui) -> Option<Response> {
        let look = Look::of(ui);
        let digits = format!("{:x}", self.size).len().max(8);
        // Three characters for each byte, then one for each, and the space between them.
        let needed = |width: u64| digits + 6 + 4 * width as usize;
        let room = ui.available_width() - 16.0;
        look.fit_bytes(room, needed, &mut self.width, &mut self.rows);
        let width = self.width;
        let count = self.size.div_ceil(width);
        let visible = (ui.available_height() / look.row).ceil() as u64;
        let last = (count + 1).saturating_sub(visible);
        let area = self.rows.show(ui, last, look.row);
        let start = self.rows.top * self.width;
        let left = self.size.saturating_sub(start).min(visible * width);
        let Some(data) = self.blocks.get(start, left as usize, ui.ctx()) else {
            waiting(ui, area, self.percent());
            return None;
        };
        let mut grid = Grid {
            area,
            advance: look.advance,
            height: look.row,
            digits,
            start,
            width,
            size: self.size,
            form: self.form,
        };
        let response = ui.interact(area, ui.id().with("bytes"), Sense::CLICK | Sense::DRAG);
        if Selection::is_new(ui, &response)
            && let Some(pointer) = response.interact_pointer_pos()
        {
            self.form = grid.form_at(pointer);
            grid.form = self.form;
        }
        let (_, rows) = self.selection.follow(ui, &response, &grid);
        if let Some(place) = self.selection.line() {
            let start = place.min(self.size.saturating_sub(1)) / width * width;
            self.selection.set(start..(start + width).min(self.size));
        }
        let p = palette(ui);
        let painter = ui.painter_at(area);
        let selected = self.selection.range();
        for (index, row) in data.chunks(width as usize).enumerate() {
            let selection = ui.visuals().selection.bg_fill;
            grid.mark(ui, index, &selected, selection);
            if let Some(found) = &self.found {
                grid.mark(ui, index, found, p.accent.gamma_multiply(0.45));
            }
            let write = |column: usize, text: String, color: Color32| {
                let place = grid.corner(index, column);
                let font = look.font.clone();
                painter.text(place, egui::Align2::LEFT_TOP, text, font, color);
            };
            let start = start + index as u64 * width;
            write(0, format!("{start:0digits$x}"), p.faint);
            for (half, bytes) in row.chunks(8).enumerate() {
                let column = grid.column(half * 8, Form::Digits);
                write(column, Form::Digits.text(bytes, 1, 16), p.text);
            }
            let text = Form::Characters.text(row, start, width);
            write(grid.column(0, Form::Characters), text, p.accent_text);
        }
        if rows != 0 {
            self.rows.by(rows);
        }
        Some(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_bytes_look_like_those_on_the_screen() {
        let data: Vec<u8> = (0x3c..0x50).collect();
        let digits = "3c 3d 3e 3f\n40 41 42 43 44 45 46 47 48 49 4a 4b 4c 4d 4e 4f";
        assert_eq!(Form::Digits.text(&data, 0x3c, 16), digits);
        assert_eq!(
            Form::Characters.text(&data, 0x3c, 16),
            "<=>?@ABCDEFGHIJKLMNO"
        );
        assert_eq!(Form::Characters.text(b"a\n\xffb", 0, 16), "a··b");
        assert_eq!(Form::Digits.text(&[], 0, 16), "");
        let narrow = "3c 3d 3e 3f\n40 41 42 43\n44 45";
        assert_eq!(Form::Digits.text(&data[..10], 0x3c, 4), narrow);
        // The limit counts the space after each one.
        assert_eq!(Form::Digits.length() * 20, digits.len() as u64 + 1);
    }

    #[test]
    fn the_pointer_is_at_a_byte_on_both_sides() {
        let grid = |form| Grid {
            area: Rect::from_min_size(pos2(10.0, 20.0), egui::vec2(900.0, 500.0)),
            advance: 8.0,
            height: 18.0,
            digits: 8,
            start: 32,
            width: 16,
            size: 60,
            form,
        };
        let at = |column: f32, row: f32| pos2(10.0 + 8.0 * column, 20.0 + 18.0 * row);
        let digits = grid(Form::Digits);
        assert_eq!(digits.place(at(0.0, 0.5)), 32, "before the first one");
        assert_eq!(digits.place(at(10.5, 0.5)), 32);
        assert_eq!(digits.place(at(11.5, 0.5)), 33);
        assert_eq!(
            digits.place(at(35.5, 0.5)),
            40,
            "after the gap in the middle"
        );
        assert_eq!(digits.place(at(90.0, 0.5)), 48, "after the last one");
        assert_eq!(digits.place(at(90.0, 1.5)), 60, "the file ends in this row");
        assert_eq!(digits.word(at(11.9, 1.5)), 48..49);
        assert_eq!(digits.word(at(90.0, 9.5)), 60..60);
        let characters = grid(Form::Characters);
        assert_eq!(characters.place(at(61.4, 0.5)), 32);
        assert_eq!(characters.place(at(62.6, 0.5)), 34);
        assert_eq!(characters.word(at(62.6, 0.5)), 33..34);
        assert_eq!(digits.form_at(at(59.0, 0.5)), Form::Digits);
        assert_eq!(digits.form_at(at(61.0, 0.5)), Form::Characters);

        // Half as many bytes in a row.
        let narrow = Grid {
            width: 8,
            ..grid(Form::Characters)
        };
        assert_eq!(narrow.column(0, Form::Characters), 10 + 8 * 3 + 2);
        assert_eq!(narrow.word(at(36.6, 1.5)), 40..41);
        assert_eq!(narrow.word(at(90.0, 1.5)), 47..48);
    }
}
