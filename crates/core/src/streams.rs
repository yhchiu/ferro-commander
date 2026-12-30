//! Reading files to their end.

use ferro_vfs::{ErrorKind, ReadStream, Result};
use std::io::{self, Read};

const COMPARED_BLOCK: usize = 256 << 10;

/// Whether both streams go on with the same `count` bytes, and the second one
/// ends there. `progress` gets every block, and nothing now and then while that takes long.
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
        let mut go_on = || progress(&[]);
        if read_full(original, first, &mut go_on)? != length
            || read_full(copy, second, &mut go_on)? != length
            || first != second
        {
            return Ok(false);
        }
        count -= length as u64;
        progress(first)?;
    }
    Ok(read(copy, &mut second[..1], &mut || progress(&[]))? == 0)
}

/// Fails as soon as somebody wants to stop.
pub(crate) fn unless(stop: impl Fn() -> bool) -> impl FnMut() -> Result<()> {
    move || match stop() {
        true => Err(ErrorKind::Cancelled.into()),
        false => Ok(()),
    }
}

/// Reads until the buffer is full or the file ends. See [`read`].
pub(crate) fn read_full(
    reader: &mut dyn Read,
    buffer: &mut [u8],
    go_on: &mut dyn FnMut() -> Result<()>,
) -> Result<usize> {
    let mut count = 0;
    while count < buffer.len() {
        match read(reader, &mut buffer[count..], go_on)? {
            0 => break,
            more => count += more,
        }
    }
    Ok(count)
}

/// Reads something. Data in the middle of a packed file can take long, so `go_on` is asked
/// now and then, and can fail to end that.
pub(crate) fn read(
    reader: &mut dyn Read,
    buffer: &mut [u8],
    go_on: &mut dyn FnMut() -> Result<()>,
) -> Result<usize> {
    loop {
        match reader.read(buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => go_on()?,
            result => return Ok(result?),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gets somewhere after a few attempts.
    struct Slow(u32);

    impl Read for Slow {
        fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
            if self.0 == 0 {
                data[0] = b'x';
                return Ok(1);
            }
            self.0 -= 1;
            Err(io::ErrorKind::Interrupted.into())
        }
    }

    #[test]
    fn whoever_waits_can_stop() {
        let mut asked = 0;
        let mut go_on = |most: u32| {
            asked += 1;
            match asked > most {
                true => Err(ErrorKind::Cancelled.into()),
                false => Ok(()),
            }
        };
        let mut data = [0; 4];
        let result = read(&mut Slow(3), &mut data, &mut || go_on(3));
        assert_eq!(result.unwrap(), 1);
        let result = read_full(&mut Slow(9), &mut data, &mut || go_on(5));
        assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
        assert_eq!(asked, 6);
    }
}
