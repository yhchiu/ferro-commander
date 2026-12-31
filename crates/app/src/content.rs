//! Contents of files: encodings, lines and reading in blocks.

use crate::background::Task;
use egui::Context;
use encoding_rs::{
    BIG5, EUC_KR, Encoding, GB18030, SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1251,
    WINDOWS_1252,
};
use ferro_core::{
    Location, Reading,
    encoding::{detect, is_binary},
};
use ferro_vfs::{
    Caps, Entry, ErrorKind, Kind, MetaChange, Result, VfsError, WriteMode, WriteOptions,
};
use memchr::memchr_iter;
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    mem,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering::Relaxed},
    },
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

/// Reads a file from the start, but not more than `limit` bytes. Also returns whether that
/// was everything. Only the first [`BLOCK`] is read if `is_wanted` says no to it.
pub fn read_start(
    mut file: Reading<'_>,
    limit: u64,
    is_wanted: impl FnOnce(&[u8]) -> bool,
) -> Result<(Vec<u8>, bool)> {
    let mut data = Vec::new();
    // One more byte tells whether there is more.
    let most = limit + 1;
    file.by_ref().take(most.min(BLOCK)).read_to_end(&mut data)?;
    if !is_wanted(&data) {
        return Ok((data, false));
    }
    if most > BLOCK {
        file.take(most - BLOCK).read_to_end(&mut data)?;
    }
    let is_complete = data.len() as u64 <= limit;
    data.truncate(limit as usize);
    Ok((data, is_complete))
}

/// Reads a part of a file. Fails if it is not there as a whole, or if `stop` says so.
pub fn read_part(place: &Location, part: Range<u64>, stop: &dyn Fn() -> bool) -> Result<Vec<u8>> {
    let length = part.end - part.start;
    let mut data = Vec::with_capacity(length as usize);
    let file = place.read_until(part.start, stop)?;
    file.take(length).read_to_end(&mut data)?;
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

/// Texts with more lines than this need far more memory than the file has.
const MANY: usize = 1_000_000;

/// Whether a text should be read in parts, although it is not long.
pub fn has_many_lines(data: &[u8]) -> bool {
    memchr_iter(b'\n', data).nth(MANY).is_some()
}

/// Drawing a very long line at once takes too long.
pub const LONGEST: usize = 1000;

/// The rows of a text. Long lines are cut into several.
struct Rows {
    /// Where they begin.
    starts: Vec<u32>,
    /// How many lines begin before some of them.
    lines: Vec<u32>,
}

impl Rows {
    /// So many rows have one number of a line.
    const EACH: usize = 256;

    fn new(text: &str) -> Self {
        let mut starts = Vec::new();
        let mut lines = Vec::new();
        let mut start = 0;
        for (number, line) in text.split('\n').enumerate() {
            let next = start + line.len() + 1;
            let end = start + line.strip_suffix('\r').unwrap_or(line).len();
            let mut is_first = true;
            while is_first || start < end {
                if starts.len() % Self::EACH == 0 {
                    lines.push(number as u32 + u32::from(!is_first));
                }
                starts.push(start as u32);
                start = text.floor_char_boundary(end.min(start + LONGEST));
                is_first = false;
            }
            start = next;
        }
        starts.shrink_to_fit();
        Self { starts, lines }
    }

    fn start(&self, index: usize) -> usize {
        self.starts[index] as usize
    }
}

/// A text prepared for display. It cannot be longer than 4 GB.
pub struct Text {
    pub data: Vec<u8>,
    pub encoding: &'static Encoding,
    pub is_complete: bool,
    text: String,
    rows: Rows,
}

impl Text {
    pub fn new(data: Vec<u8>, is_complete: bool, encoding: Option<&'static Encoding>) -> Self {
        let (detected, mark) = detect(&data);
        let encoding = encoding.unwrap_or(detected);
        let (text, _) = encoding.decode_without_bom_handling(&data[mark..]);
        let text = text.into_owned();
        Self {
            rows: Rows::new(&text),
            data,
            encoding,
            is_complete,
            text,
        }
    }

    /// How many rows there are.
    pub fn count(&self) -> usize {
        self.rows.starts.len()
    }

    /// How many lines there are.
    pub fn lines(&self) -> u32 {
        self.lines_to(self.count() - 1)
    }

    pub fn row(&self, index: usize) -> &str {
        &self.text[self.range(index)]
    }

    /// Whether a line begins with this row.
    fn is_first(&self, index: usize) -> bool {
        let start = self.rows.start(index);
        start == 0 || self.text.as_bytes()[start - 1] == b'\n'
    }

    /// How many lines begin with this row and those before.
    fn lines_to(&self, index: usize) -> u32 {
        let block = index / Rows::EACH;
        let rows = block * Rows::EACH..=index;
        let count = rows.filter(|&index| self.is_first(index)).count();
        self.rows.lines[block] + count as u32
    }

    /// The number of the line that begins with this row, starting at 1.
    pub fn number(&self, index: usize) -> Option<u32> {
        self.is_first(index).then(|| self.lines_to(index))
    }

    /// The row with which a line begins, or else the last line.
    pub fn row_of_line(&self, number: u32) -> usize {
        let number = number.clamp(1, self.lines());
        let block = self.rows.lines.partition_point(|&lines| lines < number) - 1;
        let start = block * Rows::EACH;
        let mut lines = self.rows.lines[block];
        let is_it = |&index: &usize| {
            lines += u32::from(self.is_first(index));
            lines == number
        };
        // The next one begins before the next number.
        (start..self.count()).find(is_it).unwrap_or(0)
    }

    /// The line that a row belongs to, counted from 0, and where in it the row begins.
    pub fn place(&self, index: usize) -> (usize, usize) {
        let mut rows = (0..=index).rev();
        let first = rows.find(|&index| self.is_first(index)).unwrap_or(0);
        let line = self.lines_to(index) as usize - 1;
        (line, self.rows.start(index) - self.rows.start(first))
    }

    pub fn whole(&self) -> &str {
        &self.text
    }

    /// The row with a certain byte of the text.
    pub fn row_at(&self, byte: usize) -> usize {
        let starts = &self.rows.starts;
        let next = starts.partition_point(|&start| start as usize <= byte);
        next.saturating_sub(1)
    }

    /// The bytes of the text in a row, without what ends the line.
    pub fn range(&self, index: usize) -> Range<usize> {
        let (start, next) = (self.rows.start(index), self.next(index));
        let row = &self.text[start..next];
        let line = row.strip_suffix('\n');
        let is_end = line.is_some() || index + 1 == self.count();
        let line = line.unwrap_or(row);
        let line = match is_end {
            true => line.strip_suffix('\r').unwrap_or(line),
            false => line,
        };
        start..start + line.len()
    }

    /// Where the row after this one begins.
    pub fn next(&self, index: usize) -> usize {
        let next = self.rows.starts.get(index + 1);
        next.map_or(self.text.len(), |&start| start as usize)
    }

    /// The line with a certain byte of the text, with what ends it.
    pub fn line_at(&self, byte: usize) -> Range<usize> {
        let start = self.text[..byte].rfind('\n').map_or(0, |end| end + 1);
        let end = self.text[byte..].find('\n');
        start..end.map_or(self.text.len(), |end| byte + end + 1)
    }
}

/// How far somebody is on the way to a place in a packed file, in percent.
#[derive(Clone)]
pub struct Way(Arc<AtomicU8>);

impl Default for Way {
    fn default() -> Self {
        Self(Arc::new(AtomicU8::new(Self::UNKNOWN)))
    }
}

impl Way {
    const UNKNOWN: u8 = u8::MAX;

    /// Remembers how far it is, and shows it.
    pub fn telling(&self, context: &Context) -> impl Fn(u64, u64) + use<> {
        let (way, context) = (self.clone(), context.clone());
        move |done, all| {
            let percent = done.min(all) as f64 / all.max(1) as f64 * 100.0;
            if way.0.swap(percent as u8, Relaxed) != percent as u8 {
                context.request_repaint();
            }
        }
    }

    pub fn percent(&self) -> Option<u8> {
        Some(self.0.load(Relaxed)).filter(|percent| *percent != Self::UNKNOWN)
    }
}

struct Loading {
    task: Task<Vec<u8>>,
    way: Way,
    /// Whether somebody wants to have it since the last frame.
    is_wanted: bool,
}

/// Parts of a file that are fetched when they are needed. What nobody asks for in a frame
/// is not fetched any further.
pub struct Blocks {
    place: Location,
    blocks: HashMap<u64, Vec<u8>>,
    loading: HashMap<u64, Loading>,
    /// How many can be fetched at the same time.
    most: usize,
    /// Everybody who reads has a copy, also those that are going to stop.
    readers: Arc<()>,
    pub error: Option<VfsError>,
}

pub const BLOCK: u64 = 64 << 10;

impl Blocks {
    pub fn new(place: Location, entry: &Entry) -> Self {
        Self {
            // Each one goes through all that comes before it, so the next one begins where
            // the last one has ended.
            most: if place.can_jump(entry) { 4 } else { 1 },
            place,
            blocks: HashMap::new(),
            loading: HashMap::new(),
            readers: Arc::default(),
            error: None,
        }
    }

    /// Adds the start of the file, which somebody has read already. It has the length of a
    /// block at least, or is all there is.
    pub fn insert_start(&mut self, start: &[u8]) {
        let start = &start[..start.len().min(BLOCK as usize)];
        self.blocks.insert(0, start.to_vec());
    }

    /// The bytes from `offset` on, if they are here. Otherwise they are fetched.
    pub fn get(&mut self, offset: u64, length: usize, context: &Context) -> Option<Vec<u8>> {
        match self.find(offset, length) {
            Ok(data) => Some(data),
            Err(missing) => {
                self.fetch(missing, context);
                None
            }
        }
    }

    /// The same if they are here, or else the number of the block that is missing.
    pub fn find(&self, offset: u64, length: usize) -> Result<Vec<u8>, u64> {
        let mut data = Vec::with_capacity(length);
        let mut position = offset;
        let end = offset + length as u64;
        while position < end {
            let index = position / BLOCK;
            let block = self.blocks.get(&index).ok_or(index)?;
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
        Ok(data)
    }

    pub fn is_loading(&self) -> bool {
        !self.loading.is_empty()
    }

    /// How far the way to what is fetched is done, if it is a long one.
    pub fn percent(&self) -> Option<u8> {
        self.loading.values().find_map(|one| one.way.percent())
    }

    fn fetch(&mut self, index: u64, context: &Context) {
        if self.error.is_some() {
            return;
        }
        if let Some(loading) = self.loading.get_mut(&index) {
            loading.is_wanted = true;
            return;
        }
        // Whoever pulls the scroll bar passes more than they look at. There is another frame
        // as soon as one of them has stopped.
        if Arc::strong_count(&self.readers) > self.most {
            return;
        }
        let (place, reader) = (self.place.clone(), self.readers.clone());
        let way = Way::default();
        let telling = way.telling(context);
        let task = Task::start_with(context, move |wish| {
            let _reader = reader;
            let mut data = Vec::new();
            let stop = || wish.is_gone();
            let file = place.read_until(index * BLOCK, &stop)?;
            let file = file.telling(&telling);
            file.take(BLOCK).read_to_end(&mut data)?;
            Ok(data)
        });
        let loading = Loading {
            task,
            way,
            is_wanted: true,
        };
        self.loading.insert(index, loading);
    }

    /// Begins a frame.
    pub fn poll(&mut self) {
        let done: Vec<_> = self
            .loading
            .iter()
            .filter_map(|(index, loading)| Some((*index, loading.task.poll()?)))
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
        self.loading
            .retain(|_, loading| mem::take(&mut loading.is_wanted));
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
    use crate::picture::tests::peak;
    use ferro_vfs::{LocalFs, ReadStream, VPath, Vfs, WriteStream};
    use std::{
        sync::{Mutex, atomic::AtomicBool},
        thread,
        time::{Duration, Instant},
    };

    #[test]
    fn rows_are_numbered_and_cut() {
        let text = format!("one\r\n\n{}\nlast", "長".repeat(700));
        let text = Text::new(text.into_bytes(), true, None);
        let rows: Vec<_> = (0..text.count())
            .map(|index| (text.number(index), text.row(index).chars().count()))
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
        assert_eq!(Text::new(Vec::new(), true, None).count(), 1);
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

    /// Files whose bytes are the numbers of their blocks. Reading takes as long as the test
    /// wants, and tells how far the way there is.
    struct Numbers {
        is_packed: bool,
        opened: Mutex<Vec<u64>>,
        /// Whether anything can be read. Until then, everybody waits.
        is_open: AtomicBool,
        readers: Arc<()>,
    }

    struct Stream(Arc<Numbers>, u64, #[expect(dead_code)] Arc<()>);

    impl Read for Stream {
        fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
            if !self.0.is_open.load(Relaxed) {
                thread::sleep(Duration::from_millis(1));
                return Err(VfsError::interrupted(30, 40).into());
            }
            let left = BLOCK - self.1 % BLOCK;
            let count = data.len().min(left as usize);
            data[..count].fill((self.1 / BLOCK) as u8);
            self.1 += count as u64;
            Ok(count)
        }
    }

    struct Server(Arc<Numbers>);

    #[rustfmt::skip]
    impl Vfs for Server {
        fn label(&self) -> String { "numbers".into() }
        fn caps(&self) -> Caps { Caps::default() }
        fn list(&self, _: &VPath) -> Result<Vec<Entry>> { Err(ErrorKind::Unsupported.into()) }
        fn stat(&self, _: &VPath) -> Result<Entry> { Err(ErrorKind::Unsupported.into()) }
        fn open_read(&self, _: &VPath, offset: u64) -> Result<ReadStream> {
            self.0.opened.lock().unwrap().push(offset / BLOCK);
            Ok(Box::new(Stream(self.0.clone(), offset, self.0.readers.clone())))
        }
        fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> { Err(ErrorKind::Unsupported.into()) }
        fn create_dir(&self, _: &VPath) -> Result<()> { Err(ErrorKind::Unsupported.into()) }
        fn remove_file(&self, _: &VPath) -> Result<()> { Err(ErrorKind::Unsupported.into()) }
        fn remove_dir(&self, _: &VPath) -> Result<()> { Err(ErrorKind::Unsupported.into()) }
        fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> { Err(ErrorKind::Unsupported.into()) }
        fn origin(&self) -> Option<(Arc<dyn Vfs>, VPath)> {
            self.0.is_packed.then(|| (Arc::new(LocalFs) as Arc<dyn Vfs>, VPath::root()))
        }
    }

    impl Numbers {
        fn new(is_packed: bool) -> (Arc<Self>, Location) {
            let numbers = Arc::new(Self {
                is_packed,
                opened: Mutex::default(),
                is_open: AtomicBool::new(false),
                readers: Arc::default(),
            });
            let server = Arc::new(Server(numbers.clone()));
            (numbers, Location::new(server, VPath::root().child("file")))
        }

        fn opened(&self) -> Vec<u64> {
            let mut opened = mem::take(&mut *self.opened.lock().unwrap());
            opened.sort_unstable();
            opened
        }

        /// How many streams are open.
        fn readers(&self) -> usize {
            Arc::strong_count(&self.readers) - 1
        }
    }

    fn wait(what: &str, mut condition: impl FnMut() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < Duration::from_secs(20), "{what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// What the rows of a text should be: their line if they are its first, and where they are.
    fn expected(text: &str) -> Vec<(Option<u32>, Range<usize>)> {
        let mut rows = Vec::new();
        let mut start = 0;
        for (number, line) in (1..).zip(text.split('\n')) {
            let next = start + line.len() + 1;
            let end = start + line.strip_suffix('\r').unwrap_or(line).len();
            let mut is_first = true;
            while is_first || start < end {
                let cut = text.floor_char_boundary(end.min(start + LONGEST));
                rows.push((is_first.then_some(number), start..cut));
                (start, is_first) = (cut, false);
            }
            start = next;
        }
        rows
    }

    #[test]
    fn rows_are_found_again() {
        let long = "x".repeat(LONGEST);
        let texts = [
            String::new(),
            "\n".into(),
            "a\r\nb\n\r\r\nc\r".into(),
            format!("{long}\r\n{long}\n{long}y\r\n{long}\r"),
            format!("{long}\ry\n{}\r", "中".repeat(5000)),
            "\n".repeat(3000) + &long.repeat(700) + "\nend\n",
        ];
        for text in texts {
            let rows = expected(&text);
            let lines = rows.iter().filter_map(|(number, _)| *number);
            let lines = lines.collect::<Vec<_>>();
            let shown = Text::new(text.clone().into_bytes(), true, Some(UTF_8));
            assert_eq!(shown.count(), rows.len());
            assert_eq!(shown.lines() as usize, lines.len());
            let mut first = (0, 0);
            for (index, (number, range)) in rows.iter().enumerate() {
                assert_eq!(
                    (shown.number(index), shown.range(index)),
                    (*number, range.clone())
                );
                assert_eq!(shown.row(index), &text[range.clone()]);
                if let Some(number) = number {
                    first = (*number as usize - 1, range.start);
                    assert_eq!(shown.row_of_line(*number), index);
                }
                assert_eq!(shown.place(index), (first.0, range.start - first.1));
                assert_eq!(shown.row_at(range.start), index);
                let next = rows
                    .get(index + 1)
                    .map_or(text.len(), |(_, next)| next.start);
                assert_eq!(shown.next(index), next);
            }
            let last = shown.row_of_line(*lines.last().unwrap());
            assert_eq!(shown.row_of_line(1_000_000), last);
            assert_eq!(shown.row_of_line(0), 0);
        }
    }

    #[test]
    fn texts_need_little_more_memory_than_their_files() {
        const MB: usize = 1 << 20;
        let ending = |line: &str| line.repeat(32 * MB / line.len()).into_bytes();
        // Those with more lines are read in parts.
        let line = "x".repeat(33) + "\n";
        for data in [ending(&line), ending("x"), ending("中")] {
            assert!(!has_many_lines(&data));
            let (text, needed) = peak(|| Text::new(data, true, None));
            assert!(text.whole().len() > 31 * MB);
            // The file itself was there before.
            assert!(needed < 100 * MB as u64, "{needed}");
        }
        for line in ["\n", "a\r\n", "short\n"] {
            assert!(has_many_lines(&ending(line)));
        }
        assert!(!has_many_lines("\n".repeat(MANY).as_bytes()));
        assert!(has_many_lines("\n".repeat(MANY + 1).as_bytes()));
    }

    #[test]
    fn only_the_start_is_read_if_nobody_wants_more() {
        let (numbers, place) = Numbers::new(false);
        numbers.is_open.store(true, Relaxed);
        let read = |limit, is_wanted: bool| {
            let file = place.read_until(0, &|| false).unwrap();
            read_start(file, limit, |start| {
                assert_eq!(start.len() as u64, BLOCK.min(limit + 1));
                is_wanted
            })
        };
        let (data, is_complete) = read(3 * BLOCK, false).unwrap();
        assert!(data.len() as u64 == BLOCK && !is_complete);
        let (data, is_complete) = read(3 * BLOCK, true).unwrap();
        assert!(data.len() as u64 == 3 * BLOCK && !is_complete);
        assert!(data.ends_with(&[2; BLOCK as usize]));
        for limit in [1, BLOCK - 1, BLOCK, BLOCK + 1] {
            let (data, is_complete) = read(limit, true).unwrap();
            assert!(data.len() as u64 == limit && !is_complete, "{limit}");
        }
        let file = place.read_until(0, &|| true).unwrap();
        let error = read_start(file, BLOCK, |_| true).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Cancelled);
    }

    #[test]
    fn blocks_that_nobody_needs_anymore_are_not_read() {
        let context = Context::default();
        let entry = Entry::new("file", Kind::File);
        for is_packed in [false, true] {
            let (numbers, place) = Numbers::new(is_packed);
            let most = if is_packed { 1 } else { 4 };
            let mut blocks = Blocks::new(place, &entry);
            blocks.insert_start(&[0; BLOCK as usize + 1]);
            assert_eq!(blocks.get(5, 3, &context), Some(vec![0; 3]));
            assert!(!blocks.is_loading() && blocks.percent().is_none());

            // Somebody pulls the scroll bar.
            for block in 1..10 {
                blocks.poll();
                assert!(blocks.get(block * BLOCK, 3, &context).is_none());
            }
            wait("old readers to stop", || {
                blocks.poll();
                blocks.get(9 * BLOCK, 3, &context);
                numbers.readers() == 1 && numbers.opened.lock().unwrap().contains(&9)
            });
            assert!(numbers.opened().len() <= 9);
            wait("the progress", || blocks.percent() == Some(75));

            // Those next to each other come one after the other, or at the same time.
            wait("others", || {
                blocks.poll();
                (9..19).for_each(|block| drop(blocks.get(block * BLOCK, 3, &context)));
                numbers.readers() == most
            });
            thread::sleep(Duration::from_millis(20));
            assert_eq!(numbers.readers(), most);
            numbers.is_open.store(true, Relaxed);
            wait("all of them", || {
                blocks.poll();
                let mut parts = (9..19).map(|block| blocks.get(block * BLOCK, 3, &context));
                parts.all(|part| part.is_some())
            });
            assert_eq!(blocks.find(9 * BLOCK - 1, 1), Err(8));
            let border = blocks.get(11 * BLOCK - 2, 4, &context);
            assert_eq!(border, Some(vec![10, 10, 11, 11]));

            // Nobody needs anything.
            numbers.is_open.store(false, Relaxed);
            blocks.get(30 * BLOCK, 3, &context);
            wait("the reader", || numbers.readers() == 1);
            blocks.poll();
            blocks.poll();
            assert!(!blocks.is_loading());
            wait("the end", || numbers.readers() == 0);
            blocks.get(31 * BLOCK, 3, &context);
            drop(blocks);
            wait("the end", || numbers.readers() == 0);
        }
    }
}
