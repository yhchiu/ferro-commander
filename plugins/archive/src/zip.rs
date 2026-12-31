//! Zip archives.

mod change;
pub mod raw;

use crate::{
    error::{explain, needs_password, unpacking_failed},
    idle::Idle,
    names::Names,
    pack::Level,
    password,
    places::{self, Packed, Places, Unpacking, Wrapping},
    secret::Secret,
    skip,
    source::{File, Source},
    tree::{Content, Item, Tree},
};
use change::ZipFs;
use ferro_plugin::{FileRequest, User, keys, vfs::*};
use jiff::{civil, tz::TimeZone};
use raw::Header;
use std::{
    collections::VecDeque,
    io::{self, Read, Seek, SeekFrom},
    mem::ManuallyDrop,
    sync::{Arc, Mutex, PoisonError, Weak},
};
use zip::{
    CompressionMethod, System, ZipArchive, ZipReadOptions,
    read::{OwnedZipFileEntry, ZipFile},
    result::ZipError,
};

/// Links are not longer than this.
const LINK: u64 = 4096;
/// Bytes in front of the name and the data of a file.
const HEADER: u64 = 30;
/// For so many files, the places are kept from which unpacking can begin.
const FILES: usize = 4;
/// A file up to this size is read completely to find out whether a password is right.
const TRIED: u64 = 1 << 20;

pub fn is_zip(start: &[u8]) -> bool {
    // The second is the beginning of an empty archive, the last of a part.
    [b"PK\x03\x04", b"PK\x05\x06", b"PK\x07\x08"]
        .iter()
        .any(|magic| start.starts_with(*magic))
}

/// Whether there is a list of files at the end, which is where it belongs.
pub fn has_list(file: &File) -> io::Result<bool> {
    // It is followed by a comment only, which cannot be longer than this.
    let start = file.len().saturating_sub(65_535 + 22);
    let mut end = Vec::new();
    file.slice(start, file.len()).read_to_end(&mut end)?;
    Ok(end.windows(4).any(|window| window == b"PK\x05\x06"))
}

fn explain_zip(error: ZipError) -> VfsError {
    match error {
        ZipError::Io(error) => explain(error),
        ZipError::InvalidArchive(text) => VfsError::new(ErrorKind::Damaged, text),
        ZipError::InvalidPassword => {
            VfsError::new(ErrorKind::AuthFailed, "the password is not right")
        }
        ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => needs_password(),
        ZipError::CompressionMethodNotSupported(method) => VfsError::new(
            ErrorKind::Unsupported,
            format!("this is compressed with an unknown method, number {method}"),
        ),
        error => VfsError::new(ErrorKind::Unsupported, error.to_string()),
    }
}

/// Opens an archive in the file system `around`.
pub fn open(
    file: File,
    around: Arc<dyn Vfs>,
    request: &FileRequest,
    user: &dyn User,
) -> Result<Box<dyn Vfs>> {
    let mut zip = read(file)?;
    let choices = &mut Choices {
        names: Names::new(
            request.get("names"),
            zip.entries.iter().map(|entry| entry.name_raw()),
            &request.language,
            zip.entries.first().is_some_and(is_dos),
        ),
        // New files can be encrypted even if the old ones are not.
        password: Some(request.get(keys::PASSWORD).to_owned()).filter(|it| !it.is_empty()),
        level: Level::of(request),
    };
    if zip.is_encrypted() {
        let is_right = |password: &str| zip.is_right(password);
        choices.password = password::find(request, user, false, is_right)?;
    }
    zip.choices = choices.clone();
    Ok(Box::new(ZipFs::new(zip, around, request.path.clone())?))
}

fn is_dos(entry: &OwnedZipFileEntry) -> bool {
    entry.system() != System::Unix
}

/// Whether the data are in the archive as they are.
fn is_stored(entry: &OwnedZipFileEntry) -> bool {
    entry.compression() == CompressionMethod::Stored && !entry.encrypted()
}

/// Reads the list of files.
fn read(file: File) -> Result<Zip> {
    let archive = ZipArchive::new(file.read_at(0)).map_err(explain_zip)?;
    let mut entries = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let entry = archive.by_index_data(index).map_err(explain_zip)?;
        entries.push(OwnedZipFileEntry::from(entry));
    }
    let first = entries.iter().map(|entry| entry.header_start()).min();
    let list = archive.central_directory_start();
    Ok(Zip {
        has_others: archive.offset() != 0 || first.unwrap_or(list) != 0,
        list,
        comment: archive.comment().into(),
        file,
        last: Arc::default(),
        packed: Mutex::default(),
        idle: Arc::new(Idle::new()),
        entries: Arc::new(entries),
        choices: Choices {
            names: Names::Dos,
            password: None,
            level: Level::Normal,
        },
    })
}

/// The folders in the archive, and the place of every entry.
fn arrange(zip: &Zip) -> Result<(Tree, Vec<usize>)> {
    let names = zip.choices.names;
    let mut headers = zip.file.read_at(0);
    let mut tree = Tree::new();
    let mut places = Vec::with_capacity(zip.entries.len());
    for (index, entry) in zip.entries.iter().enumerate() {
        let mut path = names.decode(entry.name_raw());
        if is_dos(entry) && !path.contains('/') {
            // Some programs for Windows do it wrong.
            path = path.replace('\\', "/");
        }
        let content = if entry.is_dir() || path.ends_with('/') {
            Content::Folder
        } else if entry.is_symlink() {
            match zip.link(index) {
                Ok(target) => Content::Link(names.decode(&target)),
                Err(error) => {
                    log::info!("a link cannot be read: {error}");
                    Content::Other
                }
            }
        } else {
            Content::File(index)
        };
        let attributes = entry.external_attributes();
        let mode = (attributes >> 16) & 0o777;
        let extra = extra(entry, &mut headers).unwrap_or_default();
        let item = Item {
            size: if matches!(content, Content::File(_)) {
                entry.size()
            } else {
                0
            },
            content,
            modified: extra.modified.or_else(|| rough_time(entry)),
            mode: Some(mode).filter(|mode| *mode != 0 && !is_dos(entry)),
            is_readonly: is_dos(entry) && attributes & 1 != 0,
            is_hidden: is_dos(entry) && attributes & 2 != 0,
            created: extra.created,
            accessed: extra.accessed,
            owner: extra.owner,
            group: extra.group,
            attributes: Some(attributes & 0xFFFF).filter(|all| is_dos(entry) && *all != 0),
            is_stored: is_stored(entry),
        };
        places.push(tree.add(&path, item)?);
    }
    headers.rest();
    Ok((tree, places))
}

/// The time in the archive proper. It is local time in some place, so another one is
/// better if there is any.
fn rough_time(entry: &OwnedZipFileEntry) -> Option<i64> {
    let time = entry.last_modified()?;
    let date = civil::Date::new(
        time.year().try_into().ok()?,
        time.month().try_into().ok()?,
        time.day().try_into().ok()?,
    );
    let clock = civil::Time::new(
        time.hour().try_into().ok()?,
        time.minute().try_into().ok()?,
        time.second().try_into().ok()?,
        0,
    );
    let time = date.ok()?.to_datetime(clock.ok()?);
    let time = time.to_zoned(TimeZone::system()).ok()?;
    Some(time.timestamp().as_millisecond())
}

/// What some programs add to the list of files. The times are milliseconds since the Unix
/// epoch.
#[derive(Default)]
struct Extra {
    modified: Option<i64>,
    created: Option<i64>,
    accessed: Option<i64>,
    owner: Option<Arc<str>>,
    group: Option<Arc<str>>,
}

fn extra(entry: &OwnedZipFileEntry, headers: &mut Source) -> io::Result<Extra> {
    let number = |bytes: &[u8]| {
        bytes
            .iter()
            .rev()
            .fold(0, |sum, &byte| sum << 8 | u64::from(byte))
    };
    headers.seek(SeekFrom::Start(entry.central_header_start()))?;
    let mut header = [0; 46];
    headers.read_exact(&mut header)?;
    headers.seek_relative(number(&header[28..30]) as i64)?;
    let mut extra = vec![0; number(&header[30..32]) as usize];
    headers.read_exact(&mut extra)?;
    let mut rest = extra.as_slice();
    let mut found = Extra::default();
    while let Some((head, tail)) = rest.split_at_checked(4) {
        let Some((data, tail)) = tail.split_at_checked(number(&head[2..]) as usize) else {
            break;
        };
        rest = tail;
        match (number(&head[..2]), data) {
            // Seconds since 1970, if the first bit says so.
            (0x5455, [flags, time @ ..]) if flags & 1 != 0 && time.len() >= 4 => {
                let seconds = number(&time[..4]) as u32 as i32;
                found.modified = found.modified.or(Some(i64::from(seconds) * 1000));
            }
            // 100 nanoseconds since 1601.
            (0x000A, [_, _, _, _, 1, 0, 24, 0, time @ ..]) if time.len() >= 8 => {
                let mut times = time.chunks_exact(8).map(|time| {
                    let time = number(time) / 10_000;
                    time.checked_signed_diff(11_644_473_600_000)
                        .filter(|_| time != 0)
                });
                found.modified = times.next().flatten();
                found.accessed = times.next().flatten();
                found.created = times.next().flatten();
            }
            // The numbers of the user and the group, each with its length in front.
            (0x7875, [1, len, rest @ ..]) => {
                let Some((user, rest)) = rest.split_at_checked(*len as usize) else {
                    continue;
                };
                let group = rest.split_first();
                let group = group.and_then(|(len, rest)| rest.get(..*len as usize));
                let id = |bytes: &[u8]| (bytes.len() <= 8).then(|| number(bytes));
                let known = |id: u64| Some(id.to_string().into());
                found.owner = id(user).and_then(known);
                found.group = group.and_then(id).and_then(known);
            }
            _ => {}
        }
    }
    Ok(found)
}

/// What does not depend on the state of the archive.
#[derive(Clone)]
struct Choices {
    names: Names,
    password: Option<String>,
    /// For new files.
    level: Level,
}

struct Zip {
    file: File,
    entries: Arc<Vec<OwnedZipFileEntry>>,
    /// Where the data of the stored file begin that was read last. Whoever reads an archive
    /// in this one jumps to many places in it.
    last: Arc<Mutex<Option<(usize, u64)>>>,
    /// Large files that were not read from the beginning. The last one is at the end.
    packed: Mutex<VecDeque<(usize, Option<Arc<Packed>>)>>,
    /// Whoever looks at a file reads it in pieces.
    idle: Arc<Idle<Left>>,
    choices: Choices,
    comment: Box<[u8]>,
    /// Where the list of files begins.
    list: u64,
    /// Whether something else is in front of the files, such as a program that unpacks
    /// them.
    has_others: bool,
}

impl Zip {
    fn is_encrypted(&self) -> bool {
        self.entries.iter().any(|entry| entry.encrypted())
    }

    fn unzip(&self, index: usize, password: Option<&str>) -> Result<Unzipping> {
        let entry = &self.entries[index];
        let mut source = self.file.read_at(entry.header_start());
        // The header in front of the data has the name once more.
        let header = HEADER + entry.name_raw().len() as u64;
        let data = entry.header_start().saturating_add(header);
        source.hold(data.saturating_add(entry.compressed_size()))?;
        Unzipping::new(&self.entries, index, source, password)
    }

    /// Does not keep the archive open until somebody reads it again.
    fn close(&self) {
        drop(self.idle.take(|_| true));
        self.file.close();
    }

    fn link(&self, index: usize) -> Result<Vec<u8>> {
        let mut target = Vec::new();
        let unzipping = self.unzip(index, self.choices.password.as_deref())?;
        let result = unzipping.take(LINK).read_to_end(&mut target);
        result.map_err(explain)?;
        Ok(target)
    }

    /// Tries a password with the smallest file.
    fn is_right(&self, password: &str) -> Result<bool> {
        let encrypted = self.entries.iter().enumerate();
        let encrypted = encrypted.filter(|(_, entry)| entry.encrypted());
        let smallest = encrypted.min_by_key(|(_, entry)| entry.compressed_size());
        let Some((index, entry)) = smallest else {
            return Ok(true);
        };
        let mut unzipping = match self.unzip(index, Some(password)) {
            Err(error) if error.kind == ErrorKind::AuthFailed => return Ok(false),
            unzipping => unzipping?,
        };
        // The old way of encrypting notices only most of the wrong ones at once.
        if entry.size() > TRIED {
            return Ok(true);
        }
        match io::copy(&mut unzipping, &mut io::sink()).map_err(explain) {
            Ok(_) => Ok(true),
            Err(error) if error.kind == ErrorKind::Damaged => Ok(false),
            Err(error) => Err(error),
        }
    }
}

impl Zip {
    fn open(&self, number: usize, offset: u64) -> Result<ReadStream> {
        let entry = &self.entries[number];
        let slice = |data: u64| -> Result<ReadStream> {
            let end = data + entry.size();
            let start = (data + offset).min(end);
            Ok(Box::new(self.file.open_slice(start, end)?))
        };
        let last = || self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let known = last().filter(|(last, _)| *last == number && offset > 0);
        if let Some((_, data)) = known {
            return slice(data);
        }
        // If it is of no use, this gives back the connection to a server that it has.
        let left = self.idle.take(|_| true);
        let mut left = left.filter(|left| left.number == number && left.position <= offset);
        if offset > 0
            && let Some(packed) = self.packed(number, &mut left)?
        {
            let left = left.and_then(|left| match left.contents {
                Contents::Any(_) => None,
                Contents::Packed(it) => (left.position >= packed.nearest(offset)).then_some(it),
            });
            let contents = left.map_or_else(|| packed.unpack(offset).map(Box::new), Ok)?;
            let position = contents.position();
            return Ok(self.unpacked(number, Contents::Packed(contents), position, offset));
        }
        let (unzipping, position) = match left {
            Some(Left {
                contents: Contents::Any(unzipping),
                position,
                ..
            }) => (unzipping, position),
            _ => (self.unzip(number, self.choices.password.as_deref())?, 0),
        };
        if is_stored(entry) {
            let data = unzipping.file.data_start().filter(|_| offset > 0);
            let Some(data) = data else {
                return Ok(Box::new(skip::Reader::new(unzipping, position, offset)));
            };
            drop(unzipping);
            *last() = Some((number, data));
            return slice(data);
        }
        Ok(self.unpacked(number, Contents::Any(unzipping), position, offset))
    }

    fn unpacked(
        &self,
        number: usize,
        contents: Contents,
        position: u64,
        offset: u64,
    ) -> ReadStream {
        Box::new(Unpacked {
            data: Some(skip::Reader::new(contents, position, offset)),
            number,
            size: self.entries[number].size(),
            idle: Arc::downgrade(&self.idle),
        })
    }

    /// The data of a large file, if unpacking them can begin in the middle. Finding that out
    /// takes the connection from whoever has it.
    fn packed(&self, number: usize, left: &mut Option<Left>) -> Result<Option<Arc<Packed>>> {
        let entry = &self.entries[number];
        if entry.size() <= places::DISTANCE || entry.compression() != CompressionMethod::Deflated {
            return Ok(None);
        }
        let all = || self.packed.lock().unwrap_or_else(PoisonError::into_inner);
        let mut known = all();
        if let Some(index) = known.iter().position(|(known, _)| *known == number) {
            let found = known.remove(index);
            known.extend(found);
            return Ok(known.back().and_then(|(_, packed)| packed.clone()));
        }
        drop(known);
        drop(left.take());
        let mut source = self.file.read_at(entry.header_start());
        let packed = self.find(entry, &mut source);
        source.rest();
        let packed = packed?.map(Arc::new);
        let mut known = all();
        while known.len() >= FILES {
            known.pop_front();
        }
        known.push_back((number, packed.clone()));
        Ok(packed)
    }

    fn find(&self, entry: &OwnedZipFileEntry, source: &mut Source) -> Result<Option<Packed>> {
        let header = Header::read(source, true)?;
        let mut start = entry.header_start() + header.len() as u64;
        let mut end = start.saturating_add(entry.compressed_size());
        let mut checksum = Some(entry.crc32());
        let mut secret = None;
        if entry.encrypted() {
            let (Some(aes), Some(password)) = (header.aes(), &self.choices.password) else {
                return Ok(None);
            };
            let Some(length) = Secret::header(aes.strength) else {
                return Ok(None);
            };
            let mut proof = vec![0; length];
            source.read_exact(&mut proof).map_err(explain)?;
            let found = Secret::new(aes.strength, &proof, password);
            secret = Some(found.ok_or_else(|| explain_zip(ZipError::InvalidPassword))?);
            checksum = checksum.filter(|_| aes.has_checksum);
            start += length as u64;
            end = end.saturating_sub(Secret::SEAL);
        }
        Ok((start <= end).then(|| Packed {
            file: self.file.clone(),
            start,
            end,
            wrapping: Wrapping::Nothing { checksum },
            secret,
            places: Places::new(),
        }))
    }
}

/// What is in a file.
enum Contents {
    Any(Unzipping),
    /// Unpacking this did not necessarily begin at the beginning.
    Packed(Box<Unpacking>),
}

impl Read for Contents {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Any(it) => it.read(data),
            Self::Packed(it) => it.read(data),
        }
    }
}

/// A file that somebody has stopped to read.
struct Left {
    contents: Contents,
    number: usize,
    position: u64,
}

/// The contents of a file. Whoever reads on where this ends does not have to begin again.
struct Unpacked {
    /// `None` after an error.
    data: Option<skip::Reader<Contents>>,
    number: usize,
    size: u64,
    idle: Weak<Idle<Left>>,
}

impl Read for Unpacked {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let Some(stream) = &mut self.data else {
            return Err(unpacking_failed(io::ErrorKind::InvalidData.into()));
        };
        let result = stream.read(data);
        let is_failure = |error: &io::Error| error.kind() != io::ErrorKind::Interrupted;
        if result.as_ref().is_err_and(is_failure) {
            self.data = None;
        }
        result
    }
}

impl Drop for Unpacked {
    fn drop(&mut self) {
        let data = self.data.take().filter(|data| data.position < self.size);
        if let (Some(data), Some(idle)) = (data, self.idle.upgrade()) {
            idle.put(Left {
                position: data.position,
                contents: data.data,
                number: self.number,
            });
        }
    }
}

/// A file that is being unpacked, together with everything it needs for that.
struct Unzipping {
    /// Refers to the other two.
    file: ManuallyDrop<ZipFile<'static, Source>>,
    source: *mut Source,
    _entries: Arc<Vec<OwnedZipFileEntry>>,
}

// SAFETY: the pointer owns a `Source`, which can be sent.
unsafe impl Send for Unzipping {}

impl Unzipping {
    fn new(
        entries: &Arc<Vec<OwnedZipFileEntry>>,
        index: usize,
        source: Source,
        password: Option<&str>,
    ) -> Result<Self> {
        let entries = entries.clone();
        let source = Box::into_raw(Box::new(source));
        // SAFETY: the list is not changed, and stays where it is as long as `entries`
        // exists, which is longer than `file` does.
        let all: &'static Vec<OwnedZipFileEntry> = unsafe { &*Arc::as_ptr(&entries) };
        let entry = all[index].as_ref();
        // SAFETY: nobody else has the pointer, and it is used again only after `file` is
        // gone.
        let reader = unsafe { &mut *source };
        let options = ZipReadOptions::new().password(password.map(str::as_bytes));
        match entry.with_reader(reader, options) {
            Ok(file) => Ok(Self {
                file: ManuallyDrop::new(file),
                source,
                _entries: entries,
            }),
            Err(error) => {
                // SAFETY: it was made above, and nothing refers to it anymore.
                drop(unsafe { Box::from_raw(source) });
                Err(explain_zip(error))
            }
        }
    }
}

impl Read for Unzipping {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.file.read(data).map_err(unpacking_failed)
    }
}

impl Drop for Unzipping {
    fn drop(&mut self) {
        // SAFETY: neither is used again, and `file`, which refers to `source`, goes first.
        let source = unsafe {
            ManuallyDrop::drop(&mut self.file);
            Box::from_raw(self.source)
        };
        source.rest();
    }
}
