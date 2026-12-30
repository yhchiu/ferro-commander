//! Looks for bytes in a file of any size.

use crate::{
    Location, pattern,
    streams::{read_full, unless},
};
use encoding_rs::{BIG5, Encoding, GBK, SHIFT_JIS};
use ferro_vfs::{ErrorKind, Result};
use regex::bytes::{Regex, RegexBuilder};
use std::{fmt::Write, ops::Range};

/// Tells what `^` and similar signs mean where a part of a file begins.
const CONTEXT: usize = 8;

/// What to look for.
#[derive(Debug, Clone)]
pub struct Wanted {
    regex: Regex,
    /// No match is longer, or else it can be missed.
    longest: usize,
}

impl Wanted {
    /// Words in the encodings that programs and old texts have them in.
    pub fn text(text: &str, match_case: bool) -> Self {
        let mut pattern = regex::escape(text);
        let mut add = |bytes: &dyn Fn(char) -> Option<Vec<u8>>| {
            if let Some(other) = text.chars().map(|c| Some((c, bytes(c)?))).collect() {
                add_bytes(&mut pattern, other);
            }
        };
        add(&|c| {
            let units = &mut [0; 2];
            let units = c.encode_utf16(units).iter();
            Some(units.flat_map(|unit| unit.to_le_bytes()).collect())
        });
        if !text.is_ascii() {
            for encoding in [BIG5, GBK, SHIFT_JIS] {
                add(&|c| encode(c, encoding));
            }
        }
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!match_case)
            .size_limit(100 << 20)
            .build();
        Self {
            regex: regex.expect("the text is escaped"),
            longest: 4 * text.chars().count(),
        }
    }

    /// A regular expression for bytes, in which `^` and `$` stand for the start and the end
    /// of a line. Matches that are longer than 64 KB may be missed. Fails with the reason if
    /// it is not valid.
    pub fn regex(text: &str, match_case: bool) -> Result<Self, String> {
        let regex = RegexBuilder::new(text)
            .case_insensitive(!match_case)
            .multi_line(true)
            .crlf(true)
            .build();
        Ok(Self {
            regex: regex.map_err(|error| pattern::reason(&error))?,
            longest: 64 << 10,
        })
    }

    /// Bytes as hexadecimal numbers with two digits each. There can be spaces between them.
    pub fn hexadecimal(text: &str) -> Option<Self> {
        let digits = text.chars().filter(|c| !c.is_whitespace());
        let digits: Option<Vec<_>> = digits.map(|c| c.to_digit(16)).collect();
        let digits = digits.filter(|digits| !digits.is_empty() && digits.len() % 2 == 0)?;
        let mut pattern = String::from("(?-u)");
        for pair in digits.chunks(2) {
            let _ = write!(pattern, "\\x{:x}{:x}", pair[0], pair[1]);
        }
        let regex = RegexBuilder::new(&pattern).size_limit(100 << 20).build();
        Some(Self {
            regex: regex.ok()?,
            longest: digits.len() / 2,
        })
    }

    /// The first place that begins at `from` or later, or, backwards, the last one that
    /// begins before it. Goes on at the other end of the file, which has this size.
    pub fn seek(
        &self,
        place: &Location,
        size: u64,
        from: u64,
        backwards: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Range<u64>>> {
        let from = from.min(size);
        if !backwards {
            let found = self.scan(place, from..u64::MAX, false, stop)?;
            return match found {
                None if from > 0 => self.scan(place, 0..from, false, stop),
                found => Ok(found),
            };
        }
        for part in [0..from, from..size] {
            // Most often it is near, so there is no need to read all that is in front of it.
            let mut length = 1 << 20;
            let mut end = part.end;
            while end > part.start && !stop() {
                let start = end.saturating_sub(length).max(part.start);
                let found = self.scan(place, start..end, true, stop)?;
                if found.is_some() {
                    return Ok(found);
                }
                (end, length) = (start, length * 2);
            }
        }
        Ok(None)
    }

    /// The first or the last match that begins in a part of a file.
    fn scan(
        &self,
        place: &Location,
        part: Range<u64>,
        is_last: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Range<u64>>> {
        // Where the bytes begin that are in memory
        let mut start = part.start.saturating_sub(CONTEXT as u64);
        let mut from = (part.start - start) as usize;
        let mut stream = place.fs.open_read(&place.path, start)?;
        let mut block = vec![0; 256 << 10];
        let mut data: Vec<u8> = Vec::new();
        let mut last = None;
        while !stop() {
            let count = match read_full(&mut stream, &mut block, &mut unless(stop)) {
                Err(error) if error.kind == ErrorKind::Cancelled && stop() => break,
                count => count?,
            };
            data.extend_from_slice(&block[..count]);
            let is_over = count < block.len();
            while let Some(found) = self.regex.find_at(&data, from) {
                // More bytes can make it longer, or no match at all.
                let is_open = !is_over && found.end() == data.len() && found.len() < self.longest;
                let place = start + found.start() as u64..start + found.end() as u64;
                if is_open || place.start >= part.end {
                    break;
                }
                // Nobody can see an empty match.
                from = found.end().max(found.start() + 1);
                if !place.is_empty() {
                    if !is_last {
                        return Ok(Some(place));
                    }
                    last = Some(place);
                }
                if from > data.len() {
                    break;
                }
            }
            from = from.max(data.len().saturating_sub(self.longest));
            if is_over || start + from as u64 >= part.end {
                break;
            }
            let done = from.min(data.len()).saturating_sub(CONTEXT);
            data.drain(..done);
            from -= done;
            start += done as u64;
        }
        Ok(last)
    }
}

/// One character in an old encoding, if it has it.
fn encode(character: char, encoding: &'static Encoding) -> Option<Vec<u8>> {
    let mut text = [0; 4];
    let (bytes, _, is_missing) = encoding.encode(character.encode_utf8(&mut text));
    (!is_missing).then(|| bytes.into_owned())
}

/// Adds another way to write a text to a pattern.
fn add_bytes(pattern: &mut String, text: Vec<(char, Vec<u8>)>) {
    pattern.push_str("|(?-u:");
    for (character, bytes) in text {
        // Only letters can have another case, not the bytes of something else.
        let case = if character.is_ascii() { "(?:" } else { "(?-i:" };
        pattern.push_str(case);
        for byte in bytes {
            let _ = write!(pattern, "\\x{byte:02x}");
        }
        pattern.push(')');
    }
    pattern.push(')');
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::LocalFs;
    use std::{fs, sync::Arc};

    struct File {
        _folder: tempfile::TempDir,
        place: Location,
        size: u64,
    }

    impl File {
        fn new(data: &[u8]) -> Self {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("file");
            fs::write(&path, data).unwrap();
            Self {
                place: Location::new(Arc::new(LocalFs), LocalFs::from_native(&path)),
                _folder: folder,
                size: data.len() as u64,
            }
        }

        fn seek(&self, wanted: &Wanted, from: u64, backwards: bool) -> Option<Range<u64>> {
            let found = wanted.seek(&self.place, self.size, from, backwards, &|| false);
            found.unwrap()
        }
    }

    #[test]
    fn bytes_are_found_in_both_directions() {
        // One is where two blocks meet, and one at each end.
        let mut data = vec![0; 3 << 20];
        let block = (256 << 10) - CONTEXT;
        let places = [0, block - 2, 1 << 20, data.len() - 4];
        for at in places {
            data[at..at + 4].copy_from_slice(b"\xde\xad\xbe\xef");
        }
        let file = File::new(&data);
        let wanted = Wanted::hexadecimal("DE ad beEF").unwrap();
        let places = places.map(|at| at as u64..at as u64 + 4);
        for (index, place) in places.iter().enumerate() {
            let next = &places[(index + 1) % places.len()];
            assert_eq!(file.seek(&wanted, place.start, false).as_ref(), Some(place));
            assert_eq!(
                file.seek(&wanted, place.start + 1, false).as_ref(),
                Some(next)
            );
            assert_eq!(file.seek(&wanted, next.start, true).as_ref(), Some(place));
        }
        assert_eq!(
            file.seek(&Wanted::hexadecimal("dead00").unwrap(), 5, true),
            None
        );
        assert_eq!(File::new(b"").seek(&wanted, 0, true), None);
        for wrong in ["", " ", "a", "abc", "xy"] {
            assert!(Wanted::hexadecimal(wrong).is_none());
        }
    }

    #[test]
    fn words_are_found_in_several_encodings() {
        let mut data = b"..Version..".to_vec();
        data.extend("VERSION".encode_utf16().flat_map(u16::to_le_bytes));
        data.extend_from_slice(&BIG5.encode("中文").0);
        data.extend_from_slice("中文 É".as_bytes());
        let file = File::new(&data);
        let words = Wanted::text("version", false);
        assert_eq!(file.seek(&words, 0, false), Some(2..9));
        assert_eq!(file.seek(&words, 3, false), Some(11..25));
        assert_eq!(file.seek(&Wanted::text("version", true), 0, false), None);
        let words = Wanted::text("中文", true);
        assert_eq!(file.seek(&words, 0, false), Some(25..29));
        assert_eq!(file.seek(&words, 0, true), Some(29..35));
        assert_eq!(file.seek(&Wanted::text("é", false), 0, false), Some(36..38));
    }

    #[test]
    fn regular_expressions_find_bytes() {
        let file = File::new(b"one 1\r\ntwo 22\r\n\x00\xff three 333");
        let seek = |text: &str, from, backwards| {
            let wanted = Wanted::regex(text, true).unwrap();
            file.seek(&wanted, from, backwards)
        };
        assert_eq!(seek("[0-9]+$", 0, false), Some(4..5));
        assert_eq!(seek("[0-9]+$", 5, false), Some(11..13));
        assert_eq!(seek("[0-9]+", 13, true), Some(11..13));
        assert_eq!(seek("[0-9]+$", 4, true), Some(24..27));
        assert_eq!(seek("(?-u:\\xff)", 0, false), Some(16..17));
        assert_eq!(seek("x*", 0, false), None);
        assert!(Wanted::regex("(", true).is_err());
    }

    #[test]
    fn searching_can_be_stopped() {
        let file = File::new(&vec![0; 1 << 20]);
        let wanted = Wanted::text("x", true);
        let found = wanted.seek(&file.place, file.size, 0, true, &|| true);
        assert_eq!(found.unwrap(), None);
    }
}
