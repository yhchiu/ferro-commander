//! New zip archives.

use super::{Data, Item, Level, Options, Packer, target::*};
use crate::zip::raw::{Header, clock};
use ferro_plugin::vfs::{Result, VfsError};
use std::{
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use zip::{
    AesMode, CompressionMethod, System,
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

fn describe(item: &Item, mode: u32) -> Result<FullFileOptions<'static, 'static>> {
    let mut options = FullFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        // Otherwise nobody would look at the permissions.
        .system(System::Unix)
        .last_modified_time(clock(item.modified).unwrap_or_default())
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

fn add_folder<W: Write + Seek>(zip: &mut ZipWriter<W>, item: &Item) -> Result<()> {
    let options = describe(item, 0o755)?;
    let added = zip.add_directory(item.path.as_str(), options);
    added.map_err(explain)
}

fn add_link<W: Write + Seek>(zip: &mut ZipWriter<W>, item: &Item, target: &str) -> Result<()> {
    let options = describe(item, 0o777)?;
    let added = zip.add_symlink(item.path.as_str(), target, options);
    added.map_err(explain)
}

fn start_file<W: Write + Seek>(
    zip: &mut ZipWriter<W>,
    item: &Item,
    size: Option<u64>,
    level: Level,
    password: Option<&str>,
) -> Result<()> {
    let mut options = describe(item, 0o644)?;
    let level = match level {
        Level::Store => None,
        Level::Fast => Some(1),
        Level::Normal => Some(6),
        Level::Best => Some(9),
    };
    if level.is_some() && size != Some(0) {
        options = options
            .compression_method(CompressionMethod::Deflated)
            .compression_level(level);
    }
    if let Some(password) = password {
        options = options.with_aes_encryption(AesMode::Aes256, password);
    }
    let options = options.large_file(size.is_none_or(|size| size >= LARGE));
    zip.start_file(item.path.as_str(), options).map_err(explain)
}

impl<W: Write + Seek + Send> Packer for ZipPacker<W> {
    fn folder(&mut self, item: &Item) -> Result<()> {
        add_folder(&mut self.zip, item)
    }

    fn link(&mut self, item: &Item, target: &str) -> Result<()> {
        add_link(&mut self.zip, item, target)
    }

    fn file(&mut self, item: &Item, mut data: Data) -> Result<()> {
        let password = self.password.as_deref();
        start_file(&mut self.zip, item, data.size(), self.level, password)?;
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

/// A folder or a link for an archive that is there already: the bytes in front of the list,
/// and the item in the list.
pub fn small(item: &Item, target: Option<&str>) -> Result<(Vec<u8>, Header)> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    match target {
        Some(target) => add_link(&mut zip, item, target)?,
        None => add_folder(&mut zip, item)?,
    }
    let mut bytes = zip.finish().map_err(explain)?.into_inner();
    // The end of the archive says where the list begins.
    let end = bytes.len() - 6;
    let list = bytes[end..][..4].iter().rev();
    let list = list.fold(0, |sum, byte| sum << 8 | usize::from(*byte));
    let header = Header::read(&mut &bytes[list..], false)?;
    bytes.truncate(list);
    Ok((bytes, header))
}

/// A file that was packed for an archive that is there already.
pub struct Packed {
    pub path: String,
    pub start: u64,
    pub end: u64,
    /// Its item in the list.
    pub header: Header,
}

/// New files for an archive that is there already.
pub struct Part {
    pub place: Place,
    /// In the order in which they came. Those that broke off are missing.
    pub files: Vec<Option<Packed>>,
    going: Going,
}

/// Where the bytes from the writer of archives go.
enum Going {
    /// They are the file.
    Place,
    /// They are its item in the list.
    List(Vec<u8>),
    Nowhere,
}

impl Part {
    pub fn new(place: Place) -> Self {
        Self {
            place,
            files: Vec::new(),
            going: Going::Nowhere,
        }
    }
}

/// What the writer of archives gets instead of a [`Part`]. It believes that it makes an
/// archive with a single file.
#[derive(Clone)]
struct Loan(Arc<Mutex<Part>>);

impl Loan {
    fn part(&self) -> MutexGuard<'_, Part> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Never happens. But only what can be read may tell when a file is complete.
impl Read for Loan {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl Write for Loan {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let part = &mut *self.part();
        match &mut part.going {
            Going::Place => part.place.write(data),
            Going::List(list) => list.write(data),
            Going::Nowhere => Ok(data.len()),
        }
    }

    /// This only happens when the file is complete.
    fn flush(&mut self) -> io::Result<()> {
        let part = &mut *self.part();
        if matches!(part.going, Going::Place) {
            part.going = Going::List(Vec::new());
        }
        Ok(())
    }
}

impl Seek for Loan {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let part = &mut *self.part();
        match &part.going {
            Going::Place => part.place.seek(to),
            Going::List(list) => Ok(part.place.position() + list.len() as u64),
            Going::Nowhere => Ok(part.place.position()),
        }
    }
}

/// Packs new files for an archive that is there already.
pub struct Adder {
    pub part: Arc<Mutex<Part>>,
    pub level: Level,
    pub password: Option<String>,
}

impl Adder {
    fn pack(&self, item: &Item, data: &mut Data) -> Result<()> {
        let mut zip = ZipWriter::new(Loan(self.part.clone())).set_auto_large_file();
        zip.set_flush_on_finish_file(true);
        let password = self.password.as_deref();
        let started = start_file(&mut zip, item, data.size(), self.level, password);
        if let Err(error) = started.and_then(|()| Ok(io::copy(data, &mut zip).map(drop)?)) {
            // It still wants to complete the archive.
            Loan(self.part.clone()).part().going = Going::Nowhere;
            return Err(error);
        }
        zip.finish().map(drop).map_err(explain)
    }
}

impl Packer for Adder {
    fn folder(&mut self, _: &Item) -> Result<()> {
        super::unsupported("folders are added later")
    }

    fn link(&mut self, _: &Item, _: &str) -> Result<()> {
        super::unsupported("links are added later")
    }

    fn file(&mut self, item: &Item, mut data: Data) -> Result<()> {
        let loan = Loan(self.part.clone());
        let start = {
            let mut part = loan.part();
            part.going = Going::Place;
            part.place.position()
        };
        let result = self.pack(item, &mut data);
        let part = &mut *loan.part();
        let going = std::mem::replace(&mut part.going, Going::Nowhere);
        let packed = match (result, going) {
            (Ok(()), Going::List(list)) => Some(Packed {
                path: item.path.clone(),
                start,
                end: part.place.position(),
                header: Header::read(&mut list.as_slice(), false)?,
            }),
            (Ok(()), _) => return Err(VfsError::other("the archive has no list")),
            (Err(_), _) if data.is_broken() => {
                part.place.go_back(start)?;
                None
            }
            (Err(error), _) => return Err(error),
        };
        part.files.push(packed);
        Ok(())
    }

    fn finish(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}
