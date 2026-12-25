//! Texts that are too long to be in memory as a whole.
//!
//! Places in them are counted in bytes of the file. Nobody knows how many rows there are,
//! so everything is found by looking around a place.

use crate::{
    background::Task,
    content::{BLOCK, LONGEST, read_part},
    words::Words,
};
use egui::Context;
use encoding_rs::{
    BIG5, EUC_JP, EUC_KR, Encoding, GB18030, GBK, SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE,
};
use ferro_core::{Location, encoding::detect};
use ferro_vfs::Result;
use memchr::memchr_iter;
use std::{
    borrow::Cow,
    io::Read,
    ops::Range,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

/// How far away the beginning of a line is looked for.
const WINDOW: u64 = 64 << 10;
/// What is searched at once, and what is read after it because a place can end there.
const PART: usize = 1 << 20;
const MORE: usize = 64 << 10;

/// Gives bytes from a place on, if they are here. There are fewer at the end of the file.
pub type Reader<'a> = dyn FnMut(u64, usize) -> Option<Vec<u8>> + 'a;

/// A row of a text, which is a line or a part of a very long one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LongRow {
    pub start: u64,
    /// Where the next one begins.
    pub next: u64,
    /// Whether a line begins here.
    pub is_line: bool,
    data: Vec<u8>,
    pub text: String,
}

impl LongRow {
    /// The part of the row in which something is.
    pub fn part(&self, place: &Range<u64>, encoding: &'static Encoding) -> Range<usize> {
        let at = |place: u64| {
            let count = place.saturating_sub(self.start).min(self.data.len() as u64);
            decode(encoding, &self.data[..count as usize]).len()
        };
        at(place.start)..at(place.end)
    }

    pub fn contains(&self, place: u64) -> bool {
        (self.start..self.next).contains(&place)
    }
}

#[derive(Clone)]
pub struct LongText {
    place: Location,
    pub encoding: &'static Encoding,
    /// After the mark that tells the encoding.
    pub start: u64,
    pub size: u64,
}

impl LongText {
    /// `data` is how the file begins.
    pub fn new(
        place: Location,
        size: u64,
        data: &[u8],
        encoding: Option<&'static Encoding>,
    ) -> Self {
        let (detected, mark) = detect(data);
        Self {
            place,
            encoding: encoding.unwrap_or(detected),
            start: mark as u64,
            size: size.max(mark as u64),
        }
    }

    /// Bytes that belong together.
    fn unit(&self) -> usize {
        match self.is_wide() {
            true => 2,
            false => 1,
        }
    }

    fn is_wide(&self) -> bool {
        self.encoding == UTF_16LE || self.encoding == UTF_16BE
    }

    /// Where lines end. The bytes begin at an even place.
    fn ends<'a>(&self, data: &'a [u8]) -> impl DoubleEndedIterator<Item = usize> + use<'a> {
        let encoding = self.encoding;
        memchr_iter(b'\n', data).filter_map(move |at| {
            if encoding == UTF_16LE {
                (at % 2 == 0 && data.get(at + 1) == Some(&0)).then_some(at)
            } else if encoding == UTF_16BE {
                (at % 2 == 1 && data[at - 1] == 0).then(|| at - 1)
            } else {
                Some(at)
            }
        })
    }

    fn count_ends(&self, data: &[u8]) -> u64 {
        let count = match self.is_wide() {
            true => self.ends(data).count(),
            false => memchr_iter(b'\n', data).count(),
        };
        count as u64
    }

    /// The length of the first character.
    fn step(&self, data: &[u8]) -> usize {
        let first = data[0];
        let length = if self.is_wide() {
            let high = if self.encoding == UTF_16LE { 1 } else { 0 };
            let is_pair = data.get(high).is_some_and(|byte| byte & 0xfc == 0xd8);
            if is_pair { 4 } else { 2 }
        } else if first < 0x80 || self.encoding.is_single_byte() {
            1
        } else if self.encoding == UTF_8 {
            let length = match first {
                0xf0.. => 4,
                0xe0.. => 3,
                0xc0.. => 2,
                _ => 1,
            };
            let others = data[1..].iter().take(length - 1);
            1 + others.take_while(|byte| is_inner(**byte)).count()
        } else if self.encoding == SHIFT_JIS {
            match first {
                0xa0..=0xdf => 1,
                _ => 2,
            }
        } else if self.encoding == GB18030 || self.encoding == GBK {
            let is_long = matches!(data.get(1), Some(0x30..=0x39));
            if is_long { 4 } else { 2 }
        } else if self.encoding == EUC_JP && first == 0x8f {
            3
        } else if [BIG5, EUC_KR, EUC_JP].contains(&self.encoding) {
            2
        } else {
            1
        };
        length.min(data.len())
    }

    /// The last place up to `at` where a character begins, if the bytes begin with one.
    fn walk(&self, data: &[u8], at: usize) -> usize {
        let mut place = 0;
        while place < at {
            let next = place + self.step(&data[place..]);
            if next > at {
                break;
            }
            place = next;
        }
        place
    }

    /// The same if nobody knows with what the bytes begin.
    fn boundary(&self, data: &[u8], at: usize) -> usize {
        let at = at.min(data.len());
        if self.is_wide() {
            let low = if self.encoding == UTF_16LE { 1 } else { 0 };
            let is_inside = data.get(at + low).is_some_and(|byte| byte & 0xfc == 0xdc);
            return if is_inside { at.saturating_sub(2) } else { at };
        }
        if self.encoding.is_single_byte() {
            return at;
        }
        if self.encoding == UTF_8 {
            let mut place = at;
            while place > at.saturating_sub(3) && data.get(place).is_some_and(|b| is_inner(*b)) {
                place -= 1;
            }
            return place;
        }
        // Such bytes are never a part of another character.
        let sure = data[..at].iter().rposition(|byte| *byte < 0x30);
        let sure = sure.map_or(0, |place| place + 1);
        sure + self.walk(&data[sure..], at - sure)
    }

    /// Cuts the first row off. Returns its length, where the next one begins, and whether a
    /// line ends between them.
    fn cut(&self, data: &[u8]) -> (usize, usize, bool) {
        let unit = self.unit();
        let near = &data[..data.len().min(LONGEST + 2 * unit)];
        if let Some(end) = self.ends(near).next() {
            let length = match self.is_return(&data[..end]) {
                true => end - unit,
                false => end,
            };
            if length <= LONGEST {
                return (length, end + unit, true);
            }
        }
        let length = self.walk(data, data.len().min(LONGEST)).max(1);
        (length, length, false)
    }

    /// Whether the last character is a carriage return.
    fn is_return(&self, data: &[u8]) -> bool {
        match data {
            [.., low, high] if self.encoding == UTF_16LE => [*low, *high] == [b'\r', 0],
            [.., high, low] if self.encoding == UTF_16BE => [*high, *low] == [0, b'\r'],
            _ => !self.is_wide() && data.last() == Some(&b'\r'),
        }
    }

    /// The rows from one on that begins at `from`. There are fewer at the end of the file.
    /// `None` means that the bytes are not here yet, also in what follows.
    pub fn rows(&self, from: u64, count: usize, read: &mut Reader) -> Option<Vec<LongRow>> {
        let unit = self.unit();
        let mut is_line = from <= self.start || {
            let before = read(from - unit as u64, unit)?;
            self.ends(&before).next().is_some()
        };
        let mut rows = Vec::new();
        let mut at = from;
        while rows.len() < count {
            let data = read(at, WINDOW as usize)?;
            let is_over = (data.len() as u64) < WINDOW || at + WINDOW >= self.size;
            let mut position = 0;
            while rows.len() < count {
                let rest = &data[position..];
                if !is_over && rest.len() < LONGEST + 8 {
                    break;
                }
                // There is an empty row after the last end of a line.
                if rest.is_empty() && !is_line {
                    return Some(rows);
                }
                let (length, next, is_end) = match rest.is_empty() {
                    true => (0, 0, false),
                    false => self.cut(rest),
                };
                let start = at + position as u64;
                rows.push(LongRow {
                    start,
                    next: start + next as u64,
                    is_line,
                    data: rest[..length].to_vec(),
                    text: decode(self.encoding, &rest[..length]).into_owned(),
                });
                position += next;
                is_line = is_end;
            }
            at += position as u64;
        }
        Some(rows)
    }

    /// Where the row begins that is `count` rows before the one that begins at `at`.
    pub fn before(&self, at: u64, count: usize, read: &mut Reader) -> Option<u64> {
        let (mut at, mut left) = (at.min(self.size), count);
        while left > 0 && at > self.start {
            let (from, data) = self.window(at, read)?;
            let mut first = self.ends(&data).next().map(|end| end + self.unit());
            if from == self.start {
                first = Some(0);
            }
            let Some(first) = first.filter(|first| *first < data.len()) else {
                // This is somewhere in a very long line.
                let back = left.saturating_mul(LONGEST).min(data.len());
                left -= back.div_ceil(LONGEST).min(left);
                at = from + self.boundary(&data, data.len() - back) as u64;
                continue;
            };
            let mut starts = Vec::new();
            let mut position = first;
            while position < data.len() {
                starts.push(position);
                position += self.cut(&data[position..]).1;
            }
            if let Some(index) = starts.len().checked_sub(left) {
                return Some(from + starts[index] as u64);
            }
            left -= starts.len();
            at = from + first as u64;
        }
        Some(at)
    }

    /// Where the row begins in which a place is.
    pub fn row_at(&self, place: u64, read: &mut Reader) -> Option<u64> {
        let place = self.clamp(place);
        let from = place.saturating_sub(WINDOW).max(self.start);
        // What comes after the place tells where its row ends.
        let data = read(from, (place - from) as usize + LONGEST + 8)?;
        // The place can be inside of a character.
        let place = self.boundary(&data, (place - from) as usize);
        let Some(mut row) = self.line_in(from, &data[..place]) else {
            return Some(from + place as u64);
        };
        while row < place {
            let next = row + self.cut(&data[row..]).1;
            if next > place {
                break;
            }
            row = next;
        }
        Some(from + row as u64)
    }

    /// The place of a byte in the text of a row.
    pub fn place_in(&self, row: &LongRow, at: usize) -> u64 {
        let piece = Piece {
            form: self,
            data: &row.data,
            text: Cow::Borrowed(&row.text),
            is_same: row.data == row.text.as_bytes(),
        };
        row.start + piece.data_at(at) as u64
    }

    /// The line with a place, with what ends it. Very long ones are not looked at as a whole.
    pub fn line_at(&self, place: u64, read: &mut Reader) -> Option<Range<u64>> {
        let place = self.clamp(place);
        let (from, before) = self.window(place, read)?;
        let start = self.line_in(from, &before);
        let start = start.unwrap_or_else(|| self.boundary(&before, before.len().min(4)));
        let after = read(place, WINDOW as usize)?;
        let end = self.ends(&after).next().map(|end| end + self.unit());
        let is_over = (after.len() as u64) < WINDOW;
        let end = end.unwrap_or_else(|| match is_over {
            true => after.len(),
            false => self.boundary(&after, after.len().saturating_sub(4)),
        });
        Some(from + start as u64..place + end as u64)
    }

    /// The text between two places, which can take a while.
    pub fn text(&self, part: Range<u64>, stop: &dyn Fn() -> bool) -> Result<String> {
        let data = read_part(&self.place, part, stop)?;
        Ok(self.decode(&data).into_owned())
    }

    pub fn decode<'a>(&self, data: &'a [u8]) -> Cow<'a, str> {
        decode(self.encoding, data)
    }

    fn clamp(&self, place: u64) -> u64 {
        let place = place.clamp(self.start, self.size) - self.start;
        self.start + place - place % self.unit() as u64
    }

    /// Bytes before a place, and where they begin.
    fn window(&self, at: u64, read: &mut Reader) -> Option<(u64, Vec<u8>)> {
        let from = at.saturating_sub(WINDOW).max(self.start);
        Some((from, read(from, (at - from) as usize)?))
    }

    /// The last beginning of a line in a window.
    fn line_in(&self, from: u64, data: &[u8]) -> Option<usize> {
        let end = self.ends(data).next_back().map(|end| end + self.unit());
        end.or((from == self.start).then_some(0))
    }

    /// The next place with words from `from` on, or the last one before it. Goes on at the
    /// other end of the file.
    pub fn seek(
        &self,
        words: &Words,
        from: u64,
        backwards: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Range<u64>>> {
        let from = self.clamp(from);
        let (before, after) = (self.start..from, from..self.size);
        if backwards {
            let found = self.last(words, before, stop)?;
            return found.map_or_else(|| self.last(words, after, stop), |found| Ok(Some(found)));
        }
        let found = self.first(words, after, stop)?;
        found.map_or_else(|| self.first(words, before, stop), |found| Ok(Some(found)))
    }

    /// Where to begin to read so that expressions know what is before a place.
    fn context(&self, place: u64) -> Result<u64> {
        let from = place.saturating_sub(WINDOW).max(self.start);
        let mut data = Vec::new();
        let stream = self.place.fs.open_read(&self.place.path, from)?;
        stream.take(place - from).read_to_end(&mut data)?;
        let place = self.line_in(from, &data);
        let place = place.unwrap_or_else(|| self.boundary(&data, data.len()));
        Ok(from + place as u64)
    }

    fn first(
        &self,
        words: &Words,
        part: Range<u64>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Range<u64>>> {
        if part.is_empty() {
            return Ok(None);
        }
        let mut at = self.context(part.start)?;
        let mut stream = self.place.fs.open_read(&self.place.path, at)?;
        let mut data = Vec::new();
        while at < part.end && !stop() {
            let missing = (PART + MORE - data.len()) as u64;
            let count = stream.by_ref().take(missing).read_to_end(&mut data)?;
            let is_over = (count as u64) < missing;
            let next = match is_over {
                true => data.len(),
                false => self.last_line(&data[..PART]),
            };
            let piece = Piece::new(self, &data, is_over);
            let begins = part.start.max(at)..part.end.min(at + next as u64);
            let within = piece.text_at((begins.start - at) as usize)
                ..piece.text_at(begins.end.saturating_sub(at) as usize);
            if let Some(found) = words.first(&piece.text, within) {
                return Ok(Some(piece.place(at, found)));
            }
            if is_over {
                break;
            }
            drop(piece);
            data.drain(..next);
            at += next as u64;
        }
        Ok(None)
    }

    fn last(
        &self,
        words: &Words,
        part: Range<u64>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Range<u64>>> {
        let mut end = part.end;
        while end > part.start && !stop() {
            let from = end.saturating_sub(PART as u64).max(part.start);
            let at = self.context(from)?;
            let mut data = Vec::new();
            let stream = self.place.fs.open_read(&self.place.path, at)?;
            let wanted = end - at + MORE as u64;
            stream.take(wanted).read_to_end(&mut data)?;
            let piece = Piece::new(self, &data, (data.len() as u64) < wanted);
            let within = piece.text_at((from - at) as usize)..piece.text_at((end - at) as usize);
            if let Some(found) = words.last(&piece.text, within) {
                return Ok(Some(piece.place(at, found)));
            }
            end = from;
        }
        Ok(None)
    }

    /// Where the last line begins in some bytes, or a character if they have only one line.
    fn last_line(&self, data: &[u8]) -> usize {
        let end = self.ends(data).next_back().map(|end| end + self.unit());
        end.unwrap_or_else(|| self.boundary(data, data.len()))
    }

    /// The bytes of a line, once enough of them are counted. A number that is too large
    /// leads to the last one.
    pub fn line(
        &self,
        number: u64,
        counts: &Counts,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Range<u64>>> {
        // So many ends of lines are before it.
        let mut wanted = number.max(1) - 1;
        let from = loop {
            if stop() {
                return Ok(None);
            }
            let counted = counts.known();
            if let Some(total) = counted.total {
                wanted = wanted.min(total - 1);
            }
            let before = &counted.before;
            if before.last().is_some_and(|before| *before >= wanted) || counted.total.is_some() {
                let next = before.partition_point(|before| *before < wanted);
                let block = next.saturating_sub(1);
                wanted -= before[block];
                break block as u64 * BLOCK;
            }
            drop(counted);
            std::thread::sleep(Duration::from_millis(20));
        };
        let mut data = Vec::new();
        let stream = self.place.fs.open_read(&self.place.path, from)?;
        // The next line can end in the next block.
        stream.take(BLOCK + WINDOW).read_to_end(&mut data)?;
        let ends: Vec<_> = self.ends(&data).take(wanted as usize + 1).collect();
        let line = match wanted as usize {
            0 => self.start as usize,
            wanted => ends.get(wanted - 1).map_or(0, |end| end + self.unit()),
        };
        let end = ends.get(wanted as usize).copied().unwrap_or(data.len());
        let (start, end) = (from + line as u64, from + end as u64);
        // Something has to be there to show where it is.
        Ok(Some(start..end.max(start + 1)))
    }

    /// The number of the line in which a place is, if so much is counted.
    pub fn number(&self, place: u64, counts: &Counts, read: &mut Reader) -> Option<u64> {
        let block = place / BLOCK;
        let before = *counts.known().before.get(block as usize)?;
        let from = block * BLOCK;
        let data = read(from, (place - from) as usize)?;
        Some(before + self.count_ends(&data) + 1)
    }
}

/// Whether a byte cannot be the first one of a character in UTF-8.
fn is_inner(byte: u8) -> bool {
    byte & 0xc0 == 0x80
}

fn decode<'a>(encoding: &'static Encoding, data: &'a [u8]) -> Cow<'a, str> {
    encoding.decode_without_bom_handling(data).0
}

/// A part of a file as text.
struct Piece<'a> {
    form: &'a LongText,
    data: &'a [u8],
    text: Cow<'a, str>,
    /// Whether every byte of the file is one of the text.
    is_same: bool,
}

impl<'a> Piece<'a> {
    fn new(form: &'a LongText, data: &'a [u8], is_over: bool) -> Self {
        let end = match is_over {
            true => data.len(),
            false => form.boundary(data, data.len().saturating_sub(4)),
        };
        let text = decode(form.encoding, &data[..end]);
        Self {
            form,
            data: &data[..end],
            is_same: matches!(text, Cow::Borrowed(_)),
            text,
        }
    }

    /// Where a place in the file is in the text.
    fn text_at(&self, at: usize) -> usize {
        let at = at.min(self.data.len());
        match self.is_same {
            true => self.text.floor_char_boundary(at),
            false => decode(self.form.encoding, &self.data[..at]).len(),
        }
    }

    /// Where a place in the text is in the file, which begins at `start` here.
    fn place(&self, start: u64, found: Range<usize>) -> Range<u64> {
        let at = |place| start + self.data_at(place) as u64;
        at(found.start)..at(found.end)
    }

    fn data_at(&self, place: usize) -> usize {
        if self.is_same {
            return place;
        }
        let before = &self.text[..place];
        let lines = memchr_iter(b'\n', before.as_bytes()).count();
        let line = lines
            .checked_sub(1)
            .and_then(|index| self.form.ends(self.data).nth(index));
        let mut data = line.map_or(0, |end| end + self.form.unit());
        let mut text = before.rfind('\n').map_or(0, |end| end + 1);
        while text < place && data < self.data.len() {
            let length = self.form.step(&self.data[data..]);
            text += decode(self.form.encoding, &self.data[data..data + length]).len();
            data += length;
        }
        data
    }
}

#[derive(Default)]
struct Counted {
    /// How many lines end before each block of the file.
    before: Vec<u64>,
    /// How many there are, as soon as this is known.
    total: Option<u64>,
}

/// How many lines there are before the blocks of a file.
#[derive(Clone, Default)]
pub struct Counts(Arc<Mutex<Counted>>);

impl Counts {
    fn known(&self) -> MutexGuard<'_, Counted> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the whole file.
    pub fn count(&self, text: &LongText, stop: &dyn Fn() -> bool) -> Result<()> {
        let mut stream = text.place.fs.open_read(&text.place.path, 0)?;
        let mut data = Vec::with_capacity(BLOCK as usize);
        let mut lines = 0;
        while !stop() {
            self.known().before.push(lines);
            data.clear();
            stream.by_ref().take(BLOCK).read_to_end(&mut data)?;
            lines += text.count_ends(&data);
            if (data.len() as u64) < BLOCK {
                self.known().total = Some(lines + 1);
                break;
            }
        }
        Ok(())
    }

    pub fn total(&self) -> Option<u64> {
        self.known().total
    }

    /// How many bytes were read.
    pub fn done(&self) -> u64 {
        (self.known().before.len() as u64).saturating_sub(1) * BLOCK
    }
}

/// Counts lines in the background.
pub struct Counting {
    pub counts: Counts,
    task: Option<Task<()>>,
}

impl Counting {
    pub fn start(text: &LongText, context: &Context) -> Self {
        let counts = Counts::default();
        let (seen, text) = (counts.clone(), text.clone());
        let task = Task::start_with(context, move |wish| seen.count(&text, &|| wish.is_gone()));
        Self {
            counts,
            task: Some(task),
        }
    }

    /// Looks whether it is over. If something goes wrong, there are just no numbers.
    pub fn poll(&mut self) {
        self.task.take_if(|task| task.poll().is_some());
    }

    pub fn is_going_on(&self) -> bool {
        self.task.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{Text, encode};
    use encoding_rs::WINDOWS_1252;
    use ferro_vfs::LocalFs;
    use std::fs;

    struct Long {
        _folder: tempfile::TempDir,
        text: LongText,
    }

    impl Long {
        fn new(data: &[u8], encoding: Option<&'static Encoding>) -> Self {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("long");
            fs::write(&path, data).unwrap();
            let place = Location::new(Arc::new(LocalFs), LocalFs::from_native(&path));
            Self {
                text: LongText::new(place, data.len() as u64, data, encoding),
                _folder: folder,
            }
        }

        fn read(&self) -> impl FnMut(u64, usize) -> Option<Vec<u8>> {
            let place = self.text.place.clone();
            move |from, count| {
                let mut data = Vec::new();
                let stream = place.fs.open_read(&place.path, from).unwrap();
                stream.take(count as u64).read_to_end(&mut data).unwrap();
                Some(data)
            }
        }

        fn rows(&self, from: u64, count: usize) -> Vec<LongRow> {
            self.text.rows(from, count, &mut self.read()).unwrap()
        }

        fn seek(&self, words: &str, from: u64, backwards: bool) -> Option<Range<u64>> {
            let words = Words::new(words, false, true).unwrap();
            self.text.seek(&words, from, backwards, &|| false).unwrap()
        }

        fn counts(&self) -> Counts {
            let counts = Counts::default();
            counts.count(&self.text, &|| false).unwrap();
            counts
        }
    }

    /// Lines of all lengths, some of them longer than a window.
    fn sample() -> String {
        let mut text = String::from("一、first line\r\n\n");
        for (number, length) in [3, 999, 1000, 1001, 3500, 90_000, 0, 1, 150_000, 40]
            .iter()
            .enumerate()
        {
            let words = format!("{number} 中文字 and é, ");
            let line: String = words.chars().cycle().take(*length).collect();
            text += &line;
            text += if number % 3 == 0 { "\r\n" } else { "\n" };
        }
        text + "the end"
    }

    const ENCODINGS: [&Encoding; 6] = [UTF_8, UTF_16LE, UTF_16BE, GB18030, BIG5, SHIFT_JIS];

    fn encoded(text: &str, encoding: &'static Encoding) -> Vec<u8> {
        match encoding == BIG5 || encoding == SHIFT_JIS {
            true => encode(&text.replace('é', "e"), encoding).unwrap(),
            false => encode(text, encoding).unwrap(),
        }
    }

    #[test]
    fn rows_are_those_of_short_texts() {
        for encoding in ENCODINGS {
            let data = encoded(&sample(), encoding);
            let long = Long::new(&data, Some(encoding));
            let short = Text::new(data, true, Some(encoding));
            let rows = long.rows(0, usize::MAX);
            let whole: String = rows.iter().map(|row| &*row.text).collect();
            let expected: String = (0..short.rows.len()).map(|row| short.row(row)).collect();
            assert!(whole == expected, "{}", encoding.name());
            let lines = rows.iter().filter(|row| row.is_line).count();
            assert_eq!(lines, 13);
            assert_eq!(long.counts().total(), Some(13));
            assert!(rows.iter().all(|row| row.data.len() <= LONGEST));
        }
    }

    #[test]
    fn rows_are_found_from_every_place() {
        for encoding in ENCODINGS {
            let long = Long::new(&encoded(&sample(), encoding), Some(encoding));
            let rows = long.rows(0, usize::MAX);
            let read = &mut long.read();
            // From the beginning of a line, all rows can be counted back.
            for (index, row) in rows.iter().enumerate() {
                let line = rows[..=index].iter().rposition(|row| row.is_line).unwrap();
                let lines = rows[..=line].iter().rev().skip(1);
                for (count, before) in lines.enumerate().take(20) {
                    let row = rows
                        .iter()
                        .rposition(|row| row.is_line && row.start <= before.start);
                    if rows[line].start - rows[row.unwrap()].start <= WINDOW {
                        let found = long.text.before(rows[line].start, count + 1, read);
                        assert_eq!(found, Some(before.start), "{}", encoding.name());
                    }
                }
                if row.start - rows[line].start < WINDOW / 2 {
                    assert_eq!(long.text.row_at(row.start, read), Some(row.start));
                    let inside = row.start + row.data.len() as u64 / 2;
                    assert_eq!(long.text.row_at(inside, read), Some(row.start));
                }
            }
            // Anywhere else, at least no character is cut.
            let mut at = long.text.size;
            while at > 0 {
                let before = long.text.before(at, 1, read).unwrap();
                assert!(before < at);
                at = before;
                for place in [at, at + 1, at + 2] {
                    let row = long.text.row_at(place, read).unwrap();
                    assert!(row <= place);
                    let rows = long.text.rows(row, 2, read).unwrap();
                    assert!(rows.iter().all(|row| !row.text.contains('\u{fffd}')));
                }
            }
            assert_eq!(long.text.before(long.text.size, usize::MAX, read), Some(0));
        }
    }

    #[test]
    fn places_in_rows_lead_to_the_same_text() {
        for encoding in ENCODINGS {
            let long = Long::new(&encoded(&sample(), encoding), Some(encoding));
            let rows = long.rows(0, 40);
            for row in &rows {
                for (at, _) in row.text.char_indices().step_by(7) {
                    let place = long.text.place_in(row, at);
                    assert_eq!(row.part(&(row.start..place), encoding), 0..at);
                }
                assert!(long.text.place_in(row, row.text.len()) <= row.next);
            }
            // From the middle of a row to the middle of another one.
            let (first, last) = (&rows[0], &rows[4]);
            let end = last.text.char_indices().nth(7).unwrap().0;
            let part = long.text.place_in(first, "一、".len())..long.text.place_in(last, end);
            let text = long.text.text(part, &|| false).unwrap();
            let expected = encoded(&sample(), encoding);
            let expected = decode(encoding, &expected).into_owned();
            let at = expected.find("first").unwrap();
            assert!(expected[at..].starts_with(&text), "{}", encoding.name());
            assert!(text.ends_with(&last.text[..end]), "{}", encoding.name());
        }
    }

    #[test]
    fn lines_are_found_from_every_place_in_them() {
        for encoding in ENCODINGS {
            let long = Long::new(&encoded(&sample(), encoding), Some(encoding));
            let rows = long.rows(0, usize::MAX);
            let read = &mut long.read();
            let starts: Vec<_> = rows.iter().filter(|row| row.is_line).collect();
            for pair in starts.windows(2) {
                let (start, end) = (pair[0].start, pair[1].start);
                let inside = rows.iter().filter(|row| (start..end).contains(&row.start));
                for place in inside.map(|row| row.start).step_by(9) {
                    let line = long.text.line_at(place, read).unwrap();
                    if end - start < WINDOW {
                        assert_eq!(line, start..end, "{}", encoding.name());
                    }
                    // What is too long is not cut inside of a character.
                    let text = long.text.text(line, &|| false).unwrap();
                    assert!(!text.contains('\u{fffd}'), "{}", encoding.name());
                }
            }
            let last = starts.last().unwrap().start;
            let line = long.text.line_at(long.text.size, read);
            assert_eq!(line, Some(last..long.text.size));
        }
    }

    #[test]
    fn a_text_that_became_shorter_is_not_copied_in_part() {
        let long = Long::new(b"one two", None);
        assert_eq!(long.text.text(4..7, &|| false).unwrap(), "two");
        assert!(long.text.text(4..8, &|| false).is_err());
        assert!(long.text.text(0..7, &|| true).is_err());
    }

    #[test]
    fn a_mark_is_not_a_part_of_the_text() {
        let mut data = b"\xff\xfe".to_vec();
        data.extend(encode("one\ntwo\n", UTF_16LE).unwrap());
        let long = Long::new(&data, None);
        let texts: Vec<_> = long.rows(2, 9).into_iter().map(|row| row.text).collect();
        assert_eq!(texts, ["one", "two", ""]);
        assert_eq!(long.text.row_at(0, &mut long.read()), Some(2));
        let line = |number| long.text.line(number, &long.counts(), &|| false).unwrap();
        assert_eq!(
            [1, 2, 3, 99].map(line),
            [Some(2..8), Some(10..16), Some(18..19), Some(18..19)]
        );
    }

    #[test]
    fn words_are_found_where_parts_meet() {
        for encoding in ENCODINGS {
            // The words are before, at and after the place where the first part ends.
            for shift in [0, 1, 7, 30] {
                let line = "中文 and more\n";
                let length = encoded(line, encoding).len();
                let character = encoded("中", encoding).len() as u64;
                let mut text = line.repeat((PART - 20 * length) / length);
                text += &"x".repeat(shift);
                text += &"中文Wörter ".replace('ö', "o").repeat(40);
                text += "\nlast";
                let data = encoded(&text, encoding);
                let long = Long::new(&data, Some(encoding));
                let mut places = Vec::new();
                let mut at = 0;
                while let Some(found) = long.seek("文wo[r]ter", at, false).filter(|f| f.start >= at)
                {
                    let piece = &data[found.start as usize..found.end as usize];
                    assert_eq!(decode(encoding, piece), "文Worter");
                    at = found.end;
                    places.push(found);
                }
                assert_eq!(places.len(), 40, "{}", encoding.name());
                let mut at = data.len() as u64;
                for place in places.iter().rev() {
                    let found = long.seek("文wo[r]ter", at, true).unwrap();
                    assert_eq!(&found, place);
                    at = found.start;
                }
                assert_eq!(long.seek("文wo[r]ter", 0, true).as_ref(), places.last());
                assert_eq!(long.seek("missing", 5, true), None);
                assert_eq!(
                    long.seek("^中文 and", character, false).unwrap().start,
                    length as u64
                );
            }
        }
    }

    #[test]
    fn broken_characters_do_no_harm() {
        let mut data = b"good\n\xff\xfe\xe4\xb8 bad \xe4\xb8\xad\n".to_vec();
        data.extend([0x80; 5000]);
        data.extend(b"\nend");
        for encoding in [
            UTF_8,
            WINDOWS_1252,
            BIG5,
            GB18030,
            SHIFT_JIS,
            EUC_JP,
            EUC_KR,
        ] {
            let long = Long::new(&data, Some(encoding));
            assert_eq!(long.seek("end", 0, false), Some(5019..5022));
            assert_eq!(
                long.seek("bad", 9999, true),
                Some(10..13),
                "{}",
                encoding.name()
            );
            let rows = long.rows(0, usize::MAX);
            assert_eq!(rows.last().unwrap().text, "end");
            let size = long.text.size;
            assert_eq!(
                long.text.before(size, usize::MAX, &mut long.read()),
                Some(0)
            );
        }
        let empty = Long::new(b"", None);
        assert_eq!(empty.rows(0, 5).len(), 1);
        assert_eq!(empty.seek("a", 0, false), None);
    }

    /// Only the places with data take space on the drive.
    #[cfg(target_os = "linux")]
    #[test]
    fn files_can_be_larger_than_the_memory() {
        use std::os::unix::fs::FileExt;
        const SIZE: u64 = 5 << 30;
        let mut long = Long::new(b"first\nsecond\n", None);
        let path = long
            .text
            .place
            .fs
            .native_path(&long.text.place.path)
            .unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_len(SIZE).unwrap();
        file.write_all_at("\nin the 中 middle\n".as_bytes(), 3 << 30)
            .unwrap();
        file.write_all_at(b"\nlast", SIZE - 5).unwrap();
        long.text.size = SIZE;
        let counts = long.counts();
        assert_eq!(counts.total(), Some(6));
        let line = |number| long.text.line(number, &counts, &|| false).unwrap().unwrap();
        assert_eq!(line(4).start, (3 << 30) + 1);
        assert_eq!(long.rows(line(4).start, 1)[0].text, "in the 中 middle");
        assert_eq!(line(6), SIZE - 4..SIZE);
        assert_eq!(long.rows(line(6).start, 9).len(), 1);
        let read = &mut long.read();
        assert_eq!(long.text.number((3 << 30) + 4, &counts, read), Some(4));
        assert_eq!(long.text.before(SIZE, 1, read), Some(SIZE - 4));
        let found = long.text.seek(
            &Words::new("中", true, false).unwrap(),
            SIZE,
            true,
            &|| false,
        );
        assert_eq!(found.unwrap().unwrap().start, (3 << 30) + 8);
    }
}
