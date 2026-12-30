//! The file system of the computer the program runs on.

use crate::*;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[cfg(unix)]
#[path = "unix.rs"]
mod os;
#[cfg(windows)]
#[path = "windows.rs"]
mod os;

#[derive(Debug, Clone, Copy, Default)]
pub struct LocalFs;

impl LocalFs {
    /// Converts an operating-system path. Relative ones are taken from the
    /// current folder.
    pub fn from_native(path: &Path) -> VPath {
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        os::from_native(&absolute)
    }

    /// Converts back to an operating-system path. `None` for a [`VPath`] that
    /// has no counterpart, such as the list of drives on Windows.
    pub fn to_native(path: &VPath) -> Option<PathBuf> {
        os::to_native(path)
    }

    /// Interprets text typed by the user, in the notation of the operating
    /// system, relative to `base`.
    pub fn parse(text: &str, base: &VPath) -> VPath {
        os::parse(text, base)
    }

    /// Gives a copy what the original has besides its contents, permissions and times:
    /// extended attributes, and who else has access to it. Only Linux has such things here.
    pub fn copy_extras(from: &Path, to: &Path) -> io::Result<()> {
        os::copy_extras(from, to)
    }

    /// Where something is without any links on the way. It has to exist.
    pub fn real_path(path: &Path) -> io::Result<VPath> {
        Ok(os::from_native(&fs::canonicalize(path)?))
    }

    /// What a symbolic link has to say in order to lead to this path.
    pub fn target_text(path: &VPath) -> Option<String> {
        Some(names::from_os(os::to_native(path)?.as_os_str()))
    }

    /// The path in the notation of the operating system, for display.
    pub fn show(path: &VPath) -> String {
        os::show(path)
    }
}

fn native(path: &VPath) -> Result<PathBuf> {
    os::to_native(path)
        .ok_or_else(|| VfsError::new(ErrorKind::Unsupported, format!("{path} is not a folder")))
}

/// Why a folder cannot be read. Windows has several ways to say that there is a file in
/// the way.
fn not_listed(folder: &Path, error: io::Error) -> VfsError {
    let mut above = folder.ancestors().take_while(|_| cfg!(windows));
    match above.find_map(|place| fs::metadata(place).ok()) {
        Some(found) if !found.is_dir() => ErrorKind::NotADirectory.into(),
        _ => error.into(),
    }
}

/// Milliseconds since the epoch, also for times before it.
fn to_millis(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_millis() as i64,
        Err(before) => -(before.duration().as_millis() as i64),
    }
}

fn from_millis(millis: i64) -> SystemTime {
    let distance = Duration::from_millis(millis.unsigned_abs());
    if millis >= 0 {
        UNIX_EPOCH + distance
    } else {
        UNIX_EPOCH - distance
    }
}

/// Describes `path`, whose metadata was read without following links.
fn describe(name: String, path: &Path, meta: &fs::Metadata, owners: &mut os::Owners) -> Entry {
    let file_type = meta.file_type();
    // On Windows this includes junctions.
    let is_link = file_type.is_symlink();
    // Size and time of a link are those of its target, as the user expects from
    // a listing. A broken link describes itself.
    let target = if is_link {
        fs::metadata(path).ok()
    } else {
        None
    };
    let shown = target.as_ref().unwrap_or(meta);
    let kind = if is_link {
        if shown.is_dir() {
            Kind::LinkToDir
        } else {
            Kind::LinkToFile
        }
    } else if file_type.is_dir() {
        Kind::Dir
    } else if file_type.is_file() {
        Kind::File
    } else {
        Kind::Other
    };
    let [owner, group] = owners.of(shown);
    Entry {
        hidden: os::is_hidden(&name, meta),
        readonly: shown.permissions().readonly(),
        size: if shown.is_file() { shown.len() } else { 0 },
        modified: shown.modified().ok().map(to_millis),
        mode: os::mode(shown),
        online_only: shown.is_file() && os::is_online_only(shown),
        link_target: if is_link {
            fs::read_link(path)
                .ok()
                .map(|target| os::link_text(&target))
        } else {
            None
        },
        created: os::created(shown),
        accessed: os::accessed(shown),
        owner,
        group,
        attributes: os::attributes(meta),
        stored: false,
        kind,
        name,
    }
}

impl Vfs for LocalFs {
    fn label(&self) -> String {
        String::new()
    }

    fn home(&self) -> VPath {
        std::env::home_dir().map_or_else(VPath::root, |home| Self::from_native(&home))
    }

    fn caps(&self) -> Caps {
        Caps::WRITE | Caps::RENAME | Caps::SET_MODIFIED | Caps::SPACE | Caps::LOCAL | os::CAPS
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        let Some(native) = os::to_native(dir) else {
            return os::list_virtual(dir);
        };
        let mut entries = Vec::new();
        let mut owners = os::Owners::default();
        for item in fs::read_dir(&native).map_err(|error| not_listed(&native, error))? {
            let item = item?;
            let name = names::from_os(&item.file_name());
            match item.metadata() {
                Ok(meta) => {
                    entries.push(describe(name, &item.path(), &meta, &mut owners));
                }
                // Deleted since the folder was read.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                // Unreadable items are still listed, so the user can see them.
                Err(_) => entries.push(Entry::new(name, Kind::Other)),
            }
        }
        Ok(entries)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        let Some(name) = path.name() else {
            return Ok(Entry {
                hidden: false,
                ..Entry::new("/", Kind::Dir)
            });
        };
        let Some(native) = os::to_native(path) else {
            return Ok(Entry::new(name, Kind::Dir));
        };
        let meta = fs::symlink_metadata(&native)?;
        let owners = &mut os::Owners::default();
        Ok(describe(name.to_owned(), &native, &meta, owners))
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let native = native(path)?;
        let mut file = File::open(&native)?;
        if file.metadata()?.is_dir() {
            return Err(ErrorKind::IsADirectory.into());
        }
        if offset > 0 {
            file.seek(SeekFrom::Start(offset))?;
        }
        Ok(Box::new(file))
    }

    fn open_check(&self, path: &VPath) -> Result<ReadStream> {
        os::open_uncached(&native(path)?)
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        let mut open = OpenOptions::new();
        match options.mode {
            WriteMode::CreateNew => open.write(true).create_new(true),
            WriteMode::Overwrite => open.write(true).create(true).truncate(true),
            WriteMode::Append => open.append(true),
        };
        let native = native(path)?;
        unfinished::begins(self, path, options);
        let file = open.open(native);
        if file.is_err() {
            unfinished::ends(self, path);
        }
        Ok(Box::new(LocalWriter(file?)))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        Ok(fs::create_dir(native(path)?)?)
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        let result = os::remove_file(&native(path)?).map_err(VfsError::from);
        unfinished::removed(self, path, result)
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        Ok(fs::remove_dir(native(path)?)?)
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        os::rename(&native(from)?, &native(to)?, overwrite)?;
        unfinished::ends(self, from);
        Ok(())
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        let native = native(path)?;
        if let Some(modified) = change.modified {
            os::set_modified(&native, from_millis(modified))?;
        }
        if let Some(mode) = change.mode {
            os::set_mode(&native, mode)?;
        }
        if change.readonly.is_some() || change.hidden.is_some() {
            os::set_marks(&native, change.readonly, change.hidden)?;
        }
        Ok(())
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        os::create_symlink(&native(path)?, Path::new(&names::to_os(target)))
    }

    fn space(&self, path: &VPath) -> Result<Space> {
        os::space(&native(path)?)
    }

    fn sync(&self, path: &VPath) -> Result<()> {
        Ok(os::sync(&native(path)?)?)
    }

    fn native_path(&self, path: &VPath) -> Option<PathBuf> {
        os::to_native(path)
    }
}

struct LocalWriter(File);

impl Write for LocalWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl WriteStream for LocalWriter {
    fn finish(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}
