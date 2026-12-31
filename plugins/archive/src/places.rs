//! Unpacks deflate from the middle on.
//!
//! What comes next in such data depends on everything before it, but all that matters of it
//! is in the state of the unpacker, which needs about 43 KiB. So whoever goes through the
//! data leaves a copy of that every few MiB, and everybody after that begins at the nearest
//! one.

use crate::{error::unpacking_failed, secret::Secret, source::File, source::Source};
use ferro_plugin::vfs::{ErrorKind, Result, VfsError};
use miniz_oxide::{
    DataFormat, MZError, MZFlush, MZStatus,
    inflate::stream::{InflateState, inflate},
};
use std::{
    io::{self, Read},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// Unpacked bytes from one place to the next one. Getting that far takes less than a tenth
/// of a second.
pub const DISTANCE: u64 = 16 << 20;
/// If there would be more places than this, every second one goes. All of them need 22 MiB.
const MOST: usize = 512;
/// Bytes that are read at once.
const INPUT: u64 = 64 << 10;

/// Data that were packed with deflate and are somewhere in a file.
pub struct Packed {
    pub file: File,
    /// Where they are in the file.
    pub start: u64,
    pub end: u64,
    /// What they should be after unpacking, if anybody knows.
    pub checksum: Option<u32>,
    pub secret: Option<Secret>,
    pub places: Places,
}

/// The places that are known so far, in their order.
pub struct Places {
    distance: u64,
    most: usize,
    known: Mutex<Known>,
}

struct Known {
    /// How far they are from each other now.
    distance: u64,
    places: Vec<Arc<Place>>,
}

/// Everything that is necessary to go on.
#[derive(Clone)]
struct Place {
    /// How much was unpacked, and out of how much.
    position: u64,
    taken: u64,
    unpacker: Box<InflateState>,
    checksum: crc32fast::Hasher,
    seal: Option<crate::secret::Seal>,
}

impl Places {
    pub fn new() -> Self {
        Self::with(DISTANCE, MOST)
    }

    fn with(distance: u64, most: usize) -> Self {
        let places = Vec::new();
        Self {
            distance,
            most,
            known: Mutex::new(Known { distance, places }),
        }
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The last place that is not after `position`.
    fn before(&self, position: u64) -> Option<Arc<Place>> {
        let known = self.known();
        let index = known.places.partition_point(|it| it.position <= position);
        known.places[..index].last().cloned()
    }

    /// Remembers this place if the last one is far enough away. Returns where the next one
    /// should be.
    fn add(&self, place: &Place) -> u64 {
        let known = &mut *self.known();
        let next = |known: &Known| {
            let last = known.places.last().map_or(0, |last| last.position);
            last.saturating_add(known.distance)
        };
        if place.position >= next(known) && known.places.len() >= self.most {
            let mut index = 0;
            known.places.retain(|_| {
                index += 1;
                index % 2 == 0
            });
            known.distance = known.distance.saturating_mul(2);
        }
        if place.position >= next(known) {
            known.places.push(Arc::new(place.clone()));
        }
        next(known)
    }
}

impl Packed {
    /// Where unpacking would begin to get to `position`.
    pub fn nearest(&self, position: u64) -> u64 {
        self.places.before(position).map_or(0, |it| it.position)
    }

    /// Unpacks from the last place on that is not after `position`. The result begins
    /// there, so whoever wants less has to skip the rest.
    pub fn unpack(self: Arc<Self>, position: u64) -> Result<Unpacking> {
        let place = match self.places.before(position) {
            Some(place) => (*place).clone(),
            None => Place {
                position: 0,
                taken: 0,
                unpacker: InflateState::new_boxed(DataFormat::Raw),
                checksum: crc32fast::Hasher::new(),
                seal: self.secret.as_ref().map(Secret::seal),
            },
        };
        let mut source = self.file.read_at(self.start + place.taken);
        source.hold(self.end)?;
        Ok(Unpacking {
            next: place.position.saturating_add(self.places.distance),
            input: Input {
                source: Some(source),
                left: (self.end - self.start).saturating_sub(place.taken),
                sealed: Vec::new(),
                plain: Vec::new(),
                at: 0,
                noted: 0,
            },
            packed: self,
            place,
            has_ended: false,
            is_checked: false,
        })
    }
}

/// What was read, but not unpacked yet.
struct Input {
    source: Option<Source>,
    /// How much there is after that.
    left: u64,
    /// The same as `plain`, but still encrypted. Empty if nothing is.
    sealed: Vec<u8>,
    plain: Vec<u8>,
    at: usize,
    /// How far the seal knows it.
    noted: usize,
}

impl Input {
    /// Makes sure that there is something, if this is not the end.
    fn fill(&mut self, secret: Option<&Secret>, place: &mut Place) -> io::Result<()> {
        if self.at < self.plain.len() || self.left == 0 {
            return Ok(());
        }
        self.note(place);
        let Some(source) = &mut self.source else {
            return Ok(());
        };
        // If this fails, everything stays as it is, and one can try it again.
        let mut data = std::mem::take(&mut self.plain);
        data.resize(INPUT.min(self.left) as usize, 0);
        let count = source.read(&mut data);
        data.truncate(*count.as_ref().unwrap_or(&0));
        self.plain = data;
        (self.at, self.noted) = (0, 0);
        self.left -= count? as u64;
        self.sealed.clear();
        if let Some(secret) = secret {
            self.sealed.extend_from_slice(&self.plain);
            secret.open(place.taken, &mut self.plain);
        }
        Ok(())
    }

    /// Tells the seal about what was unpacked.
    fn note(&mut self, place: &mut Place) {
        if let Some(seal) = &mut place.seal {
            seal.add(&self.sealed[self.noted..self.at]);
        }
        self.noted = self.at;
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        if let Some(source) = self.source.take() {
            source.rest();
        }
    }
}

/// Data that are being unpacked.
pub struct Unpacking {
    packed: Arc<Packed>,
    input: Input,
    /// Where this is.
    place: Place,
    /// Where the next place should be.
    next: u64,
    has_ended: bool,
    is_checked: bool,
}

fn damaged(text: &str) -> io::Error {
    VfsError::new(ErrorKind::Damaged, text).into()
}

impl Unpacking {
    pub fn position(&self) -> u64 {
        self.place.position
    }

    fn unpack(&mut self, data: &mut [u8]) -> io::Result<usize> {
        while !self.has_ended && !data.is_empty() {
            let place = &mut self.place;
            self.input.fill(self.packed.secret.as_ref(), place)?;
            let input = &self.input.plain[self.input.at..];
            let result = inflate(&mut place.unpacker, input, data, MZFlush::None);
            let (taken, count) = (result.bytes_consumed, result.bytes_written);
            self.input.at += taken;
            place.taken += taken as u64;
            place.position += count as u64;
            place.checksum.update(&data[..count]);
            match result.status {
                Ok(MZStatus::StreamEnd) => self.has_ended = true,
                Ok(_) | Err(MZError::Buf) if taken + count > 0 => {}
                Ok(_) | Err(MZError::Buf) => {
                    return Err(damaged("the end of the packed data is missing"));
                }
                Err(_) => return Err(damaged("the packed data make no sense")),
            }
            if place.position >= self.next && !self.has_ended {
                self.input.note(place);
                self.next = self.packed.places.add(place);
            }
            if count > 0 {
                return Ok(count);
            }
        }
        if self.has_ended && !self.is_checked {
            self.check()?;
            self.is_checked = true;
        }
        Ok(0)
    }

    /// Compares everything with what it should be.
    fn check(&mut self) -> io::Result<()> {
        let is_right = |checksum| self.place.checksum.clone().finalize() == checksum;
        if !self.packed.checksum.is_none_or(is_right) {
            return Err(damaged("the checksum is wrong"));
        }
        let Some(secret) = &self.packed.secret else {
            return Ok(());
        };
        // Some data may follow that belong to nothing, but the seal is about them too.
        loop {
            self.place.taken += (self.input.plain.len() - self.input.at) as u64;
            self.input.at = self.input.plain.len();
            if self.input.left == 0 {
                break;
            }
            self.input.fill(Some(secret), &mut self.place)?;
            if self.input.plain.is_empty() {
                return Err(damaged("the end of the file is missing"));
            }
        }
        self.input.note(&mut self.place);
        let mut expected = Vec::new();
        if let Some(source) = &mut self.input.source {
            source.take(Secret::SEAL).read_to_end(&mut expected)?;
        }
        let seal = self.place.seal.take();
        if seal.is_some_and(|seal| !seal.is(&expected)) {
            return Err(damaged("the data were changed, or the password is wrong"));
        }
        Ok(())
    }
}

impl Read for Unpacking {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.unpack(data).map_err(unpacking_failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skip;
    use ferro_plugin::vfs::{LocalFs, VPath};
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write;

    /// Always the same row of numbers.
    struct Dice(u64);

    impl Dice {
        fn next(&mut self, most: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (self.0 >> 33) as usize % most
        }
    }

    /// Lines that repeat, bytes that cannot be made smaller, and long rows of the same.
    fn data(len: usize) -> Vec<u8> {
        let mut dice = Dice(7);
        let mut data = Vec::new();
        while data.len() < len {
            let size = dice.next(20_000);
            match dice.next(4) {
                0 => data.extend((0..size).map(|_| dice.next(256) as u8)),
                1 => data.resize(data.len() + size, b'='),
                _ => {
                    for _ in 0..size / 40 {
                        let line = format!("{:08} a line of a log\n", dice.next(1000));
                        data.extend(line.as_bytes());
                    }
                }
            }
        }
        data.truncate(len);
        data
    }

    fn deflate(data: &[u8], level: u32) -> Vec<u8> {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::new(level));
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    /// Something else is in front of the data and behind them.
    fn packed(folder: &tempfile::TempDir, data: &[u8], checksum: u32, places: Places) -> Packed {
        let all = [b"in front", data, b"behind"].concat();
        std::fs::write(folder.path().join("a"), all).unwrap();
        let path: VPath = LocalFs::from_native(folder.path()).child("a");
        Packed {
            file: File::new(Arc::new(LocalFs), path).unwrap(),
            start: 8,
            end: 8 + data.len() as u64,
            checksum: Some(checksum),
            secret: None,
            places,
        }
    }

    fn read(packed: &Arc<Packed>, from: usize, len: usize) -> io::Result<Vec<u8>> {
        let unpacking = packed.clone().unpack(from as u64)?;
        let position = unpacking.position();
        assert!(position <= from as u64);
        let mut found = Vec::new();
        let reader = skip::Reader::new(unpacking, position, from as u64);
        reader.take(len as u64).read_to_end(&mut found)?;
        Ok(found)
    }

    #[test]
    fn every_place_gives_the_same_as_the_beginning() {
        let folder = tempfile::tempdir().unwrap();
        let data = data(600_000);
        for level in 0..10 {
            let packed = packed(
                &folder,
                &deflate(&data, level),
                crc32fast::hash(&data),
                Places::with(1000, 64),
            );
            let packed = Arc::new(packed);
            let mut dice = Dice(u64::from(level));
            // At first nothing is known, and in the end everything.
            for round in 0..200 {
                let limit = data.len() * (round + 10) / 200;
                let from = dice.next(limit);
                let len = dice.next(5000);
                let found = read(&packed, from, len).unwrap();
                let expected = &data[from.min(data.len())..];
                let expected = &expected[..len.min(expected.len())];
                assert!(found == expected, "level {level}: {from}, {len}");
            }
            // To the end, where the checksum is compared.
            let from = data.len() * 9 / 10;
            assert!(read(&packed, from, usize::MAX).unwrap() == data[from..]);
            assert!(read(&packed, 0, usize::MAX).unwrap() == data);
            assert!(read(&packed, data.len() + 9, 1).unwrap().is_empty());
            let known = packed.places.known();
            assert!((32..=64).contains(&known.places.len()), "level {level}");
            let positions = known.places.iter().map(|it| it.position);
            let positions: Vec<_> = positions.collect();
            assert!(
                positions
                    .windows(2)
                    .all(|two| two[1] - two[0] >= known.distance)
            );
        }
    }

    #[test]
    fn small_files_and_empty_ones() {
        let folder = tempfile::tempdir().unwrap();
        for len in [0, 1, 999, 1000, 1001, 40_000] {
            let data = data(len);
            for level in [0, 1, 9] {
                let packed = packed(
                    &folder,
                    &deflate(&data, level),
                    crc32fast::hash(&data),
                    Places::with(1000, 4),
                );
                let packed = Arc::new(packed);
                for from in [0, len / 2, len.saturating_sub(1), len, len + 1] {
                    let expected = data.get(from..).unwrap_or_default();
                    assert!(read(&packed, from, usize::MAX).unwrap() == expected);
                }
            }
        }
    }

    #[test]
    fn damage_is_noticed_from_every_place() {
        let folder = tempfile::tempdir().unwrap();
        let data = data(300_000);
        let whole = deflate(&data, 6);
        let checksum = crc32fast::hash(&data);
        let open = |whole: &[u8], checksum| {
            let places = Places::with(10_000, 64);
            Arc::new(packed(&folder, whole, checksum, places))
        };
        let fails = |packed: &Arc<Packed>, from| {
            let error = read(packed, from, usize::MAX).unwrap_err();
            assert_eq!(VfsError::from(error).kind, ErrorKind::Damaged, "{from}");
        };
        // The same bytes, but another checksum.
        let wrong = open(&whole, checksum ^ 1);
        // The end is missing.
        let short = open(&whole[..whole.len() - 9], checksum);
        // Something in the middle makes no sense.
        let mut broken = whole.clone();
        let middle = broken.len() / 2;
        broken[middle..middle + 50].fill(0xFF);
        let broken = open(&broken, checksum);
        for packed in [&wrong, &short, &broken] {
            for from in [0, 150_000, 290_000, 299_999, 0] {
                fails(packed, from);
            }
            // What comes before that can still be read.
            assert!(read(packed, 50_000, 9).unwrap() == data[50_000..50_009]);
        }
        // Whatever a file consists of, nothing worse happens.
        let mut dice = Dice(3);
        for _ in 0..200 {
            let mut other = whole.clone();
            for _ in 0..1 + dice.next(5) {
                let at = dice.next(other.len());
                other[at] ^= 1 << dice.next(8);
            }
            let other = open(&other, checksum);
            for from in [100_000, 200_000] {
                if let Ok(found) = read(&other, from, usize::MAX) {
                    assert!(found == data[from..]);
                }
            }
        }
    }

    #[test]
    fn places_need_little_memory() {
        let place = size_of::<Place>() + size_of::<InflateState>();
        assert!(place * MOST < 23 << 20, "{place} bytes for each");
        // A file of 10 TB, of which only the positions matter here.
        let places = Places::new();
        let mut place = Place {
            position: 0,
            taken: 0,
            unpacker: InflateState::new_boxed(DataFormat::Raw),
            checksum: crc32fast::Hasher::new(),
            seal: None,
        };
        let mut most = 0;
        while place.position < 10_000_000_000_000 {
            place.position = places.add(&place).max(place.position + 1);
            most = most.max(places.known().places.len());
        }
        assert_eq!(most, MOST);
        let known = places.known();
        assert!(known.places.len() >= MOST / 2);
        let last = known.places.last().unwrap().position;
        assert!(last + 2 * known.distance > 10_000_000_000_000);
    }
}
