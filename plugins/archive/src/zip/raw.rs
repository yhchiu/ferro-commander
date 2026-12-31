//! The bytes that zip archives consist of. What stays in an archive is copied as it is, so
//! that nothing gets lost that this program knows nothing about.

use crate::{error::explain, names::Names};
use ferro_plugin::vfs::{ErrorKind, Result, VfsError};
use std::io::{self, Read, Seek, SeekFrom, Write};

// Where the numbers are in the header in front of a file. In the list at the end, they are
// two bytes later.
const NEEDS: usize = 4;
const FLAGS: usize = 6;
const METHOD: usize = 8;
const CLOCK: usize = 10;
const DATE: usize = 12;
const PACKED: usize = 18;
const SIZE: usize = 22;
const NAME: usize = 26;
const EXTRA: usize = 28;
// These are only in the list.
const MADE_BY: usize = 5;
const COMMENT: usize = 32;
const DISK: usize = 34;
const ATTRIBUTES: usize = 38;
const OFFSET: usize = 42;

const IS_ENCRYPTED: u16 = 1;
const HAS_DESCRIPTOR: u16 = 1 << 3;
const IS_UTF8: u16 = 1 << 11;
const AES: u16 = 99;
const UNIX: u8 = 3;

/// Extra fields.
const SIZES: u16 = 0x0001;
const NTFS: u16 = 0x000A;
const TIMES: u16 = 0x5455;
const UNICODE_NAME: u16 = 0x7075;
const UNICODE_COMMENT: u16 = 0x6375;

/// Which kind of AES it is, how strong that is, and how the data are packed.
const SECRET: u16 = 0x9901;

/// Numbers that do not fit into 32 bits have this one instead, and are in an extra field.
const LONG: u32 = u32::MAX;
/// From 1601 to 1970, in milliseconds.
const SINCE_1601: i64 = 11_644_473_600_000;
const BUFFER: usize = 256 << 10;

/// What is different about a file or folder that stays in the archive.
#[derive(Debug, Clone, Default)]
pub struct Edit {
    /// The path, with a slash at the end if it is a folder.
    pub name: Option<Vec<u8>>,
    /// Milliseconds since the Unix epoch.
    pub modified: Option<i64>,
    /// With the bits that tell files and folders apart.
    pub mode: Option<u32>,
}

/// The time on the clock of the user, which is all that old programs know: the time of day
/// and the date.
pub fn clock(milliseconds: i64) -> Option<zip::DateTime> {
    let time = jiff::Timestamp::from_millisecond(milliseconds).ok()?;
    let time = time.to_zoned(jiff::tz::TimeZone::system());
    zip::DateTime::from_date_and_time(
        time.year().try_into().ok()?,
        time.month().try_into().ok()?,
        time.day().try_into().ok()?,
        time.hour().try_into().ok()?,
        time.minute().try_into().ok()?,
        time.second().try_into().ok()?,
    )
    .ok()
}

/// Describes a file or folder, either in front of it or in the list at the end.
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    is_local: bool,
    numbers: Vec<u8>,
    name: Vec<u8>,
    extra: Vec<u8>,
    comment: Vec<u8>,
}

/// How a file is encrypted with AES.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aes {
    /// 1, 2 or 3 for keys with 128, 192 or 256 bits.
    pub strength: u8,
    /// The second version does without, because it would tell something about the contents.
    pub has_checksum: bool,
}

impl Header {
    pub fn read(source: &mut impl Read, is_local: bool) -> Result<Self> {
        let mut header = Self {
            is_local,
            numbers: vec![0; if is_local { 30 } else { 46 }],
            name: Vec::new(),
            extra: Vec::new(),
            comment: Vec::new(),
        };
        source.read_exact(&mut header.numbers).map_err(explain)?;
        let magic = if is_local {
            b"PK\x03\x04"
        } else {
            b"PK\x01\x02"
        };
        if !header.numbers.starts_with(magic) {
            let text = "a file in the archive is not where it should be";
            return Err(VfsError::new(ErrorKind::Damaged, text));
        }
        header.name = vec![0; header.number(NAME).into()];
        header.extra = vec![0; header.number(EXTRA).into()];
        if !is_local {
            header.comment = vec![0; header.short(COMMENT).into()];
        }
        for part in [&mut header.name, &mut header.extra, &mut header.comment] {
            source.read_exact(part).map_err(explain)?;
        }
        Ok(header)
    }

    pub fn write(mut self, output: &mut (impl Write + ?Sized)) -> Result<()> {
        let too_long = |_| VfsError::new(ErrorKind::InvalidName, "the name is too long");
        let lengths = [&self.name, &self.extra, &self.comment];
        let [name, extra, comment] = lengths.map(|part| part.len().try_into());
        self.set_number(NAME, name.map_err(too_long)?);
        self.set_number(EXTRA, extra.map_err(too_long)?);
        if !self.is_local {
            self.set_short(COMMENT, comment.map_err(too_long)?);
        }
        for part in [&self.numbers, &self.name, &self.extra, &self.comment] {
            output.write_all(part)?;
        }
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.numbers.len() + self.name.len() + self.extra.len() + self.comment.len()
    }

    fn short(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.numbers[at], self.numbers[at + 1]])
    }

    fn set_short(&mut self, at: usize, value: u16) {
        self.numbers[at..][..2].copy_from_slice(&value.to_le_bytes());
    }

    fn set_long(&mut self, at: usize, value: u32) {
        self.numbers[at..][..4].copy_from_slice(&value.to_le_bytes());
    }

    /// Where a number is that both kinds of headers have.
    fn at(&self, at: usize) -> usize {
        if self.is_local { at } else { at + 2 }
    }

    fn number(&self, at: usize) -> u16 {
        self.short(self.at(at))
    }

    fn set_number(&mut self, at: usize, value: u16) {
        self.set_short(self.at(at), value);
    }

    /// Whether a size does not fit, and is in an extra field.
    fn is_long(&self, at: usize) -> bool {
        self.numbers[self.at(at)..][..4] == LONG.to_le_bytes()
    }

    pub fn aes(&self) -> Option<Aes> {
        if self.number(METHOD) != AES {
            return None;
        }
        let mut rest = self.extra.as_slice();
        while let Some((&[id, id2, len, len2], tail)) = rest.split_first_chunk() {
            let (data, tail) = tail.split_at_checked(u16::from_le_bytes([len, len2]).into())?;
            if let (SECRET, &[version, _, _, _, strength, _, _]) =
                (u16::from_le_bytes([id, id2]), data)
            {
                return Some(Aes {
                    strength,
                    has_checksum: version == 1,
                });
            }
            rest = tail;
        }
        None
    }

    /// Lets something change the extra fields, or remove them by returning `false`.
    fn edit_extra(&mut self, mut edit: impl FnMut(u16, &mut Vec<u8>) -> bool) {
        let old = std::mem::take(&mut self.extra);
        let mut rest = old.as_slice();
        while let Some((&[id, id2, len, len2], tail)) = rest.split_first_chunk() {
            let length = u16::from_le_bytes([len, len2]).into();
            let Some((data, tail)) = tail.split_at_checked(length) else {
                break;
            };
            rest = tail;
            let mut data = data.to_vec();
            let id = u16::from_le_bytes([id, id2]);
            if edit(id, &mut data) {
                self.add_extra(id, &data);
            }
        }
        // Whatever this is, it stays.
        self.extra.extend_from_slice(rest);
    }

    fn add_extra(&mut self, id: u16, data: &[u8]) {
        self.extra.extend_from_slice(&id.to_le_bytes());
        let length = u16::try_from(data.len()).unwrap_or(u16::MAX);
        self.extra.extend_from_slice(&length.to_le_bytes());
        self.extra.extend_from_slice(data);
    }

    /// `names` is how to read what is not in UTF-8.
    pub fn edit(&mut self, edit: &Edit, names: Names) {
        if let Some(name) = &edit.name {
            self.set_name(name, names);
        }
        if let Some(modified) = edit.modified {
            self.set_modified(modified);
        }
        if let Some(mode) = edit.mode.filter(|_| !self.is_local) {
            self.numbers[MADE_BY] = UNIX;
            self.set_short(ATTRIBUTES + 2, mode as u16);
        }
    }

    fn set_name(&mut self, name: &[u8], names: Names) {
        self.name = name.to_vec();
        self.edit_extra(|id, _| id != UNICODE_NAME);
        let flags = self.number(FLAGS);
        if name.is_ascii() || std::str::from_utf8(name).is_err() || flags & IS_UTF8 != 0 {
            return;
        }
        // This is about the comment as well.
        self.set_number(FLAGS, flags | IS_UTF8);
        if std::str::from_utf8(&self.comment).is_err() {
            self.comment = names.decode(&self.comment).into_bytes();
            self.edit_extra(|id, _| id != UNICODE_COMMENT);
        }
    }

    fn set_modified(&mut self, modified: i64) {
        let flags = self.number(FLAGS);
        // The old way of encrypting uses the clock to recognise wrong passwords.
        let needs_clock =
            flags & IS_ENCRYPTED != 0 && flags & HAS_DESCRIPTOR != 0 && self.number(METHOD) != AES;
        if let Some(clock) = clock(modified).filter(|_| !needs_clock) {
            self.set_number(CLOCK, clock.timepart());
            self.set_number(DATE, clock.datepart());
        }
        let seconds = i32::try_from(modified.div_euclid(1000)).ok();
        self.edit_extra(|id, data| {
            if id == NTFS && data.len() >= 16 && data[4..8] == [1, 0, 24, 0] {
                let time = modified.saturating_add(SINCE_1601).max(0) as u64;
                data[8..16].copy_from_slice(&time.saturating_mul(10_000).to_le_bytes());
            }
            // The others in this field are optional, and of little interest.
            id != TIMES
        });
        if let Some(seconds) = seconds {
            let [a, b, c, d] = seconds.to_le_bytes();
            self.add_extra(TIMES, &[1, a, b, c, d]);
        }
    }

    /// How many bytes the file has in the archive.
    pub fn packed(&self) -> u64 {
        let is_size_long = self.is_long(SIZE);
        if !self.is_long(PACKED) {
            let bytes = &self.numbers[self.at(PACKED)..][..4];
            return bytes
                .iter()
                .rev()
                .fold(0, |sum, byte| sum << 8 | u64::from(*byte));
        }
        let mut packed = 0;
        self.clone().edit_extra(|id, data| {
            let at = if is_size_long { 8 } else { 0 };
            if let (SIZES, Some(bytes)) = (id, data.get(at..).and_then(|rest| rest.first_chunk())) {
                packed = u64::from_le_bytes(*bytes);
            }
            true
        });
        packed
    }

    /// Says where the file is.
    pub fn set_offset(&mut self, offset: u64) {
        let sizes = usize::from(self.is_long(SIZE)) + usize::from(self.is_long(PACKED));
        let mut long = Vec::new();
        self.edit_extra(|id, data| {
            if id == SIZES {
                data.truncate(sizes * 8);
                long = std::mem::take(data);
            }
            id != SIZES
        });
        let short = u32::try_from(offset).ok().filter(|short| *short != LONG);
        if short.is_none() {
            long.extend_from_slice(&offset.to_le_bytes());
            let needs = self.number(NEEDS - 2).max(45);
            self.set_number(NEEDS - 2, needs);
        }
        self.set_long(OFFSET, short.unwrap_or(LONG));
        self.set_short(DISK, 0);
        if !long.is_empty() {
            let others = std::mem::take(&mut self.extra);
            self.add_extra(SIZES, &long);
            self.extra.extend_from_slice(&others);
        }
    }
}

/// Where a file is, and what the list says about it.
#[derive(Debug, Clone, Copy)]
pub struct Extent {
    pub start: u64,
    /// Where something else begins.
    pub limit: u64,
    pub packed: u64,
    pub size: u64,
    pub crc: u32,
}

/// Copies a file with everything that belongs to it.
pub fn copy(
    source: &mut (impl Read + Seek),
    extent: &Extent,
    edit: Option<&Edit>,
    names: Names,
    output: &mut (impl Write + ?Sized),
) -> Result<()> {
    source
        .seek(SeekFrom::Start(extent.start))
        .map_err(explain)?;
    let mut header = Header::read(source, true)?;
    let end = extent.start + header.len() as u64 + extent.packed;
    let Some(gap) = extent.limit.checked_sub(end) else {
        let text = "the files in the archive overlap";
        return Err(VfsError::new(ErrorKind::Damaged, text));
    };
    let has_descriptor = header.number(FLAGS) & HAS_DESCRIPTOR != 0;
    if let Some(edit) = edit {
        header.edit(edit, names);
    }
    header.write(output)?;
    copy_bytes(source, extent.packed, output)?;
    if has_descriptor {
        let mut behind = Vec::new();
        source
            .take(gap.min(24))
            .read_to_end(&mut behind)
            .map_err(explain)?;
        behind.truncate(descriptor(&behind, extent));
        output.write_all(&behind)?;
    }
    Ok(())
}

/// Copies this many bytes from wherever `source` is.
pub fn copy_bytes(
    source: &mut impl Read,
    count: u64,
    output: &mut (impl Write + ?Sized),
) -> Result<()> {
    let mut buffer = vec![0; BUFFER.min(count.try_into().unwrap_or(BUFFER))];
    let mut left = count;
    while left > 0 {
        let count = buffer.len().min(left.try_into().unwrap_or(usize::MAX));
        match source.read(&mut buffer[..count]) {
            Ok(0) => {
                let text = "the end of a file in the archive is missing";
                return Err(VfsError::new(ErrorKind::Damaged, text));
            }
            Ok(count) => {
                output.write_all(&buffer[..count])?;
                left -= count as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(explain(error)),
        }
    }
    Ok(())
}

/// How long the sizes behind a file are, of which there are four kinds.
fn descriptor(behind: &[u8], extent: &Extent) -> usize {
    for magic in [&b"PK\x07\x08"[..], b""] {
        for is_long in [true, false] {
            let mut expected = magic.to_vec();
            expected.extend_from_slice(&extent.crc.to_le_bytes());
            for size in [extent.packed, extent.size] {
                let size = size.to_le_bytes();
                expected.extend_from_slice(&size[..if is_long { 8 } else { 4 }]);
            }
            if behind.starts_with(&expected) {
                return expected.len();
            }
        }
    }
    behind.len()
}

/// The very end of an archive, after a list with so many items.
pub fn ending(count: u64, start: u64, size: u64, comment: &[u8]) -> Vec<u8> {
    let short = |value: u64| u32::try_from(value).unwrap_or(LONG);
    let count_or_long = u16::try_from(count).unwrap_or(u16::MAX);
    let mut end = Vec::new();
    if count_or_long == u16::MAX || short(start) == LONG || short(size) == LONG {
        end.extend_from_slice(b"PK\x06\x06");
        end.extend_from_slice(&44_u64.to_le_bytes());
        end.extend_from_slice(&[45, UNIX, 45, 0]);
        end.extend_from_slice(&[0; 8]);
        for value in [count, count, size, start] {
            end.extend_from_slice(&value.to_le_bytes());
        }
        end.extend_from_slice(b"PK\x06\x07\0\0\0\0");
        end.extend_from_slice(&(start + size).to_le_bytes());
        end.extend_from_slice(&1_u32.to_le_bytes());
    }
    end.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    end.extend_from_slice(&count_or_long.to_le_bytes());
    end.extend_from_slice(&count_or_long.to_le_bytes());
    end.extend_from_slice(&short(size).to_le_bytes());
    end.extend_from_slice(&short(start).to_le_bytes());
    end.extend_from_slice(&(comment.len() as u16).to_le_bytes());
    end.extend_from_slice(comment);
    end
}
