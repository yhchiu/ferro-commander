//! How much LZMA may cost.

use super::Level;

const IS_LARGE_SYSTEM: bool = cfg!(target_pointer_width = "64");
/// Bytes that all threads together may use.
const MEMORY: u64 = if IS_LARGE_SYSTEM { 3 << 29 } else { 256 << 20 };
/// Looking for what was there before needs this many times as much as is remembered.
const FACTOR: u64 = 12;

/// How many threads to use, but not more than `most`.
pub fn threads(most: u32) -> u32 {
    let available = std::thread::available_parallelism().map_or(1, |count| count.get() as u32);
    let most = if IS_LARGE_SYSTEM { most } else { most.min(2) };
    available.clamp(1, most)
}

pub struct Strength {
    pub preset: u32,
    /// Bytes in which to look for what was there before.
    pub dictionary: u32,
    pub threads: u32,
}

impl Strength {
    pub fn new(level: Level) -> Self {
        let (preset, dictionary) = match level {
            Level::Store | Level::Fast => (1, 1 << 20),
            Level::Normal => (6, 8 << 20),
            Level::Best => (9, if IS_LARGE_SYSTEM { 64 << 20 } else { 16 << 20 }),
        };
        let most = MEMORY / (FACTOR * u64::from(dictionary));
        Self {
            preset,
            dictionary,
            threads: threads(most.clamp(1, 32) as u32),
        }
    }

    /// Bytes that one thread takes at once. More of them help it to find more.
    pub fn chunk(&self) -> u64 {
        (2 * u64::from(self.dictionary)).max(4 << 20)
    }
}
