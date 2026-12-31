//! Getting to a place in data that can only be unpacked from the beginning.

use ferro_plugin::vfs::VfsError;
use std::{
    io::{self, Read},
    time::{Duration, Instant},
};

/// After this time, whoever reads can decide whether to go on.
pub const PATIENCE: Duration = Duration::from_millis(100);
/// The most to unpack between two looks at the clock.
const STEP: usize = 64 << 10;

/// Goes on from `position` to `wanted`, or to the end if that comes first. If that takes long,
/// this fails with [`io::ErrorKind::Interrupted`], and goes on the next time.
pub fn go_to(data: &mut dyn Read, position: &mut u64, wanted: u64) -> io::Result<()> {
    if *position >= wanted {
        return Ok(());
    }
    let start = Instant::now();
    let mut buffer = vec![0; STEP];
    while *position < wanted {
        if start.elapsed() >= PATIENCE {
            return Err(VfsError::interrupted(*position, wanted).into());
        }
        let left = (wanted - *position).min(STEP as u64) as usize;
        match data.read(&mut buffer[..left]) {
            Ok(0) => break,
            Ok(count) => *position += count as u64,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Data that are read from a place on. What comes before it is unpacked by whoever reads
/// first, who can stop then.
pub struct Reader<R> {
    pub data: R,
    /// Where the data are.
    pub position: u64,
    start: u64,
}

impl<R: Read> Reader<R> {
    /// `position` is where `data` are now, which is before `start`.
    pub fn new(data: R, position: u64, start: u64) -> Self {
        Self {
            data,
            position,
            start,
        }
    }
}

impl<R: Read> Read for Reader<R> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        go_to(&mut self.data, &mut self.position, self.start)?;
        let count = self.data.read(data)?;
        self.position += count as u64;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Takes a while for each byte of a multiple of 100.
    struct Slow(u64);

    impl Read for Slow {
        fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
            std::thread::sleep(PATIENCE / 5);
            let count = data.len().min(100).min((2000 - self.0) as usize);
            for (index, byte) in data[..count].iter_mut().enumerate() {
                *byte = ((self.0 + index as u64) / 100) as u8;
            }
            self.0 += count as u64;
            Ok(count)
        }
    }

    #[test]
    fn whoever_waits_knows_how_far_it_is() {
        // Everything would fit into one step.
        let mut data = Slow(0).chain(Slow(0));
        let mut position = 0;
        let mut seen = Vec::new();
        let mut start = Instant::now();
        while let Err(error) = go_to(&mut data, &mut position, 9000) {
            assert_eq!(error.kind(), io::ErrorKind::Interrupted);
            assert!(start.elapsed() < PATIENCE * 10);
            seen.push(VfsError::progress_of(&error).unwrap());
            start = Instant::now();
        }
        assert_eq!(position, 4000, "the end");
        assert!(seen.iter().all(|(done, all)| done < all && *all == 9000));
        assert!(seen.len() > 1 && seen.is_sorted());
    }

    #[test]
    fn reading_begins_at_the_right_place() {
        for start in [0, 1, 99, 1050] {
            let mut data = Reader::new(Slow(0), 0, start);
            let mut found = Vec::new();
            data.read_to_end(&mut found).unwrap();
            let expected: Vec<u8> = (start..2000).map(|at| (at / 100) as u8).collect();
            assert_eq!((found, data.position), (expected, 2000));
        }
        let mut late = Reader::new(Slow(0), 0, 5000);
        assert_eq!(late.read_to_end(&mut Vec::new()).unwrap(), 0);
    }
}
