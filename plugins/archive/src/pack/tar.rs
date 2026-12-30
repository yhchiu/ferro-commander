//! New tar archives, compressed or not.

use super::{Data, Item, Level, Options, Packer, strength::Strength, target::*};
use bzip2::write::BzEncoder;
use ferro_plugin::{
    temporary::TemporaryFile,
    vfs::{ErrorKind, Result, VfsError, names},
};
use flate2::write::GzEncoder;
use lzma_rust2::{XzOptions, XzWriterMt};
use std::{
    borrow::Cow,
    io::{self, Read, Seek, SeekFrom, Write},
    num::NonZeroU64,
    path::Path,
};
use tar::{Builder, EntryType, Header};

/// Bytes of the target of a link that fit into a header.
const LINK: usize = 100;

/// Something that compresses, and what completes it.
trait Output: Write + Send {
    fn finish(self: Box<Self>) -> Result<()>;
}

struct Compressor<W>(W, fn(W) -> io::Result<Stream>);

impl<W: Write> Write for Compressor<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl<W: Write + Send> Output for Compressor<W> {
    fn finish(self: Box<Self>) -> Result<()> {
        self.1(self.0)?.finish()
    }
}

pub fn packer(kind: &str, target: &Target, options: &Options) -> Result<Box<dyn Packer>> {
    let level = options.level;
    let small = match level {
        Level::Store | Level::Fast => 1,
        Level::Normal => 6,
        Level::Best => 9,
    };
    let output: Box<dyn Output> = match kind {
        "tar" => Box::new(Compressor(target.stream()?, Ok)),
        "tar.gz" => {
            let encoder = GzEncoder::new(target.stream()?, flate2::Compression::new(small));
            Box::new(Compressor(encoder, GzEncoder::finish))
        }
        "tar.bz2" => {
            let encoder = BzEncoder::new(target.stream()?, bzip2::Compression::new(small));
            Box::new(Compressor(encoder, BzEncoder::finish))
        }
        "tar.xz" => {
            let strength = Strength::new(level);
            let mut settings = XzOptions::with_preset(strength.preset);
            settings.lzma_options.dict_size = strength.dictionary;
            settings.set_block_size(NonZeroU64::new(strength.chunk()));
            let mut encoder = XzWriterMt::new(target.stream()?, settings, strength.threads)?;
            encoder.set_cancellation(options.is_given_up.clone())?;
            Box::new(Compressor(encoder, XzWriterMt::finish))
        }
        "tar.zst" => {
            let (level, threads) = match level {
                Level::Store | Level::Fast => (1, 8),
                Level::Normal => (3, 8),
                Level::Best => (19, 4),
            };
            let mut encoder = zstd::stream::write::Encoder::new(target.stream()?, level)?;
            encoder.include_checksum(true)?;
            encoder.multithread(super::strength::threads(threads))?;
            Box::new(Compressor(encoder, zstd::stream::write::Encoder::finish))
        }
        _ => return Err(ErrorKind::Unsupported.into()),
    };
    Ok(Box::new(TarPacker(Builder::new(output))))
}

struct TarPacker(Builder<Box<dyn Output>>);

fn header(item: &Item, kind: EntryType, mode: u32) -> Header {
    let mut header = Header::new_gnu();
    header.set_entry_type(kind);
    header.set_mode(item.mode_or(mode));
    header.set_mtime(u64::try_from(item.modified / 1000).unwrap_or(0));
    header.set_uid(0);
    header.set_gid(0);
    header.set_size(0);
    header
}

/// A name as this system would have it. That keeps names in odd encodings as they were.
#[cfg(unix)]
fn native(name: &str) -> Cow<'_, Path> {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    Cow::Owned(OsString::from_vec(names::encode(name)).into())
}

#[cfg(windows)]
fn native(name: &str) -> Cow<'_, Path> {
    match names::display(name) {
        Cow::Borrowed(name) => Cow::Borrowed(Path::new(name)),
        Cow::Owned(name) => Cow::Owned(name.into()),
    }
}

/// As many bytes as the archive says that the file has.
struct Exactly<'a>(&'a mut dyn Read, u64);

impl Read for Exactly<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let len = buffer.len().min(self.1.try_into().unwrap_or(usize::MAX));
        let count = self.0.read(&mut buffer[..len])?;
        if count == 0 && len > 0 {
            let text = "a file became shorter while it was being read";
            return Err(VfsError::other(text).into());
        }
        self.1 -= count as u64;
        Ok(count)
    }
}

impl Packer for TarPacker {
    fn folder(&mut self, item: &Item) -> Result<()> {
        let mut header = header(item, EntryType::Directory, 0o755);
        let path = format!("{}/", item.path);
        self.0
            .append_data(&mut header, native(&path), io::empty())?;
        Ok(())
    }

    fn link(&mut self, item: &Item, target: &str) -> Result<()> {
        let mut link = header(item, EntryType::Symlink, 0o777);
        let target = names::encode(target);
        if target.len() > LINK {
            // An entry of its own has the whole target. Some programs only look for it if
            // there is something in the usual place as well.
            let mut long = header(item, EntryType::GNULongLink, 0o644);
            let name = b"././@LongLink";
            long.as_old_mut().name[..name.len()].copy_from_slice(name);
            long.set_size(target.len() as u64 + 1);
            long.set_cksum();
            self.0.append(&long, target.chain(&b"\0"[..]))?;
        }
        link.set_link_name_literal(&target[..target.len().min(LINK)])?;
        let path = native(&item.path);
        Ok(self.0.append_data(&mut link, path, io::empty())?)
    }

    fn file(&mut self, item: &Item, mut data: Data) -> Result<()> {
        let mut spare = None;
        let size = match data.size() {
            Some(size) => size,
            None => {
                // The size comes before the contents, so somebody has to find it out.
                let file = spare.insert(TemporaryFile::new()?);
                if let Err(error) = io::copy(&mut data, file) {
                    return if data.is_broken() {
                        Ok(())
                    } else {
                        Err(error.into())
                    };
                }
                let size = file.seek(SeekFrom::End(0))?;
                file.rewind()?;
                size
            }
        };
        let mut header = header(item, EntryType::Regular, 0o644);
        header.set_size(size);
        let reader: &mut dyn Read = match &mut spare {
            Some(file) => file,
            None => &mut data,
        };
        let path = native(&item.path);
        self.0
            .append_data(&mut header, path, Exactly(reader, size))?;
        // A file that grew meanwhile is packed as it was at the beginning.
        io::copy(&mut data, &mut io::sink())?;
        Ok(())
    }

    fn finish(self: Box<Self>) -> Result<()> {
        self.0.into_inner()?.finish()
    }
}
