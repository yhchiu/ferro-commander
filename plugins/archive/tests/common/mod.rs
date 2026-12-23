//! What several tests of archives need.
#![allow(dead_code)]

use ferro_plugin::host::LoadedPlugin;
use std::sync::Arc;

pub fn plugin() -> Arc<LoadedPlugin> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let folder = std::env::current_exe().unwrap();
    let name = format!("{DLL_PREFIX}ferro_plugin_archive{DLL_SUFFIX}");
    // SAFETY: the library was built from this repository.
    unsafe { LoadedPlugin::load(&folder.with_file_name(name)) }.unwrap()
}

/// Bytes that cannot be made smaller.
pub fn noise(len: usize) -> Vec<u8> {
    let mut state = 1u64;
    let next = |_| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 56) as u8
    };
    (0..len).map(next).collect()
}

/// A file in a [`RawZip`]. What it says need not be true.
#[derive(Clone, Copy, Default)]
pub struct RawFile<'a> {
    pub name: &'a [u8],
    pub packed: &'a [u8],
    pub flags: u16,
    pub method: u16,
    pub crc: u32,
    pub size: u32,
    /// Fields with something else, in front of the file and in the list.
    pub extra: [&'a [u8]; 2],
    pub comment: &'a [u8],
    /// What follows the data.
    pub behind: &'a [u8],
    pub made_by: u16,
    pub attributes: u32,
}

/// Makes a simple zip archive byte by byte, with whatever is wanted in it.
#[derive(Default)]
pub struct RawZip {
    pub data: Vec<u8>,
    pub list: Vec<u8>,
    pub comment: Vec<u8>,
    count: u16,
}

impl RawZip {
    /// Adds a file. Returns what was added to the data and to the list, without the place
    /// at the end of the numbers.
    pub fn add(&mut self, file: &RawFile<'_>) -> [Vec<u8>; 2] {
        let start = self.data.len();
        let list_start = self.list.len();
        // The first of January 1980.
        let mut common = Vec::new();
        for number in [20, file.flags, file.method, 0, 0x21] {
            common.extend(u16::to_le_bytes(number));
        }
        for number in [file.crc, file.packed.len() as u32, file.size] {
            common.extend(number.to_le_bytes());
        }
        common.extend((file.name.len() as u16).to_le_bytes());
        self.data.extend(b"PK\x03\x04");
        self.data.extend(&common);
        self.data.extend((file.extra[0].len() as u16).to_le_bytes());
        for part in [file.name, file.extra[0], file.packed, file.behind] {
            self.data.extend(part);
        }
        self.list.extend(b"PK\x01\x02");
        self.list.extend(file.made_by.to_le_bytes());
        self.list.extend(&common);
        self.list.extend((file.extra[1].len() as u16).to_le_bytes());
        self.list.extend((file.comment.len() as u16).to_le_bytes());
        self.list.extend([0; 4]);
        self.list.extend(file.attributes.to_le_bytes());
        self.list.extend((start as u32).to_le_bytes());
        for part in [file.name, file.extra[1], file.comment] {
            self.list.extend(part);
        }
        self.count += 1;
        [
            self.data[start..].to_vec(),
            self.list[list_start + 46..].to_vec(),
        ]
    }

    pub fn store(mut self, name: &[u8]) -> Self {
        self.add(&RawFile {
            name,
            ..RawFile::default()
        });
        self
    }

    pub fn finish(self) -> Vec<u8> {
        let mut all = self.data;
        let start = all.len() as u32;
        all.extend(&self.list);
        all.extend(b"PK\x05\x06\0\0\0\0");
        all.extend([self.count.to_le_bytes(); 2].concat());
        all.extend((self.list.len() as u32).to_le_bytes());
        all.extend(start.to_le_bytes());
        all.extend((self.comment.len() as u16).to_le_bytes());
        all.extend(&self.comment);
        all
    }
}
