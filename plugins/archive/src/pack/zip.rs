//! New zip archives.

use super::{Data, Item, Level, Options, Packer, target::*};
use ferro_plugin::vfs::{Result, VfsError};
use std::io::{self, Seek, Write};
use zip::{
    AesMode, CompressionMethod, DateTime, System,
    result::ZipError,
    write::{FullFileOptions, StreamWriter, ZipWriter},
};

/// Files from this size on get room for sizes above 4 GiB, in case that they grow.
const LARGE: u64 = 3 << 30;

fn explain(error: ZipError) -> VfsError {
    match error {
        ZipError::Io(error) => error.into(),
        error => VfsError::other(error.to_string()),
    }
}

pub fn packer(target: &Target, options: &Options) -> Result<Box<dyn Packer>> {
    let (level, password) = (options.level, options.password.clone());
    // Going back allows to write the sizes where every program looks for them.
    Ok(if target.is_near() {
        let place = target.place()?;
        Box::new(ZipPacker {
            level,
            password,
            scissors: Some(place.scissors()),
            zip: ZipWriter::new(place).set_auto_large_file(),
            finish: Place::finish,
        })
    } else {
        Box::new(ZipPacker {
            level,
            password,
            scissors: None,
            zip: ZipWriter::new_stream(target.stream()?),
            finish: |output: StreamWriter<Stream>| output.into_inner().finish(),
        })
    })
}

struct ZipPacker<W: Write + Seek> {
    level: Level,
    password: Option<String>,
    /// For what broke off, if that is possible.
    scissors: Option<Scissors>,
    zip: ZipWriter<W>,
    finish: fn(W) -> Result<()>,
}

/// The time on the clock of the user, which is all that old programs know.
fn time(milliseconds: i64) -> Option<DateTime> {
    let time = jiff::Timestamp::from_millisecond(milliseconds).ok()?;
    let time = time.to_zoned(jiff::tz::TimeZone::system());
    DateTime::from_date_and_time(
        time.year().try_into().ok()?,
        time.month().try_into().ok()?,
        time.day().try_into().ok()?,
        time.hour().try_into().ok()?,
        time.minute().try_into().ok()?,
        time.second().try_into().ok()?,
    )
    .ok()
}

fn describe(item: &Item, mode: u32) -> Result<FullFileOptions<'static, 'static>> {
    let mut options = FullFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        // Otherwise nobody would look at the permissions.
        .system(System::Unix)
        .last_modified_time(time(item.modified).unwrap_or_default())
        .unix_permissions(item.mode_or(mode));
    // This one is exact, and the same everywhere.
    if let Ok(seconds) = i32::try_from(item.modified.div_euclid(1000))
        && let Ok(seconds) = u32::try_from(seconds)
    {
        options = options
            .with_extended_timestamp(Some(seconds), None, None)
            .map_err(explain)?;
    }
    Ok(options)
}

impl<W: Write + Seek + Send> Packer for ZipPacker<W> {
    fn folder(&mut self, item: &Item) -> Result<()> {
        let options = describe(item, 0o755)?;
        let added = self.zip.add_directory(item.path.as_str(), options);
        added.map_err(explain)
    }

    fn link(&mut self, item: &Item, target: &str) -> Result<()> {
        let options = describe(item, 0o777)?;
        let added = self.zip.add_symlink(item.path.as_str(), target, options);
        added.map_err(explain)
    }

    fn file(&mut self, item: &Item, mut data: Data) -> Result<()> {
        let mut options = describe(item, 0o644)?;
        let level = match self.level {
            Level::Store => None,
            Level::Fast => Some(1),
            Level::Normal => Some(6),
            Level::Best => Some(9),
        };
        if level.is_some() && data.size() != Some(0) {
            options = options
                .compression_method(CompressionMethod::Deflated)
                .compression_level(level);
        }
        if let Some(password) = &self.password {
            options = options.with_aes_encryption(AesMode::Aes256, password);
        }
        let options = options.large_file(data.size().is_none_or(|size| size >= LARGE));
        let started = self.zip.start_file(item.path.as_str(), options);
        started.map_err(explain)?;
        match io::copy(&mut data, &mut self.zip) {
            Err(_) if data.is_broken() && self.scissors.is_some() => {
                self.zip.abort_file().map_err(explain)?;
                if let Some(scissors) = &self.scissors {
                    scissors.cut();
                }
                Ok(())
            }
            result => Ok(result.map(drop)?),
        }
    }

    fn finish(self: Box<Self>) -> Result<()> {
        let output = self.zip.finish().map_err(explain)?;
        (self.finish)(output)
    }
}
