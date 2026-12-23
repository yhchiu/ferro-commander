//! Looks at files before they are loaded. Loading runs code, and damaged files can
//! take the whole program down with them.

use crate::abi;
use ferro_vfs::{ErrorKind, VfsError};
use std::{
    fmt,
    io::{self, Read, Seek, SeekFrom},
};

/// Why a file is no usable plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// The file cannot be read.
    Unreadable(VfsError),
    NotALibrary,
    /// The end of the file is missing.
    Incomplete,
    /// Made for this system or processor, which is not the one here.
    Foreign(&'static str),
    /// A library with another purpose.
    NotAPlugin,
    /// Speaks this version of the interface, if it says so.
    OtherVersion(Option<u32>),
    /// The system or the plugin itself refuses.
    Failed(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable(error) => error.fmt(f),
            Self::NotALibrary => f.write_str("it is not a library"),
            Self::Incomplete => f.write_str("the end of the file is missing"),
            Self::Foreign(target) => write!(f, "it was made for {target}"),
            Self::NotAPlugin => f.write_str("it is a library, but not a plugin"),
            Self::OtherVersion(Some(version)) => write!(
                f,
                "it was made for version {version} of the plugin interface, this program has version {}",
                abi::ABI_VERSION
            ),
            Self::OtherVersion(None) => {
                f.write_str("it was made for another version of this program")
            }
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<LoadError> for VfsError {
    fn from(error: LoadError) -> Self {
        match error {
            LoadError::Unreadable(error) => error,
            LoadError::OtherVersion(_) => Self::new(ErrorKind::Unsupported, error.to_string()),
            error => Self::other(error.to_string()),
        }
    }
}

const LINUX: &str = "Linux";
const WINDOWS: &str = "Windows";
const MACOS: &str = "macOS";
const HERE: &str = if cfg!(windows) {
    WINDOWS
} else if cfg!(target_os = "macos") {
    MACOS
} else {
    LINUX
};

/// Processors as [`std::env::consts::ARCH`] has them, and names that people know.
const PROCESSORS: [(&str, &str); 5] = [
    ("x86_64", "x86-64"),
    ("x86", "x86 (32-bit)"),
    ("aarch64", "ARM64"),
    ("arm", "ARM (32-bit)"),
    ("riscv64", "RISC-V (64-bit)"),
];

/// Reads numbers from places in a file.
struct Reader<'a, F> {
    file: &'a mut F,
    length: u64,
}

impl<F: Read + Seek> Reader<'_, F> {
    fn bytes<const N: usize>(&mut self, offset: u64) -> Result<[u8; N], LoadError> {
        if offset.saturating_add(N as u64) > self.length {
            return Err(LoadError::Incomplete);
        }
        let mut bytes = [0; N];
        let mut read = || -> io::Result<()> {
            self.file.seek(SeekFrom::Start(offset))?;
            self.file.read_exact(&mut bytes)
        };
        read().map_err(|error| LoadError::Unreadable(error.into()))?;
        Ok(bytes)
    }

    fn u16(&mut self, offset: u64) -> Result<u16, LoadError> {
        self.bytes(offset).map(u16::from_le_bytes)
    }

    fn u32(&mut self, offset: u64) -> Result<u32, LoadError> {
        self.bytes(offset).map(u32::from_le_bytes)
    }

    /// A number as long as an address.
    fn long(&mut self, offset: u64, is_64: bool) -> Result<u64, LoadError> {
        if is_64 {
            self.bytes(offset).map(u64::from_le_bytes)
        } else {
            self.u32(offset).map(u64::from)
        }
    }

    fn reaches(&self, start: u64, length: u64) -> Result<(), LoadError> {
        match start.checked_add(length) {
            Some(end) if end <= self.length => Ok(()),
            _ => Err(LoadError::Incomplete),
        }
    }
}

/// Finds out whether a file is a complete library for this computer.
pub fn check(file: &mut (impl Read + Seek)) -> Result<(), LoadError> {
    let length = file.seek(SeekFrom::End(0));
    let length = length.map_err(|error| LoadError::Unreadable(error.into()))?;
    let mut file = Reader { file, length };
    let start = file.bytes::<4>(0).map_err(|error| match error {
        LoadError::Incomplete => LoadError::NotALibrary,
        error => error,
    })?;
    let (system, processor) = match start {
        [0x7f, b'E', b'L', b'F'] => (LINUX, elf(&mut file)?),
        [b'M', b'Z', ..] => (WINDOWS, windows(&mut file)?),
        [0xcf, 0xfa, 0xed, 0xfe] => (MACOS, apple(&mut file)?),
        // One for several processors. The system looks for the right part.
        [0xca, 0xfe, 0xba, 0xbe] => (MACOS, std::env::consts::ARCH),
        _ => return Err(LoadError::NotALibrary),
    };
    if system != HERE {
        return Err(LoadError::Foreign(system));
    }
    if processor != std::env::consts::ARCH {
        let mut names = PROCESSORS.iter();
        let name = names.find(|(known, _)| *known == processor);
        let name = name.map_or("another processor", |(_, name)| name);
        return Err(LoadError::Foreign(name));
    }
    Ok(())
}

/// Checks the format of Linux. Returns the processor.
fn elf(file: &mut Reader<impl Read + Seek>) -> Result<&'static str, LoadError> {
    let is_64 = file.bytes::<1>(4)? == [2];
    let is_little = file.bytes::<1>(5)? == [1];
    if !is_little {
        return Ok("");
    }
    const LIBRARY: u16 = 3;
    if file.u16(16)? != LIBRARY {
        return Err(LoadError::NotALibrary);
    }
    let processor = match file.u16(18)? {
        62 => "x86_64",
        3 => "x86",
        183 => "aarch64",
        40 => "arm",
        243 => "riscv64",
        _ => "",
    };
    // Where the tables of segments and of sections are, and how many entries of which
    // size they have.
    let (segments, sections, counts) = if is_64 {
        (file.long(32, true)?, file.long(40, true)?, 54)
    } else {
        (file.long(28, false)?, file.long(32, false)?, 42)
    };
    let segment_size = u64::from(file.u16(counts)?);
    let segment_count = u64::from(file.u16(counts + 2)?);
    let section_size = u64::from(file.u16(counts + 4)?);
    let section_count = u64::from(file.u16(counts + 6)?);
    file.reaches(sections, section_size * section_count)?;
    for index in 0..segment_count {
        let segment = segments.saturating_add(index * segment_size);
        let (start, length) = if is_64 { (8, 32) } else { (4, 16) };
        let start = file.long(segment.saturating_add(start), is_64)?;
        let length = file.long(segment.saturating_add(length), is_64)?;
        file.reaches(start, length)?;
    }
    Ok(processor)
}

/// Checks the format of Windows. Returns the processor.
fn windows(file: &mut Reader<impl Read + Seek>) -> Result<&'static str, LoadError> {
    let header = u64::from(file.u32(0x3c)?);
    if file.bytes(header)? != *b"PE\0\0" {
        return Err(LoadError::NotALibrary);
    }
    let processor = match file.u16(header + 4)? {
        0x8664 => "x86_64",
        0x014c => "x86",
        0xaa64 => "aarch64",
        0x01c4 => "arm",
        _ => "",
    };
    const LIBRARY: u16 = 0x2000;
    if file.u16(header + 22)? & LIBRARY == 0 {
        return Err(LoadError::NotALibrary);
    }
    let count = u64::from(file.u16(header + 6)?);
    let sections = header + 24 + u64::from(file.u16(header + 20)?);
    for index in 0..count {
        let section = sections + 40 * index;
        let length = u64::from(file.u32(section + 16)?);
        let start = u64::from(file.u32(section + 20)?);
        file.reaches(start, length)?;
    }
    Ok(processor)
}

/// Checks the format of macOS. Returns the processor.
fn apple(file: &mut Reader<impl Read + Seek>) -> Result<&'static str, LoadError> {
    const LIBRARIES: [u32; 2] = [6, 8];
    if !LIBRARIES.contains(&file.u32(12)?) {
        return Err(LoadError::NotALibrary);
    }
    Ok(match file.u32(4)? {
        0x0100_0007 => "x86_64",
        0x0100_000c => "aarch64",
        _ => "",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn number(data: &mut [u8], offset: usize, value: u64, length: usize) {
        data[offset..offset + length].copy_from_slice(&value.to_le_bytes()[..length]);
    }

    /// The headers of a library for Linux with one segment, which is `length` long.
    fn linux(is_64: bool, processor: u64, length: usize) -> Vec<u8> {
        let mut data = vec![0; length];
        data[..6].copy_from_slice(&[0x7f, b'E', b'L', b'F', 1 + u8::from(is_64), 1]);
        number(&mut data, 16, 3, 2);
        number(&mut data, 18, processor, 2);
        let (table, counts, entry, long) = if is_64 {
            (32, 54, 56, 8)
        } else {
            (28, 42, 32, 4)
        };
        number(&mut data, table, 100, long);
        number(&mut data, counts, entry, 2);
        number(&mut data, counts + 2, 1, 2);
        let size = if is_64 { 32 } else { 16 };
        number(&mut data, 100 + size, length as u64, long);
        data
    }

    fn windows(processor: u64, length: usize) -> Vec<u8> {
        let mut data = vec![0; length];
        data[..2].copy_from_slice(b"MZ");
        number(&mut data, 0x3c, 100, 4);
        data[100..102].copy_from_slice(b"PE");
        number(&mut data, 104, processor, 2);
        number(&mut data, 106, 1, 2);
        number(&mut data, 122, 0x2000, 2);
        number(&mut data, 124 + 16, length as u64 - 200, 4);
        number(&mut data, 124 + 20, 200, 4);
        data
    }

    fn check(data: &[u8]) -> Result<(), LoadError> {
        super::check(&mut Cursor::new(data))
    }

    #[test]
    fn other_systems_and_processors_are_named() {
        let files = [
            ("x86_64", linux(true, 62, 400), windows(0x8664, 400)),
            ("x86", linux(false, 3, 400), windows(0x14c, 400)),
            ("aarch64", linux(true, 183, 400), windows(0xaa64, 400)),
        ];
        for (processor, linux, windows) in files {
            let is_here = processor == std::env::consts::ARCH;
            let name = PROCESSORS.iter().find(|(known, _)| *known == processor);
            for (system, data) in [(LINUX, linux), (WINDOWS, windows)] {
                let expected = match (system == HERE, is_here) {
                    (false, _) => Err(LoadError::Foreign(system)),
                    (true, false) => Err(LoadError::Foreign(name.unwrap().1)),
                    (true, true) => Ok(()),
                };
                assert_eq!(check(&data), expected, "{system} {processor}");
            }
        }
    }

    #[test]
    fn missing_ends_are_noticed() {
        for data in [
            linux(true, 62, 400),
            linux(false, 3, 400),
            windows(0x8664, 400),
        ] {
            for length in [399, 130, 60, 20] {
                assert_eq!(check(&data[..length]), Err(LoadError::Incomplete));
            }
        }
        let mut data = linux(true, 62, 400);
        // The table of sections is the last thing in a file.
        number(&mut data, 40, 401, 8);
        assert_eq!(check(&data), Err(LoadError::Incomplete));
        number(&mut data, 100 + 8, u64::MAX, 8);
        assert_eq!(check(&data), Err(LoadError::Incomplete));
    }

    #[test]
    fn other_files_are_no_libraries() {
        let mut program = windows(0x8664, 400);
        number(&mut program, 122, 2, 2);
        let mut dos = windows(0x8664, 400);
        dos[100] = b'N';
        for data in [b"", &b"MZ"[..], b"text", &program, &dos] {
            assert_eq!(check(data), Err(LoadError::NotALibrary));
        }
    }

    #[test]
    fn this_program_is_complete() {
        let program = std::env::current_exe().unwrap();
        let mut program = std::fs::File::open(program).unwrap();
        let result = super::check(&mut program);
        // Programs are like libraries on some systems.
        assert!(
            matches!(result, Ok(()) | Err(LoadError::NotALibrary)),
            "{result:?}"
        );
    }
}
