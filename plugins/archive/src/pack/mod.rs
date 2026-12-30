//! New archives. What is added is compressed by a thread of its own, while the next files
//! are being read.

mod sevenz;
mod strength;
mod tar;
pub mod target;
pub mod zip;

use crate::tree::{Content, Item as TreeItem, Tree};
use ferro_plugin::{FileMode, FileRequest, keys, vfs::*};
use std::{
    io::{self, Cursor, Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    thread::JoinHandle,
    time::{SystemTime, UNIX_EPOCH},
};
use target::Target;

/// Files up to this size are read completely before the archive gets anything of them. So
/// they can break off, and their size is known.
const SMALL: usize = 4 << 20;
/// How many files and folders may wait to be packed, and how many pieces of a larger file.
const WAITING: usize = 8;

/// How hard to try to make the archive small.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Store,
    Fast,
    Normal,
    Best,
}

impl Level {
    pub fn of(request: &FileRequest) -> Self {
        match request.get("level") {
            "store" => Self::Store,
            "fast" => Self::Fast,
            "best" => Self::Best,
            _ => Self::Normal,
        }
    }
}

/// How the user wants the archive to be.
pub struct Options {
    level: Level,
    password: Option<String>,
    hides_names: bool,
    /// Set if nobody waits for the archive anymore.
    is_given_up: Arc<AtomicBool>,
}

/// An item of the archive, apart from what is in it.
#[derive(Debug, Clone)]
pub struct Item {
    /// Without a slash at the beginning or the end.
    pub path: String,
    /// Milliseconds since the Unix epoch.
    pub modified: i64,
    pub mode: Option<u32>,
}

impl Item {
    pub fn new(path: String, change: &MetaChange) -> Self {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = since.map_or(0, |since| since.as_millis() as i64);
        Self {
            path,
            modified: change.modified.unwrap_or(now),
            mode: change.mode,
        }
    }

    /// Describes it for the [`Tree`].
    pub fn describe(&self, content: Content, size: u64) -> TreeItem {
        TreeItem {
            content,
            size,
            modified: Some(self.modified),
            mode: self.mode,
            ..TreeItem::default()
        }
    }

    fn mode_or(&self, default: u32) -> u32 {
        self.mode.unwrap_or(default) & 0o777
    }
}

/// What is in a file.
pub enum Data {
    Whole(Cursor<Vec<u8>>),
    /// More than [`SMALL`] bytes.
    Large(Pieces),
}

impl Data {
    /// How long the file is, or should be.
    fn size(&self) -> Option<u64> {
        match self {
            Self::Whole(data) => Some(data.get_ref().len() as u64),
            Self::Large(pieces) => pieces.size,
        }
    }

    /// Whether the rest of the file will never come.
    fn is_broken(&self) -> bool {
        matches!(self, Self::Large(pieces) if pieces.is_broken)
    }
}

impl Read for Data {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Whole(data) => data.read(buffer),
            Self::Large(pieces) => pieces.read(buffer),
        }
    }
}

pub struct Pieces {
    /// An empty one is the end.
    receiver: Receiver<Vec<u8>>,
    piece: Cursor<Vec<u8>>,
    size: Option<u64>,
    is_over: bool,
    is_broken: bool,
}

impl Read for Pieces {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            let count = self.piece.read(buffer)?;
            if count > 0 || self.is_over || buffer.is_empty() {
                return Ok(count);
            }
            let Ok(piece) = self.receiver.recv() else {
                self.is_broken = true;
                return Err(VfsError::other("a file broke off").into());
            };
            self.is_over = piece.is_empty();
            self.piece = Cursor::new(piece);
        }
    }
}

/// Writes one type of archive.
pub trait Packer: Send {
    fn folder(&mut self, item: &Item) -> Result<()>;

    fn link(&mut self, item: &Item, target: &str) -> Result<()>;

    /// Adds a file. If it breaks off, nothing of it may stay in the archive. Where that is
    /// impossible, this is an error.
    fn file(&mut self, item: &Item, data: Data) -> Result<()>;

    fn finish(self: Box<Self>) -> Result<()>;
}

pub enum Order {
    Folder(Item),
    Link(Item, String),
    File(Item, Data),
    Finish,
}

fn carry_out(mut packer: Box<dyn Packer>, orders: &Receiver<Order>) -> Result<()> {
    for order in orders {
        match order {
            Order::Folder(item) => packer.folder(&item)?,
            Order::Link(item, target) => packer.link(&item, &target)?,
            Order::File(item, data) => packer.file(&item, data)?,
            Order::Finish => return packer.finish(),
        }
    }
    Err(ErrorKind::Cancelled.into())
}

/// The thread that writes the archive.
struct Worker {
    orders: SyncSender<Order>,
    thread: JoinHandle<Result<()>>,
}

impl Worker {
    fn new(packer: Box<dyn Packer>) -> Result<Self> {
        let (orders, receiver) = sync_channel(WAITING);
        let work = move || {
            let result = catch_unwind(AssertUnwindSafe(|| carry_out(packer, &receiver)));
            result.unwrap_or_else(|_| Err(VfsError::other("packing failed")))
        };
        let thread = std::thread::Builder::new()
            .name("pack".into())
            .spawn(work)?;
        Ok(Self { orders, thread })
    }

    /// Waits until everything is done.
    fn wait(self) -> Result<()> {
        drop(self.orders);
        let result = self.thread.join();
        result.unwrap_or_else(|_| Err(VfsError::other("packing failed")))
    }
}

/// What goes into an archive on its way to the thread that packs it.
pub struct Line {
    worker: Option<Worker>,
    /// Why nothing can be added anymore.
    end: Option<VfsError>,
    /// Whether a file is being written.
    is_writing: bool,
    is_given_up: Arc<AtomicBool>,
}

impl Line {
    /// `is_given_up` is set when this is dropped.
    pub fn new(is_given_up: Arc<AtomicBool>) -> Self {
        Self {
            worker: None,
            end: None,
            is_writing: false,
            is_given_up,
        }
    }

    /// Fails if nothing can be added now.
    pub fn check(&self) -> Result<()> {
        match &self.end {
            Some(end) => Err(end.clone()),
            None if self.is_writing => Err(ErrorKind::InUse.into()),
            None => Ok(()),
        }
    }

    /// `packer` is what gets the first order and all others.
    pub fn send(
        &mut self,
        order: Order,
        packer: impl FnOnce() -> Result<Box<dyn Packer>>,
    ) -> Result<()> {
        if let Some(end) = &self.end {
            return Err(end.clone());
        }
        let worker = match self.worker.take() {
            Some(worker) => worker,
            None => Worker::new(packer()?)?,
        };
        let worker = self.worker.insert(worker);
        if worker.orders.send(order).is_err() {
            return Err(self.failure());
        }
        Ok(())
    }

    /// Why the thread is no longer there.
    pub fn failure(&mut self) -> VfsError {
        if let Some(worker) = self.worker.take()
            && let Err(error) = worker.wait()
        {
            self.end = Some(error);
        }
        let end = self.end.clone();
        end.unwrap_or_else(|| VfsError::other("packing failed"))
    }

    /// Waits until everything is packed, if there is anything.
    pub fn finish(&mut self) -> Result<()> {
        self.check()?;
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        // If this does not arrive, the thread has a better reason.
        let _ = worker.orders.send(Order::Finish);
        worker.wait().inspect_err(|error| self.close(error.clone()))
    }

    /// The file that was being written is complete, or never will be.
    pub fn let_go(&mut self) {
        self.is_writing = false;
    }

    /// Nothing can be added from now on.
    pub fn close(&mut self, reason: VfsError) {
        self.end = Some(reason);
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.is_given_up.store(true, Ordering::Relaxed);
        // What was written must be gone when the job is over.
        if let Some(worker) = self.worker.take() {
            let _ = worker.wait();
        }
    }
}

struct State {
    /// What is in the archive so far.
    tree: Tree,
    /// Can still get other attributes.
    last: Option<Order>,
    line: Line,
}

/// An archive that is being made. Everything can be added once, and nothing can be read.
#[derive(Clone)]
pub struct NewArchive(Arc<Inner>);

struct Inner {
    file_type: String,
    target: Target,
    options: Options,
    state: Mutex<State>,
}

fn item(path: &VPath, change: &MetaChange) -> Item {
    Item::new(path.as_str().trim_start_matches('/').to_owned(), change)
}

impl NewArchive {
    /// Nothing is written before something is added.
    pub fn new(request: &FileRequest, around: Arc<dyn Vfs>) -> Self {
        let get = |key| request.values.get(key).filter(|value| !value.is_empty());
        let options = Options {
            level: Level::of(request),
            password: get(keys::PASSWORD).cloned(),
            hides_names: get("hide_names").is_some_and(|value| value == "true"),
            is_given_up: Arc::default(),
        };
        Self(Arc::new(Inner {
            file_type: request.file_type.clone(),
            target: Target {
                around,
                path: request.path.clone(),
                replaces: request.mode == FileMode::Replace,
            },
            state: Mutex::new(State {
                tree: Tree::new(),
                last: None,
                line: Line::new(options.is_given_up.clone()),
            }),
            options,
        }))
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn packer(&self) -> Result<Box<dyn Packer>> {
        match self.file_type.as_str() {
            "zip" => zip::packer(&self.target, &self.options),
            "7z" => sevenz::packer(&self.target, &self.options),
            kind => tar::packer(kind, &self.target, &self.options),
        }
    }

    fn send(&self, state: &mut State, order: Order) -> Result<()> {
        state.line.send(order, || self.packer())
    }

    /// Adds the item that could still get other attributes until now.
    fn send_last(&self, state: &mut State) -> Result<()> {
        match state.last.take() {
            Some(order) => self.send(state, order),
            None => Ok(()),
        }
    }

    /// Fails if there is no folder for an item, or something else in its place.
    fn check(&self, state: &State, path: &VPath) -> Result<()> {
        state.line.check()?;
        let parent = path.parent().ok_or(ErrorKind::AlreadyExists)?;
        if state.tree.stat(&parent)?.kind != Kind::Dir {
            return Err(ErrorKind::NotADirectory.into());
        }
        match state.tree.stat(path) {
            Ok(_) => Err(ErrorKind::AlreadyExists.into()),
            Err(_) => Ok(()),
        }
    }

    fn remember(&self, state: &mut State, item: &Item, content: Content, size: u64) -> Result<()> {
        let entry = item.describe(content, size);
        state.tree.add(&item.path, entry).map(drop)
    }

    fn finish(&self) -> Result<()> {
        let mut state = self.state();
        state.line.check()?;
        self.send_last(&mut state)?;
        // An archive can be empty.
        self.send(&mut state, Order::Finish)?;
        state.line.finish()?;
        state.line.close(ErrorKind::ReadOnly.into());
        Ok(())
    }
}

/// A file goes to the end of a new archive.
struct End(Arc<Inner>);

impl Destination for End {
    fn send(&self, order: Order) -> Result<()> {
        self.0.send(&mut self.0.state(), order)
    }

    fn failure(&self) -> VfsError {
        self.0.state().line.failure()
    }

    fn arrived(&self, item: &Item, size: u64) -> Result<()> {
        let mut state = self.0.state();
        self.0.remember(&mut state, item, Content::File(0), size)
    }
}

impl Drop for End {
    fn drop(&mut self) {
        self.0.state().line.let_go();
    }
}

pub fn unsupported<T>(reason: &str) -> Result<T> {
    Err(VfsError::new(ErrorKind::Unsupported, reason))
}

pub fn refuse_to_append(options: &WriteOptions) -> Result<()> {
    match options.mode {
        WriteMode::Append => unsupported("files in archives can only be written as a whole"),
        WriteMode::CreateNew | WriteMode::Overwrite => Ok(()),
    }
}

pub const NOT_YET: &str = "the archive is not complete yet";

impl Vfs for NewArchive {
    fn label(&self) -> String {
        String::new()
    }

    fn caps(&self) -> Caps {
        let mut caps = Caps::WRITE
            | Caps::SET_MODIFIED
            | Caps::SET_MODE
            | Caps::SYMLINK
            | Caps::WHOLE_FILES
            | Caps::APPEARS_COMPLETE;
        let (target, goes_back) = (&self.0.target, self.0.file_type == "7z");
        if target.drafts() || goes_back && !target.is_near() {
            caps |= Caps::DRAFTS;
        }
        caps
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.0.state().tree.list(dir)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.0.state().tree.stat(path)
    }

    fn open_read(&self, path: &VPath, _: u64) -> Result<ReadStream> {
        self.stat(path)?;
        unsupported(NOT_YET)
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        refuse_to_append(options)?;
        let mut state = self.0.state();
        self.0.check(&state, path)?;
        self.0.send_last(&mut state)?;
        let item = item(path, &options.meta);
        let end = End(self.0.clone());
        Ok(Writing::begin(&mut state.line, end, item, options))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        let mut state = self.0.state();
        self.0.check(&state, path)?;
        self.0.send_last(&mut state)?;
        let item = item(path, &MetaChange::default());
        self.0.remember(&mut state, &item, Content::Folder, 0)?;
        state.last = Some(Order::Folder(item));
        Ok(())
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        let mut state = self.0.state();
        self.0.check(&state, path)?;
        self.0.send_last(&mut state)?;
        let item = item(path, &MetaChange::default());
        let target = link_target(target);
        let content = Content::Link(target.clone());
        self.0.remember(&mut state, &item, content, 0)?;
        state.last = Some(Order::Link(item, target));
        Ok(())
    }

    /// Only works until something else is added.
    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        let mut state = self.0.state();
        state.tree.stat(path)?;
        let Some(Order::Folder(item) | Order::Link(item, _)) = &mut state.last else {
            return unsupported(NOT_YET);
        };
        if VPath::new(&item.path) != *path {
            return unsupported(NOT_YET);
        }
        item.modified = change.modified.unwrap_or(item.modified);
        item.mode = change.mode.or(item.mode);
        let (modified, mode) = (item.modified, item.mode);
        state.tree.set_meta(path, modified, mode)
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.stat(path)?;
        unsupported(NOT_YET)
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.stat(path)?;
        unsupported(NOT_YET)
    }

    fn rename(&self, from: &VPath, _: &VPath, _: bool) -> Result<()> {
        self.stat(from)?;
        unsupported(NOT_YET)
    }

    fn sync(&self, _: &VPath) -> Result<()> {
        self.0.finish()
    }
}

/// Where a link leads to, in the way that archives have it.
pub fn link_target(target: &str) -> String {
    if cfg!(windows) {
        target.replace('\\', "/")
    } else {
        target.to_owned()
    }
}

/// The archive that a file goes into. When this is dropped, the next one can come.
pub trait Destination: Send {
    fn send(&self, order: Order) -> Result<()>;

    /// Why the thread is no longer there.
    fn failure(&self) -> VfsError;

    /// The file is complete.
    fn arrived(&self, item: &Item, size: u64) -> Result<()>;
}

/// A file on its way into the archive.
pub struct Writing {
    /// Takes the pieces of a larger one. This is dropped before the archive, which waits
    /// for the thread that waits for the pieces.
    pieces: Option<SyncSender<Vec<u8>>>,
    archive: Box<dyn Destination>,
    item: Item,
    size: Option<u64>,
    /// Everything as long as the file is small.
    start: Vec<u8>,
    written: u64,
}

impl Writing {
    /// Nobody else can add anything until it is over.
    pub fn begin(
        line: &mut Line,
        archive: impl Destination + 'static,
        item: Item,
        options: &WriteOptions,
    ) -> Box<dyn WriteStream> {
        line.is_writing = true;
        Box::new(Self {
            archive: Box::new(archive),
            item,
            size: options.size,
            start: Vec::new(),
            pieces: None,
            written: 0,
        })
    }

    fn pass(&mut self, piece: Vec<u8>) -> Result<()> {
        if self.pieces.is_none() {
            let (sender, receiver) = sync_channel(WAITING);
            let pieces = Pieces {
                receiver,
                piece: Cursor::default(),
                // A size that is known to be wrong is of no use.
                size: self.size.filter(|size| *size >= piece.len() as u64),
                is_over: false,
                is_broken: false,
            };
            let order = Order::File(self.item.clone(), Data::Large(pieces));
            self.archive.send(order)?;
            self.pieces = Some(sender);
        }
        let sent = self.pieces.as_ref().map(|pieces| pieces.send(piece));
        if sent.is_some_and(|sent| sent.is_err()) {
            return Err(self.archive.failure());
        }
        Ok(())
    }
}

impl Write for Writing {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.pieces.is_some() {
            if !data.is_empty() {
                self.pass(data.to_vec())?;
            }
        } else {
            self.start.extend_from_slice(data);
            if self.start.len() > SMALL {
                let start = std::mem::take(&mut self.start);
                self.pass(start)?;
            }
        }
        self.written += data.len() as u64;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl WriteStream for Writing {
    fn finish(mut self: Box<Self>) -> Result<()> {
        if self.pieces.is_some() {
            self.pass(Vec::new())?;
        } else {
            let data = Data::Whole(Cursor::new(std::mem::take(&mut self.start)));
            let order = Order::File(self.item.clone(), data);
            self.archive.send(order)?;
        }
        self.archive.arrived(&self.item, self.written)
    }
}
