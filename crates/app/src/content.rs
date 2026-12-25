//! Contents of files: encodings, lines and reading in blocks.

use crate::background::Task;
use egui::Context;
use encoding_rs::{
    BIG5, EUC_KR, Encoding, GB18030, SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1251,
    WINDOWS_1252,
};
use ferro_core::{
    Location,
    encoding::{detect, is_binary},
};
use ferro_vfs::{
    Caps, Entry, ErrorKind, Kind, MetaChange, Result, VfsError, WriteMode, WriteOptions,
};
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    ops::Range,
};

/// Encodings to choose from.
pub static ENCODINGS: &[&Encoding] = &[
    UTF_8,
    UTF_16LE,
    UTF_16BE,
    BIG5,
    GB18030,
    SHIFT_JIS,
    EUC_KR,
    WINDOWS_1252,
    WINDOWS_1251,
];

/// How much is read between two questions whether to go on.
const PIECE: u64 = 256 << 10;

/// Reads a file from the start, but not more than `limit` bytes. Also returns
/// whether that was everything. Fails if `go_on` says no to what is there so far.
pub fn read_start(
    place: &Location,
    limit: u64,
    mut go_on: impl FnMut(&[u8]) -> bool,
) -> Result<(Vec<u8>, bool)> {
    let mut data = Vec::new();
    let mut stream = place.fs.open_read(&place.path, 0)?.take(limit + 1);
    while stream.by_ref().take(PIECE).read_to_end(&mut data)? > 0 {
        if !go_on(&data) {
            return Err(ErrorKind::Cancelled.into());
        }
    }
    let is_complete = data.len() as u64 <= limit;
    data.truncate(limit as usize);
    Ok((data, is_complete))
}

/// Reads a part of a file. Fails if it is not there as a whole, or if `stop` says so.
pub fn read_part(place: &Location, part: Range<u64>, stop: &dyn Fn() -> bool) -> Result<Vec<u8>> {
    let length = part.end - part.start;
    let mut data = Vec::with_capacity(length as usize);
    let mut stream = place.fs.open_read(&place.path, part.start)?.take(length);
    while stream.by_ref().take(PIECE).read_to_end(&mut data)? > 0 {
        if stop() {
            return Err(ErrorKind::Cancelled.into());
        }
    }
    if data.len() as u64 != length {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
    }
    Ok(data)
}

/// Turns text into bytes. Fails if a character does not exist in the encoding.
pub fn encode(text: &str, encoding: &'static Encoding) -> Result<Vec<u8>> {
    // The library follows the web, where nobody writes UTF-16.
    if encoding == UTF_16LE {
        return Ok(text.encode_utf16().flat_map(u16::to_le_bytes).collect());
    }
    if encoding == UTF_16BE {
        return Ok(text.encode_utf16().flat_map(u16::to_be_bytes).collect());
    }
    let (data, _, has_failed) = encoding.encode(text);
    if has_failed {
        Err(VfsError::new(ErrorKind::Unsupported, encoding.name()))
    } else {
        Ok(data.into_owned())
    }
}

/// A row of a text. Long lines are cut into several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Number of the line, starting at 1, if it begins here.
    pub number: Option<u32>,
    range: Range<usize>,
}

/// A text prepared for display.
pub struct Text {
    pub data: Vec<u8>,
    pub encoding: &'static Encoding,
    pub is_complete: bool,
    text: String,
    pub rows: Vec<Row>,
}

impl Text {
    pub fn new(data: Vec<u8>, is_complete: bool, encoding: Option<&'static Encoding>) -> Self {
        let (detected, mark) = detect(&data);
        let encoding = encoding.unwrap_or(detected);
        let (text, _) = encoding.decode_without_bom_handling(&data[mark..]);
        let text = text.into_owned();
        Self {
            rows: rows(&text),
            data,
            encoding,
            is_complete,
            text,
        }
    }

    pub fn row(&self, index: usize) -> &str {
        &self.text[self.rows[index].range.clone()]
    }

    /// The line that a row belongs to, counted from 0, and where in it the row begins.
    pub fn place(&self, index: usize) -> (usize, usize) {
        let rows = self.rows[..=index].iter().rev();
        let first = rows
            .clone()
            .find_map(|row| Some((row.number? as usize - 1, row.range.start)));
        let (line, start) = first.unwrap_or_default();
        (line, self.rows[index].range.start - start)
    }

    pub fn whole(&self) -> &str {
        &self.text
    }

    /// The row with a certain byte of the text.
    pub fn row_at(&self, byte: usize) -> usize {
        let next = self.rows.partition_point(|row| row.range.start <= byte);
        next.saturating_sub(1)
    }

    /// The bytes of the text in a row.
    pub fn range(&self, index: usize) -> Range<usize> {
        self.rows[index].range.clone()
    }

    /// Where the row after this one begins.
    pub fn next(&self, index: usize) -> usize {
        let next = self.rows.get(index + 1);
        next.map_or(self.text.len(), |row| row.range.start)
    }

    /// The line with a certain byte of the text, with what ends it.
    pub fn line_at(&self, byte: usize) -> Range<usize> {
        let start = self.text[..byte].rfind('\n').map_or(0, |end| end + 1);
        let end = self.text[byte..].find('\n');
        start..end.map_or(self.text.len(), |end| byte + end + 1)
    }
}

/// Drawing a very long line at once takes too long.
pub const LONGEST: usize = 1000;

fn rows(text: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut start = 0;
    let mut number = 0;
    for line in text.split('\n') {
        number += 1;
        let next = start + line.len() + 1;
        let end = start + line.strip_suffix('\r').unwrap_or(line).len();
        let mut is_first = true;
        while is_first || start < end {
            let mut cut = end.min(start + LONGEST);
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            rows.push(Row {
                number: is_first.then_some(number),
                range: start..cut,
            });
            start = cut;
            is_first = false;
        }
        start = next;
    }
    rows
}

/// Parts of a file that are fetched when they are needed.
pub struct Blocks {
    place: Location,
    blocks: HashMap<u64, Vec<u8>>,
    loading: HashMap<u64, Task<Vec<u8>>>,
    pub error: Option<VfsError>,
}

pub const BLOCK: u64 = 64 << 10;

impl Blocks {
    pub fn new(place: Location) -> Self {
        Self {
            place,
            blocks: HashMap::new(),
            loading: HashMap::new(),
            error: None,
        }
    }

    /// The bytes from `offset` on, if they are here. Otherwise they are fetched.
    pub fn get(&mut self, offset: u64, length: usize, context: &Context) -> Option<Vec<u8>> {
        let mut data = Vec::with_capacity(length);
        let mut position = offset;
        let end = offset + length as u64;
        while position < end {
            let index = position / BLOCK;
            let Some(block) = self.blocks.get(&index) else {
                self.fetch(index, context);
                return None;
            };
            let from = (position % BLOCK) as usize;
            let to = block.len().min(from + (end - position) as usize);
            if from >= to {
                break;
            }
            data.extend_from_slice(&block[from..to]);
            position += (to - from) as u64;
            if (block.len() as u64) < BLOCK {
                break;
            }
        }
        Some(data)
    }

    pub fn is_loading(&self) -> bool {
        !self.loading.is_empty()
    }

    fn fetch(&mut self, index: u64, context: &Context) {
        if self.error.is_some() || self.loading.contains_key(&index) {
            return;
        }
        // Whoever pulls the scroll bar passes more than they look at.
        if self.loading.len() >= 4 {
            return;
        }
        let place = self.place.clone();
        let task = Task::start(context, move || {
            let mut data = Vec::new();
            let stream = place.fs.open_read(&place.path, index * BLOCK)?;
            stream.take(BLOCK).read_to_end(&mut data)?;
            Ok(data)
        });
        self.loading.insert(index, task);
    }

    pub fn poll(&mut self) {
        let done: Vec<_> = self
            .loading
            .iter()
            .filter_map(|(index, task)| Some((*index, task.poll()?)))
            .collect();
        for (index, result) in done {
            self.loading.remove(&index);
            match result {
                Ok(data) => {
                    if self.blocks.len() >= 64 {
                        self.blocks.clear();
                    }
                    self.blocks.insert(index, data);
                }
                Err(error) => self.error = Some(error),
            }
        }
    }
}

/// How many places a character takes in a font of fixed width, more or less.
pub fn width_of(character: char) -> u64 {
    match character {
        '\t' => 4,
        // Most scripts from here on are written in squares.
        '\u{1100}'.. | '\r' => 2,
        _ => 1,
    }
}

pub fn width(line: &str) -> u64 {
    match line.is_ascii() && !line.contains(['\t', '\r']) {
        true => line.len() as u64,
        false => line.chars().map(width_of).sum(),
    }
}

/// How the lines of a text end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnd {
    Unix,
    Windows,
}

/// A text as the editor needs it, with what is necessary to write it back.
pub struct Document {
    pub text: String,
    pub encoding: &'static Encoding,
    pub line_end: LineEnd,
    has_mark: bool,
}

impl Document {
    /// Fails if writing the text back would change more than the user did.
    pub fn read(data: &[u8]) -> Result<Self> {
        let (document, is_exact) = Self::read_as(data, None);
        if !is_exact || is_binary(data) {
            return Err(ErrorKind::Unsupported.into());
        }
        Ok(document)
    }

    /// Whether the same text gives the same data.
    pub fn is_written_like(&self, other: &Self) -> bool {
        let form = |document: &Self| (document.encoding, document.line_end, document.has_mark);
        form(self) == form(other)
    }

    /// Reads whatever it is as text. Also returns whether writing it back would give the
    /// same data.
    pub fn read_as(data: &[u8], encoding: Option<&'static Encoding>) -> (Self, bool) {
        let (detected, mark) = detect(data);
        let encoding = encoding.unwrap_or(detected);
        let (text, has_failed) = encoding.decode_without_bom_handling(&data[mark..]);
        let windows = text.matches("\r\n").count();
        let all = text.matches('\n').count();
        let line_end = if windows > 0 && windows == all {
            LineEnd::Windows
        } else {
            LineEnd::Unix
        };
        let text = if line_end == LineEnd::Windows {
            text.replace("\r\n", "\n")
        } else {
            text.into_owned()
        };
        let document = Self {
            text,
            encoding,
            line_end,
            has_mark: mark > 0,
        };
        (document, !has_failed)
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        self.write_text(&self.text)
    }

    /// Writes another text in the same way.
    pub fn write_text(&self, text: &str) -> Result<Vec<u8>> {
        let text = match self.line_end {
            LineEnd::Unix => text.to_owned(),
            LineEnd::Windows => text.replace('\n', "\r\n"),
        };
        let text = if self.has_mark {
            format!("\u{feff}{text}")
        } else {
            text
        };
        encode(&text, self.encoding)
    }
}

/// Writes a file so that the old contents survive if something goes wrong.
pub fn replace(place: &Location, entry: &Entry, data: &[u8]) -> Result<()> {
    let (fs, path) = (&place.fs, &place.path);
    let write = |path: &ferro_vfs::VPath, mode| -> Result<()> {
        let mut stream = fs.open_write(path, &WriteOptions::new(mode))?;
        stream.write_all(data)?;
        stream.finish()
    };
    if fs.caps().has(Caps::APPEARS_COMPLETE) {
        let mut options = WriteOptions::new(WriteMode::Overwrite);
        options.meta.mode = entry.mode;
        options.size = Some(data.len() as u64);
        let mut stream = fs.open_write(path, &options)?;
        stream.write_all(data)?;
        return stream.finish();
    }
    let Some(parent) = path.parent().filter(|_| entry.kind == Kind::File) else {
        // Replacing a link would leave the file it leads to as it is.
        return write(path, WriteMode::Overwrite);
    };
    let new = parent.child(&format!(".{}.ferro-new", entry.name));
    let result = match write(&new, WriteMode::Overwrite) {
        Ok(()) => {
            let is_marked = entry.hidden && fs.caps().has(Caps::SET_MARKS);
            let change = MetaChange {
                mode: entry.mode,
                hidden: is_marked.then_some(true),
                ..MetaChange::default()
            };
            // Not everywhere possible, and not worth losing the text.
            let _ = fs.set_meta(&new, &change);
            fs.rename(&new, path, true)
        }
        Err(error) => Err(error),
    };
    if let Err(error) = &result {
        let _ = fs.remove_file(&new);
        // The folder can be protected while the file is not. After any other
        // error, writing to the file itself could destroy it.
        if error.kind == ErrorKind::PermissionDenied {
            return write(path, WriteMode::Overwrite);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_numbered_and_cut() {
        let text = format!("one\r\n\n{}\nlast", "長".repeat(700));
        let text = Text::new(text.into_bytes(), true, None);
        let rows: Vec<_> = (0..text.rows.len())
            .map(|index| (text.rows[index].number, text.row(index).chars().count()))
            .collect();
        let expected = [
            (Some(1), 3),
            (Some(2), 0),
            (Some(3), 333),
            (None, 333),
            (None, 34),
            (Some(4), 4),
        ];
        assert_eq!(rows, expected);
        assert_eq!(text.row(5), "last");
        assert_eq!(Text::new(Vec::new(), true, None).rows.len(), 1);
    }

    #[test]
    fn rows_are_found_by_their_bytes() {
        let text = Text::new("one\r\n\n中文\nlast".into(), true, None);
        let row = |byte| text.row_at(byte);
        assert_eq!(
            [0, 3, 4, 5, 6, 11, 13, 16, 99].map(row),
            [0, 0, 0, 1, 2, 2, 3, 3, 3]
        );
        assert_eq!(&text.whole()[text.range(2)], "中文");
        assert_eq!(Text::new(Vec::new(), true, None).row_at(0), 0);
    }

    #[test]
    fn documents_are_written_back_unchanged() {
        let (big5, ..) = BIG5.encode("這是一份以大五碼儲存的繁體中文文件。\r\n第二行\r\n");
        let samples: [&[u8]; 6] = [
            b"unix\nlines\n",
            b"windows\r\nlines\r\n",
            b"mixed\r\nlines\n",
            b"\xef\xbb\xbfwith mark",
            b"\xff\xfeH\0i\0\n\0",
            &big5,
        ];
        for data in samples {
            let document = Document::read(data).unwrap();
            assert_eq!(document.write().unwrap(), data, "{}", document.text);
        }
        assert_eq!(Document::read(&big5).unwrap().line_end, LineEnd::Windows);
        assert!(Document::read(b"\x7fELF\0\0\0\x01").is_err());
    }

    #[test]
    fn impossible_characters_are_errors() {
        assert!(encode("€", BIG5).is_err() || encode("🦀", BIG5).is_err());
        assert_eq!(encode("é", WINDOWS_1252).unwrap(), [0xe9]);
    }
}
