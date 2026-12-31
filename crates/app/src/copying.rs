//! Archives that have to be copied to this computer before they can be opened.
//!
//! Reading from the middle of a file that is packed in another archive means to unpack
//! everything before, and programs such as 7-Zip can only read files on this computer. Such
//! a copy can be large, so the user has to agree, and sees how far it is.

use crate::{
    format,
    i18n::{everywhere, fill},
    questions::Asker,
    settings::Settings,
};
use ferro_core::Location;
use ferro_plugin::{Field, FieldKind, Question, User, host::LoadedPlugin};
use ferro_temporary::{Answer, Room, Store, TemporaryFile};
use ferro_vfs::*;
use std::{
    cell::Cell,
    collections::HashMap,
    io::{self, Read, Write},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::AtomicUsize,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::Instant,
};

/// So much of a file is read without copying the rest. It is enough to find out what the
/// file is.
const START: u64 = 1 << 20;
/// The key of the answer that ends all questions.
const NEVER: &str = "never";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

thread_local! {
    static IS_QUIET: Cell<bool> = const { Cell::new(false) };
    static HAS_AGREED: Cell<bool> = const { Cell::new(false) };
}

/// While this exists, nothing large is copied because of what this thread reads.
pub struct Quiet(bool);

/// For whatever the user did not ask for, such as pictures of files and hints.
#[must_use]
pub fn quietly() -> Quiet {
    Quiet(IS_QUIET.replace(true))
}

impl Drop for Quiet {
    fn drop(&mut self) {
        IS_QUIET.set(self.0);
    }
}

/// What the user wants to be asked about.
pub struct Rules {
    store: Arc<Store>,
    /// From this size on, nothing is copied unless the user knows about it.
    large: AtomicU64,
    asks: AtomicBool,
    /// Whether the user had enough of the questions for now.
    is_silenced: AtomicBool,
    /// The same for changes on servers.
    is_silenced_for_changes: AtomicBool,
    /// The size of each archive for which the user agreed. Whoever comes back to it is not
    /// asked again.
    allowed: Mutex<HashMap<String, u64>>,
}

impl Rules {
    /// The plugins have files that can go away if somebody else needs the room.
    pub fn set_plugins(&self, plugins: Vec<Arc<LoadedPlugin>>) {
        let help = move || plugins.iter().any(|plugin| plugin.make_room());
        self.store.set_help(help);
    }

    pub fn new(store: Arc<Store>) -> Self {
        Self {
            store,
            large: AtomicU64::new(u64::MAX),
            asks: AtomicBool::new(true),
            is_silenced: AtomicBool::default(),
            is_silenced_for_changes: AtomicBool::default(),
            allowed: Mutex::default(),
        }
    }

    pub fn choose(&self, settings: &Settings) {
        let large = settings.large_copy.saturating_mul(1 << 20);
        self.large.store(large, Relaxed);
        self.asks.store(settings.ask_before_copying, Relaxed);
    }

    /// Whether nobody wants to be asked.
    fn is_silent(&self) -> bool {
        !self.asks.load(Relaxed) || self.is_silenced.load(Relaxed)
    }
}

/// Whether the user agrees that an archive is copied, however large it is.
pub enum Agreement {
    ToAsk,
    /// Nobody can be asked, so only small ones are copied unless the settings say more. This
    /// is how much all of them have so far: many small ones are large together.
    Missing(Arc<AtomicU64>),
    Given,
}

/// Decides whether an archive may be copied, and counts how much of it is there.
pub struct Gate {
    label: String,
    name: String,
    rules: Arc<Rules>,
    asker: Asker,
    agreement: Agreement,
    brake: Brake,
    /// Whether the user does not know that the archive is being opened, so that nobody may
    /// ask.
    pub is_quiet: AtomicBool,
    /// Whether the plugin makes the copy itself, so that nobody else has to.
    is_with_plugin: AtomicBool,
    total: AtomicU64,
    done: AtomicU64,
    refusal: Mutex<Option<VfsError>>,
    /// Why nothing is kept of what was unpacked, so that it takes long to go back.
    shortage: Mutex<Option<Shortage>>,
    /// How many files in the archive are being read.
    readers: AtomicUsize,
    last_use: Mutex<Instant>,
}

impl Gate {
    pub fn new(
        label: &str,
        rules: Arc<Rules>,
        asker: Asker,
        agreement: Agreement,
        brake: Brake,
    ) -> Self {
        let name = label.rsplit(['/', '\\']).next().unwrap_or(label);
        Self {
            label: label.to_owned(),
            name: name.to_owned(),
            rules,
            asker,
            agreement,
            brake,
            is_quiet: AtomicBool::default(),
            is_with_plugin: AtomicBool::default(),
            total: AtomicU64::default(),
            done: AtomicU64::default(),
            refusal: Mutex::default(),
            shortage: Mutex::default(),
            readers: AtomicUsize::default(),
            last_use: Mutex::new(Instant::now()),
        }
    }

    /// Remembers that somebody needs the archive at this moment.
    pub fn touch(&self) {
        *lock(&self.last_use) = Instant::now();
    }

    /// When somebody needed the archive for the last time. `None` while files in it are open.
    pub fn last_use(&self) -> Option<Instant> {
        (self.readers.load(Relaxed) == 0).then(|| *lock(&self.last_use))
    }

    pub fn shortage(&self) -> Option<Shortage> {
        lock(&self.shortage).clone()
    }

    pub fn forget_shortage(&self) {
        *lock(&self.shortage) = None;
    }

    /// Finds out whether a plugin that reads something goes on without a temporary file,
    /// because there is no room for one.
    fn notice<T>(&self, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        // Whatever somebody else has asked for.
        Store::last_answer();
        let result = read();
        let answer = Store::last_answer();
        let goes_on = match &result {
            Ok(_) => true,
            Err(error) => error.kind() == io::ErrorKind::Interrupted,
        };
        match answer.filter(|_| goes_on) {
            Some(Answer::ThereIsNone(shortage)) => *lock(&self.shortage) = Some(shortage),
            Some(Answer::ThereIsRoom) => self.forget_shortage(),
            None => {}
        }
        result
    }

    /// Reads from the archive. See [`Self::shortage`].
    pub fn open(self: &Arc<Self>, open: impl FnOnce() -> Result<ReadStream>) -> Result<ReadStream> {
        let stream = self.notice(|| Ok(open()?))?;
        self.readers.fetch_add(1, Relaxed);
        Ok(Box::new(FromArchive(stream, self.clone())))
    }

    pub fn asker(&self) -> &Asker {
        &self.asker
    }

    /// Somebody begins to open the archive.
    pub fn begin(&self) {
        *lock(&self.refusal) = None;
        self.is_with_plugin.store(false, Relaxed);
    }

    /// The archive is open, or cannot be opened.
    pub fn end(&self) {
        self.total.store(0, Relaxed);
    }

    /// Why it was not copied. Whoever wanted to read the copy may say something else.
    pub fn refusal(&self) -> Option<VfsError> {
        lock(&self.refusal).clone()
    }

    /// How much has been copied, and how much there is, while that goes on.
    pub fn progress(&self) -> Option<(u64, u64)> {
        let total = self.total.load(Relaxed);
        (total > 0).then(|| (self.done.load(Relaxed).min(total), total))
    }

    fn count(&self, bytes: usize) {
        self.done.fetch_add(bytes as u64, Relaxed);
    }

    /// The plugin is about to copy the archive.
    pub fn may_plugin_copy(&self, bytes: u64) -> Result<()> {
        self.is_with_plugin.store(true, Relaxed);
        self.may_copy(bytes)
    }

    /// Asks the user, unless that is not necessary.
    fn may_copy(&self, bytes: u64) -> Result<()> {
        let result = self.decide(bytes);
        match &result {
            Ok(()) => {
                self.done.store(0, Relaxed);
                self.total.store(bytes, Relaxed);
            }
            Err(refusal) => *lock(&self.refusal) = Some(refusal.clone()),
        }
        result
    }

    fn decide(&self, bytes: u64) -> Result<()> {
        self.brake.check()?;
        let so_far = match &self.agreement {
            Agreement::Missing(so_far) if !self.rules.is_silent() => Some(so_far),
            _ => None,
        };
        let others = so_far.map_or(0, |so_far| so_far.load(Relaxed));
        let is_large = others.saturating_add(bytes) >= self.rules.large.load(Relaxed);
        let is_quiet = self.is_quiet.load(Relaxed) || IS_QUIET.get();
        if is_large && (is_quiet || so_far.is_some()) {
            return Err(VfsError::copy_first(bytes));
        }
        let folder = self.rules.store.folder()?;
        self.rules.store.check(&folder, bytes)?;
        if let Some(so_far) = so_far {
            so_far.fetch_add(bytes, Relaxed);
        }
        let allowed = lock(&self.rules.allowed).get(&self.label).copied();
        let is_known =
            matches!(self.agreement, Agreement::Given) || allowed.is_some_and(|size| bytes <= size);
        if !is_large || is_known || self.rules.is_silent() {
            return Ok(());
        }
        let answer = self.asker.ask(&self.question(bytes)?)?;
        // The question can have been open for a long time.
        self.brake.check()?;
        self.rules.store.check(&folder, bytes)?;
        if answer.get(NEVER) == "true" {
            self.rules.is_silenced.store(true, Relaxed);
        }
        lock(&self.rules.allowed).insert(self.label.clone(), bytes);
        Ok(())
    }

    /// Asks before something is changed in an archive in this file, unless it is on this
    /// computer or small: the whole file is read and written again for that. If it is in
    /// other archives, this is about the outermost one.
    pub fn may_change(&self, file: &Location) -> Result<()> {
        if HAS_AGREED.get() || !self.rules.asks.load(Relaxed) {
            return Ok(());
        }
        let file = file.outermost();
        let is_here = file.fs.native_path(&file.path).is_some();
        if is_here || self.rules.is_silenced_for_changes.load(Relaxed) {
            return Ok(());
        }
        let bytes = file.fs.stat(&file.path)?.size;
        if bytes < self.rules.large.load(Relaxed) {
            return Ok(());
        }
        let name = file.path.name().unwrap_or_default();
        let (size, moved) = (format::size(bytes), format::size(bytes.saturating_mul(2)));
        let answer = self.asker.ask(&Question {
            title: everywhere(|t| t.change_first_title.to_owned()),
            text: everywhere(|t| fill(t.change_first_text, &[&name, &size, &moved])),
            accept: everywhere(|t| t.change_archive.to_owned()),
            fields: vec![never()],
            ..Question::default()
        })?;
        if answer.get(NEVER) == "true" {
            let silenced = &self.rules.is_silenced_for_changes;
            silenced.store(true, Relaxed);
        }
        Ok(())
    }

    fn question(&self, bytes: u64) -> Result<Question> {
        let state = self.rules.store.state()?;
        let (size, free) = (format::size(bytes), format::size(state.free));
        let folder = state.folder.display();
        Ok(Question {
            title: everywhere(|t| t.copy_first_title.to_owned()),
            text: everywhere(|t| fill(t.copy_first_text, &[&self.name, &size, &folder, &free])),
            accept: everywhere(|t| t.copy_and_open.to_owned()),
            fields: vec![never()],
            ..Question::default()
        })
    }
}

fn never() -> Field {
    let label = everywhere(|t| t.never_ask_again.to_owned());
    Field::new(NEVER, label, FieldKind::Toggle).default_value("false")
}

/// Changes something around an archive because of a change in it. The user has agreed to
/// both at once.
fn agreed<T>(change: impl FnOnce() -> T) -> T {
    let before = HAS_AGREED.replace(true);
    let result = change();
    HAS_AGREED.set(before);
    result
}

/// The size and time of a file.
type Version = (u64, Option<i64>);

fn version(entry: &Entry) -> Version {
    (entry.size, entry.modified)
}

/// An archive that is in another one, and the copies of it. There are none if the other one
/// has it as it is.
struct Packed {
    file: Location,
    gate: Arc<Gate>,
    /// It may consist of several files.
    copies: Mutex<Copies>,
}

/// Copies of files, and what the files were like.
type Copies = HashMap<VPath, (Arc<TemporaryFile>, Version)>;

impl Packed {
    /// The files that belong to the archive and have to be copied.
    fn parts(&self) -> Result<Vec<(VPath, Entry)>> {
        let (fs, path) = (&self.file.fs, &self.file.path);
        let mut parts = vec![(path.clone(), fs.stat(path)?)];
        let name = path.name().and_then(|name| name.strip_suffix(".001"));
        if let (Some(name), Some(folder)) = (name, path.parent()) {
            let others = fs.list(&folder)?.into_iter();
            let others = others.filter(|other| is_part(name, &other.name));
            parts.extend(others.map(|other| (folder.child(&other.name), other)));
        }
        parts.retain(|(_, entry)| !entry.stored);
        Ok(parts)
    }

    /// Whether this file belongs to the archive.
    fn has(&self, path: &VPath) -> bool {
        let is_part = || {
            let name = self.file.path.name()?.strip_suffix(".001")?;
            let is_there = path.parent() == self.file.path.parent();
            Some(is_there && is_part(name, path.name()?))
        };
        *path == self.file.path || is_part().unwrap_or(false)
    }

    /// The copy of one of the files if there is one. Everything that belongs to the archive
    /// is copied together, because nobody wants to be asked about each file.
    fn copied(&self, path: &VPath) -> Result<Arc<TemporaryFile>> {
        let mut copies = lock(&self.copies);
        let current = self.file.fs.stat(path)?;
        if let Some((copy, known)) = copies.get(path)
            && *known == version(&current)
        {
            return Ok(copy.clone());
        }
        copies.clear();
        let parts = self.parts()?;
        self.gate
            .may_copy(parts.iter().map(|(_, entry)| entry.size).sum())?;
        for (path, entry) in parts {
            let copy = Arc::new(self.copy(&path, entry.size)?);
            copies.insert(path, (copy, version(&entry)));
        }
        let copy = copies.get(path).map(|(copy, _)| copy.clone());
        copy.ok_or(ErrorKind::NotFound.into())
    }

    /// Copies to a file that the system removes as soon as nobody has it open.
    fn copy(&self, path: &VPath, size: u64) -> Result<TemporaryFile> {
        let mut file = TemporaryFile::new()?;
        file.expect(size)?;
        let mut reader = self.file.fs.open_read(path, 0)?;
        let mut buffer = vec![0; 256 << 10];
        loop {
            self.gate.brake.check()?;
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    file.write_all(&buffer[..count])?;
                    self.gate.count(count);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }
        file.settle();
        Ok(file)
    }
}

/// Whether this is `name.002` or a later part.
fn is_part(name: &str, other: &str) -> bool {
    let number = other
        .strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('.'));
    number.is_some_and(|number| {
        number.len() == 3 && number.parse::<u16>().is_ok_and(|number| number > 1)
    })
}

/// Reads the beginning of a file where it is, and everything else from a copy, which is
/// made as soon as somebody gets that far.
struct FromPacked {
    archive: Arc<Packed>,
    path: VPath,
    position: u64,
    direct: Option<ReadStream>,
    copy: Option<Arc<TemporaryFile>>,
}

impl Read for FromPacked {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let is_direct = self.archive.gate.is_with_plugin.load(Relaxed);
        if self.copy.is_none() && !is_direct && self.position >= START {
            self.copy = Some(self.archive.copied(&self.path)?);
            self.direct = None;
        }
        let count = if let Some(copy) = &self.copy {
            copy.read_at(data, self.position)?
        } else {
            let most = match is_direct {
                true => data.len(),
                false => data.len().min((START - self.position) as usize),
            };
            let stream = match &mut self.direct {
                Some(stream) => stream,
                None => {
                    let fs = &self.archive.file.fs;
                    self.direct.insert(fs.open_read(&self.path, self.position)?)
                }
            };
            let count = stream.read(&mut data[..most])?;
            if is_direct {
                self.archive.gate.count(count);
            }
            count
        };
        self.position += count as u64;
        Ok(count)
    }
}

/// What an archive has unpacked.
struct FromArchive(ReadStream, Arc<Gate>);

impl Read for FromArchive {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.1.touch();
        self.1.notice(|| self.0.read(data))
    }
}

impl Drop for FromArchive {
    fn drop(&mut self) {
        self.1.readers.fetch_sub(1, Relaxed);
    }
}

/// Counts what a plugin copies.
struct FromServer(ReadStream, Arc<Gate>);

impl Read for FromServer {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let count = self.0.read(data)?;
        self.1.count(count);
        Ok(count)
    }
}

/// The file system with an archive, as the plugin that opens it sees it.
pub struct Around {
    fs: Arc<dyn Vfs>,
    gate: Arc<Gate>,
    /// If the archive is in another one.
    packed: Option<Arc<Packed>>,
}

impl Around {
    pub fn new(file: Location, gate: Arc<Gate>) -> Self {
        let is_packed = file.fs.origin().is_some();
        Self {
            fs: file.fs.clone(),
            gate: gate.clone(),
            packed: is_packed.then(|| {
                Arc::new(Packed {
                    file,
                    gate,
                    copies: Mutex::default(),
                })
            }),
        }
    }

    /// Forgets the copies if the plugin has made its own.
    pub fn tidy(&self) {
        if let Some(packed) = &self.packed
            && self.gate.is_with_plugin.load(Relaxed)
        {
            lock(&packed.copies).clear();
        }
    }

    /// Takes the copies away unless somebody is making them.
    pub fn take_copies(&self) -> Copies {
        let copies = self.packed.as_ref().map(|packed| packed.copies.try_lock());
        match copies {
            Some(Ok(mut copies)) => std::mem::take(&mut copies),
            _ => Copies::new(),
        }
    }
}

impl Vfs for Around {
    fn label(&self) -> String {
        self.fs.label()
    }

    fn home(&self) -> VPath {
        self.fs.home()
    }

    fn caps(&self) -> Caps {
        self.fs.caps()
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.fs.list(dir)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.fs.stat(path)
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let is_with_plugin = self.gate.is_with_plugin.load(Relaxed);
        let mut packed = self.packed.as_ref().filter(|packed| packed.has(path));
        let mut size = 0;
        if packed.is_some() && !is_with_plugin {
            let entry = self.fs.stat(path)?;
            packed = packed.filter(|_| !entry.stored);
            size = entry.size;
        }
        let Some(archive) = packed.filter(|_| !is_with_plugin) else {
            let stream = self.fs.open_read(path, offset)?;
            return Ok(match is_with_plugin {
                true => Box::new(FromServer(stream, self.gate.clone())),
                false => stream,
            });
        };
        // It takes no time to copy a small one, and reading it often would.
        let is_copied = offset >= START || size <= START;
        let copy = is_copied.then(|| archive.copied(path)).transpose()?;
        Ok(Box::new(FromPacked {
            archive: archive.clone(),
            path: path.clone(),
            position: offset,
            direct: None,
            copy,
        }))
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        agreed(|| self.fs.open_write(path, options))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        agreed(|| self.fs.create_dir(path))
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        agreed(|| self.fs.remove_file(path))
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        agreed(|| self.fs.remove_dir(path))
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        agreed(|| self.fs.rename(from, to, overwrite))
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        agreed(|| self.fs.set_meta(path, change))
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        agreed(|| self.fs.create_symlink(path, target))
    }

    fn space(&self, path: &VPath) -> Result<Space> {
        self.fs.space(path)
    }

    fn sync(&self, path: &VPath) -> Result<()> {
        self.fs.sync(path)
    }

    fn native_path(&self, path: &VPath) -> Option<PathBuf> {
        self.fs.native_path(path)
    }
}
