//! Drawing the rows of a text.

use super::select::{Places, Selection};
use crate::{
    i18n::{fill, t},
    theme::palette,
    ui::{
        line,
        zoom::{Look, texts},
    },
};
use egui::{
    Align, Color32, Galley, Label, Pos2, Rect, Response, RichText, ScrollArea, Sense, Spinner,
    TextFormat, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType, pos2,
    style::ScrollAnimation,
    text::{CCursor, LayoutJob},
    vec2,
};
use std::{ops::Range, sync::Arc};

/// What is shown for a tab.
pub const TAB: &str = "    ";

/// Shows that something is being read, and how far the way to it is done if it is a long one.
pub fn waiting(ui: &mut Ui, area: Rect, percent: Option<u8>) {
    ui.put(area, Spinner::new());
    if let Some(percent) = percent {
        let text = fill(t().unpacking, &[&percent]);
        let below = Rect::from_center_size(area.center() + vec2(0.0, 32.0), vec2(200.0, 20.0));
        ui.put(
            below,
            Label::new(RichText::new(text).color(palette(ui).dim)),
        );
    }
}

/// How rows fit into the window.
pub struct Frame {
    pub look: Look,
    /// The space for the numbers of the lines.
    gutter: f32,
    wrap: bool,
    /// How many rows there are on the screen if none is broken.
    pub visible: usize,
    /// How many characters fit into a row before it is broken.
    pub columns: usize,
}

impl Frame {
    /// `digits` is the length of the largest number.
    pub fn new(ui: &Ui, digits: usize, wrap: bool) -> Self {
        let look = Look::of(ui);
        let gutter = match digits {
            0 => 0.0,
            digits => (9.0 * digits as f32 + 14.0) * look.zoom,
        };
        let room = ui.available_size() - vec2(gutter + 16.0, 0.0);
        Self {
            gutter,
            wrap,
            visible: (room.y / look.row).floor().max(1.0) as usize,
            columns: match wrap {
                true => (room.x / look.advance).max(1.0) as usize,
                false => usize::MAX,
            },
            look,
        }
    }

    /// Which row is at the top when the end of a text is on the screen. The rows come from
    /// the last one of `count` to the first.
    pub fn last_top<'a>(&self, rows: impl Iterator<Item = &'a str>, count: usize) -> usize {
        let mut used = 0;
        for (index, row) in rows.enumerate() {
            used += columns(row).div_ceil(self.columns).max(1);
            if used > self.visible {
                return (count - index).min(count - 1);
            }
        }
        0
    }
}

/// How many characters without accents would be at least as wide as a row.
pub fn columns(row: &str) -> usize {
    let widths = row.chars().map(|character| match character {
        '\t' => TAB.len(),
        _ if character.is_ascii() => 1,
        // These can be twice as wide.
        _ => 2,
    });
    widths.sum()
}

/// Adds a part of a row, and marks what was found in the row.
pub fn add(
    job: &mut LayoutJob,
    look: &Look,
    row: &str,
    part: Range<usize>,
    found: Option<&Range<usize>>,
    color: Color32,
    mark: Color32,
) {
    let found = found.cloned().unwrap_or_default();
    let place = |at: usize| at.clamp(part.start, part.end);
    let (from, to) = (place(found.start), place(found.end));
    let parts = [
        (part.start..from, false),
        (from..to, true),
        (to..part.end, false),
    ];
    for (part, is_found) in parts {
        if part.is_empty() {
            continue;
        }
        let mut format = TextFormat::simple(look.font.clone(), color);
        if is_found {
            format.background = mark;
        }
        job.append(&row[part].replace('\t', TAB), 0.0, format);
    }
}

/// A row of a text, and where it is in the file.
pub trait Row {
    fn text(&self) -> &str;
    /// The place of a byte of the text.
    fn place(&self, at: usize) -> u64;
    /// The part of the text that is between two places.
    fn part(&self, places: &Range<u64>) -> Range<usize>;
    /// Where the next row begins. The end of the line is before it.
    fn next(&self) -> u64;
}

pub struct Drawn<R> {
    pub row: R,
    pub job: LayoutJob,
    /// If a line begins here and its number is known.
    pub number: Option<u64>,
    /// Whether something was found in it.
    pub is_marked: bool,
}

/// How many characters are shown instead of one.
fn shown_as(character: char) -> usize {
    match character {
        '\t' => TAB.len(),
        _ => 1,
    }
}

/// How many characters are shown before a byte of a row.
pub fn shown_before(row: &str, at: usize) -> usize {
    row[..at].chars().map(shown_as).sum()
}

/// The byte of a row that is next to a place between two characters on the screen.
pub fn byte_at(row: &str, shown: usize) -> usize {
    let mut before = 0;
    for (at, character) in row.char_indices() {
        let width = shown_as(character);
        if before + width.div_ceil(2) > shown {
            return at;
        }
        before += width;
    }
    row.len()
}

#[derive(PartialEq, Eq)]
enum Class {
    Space,
    Word,
    /// Such scripts have no spaces between words.
    Dense,
    Sign(char),
}

fn class_of(character: char) -> Class {
    match character {
        _ if character.is_whitespace() => Class::Space,
        '\u{2e80}'.. if character.is_alphanumeric() => Class::Dense,
        '_' => Class::Word,
        _ if character.is_alphanumeric() => Class::Word,
        _ => Class::Sign(character),
    }
}

/// The word of a row at a place between two characters. It is the one after it, or the last
/// one of the row.
pub fn word_at(row: &str, at: usize) -> Range<usize> {
    let next = row[at..].chars().next();
    let Some(class) = next.or_else(|| row.chars().next_back()).map(class_of) else {
        return 0..0;
    };
    let is_part = |character: &char| class_of(*character) == class;
    let before = row[..at].chars().rev().take_while(is_part);
    let after = row[at..].chars().take_while(is_part);
    let length = |characters: &mut dyn Iterator<Item = char>| {
        let lengths = characters.map(char::len_utf8);
        lengths.sum::<usize>()
    };
    at - length(&mut { before })..at + length(&mut { after })
}

/// A row on the screen.
struct Placed<R> {
    row: R,
    galley: Arc<Galley>,
    start: Pos2,
}

struct OnScreen<R>(Vec<Placed<R>>);

impl<R: Row> OnScreen<R> {
    fn at(&self, pointer: Pos2) -> (&R, usize) {
        let mut rows = self.0.iter().rev();
        let placed = rows.find(|placed| placed.start.y <= pointer.y);
        let placed = placed.unwrap_or(&self.0[0]);
        let cursor = placed.galley.cursor_from_pos(pointer - placed.start);
        (&placed.row, byte_at(placed.row.text(), cursor.index))
    }
}

impl<R: Row> Places for OnScreen<R> {
    fn place(&self, pointer: Pos2) -> u64 {
        let (row, at) = self.at(pointer);
        row.place(at)
    }

    fn word(&self, pointer: Pos2) -> Range<u64> {
        let (row, at) = self.at(pointer);
        let word = word_at(row.text(), at);
        row.place(word.start)..row.place(word.end)
    }
}

/// Paints what is behind a part of a text, which is given in characters on the screen. This
/// goes on to the right for `edge.x`, and leaves out `edge.y` above and below.
pub fn paint_part(
    ui: &Ui,
    galley: &Galley,
    start: Pos2,
    part: Range<usize>,
    edge: Vec2,
    color: Color32,
) {
    let cursor = |shown: usize| galley.layout_from_cursor(CCursor::new(shown));
    let (from, to) = (cursor(part.start), cursor(part.end));
    for index in from.row..=to.row {
        let row = &galley.rows[index];
        let left = match index == from.row {
            true => row.x_offset(from.column),
            false => 0.0,
        };
        let right = match index == to.row {
            true => row.x_offset(to.column) + edge.x,
            false => row.size.x,
        };
        let height = match row.size.y {
            // Rows without characters have no height.
            0.0 => 15.0 * texts(ui.ctx()),
            height => height,
        };
        let place = Rect::from_x_y_ranges(left..=right, edge.y..=height - edge.y);
        let place = place.translate(start.to_vec2() + row.pos.to_vec2());
        ui.painter().rect_filled(place, 0.0, color);
    }
}

impl<R: Row> Placed<R> {
    /// Shows which part of it is selected.
    fn paint_selected(&self, ui: &Ui, selected: &Range<u64>) {
        let text = self.row.text();
        let next = self.row.next();
        if selected.is_empty() || selected.end <= self.row.place(0) || selected.start >= next {
            return;
        }
        let part = self.row.part(selected);
        let part = shown_before(text, part.start)..shown_before(text, part.end);
        // The end of the line can be selected, too.
        let has_end = selected.end >= next && self.row.place(text.len()) < next;
        let edge = vec2(if has_end { 6.0 } else { 0.0 }, 0.0);
        let color = ui.visuals().selection.bg_fill;
        paint_part(ui, &self.galley, self.start, part, edge, color);
    }
}

/// Draws as many rows as there is space for, and lets the user select. `widest` is the largest
/// number of [`columns`] of them. Also returns how many rows to scroll.
pub fn draw<R: Row>(
    ui: &mut Ui,
    area: Rect,
    frame: &Frame,
    widest: usize,
    rows: impl Iterator<Item = Drawn<R>>,
    selection: &mut Selection,
) -> (Response, i64) {
    let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
    ui.set_clip_rect(area);
    if frame.wrap {
        return draw_all(&mut ui, area, frame, rows, selection);
    }
    ScrollArea::horizontal()
        .auto_shrink(false)
        .show(&mut ui, |ui| {
            let width = widest as f32 * frame.look.advance + frame.gutter + 20.0;
            ui.set_width(width.max(area.width()));
            draw_all(ui, area, frame, rows, selection)
        })
        .inner
}

fn draw_all<R: Row>(
    ui: &mut Ui,
    area: Rect,
    frame: &Frame,
    rows: impl Iterator<Item = Drawn<R>>,
    selection: &mut Selection,
) -> (Response, i64) {
    let p = palette(ui);
    let look = &frame.look;
    let left = ui.min_rect().left() + frame.gutter;
    let mut top = area.top();
    let mut placed = Vec::new();
    for Drawn {
        row,
        mut job,
        number,
        is_marked,
    } in rows
    {
        if top > area.bottom() {
            break;
        }
        if frame.wrap {
            job.wrap.max_width = area.right() - left;
        }
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let height = galley.size().y.max(look.row);
        let whole = Rect::from_x_y_ranges(area.x_range(), top..=top + height);
        if is_marked {
            ui.painter().rect_filled(whole, 3.0, p.accent_fill());
        }
        if let Some(number) = number {
            let size = vec2(frame.gutter - 12.0 * look.zoom, look.text);
            let place = Rect::from_min_size(pos2(left - frame.gutter, top), size);
            let number = number.to_string();
            line(ui, place, &number, look.small(), p.faint, Align::Max);
        }
        let start = pos2(left, top);
        // For the harness and for screen readers.
        let size = Rect::from_min_size(start, vec2(galley.size().x, height));
        let label = ui.interact(size, ui.id().with(row.place(0)), Sense::hover());
        label.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, galley.text()));
        placed.push(Placed { row, galley, start });
        top += height;
    }
    let placed = OnScreen(placed);
    let response = ui.interact(area, ui.id().with("text"), Sense::CLICK | Sense::DRAG);
    let (sideways, rows) = selection.follow(ui, &response, &placed);
    if sideways != 0.0 && !frame.wrap {
        ui.scroll_with_delta_animation(vec2(-sideways, 0.0), ScrollAnimation::none());
    }
    let selected = selection.range();
    for row in &placed.0 {
        row.paint_selected(ui, &selected);
        ui.painter().galley(row.start, row.galley.clone(), p.text);
    }
    (response, rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_on_the_screen_lead_to_bytes_and_back() {
        let row = "a\t中b";
        // The tab is as wide as four characters.
        let shown = [0, 1, 5, 6, 7];
        let bytes = [0, 1, 2, 5, 6];
        for (shown, byte) in shown.into_iter().zip(bytes) {
            assert_eq!(shown_before(row, byte), shown);
            assert_eq!(byte_at(row, shown), byte);
        }
        // The pointer is on one of the halves of the tab.
        assert_eq!([2, 3, 4].map(|shown| byte_at(row, shown)), [1, 2, 2]);
        assert_eq!(byte_at(row, 100), 6);
        assert_eq!(byte_at("", 0), 0);
    }

    #[test]
    fn there_is_room_for_wide_characters() {
        assert_eq!(columns("a b"), 3);
        assert_eq!(columns("a\tb"), 6);
        assert_eq!(columns("a中文"), 5);
        assert_eq!(columns(""), 0);
    }

    #[test]
    fn a_double_click_selects_what_belongs_together() {
        let word = |row: &'static str, at: usize| &row[word_at(row, at)];
        let row = "let a_1 = é2(b);  // 中文字、b";
        assert_eq!(word(row, 0), "let");
        assert_eq!(word(row, 2), "let");
        assert_eq!(word(row, 3), " ");
        assert_eq!(word(row, 5), "a_1");
        assert_eq!(word(row, 10), "é2");
        assert_eq!(word(row, 13), "(");
        assert_eq!(word(row, 17), "  ");
        assert_eq!(word(row, 20), "//");
        assert_eq!(word(row, row.find('文').unwrap()), "中文字");
        assert_eq!(word(row, row.len()), "b", "nothing comes after it");
        assert_eq!(word("", 0), "");
    }
}
