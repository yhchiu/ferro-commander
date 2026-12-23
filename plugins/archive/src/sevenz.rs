//! 7z archives. Their files are in blocks, each of which is compressed as one piece.

use crate::{
    Contents, Listing,
    compressed::MEMORY,
    error::{explain, needs_password},
    password, pipe,
    solid::{Solid, Unpacker},
    source::File,
    tree::{Content, Item, Tree},
};
use ferro_plugin::{FileRequest, User, vfs::*};
use sevenz_rust2::{Archive, ArchiveEntry, BlockDecoder, Error, Password};
use std::{
    io::{self, Read},
    sync::Arc,
};

pub const SIGNATURE: &[u8] = b"7z\xBC\xAF\x27\x1C";

/// How much is unpacked to find out whether a password is right.
const TRIED: u64 = 16 << 20;
/// How much may have to be unpacked to find out where links lead.
const FOR_LINKS: u64 = 256 << 20;
/// Links are not longer than this.
const LINK: u64 = 4096;

fn explain_7z(error: Error) -> VfsError {
    match error {
        Error::Io(error, _) | Error::MaybeBadPassword(error) => explain(error),
        Error::PasswordRequired => needs_password(),
        Error::UnsupportedCompressionMethod(name) => VfsError::new(
            ErrorKind::Unsupported,
            format!("this is compressed with an unknown method, {name}"),
        ),
        Error::MaxMemLimited { .. } => explain(io::ErrorKind::OutOfMemory.into()),
        Error::Unsupported(_) | Error::ExternalUnsupported | Error::UnsupportedVersion { .. } => {
            VfsError::new(ErrorKind::Unsupported, error.to_string())
        }
        error => VfsError::new(ErrorKind::Damaged, error.to_string()),
    }
}

/// Whether an error may come from a wrong password. A connection that broke does not.
fn is_nonsense(error: &VfsError) -> bool {
    use ErrorKind::{AuthFailed, Damaged, Unsupported};
    matches!(error.kind, AuthFailed | Damaged | Unsupported)
}

struct Source {
    file: File,
    archive: Archive,
    password: Password,
}

impl Source {
    fn read(file: &File, password: Password) -> Result<Self, Error> {
        let mut source = file.read_at(0);
        let archive = Archive::read_with_memory_limit(&mut source, &password, MEMORY as usize)?;
        source.rest();
        Ok(Self {
            file: file.clone(),
            archive,
            password,
        })
    }

    /// Goes through the files of a block as long as `each` returns `true`.
    fn unpack(
        &self,
        block: usize,
        mut each: impl FnMut(&ArchiveEntry, &mut dyn Read) -> Result<bool, Error>,
    ) -> Result<()> {
        let mut source = self.file.read_at(0);
        let decoder = BlockDecoder::new_with_memory_limit(
            1,
            MEMORY as usize,
            block,
            &self.archive,
            &self.password,
            &mut source,
        );
        decoder.for_each_entries(&mut each).map_err(explain_7z)?;
        source.rest();
        Ok(())
    }

    /// Tries the password with the file that takes the least.
    fn is_right(&self, places: &[Place]) -> Result<bool> {
        let encrypted = places.iter().enumerate();
        let encrypted = encrypted.filter(|(index, _)| self.archive.is_file_encrypted(*index));
        let Some((_, place)) = encrypted.min_by_key(|(_, place)| place.start + place.size) else {
            return Ok(true);
        };
        let mut left = (place.start + place.size).min(TRIED);
        let result = self.unpack(place.block, |_, data| {
            left -= io::copy(&mut data.take(left), &mut io::sink())?;
            // The checksum is verified at the very end.
            Ok(left > 0 || data.read(&mut [0])? > 0)
        });
        match result {
            Ok(()) => Ok(true),
            Err(error) if is_nonsense(&error) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

/// Where a file is. Files without contents are nowhere.
#[derive(Debug, Clone, Copy)]
struct Place {
    block: usize,
    /// Position in the unpacked block.
    start: u64,
    size: u64,
    checksum: Option<u32>,
}

fn places(archive: &Archive) -> Vec<Place> {
    let mut lengths = vec![0; archive.blocks.len()];
    let blocks = archive.stream_map.file_block_index.iter();
    let files = archive.files.iter().zip(blocks);
    let places = files.map(|(entry, block)| {
        let block = block.unwrap_or_default();
        let size = if entry.has_stream { entry.size } else { 0 };
        let start = lengths.get(block).copied().unwrap_or(0);
        if let Some(length) = lengths.get_mut(block) {
            *length += size;
        }
        Place {
            block,
            start,
            size,
            checksum: entry.has_crc.then_some(entry.crc as u32),
        }
    });
    places.collect()
}

struct SevenZ {
    places: Vec<Place>,
    blocks: Vec<Arc<Solid>>,
}

impl Contents for SevenZ {
    fn open(&self, number: usize, offset: u64) -> Result<ReadStream> {
        let place = self.places[number];
        if offset >= place.size {
            return Ok(Box::new(io::empty()));
        }
        let end = place.start + place.size;
        let stream = self.blocks[place.block].read(place.start + offset, Some(end))?;
        Ok(match place.checksum.filter(|_| offset == 0) {
            None => stream,
            Some(checksum) => Box::new(Verified {
                stream,
                left: place.size,
                hasher: crc32fast::Hasher::new(),
                checksum,
            }),
        })
    }
}

/// Fails at the end if the data has another checksum. Unpacking a block notices that as
/// well, but only after the last file that somebody reads.
struct Verified {
    stream: ReadStream,
    left: u64,
    hasher: crc32fast::Hasher,
    checksum: u32,
}

impl Read for Verified {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let count = self.stream.read(data)?;
        self.hasher.update(&data[..count]);
        self.left = self.left.saturating_sub(count as u64);
        if self.left == 0 && self.hasher.clone().finalize() != self.checksum {
            return Err(VfsError::new(ErrorKind::Damaged, "the checksum is wrong").into());
        }
        Ok(count)
    }
}

pub fn open(file: File, request: &FileRequest, user: &dyn User) -> Result<Listing> {
    let source = match Source::read(&file, Password::empty()) {
        Ok(mut source) => {
            let places = places(&source.archive);
            let mut files = 0..places.len();
            if files.any(|index| source.archive.is_file_encrypted(index)) {
                let password = password::find(request, user, false, |password| {
                    source.password = Password::new(password);
                    source.is_right(&places)
                })?;
                source.password = password.as_deref().map(Password::new).unwrap_or_default();
            }
            source
        }
        // The names are encrypted as well.
        Err(Error::PasswordRequired) => {
            let mut found = None;
            password::find(request, user, true, |password| {
                match Source::read(&file, Password::new(password)).map_err(explain_7z) {
                    Ok(source) => found = Some(source),
                    Err(error) if is_nonsense(&error) => {}
                    Err(error) => return Err(error),
                }
                Ok(found.is_some())
            })?;
            found.ok_or_else(needs_password)?
        }
        Err(error) => return Err(explain_7z(error)),
    };

    let source = Arc::new(source);
    let places = places(&source.archive);
    let blocks = 0..source.archive.blocks.len();
    let blocks = blocks.map(|block| {
        let source = source.clone();
        let begin = move || -> Result<Unpacker> {
            let source = source.clone();
            let unpacked = pipe::read_from(move |out| {
                let result = source.unpack(block, |_, data| {
                    io::copy(data, out)?;
                    Ok(true)
                });
                result.map_err(io::Error::from)
            });
            Ok(Box::new(unpacked?))
        };
        Solid::new(begin, None)
    });
    let contents = SevenZ {
        blocks: blocks.collect(),
        places,
    };
    let mut tree = Tree::new();
    let mut left_for_links = FOR_LINKS;
    for (index, entry) in source.archive.files.iter().enumerate() {
        if entry.is_anti_item {
            // It says that a file should be deleted.
            continue;
        }
        let place = contents.places[index];
        let attributes = Some(entry.windows_attributes);
        let attributes = attributes.filter(|_| entry.has_windows_attributes);
        let attributes = attributes.unwrap_or_default();
        // The upper half is for Unix if this bit is set.
        let mode = (attributes & 0x8000 != 0).then_some(attributes >> 16);
        let is_link = mode.is_some_and(|mode| mode & 0o170_000 == 0o120_000);
        let content = if entry.is_directory {
            Content::Folder
        } else if is_link && place.size <= LINK && place.start <= left_for_links {
            left_for_links -= place.start;
            let mut target = String::new();
            let mut stream = contents.open(index, 0)?;
            match stream.read_to_string(&mut target) {
                Ok(_) => Content::Link(target),
                Err(error) => {
                    log::info!("a link cannot be read: {error}");
                    Content::Other
                }
            }
        } else {
            Content::File(index)
        };
        let is_file = matches!(content, Content::File(_));
        let time = u64::from(entry.last_modified_date) / 10_000;
        let time = time.checked_signed_diff(11_644_473_600_000);
        let item = Item {
            size: if is_file { place.size } else { 0 },
            content,
            modified: time.filter(|_| entry.has_last_modified_date),
            mode: mode.map(|mode| mode & 0o7777),
            is_readonly: mode.is_none() && attributes & 1 != 0,
            is_hidden: attributes & 2 != 0,
        };
        tree.add(&entry.name, item)?;
    }
    Ok(Listing {
        tree,
        contents: Arc::new(contents),
        damage: None,
    })
}
