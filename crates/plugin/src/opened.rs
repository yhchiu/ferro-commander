//! Files whose contents are used as a file system.

use crate::{Answer, FileMode, FileRequest, Nobody, Question, User, host::LoadedPlugin};
use ferro_vfs::*;
use std::{
    collections::BTreeMap,
    io::{self, Write},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// How long to rely on the file being what it was.
const TRUSTED: Duration = Duration::from_secs(1);
/// How long a single change waits for others.
const PATIENCE: Duration = Duration::from_secs(30);
/// How often to look whether waiting still makes sense.
const LOOKING: Duration = Duration::from_millis(100);
/// How often to try to read something while others replace the file.
const TRIES: usize = 20;
/// How long to wait before each of them.
const REPLACING: Duration = Duration::from_millis(10);

/// Tells versions of the file apart: its size and time.
type Version = (u64, Option<i64>);

/// The contents of a file, such as an archive, as an ordinary file system.
///
/// It notices when the file changes, and every single change to the contents takes
/// effect at once. [`Vfs::begin`] is for more of them.
pub struct OpenedFile(Arc<Inner>);

struct Inner {
    plugin: Arc<LoadedPlugin>,
    around: Arc<dyn Vfs>,
    path: VPath,
    label: String,
    /// Only locked for a moment, as the user interface asks for some of it.
    state: Mutex<State>,
    /// Held while somebody finds out whether the file has changed.
    looking: Mutex<()>,
    /// Whether a view for changes exists.
    is_changing: Mutex<bool>,
    changed: Condvar,
}

struct State {
    /// How to open the file again.
    request: FileRequest,
    /// What is read from. `None` means to open the file again.
    session: Option<Arc<dyn Vfs>>,
    home: VPath,
    caps: Caps,
    /// The file that the session is for. `None` if there is no file yet.
    version: Option<Version>,
    /// When that was found out. `None` means to look again.
    checked: Option<Instant>,
    /// Whether another file takes its place just now.
    is_replaced: bool,
    /// How often this program has replaced it.
    replacements: u64,
}

impl State {
    fn set_session(&mut self, session: Arc<dyn Vfs>) {
        self.home = session.home();
        self.caps = session.caps();
        self.session = Some(session);
    }
}

impl OpenedFile {
    /// Opens a file in the file system `around`, or begins a new one, which comes into
    /// being with the first change.
    pub fn open(
        plugin: Arc<LoadedPlugin>,
        request: FileRequest,
        around: Arc<dyn Vfs>,
        user: &dyn User,
    ) -> Result<Self> {
        let mut request = request;
        let version = match request.mode {
            FileMode::Open => Some(version(&*around, &request.path)?),
            FileMode::Create | FileMode::Replace => None,
        };
        let user = Listener {
            user,
            values: Mutex::default(),
        };
        let session = plugin.open_session(&request, around.clone(), &user)?;
        let values = user.values.into_inner();
        // Nobody can be asked when it is opened again.
        request
            .values
            .extend(values.unwrap_or_else(PoisonError::into_inner));
        Ok(Self(Arc::new(Inner {
            label: match around.native_path(&request.path) {
                Some(native) => native.display().to_string(),
                None => format!("{}{}", around.label(), request.path),
            },
            path: request.path.clone(),
            plugin,
            around,
            state: Mutex::new(State {
                request,
                home: session.home(),
                caps: session.caps(),
                session: Some(session),
                version,
                checked: Some(Instant::now()),
                is_replaced: false,
                replacements: 0,
            }),
            looking: Mutex::new(()),
            is_changing: Mutex::new(false),
            changed: Condvar::new(),
        })))
    }

    /// The filled-in fields, and answers to the questions of the plugin.
    pub fn values(&self) -> BTreeMap<String, String> {
        self.0.state().request.values.clone()
    }

    /// How many bytes the file has, as far as this is known.
    pub fn size(&self) -> Option<u64> {
        self.0.state().version.map(|(size, _)| size)
    }

    /// Whether somebody is about to change what is in the file. Nobody else can do that
    /// meanwhile, as long as this exists.
    pub fn is_changing(&self) -> bool {
        let is_changing = &self.0.is_changing;
        *is_changing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change<T>(&self, work: impl FnOnce(&dyn Vfs) -> Result<T>) -> Result<T> {
        let changes = self.0.begin(None)?;
        let result = work(&changes)?;
        changes.sync(&VPath::root())?;
        Ok(result)
    }
}

fn version(fs: &dyn Vfs, path: &VPath) -> Result<Version> {
    let entry = fs.stat(path)?;
    if entry.kind.is_dir_like() {
        return Err(ErrorKind::IsADirectory.into());
    }
    Ok((entry.size, entry.modified))
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Opens the file as it is now.
    fn reopen(&self, request: &FileRequest, around: Arc<dyn Vfs>) -> Result<Arc<dyn Vfs>> {
        let session = self.plugin.open_session(request, around, &Nobody);
        session.map_err(|error| match error.kind {
            // There was a question, so what was answered before is not enough.
            ErrorKind::Cancelled => ErrorKind::AuthFailed.into(),
            _ => error,
        })
    }

    /// What to read from.
    fn session(&self) -> Result<Arc<dyn Vfs>> {
        let trusted = || {
            let state = self.state();
            let is_fresh = |checked: Instant| checked.elapsed() <= TRUSTED;
            let is_trusted = state.version.is_none() || state.checked.is_some_and(is_fresh);
            state.session.clone().filter(|_| is_trusted)
        };
        if let Some(session) = trusted() {
            return Ok(session);
        }
        let _looking = self.looking.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(session) = trusted() {
            return Ok(session);
        }
        loop {
            self.wait_for_the_new_one();
            let (known, request, replacements) = {
                let state = self.state();
                let known = state.session.clone().zip(state.version);
                (known, state.request.clone(), state.replacements)
            };
            let now = version(&*self.around, &self.path)?;
            let session = match known {
                Some((session, version)) if version == now => session,
                _ => self.reopen(&request, self.around.clone())?,
            };
            let mut state = self.state();
            if state.replacements != replacements {
                // This may be what was in the old file.
                continue;
            }
            state.set_session(session.clone());
            state.version = Some(now);
            state.checked = Some(Instant::now());
            return Ok(session);
        }
    }

    /// Some systems do not replace a file that is open, so nobody opens it meanwhile,
    /// unless it takes too long.
    fn wait_for_the_new_one(&self) {
        for _ in 0..TRIES {
            if !self.state().is_replaced {
                break;
            }
            std::thread::sleep(REPLACING);
        }
    }

    /// Opens something for reading. A session only knows the places in the file that it is
    /// for, and others may replace that one before it was opened.
    fn read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        for _ in 1..TRIES {
            let session = self.session()?;
            let result = session.open_read(path, offset);
            if result.is_err() {
                // Perhaps this is the reason.
                self.state().checked = None;
                self.session()?;
            }
            let (is_replaced, is_same) = {
                let state = self.state();
                let now = state.session.as_ref();
                let is_same = now.is_some_and(|now| Arc::ptr_eq(now, &session));
                (state.is_replaced, is_same)
            };
            if is_replaced {
                self.wait_for_the_new_one();
            } else if is_same {
                return result;
            }
        }
        self.session()?.open_read(path, offset)
    }

    /// Leaves out what is impossible because of the file system with the file.
    fn caps(&self, mut caps: Caps) -> Caps {
        if !self.around.caps().has(Caps::WRITE | Caps::RENAME) {
            let changes = [
                Caps::WRITE,
                Caps::RENAME,
                Caps::SET_MODIFIED,
                Caps::SET_MODE,
                Caps::SYMLINK,
            ];
            changes.iter().for_each(|cap| caps.0 &= !cap.0);
        }
        caps
    }

    fn origin(&self) -> (Arc<dyn Vfs>, VPath) {
        (self.around.clone(), self.path.clone())
    }

    /// Opens another session, which nobody else has. Waits until that is possible: as
    /// long as `stop` is not set, or else for some seconds.
    fn begin(self: &Arc<Self>, stop: Option<&Arc<AtomicBool>>) -> Result<Changes> {
        let deadline = Instant::now() + PATIENCE;
        let mut is_changing = self
            .is_changing
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while *is_changing {
            match stop {
                Some(stop) if stop.load(Ordering::Relaxed) => {
                    return Err(ErrorKind::Cancelled.into());
                }
                None if Instant::now() >= deadline => return Err(ErrorKind::InUse.into()),
                _ => {}
            }
            (is_changing, _) = self
                .changed
                .wait_timeout(is_changing, LOOKING)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *is_changing = true;
        drop(is_changing);
        let turn = Turn(self.clone());
        let request = self.state().request.clone();
        let brake = Brake::default();
        if let Some(stop) = stop {
            brake.set(stop.clone());
        }
        let file = Arc::downgrade(self);
        let let_go = move || {
            if let Some(file) = file.upgrade() {
                let mut state = file.state();
                if state.version.is_some() {
                    state.is_replaced = true;
                    let session = state.session.take();
                    drop(state);
                    drop(session);
                }
            }
        };
        let around = Braked {
            fs: self.around.clone(),
            brake: brake.clone(),
            before_replacing: Some(Box::new(let_go)),
        };
        Ok(Changes {
            session: self.reopen(&request, Arc::new(around))?,
            turn,
            brake,
        })
    }
}

/// Lets others change the file when it is dropped.
struct Turn(Arc<Inner>);

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.state().is_replaced = false;
        let is_changing = &self.0.is_changing;
        *is_changing.lock().unwrap_or_else(PoisonError::into_inner) = false;
        self.0.changed.notify_one();
    }
}

/// Changes that take effect together.
struct Changes {
    session: Arc<dyn Vfs>,
    turn: Turn,
    brake: Brake,
}

/// Remembers what the user answers.
struct Listener<'a> {
    user: &'a dyn User,
    values: Mutex<BTreeMap<String, String>>,
}

impl User for Listener<'_> {
    fn ask(&self, question: &Question) -> Result<Answer> {
        let answer = self.user.ask(question)?;
        let mut values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        values.extend(answer.values.clone());
        values.extend(question.remember.clone());
        Ok(answer)
    }

    fn may_copy(&self, bytes: u64) -> Result<()> {
        self.user.may_copy(bytes)
    }
}

impl Vfs for OpenedFile {
    fn label(&self) -> String {
        self.0.label.clone()
    }

    fn home(&self) -> VPath {
        self.0.state().home.clone()
    }

    fn caps(&self) -> Caps {
        let caps = self.0.state().caps;
        self.0.caps(caps)
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.0.session()?.list(dir)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.0.session()?.stat(path)
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        self.0.read(path, offset)
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        let changes = self.0.begin(None)?;
        let stream = changes.open_write(path, options)?;
        Ok(Box::new(SingleWrite { stream, changes }))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.change(|fs| fs.create_dir(path))
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.change(|fs| fs.remove_file(path))
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.change(|fs| fs.remove_dir(path))
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        self.change(|fs| fs.rename(from, to, overwrite))
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        self.change(|fs| fs.set_meta(path, change))
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        self.change(|fs| fs.create_symlink(path, target))
    }

    fn space(&self, path: &VPath) -> Result<Space> {
        self.0.session()?.space(path)
    }

    fn origin(&self) -> Option<(Arc<dyn Vfs>, VPath)> {
        Some(self.0.origin())
    }

    /// Looks whether the file has changed.
    fn prepare(&self, _: Need, _: &Arc<AtomicBool>) -> Result<()> {
        self.0.state().checked = None;
        self.0.session().map(drop)
    }

    fn begin(&self, stop: &Arc<AtomicBool>) -> Result<Option<Arc<dyn Vfs>>> {
        Ok(Some(Arc::new(self.0.begin(Some(stop))?)))
    }
}

impl Vfs for Changes {
    fn label(&self) -> String {
        self.turn.0.label.clone()
    }

    fn home(&self) -> VPath {
        self.session.home()
    }

    fn caps(&self) -> Caps {
        self.turn.0.caps(self.session.caps())
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.session.list(dir)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.session.stat(path)
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        self.session.open_read(path, offset)
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        self.session.open_write(path, options)
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.session.create_dir(path)
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.session.remove_file(path)
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.session.remove_dir(path)
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        self.session.rename(from, to, overwrite)
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        self.session.set_meta(path, change)
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        self.session.create_symlink(path, target)
    }

    fn space(&self, path: &VPath) -> Result<Space> {
        self.session.space(path)
    }

    /// Writes the file. Readers see the new contents from now on.
    fn sync(&self, path: &VPath) -> Result<()> {
        if let Err(error) = self.session.sync(path) {
            self.turn.0.state().is_replaced = false;
            return Err(error);
        }
        // The session stays for reading, whatever becomes of the job.
        self.brake.release();
        let file = &self.turn.0;
        let version = version(&*file.around, &file.path)?;
        let mut state = file.state();
        state.is_replaced = false;
        state.replacements += 1;
        state.set_session(self.session.clone());
        if state.request.mode == FileMode::Open {
            state.version = Some(version);
            state.checked = Some(Instant::now());
        } else {
            // A new file is opened for reading only if somebody wants to read it.
            state.request.mode = FileMode::Open;
            state.version = Some((u64::MAX, None));
            state.checked = None;
        }
        Ok(())
    }

    fn origin(&self) -> Option<(Arc<dyn Vfs>, VPath)> {
        Some(self.turn.0.origin())
    }
}

/// A file inside that is the only change.
struct SingleWrite {
    // Fields are dropped in this order.
    stream: Box<dyn WriteStream>,
    changes: Changes,
}

impl Write for SingleWrite {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.stream.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

impl WriteStream for SingleWrite {
    fn finish(self: Box<Self>) -> Result<()> {
        self.stream.finish()?;
        self.changes.sync(&VPath::root())
    }
}
