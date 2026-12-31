//! A text that is too long to be in memory as a whole.

use super::{
    rows::{Drawn, Frame, Row, add, columns, draw, waiting},
    select::{Selection, Text},
};
use crate::{
    background::Task,
    content::{BLOCK, Blocks},
    i18n::{fill, t},
    long_text::{Counting, LongRow, LongText},
    theme::palette,
    ui::scroll::places,
    words::Words,
};
use egui::{Context, Response, Ui, text::LayoutJob};
use encoding_rs::Encoding;
use ferro_core::Location;
use ferro_vfs::{Entry, Result, VfsError};
use std::{ops::Range, time::Duration};

/// Where to go as soon as it is known what is there.
#[derive(Clone, Copy)]
enum Goal {
    At(u64),
    /// With some rows above it, which help to understand it.
    Around(u64),
}

/// A row that knows how to find the places of its characters.
struct Placed<'a>(&'a LongRow, &'a LongText);

impl Row for Placed<'_> {
    fn text(&self) -> &str {
        &self.0.text
    }

    fn place(&self, at: usize) -> u64 {
        self.1.place_in(self.0, at)
    }

    fn part(&self, places: &Range<u64>) -> Range<usize> {
        self.0.part(places, self.1.encoding)
    }

    fn next(&self) -> u64 {
        self.0.next
    }
}

pub struct Long {
    text: LongText,
    blocks: Blocks,
    /// Whether reading can begin at any place. If not, the end is far away.
    can_jump: bool,
    /// Where the row at the top begins.
    top: u64,
    /// Scrolling less than a row.
    rest: f32,
    goal: Option<Goal>,
    /// How many rows to go from there.
    steps: i64,
    /// The largest value for the top, for a number of rows and a width of the window, if
    /// anybody has looked for it.
    last: Option<((usize, usize), u64)>,
    /// What is on the screen.
    rows: Vec<LongRow>,
    /// `None` if nobody has asked for it in a file that is far away.
    counting: Option<Counting>,
    found: Option<Range<u64>>,
    seeking: Option<Task<Option<Range<u64>>>>,
    /// Looks for a line.
    jump: Option<Task<Option<Range<u64>>>>,
    pub selection: Selection,
}

impl Long {
    /// `start` is what was read already.
    pub fn new(place: Location, entry: &Entry, text: LongText, start: &[u8]) -> Self {
        let can_jump = place.can_jump(entry);
        let mut blocks = Blocks::new(place, entry);
        blocks.insert_start(start);
        Self {
            blocks,
            can_jump,
            top: text.start,
            text,
            rest: 0.0,
            goal: None,
            steps: 0,
            last: None,
            rows: Vec::new(),
            counting: None,
            found: None,
            seeking: None,
            jump: None,
            selection: Selection::default(),
        }
    }

    /// Everything that can be selected.
    pub fn whole(&self) -> Range<u64> {
        self.text.start..self.text.size
    }

    pub fn selected_text(&mut self, context: &Context) -> Text {
        let part = self.selection.range();
        let length = part.end - part.start;
        if length <= BLOCK
            && let Ok(data) = self.blocks.find(part.start, length as usize)
            && data.len() as u64 == length
        {
            return Text::Here(self.text.decode(&data).into_owned());
        }
        let text = self.text.clone();
        Text::Loading(Task::start_with(context, move |wish| {
            text.text(part, &|| wish.is_gone())
        }))
    }

    pub fn error(&self) -> Option<&VfsError> {
        self.blocks.error.as_ref()
    }

    pub fn encoding(&self) -> &'static Encoding {
        self.text.encoding
    }

    /// Reads the whole file to count the lines.
    pub fn count(&mut self, context: &Context) {
        if self.counting.is_none() {
            self.counting = Some(Counting::start(&self.text, context));
        }
    }

    pub fn is_loading(&self) -> bool {
        self.blocks.is_loading() || self.goal.is_some() || self.jump.is_some()
    }

    /// How far the way to what the user wants to see is done, if it is a long one.
    pub fn percent(&self) -> Option<u8> {
        self.blocks.percent()
    }

    pub fn is_counting(&self) -> bool {
        self.counting.as_ref().is_some_and(Counting::is_going_on)
    }

    pub fn poll(&mut self, context: &Context) {
        self.blocks.poll();
        if let Some(counting) = &mut self.counting {
            counting.poll();
            if counting.is_going_on() {
                context.request_repaint_after(Duration::from_millis(200));
            }
        }
        if let Some(result) = self.jump.as_ref().and_then(Task::poll) {
            self.jump = None;
            match result {
                Ok(found) => self.reveal(found),
                Err(error) => self.blocks.error = Some(error),
            }
        }
    }

    pub fn scroll(&mut self, rows: i64) {
        self.jump = None;
        match rows {
            i64::MIN => (self.goal, self.steps) = (Some(Goal::At(self.text.start)), 0),
            i64::MAX => (self.goal, self.steps) = (Some(Goal::At(self.text.size)), 0),
            // Nobody presses a key for longer than this while something is loading.
            rows => self.steps = (self.steps + rows).clamp(-10_000, 10_000),
        }
    }

    fn reveal(&mut self, found: Option<Range<u64>>) {
        if let Some(found) = &found {
            (self.goal, self.steps) = (Some(Goal::Around(found.start)), 0);
        }
        self.found = found;
    }

    /// Looks for the next place with these words, which can take a while.
    pub fn seek(&mut self, words: Words, backwards: bool, context: &Context) {
        let from = match &self.found {
            Some(found) if backwards => found.start,
            Some(found) => found.end,
            None => self.top,
        };
        let text = self.text.clone();
        self.seeking = Some(Task::start_with(context, move |wish| {
            text.seek(&words, from, backwards, &|| wish.is_gone())
        }));
    }

    pub fn is_seeking(&self) -> bool {
        self.seeking.is_some()
    }

    pub fn stop_seeking(&mut self) {
        self.seeking = None;
    }

    pub fn take_answer(&mut self) -> Option<Result<bool>> {
        let result = self.seeking.as_ref()?.poll()?;
        self.seeking = None;
        Some(result.map(|found| {
            let is_found = found.is_some();
            self.reveal(found);
            is_found
        }))
    }

    /// Goes to a line as soon as enough lines are counted.
    pub fn go_to(&mut self, number: u64, context: &Context) {
        self.count(context);
        let Some(counting) = &self.counting else {
            return;
        };
        let (text, counts) = (self.text.clone(), counting.counts.clone());
        self.jump = Some(Task::start_with(context, move |wish| {
            text.line(number, &counts, &|| wish.is_gone())
        }));
    }

    pub fn set_encoding(&mut self, encoding: &'static Encoding, context: &Context) {
        self.text.encoding = encoding;
        self.goal = Some(Goal::At(self.top));
        (self.last, self.found) = (None, None);
        (self.seeking, self.jump) = (None, None);
        // The places can be in the middle of characters now.
        self.selection = Selection::default();
        // The bytes that end a line can be others now.
        if self.counting.take().is_some() {
            self.count(context);
        }
    }

    pub fn facts(&self) -> Vec<String> {
        let mut facts = Vec::new();
        // As long as there are no rows, it is in their place.
        if let Some(percent) = self.percent().filter(|_| !self.rows.is_empty()) {
            facts.push(fill(t().unpacking, &[&percent]));
        }
        let size = self.text.size.max(1);
        if let Some(counting) = &self.counting {
            match counting.counts.total() {
                Some(total) => facts.push(fill(t().lines, &[&total])),
                None if counting.is_going_on() => {
                    let done = counting.counts.done().min(size) * 100 / size;
                    facts.push(fill(t().counting_lines, &[&done]));
                }
                None => {}
            }
        }
        let place = match &self.last {
            Some((_, last)) if self.top >= *last => 100,
            _ => self.top * 100 / size,
        };
        facts.push(fill(t().at_percent, &[&place]));
        facts
    }

    /// Finds out how far the user can scroll, unless this is known, or the end is too far away
    /// from `place` to look for it. Returns whether it is not yet known because of the former.
    fn look_for_end(&mut self, place: u64, frame: &Frame, context: &Context) -> bool {
        let form = (frame.visible, frame.columns);
        self.last.take_if(|(known, _)| *known != form);
        let Self { text, blocks, .. } = self;
        if self.last.is_some() || !(self.can_jump || place + BLOCK >= text.size) {
            return false;
        }
        let read = &mut |from, count| blocks.get(from, count, context);
        let first = text.before(text.size, frame.visible, read);
        let rows = first.and_then(|first| text.rows(first, frame.visible + 1, read));
        if let Some(rows) = rows {
            let texts = rows.iter().rev().map(|row| &*row.text);
            let last = frame.last_top(texts, rows.len());
            self.last = Some((form, rows[last].start));
        }
        self.last.is_none()
    }

    /// Moves to where the user wants to be, as far as it is known where this is.
    fn settle(&mut self, frame: &Frame, context: &Context) {
        let place = match self.goal {
            Some(Goal::At(place) | Goal::Around(place)) => place,
            None => self.top,
        };
        if self.look_for_end(place, frame, context) && !self.can_jump {
            // It is on the way to the place, or not far behind it.
            return;
        }
        let Self { text, blocks, .. } = self;
        let read = &mut |from, count| blocks.get(from, count, context);
        if let Some(goal) = self.goal {
            let top = match goal {
                Goal::At(place) => text.row_at(place, read),
                Goal::Around(place) => text
                    .row_at(place, read)
                    .and_then(|row| text.before(row, 4, read)),
            };
            if let Some(top) = top {
                (self.top, self.goal) = (top, None);
            }
        }
        if self.goal.is_none() && self.steps != 0 {
            let count = self.steps.unsigned_abs() as usize;
            let top = match self.steps < 0 {
                true => text.before(self.top, count, read),
                false => text
                    .rows(self.top, count + 1, read)
                    .and_then(|rows| Some(rows.last()?.start)),
            };
            if let Some(top) = top {
                (self.top, self.steps) = (top, 0);
            }
        }
        // Those steps can lead there as well.
        if self.look_for_end(self.top, frame, context) && !self.can_jump {
            return;
        }
        if let Some((_, last)) = self.last {
            self.top = self.top.min(last);
        }
        let Self { text, blocks, .. } = self;
        let read = &mut |from, count| blocks.get(from, count, context);
        if let Some(rows) = text.rows(self.top, frame.visible + 2, read) {
            self.rows = rows;
        }
    }

    /// `None` if there is nothing on the screen yet.
    pub fn show(&mut self, ui: &mut Ui, wrap: bool) -> Option<Response> {
        let digits = match &self.counting {
            Some(counting) => {
                let total = counting.counts.total().unwrap_or(0);
                total.to_string().len().max(7)
            }
            None => 0,
        };
        let frame = Frame::new(ui, digits, wrap);
        let last = self.last.map_or(self.text.size, |(_, last)| last);
        let shown = self
            .rows
            .last()
            .map_or(0, |row| row.start.saturating_sub(self.top));
        let mut place = self.top;
        let height = frame.look.row;
        let (area, rows) = places(ui, &mut self.rest, &mut place, shown as f32, last, height);
        if rows != 0 {
            self.scroll(rows);
        }
        if place != self.top {
            self.jump = None;
            (self.goal, self.steps) = (Some(Goal::At(place)), 0);
        }
        self.settle(&frame, ui.ctx());
        if self.rows.is_empty() {
            waiting(ui, area, self.percent());
            return None;
        }
        if let Some(place) = self.selection.line() {
            let read = &mut |from, count| self.blocks.get(from, count, ui.ctx());
            if let Some(line) = self.text.line_at(place, read) {
                self.selection.set(line);
            }
        }
        let first = self.counting.as_ref().and_then(|counting| {
            let read = &mut |from, count| self.blocks.get(from, count, ui.ctx());
            self.text.number(self.rows[0].start, &counting.counts, read)
        });
        let mut number = first;
        let mut rows = Vec::new();
        for (index, row) in self.rows.iter().enumerate() {
            if row.is_line && index > 0 {
                number = number.map(|number| number + 1);
            }
            rows.push((row, number.filter(|_| row.is_line)));
        }
        let p = palette(ui);
        let mark = p.accent.gamma_multiply(0.45);
        let found = self.found.as_ref();
        let rows = rows.into_iter().map(|(row, number)| {
            let found_part = found.map(|found| row.part(found, self.text.encoding));
            let mut job = LayoutJob::default();
            let all = 0..row.text.len();
            add(
                &mut job,
                &frame.look,
                &row.text,
                all,
                found_part.as_ref(),
                p.text,
                mark,
            );
            let is_marked = found.is_some_and(|found| row.contains(found.start));
            Drawn {
                row: Placed(row, &self.text),
                job,
                number,
                is_marked,
            }
        });
        let widest = self.rows.iter().map(|row| columns(&row.text)).max();
        let widest = widest.unwrap_or(0);
        let (response, rows) = draw(ui, area, &frame, widest, rows, &mut self.selection);
        if rows != 0 {
            self.scroll(rows);
        }
        Some(response)
    }
}
