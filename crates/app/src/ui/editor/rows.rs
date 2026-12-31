//! The rows of a long text.
//!
//! egui lays out all of a text and remembers the place and the corners of every character,
//! which takes several hundred times as much memory as the text. Here this happens only for
//! the rows that somebody looks at. All others are blank. They only have as many characters
//! as they should, which is all that egui needs to find a place in the text.

use egui::{
    Color32, FontId, Galley, Pos2, Rect,
    epaint::{
        FontsView,
        text::{LayoutJob, PlacedRow, Row, cursor::CCursor, layout},
    },
    pos2, vec2,
};
use std::{collections::HashMap, ops::Range, sync::Arc};

/// So many characters of a line are laid out at once to find out where its rows end.
const PART: usize = 4096;

/// Where the rows end depends on this.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub font: FontId,
    pub width: f32,
    /// How many pixels a point has.
    pub scale: f32,
}

/// A row that is not in its place yet.
struct Fresh {
    bytes: usize,
    chars: usize,
    ends_line: bool,
}

impl Fresh {
    fn new(bytes: usize, chars: usize, ends_line: bool) -> Self {
        Self {
            bytes,
            chars,
            ends_line,
        }
    }
}

/// A place in the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Place {
    /// All of these are counted from 0. The byte and the character are those of the text.
    pub byte: usize,
    pub char: usize,
    pub row: usize,
    pub line: usize,
    /// Where the line begins.
    pub line_byte: usize,
    pub line_char: usize,
}

pub struct Rows {
    shape: Shape,
    /// What egui needs. It has no text.
    galley: Galley,
    /// The same without any rows.
    empty: Galley,
    /// How long the rows are, without the ends of lines.
    bytes: Vec<u32>,
    /// The rows that are not blank.
    real: Vec<Range<usize>>,
    /// Those that somebody could see the last time.
    visible: Range<usize>,
    blanks: HashMap<usize, Arc<Row>>,
    widths: Widths,
    /// Is another one when all characters have to be drawn again.
    sample: Option<Arc<Galley>>,
    /// Is another number whenever a real row is.
    revision: u64,
}

/// How wide the characters are.
#[derive(Default)]
struct Widths {
    usual: Vec<f32>,
    others: HashMap<char, f32>,
}

impl Widths {
    fn new(fonts: &mut FontsView<'_>, font: &FontId) -> Self {
        let usual = (0..128).map(|code: u8| fonts.glyph_width(font, code.into()));
        Self {
            usual: usual.collect(),
            others: HashMap::new(),
        }
    }

    /// A line that surely fits into one row. Characters can stand a bit closer to each other
    /// than their width, or have a bit more space.
    fn short(&mut self, fonts: &mut FontsView<'_>, shape: &Shape, text: &str) -> Option<Fresh> {
        let most = shape.width * 0.95 - 4.0;
        let (mut width, mut chars) = (0.0, 0);
        for (at, c) in text.char_indices() {
            if c == '\n' {
                return Some(Fresh::new(at, chars, true));
            }
            chars += 1;
            width += match self.usual.get(c as usize) {
                Some(width) => *width,
                None => *(self.others)
                    .entry(c)
                    .or_insert_with(|| fonts.glyph_width(&shape.font, c)),
            };
            if width > most {
                return None;
            }
        }
        Some(Fresh::new(text.len(), chars, false))
    }
}

fn lay_out(fonts: &mut FontsView<'_>, shape: &Shape, text: &str, width: f32) -> Galley {
    // The colour is given to it later.
    let (text, font) = (text.to_owned(), shape.font.clone());
    let job = LayoutJob::simple(text, font, Color32::PLACEHOLDER, width);
    layout(fonts.fonts, shape.scale, Arc::new(job))
}

impl Rows {
    pub fn new(fonts: &mut FontsView<'_>, shape: Shape, text: &str) -> Self {
        let mut empty = lay_out(fonts, &shape, "", f32::INFINITY);
        empty.rows.clear();
        let mut rows = Self {
            galley: empty.clone(),
            empty,
            shape,
            bytes: Vec::new(),
            real: Vec::new(),
            visible: 0..0,
            blanks: HashMap::new(),
            widths: Widths::default(),
            sample: None,
            revision: 0,
        };
        rows.is_same(fonts);
        rows.begin(fonts, text);
        rows
    }

    /// Finds out about all rows.
    fn begin(&mut self, fonts: &mut FontsView<'_>, text: &str) {
        self.widths = Widths::new(fonts, &self.shape.font);
        self.blanks.clear();
        self.real.clear();
        self.empty.pixels_per_point = self.shape.scale;
        self.galley = self.empty.clone();
        self.bytes = Vec::new();
        self.changed(fonts, text, 0..0, text.len());
        self.revision += 1;
    }

    /// Whether what was found out about the font still counts. Has to be called for every
    /// picture, because the font can be another one with the same name.
    fn is_same(&mut self, fonts: &mut FontsView<'_>) -> bool {
        const SAMPLE: &str = "0iWm.é字";
        let color = Color32::PLACEHOLDER;
        let new = fonts.layout_no_wrap(SAMPLE.into(), self.shape.font.clone(), color);
        let old = self.sample.replace(new.clone());
        let Some(old) = old.filter(|old| !Arc::ptr_eq(old, &new)) else {
            return true;
        };
        // The texture with the characters is another one, or this was not shown for a while.
        for range in std::mem::take(&mut self.real) {
            self.clear(range);
        }
        self.revision += 1;
        old.rect == new.rect
    }

    /// Has to be called for every picture. Returns whether the rows end elsewhere now.
    pub fn update(&mut self, fonts: &mut FontsView<'_>, shape: &Shape, text: &str) -> bool {
        let is_other = self.shape != *shape;
        self.shape = shape.clone();
        if self.is_same(fonts) && !is_other {
            return false;
        }
        self.begin(fonts, text);
        true
    }

    pub fn galley(&self) -> &Galley {
        &self.galley
    }

    pub fn count(&self) -> usize {
        self.galley.rows.len()
    }

    pub fn row_height(&self) -> f32 {
        self.galley.rows[0].size.y
    }

    fn ends_line(&self, row: usize) -> bool {
        self.galley.rows[row].ends_with_newline
    }

    /// How many characters or bytes a row has, with the end of the line.
    fn length(&self, row: usize) -> (usize, usize) {
        let placed = &self.galley.rows[row];
        let end = usize::from(placed.ends_with_newline);
        (placed.glyphs.len() + end, self.bytes[row] as usize + end)
    }

    /// The beginning of the last row for which `is_before` is true, or of the first one.
    /// It gets the place where a row begins.
    fn row_where(&self, is_before: impl Fn(&Place) -> bool) -> Place {
        let mut place = Place::default();
        for row in 0..self.count() - 1 {
            let (chars, bytes) = self.length(row);
            let mut next = Place {
                byte: place.byte + bytes,
                char: place.char + chars,
                row: row + 1,
                ..place
            };
            if self.ends_line(row) {
                (next.line, next.line_byte, next.line_char) =
                    (place.line + 1, next.byte, next.char);
            }
            if !is_before(&next) {
                break;
            }
            place = next;
        }
        place
    }

    pub fn beginning_of(&self, row: usize) -> Place {
        self.row_where(|place| place.row <= row)
    }

    /// The place of a character, or the end of the text.
    pub fn place_of_char(&self, text: &str, char: usize) -> Place {
        let place = self.row_where(|place| place.char <= char);
        let mut row = text[place.byte..].chars();
        let mut missing = char - place.char;
        while missing > 0 && row.next().is_some() {
            missing -= 1;
        }
        Place {
            byte: text.len() - row.as_str().len(),
            char: char - missing,
            ..place
        }
    }

    pub fn place_of_byte(&self, text: &str, byte: usize) -> Place {
        let byte = text.floor_char_boundary(byte);
        let place = self.row_where(|place| place.byte <= byte);
        Place {
            byte,
            char: place.char + text[place.byte..byte].chars().count(),
            ..place
        }
    }

    /// The row where a cursor stands.
    pub fn row_of(&self, cursor: CCursor) -> usize {
        self.galley.layout_from_cursor(cursor).row
    }

    /// The rows of a line, or of its rest. If it is very long, there are more after these.
    fn next_rows(&mut self, fonts: &mut FontsView<'_>, text: &str, from: usize) -> Vec<Fresh> {
        let rest = &text[from..];
        if let Some(row) = self.widths.short(fonts, &self.shape, rest) {
            return vec![row];
        }
        let mut most = PART;
        loop {
            let part = rest.char_indices().nth(most);
            let part = &rest[..part.map_or(rest.len(), |(at, _)| at)];
            let end = part.find('\n');
            let line = &part[..end.unwrap_or(part.len())];
            let is_all = end.is_some() || part.len() == rest.len();
            let galley = lay_out(fonts, &self.shape, line, self.shape.width);
            // The last row could be longer.
            let count = galley.rows.len() - usize::from(!is_all);
            if count == 0 {
                most *= 2;
                continue;
            }
            let mut chars = line.chars();
            let mut rows = Vec::with_capacity(count);
            for row in &galley.rows[..count] {
                let before = chars.as_str().len();
                if let Some(last) = row.glyphs.len().checked_sub(1) {
                    chars.nth(last);
                }
                let bytes = before - chars.as_str().len();
                rows.push(Fresh::new(bytes, row.glyphs.len(), false));
            }
            if is_all && let Some(last) = rows.last_mut() {
                last.ends_line = end.is_some();
            }
            return rows;
        }
    }

    /// Something was replaced: `old` was its place in the text before, and now it has another
    /// length. `text` is the new one.
    pub fn changed(
        &mut self,
        fonts: &mut FontsView<'_>,
        text: &str,
        old: Range<usize>,
        length: usize,
    ) {
        /// Somewhere before the change, rows end where they did, no matter what follows.
        const BEFORE: usize = 64;
        let is_new = self.galley.rows.is_empty();
        let (mut first, mut at) = (0, 0);
        if !is_new {
            let place = self.row_where(|place| place.byte <= old.start);
            (first, at) = (place.row, place.byte);
            for _ in 0..BEFORE {
                if first == 0 || self.ends_line(first - 1) {
                    break;
                }
                first -= 1;
                at -= self.length(first).1;
            }
        }
        // The next row that is still there, and where it was.
        let (mut kept, mut kept_at) = (first, at);
        let mut fresh = Vec::new();
        'all: loop {
            for row in self.next_rows(fonts, text, at) {
                at += row.bytes + usize::from(row.ends_line);
                let is_last = !row.ends_line && at == text.len();
                fresh.push(row);
                if is_last {
                    kept = self.count();
                    break 'all;
                }
                if at < old.start + length {
                    continue;
                }
                let was_at = at - length - old.start + old.end;
                while kept < self.count() && kept_at < was_at {
                    kept_at += self.length(kept).1;
                    kept += 1;
                }
                if kept < self.count() && kept_at == was_at {
                    break 'all;
                }
            }
        }

        let count = first + fresh.len();
        let moved = |row: usize| row - kept + count;
        let real = std::mem::take(&mut self.real);
        for range in real {
            let before = range.start..range.end.min(first);
            let after = range.start.max(kept)..range.end;
            if !before.is_empty() {
                self.real.push(before);
            }
            if !after.is_empty() {
                self.real.push(moved(after.start)..moved(after.end));
            }
        }
        let blanks: Vec<_> = fresh
            .iter()
            .map(|row| PlacedRow {
                pos: Pos2::ZERO,
                row: self.blank(fonts, row.chars),
                ends_with_newline: row.ends_line,
            })
            .collect();
        self.galley.rows.splice(first..kept, blanks);
        let bytes = fresh.iter().map(|row| row.bytes as u32);
        self.bytes.splice(first..kept, bytes);
        if is_new {
            self.galley.rows.shrink_to_fit();
            self.bytes.shrink_to_fit();
        }
        let height = self.row_height();
        for (index, row) in self.galley.rows.iter_mut().enumerate().skip(first) {
            row.pos.y = index as f32 * height;
        }
        let size = vec2(self.shape.width, self.count() as f32 * height);
        self.galley.rect = Rect::from_min_size(Pos2::ZERO, size);
        self.galley.mesh_bounds = self.galley.rect;
        self.revision += 1;
    }

    fn blank(&mut self, fonts: &mut FontsView<'_>, chars: usize) -> Arc<Row> {
        let make = || {
            let galley = lay_out(fonts, &self.shape, &" ".repeat(chars), f32::INFINITY);
            let mut row = (*galley.rows[0].row).clone();
            row.visuals = Default::default();
            row.glyphs.shrink_to_fit();
            Arc::new(row)
        };
        self.blanks.entry(chars).or_insert_with(make).clone()
    }

    /// Makes rows blank again.
    fn clear(&mut self, range: Range<usize>) {
        for row in &mut self.galley.rows[range] {
            let blank = self.blanks.get(&row.glyphs.len());
            row.row = blank.expect("every row was blank before").clone();
        }
    }

    /// The rows around some others that are laid out like these.
    fn laid_out(&self, rows: &Range<usize>) -> Option<&Range<usize>> {
        let has = |real: &&Range<usize>| real.start <= rows.start && rows.end <= real.end;
        self.real.iter().find(has)
    }

    /// Lays out the rows that can be seen, and some more, so that this is not necessary for
    /// each picture.
    pub fn see(&mut self, fonts: &mut FontsView<'_>, text: &str, visible: Range<usize>) {
        self.visible = visible.clone();
        self.look(fonts, text, visible);
    }

    /// The rows that can be seen, and some more.
    pub fn seen(&self) -> Range<usize> {
        let visible = &self.visible;
        self.laid_out(visible).unwrap_or(visible).clone()
    }

    /// Lays out other rows as well. Those that nobody has asked for the last time become
    /// blank.
    pub fn look(&mut self, fonts: &mut FontsView<'_>, text: &str, near: Range<usize>) {
        let inside = |range: &Range<usize>| {
            let end = range.end.min(self.count());
            range.start.min(end)..end
        };
        let (visible, near) = (inside(&self.visible), inside(&near));
        let around = 2 * visible.len();
        let more = visible.start.saturating_sub(around)..visible.end + around;
        // After the window was made smaller, there are too many of them.
        let is_enough = |seen: &&Range<usize>| seen.len() <= 2 * more.len();
        let seen = self.laid_out(&visible).filter(is_enough).cloned();
        if seen.is_some() && self.laid_out(&near).is_some() {
            return;
        }
        let wanted = [seen.unwrap_or_else(|| inside(&more)), near];
        let is_wanted = |row: usize| wanted.iter().any(|range| range.contains(&row));
        let old = std::mem::take(&mut self.real);
        for row in old.iter().cloned().flatten().filter(|row| !is_wanted(*row)) {
            self.clear(row..row + 1);
        }
        let was_real = |row: usize| old.iter().any(|range| range.contains(&row));
        for range in &wanted {
            let mut at = self.beginning_of(range.start).byte;
            for row in range.clone() {
                let (_, bytes) = self.length(row);
                if !was_real(row) {
                    let text = &text[at..at + self.bytes[row] as usize];
                    let galley = lay_out(fonts, &self.shape, text, f32::INFINITY);
                    self.galley.rows[row].row = galley.rows[0].row.clone();
                }
                at += bytes;
            }
        }
        self.real = wanted.into();
        self.revision += 1;
    }

    /// How many bytes some rows have, without the ends of lines.
    pub fn bytes(&self, range: Range<usize>) -> impl Iterator<Item = usize> {
        self.bytes[range].iter().map(|&bytes| bytes as usize)
    }

    /// Is another number after everything that can change how a row looks.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Some rows as a text of their own.
    pub fn part(&self, range: Range<usize>) -> Galley {
        let height = self.row_height();
        let mut rows = self.galley.rows[range].to_vec();
        for (index, row) in rows.iter_mut().enumerate() {
            row.pos = pos2(0.0, index as f32 * height);
        }
        let size = vec2(self.shape.width, rows.len() as f32 * height);
        let rect = Rect::from_min_size(Pos2::ZERO, size);
        let meshes = rows.iter().map(|row| &row.visuals.mesh);
        let vertices = meshes.clone().map(|mesh| mesh.vertices.len()).sum();
        let indices = meshes.map(|mesh| mesh.indices.len()).sum();
        let mut galley = self.empty.clone();
        (galley.rows, galley.rect) = (rows, rect);
        galley.mesh_bounds = rect.expand(height);
        (galley.num_vertices, galley.num_indices) = (vertices, indices);
        galley
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, RawInput};
    use std::time::Instant;

    /// Gives fonts to a test.
    fn with_fonts<R>(work: impl FnMut(&mut FontsView<'_>) -> R) -> R {
        let (context, mut work) = (Context::default(), work);
        let mut result = None;
        _ = context.run_ui(RawInput::default(), |ui| {
            result.get_or_insert_with(|| ui.fonts_mut(&mut work));
        });
        result.unwrap()
    }

    fn shape(font: FontId, width: f32) -> Shape {
        Shape {
            font,
            width,
            scale: 1.0,
        }
    }

    fn all(rows: &Rows) -> Vec<(usize, usize, bool)> {
        let bytes = rows.bytes(0..rows.count());
        let rows = rows.galley.rows.iter().zip(bytes);
        rows.map(|(row, bytes)| (row.glyphs.len(), bytes, row.ends_with_newline))
            .collect()
    }

    /// Everything has to be as egui lays it out.
    fn compare(fonts: &mut FontsView<'_>, rows: &mut Rows, text: &str) {
        let width = rows.shape.width;
        let usual = lay_out(fonts, &rows.shape, text, width);
        let bytes = |row: &PlacedRow| row.glyphs.iter().map(|glyph| glyph.chr.len_utf8()).sum();
        let expected: Vec<_> = usual
            .rows
            .iter()
            .map(|row| (row.glyphs.len(), bytes(row), row.ends_with_newline))
            .collect();
        assert_eq!(all(rows), expected, "{width}: {text:?}");
        assert_eq!(rows.galley.end().index, text.chars().count());

        rows.see(fonts, text, 0..rows.count());
        assert_eq!(rows.galley.rect.height(), usual.rect.height());
        for (mine, usual) in rows.galley.rows.iter().zip(&usual.rows) {
            assert_eq!((mine.pos.y, mine.size.y), (usual.pos.y, usual.size.y));
            for (a, b) in mine.glyphs.iter().zip(&usual.glyphs) {
                assert_eq!(a.chr, b.chr);
                // egui rounds them to pixels, which can depend on what is before the row. It
                // counts from the start of the line, and gets inexact in long ones.
                let (a, b) = (a.pos.x, b.pos.x);
                let most = 1.01 + text.len() as f32 / 50_000.0;
                assert!((a - b).abs() < most, "{a} {b}");
            }
        }
        // Nothing of it stays when somebody looks elsewhere.
        rows.see(fonts, text, 0..0);
        rows.look(fonts, text, 0..1);
        let has_picture = |row: &&PlacedRow| !row.visuals.mesh.vertices.is_empty();
        assert!(rows.galley.rows.iter().filter(has_picture).count() <= 1);
    }

    fn texts() -> Vec<String> {
        let long = "Words that go on and on, with/paths-and.dots(and brackets) ";
        [
            "",
            "\n",
            "\n\n\na\n\n",
            "one\ntwo\r\nthree\n",
            "\tindented\n  \t with spaces\t\tand tabs\n",
            "a\u{301} e\u{301}\u{302} AVAWAToTeV.,",
            "這是一段中文，沒有空格，所以可以在任何地方換行。也有「標點」符號！",
            "mixed 中文 and English 文字, 😀👍❤️ emoji 👨‍👩‍👧‍👦 日本語テキスト",
            "              \u{a0}\u{a0}   spaces only at the start and the end        ",
        ]
        .map(str::to_owned)
        .into_iter()
        .chain([
            long.repeat(3),
            "x".repeat(500),
            format!("{}\n{}\n", long.repeat(30), "字".repeat(300)),
        ])
        .collect()
    }

    #[test]
    fn rows_are_where_egui_has_them() {
        with_fonts(|fonts| {
            for font in [FontId::monospace(13.0), FontId::proportional(17.0)] {
                for width in [24.0, 100.0, 333.3, 1000.0] {
                    for text in texts() {
                        let shape = shape(font.clone(), width);
                        let mut rows = Rows::new(fonts, shape, &text);
                        compare(fonts, &mut rows, &text);
                    }
                }
            }
        });
    }

    struct Random(u64);

    impl Random {
        fn next(&mut self, most: usize) -> usize {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005);
            self.0 = self.0.wrapping_add(1);
            (self.0 >> 33) as usize % most
        }
    }

    #[test]
    fn changes_only_move_what_follows() {
        let news = [
            "",
            "x",
            "\n",
            " ",
            "字",
            "a few words",
            "\n\n",
            "one\ntwo\n",
            "aaaaaaaaaaaaaaaaaa",
        ];
        with_fonts(|fonts| {
            let mut random = Random(3);
            for width in [60.0, 200.0, 900.0] {
                let mut text = texts().join("\n");
                let shape = shape(FontId::monospace(12.0), width);
                let mut rows = Rows::new(fonts, shape, &text);
                for step in 0..400 {
                    let from = text.floor_char_boundary(random.next(text.len() + 1));
                    let most = [1, 4, 100][random.next(3)];
                    let to = text.ceil_char_boundary(from + random.next(most));
                    let new = news[random.next(news.len())];
                    let seen = random.next(rows.count());
                    rows.see(fonts, &text, seen..seen + random.next(20));
                    text.replace_range(from..to, new);
                    rows.changed(fonts, &text, from..to, new.len());
                    if step % 20 == 0 {
                        compare(fonts, &mut rows, &text);
                    }
                    // What is still laid out belongs to these rows.
                    for range in rows.real.clone() {
                        let mut at = rows.beginning_of(range.start).byte;
                        for row in range {
                            let glyphs = rows.galley.rows[row].glyphs.iter();
                            let shown: String = glyphs.map(|glyph| glyph.chr).collect();
                            assert!(text[at..].starts_with(&shown));
                            at += rows.length(row).1;
                        }
                    }
                }
                // Nothing is left.
                let end = text.len();
                rows.changed(fonts, "", 0..end, 0);
                compare(fonts, &mut rows, "");
            }
        });
    }

    #[test]
    fn lines_can_be_very_long() {
        with_fonts(|fonts| {
            let mut text = "some words and_a_long_one 字字字字 ".repeat(5000);
            let shape = shape(FontId::monospace(12.0), 500.0);
            let mut rows = Rows::new(fonts, shape.clone(), &text);
            let check = |rows: &Rows, text: &str| {
                assert_eq!(rows.bytes(0..rows.count()).sum::<usize>(), text.len());
                let chars = all(rows).iter().map(|row| row.0).sum::<usize>();
                assert_eq!(chars, text.chars().count());
            };
            check(&rows, &text);
            compare(fonts, &mut rows, &text);
            // Only a part of it is looked at again.
            let start = Instant::now();
            for at in 0..100 {
                let at = text.floor_char_boundary(at * 1700);
                text.insert_str(at, "new ");
                rows.changed(fonts, &text, at..at, 4);
                check(&rows, &text);
            }
            let once = start.elapsed() / 100;
            let other = Rows::new(fonts, shape, &text);
            assert_eq!(rows.count(), other.count());
            assert!(once.as_millis() < 100, "{once:?}");
        });
    }

    #[test]
    fn places_have_a_line_and_a_row() {
        with_fonts(|fonts| {
            let text = "字a\nword word word\n\nend";
            let shape = shape(FontId::monospace(12.0), 50.0);
            let rows = Rows::new(fonts, shape, text);
            // "字a", three rows with one word each, an empty one and the end.
            assert_eq!(rows.count(), 6);
            for (char, (byte, _)) in text.char_indices().enumerate() {
                let place = rows.place_of_char(text, char);
                assert_eq!((place.byte, place.char), (byte, char));
                assert_eq!(rows.place_of_byte(text, byte), place);
                let line = text[..byte].matches('\n').count();
                assert_eq!(place.line, line);
                let start = text[..byte].rfind('\n').map_or(0, |end| end + 1);
                assert_eq!(place.line_byte, start);
                assert_eq!(place.line_char, text[..start].chars().count());
            }
            let end = rows.place_of_char(text, 1000);
            assert_eq!((end.byte, end.row, end.line), (text.len(), 5, 3));
        });
    }

    #[test]
    fn another_size_lays_out_everything_again() {
        with_fonts(|fonts| {
            let text = texts().join("\n");
            let small = shape(FontId::monospace(12.0), 300.0);
            let mut rows = Rows::new(fonts, small.clone(), &text);
            assert!(!rows.update(fonts, &small, &text));
            for other in [
                shape(FontId::monospace(12.0), 200.0),
                shape(FontId::proportional(20.0), 200.0),
            ] {
                assert!(rows.update(fonts, &other, &text));
                compare(fonts, &mut rows, &text);
            }
        });
    }
}
