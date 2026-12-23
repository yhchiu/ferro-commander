//! What a plugin written in Rust needs: the [`Plugin`] trait and
//! [`export_plugin!`](crate::export_plugin).

use crate::{
    Answer, ConnectRequest, FileRequest, Manifest, Nobody, Question, User, abi,
    ffi::{self, guard, parse, respond},
    serve,
    session::{Session, SessionFs},
};
use abi::{Buffer, HostTable, PluginTable, Slice, Status, UserTable};
use ferro_vfs::{ErrorKind, Result, Vfs};
use std::{
    ffi::c_void,
    marker::PhantomData,
    sync::{Arc, OnceLock},
};

pub trait Plugin: 'static {
    fn manifest() -> Manifest;

    /// Opens a session. Dropping the returned value closes it. Until this returns,
    /// the user can be asked.
    fn connect(_request: &ConnectRequest, _user: &dyn User) -> Result<Box<dyn Vfs>> {
        Err(ErrorKind::Unsupported.into())
    }

    /// Opens a file, such as an archive, whose contents are a file system. The file is
    /// in the file system `around`, which has [`Caps::LOCAL`] if other programs can
    /// open it too.
    ///
    /// Fails with [`ErrorKind::Unsupported`] if the contents are something else than
    /// the plugin knows, so that another plugin can be tried.
    ///
    /// Several sessions can exist for the same file. All changes that are made
    /// through one take effect together with [`Vfs::sync`], and never if it is
    /// dropped before. If that fails, the file stays what it was: see
    /// [`ferro_vfs::NewFile`]. The other sessions need not notice.
    ///
    /// [`Caps::LOCAL`]: ferro_vfs::Caps::LOCAL
    fn open_file(
        _request: &FileRequest,
        _around: Arc<dyn Vfs>,
        _user: &dyn User,
    ) -> Result<Box<dyn Vfs>> {
        Err(ErrorKind::Unsupported.into())
    }
}

/// Makes a [`Plugin`] available to the program. Use it once, in a library with
/// `crate-type = ["cdylib"]`.
#[macro_export]
macro_rules! export_plugin {
    ($plugin:ty) => {
        /// Entry point called by the host.
        ///
        /// # Safety
        /// `host` must be null or point to a table that is valid forever.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn ferro_plugin_entry(
            host: *const $crate::abi::HostTable,
        ) -> *const $crate::abi::PluginTable {
            // SAFETY: promised by the caller.
            unsafe { $crate::sdk::entry::<$plugin>(host) }
        }
    };
}

/// Implementation of the exported function.
///
/// # Safety
/// `host` must be null or point to a table that is valid forever.
pub unsafe fn entry<P: Plugin>(host: *const HostTable) -> *const PluginTable {
    // SAFETY: promised by the caller.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return std::ptr::null();
    };
    // Another host does not use the table, but tells the user which version it has.
    if host.abi_version == abi::ABI_VERSION {
        HostLogger::install(host);
    }
    &Exports::<P>::TABLE
}

/// Sends log messages of the plugin to the log of the program.
struct HostLogger(unsafe extern "C" fn(u32, Slice));

impl HostLogger {
    fn install(host: &HostTable) {
        static LOGGER: OnceLock<HostLogger> = OnceLock::new();
        let logger = LOGGER.get_or_init(|| HostLogger(host.log));
        if log::set_logger(logger).is_ok() {
            log::set_max_level(log::LevelFilter::Debug);
        }
    }
}

impl log::Log for HostLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        // Libraries log every packet at lower levels.
        metadata.level() <= log::Level::Info || metadata.target().starts_with("ferro")
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            let message = format!("[{}] {}", record.target(), record.args());
            // SAFETY: the message outlives the call.
            unsafe { (self.0)(record.level() as u32, Slice::new(message.as_bytes())) };
        }
    }

    fn flush(&self) {}
}

/// The user, as far as the host can reach them.
struct HostUser<'a>(&'a UserTable);

// SAFETY: the host allows questions from any thread.
unsafe impl Send for HostUser<'_> {}
// SAFETY: as above.
unsafe impl Sync for HostUser<'_> {}

impl User for HostUser<'_> {
    fn ask(&self, question: &Question) -> Result<Answer> {
        let json = ffi::to_json(question)?;
        let mut result = Buffer::EMPTY;
        // SAFETY: the table is valid while connecting, and so are the pointers.
        let status = unsafe { (self.0.ask)(self.0.context, Slice::new(&json), &mut result) };
        ffi::take_result(self.0.free, status, result)
    }
}

/// The exported functions for one plugin type. Their contracts are documented
/// on [`PluginTable`].
struct Exports<P>(PhantomData<P>);

impl<P: Plugin> Exports<P> {
    const TABLE: PluginTable = PluginTable {
        manifest: Self::manifest,
        connect: Self::connect,
        connect_asking: Some(Self::connect_asking),
        open_file: Some(Self::open_file),
        ..serve::TABLE
    };

    unsafe extern "C" fn manifest(result: *mut Buffer) -> Status {
        // SAFETY: the host passes a valid result pointer, here and below.
        unsafe {
            guard(result, || {
                result.write(respond(&P::manifest())?);
                Ok(())
            })
        }
    }

    unsafe extern "C" fn connect(
        request: Slice,
        session: *mut *mut c_void,
        error: *mut Buffer,
    ) -> Status {
        // SAFETY: promised by the host.
        unsafe { Self::connect_asking(request, std::ptr::null(), session, error) }
    }

    unsafe extern "C" fn connect_asking(
        request: Slice,
        user: *const UserTable,
        session: *mut *mut c_void,
        error: *mut Buffer,
    ) -> Status {
        // SAFETY: all pointers are valid for the call.
        unsafe {
            guard(error, || {
                let fs = with_user(user, |user| P::connect(&parse(request)?, user))?;
                session.write(serve::open_session(fs.into()));
                Ok(())
            })
        }
    }

    unsafe extern "C" fn open_file(
        request: Slice,
        table: *const PluginTable,
        around: *mut c_void,
        user: *const UserTable,
        session: *mut *mut c_void,
        error: *mut Buffer,
    ) -> Status {
        // SAFETY: as in `connect_asking`, and the session `around` is ours now.
        unsafe {
            guard(error, || {
                let table = PluginTable::read(table).map_err(|_| ErrorKind::Unsupported)?;
                let around = SessionFs::new(Session::new(table, around))?;
                let request = parse(request)?;
                let around = Arc::new(around);
                let fs = with_user(user, |user| P::open_file(&request, around, user))?;
                session.write(serve::open_session(fs.into()));
                Ok(())
            })
        }
    }
}

/// Runs `work` with the user of the host, if there is one.
///
/// # Safety
/// `user` must be null or valid until this returns.
unsafe fn with_user<T>(user: *const UserTable, work: impl FnOnce(&dyn User) -> T) -> T {
    // SAFETY: promised by the caller.
    let host = unsafe { user.as_ref() }.map(HostUser);
    work(host.as_ref().map_or(&Nobody as &dyn User, |user| user))
}
