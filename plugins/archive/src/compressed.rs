//! Compressed streams, each of which contains a single file, usually a tar archive.

use crate::{error::explain, solid::Unpacker, source::File};
use ferro_plugin::vfs::Result;
use std::io::{self, BufReader, Read};

/// KiB that an unpacker may need. The best compression that xz offers needs 64 MiB, and
/// a file can demand anything.
pub const MEMORY: u32 = if cfg!(target_pointer_width = "64") {
    2 << 20
} else {
    256 << 10
};

/// Files from this size on are not unpacked just to know how large the contents are.
const LARGE: u64 = 64 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Gzip,
    Bzip2,
    Xz,
    Lzip,
    Zstandard,
}

impl Method {
    /// Tells by the first bytes of a file.
    pub fn of(start: &[u8]) -> Option<Self> {
        let known: [(&[u8], Self); 5] = [
            (b"\x1F\x8B\x08", Self::Gzip),
            (b"BZh", Self::Bzip2),
            (b"\xFD7zXZ\0", Self::Xz),
            (b"LZIP\x01", Self::Lzip),
            (b"\x28\xB5\x2F\xFD", Self::Zstandard),
        ];
        let found = known.iter().find(|(magic, _)| start.starts_with(magic));
        found.map(|(_, method)| *method)
    }

    pub fn unpack(self, file: &File) -> Result<Unpacker> {
        let packed = BufReader::with_capacity(64 << 10, file.read_at(0));
        Ok(match self {
            Self::Gzip => Box::new(flate2::bufread::MultiGzDecoder::new(packed)),
            Self::Bzip2 => Box::new(bzip2::bufread::MultiBzDecoder::new(packed)),
            Self::Xz => Box::new(lzma_rust2::XzReader::new_mem_limit(packed, true, MEMORY)),
            Self::Lzip => Box::new(lzma_rust2::LzipReader::new(packed)),
            Self::Zstandard => {
                let decoder = zstd::stream::read::Decoder::with_buffer(packed);
                let mut decoder = decoder.map_err(explain)?;
                let window = MEMORY.ilog2() + 10;
                decoder.window_log_max(window).map_err(explain)?;
                Box::new(decoder)
            }
        })
    }
}

impl Method {
    /// Guesses how large the contents of a large file are, if the file says anything
    /// about it. Finding out for sure would mean unpacking everything.
    pub fn known_size(self, file: &File) -> io::Result<Option<u64>> {
        if file.len() < LARGE {
            return Ok(None);
        }
        Ok(match self {
            Self::Gzip => {
                let mut end = file.read_at(file.len() - 4);
                let mut size = [0; 4];
                end.read_exact(&mut size)?;
                // Only the lowest bits are stored. Compressing does not make things larger.
                let wrapped = 1 << 32;
                let least =
                    (file.len() - LARGE / 2).saturating_sub(u32::from_le_bytes(size).into());
                Some(u64::from(u32::from_le_bytes(size)) + least.div_ceil(wrapped) * wrapped)
            }
            Self::Zstandard => {
                let start = beginning(&mut file.read_at(0), 64)?;
                zstd::zstd_safe::get_frame_content_size(&start).unwrap_or(None)
            }
            Self::Bzip2 | Self::Xz | Self::Lzip => None,
        })
    }
}

/// The first bytes, as many as there are.
pub fn beginning(reader: &mut impl Read, len: u64) -> io::Result<Vec<u8>> {
    let mut start = Vec::new();
    reader.take(len).read_to_end(&mut start)?;
    Ok(start)
}
