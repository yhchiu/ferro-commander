//! Contents of files: encodings, lines and reading in blocks.

use crate::background::Task;
use egui::Context;
use encoding_rs::{
    BIG5, EUC_KR, Encoding, GB18030, SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1251,
    WINDOWS_1252,
};
use ferro_core::Location;
use ferro_vfs::{ErrorKind, Result, VfsError};
use std::{collections::HashMap, io::Read, ops::Range};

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

/// Reads a file from the start, but not more than `limit` bytes. Also returns
/// whether that was everything.
pub fn read_start(place: &Location, limit: u64) -> Result<(Vec<u8>, bool)> {
    let mut data = Vec::new();
    let stream = place.fs.open_read(&place.path, 0)?;
    stream.take(limit + 1).read_to_end(&mut data)?;
    let is_complete = data.len() as u64 <= limit;
    data.truncate(limit as usize);
    Ok((data, is_complete))
}

/// Whether the start of a file looks like something else than text.
pub fn is_binary(data: &[u8]) -> bool {
    let start = &data[..data.len().min(8192)];
    start.contains(&0) && detect(start).0 != UTF_16LE && detect(start).0 != UTF_16BE
}

/// Finds out the encoding of a text, and the length of its byte order mark.
pub fn detect(data: &[u8]) -> (&'static Encoding, usize) {
    if let Some((encoding, length)) = Encoding::for_bom(data) {
        return (encoding, length);
    }
    let start = &data[..data.len().min(1 << 16)];
    if let Some(encoding) = utf_16_without_mark(start) {
        return (encoding, 0);
    }
    let is_utf_8 = match std::str::from_utf8(start) {
        Ok(_) => true,
        // The cut may have gone through a character.
        Err(error) => error.error_len().is_none() && start.len() < data.len(),
    };
    if is_utf_8 {
        return (UTF_8, 0);
    }
    let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    detector.feed(start, start.len() == data.len());
    (detector.guess(None, chardetng::Utf8Detection::Allow), 0)
}

/// Western text in UTF-16 has a zero in every other byte.
fn utf_16_without_mark(data: &[u8]) -> Option<&'static Encoding> {
    let zeros = |offset: usize| {
        data.iter()
            .skip(offset)
            .step_by(2)
            .filter(|&&b| b == 0)
            .count()
    };
    let (even, odd, pairs) = (zeros(0), zeros(1), data.len() / 2);
    if pairs < 2 {
        None
    } else if odd * 10 > pairs * 4 && even * 20 < pairs {
        Some(UTF_16LE)
    } else if even * 10 > pairs * 4 && odd * 20 < pairs {
        Some(UTF_16BE)
    } else {
        None
    }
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

    /// The next row with these words, starting after or before `from`, and
    /// going on at the other end.
    pub fn find(&self, words: &str, from: Option<usize>, backwards: bool) -> Option<usize> {
        let words = words.to_lowercase();
        let count = self.rows.len();
        if words.is_empty() || count == 0 {
            return None;
        }
        let first = match (from, backwards) {
            (None, _) => 0,
            (Some(from), false) => from + 1,
            (Some(from), true) => from + count - 1,
        };
        (0..count)
            .map(|step| (first + if backwards { count - step } else { step }) % count)
            .find(|&index| self.row(index).to_lowercase().contains(&words))
    }
}

fn rows(text: &str) -> Vec<Row> {
    /// Drawing a very long line at once takes too long.
    const LONGEST: usize = 1000;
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

const BLOCK: u64 = 64 << 10;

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
        let (encoding, mark) = detect(data);
        let (text, has_failed) = encoding.decode_without_bom_handling(&data[mark..]);
        if has_failed || is_binary(data) {
            return Err(ErrorKind::Unsupported.into());
        }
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
        Ok(Self {
            text,
            encoding,
            line_end,
            has_mark: mark > 0,
        })
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        let text = match self.line_end {
            LineEnd::Unix => self.text.clone(),
            LineEnd::Windows => self.text.replace('\n', "\r\n"),
        };
        let text = if self.has_mark {
            format!("\u{feff}{text}")
        } else {
            text
        };
        encode(&text, self.encoding)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings_are_recognised() {
        assert_eq!(detect(b"plain").0, UTF_8);
        assert_eq!(detect("中文".as_bytes()).0, UTF_8);
        assert_eq!(detect(b"\xef\xbb\xbfx"), (UTF_8, 3));
        assert_eq!(detect(b"\xff\xfex\0"), (UTF_16LE, 2));
        assert_eq!(detect(b"\0H\0e\0l\0l\0o").0, UTF_16BE);
        assert_eq!(detect(b"H\0e\0l\0l\0o\0").0, UTF_16LE);
        let sentence = "這是一份以大五碼儲存的繁體中文文件，用來測試編碼偵測。";
        let (data, ..) = BIG5.encode(sentence);
        assert_eq!(detect(&data).0, BIG5);
        assert!(is_binary(b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x03\0>\0"));
        assert!(!is_binary(b"H\0e\0l\0l\0o\0") && !is_binary(b""));
    }

    #[test]
    fn a_cut_character_is_no_other_encoding() {
        let text = "中".repeat(30_000);
        assert_eq!(detect(text.as_bytes()).0, UTF_8);
    }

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
    fn words_are_found_in_a_circle() {
        let text = Text::new(b"Foo\nbar\nfoo\nbaz".to_vec(), true, None);
        assert_eq!(text.find("FOO", None, false), Some(0));
        assert_eq!(text.find("foo", Some(0), false), Some(2));
        assert_eq!(text.find("foo", Some(2), false), Some(0));
        assert_eq!(text.find("foo", Some(2), true), Some(0));
        assert_eq!(text.find("foo", Some(0), true), Some(2));
        assert_eq!(text.find("nothing", None, false), None);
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
