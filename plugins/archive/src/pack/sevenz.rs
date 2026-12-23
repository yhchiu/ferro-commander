//! New 7z archives.

use super::{Data, Item, Level, Options, Packer, strength::Strength, target::*};
use ferro_plugin::vfs::{Result, VfsError};
use sevenz_rust2::{
    ArchiveEntry, ArchiveWriter, EncoderConfiguration, EncoderMethod, Error, NtTime, Password,
    SourceReader,
    encoder_options::{AesEncoderOptions, Lzma2Options},
};
use std::io::Cursor;

/// Small files are compressed together, which makes them much smaller. Reading one of them
/// means to unpack everything before it, though.
const BLOCK: usize = if cfg!(target_pointer_width = "64") {
    64 << 20
} else {
    16 << 20
};

const FOLDER: u32 = 0x10;
const FILE: u32 = 0x20;
/// The upper half has the permissions of Unix.
const HAS_MODE: u32 = 0x8000;

pub fn explain(error: Error) -> VfsError {
    match error {
        Error::Io(error, _) => error.into(),
        error => VfsError::other(error.to_string()),
    }
}

pub fn packer(target: &Target, options: &Options) -> Result<Box<dyn Packer>> {
    let place = target.place()?;
    let scissors = place.scissors();
    let mut writer = ArchiveWriter::new(place).map_err(explain)?;
    let mut methods = Vec::new();
    if let Some(password) = &options.password {
        methods.push(AesEncoderOptions::new(Password::new(password)).into());
    }
    if options.level == Level::Store {
        methods.push(EncoderConfiguration::new(EncoderMethod::COPY));
    } else {
        let strength = Strength::new(options.level);
        let mut lzma =
            Lzma2Options::from_level_mt(strength.preset, strength.threads, strength.chunk());
        lzma.set_dictionary_size(strength.dictionary);
        lzma.set_cancellation(options.is_given_up.clone());
        methods.push(lzma.into());
    }
    writer.set_content_methods(methods);
    writer.set_encrypt_header(options.hides_names);
    Ok(Box::new(SevenZip {
        writer,
        scissors,
        small: Vec::new(),
        size: 0,
    }))
}

struct SevenZip {
    writer: ArchiveWriter<Place>,
    scissors: Scissors,
    /// What goes into the next block.
    small: Vec<(ArchiveEntry, Vec<u8>)>,
    size: usize,
}

fn describe(entry: ArchiveEntry, item: &Item, kind: u32, mode: Option<u32>) -> ArchiveEntry {
    // Steps of 100 nanoseconds since 1601.
    let time = u64::from(NtTime::UNIX_EPOCH) as i64;
    let time = time.saturating_add(item.modified.saturating_mul(10_000));
    let is_readonly = mode.is_some_and(|mode| mode & 0o222 == 0);
    ArchiveEntry {
        has_last_modified_date: time >= 0,
        last_modified_date: NtTime::new(time.max(0) as u64),
        has_windows_attributes: true,
        windows_attributes: kind
            | u32::from(is_readonly)
            | mode.map_or(0, |mode| HAS_MODE | mode << 16),
        ..entry
    }
}

impl SevenZip {
    fn add(&mut self, entry: ArchiveEntry, data: Vec<u8>) -> Result<()> {
        self.size += data.len();
        self.small.push((entry, data));
        if self.size >= BLOCK {
            self.write_block()?;
        }
        Ok(())
    }

    fn write_block(&mut self) -> Result<()> {
        self.size = 0;
        let small = std::mem::take(&mut self.small);
        if small.iter().all(|(_, data)| data.is_empty()) {
            for (entry, _) in small {
                let nothing = None::<Cursor<Vec<u8>>>;
                let added = self.writer.push_archive_entry(entry, nothing);
                added.map_err(explain)?;
            }
            return Ok(());
        }
        let (entries, data): (Vec<_>, Vec<_>) = small.into_iter().unzip();
        let data = data.into_iter().map(Cursor::new).map(SourceReader::new);
        let added = self.writer.push_archive_entries(entries, data.collect());
        added.map(drop).map_err(explain)
    }
}

impl Packer for SevenZip {
    fn folder(&mut self, item: &Item) -> Result<()> {
        let mode = item.mode.map(|_| 0o040_000 | item.mode_or(0));
        let entry = ArchiveEntry::new_directory(&item.path);
        self.add(describe(entry, item, FOLDER, mode), Vec::new())
    }

    fn link(&mut self, item: &Item, target: &str) -> Result<()> {
        let entry = ArchiveEntry::new_file(&item.path);
        let mode = Some(0o120_000 | item.mode_or(0o777));
        self.add(describe(entry, item, FILE, mode), target.into())
    }

    fn file(&mut self, item: &Item, mut data: Data) -> Result<()> {
        let mode = item.mode.map(|_| 0o100_000 | item.mode_or(0));
        let entry = describe(ArchiveEntry::new_file(&item.path), item, FILE, mode);
        if let Data::Whole(data) = data {
            let data = data.into_inner();
            let entry = ArchiveEntry {
                has_stream: !data.is_empty(),
                ..entry
            };
            return self.add(entry, data);
        }
        self.write_block()?;
        match self.writer.push_archive_entry(entry, Some(&mut data)) {
            Err(_) if data.is_broken() => {
                self.scissors.cut();
                Ok(())
            }
            result => result.map(drop).map_err(explain),
        }
    }

    fn finish(mut self: Box<Self>) -> Result<()> {
        self.write_block()?;
        self.writer.finish()?.finish()
    }
}
