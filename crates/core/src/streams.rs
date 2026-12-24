//! Reading files to their end.

use ferro_vfs::{ReadStream, Result};
use std::io::{self, Read};

const COMPARED_BLOCK: usize = 256 << 10;

/// Whether both streams go on with the same `count` bytes, and the second one
/// ends there. `progress` gets every block.
pub(crate) fn is_same(
    original: &mut ReadStream,
    copy: &mut ReadStream,
    mut count: u64,
    mut progress: impl FnMut(&[u8]) -> Result<()>,
) -> Result<bool> {
    let mut blocks = [vec![0; COMPARED_BLOCK], vec![0; COMPARED_BLOCK]];
    let [first, second] = &mut blocks;
    while count > 0 {
        let length = count.min(COMPARED_BLOCK as u64) as usize;
        let (first, second) = (&mut first[..length], &mut second[..length]);
        if read_full(original, first)? != length
            || read_full(copy, second)? != length
            || first != second
        {
            return Ok(false);
        }
        count -= length as u64;
        progress(first)?;
    }
    Ok(read(copy, &mut second[..1])? == 0)
}

/// Reads until the buffer is full or the file ends.
pub(crate) fn read_full(reader: &mut dyn Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut count = 0;
    while count < buffer.len() {
        match read(reader, &mut buffer[count..])? {
            0 => break,
            more => count += more,
        }
    }
    Ok(count)
}

pub(crate) fn read(reader: &mut dyn Read, buffer: &mut [u8]) -> io::Result<usize> {
    loop {
        match reader.read(buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => return result,
        }
    }
}
