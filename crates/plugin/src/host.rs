//! Loads plugins and presents their sessions as ordinary [`Vfs`] objects.

use crate::{
    ConnectRequest, FileRequest, Manifest, User, abi,
    ffi::{self, check, take_result, to_json},
    inspect, serve,
    session::{Session, SessionFs},
};
pub use crate::{
    inspect::{LoadError, check as check_file},
    opened::OpenedFile,
};
use abi::{Buffer, HostTable, PluginTable, Slice, Status, UserTable};
use ferro_vfs::*;
use std::{
    env::consts::{DLL_PREFIX, DLL_SUFFIX},
    error::Error,
    ffi::c_void,
    fs::File,
    path::{Path, PathBuf},
    sync::Arc,
};

static HOST: HostTable = HostTable {
    size: size_of::<HostTable>() as u32,
    abi_version: abi::ABI_VERSION,
    log,
};

/// For the file systems that the host hands over.
static FILE_SYSTEMS: PluginTable = serve::TABLE;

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
    table: PluginTable,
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
            table,
        }))
    }

    /// Opens a session. The plugin may have questions for the user meanwhile.
    pub fn connect(&self, request: &ConnectRequest, user: &dyn User) -> Result<Arc<dyn Vfs>> {
        let json = to_json(request)?;
        let (mut session, mut error) = (std::ptr::null_mut(), Buffer::EMPTY);
        // SAFETY: all pointers are valid for the call.
        let status = unsafe {
            match self.table.connect_asking {
                Some(connect) => {
                    let user = user_table(&user);
                    connect(Slice::new(&json), &user, &mut session, &mut error)
                }
                None => (self.table.connect)(Slice::new(&json), &mut session, &mut error),
            }
        };
        self.finish(status, session, error)
    }

    /// Opens a file in the file system `around`. See [`crate::Plugin::open_file`] for
    /// what the result promises, and [`OpenedFile`] for a more convenient one.
    pub fn open_session(
        &self,
        request: &FileRequest,
        around: Arc<dyn Vfs>,
        user: &dyn User,
    ) -> Result<Arc<dyn Vfs>> {
        let open = self.table.open_file.ok_or(ErrorKind::Unsupported)?;
        let json = to_json(request)?;
        let (mut session, mut error) = (std::ptr::null_mut(), Buffer::EMPTY);
        let user = user_table(&user);
        // SAFETY: all pointers are valid for the call, and the session for the file
        // system around the file belongs to the plugin from now on.
        let status = unsafe {
            let around = serve::open_session(around);
            let request = Slice::new(&json);
            open(
                request,
                &FILE_SYSTEMS,
                around,
                &user,
                &mut session,
                &mut error,
            )
        };
        self.finish(status, session, error)
    }

    fn finish(&self, status: Status, session: *mut c_void, error: Buffer) -> Result<Arc<dyn Vfs>> {
        check(self.table.free, status, error)?;
        // SAFETY: the plugin has just opened it.
        let session = unsafe { Session::new(self.table, session) };
        Ok(Arc::new(SessionFs::new(session)?.without_local()))
    }
}

/// Valid as long as `user`.
fn user_table(user: &&dyn User) -> UserTable {
    UserTable {
        size: size_of::<UserTable>() as u32,
        context: std::ptr::from_ref(user).cast_mut().cast(),
        ask,
        free: ffi::free,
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
