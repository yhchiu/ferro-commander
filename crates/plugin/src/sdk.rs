//! What a plugin written in Rust needs: the [`Plugin`] trait and
//! [`export_plugin!`](crate::export_plugin).

use crate::{
    Answer, ConnectRequest, FileRequest, Keeper, Manifest, Nobody, Page, Question, User, abi,
    ffi::{self, guard, parse, respond},
    serve,
    session::{Session, SessionFs},
};
use abi::{Buffer, HostTable, PluginTable, Slice, Status, UserTable};
use ferro_temporary::Room;
use ferro_vfs::{ErrorKind, LocalFs, Result, VPath, Vfs};
use std::{
    collections::BTreeMap,
    ffi::c_void,
    marker::PhantomData,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock, PoisonError, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

pub trait Plugin: 'static {
    fn manifest() -> Manifest;

    /// Opens a session. Dropping the returned value closes it. Until this returns,
    /// the user can be asked. The [`Keeper`] works until then, or until the returned
    /// value has been dropped, and does nothing after that.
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
/// `crate-type = ["cdylib"]`. The library cannot have a `#[global_allocator]` of its own,
/// since this has one that tells the program if there is no memory left.
#[macro_export]
macro_rules! export_plugin {
    ($plugin:ty) => {
        #[global_allocator]
        static MEMORY: $crate::memory::Watched = $crate::memory::Watched;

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
    if host.is_null() {
        return std::ptr::null();
    }
    // Another host does not use the table, but tells the user which version it has.
    // SAFETY: promised by the caller.
    if let Some(host) = unsafe { HostTable::read(host) } {
        HostLogger::install(&host);
        if let Some(missing) = host.memory_missing {
            // SAFETY: the program allows this at any time.
            unsafe { ferro_memory::watch(missing) };
        }
        if let Some(room) = HostRoom::of(&host) {
            ferro_temporary::install(Arc::new(room));
            // All of this is new in version 1.9.4.
            KNOWS_COPIES.store(true, Ordering::Relaxed);
            serve::MAY_INTERRUPT.store(true, Ordering::Relaxed);
        }
    }
    &Exports::<P>::TABLE
}

/// Whether the host understands [`Question::copies`]. That came together with its room for
/// temporary files. An older one would show a question without words.
static KNOWS_COPIES: AtomicBool = AtomicBool::new(false);

/// The program decides about temporary files.
struct HostRoom {
    folder: unsafe extern "C" fn(*mut Buffer) -> Status,
    take: unsafe extern "C" fn(Slice, u64, u8, *mut Buffer) -> Status,
    give_back: unsafe extern "C" fn(u64),
    free: unsafe extern "C" fn(Buffer),
}

impl HostRoom {
    fn of(host: &HostTable) -> Option<Self> {
        Some(Self {
            folder: host.temporary_folder?,
            take: host.take_room?,
            give_back: host.give_room_back?,
            free: host.free?,
        })
    }

    fn ask(&self, folder: &Path, bytes: u64, is_question: bool) -> Result<()> {
        let folder = ffi::to_json(&LocalFs::from_native(folder))?;
        let mut error = Buffer::EMPTY;
        // SAFETY: all pointers are valid for the call.
        let status =
            unsafe { (self.take)(Slice::new(&folder), bytes, is_question.into(), &mut error) };
        ffi::check(self.free, status, error)
    }
}

impl Room for HostRoom {
    fn folder(&self) -> Result<PathBuf> {
        let mut result = Buffer::EMPTY;
        // SAFETY: the result pointer is valid.
        let status = unsafe { (self.folder)(&mut result) };
        let folder: VPath = ffi::take_result(self.free, status, result)?;
        LocalFs::to_native(&folder).ok_or(ErrorKind::InvalidName.into())
    }

    fn take(&self, folder: &Path, bytes: u64) -> Result<()> {
        self.ask(folder, bytes, false)
    }

    fn check(&self, folder: &Path, bytes: u64) -> Result<()> {
        self.ask(folder, bytes, true)
    }

    fn give_back(&self, bytes: u64) {
        // SAFETY: the host allows this at any time.
        unsafe { (self.give_back)(bytes) }
    }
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
struct HostUser(UserTable, Arc<Line>);

// SAFETY: the host allows questions from any thread.
unsafe impl Send for HostUser {}
// SAFETY: as above.
unsafe impl Sync for HostUser {}

impl User for HostUser {
    fn ask(&self, question: &Question) -> Result<Answer> {
        let json = ffi::to_json(question)?;
        let mut result = Buffer::EMPTY;
        // SAFETY: the table is valid while connecting, and so are the pointers.
        let status = unsafe { (self.0.ask)(self.0.context, Slice::new(&json), &mut result) };
        ffi::take_result(self.0.free, status, result)
    }

    fn may_copy(&self, bytes: u64) -> Result<()> {
        if !KNOWS_COPIES.load(Ordering::Relaxed) {
            return Ok(());
        }
        let question = Question {
            copies: Some(bytes),
            ..Question::default()
        };
        self.ask(&question).map(drop)
    }

    fn browse(&self, page: &Page, is_done: &mut dyn FnMut() -> bool) -> Result<()> {
        unsafe extern "C" fn ask(waiting: *mut c_void) -> u8 {
            // SAFETY: the host passes on what it got below, while that is borrowed.
            let is_done = unsafe { &mut *waiting.cast::<&mut dyn FnMut() -> bool>() };
            is_done().into()
        }
        let browse = self.0.browse.ok_or(ErrorKind::Unsupported)?;
        let json = ffi::to_json(page)?;
        let mut error = Buffer::EMPTY;
        // A panic must not reach the host, and goes on after that.
        let mut panic = None;
        let mut guarded = || match catch_unwind(AssertUnwindSafe(&mut *is_done)) {
            Ok(is_done) => is_done,
            Err(payload) => {
                panic = Some(payload);
                true
            }
        };
        let mut guarded: &mut dyn FnMut() -> bool = &mut guarded;
        let waiting = (&raw mut guarded).cast();
        // SAFETY: as in `ask`.
        let status = unsafe { browse(self.0.context, Slice::new(&json), waiting, ask, &mut error) };
        let result = ffi::check(self.0.free, status, error);
        if let Some(payload) = panic {
            resume_unwind(payload);
        }
        result
    }

    fn keeper(&self) -> Option<Arc<dyn Keeper>> {
        self.0.keep?;
        Some(self.1.clone())
    }
}

/// Where the host keeps secrets, until the session ends. Threads of a plugin may live
/// longer than that.
struct Line(RwLock<Option<UserTable>>);

// SAFETY: the host allows this from any thread.
unsafe impl Send for Line {}
// SAFETY: as above.
unsafe impl Sync for Line {}

impl Keeper for Line {
    fn keep(&self, secrets: &BTreeMap<String, String>) -> Result<()> {
        // Held until the end, so that the host does not go away meanwhile.
        let table = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let table = table.as_ref().ok_or(ErrorKind::Unsupported)?;
        let keep = table.keep.ok_or(ErrorKind::Unsupported)?;
        let json = ffi::to_json(secrets)?;
        let mut error = Buffer::EMPTY;
        // SAFETY: the session exists as long as there is a table.
        let status = unsafe { keep(table.keeper, Slice::new(&json), &mut error) };
        ffi::check(table.free, status, error)
    }
}

/// Dropped when a session ends, or when there is none.
struct HangUp(Arc<Line>);

impl Drop for HangUp {
    fn drop(&mut self) {
        *self.0.0.write().unwrap_or_else(PoisonError::into_inner) = None;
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
        make_room: Some(Self::make_room),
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

    unsafe extern "C" fn make_room() -> u8 {
        let result = catch_unwind(ferro_temporary::make_room);
        result.unwrap_or_default().into()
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
                let open = |user: &dyn User| P::connect(&parse(request)?, user);
                session.write(open_session(user, open)?);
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
                let open = |user: &dyn User| P::open_file(&request, around, user);
                session.write(open_session(user, open)?);
                Ok(())
            })
        }
    }
}

/// Opens a session with the user of the host, if there is one.
///
/// # Safety
/// `user` must be null or valid until this returns, and what it says about secrets until
/// the session is disconnected.
unsafe fn open_session(
    user: *const UserTable,
    open: impl FnOnce(&dyn User) -> Result<Box<dyn Vfs>>,
) -> Result<*mut c_void> {
    // SAFETY: promised by the caller.
    let Some(table) = (unsafe { UserTable::read(user) }) else {
        return Ok(serve::open_session(open(&Nobody)?.into()));
    };
    let line = Arc::new(Line(RwLock::new(Some(table))));
    let end = HangUp(line.clone());
    let fs = open(&HostUser(table, line))?;
    Ok(serve::open_guarded(fs.into(), end))
}
