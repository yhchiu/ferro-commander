use ferro_plugin::vfs::{ErrorKind, ReadStream, VfsError};
use std::io::{self, Read};

/// Fails at the end if the data has another checksum. Unpacking several files at once
/// notices that as well, but only after the last file that somebody reads.
pub fn stream(stream: ReadStream, size: u64, checksum: u32) -> ReadStream {
    Box::new(Verified {
        stream,
        left: size,
        hasher: crc32fast::Hasher::new(),
        checksum,
    })
}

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
