//! Tar archives, compressed or not, and compressed files without any archive.
//!
//! The headers are read here and not by the library, because it neither says where the
//! data of a file with holes is, nor limits how much memory a long name may use.

use crate::{
    Contents, Listing,
    compressed::{Method, beginning},
    error::explain,
    names::Names,
    places::Packed,
    skip,
    solid::{FirstPass, Solid, Unpacker},
    source::{File, Source},
    tree::{Content, ITEMS, Item, Tree},
};
use ferro_plugin::{FileRequest, vfs::*};
use std::{
    io::{self, Read, Seek},
    sync::Arc,
};
use tar::{EntryType, GnuExtSparseHeader, Header, PaxExtensions};

const BLOCK: usize = 512;
/// Names and notes about a file are not longer than this.
const NOTES: u64 = 1 << 20;

/// Whether these are the first bytes of a tar archive. Old ones have no signature, but
/// all have a sum of the bytes of the header.
pub fn is_tar(start: &[u8], request: &FileRequest) -> bool {
    // An empty archive only consists of zeros, like many other files.
    let is_wanted = request.file_type.starts_with("tar");
    let is_empty = is_wanted && start.len() == BLOCK && start.iter().all(|&byte| byte == 0);
    is_empty || start.first_chunk::<BLOCK>().is_some_and(is_header)
}

fn is_header(block: &[u8; BLOCK]) -> bool {
    let sum = |bytes: &[u8]| bytes.iter().map(|&byte| u32::from(byte)).sum::<u32>();
    let expected = sum(&block[..148]) + 8 * u32::from(b' ') + sum(&block[156..]);
    let found = Header::from_byte_slice(block).cksum();
    found.is_ok_and(|found| found == expected)
}

/// Where the data of a file is.
#[derive(Debug, Default, PartialEq)]
struct Part {
    start: u64,
    /// `None` if it goes on until the end of a compressed file.
    size: Option<u64>,
    /// Where the pieces of data belong in a file that is empty otherwise.
    pieces: Option<Arc<[Piece]>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Piece {
    offset: u64,
    len: u64,
}

enum Data {
    Plain(File),
    Packed(Arc<Solid>),
}

impl Data {
    fn read(&self, start: u64, end: Option<u64>) -> Result<ReadStream> {
        Ok(match self {
            Self::Packed(solid) => Box::new(solid.read(start, end)?),
            Self::Plain(file) => Box::new(file.slice(start, end.unwrap_or(file.len()))),
        })
    }
}

struct Tar {
    data: Data,
    parts: Vec<Part>,
}

impl Contents for Tar {
    fn open(&self, number: usize, offset: u64) -> Result<ReadStream> {
        let part = &self.parts[number];
        let offset = offset.min(part.size.unwrap_or(u64::MAX));
        let start = part.start + offset;
        let Some(pieces) = &part.pieces else {
            let end = part.size.map(|size| part.start + size);
            return self.data.read(start, end);
        };
        let (mut stored, mut index) = (0, 0);
        let all: u64 = pieces.iter().map(|piece| piece.len).sum();
        while let Some(piece) = pieces.get(index) {
            if offset < piece.offset + piece.len {
                stored += offset.saturating_sub(piece.offset);
                break;
            }
            stored += piece.len;
            index += 1;
        }
        Ok(Box::new(Filled {
            data: self
                .data
                .read(part.start + stored, Some(part.start + all))?,
            pieces: pieces.clone(),
            index,
            position: offset,
            size: part.size.unwrap_or_default(),
        }))
    }
}

/// Reads a file with holes, where only the pieces between them are stored.
struct Filled {
    data: ReadStream,
    pieces: Arc<[Piece]>,
    index: usize,
    position: u64,
    size: u64,
}

impl Read for Filled {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let limit = |left: u64| data.len().min(left.try_into().unwrap_or(usize::MAX));
        let count = loop {
            let end = match self.pieces.get(self.index) {
                Some(piece) if self.position >= piece.offset + piece.len => {
                    self.index += 1;
                    continue;
                }
                Some(piece) if self.position >= piece.offset => {
                    let count = limit(piece.offset + piece.len - self.position);
                    break self.data.read(&mut data[..count])?;
                }
                Some(piece) => piece.offset,
                None => self.size,
            };
            let count = limit(end.saturating_sub(self.position));
            data[..count].fill(0);
            break count;
        };
        self.position += count as u64;
        Ok(count)
    }
}

/// Opens an archive that is not compressed.
pub fn open_plain(file: File, request: &FileRequest) -> Result<Listing> {
    let mut found = Found::default();
    let mut source = file.read_at(0);
    let damage = found.read(&mut source).err();
    source.rest();
    found.finish(Data::Plain(file), request, damage)
}

/// Opens a compressed file. If it does not contain an archive, it is shown as one with a
/// single file.
pub fn open_packed(method: Method, file: File, request: &FileRequest) -> Result<Listing> {
    // Places in the middle are found on the first way through.
    let packed = (method == Method::Gzip).then(|| Arc::new(Packed::gzip(file.clone())));
    let mut pass = FirstPass::new(match &packed {
        Some(packed) => Box::new(packed.clone().unpack(0)?),
        None => method.unpack(&file)?,
    });
    let start = beginning(&mut pass, BLOCK as u64).map_err(explain)?;
    let mut found = Found::default();
    let mut damage = None;
    let mut is_complete = true;
    if is_tar(&start, request) {
        let result = found.read(&mut start.as_slice().chain(&mut pass));
        // The checksum comes at the very end.
        let rest = result.and_then(|()| io::copy(&mut pass, &mut io::sink()).map_err(explain));
        damage = rest.err();
    } else {
        let known = method.known_size(&file).map_err(explain)?;
        let size = match known {
            Some(size) => size,
            None => {
                io::copy(&mut pass, &mut io::sink()).map_err(explain)?;
                pass.position
            }
        };
        let name = request.path.name().unwrap_or("data");
        found.add_single(name, size, file.modified());
        is_complete = known.is_none();
    }
    is_complete &= damage.is_none();
    let pass = is_complete.then_some(pass);
    let solid = match packed {
        Some(packed) => {
            let enter = packed.clone();
            let begin = move |position| -> Result<Unpacker> {
                if position == 0 && is_complete {
                    // All places are known. This library is faster.
                    return method.unpack(&packed.file);
                }
                // Places can go away in the meantime.
                let unpacking = packed.clone().unpack(position)?;
                let start = unpacking.position();
                Ok(Box::new(skip::Reader::new(unpacking, start, position)))
            };
            Solid::with_places(begin, move |position| enter.nearest(position), pass)
        }
        None => Solid::new(move || method.unpack(&file), pass),
    };
    found.finish(Data::Packed(solid), request, damage)
}

/// Something that can be read, and where parts of it can be left out.
trait Skip: Read {
    fn skip(&mut self, count: u64) -> io::Result<()>;
}

impl Skip for Source {
    fn skip(&mut self, count: u64) -> io::Result<()> {
        if count > self.left() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.seek_relative(count as i64)
    }
}

impl Skip for io::Chain<&[u8], &mut FirstPass> {
    fn skip(&mut self, count: u64) -> io::Result<()> {
        if io::copy(&mut self.take(count), &mut io::sink())? < count {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }
}

fn damaged(text: &str) -> VfsError {
    VfsError::new(ErrorKind::Damaged, text)
}

/// Reads a block, or less at the end of the file.
fn read_block(input: &mut impl Skip) -> Result<Option<[u8; BLOCK]>> {
    let mut block = [0; BLOCK];
    let mut len = 0;
    while len < BLOCK {
        match input.read(&mut block[len..]).map_err(explain)? {
            0 => break,
            count => len += count,
        }
    }
    match len {
        0 => Ok(None),
        BLOCK => Ok(Some(block)),
        _ => Err(damaged("the archive ends in the middle of a block")),
    }
}

fn need_block(input: &mut impl Skip) -> Result<[u8; BLOCK]> {
    read_block(input)?.ok_or_else(|| damaged("the end of the archive is missing"))
}

/// What some formats write in front of the header proper.
#[derive(Default)]
struct Notes {
    name: Option<Vec<u8>>,
    target: Option<Vec<u8>>,
    size: Option<u64>,
    modified: Option<i64>,
    accessed: Option<i64>,
    created: Option<i64>,
    /// Names, or numbers that did not fit into the header.
    owner: Option<Arc<str>>,
    group: Option<Arc<str>>,
    owner_number: Option<u64>,
    group_number: Option<u64>,
    /// Whether there were any in the newest format.
    is_pax: bool,
    real_size: Option<u64>,
    pieces: Vec<Piece>,
    /// Whether the list of pieces is at the beginning of the data.
    has_map: bool,
}

impl Notes {
    fn parse(&mut self, text: &[u8]) {
        self.is_pax = true;
        for note in PaxExtensions::new(text).flatten() {
            let value = note.value_bytes();
            let number = || str::from_utf8(value).ok()?.trim().parse().ok();
            match note.key_bytes() {
                b"path" if self.name.is_none() => self.name = Some(value.to_vec()),
                b"linkpath" => self.target = Some(value.to_vec()),
                b"size" => self.size = number(),
                b"mtime" => self.modified = note.value().ok().and_then(milliseconds),
                b"atime" => self.accessed = note.value().ok().and_then(milliseconds),
                b"LIBARCHIVE.creationtime" => {
                    self.created = note.value().ok().and_then(milliseconds);
                }
                b"uname" => self.owner = label(value),
                b"gname" => self.group = label(value),
                b"uid" => self.owner_number = number(),
                b"gid" => self.group_number = number(),
                // Four ways to write down where holes are, all by GNU tar.
                b"GNU.sparse.name" => self.name = Some(value.to_vec()),
                b"GNU.sparse.realsize" | b"GNU.sparse.size" => self.real_size = number(),
                b"GNU.sparse.major" => self.has_map = value == b"1",
                b"GNU.sparse.offset" => {
                    let offset = number().unwrap_or(u64::MAX);
                    self.pieces.push(Piece { offset, len: 0 });
                }
                b"GNU.sparse.numbytes" => {
                    if let (Some(piece), Some(len)) = (self.pieces.last_mut(), number()) {
                        piece.len = len;
                    }
                }
                b"GNU.sparse.map" => {
                    let numbers = value.split(|&byte| byte == b',');
                    let numbers = numbers.filter_map(|number| str::from_utf8(number).ok());
                    let numbers: Vec<_> = numbers.filter_map(|text| text.parse().ok()).collect();
                    self.pieces = pieces(&numbers);
                }
                _ => {}
            }
        }
    }
}

fn pieces(numbers: &[u64]) -> Vec<Piece> {
    let pairs = numbers.as_chunks::<2>().0.iter();
    pairs.map(|&[offset, len]| Piece { offset, len }).collect()
}

/// `None` if it is empty.
fn label(bytes: &[u8]) -> Option<Arc<str>> {
    (!bytes.is_empty()).then(|| String::from_utf8_lossy(bytes).into())
}

fn milliseconds(seconds: &str) -> Option<i64> {
    let seconds: f64 = seconds.parse().ok()?;
    Some((seconds * 1000.0).floor() as i64)
}

/// What is in the archive, before the encoding of the names is known.
#[derive(Default)]
struct Found {
    items: Vec<(Vec<u8>, Item, Option<Vec<u8>>)>,
    parts: Vec<Part>,
}

impl Found {
    fn read(&mut self, input: &mut impl Skip) -> Result<()> {
        let mut position = 0;
        let mut notes = Notes::default();
        while let Some(block) = read_block(input)? {
            position += BLOCK as u64;
            if block == [0; BLOCK] {
                return Ok(());
            }
            if !is_header(&block) {
                return Err(damaged("a file has no valid header"));
            }
            let header = Header::from_byte_slice(&block);
            let kind = header.entry_type();
            let size = header.entry_size().map_err(explain)?;
            // What this header has in front of the next one.
            let mut note = |limit| -> Result<Vec<u8>> {
                if size > limit {
                    return Err(damaged("the name of a file is too long"));
                }
                let mut text = Vec::new();
                input.take(size).read_to_end(&mut text).map_err(explain)?;
                skip(input, padding(size))?;
                position += size + padding(size);
                Ok(text)
            };
            let until_zero = |mut text: Vec<u8>| {
                let end = text.iter().position(|&byte| byte == 0);
                text.truncate(end.unwrap_or(text.len()));
                text
            };
            match kind {
                EntryType::GNULongName => notes.name = Some(until_zero(note(NOTES)?)),
                EntryType::GNULongLink => notes.target = Some(until_zero(note(NOTES)?)),
                EntryType::XHeader => notes.parse(&note(NOTES)?),
                _ => {
                    let notes = std::mem::take(&mut notes);
                    position = self.add(header, notes, position, input)?;
                }
            }
            if self.items.len() > ITEMS {
                return Err(VfsError::new(ErrorKind::Unsupported, "too many files"));
            }
        }
        // Not every program marks the end.
        Ok(())
    }

    /// Adds what the header describes, and returns the position after its data.
    fn add(
        &mut self,
        header: &Header,
        mut notes: Notes,
        mut position: u64,
        input: &mut impl Skip,
    ) -> Result<u64> {
        let kind = header.entry_type();
        let mut real_size = notes.real_size;
        if let Some(header) = header.as_gnu().filter(|_| kind.is_gnu_sparse()) {
            position += read_pieces(header, &mut notes.pieces, input)?;
            real_size = Some(header.real_size().map_err(explain)?);
        }
        let name = notes.name.unwrap_or_else(|| header.path_bytes().into());
        let content = match kind {
            EntryType::Directory => Content::Folder,
            EntryType::Symlink => Content::Link(String::new()),
            EntryType::Link => Content::Same(String::new()),
            EntryType::Char | EntryType::Block | EntryType::Fifo => Content::Other,
            kind => match kind.as_byte() {
                // A list of what was in a folder at some time.
                b'D' => Content::Folder,
                // General notes, the label of a tape, and the rest of a file that began on
                // another one.
                b'g' | b'V' | b'M' | b'N' => {
                    let size = header.entry_size().map_err(explain)?;
                    skip(input, size + padding(size))?;
                    return Ok(position + size + padding(size));
                }
                // Old archives mark folders like this.
                _ if name.ends_with(b"/") => Content::Folder,
                _ => Content::File(self.parts.len()),
            },
        };
        // For links and devices, some programs write down a size without any data.
        let has_data = match content {
            Content::File(_) | Content::Folder => true,
            Content::Same(_) => notes.is_pax,
            Content::Link(_) | Content::Other => false,
        };
        let size = notes.size.map_or_else(|| header.entry_size(), Ok);
        let size = size
            .map_err(explain)?
            .min(if has_data { u64::MAX } else { 0 });
        let end = size
            .checked_add(padding(size))
            .and_then(|size| size.checked_add(position))
            .ok_or_else(|| damaged("a file is larger than possible"))?;

        let mut part = Part {
            start: position,
            size: Some(size),
            pieces: None,
        };
        if notes.has_map && real_size.is_some() {
            let (found, len) = read_map(input, size)?;
            notes.pieces = found;
            part.start += len;
            skip(input, end - part.start)?;
        } else {
            skip(input, end - position)?;
        }
        if let Some(real_size) = real_size {
            let stored = position + size - part.start;
            part.pieces = Some(checked(notes.pieces, stored, real_size)?);
            part.size = Some(real_size);
        }

        let rough = || i64::try_from(header.mtime().ok()?).ok()?.checked_mul(1000);
        let owner = || header.username_bytes().and_then(label);
        let group = || header.groupname_bytes().and_then(label);
        let number = |id: Option<u64>| Some(id?.to_string().into());
        let owner_number = || number(notes.owner_number.or_else(|| header.uid().ok()));
        let group_number = || number(notes.group_number.or_else(|| header.gid().ok()));
        let mut item = Item {
            content,
            size: 0,
            modified: notes.modified.or_else(rough),
            mode: header.mode().ok().map(|mode| mode & 0o777),
            created: notes.created,
            accessed: notes.accessed,
            owner: notes.owner.or_else(owner).or_else(owner_number),
            group: notes.group.or_else(group).or_else(group_number),
            ..Item::default()
        };
        if let Content::File(_) = item.content {
            item.size = part.size.unwrap_or_default();
            self.parts.push(part);
        }
        let target = notes
            .target
            .or_else(|| Some(header.link_name_bytes()?.into()));
        self.items.push((name, item, target));
        Ok(end)
    }

    fn add_single(&mut self, name: &str, size: u64, modified: Option<i64>) {
        let name = match name.rfind('.') {
            Some(dot) if dot > 0 => &name[..dot],
            _ => name,
        };
        self.parts.push(Part::default());
        let item = Item {
            content: Content::File(0),
            size,
            modified,
            ..Item::default()
        };
        self.items.push((name.into(), item, None));
    }

    fn finish(
        self,
        data: Data,
        request: &FileRequest,
        damage: Option<VfsError>,
    ) -> Result<Listing> {
        let all = self.items.iter();
        let all = all.flat_map(|(name, _, target)| [Some(name), target.as_ref()]);
        let all = all.flatten().map(Vec::as_slice);
        let names = Names::new(request.get("names"), all, &request.language, false);
        let mut tree = Tree::new();
        let is_stored = matches!(data, Data::Plain(_));
        for (name, mut item, target) in self.items {
            item.is_stored = is_stored;
            if let Content::Link(place) | Content::Same(place) = &mut item.content {
                *place = names.decode(&target.unwrap_or_default());
            }
            tree.add(&names.decode(&name), item)?;
        }
        tree.connect();
        let contents = Tar {
            data,
            parts: self.parts,
        };
        Ok(Listing {
            tree,
            contents: Arc::new(contents),
            damage,
        })
    }
}

fn skip(input: &mut impl Skip, count: u64) -> Result<()> {
    input.skip(count).map_err(explain)
}

/// Data is filled up to whole blocks.
fn padding(size: u64) -> u64 {
    size.wrapping_neg() % BLOCK as u64
}

/// Reads the rest of the pieces after a header in the old format of GNU tar. Returns how
/// many bytes that were.
fn read_pieces(
    header: &tar::GnuHeader,
    pieces: &mut Vec<Piece>,
    input: &mut impl Skip,
) -> Result<u64> {
    let mut add = |all: &[tar::GnuSparseHeader]| -> io::Result<()> {
        for piece in all.iter().filter(|piece| !piece.is_empty()) {
            pieces.push(Piece {
                offset: piece.offset()?,
                len: piece.length()?,
            });
        }
        Ok(())
    };
    add(&header.sparse).map_err(explain)?;
    let mut goes_on = header.is_extended();
    let mut len = 0;
    while goes_on {
        let mut more = GnuExtSparseHeader::new();
        *more.as_mut_bytes() = need_block(input)?;
        len += BLOCK as u64;
        if len > NOTES {
            return Err(damaged("a file has too many holes"));
        }
        add(more.sparse()).map_err(explain)?;
        goes_on = more.is_extended();
    }
    Ok(len)
}

/// Reads the list at the beginning of the data in the new format: how many pieces there
/// are, and their offsets and lengths, each on a line. Returns how many bytes that were.
fn read_map(input: &mut impl Skip, size: u64) -> Result<(Vec<Piece>, u64)> {
    let mut text = Vec::new();
    let mut numbers = Vec::new();
    let mut len = 0;
    while numbers
        .first()
        .is_none_or(|count: &u64| (numbers.len() as u64 - 1) / 2 < *count)
    {
        if len + BLOCK as u64 > size.min(NOTES) {
            return Err(damaged("a file has too many holes"));
        }
        text.extend(need_block(input)?);
        len += BLOCK as u64;
        while let Some(end) = text.iter().position(|&byte| byte == b'\n') {
            let line: Vec<_> = text.drain(..=end).collect();
            let number = str::from_utf8(&line[..end]).ok();
            let number = number.and_then(|number| number.parse().ok());
            numbers.push(number.ok_or_else(|| damaged("the holes of a file make no sense"))?);
            if numbers.len() as u64 > numbers[0].saturating_mul(2) {
                break;
            }
        }
    }
    Ok((pieces(&numbers[1..]), len))
}

/// Makes sure that the pieces are in order, and that there is data for all of them.
fn checked(pieces: Vec<Piece>, stored: u64, size: u64) -> Result<Arc<[Piece]>> {
    let mut end = 0;
    let mut sum = 0u64;
    for piece in &pieces {
        let is_right = piece.offset >= end;
        end = piece.offset.saturating_add(piece.len);
        sum = sum.saturating_add(piece.len);
        if !is_right || end > size || sum > stored {
            return Err(damaged("the holes of a file make no sense"));
        }
    }
    Ok(pieces.into())
}
