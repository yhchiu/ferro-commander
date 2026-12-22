//! Loads plugins and presents their sessions as ordinary [`Vfs`] objects.

use crate::{ConnectRequest, Info, Manifest, OpenRequest, Request, abi};
use abi::{Buffer, HostTable, PluginTable, Slice, Status};
use ferro_vfs::*;
use serde::{Serialize, de::DeserializeOwned};
use std::{
    ffi::c_void,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

static HOST: HostTable = HostTable {
    size: size_of::<HostTable>() as u32,
    abi_version: abi::ABI_VERSION,
    log,
};

unsafe extern "C" fn log(level: u32, message: Slice) {
    let level = match level {
        1 => log::Level::Error,
        2 => log::Level::Warn,
        3 => log::Level::Info,
        4 => log::Level::Debug,
        _ => log::Level::Trace,
    };
    // SAFETY: the plugin passes memory that is valid for the call.
    let message = String::from_utf8_lossy(unsafe { message.as_bytes() });
    log::log!(target: "plugin", level, "{message}");
}

/// A plugin that has been loaded. It stays loaded until the program ends.
pub struct LoadedPlugin {
    pub manifest: Manifest,
    pub path: PathBuf,
    table: &'static PluginTable,
}

impl LoadedPlugin {
    /// Loads a plugin and reads its manifest.
    ///
    /// # Safety
    /// This runs code from the file with the rights of the program. The file
    /// must be a well-behaved plugin.
    pub unsafe fn load(path: &Path) -> Result<Arc<Self>> {
        let failed = |error: libloading::Error| {
            VfsError::other(format!("cannot load {}: {error}", path.display()))
        };
        // SAFETY: promised by the caller.
        let table = unsafe {
            let library = libloading::Library::new(path).map_err(failed)?;
            let entry = *library
                .get::<abi::Entry>(abi::ENTRY_SYMBOL)
                .map_err(failed)?;
            let table = entry(&HOST);
            // Rust plugins may have thread-local data with destructors, so
            // unloading them could crash the program later.
            std::mem::forget(library);
            table.as_ref()
        };
        let table = table
            .filter(|table| {
                table.abi_version == abi::ABI_VERSION
                    && table.size as usize >= size_of::<PluginTable>()
            })
            .ok_or_else(|| {
                VfsError::new(
                    ErrorKind::Unsupported,
                    format!(
                        "{} was made for another version of this program",
                        path.display()
                    ),
                )
            })?;
        let mut result = Buffer::EMPTY;
        // SAFETY: the result pointer is valid.
        let status = unsafe { (table.manifest)(&mut result) };
        let manifest = take_result(table, status, result)?;
        Ok(Arc::new(Self {
            manifest,
            path: path.to_owned(),
            table,
        }))
    }

    /// Opens a session.
    pub fn connect(&self, request: &ConnectRequest) -> Result<Arc<dyn Vfs>> {
        let json = to_json(request)?;
        let (mut session, mut error) = (std::ptr::null_mut(), Buffer::EMPTY);
        // SAFETY: all pointers are valid for the call.
        let status = unsafe { (self.table.connect)(Slice::new(&json), &mut session, &mut error) };
        check(self.table, status, error)?;
        let session = Session {
            table: self.table,
            handle: session,
        };
        let info: Info = session.call(&Request::Info)?;
        Ok(Arc::new(PluginFs {
            session: Arc::new(session),
            info,
        }))
    }
}

/// Loads every plugin in a folder. Files that fail are returned with the reason.
///
/// # Safety
/// As for [`LoadedPlugin::load`], for every library in the folder.
pub unsafe fn load_folder(folder: &Path) -> (Vec<Arc<LoadedPlugin>>, Vec<(PathBuf, VfsError)>) {
    let (mut loaded, mut failed) = (Vec::new(), Vec::new());
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|item| Some(item.ok()?.path()))
        .filter(|path| is_plugin_file(path))
        .collect();
    files.sort();
    for path in files {
        // SAFETY: promised by the caller.
        match unsafe { LoadedPlugin::load(&path) } {
            Ok(plugin) => loaded.push(plugin),
            Err(error) => failed.push((path, error)),
        }
    }
    (loaded, failed)
}

/// Plugins are named `ferro_plugin_*`, so that libraries a plugin depends on
/// can live next to it.
fn is_plugin_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let stem = name
        .strip_prefix(std::env::consts::DLL_PREFIX)
        .unwrap_or(name);
    stem.starts_with("ferro_plugin_") && name.ends_with(std::env::consts::DLL_SUFFIX)
}

fn to_json(value: &impl Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|error| VfsError::other(error.to_string()))
}

fn take_bytes(table: &PluginTable, buffer: Buffer) -> Vec<u8> {
    let slice = Slice {
        data: buffer.data,
        len: buffer.len,
    };
    // SAFETY: the plugin filled the buffer, and it is released exactly once.
    unsafe {
        let bytes = if buffer.data.is_null() {
            Vec::new()
        } else {
            slice.as_bytes().to_vec()
        };
        (table.free)(buffer);
        bytes
    }
}

fn check(table: &PluginTable, status: Status, error: Buffer) -> Result<()> {
    if status == abi::OK {
        return Ok(());
    }
    let json = take_bytes(table, error);
    Err(serde_json::from_slice(&json)
        .unwrap_or_else(|_| VfsError::other("the plugin reported an unreadable error")))
}

fn take_result<T: DeserializeOwned>(
    table: &PluginTable,
    status: Status,
    result: Buffer,
) -> Result<T> {
    if status != abi::OK {
        check(table, status, result)?;
        unreachable!("check fails for a status other than OK");
    }
    serde_json::from_slice(&take_bytes(table, result))
        .map_err(|error| VfsError::other(format!("the plugin gave an unreadable answer: {error}")))
}

struct Session {
    table: &'static PluginTable,
    handle: *mut c_void,
}

// SAFETY: the ABI requires sessions to be usable from several threads at once.
unsafe impl Send for Session {}
// SAFETY: as above.
unsafe impl Sync for Session {}

impl Session {
    fn call<T: DeserializeOwned>(&self, request: &Request) -> Result<T> {
        let json = to_json(request)?;
        let mut result = Buffer::EMPTY;
        // SAFETY: the session is open and all pointers are valid for the call.
        let status = unsafe { (self.table.call)(self.handle, Slice::new(&json), &mut result) };
        take_result(self.table, status, result)
    }

    fn open(self: &Arc<Self>, request: &OpenRequest) -> Result<PluginStream> {
        let json = to_json(request)?;
        let (mut stream, mut error) = (std::ptr::null_mut(), Buffer::EMPTY);
        // SAFETY: as in `call`.
        let status =
            unsafe { (self.table.open)(self.handle, Slice::new(&json), &mut stream, &mut error) };
        check(self.table, status, error)?;
        Ok(PluginStream {
            session: self.clone(),
            handle: stream,
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: streams keep the session alive, so none is open any more.
        unsafe { (self.table.disconnect)(self.handle) };
    }
}

struct PluginStream {
    session: Arc<Session>,
    /// Null once closed.
    handle: *mut c_void,
}

// SAFETY: the ABI requires streams to be usable from any one thread at a time.
unsafe impl Send for PluginStream {}

impl PluginStream {
    fn close(&mut self, commit: bool) -> Result<()> {
        let handle = std::mem::replace(&mut self.handle, std::ptr::null_mut());
        if handle.is_null() {
            return Ok(());
        }
        let mut error = Buffer::EMPTY;
        // SAFETY: the handle was open and is not used again.
        let status = unsafe { (self.session.table.close)(handle, commit.into(), &mut error) };
        check(self.session.table, status, error)
    }
}

impl Drop for PluginStream {
    fn drop(&mut self) {
        let _ = self.close(false);
    }
}

impl Read for PluginStream {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let (mut done, mut error) = (0, Buffer::EMPTY);
        let table = self.session.table;
        // SAFETY: the stream is open and `data` is valid for writing.
        let status = unsafe {
            (table.read)(
                self.handle,
                data.as_mut_ptr(),
                data.len(),
                &mut done,
                &mut error,
            )
        };
        check(table, status, error)?;
        if done > data.len() {
            Err(misbehaved())
        } else {
            Ok(done)
        }
    }
}

impl Write for PluginStream {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let (mut done, mut error) = (0, Buffer::EMPTY);
        let table = self.session.table;
        // SAFETY: the stream is open and `data` is valid for reading.
        let status = unsafe {
            (table.write)(
                self.handle,
                data.as_ptr(),
                data.len(),
                &mut done,
                &mut error,
            )
        };
        check(table, status, error)?;
        if done > data.len() {
            Err(misbehaved())
        } else {
            Ok(done)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn misbehaved() -> io::Error {
    io::Error::other("the plugin reported an impossible length")
}

impl WriteStream for PluginStream {
    fn finish(mut self: Box<Self>) -> Result<()> {
        self.close(true)
    }
}

/// A session of a plugin.
struct PluginFs {
    session: Arc<Session>,
    info: Info,
}

impl Vfs for PluginFs {
    fn label(&self) -> String {
        self.info.label.clone()
    }

    fn home(&self) -> VPath {
        self.info.home.clone()
    }

    fn caps(&self) -> Caps {
        // Only the built-in file system may claim to be the local one.
        Caps(self.info.caps.0 & !Caps::LOCAL.0)
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        let mut entries: Vec<Entry> = self.session.call(&Request::List { path: dir.clone() })?;
        // A name with a slash could make a copy write outside its target.
        entries.retain(|entry| {
            !matches!(entry.name.as_str(), "" | "." | "..") && !entry.name.contains(['/', '\0'])
        });
        Ok(entries)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.session.call(&Request::Stat { path: path.clone() })
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let request = OpenRequest::Read {
            path: path.clone(),
            offset,
        };
        Ok(Box::new(self.session.open(&request)?))
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        let request = OpenRequest::Write {
            path: path.clone(),
            options: options.clone(),
        };
        Ok(Box::new(self.session.open(&request)?))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.session
            .call(&Request::CreateDir { path: path.clone() })
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.session
            .call(&Request::RemoveFile { path: path.clone() })
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.session
            .call(&Request::RemoveDir { path: path.clone() })
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        self.session.call(&Request::Rename {
            from: from.clone(),
            to: to.clone(),
            overwrite,
        })
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        self.session.call(&Request::SetMeta {
            path: path.clone(),
            change: *change,
        })
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        self.session.call(&Request::CreateSymlink {
            path: path.clone(),
            target: target.into(),
        })
    }

    fn space(&self, path: &VPath) -> Result<Space> {
        self.session.call(&Request::Space { path: path.clone() })
    }

    fn sync(&self, path: &VPath) -> Result<()> {
        self.session.call(&Request::Sync { path: path.clone() })
    }
}
