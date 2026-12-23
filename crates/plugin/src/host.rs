//! Loads plugins and presents their sessions as ordinary [`Vfs`] objects.

pub use crate::inspect::{LoadError, check as check_file};
use crate::{
    ConnectRequest, Info, Manifest, OpenRequest, Request, User, abi,
    ffi::{self, check, take_result, to_json},
    inspect,
};
use abi::{Buffer, HostTable, PluginTable, Slice, Status, UserTable};
use ferro_vfs::*;
use serde::de::DeserializeOwned;
use std::{
    env::consts::{DLL_PREFIX, DLL_SUFFIX},
    error::Error,
    ffi::c_void,
    fs::File,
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

/// Passes a question on to the [`User`] that `context` points to.
unsafe extern "C" fn ask(context: *mut c_void, question: Slice, result: *mut Buffer) -> Status {
    // SAFETY: the plugin asks only while connecting, when `context` is valid, and
    // the other pointers are valid for the call.
    unsafe {
        ffi::guard(result, || {
            let user = *context.cast::<&dyn User>();
            result.write(ffi::respond(&user.ask(&ffi::parse(question)?)?)?);
            Ok(())
        })
    }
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
    pub unsafe fn load(path: &Path) -> Result<Arc<Self>, LoadError> {
        let file = File::open(path);
        let mut file = file.map_err(|error| LoadError::Unreadable(error.into()))?;
        inspect::check(&mut file)?;
        drop(file);
        // SAFETY: promised by the caller.
        let table = unsafe {
            let library = libloading::Library::new(path);
            let library = library.map_err(|error| LoadError::Failed(reason(&error)))?;
            let entry = library.get::<abi::Entry>(abi::ENTRY_SYMBOL);
            let entry = *entry.map_err(|_| LoadError::NotAPlugin)?;
            let table = entry(&HOST);
            // Rust plugins may have thread-local data with destructors, so
            // unloading them could crash the program later.
            std::mem::forget(library);
            PluginTable::read(table).map_err(LoadError::OtherVersion)?
        };
        let mut result = Buffer::EMPTY;
        // SAFETY: the result pointer is valid.
        let status = unsafe { (table.manifest)(&mut result) };
        let manifest = take_result(table.free, status, result)
            .map_err(|error| LoadError::Failed(error.to_string()))?;
        Ok(Arc::new(Self {
            manifest,
            path: path.to_owned(),
            // As long-lived as the library.
            table: Box::leak(Box::new(table)),
        }))
    }

    /// Opens a session. The plugin may have questions for the user meanwhile.
    pub fn connect(&self, request: &ConnectRequest, user: &dyn User) -> Result<Arc<dyn Vfs>> {
        let json = to_json(request)?;
        let (mut session, mut error) = (std::ptr::null_mut(), Buffer::EMPTY);
        let user = UserTable {
            size: size_of::<UserTable>() as u32,
            context: (&raw const user).cast_mut().cast(),
            ask,
            free: ffi::free,
        };
        // SAFETY: all pointers are valid for the call.
        let status = unsafe {
            match self.table.connect_asking {
                Some(connect) => connect(Slice::new(&json), &user, &mut session, &mut error),
                None => (self.table.connect)(Slice::new(&json), &mut session, &mut error),
            }
        };
        check(self.table.free, status, error)?;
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

/// What the system says about a library that it does not load.
fn reason(error: &libloading::Error) -> String {
    let mut cause: &dyn Error = error;
    while let Some(next) = cause.source() {
        cause = next;
    }
    cause.to_string()
}

/// The files in a folder that are called like plugins.
pub fn plugin_files(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|item| Some(item.ok()?.path()))
        .filter(|path| short_name(path).is_some())
        .collect();
    files.sort();
    files
}

const PREFIX: &str = "ferro_plugin_";

/// The part of a file name that tells plugins apart, which is the same on all
/// systems. Plugins are named `ferro_plugin_*`, so that libraries a plugin depends on
/// can live next to it.
pub fn short_name(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    let name = name.strip_prefix(DLL_PREFIX).unwrap_or(name);
    name.strip_prefix(PREFIX)?.strip_suffix(DLL_SUFFIX)
}

/// The name of the file for a plugin, see [`short_name`].
pub fn file_name(short_name: &str) -> String {
    format!("{DLL_PREFIX}{PREFIX}{short_name}{DLL_SUFFIX}")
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
        take_result(self.table.free, status, result)
    }

    fn open(self: &Arc<Self>, request: &OpenRequest) -> Result<PluginStream> {
        let json = to_json(request)?;
        let (mut stream, mut error) = (std::ptr::null_mut(), Buffer::EMPTY);
        // SAFETY: as in `call`.
        let status =
            unsafe { (self.table.open)(self.handle, Slice::new(&json), &mut stream, &mut error) };
        check(self.table.free, status, error)?;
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
        check(self.session.table.free, status, error)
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
        check(table.free, status, error)?;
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
        check(table.free, status, error)?;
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
