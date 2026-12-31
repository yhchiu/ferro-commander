//! Two texts line by line.

use super::{Comparing, Mark, write};
use crate::{
    content::{self, Document, LineEnd},
    i18n::{fill, t},
    syntax::Colors,
    theme::{Palette, palette},
    ui::{
        icon_button_at, line,
        scroll::{Scroll, sideways},
        zoom::Look,
    },
};
use egui::{
    Align, Color32, Context, Rect, Sense, Ui, UiBuilder, WidgetInfo, WidgetType, pos2, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::{
    diff::{Line, Options, Texts, words},
    sync::{Pair, Side},
};
use ferro_vfs::Result;
use std::{collections::HashMap, ops::Range};

/// Space between the columns.
const MIDDLE: f32 = 46.0;
/// Rows above a difference that help to understand it.
const ABOVE: u64 = 4;

pub struct TextView {
    /// The texts of these are empty, as `texts` has them.
    documents: Pair<Document>,
    /// Whether a file can take lines from the other one.
    can_change: Pair<bool>,
    texts: Texts,
    colors: Pair<Colors>,
    /// Whether the files are the same, byte by byte.
    is_same: bool,
    /// Finds the differences, or those with other options.
    pub comparing: Option<Comparing>,
    context: Context,
    /// The row that was at the top before that, until it is there again.
    stay: Option<u64>,
    pub rows: Scroll,
    /// The first character of the lines that can be seen.
    pub column: u64,
    /// Characters in the longest line.
    width: u64,
    /// Rows that fit on the screen.
    room: u64,
    /// The difference that the user is at.
    current: Option<usize>,
    is_new: bool,
    /// Different parts of the lines in a row, for those that were seen.
    words: HashMap<usize, Pair<Vec<Range<usize>>>>,
}

impl TextView {
    /// What cannot be written back exactly cannot be changed.
    pub fn new(
        documents: Pair<(Document, bool)>,
        texts: Texts,
        colors: Pair<Colors>,
        is_same: bool,
        context: &Context,
    ) -> Self {
        let lines = Side::BOTH.into_iter().flat_map(|side| texts.lines(side));
        let width = lines.map(|line| content::width(line)).max();
        Self {
            can_change: Pair::new(documents.left.1, documents.right.1),
            documents: Pair::new(documents.left.0, documents.right.0),
            colors,
            is_same,
            comparing: None,
            context: context.clone(),
            stay: None,
            rows: Scroll::default(),
            column: 0,
            width: width.unwrap_or(0),
            room: 0,
            current: (!texts.hunks().is_empty()).then_some(0),
            is_new: true,
            texts,
            words: HashMap::new(),
        }
    }

    /// Takes over the position of the view from before the files were read again.
    pub fn stay_at(&mut self, old: &Self) {
        self.rows.top = old.rows.top;
        if self.comparing.is_some() {
            self.wait_for_place();
        }
        self.column = old.column;
        self.is_new = false;
        let last = self.texts.hunks().len().checked_sub(1);
        self.current = old.current.min(last).or(last.map(|_| 0));
    }

    pub fn is_coloring(&self) -> bool {
        self.colors.left.is_busy() || self.colors.right.is_busy()
    }

    pub fn is_idle(&self) -> bool {
        self.comparing.is_none()
    }

    pub fn document(&self, side: Side) -> &Document {
        &self.documents[side]
    }

    pub fn position(&self) -> (Option<usize>, usize) {
        (self.current, self.texts.hunks().len())
    }

    pub fn set_options(&mut self, options: Options) {
        self.comparing = Some(Comparing::start(&self.context, &self.texts, options));
    }

    /// Whether the view shows only what was found so far.
    pub fn is_unfinished(&self) -> bool {
        self.comparing.as_ref().is_some_and(Comparing::is_shown)
    }

    /// Finishes the comparison as fast as possible.
    pub fn hurry(&self) {
        if let Some(comparing) = &self.comparing {
            comparing.hurry();
        }
    }

    /// The view is not to change lines on this side.
    pub fn forbid(&mut self, side: Side) {
        self.can_change[side] = false;
    }

    /// Whether the other side can take a difference from this one.
    pub fn can_copy(&self, to: Side) -> bool {
        self.can_change[to] && self.is_idle() && !self.texts.hunks().is_empty()
    }

    /// Makes the current difference on this side the same as on the other one, or all.
    pub fn copy(&mut self, to: Side, all: bool) {
        if !self.can_copy(to) {
            return;
        }
        // Lines keep a part of their ends if these are not the same everywhere.
        let is_mixed = self.texts.lines(to).iter().any(|line| line.ends_with('\r'));
        let adapt = |line: &Line| match line.strip_suffix('\r') {
            Some(line) if !is_mixed => Line::from(line),
            _ => line.clone(),
        };
        if all {
            self.texts.copy_all(to, adapt);
        } else if let Some(hunk) = self.current {
            self.texts.copy(hunk, to, adapt);
        }
        self.after_change(self.current);
    }

    pub fn can_undo(&self) -> bool {
        self.is_idle() && self.texts.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.is_idle() && self.texts.can_redo()
    }

    pub fn undo(&mut self) {
        if self.can_undo() {
            let hunk = self.texts.undo();
            self.after_change(hunk.or(self.current));
        }
    }

    pub fn redo(&mut self) {
        if self.can_redo() {
            self.texts.redo();
            self.after_change(self.current);
        }
    }

    fn after_change(&mut self, current: Option<usize>) {
        self.words.clear();
        if !self.texts.is_complete() {
            self.set_options(self.texts.options());
        }
        for side in Side::BOTH {
            self.colors[side].set_text(&self.texts.lines(side).join("\n"));
        }
        let last = self.texts.hunks().len().checked_sub(1);
        self.current = last.map(|last| current.unwrap_or(0).min(last));
        self.is_same = last.is_none()
            && self.is_idle()
            && self.documents.left.is_written_like(&self.documents.right)
            && self.texts.lines(Side::Left) == self.texts.lines(Side::Right);
        self.reveal();
    }

    pub fn is_changed(&self, side: Side) -> bool {
        self.texts.is_changed(side)
    }

    /// The contents of a file, and which state of it that is.
    pub fn contents(&self, side: Side) -> (Result<Vec<u8>>, u64) {
        let text = self.texts.lines(side).join("\n");
        let data = self.documents[side].write_text(&text);
        (data, self.texts.state(side))
    }

    pub fn set_saved(&mut self, side: Side, state: u64) {
        self.texts.set_saved(side, state);
    }

    pub fn poll(&mut self) {
        let Some(comparing) = &mut self.comparing else {
            return;
        };
        let was_shown = comparing.is_shown();
        let is_over = comparing.poll(&mut self.texts);
        if !comparing.is_shown() {
            return;
        }
        if is_over {
            self.comparing = None;
        }
        if !was_shown {
            self.words.clear();
            self.current = None;
            self.wait_for_place();
        }
        if self.rows.top > 0 {
            // The user went somewhere else.
            self.stay = None;
        }
        let count = self.texts.row_count() as u64;
        if let Some(top) = self.stay.take_if(|top| is_over || *top < count) {
            self.rows.top = top;
            // The first difference below the top of the screen.
            self.current = self.next_hunk(top as usize);
        }
        if self.stay.is_none() && self.current.is_none() {
            self.current = (!self.texts.hunks().is_empty()).then_some(0);
        }
    }

    /// Goes back to where the user is as soon as there are enough rows again.
    fn wait_for_place(&mut self) {
        self.stay = Some(std::mem::take(&mut self.rows.top));
    }

    /// The first difference that ends after a row, or the last one.
    fn next_hunk(&self, row: usize) -> Option<usize> {
        let last = self.texts.hunks().len().checked_sub(1)?;
        Some(self.hunk_after(row).min(last))
    }

    /// How many differences end before a row.
    fn hunk_after(&self, row: usize) -> usize {
        let (mut start, mut end) = (0, self.texts.hunks().len());
        while start < end {
            let middle = start.midpoint(end);
            match self.texts.rows_of(middle).end > row {
                true => end = middle,
                false => start = middle + 1,
            }
        }
        start
    }

    /// The rows of the differences. If there are very many of them, those that are too close
    /// to each other to be seen are left out.
    fn places(&self, height: f32) -> impl Iterator<Item = Range<u64>> {
        const MANY: usize = 2000;
        let all = self.texts.hunks().len();
        let step = match all > MANY {
            true => (self.texts.row_count() as f32 / (2.0 * height.max(1.0))) as usize,
            false => 0,
        };
        let mut next = 0;
        std::iter::from_fn(move || {
            let rows = (next < all).then(|| self.texts.rows_of(next))?;
            next = match step {
                0 => next + 1,
                _ => self.hunk_after(rows.end + step).max(next + 1),
            };
            Some(rows.start as u64..rows.end as u64)
        })
    }

    pub fn go(&mut self, step: isize) {
        let count = self.texts.hunks().len();
        let next = match self.current {
            Some(at) => at.checked_add_signed(step).filter(|&at| at < count),
            None => (count > 0).then_some(0),
        };
        if next.is_some() {
            self.current = next;
            self.reveal();
        }
    }

    /// Scrolls to the current difference unless all of it can be seen.
    fn reveal(&mut self) {
        let Some(hunk) = self.current else { return };
        let rows = self.texts.rows_of(hunk);
        let rows = rows.start as u64..rows.end as u64;
        let (top, bottom) = (self.rows.top, self.rows.top + self.room);
        if rows.start < top || rows.end > bottom {
            self.rows.top = rows.start.saturating_sub(ABOVE);
        }
    }

    pub fn summary(&self, p: &Palette) -> (String, Color32) {
        let count = self.texts.hunks().len();
        if self.is_unfinished() {
            let percent = (self.texts.progress() * 100.0) as u32;
            return (fill(t().compared_so_far, &[&percent, &count]), p.dim);
        }
        if self.texts.is_rough() {
            return (fill(t().differences_by_line, &[&count]), p.warning);
        }
        match count {
            0 if self.is_same => (t().same_files.to_owned(), p.success),
            0 => (t().same_texts.to_owned(), p.success),
            1 => (t().one_difference.to_owned(), p.dim),
            count => (fill(t().differences_count, &[&count]), p.dim),
        }
    }

    /// How the files are written.
    pub fn facts(&self) -> String {
        let facts = Side::BOTH.map(|side| {
            let document = self.document(side);
            let line_end = match document.line_end {
                LineEnd::Unix => "LF",
                LineEnd::Windows => "CRLF",
            };
            format!("{} {line_end}", document.encoding.name())
        });
        facts.join(" | ")
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let look = Look::of(ui);
        let (advance, row_height) = (look.advance, look.row);
        let count = self.texts.row_count() as u64;
        let lines = Side::BOTH.map(|side| self.texts.lines(side).len());
        let digits = lines[0].max(lines[1]).to_string().len();
        let gutter = (9.0 * digits as f32 + 18.0) * look.zoom;
        let all = ui.available_size();
        let half = (all.x - 16.0 - MIDDLE) / 2.0;
        let columns = ((half - gutter) / advance).max(1.0);
        let is_wide = self.width > columns as u64;
        let height = all.y - if is_wide { 12.0 } else { 0.0 };
        self.room = (height / row_height).floor().max(1.0) as u64;
        if self.is_new && (self.current.is_some() || self.is_idle()) {
            self.is_new = false;
            self.reveal();
        }
        let area = self
            .rows
            .show(ui, count.saturating_sub(self.room), row_height);
        if count > self.room {
            Scroll::mark(ui, area, self.places(area.height()), count);
        }
        let area = sideways(ui, area, &mut self.column, columns, self.width);

        let start = area.left() + half + MIDDLE;
        let sides = Pair {
            left: area.with_max_x(area.left() + half),
            right: area.with_min_x(start).with_max_x(start + half),
        };
        let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
        ui.set_clip_rect(area);
        let mut clicked = None;
        for index in self.rows.top..count {
            let top = area.top() + row_height * (index - self.rows.top) as f32;
            if top >= area.bottom() {
                break;
            }
            for side in Side::BOTH {
                let area = sides[side];
                let cell = Rect::from_min_size(pos2(area.left(), top), vec2(half, row_height));
                self.cell(&mut ui, &look, cell, index as usize, side, gutter);
            }
            let hunk = self.texts.row(index as usize).hunk;
            let is_first = |hunk| self.texts.rows_of(hunk).start as u64 == index;
            // The buttons stay in sight while a part of the difference does.
            if let Some(hunk) = hunk.filter(|&hunk| is_first(hunk) || index == self.rows.top) {
                let left = area.left() + half;
                let place = Rect::from_min_size(pos2(left, top), vec2(MIDDLE, row_height));
                clicked = clicked.or(self.arrows(&mut ui, place, hunk));
            }
        }
        if let Some((hunk, to)) = clicked {
            self.current = Some(hunk);
            self.copy(to, false);
        }
    }

    /// Buttons that copy a difference. Returns whether one was clicked.
    fn arrows(&self, ui: &mut Ui, area: Rect, hunk: usize) -> Option<(usize, Side)> {
        /// They are a little higher than a row.
        const SIZE: f32 = 22.0;
        let place = |offset: f32| {
            let center = area.center() + vec2(offset * (SIZE + 1.0) / 2.0, 0.0);
            Rect::from_center_size(center, vec2(SIZE, SIZE))
        };
        let (left, right) = (place(-1.0), place(1.0));
        let buttons = [
            (Side::Right, right, icon::ARROW_RIGHT, t().step_copy_right),
            (Side::Left, left, icon::ARROW_LEFT, t().step_copy_left),
        ];
        let clicked = buttons.into_iter().filter(|&(to, area, symbol, label)| {
            let mut ui = ui.new_child(UiBuilder::new().max_rect(area).id_salt((hunk, to)));
            ui.add_enabled_ui(self.can_copy(to), |ui| {
                icon_button_at(ui, symbol, label, SIZE, self.current == Some(hunk))
            })
            .inner
            .clicked()
        });
        clicked.map(|(to, ..)| (hunk, to)).last()
    }

    fn cell(
        &mut self,
        ui: &mut Ui,
        look: &Look,
        area: Rect,
        index: usize,
        side: Side,
        gutter: f32,
    ) {
        let p = palette(ui);
        let row = self.texts.row(index);
        let color = match side {
            Side::Left => p.danger,
            Side::Right => p.success,
        };
        let Some(number) = row.lines[side] else {
            ui.painter().rect_filled(area, 0.0, p.background);
            return;
        };
        let mut marks = Vec::new();
        if row.hunk.is_some() {
            ui.painter()
                .rect_filled(area, 0.0, color.gamma_multiply(0.13));
            if let (Some(left), Some(right)) = (row.lines.left, row.lines.right) {
                let texts = &self.texts;
                let words = self.words.entry(index).or_insert_with(|| {
                    let lines = [
                        &texts.lines(Side::Left)[left],
                        &texts.lines(Side::Right)[right],
                    ];
                    words(lines[0], lines[1], texts.options())
                });
                marks.extend(words[side].iter().map(|range| Mark {
                    range: range.clone(),
                    color: color.gamma_multiply(0.38),
                }));
            }
        }
        let text = &self.texts.lines(side)[number];
        let id = ui.id().with(("line", index, side));
        let response = ui.interact(area, id, Sense::click());
        let is_current = row.hunk.is_some() && row.hunk == self.current;
        response.widget_info(|| match row.hunk {
            Some(_) => WidgetInfo::selected(WidgetType::SelectableLabel, true, is_current, &**text),
            None => WidgetInfo::labeled(WidgetType::Label, true, &**text),
        });
        if is_current {
            let bar = area.with_max_x(area.left() + 3.0);
            ui.painter().rect_filled(bar, 0.0, p.accent);
        }
        let place = area.with_max_x(area.left() + gutter - 10.0 * look.zoom);
        let shown = (number + 1).to_string();
        line(ui, place, &shown, look.small(), p.faint, Align::Max);
        let place = area.with_min_x(area.left() + gutter);
        let mut colors = self.colors[side].look();
        let pieces = colors.line(number);
        write(ui, look, place, text, &marks, pieces, self.column);
        drop(colors);
        if response.clicked() && row.hunk.is_some() {
            self.current = row.hunk;
        }
        response.context_menu(|ui| {
            if ui.button(t().copy_lines).clicked() {
                let lines = self.texts.lines(side);
                let chosen = match row.hunk {
                    Some(hunk) => self.texts.hunks()[hunk].lines[side].clone(),
                    None => number..number + 1,
                };
                ui.ctx().copy_text(lines[chosen].join("\n"));
            }
        });
    }
}
