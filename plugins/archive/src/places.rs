//! Unpacks deflate from the middle on.
//!
//! What comes next in such data depends on everything before it, but all that matters of it
//! is in the state of the unpacker, which needs about 43 KiB. So whoever goes through the
//! data leaves a copy of that every few MiB, and everybody after that begins at the nearest
//! one.

use crate::{
    error::unpacking_failed,
    secret::{Seal, Secret},
    source::{File, Source},
};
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
/// The name of the file and the notes in front of gzip data are not longer than this.
const HEADER: usize = 1 << 20;

/// Data that were packed with deflate and are somewhere in a file.
pub struct Packed {
    pub file: File,
    /// Where they are in the file.
    pub start: u64,
    pub end: u64,
    pub wrapping: Wrapping,
    pub secret: Option<Secret>,
    pub places: Places,
}

/// What is around the data.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Wrapping {
    /// Nothing, but somebody may know what they should be after unpacking.
    Nothing { checksum: Option<u32> },
    /// One or several times data with a header in front and a checksum behind them.
    Gzip,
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
    /// About what was unpacked since `start`.
    checksum: crc32fast::Hasher,
    start: u64,
    seal: Option<Seal>,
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
    /// The whole file, which consists of gzip data.
    pub fn gzip(file: File) -> Self {
        Self {
            start: 0,
            end: file.len(),
            wrapping: Wrapping::Gzip,
            secret: None,
            places: Places::new(),
            file,
        }
    }

    /// Where unpacking would begin to get to `position`.
    pub fn nearest(&self, position: u64) -> u64 {
        self.places.before(position).map_or(0, |it| it.position)
    }

    /// Unpacks from the last place on that is not after `position`. The result begins
    /// there, so whoever wants less has to skip the rest.
    pub fn unpack(self: Arc<Self>, position: u64) -> Result<Unpacking> {
        let (place, phase) = match (self.places.before(position), self.wrapping) {
            (Some(place), _) => ((*place).clone(), Phase::Data),
            (None, wrapping) => {
                let place = Place {
                    position: 0,
                    taken: 0,
                    unpacker: InflateState::new_boxed(DataFormat::Raw),
                    checksum: crc32fast::Hasher::new(),
                    start: 0,
                    seal: self.secret.as_ref().map(Secret::seal),
                };
                let phase = match wrapping {
                    Wrapping::Nothing { .. } => Phase::Data,
                    Wrapping::Gzip => Phase::Header(Vec::new()),
                };
                (place, phase)
            }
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
            phase,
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
    phase: Phase,
}

/// What comes next.
enum Phase {
    /// The header of gzip data, of which this is there already.
    Header(Vec<u8>),
    Data,
    /// What the data should be, according to what follows them.
    Check(Vec<u8>),
    Nothing,
}

fn damaged(text: &str) -> io::Error {
    VfsError::new(ErrorKind::Damaged, text).into()
}

/// How long the header of gzip data is that begins like this. `None` if that is not all of
/// it.
fn gzip_header(start: &[u8]) -> io::Result<Option<usize>> {
    const EXTRA: u8 = 1 << 2;
    /// The name of the file and a comment, both of which end with a zero.
    const TEXTS: [u8; 2] = [1 << 3, 1 << 4];
    const CHECKSUM: u8 = 1 << 1;

    let magic = [0x1F, 0x8B, 8];
    if start
        .iter()
        .zip(&magic)
        .any(|(found, magic)| found != magic)
    {
        return Err(damaged("what follows is no gzip data"));
    }
    if start.len() > HEADER {
        return Err(damaged("the name of a file is too long"));
    }
    let Some(&flags) = start.get(3) else {
        return Ok(None);
    };
    let mut len = 10;
    if flags & EXTRA != 0 {
        let Some(&[low, high]) = start.get(len..len + 2) else {
            return Ok(None);
        };
        len += 2 + usize::from(u16::from_le_bytes([low, high]));
    }
    for text in TEXTS {
        if flags & text != 0 {
            let rest = start.get(len..).unwrap_or_default();
            let Some(end) = rest.iter().position(|&byte| byte == 0) else {
                return Ok(None);
            };
            len += end + 1;
        }
    }
    if flags & CHECKSUM != 0 {
        len += 2;
    }
    Ok((len <= start.len()).then_some(len))
}

impl Unpacking {
    pub fn position(&self) -> u64 {
        self.place.position
    }

    fn unpack(&mut self, data: &mut [u8]) -> io::Result<usize> {
        while !data.is_empty() {
            match &mut self.phase {
                Phase::Data => {
                    let count = self.unpack_data(data)?;
                    if count > 0 {
                        return Ok(count);
                    }
                }
                Phase::Header(_) => self.read_header()?,
                Phase::Check(_) => self.check()?,
                Phase::Nothing => break,
            }
        }
        Ok(0)
    }

    /// Reads on in the file if everything so far was used. `false` at the end.
    fn has_more(&mut self) -> io::Result<bool> {
        let secret = self.packed.secret.as_ref();
        self.input.fill(secret, &mut self.place)?;
        Ok(self.input.at < self.input.plain.len())
    }

    /// Uses this many bytes, or all that were read.
    fn take(&mut self, count: usize) -> &[u8] {
        let start = self.input.at;
        self.input.at = self.input.plain.len().min(start.saturating_add(count));
        self.place.taken += (self.input.at - start) as u64;
        &self.input.plain[start..self.input.at]
    }

    /// Goes to the beginning of the next data, or notices that there are none.
    fn read_header(&mut self) -> io::Result<()> {
        let has_more = self.has_more()?;
        let chunk = &self.input.plain[self.input.at..];
        let Phase::Header(header) = &mut self.phase else {
            return Ok(());
        };
        let is_first = self.place.taken == 0;
        // Some programs fill the last block of a tape with zeros.
        let zeros = chunk.iter().take_while(|&&byte| byte == 0).count();
        if header.is_empty() && !is_first && zeros > 0 {
            self.take(zeros);
            return Ok(());
        }
        if !has_more {
            if header.is_empty() && !is_first {
                self.phase = Phase::Nothing;
                return Ok(());
            }
            return Err(damaged("the end of the packed data is missing"));
        }
        let known = header.len();
        header.extend_from_slice(chunk);
        match gzip_header(header)? {
            None => self.take(usize::MAX),
            Some(end) => {
                self.phase = Phase::Data;
                self.place.unpacker.reset(DataFormat::Raw);
                self.place.checksum = crc32fast::Hasher::new();
                self.place.start = self.place.position;
                self.take(end - known)
            }
        };
        Ok(())
    }

    /// The result can be 0 without being at the end.
    fn unpack_data(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.has_more()?;
        let place = &mut self.place;
        let input = &self.input.plain[self.input.at..];
        let result = inflate(&mut place.unpacker, input, data, MZFlush::None);
        let (taken, count) = (result.bytes_consumed, result.bytes_written);
        self.input.at += taken;
        place.taken += taken as u64;
        place.position += count as u64;
        place.checksum.update(&data[..count]);
        match result.status {
            Ok(MZStatus::StreamEnd) => self.phase = Phase::Check(Vec::new()),
            Ok(_) | Err(MZError::Buf) if taken + count > 0 => {}
            Ok(_) | Err(MZError::Buf) => {
                return Err(damaged("the end of the packed data is missing"));
            }
            Err(_) => return Err(damaged("the packed data make no sense")),
        }
        if place.position >= self.next && matches!(self.phase, Phase::Data) {
            self.input.note(place);
            self.next = self.packed.places.add(place);
        }
        Ok(count)
    }

    /// Compares everything with what it should be.
    fn check(&mut self) -> io::Result<()> {
        let checksum = self.place.checksum.clone().finalize();
        let is_right = match self.packed.wrapping {
            Wrapping::Nothing { checksum: expected } => expected.is_none_or(|it| it == checksum),
            Wrapping::Gzip => {
                if !self.has_more()? {
                    return Err(damaged("the end of the packed data is missing"));
                }
                let chunk = &self.input.plain[self.input.at..];
                let Phase::Check(expected) = &mut self.phase else {
                    return Ok(());
                };
                // The checksum, and the lowest bits of the size.
                let count = chunk.len().min(8 - expected.len());
                expected.extend_from_slice(&chunk[..count]);
                let expected: Option<[u8; 8]> = expected.as_slice().try_into().ok();
                self.take(count);
                let Some(expected) = expected else {
                    return Ok(());
                };
                self.phase = Phase::Header(Vec::new());
                let size = (self.place.position - self.place.start) as u32;
                expected == *[checksum.to_le_bytes(), size.to_le_bytes()].as_flattened()
            }
        };
        if !is_right {
            return Err(damaged("the checksum is wrong"));
        }
        if self.packed.wrapping == Wrapping::Gzip {
            return Ok(());
        }
        if self.packed.secret.is_some() {
            self.check_seal()?;
        }
        self.phase = Phase::Nothing;
        Ok(())
    }

    fn check_seal(&mut self) -> io::Result<()> {
        // Some data may follow that belong to nothing, but the seal is about them too.
        while self.has_more()? {
            self.take(usize::MAX);
        }
        if self.input.left > 0 {
            return Err(damaged("the end of the file is missing"));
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
            wrapping: Wrapping::Nothing {
                checksum: Some(checksum),
            },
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

    /// Gzip data with everything that a header can have.
    fn gzip(data: &[u8], level: u32) -> Vec<u8> {
        let name = vec![b'a'; data.len() % 300];
        let builder = flate2::GzBuilder::new().filename(name).comment("text");
        let mut encoder = builder
            .extra(*b"extra")
            .write(Vec::new(), Compression::new(level));
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    fn open_gzip(folder: &tempfile::TempDir, data: &[u8]) -> Arc<Packed> {
        std::fs::write(folder.path().join("a.gz"), data).unwrap();
        let path: VPath = LocalFs::from_native(folder.path()).child("a.gz");
        let file = File::new(Arc::new(LocalFs), path).unwrap();
        Arc::new(Packed {
            places: Places::with(10_000, 32),
            ..Packed::gzip(file)
        })
    }

    #[test]
    fn several_gzip_data_are_one_file() {
        let folder = tempfile::tempdir().unwrap();
        let data = data(700_000);
        let mut dice = Dice(11);
        for most in [900_000, 100_000, 2000] {
            // Headers and checksums get into the way of the blocks that are read.
            let mut whole = Vec::new();
            let mut rest = data.as_slice();
            while !rest.is_empty() {
                let (now, later) = rest.split_at(dice.next(most).min(rest.len()));
                whole.extend(gzip(now, dice.next(10) as u32));
                rest = later;
            }
            whole.extend(gzip(b"", 6));
            whole.resize(whole.len() + dice.next(100_000), 0);
            let packed = open_gzip(&folder, &whole);
            assert!(read(&packed, 0, usize::MAX).unwrap() == data);
            for _ in 0..100 {
                let from = dice.next(data.len() + 100);
                let len = dice.next(20_000);
                let expected = data.get(from..).unwrap_or_default();
                let expected = &expected[..len.min(expected.len())];
                assert!(
                    read(&packed, from, len).unwrap() == expected,
                    "{most}: {from}"
                );
            }
            assert!(read(&packed, 600_000, usize::MAX).unwrap() == data[600_000..]);
        }
    }

    #[test]
    fn gzip_data_can_be_damaged() {
        let folder = tempfile::tempdir().unwrap();
        let data = data(100_000);
        let one = gzip(&data, 6);
        let whole = [one.as_slice(), &one].concat();
        let fails = |whole: &[u8], from: usize, why: &str| {
            let packed = open_gzip(&folder, whole);
            for from in [from, 0, from] {
                let error = read(&packed, from, usize::MAX).unwrap_err();
                assert_eq!(VfsError::from(error).kind, ErrorKind::Damaged, "{why}");
            }
        };
        // Whatever is missing at the end: a checksum, data, or a part of the second header.
        for cut in [1, 8, 9, one.len() / 2, one.len() - 5, one.len() - 20] {
            fails(&whole[..whole.len() - cut], 90_000, "cut");
        }
        for cut in [0, 2, 9, 15, 20] {
            fails(&one[..cut], 0, "the first header");
        }
        assert!(read(&open_gzip(&folder, &one), 0, usize::MAX).unwrap() == data);
        // The checksum and the size are the last eight bytes.
        for at in [
            one.len() - 8,
            one.len() - 1,
            whole.len() - 6,
            whole.len() - 3,
        ] {
            let mut whole = whole.clone();
            whole[at] ^= 1;
            fails(&whole, 50_000, "changed");
        }
        fails(
            &[&whole, b"something else".as_slice()].concat(),
            150_000,
            "text",
        );
        fails(
            &[&whole, b"\0\0\0text".as_slice()].concat(),
            150_000,
            "zeros",
        );
        // A name that never ends.
        let mut endless = vec![0x1F, 0x8B, 8, 8, 0, 0, 0, 0, 0, 0];
        endless.resize(3 << 20, b'a');
        fails(&endless, 0, "endless");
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
            start: 0,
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
