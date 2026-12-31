//! Loads plugins and presents their sessions as ordinary [`Vfs`] objects.

use crate::{
    Answer, ConnectRequest, FileRequest, Keeper, Manifest, Question, User, abi,
    ffi::{self, check, take_result, to_json},
    inspect, serve,
    session::{Session, SessionFs},
};
pub use crate::{
    inspect::{LoadError, check as check_file},
    opened::OpenedFile,
};
use abi::{Buffer, HostTable, IsDone, PluginTable, Slice, Status, UserTable};
use ferro_vfs::*;
use std::{
    env::consts::{DLL_PREFIX, DLL_SUFFIX},
    error::Error,
    ffi::c_void,
    fs::File,
    panic::catch_unwind,
    path::{Path, PathBuf},
    sync::Arc,
};

static HOST: HostTable = HostTable {
    size: size_of::<HostTable>() as u32,
    abi_version: abi::ABI_VERSION,
    log,
    temporary_folder: Some(temporary_folder),
    take_room: Some(take_room),
    give_room_back: Some(give_room_back),
    free: Some(ffi::free),
    memory_missing: Some(memory_missing),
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

unsafe extern "C" fn temporary_folder(result: *mut Buffer) -> Status {
    // SAFETY: the plugin passes a valid result pointer.
    unsafe {
        ffi::guard(result, || {
            let folder = ferro_temporary::room().folder()?;
            result.write(ffi::respond(&LocalFs::from_native(&folder))?);
            Ok(())
        })
    }
}

unsafe extern "C" fn take_room(
    folder: Slice,
    bytes: u64,
    is_question: u8,
    error: *mut Buffer,
) -> Status {
    // SAFETY: the plugin passes pointers that are valid for the call.
    unsafe {
        ffi::guard(error, || {
            let folder: VPath = ffi::parse(folder)?;
            let folder = LocalFs::to_native(&folder).ok_or(ErrorKind::InvalidName)?;
            let room = ferro_temporary::room();
            match is_question {
                0 => room.take(&folder, bytes),
                _ => room.check(&folder, bytes),
            }
        })
    }
}

unsafe extern "C" fn give_room_back(bytes: u64) {
    // There is nobody to tell about a panic, and it must not reach the plugin.
    let _ = catch_unwind(|| ferro_temporary::room().give_back(bytes));
}

/// Plugins have an allocator of their own.
unsafe extern "C" fn memory_missing(bytes: u64) {
    ferro_memory::tell(bytes);
}

/// Passes a question on to the [`User`] that `context` points to.
unsafe extern "C" fn ask(context: *mut c_void, question: Slice, result: *mut Buffer) -> Status {
    // SAFETY: the plugin asks only while connecting, when `context` is valid, and
    // the other pointers are valid for the call.
    unsafe {
        ffi::guard(result, || {
            let user = *context.cast::<&dyn User>();
            let question: Question = ffi::parse(question)?;
            let answer = match question.copies {
                Some(bytes) => user.may_copy(bytes).map(|()| Answer::default()),
                None => user.ask(&question),
            };
            result.write(ffi::respond(&answer?)?);
            Ok(())
        })
    }
}

/// Shows a page to the [`User`] that `context` points to.
unsafe extern "C" fn browse(
    context: *mut c_void,
    page: Slice,
    waiting: *mut c_void,
    is_done: IsDone,
    error: *mut Buffer,
) -> Status {
    // SAFETY: as in `ask`, and the plugin waits here for the answer.
    unsafe {
        ffi::guard(error, || {
            let user = *context.cast::<&dyn User>();
            user.browse(&ffi::parse(page)?, &mut || is_done(waiting) != 0)
        })
    }
}

/// Passes secrets on to the [`Keeper`] that `keeper` points to.
unsafe extern "C" fn keep(keeper: *mut c_void, values: Slice, error: *mut Buffer) -> Status {
    // SAFETY: the plugin does this only as long as its session exists, which has the
    // keeper, and the other pointers are valid for the call.
    unsafe {
        ffi::guard(error, || {
            let keeper = &*keeper.cast::<Arc<dyn Keeper>>();
            keeper.keep(&ffi::parse(values)?)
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

    /// Asks the plugin to remove a temporary file that it can do without. Returns whether
    /// there was one.
    pub fn make_room(&self) -> bool {
        // SAFETY: the function has no requirements.
        self.table
            .make_room
            .is_some_and(|make| unsafe { make() } != 0)
    }

    /// Opens a session. The plugin may have questions for the user meanwhile.
    pub fn connect(&self, request: &ConnectRequest, user: &dyn User) -> Result<Arc<dyn Vfs>> {
        let json = to_json(request)?;
        let (mut session, mut error) = (std::ptr::null_mut(), Buffer::EMPTY);
        let keeper = user.keeper().map(Box::new);
        // SAFETY: all pointers are valid for the call.
        let status = unsafe {
            match self.table.connect_asking {
                Some(connect) => {
                    let user = user_table(&user, keeper.as_deref());
                    connect(Slice::new(&json), &user, &mut session, &mut error)
                }
                None => (self.table.connect)(Slice::new(&json), &mut session, &mut error),
            }
        };
        self.finish(status, session, error, keeper)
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
        let keeper = user.keeper().map(Box::new);
        let user = user_table(&user, keeper.as_deref());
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
        self.finish(status, session, error, keeper)
    }

    fn finish(
        &self,
        status: Status,
        session: *mut c_void,
        error: Buffer,
        keeper: Option<Box<Arc<dyn Keeper>>>,
    ) -> Result<Arc<dyn Vfs>> {
        check(self.table.free, status, error)?;
        // SAFETY: the plugin has just opened it.
        let session = unsafe { Session::new(self.table, session) }.with_keeper(keeper);
        Ok(Arc::new(SessionFs::new(session)?.without_local()))
    }
}

/// Valid as long as `user`, and the part about secrets as long as `keeper`.
fn user_table(user: &&dyn User, keeper: Option<&Arc<dyn Keeper>>) -> UserTable {
    UserTable {
        size: size_of::<UserTable>() as u32,
        context: std::ptr::from_ref(user).cast_mut().cast(),
        ask,
        free: ffi::free,
        browse: Some(browse),
        keeper: keeper.map_or(std::ptr::null_mut(), |keeper| {
            std::ptr::from_ref(keeper).cast_mut().cast()
        }),
        keep: keeper.map(|_| keep as _),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Nobody, Page, Plugin, Text, sdk};
    use std::{
        collections::BTreeMap,
        sync::{Mutex, Weak},
        time::Duration,
    };

    /// Logs in with the browser, and gets a new secret whenever it writes to the disk.
    struct Browsing;

    struct BrowsingFs(Arc<dyn Keeper>, bool);

    /// What the plugin still has after a session that wants that.
    static LATE: Mutex<Option<Arc<dyn Keeper>>> = Mutex::new(None);

    impl Plugin for Browsing {
        fn manifest() -> Manifest {
            Manifest::default()
        }

        fn connect(request: &ConnectRequest, user: &dyn User) -> Result<Box<dyn Vfs>> {
            let mut left = request.get("turns").parse::<u32>().unwrap();
            let page = Page {
                title: Text::new("Log in"),
                address: "https://login.example/".into(),
                ..Page::default()
            };
            user.browse(&page, &mut || {
                assert_ne!(left, 1, "asked once too often");
                left -= 1;
                left == 1
            })?;
            let keeper = user.keeper().ok_or(ErrorKind::Unsupported)?;
            keeper.keep(&[("token".to_owned(), "first".to_owned())].into())?;
            if request.is_on("fails") {
                return Err(ErrorKind::AuthFailed.into());
            }
            Ok(Box::new(BrowsingFs(keeper, request.is_on("late"))))
        }
    }

    impl Vfs for BrowsingFs {
        fn label(&self) -> String {
            String::new()
        }
        fn caps(&self) -> Caps {
            Caps::default()
        }
        fn list(&self, _: &VPath) -> Result<Vec<Entry>> {
            Ok(Vec::new())
        }
        fn stat(&self, _: &VPath) -> Result<Entry> {
            Err(ErrorKind::NotFound.into())
        }
        fn open_read(&self, _: &VPath, _: u64) -> Result<ReadStream> {
            Err(ErrorKind::NotFound.into())
        }
        fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
            Err(ErrorKind::Unsupported.into())
        }
        fn create_dir(&self, _: &VPath) -> Result<()> {
            Err(ErrorKind::Unsupported.into())
        }
        fn remove_file(&self, _: &VPath) -> Result<()> {
            Err(ErrorKind::Unsupported.into())
        }
        fn remove_dir(&self, _: &VPath) -> Result<()> {
            Err(ErrorKind::Unsupported.into())
        }
        fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
            Err(ErrorKind::Unsupported.into())
        }
        fn sync(&self, _: &VPath) -> Result<()> {
            let secrets = [("token".to_owned(), "second".to_owned())];
            self.0.keep(&secrets.into())
        }
    }

    impl Drop for BrowsingFs {
        fn drop(&mut self) {
            // The last moment at which that is allowed.
            let secrets = [("token".to_owned(), "last".to_owned())];
            let _ = self.0.keep(&secrets.into());
            if self.1 {
                *LATE.lock().unwrap() = Some(self.0.clone());
            }
        }
    }

    #[derive(Default)]
    struct Kept(Mutex<Vec<String>>);

    impl Keeper for Kept {
        fn keep(&self, secrets: &BTreeMap<String, String>) -> Result<()> {
            let mut kept = self.0.lock().unwrap();
            kept.push(secrets["token"].clone());
            Ok(())
        }
    }

    /// Waits for as many turns.
    struct Patient(u32, Mutex<Option<Arc<Kept>>>);

    impl User for Patient {
        fn ask(&self, _: &Question) -> Result<Answer> {
            unreachable!("there is no question")
        }

        fn browse(&self, page: &Page, is_done: &mut dyn FnMut() -> bool) -> Result<()> {
            assert_eq!(page.address, "https://login.example/");
            for _ in 0..self.0 {
                if is_done() {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(ErrorKind::Cancelled.into())
        }

        fn keeper(&self) -> Option<Arc<dyn Keeper>> {
            let kept = self.1.lock().unwrap().take()?;
            Some(kept)
        }
    }

    fn connect(values: &[(&str, &str)], user: &dyn User) -> Result<Arc<dyn Vfs>> {
        // SAFETY: both tables last forever.
        let table = unsafe { PluginTable::read(sdk::entry::<Browsing>(&HOST)) };
        let plugin = LoadedPlugin {
            manifest: Browsing::manifest(),
            path: PathBuf::new(),
            table: table.ok().unwrap(),
        };
        let values = values.iter();
        let values = values.map(|(key, value)| (key.to_string(), value.to_string()));
        let request = ConnectRequest {
            values: values.collect(),
        };
        plugin.connect(&request, user)
    }

    /// Somebody who keeps secrets, and what they keep.
    fn patient(turns: u32) -> (Patient, Arc<Kept>, Weak<Kept>) {
        let kept = Arc::new(Kept::default());
        let weak = Arc::downgrade(&kept);
        (Patient(turns, Mutex::new(Some(kept.clone()))), kept, weak)
    }

    #[test]
    fn plugins_wait_for_the_browser() {
        let (user, kept, _) = patient(5);
        connect(&[("turns", "5")], &user).unwrap();
        assert_eq!(*kept.0.lock().unwrap(), ["first", "last"]);

        let (user, kept, _) = patient(5);
        let refusal = connect(&[("turns", "50")], &user).err().unwrap();
        assert_eq!(refusal.kind, ErrorKind::Cancelled);
        assert!(kept.0.lock().unwrap().is_empty());

        // Something that goes wrong in the plugin does not end the program.
        let refusal = connect(&[("turns", "1")], &patient(5).0).err().unwrap();
        assert!(
            refusal.message.contains("asked once too often"),
            "{refusal}"
        );
        let refusal = connect(&[("turns", "2")], &Nobody).err().unwrap();
        assert_eq!(refusal.kind, ErrorKind::Unsupported);
    }

    #[test]
    fn secrets_are_kept_as_long_as_the_session_exists() {
        let (user, kept, weak) = patient(9);
        let fs = connect(&[("turns", "2"), ("late", "true")], &user).unwrap();
        drop(user);
        fs.sync(&VPath::root()).unwrap();
        assert_eq!(*kept.0.lock().unwrap(), ["first", "second"]);
        drop(fs);
        assert_eq!(*kept.0.lock().unwrap(), ["first", "second", "last"]);
        drop(kept);
        assert!(weak.upgrade().is_none(), "nobody has it anymore");
        // Whatever the plugin still does with it leads nowhere.
        let late = LATE.lock().unwrap().take().unwrap();
        let refusal = late.keep(&BTreeMap::new()).unwrap_err();
        assert_eq!(refusal.kind, ErrorKind::Unsupported);

        // They stay even if the connection fails, since the server may not take the old
        // ones anymore.
        let (user, kept, weak) = patient(9);
        let refusal = connect(&[("turns", "2"), ("fails", "true")], &user);
        assert_eq!(refusal.err().unwrap().kind, ErrorKind::AuthFailed);
        assert_eq!(*kept.0.lock().unwrap(), ["first"]);
        drop(kept);
        assert!(weak.upgrade().is_none());
    }
}
