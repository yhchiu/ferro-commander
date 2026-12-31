//! Copying, moving and deleting in the background.
//!
//! A [`Job`] runs on a thread of its own. The user interface looks at its
//! [`Snapshot`] whenever it redraws, and answers the [`Question`] it may hold.

mod run;

use crate::{
    Location,
    attributes::Attributes,
    checksum,
    location::same_fs,
    online::Missing,
    sync::{Plan, Side, Step},
    trash::Trashed,
};
use ferro_memory::{Doing, doing};
use ferro_vfs::{Caps, Entry, LocalFs, Shortage, VPath, Vfs, VfsError};
use std::{
    collections::{BTreeSet, HashMap},
    fmt,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// What a copy or move works on.
#[derive(Clone)]
pub struct Transfer {
    pub from: Arc<dyn Vfs>,
    pub items: Vec<VPath>,
    /// The folder to put the items into.
    pub to: Location,
    /// Name for the target if there is only one item. Otherwise ignored.
    pub new_name: Option<String>,
    pub options: CopyOptions,
}

/// How the user wants files to be copied.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CopyOptions {
    /// Asks how to replace a file if the new one has more bytes than this.
    pub ask_above: Option<u64>,
    /// Reads every copy again and compares it with the original.
    pub verify: bool,
    /// Replaces files that exist without asking.
    pub overwrite: bool,
    /// Copies what links lead to instead of the links.
    pub follow_links: bool,
}

/// An archive to unpack.
#[derive(Clone)]
pub struct Package {
    /// The top folder in it.
    pub top: Location,
    /// The folder that is created for it, or none to put everything next to what is there.
    pub folder: Option<String>,
}

/// Something in an archive that cannot be read, found by [`Action::Check`], a file that is
/// not like its checksum, found by [`Action::Verify`], or something that keeps its
/// attributes in spite of [`Action::Change`].
#[derive(Debug, Clone)]
pub struct Problem {
    /// Which of the archives this is about.
    pub archive: usize,
    /// The file, or the top folder if this is about the whole archive.
    pub path: VPath,
    pub error: VfsError,
}

#[derive(Clone)]
pub enum Action {
    Copy(Transfer),
    Move(Transfer),
    /// Copies everything out of archives.
    Extract {
        packages: Vec<Package>,
        to: Location,
        options: CopyOptions,
    },
    /// Reads everything in archives, given by their top folders, to find out whether they
    /// are intact. [`Job::problems`] tells what is not.
    Check(Vec<Location>),
    /// Calculates checksums of files and of those in folders. [`Job::sums`] tells them.
    Sum {
        fs: Arc<dyn Vfs>,
        items: Vec<VPath>,
        kind: checksum::Kind,
        save: Save,
    },
    /// Compares files with checksums. [`Job::problems`] tells which ones are different, and
    /// the index of the proof.
    Verify(Vec<Proof>),
    /// Writes the names of files into a text file.
    List(Listing),
    /// Cuts files into numbered parts.
    Split {
        fs: Arc<dyn Vfs>,
        items: Vec<VPath>,
        /// The folder for the parts.
        to: Location,
        /// Bytes in every part except the last one.
        part: u64,
        /// Whether to write a file that tells what the parts were, with a checksum.
        with_notes: bool,
    },
    /// Puts files together again. `items` are parts, of which one is enough for every file.
    Combine {
        fs: Arc<dyn Vfs>,
        items: Vec<VPath>,
        to: Location,
    },
    /// Changes permissions and the like. [`Job::problems`] tells where that failed.
    Change {
        fs: Arc<dyn Vfs>,
        items: Vec<VPath>,
        attributes: Attributes,
    },
    /// Creates links to items.
    Link {
        fs: Arc<dyn Vfs>,
        items: Vec<VPath>,
        /// The folder for the links.
        to: Location,
        /// Only for a single item.
        new_name: Option<String>,
        kind: LinkKind,
    },
    Delete {
        fs: Arc<dyn Vfs>,
        items: Vec<VPath>,
    },
    /// Only for local files.
    Trash {
        fs: Arc<dyn Vfs>,
        items: Vec<VPath>,
    },
    /// Puts items from the trash back to where they were.
    Restore(Vec<Trashed>),
    /// Deletes items in the trash for good.
    Purge(Vec<Trashed>),
    /// Makes two folders the same, as far as the user agreed to it.
    Sync {
        plan: Arc<Plan>,
        /// Whether local files that have to go end up in the trash.
        trash: bool,
        options: CopyOptions,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    /// Leads to a path, whatever is there.
    Symbolic {
        /// Whether the path starts at the folder of the link.
        is_relative: bool,
    },
    /// Another name of a file, which exists as long as it has one.
    Hard,
}

impl LinkKind {
    /// Whether there can be such links in `to` that lead to something in `from`.
    pub fn is_possible(self, from: &Arc<dyn Vfs>, to: &Arc<dyn Vfs>) -> bool {
        let caps = to.caps();
        // Windows has symbolic links, too, but not everybody may create them. That is why
        // it does not claim to have them.
        let has_links = self != LinkKind::Hard && caps.has(Caps::SYMLINK);
        same_fs(from, to) && (has_links || caps.has(Caps::LOCAL))
    }
}

/// What a list of files is made of. Nothing is read for it but folders.
#[derive(Clone)]
pub struct Listing {
    pub fs: Arc<dyn Vfs>,
    /// The folder that all paths start from.
    pub folder: VPath,
    /// In the order of the list, with all that is known about them.
    pub items: Vec<(VPath, Entry)>,
    /// Whether what is in folders follows them.
    pub with_subfolders: bool,
    /// Whether that includes hidden files.
    pub with_hidden: bool,
    pub is_detailed: bool,
    /// The text file.
    pub to: Location,
}

/// Where checksums go.
#[derive(Clone)]
pub enum Save {
    Nowhere,
    /// All of them into this file.
    Together(Location),
    /// Every one into a file next to the file that it is for.
    Apart,
}

/// What tells how files have to be.
#[derive(Clone)]
pub enum Proof {
    /// A file with checksums.
    List(Location),
    /// The checksum of a file, as the user knows it.
    Value { file: Location, value: String },
}

impl Proof {
    /// The file that has checksums, or that has to have one.
    pub fn file(&self) -> &Location {
        match self {
            Proof::List(file) | Proof::Value { file, .. } => file,
        }
    }
}

impl Transfer {
    /// Whether the items keep their names.
    fn keeps_names(&self) -> bool {
        let is_same = |name: &String| self.items.first().and_then(VPath::name) == Some(name);
        self.items.len() != 1 || self.new_name.as_ref().is_none_or(is_same)
    }

    /// Takes over the items of another one if everything else is the same.
    fn add(&mut self, more: &Self) -> bool {
        let is_similar = same_fs(&self.from, &more.from)
            && self.to == more.to
            && self.options == more.options
            && self.keeps_names()
            && more.keeps_names();
        if is_similar {
            self.new_name = None;
            let is_new = |item: &&VPath| !self.items.contains(item);
            let new: Vec<_> = more.items.iter().filter(is_new).cloned().collect();
            self.items.extend(new);
        }
        is_similar
    }
}

impl Action {
    /// Adds what another action puts into the same archive. Returns whether that is possible.
    /// All of an archive is written again, however many files are added.
    fn add(&mut self, more: &Self) -> bool {
        match (self, more) {
            (Action::Copy(transfer), Action::Copy(more))
            | (Action::Move(transfer), Action::Move(more)) => {
                transfer.to.file().is_some() && transfer.add(more)
            }
            _ => false,
        }
    }

    /// Folders whose contents this action changes.
    pub fn touched(&self) -> Vec<Location> {
        let parents = |fs: &Arc<dyn Vfs>, items: &[VPath]| {
            let mut folders: Vec<_> = items.iter().filter_map(VPath::parent).collect();
            folders.sort();
            folders.dedup();
            folders
                .into_iter()
                .map(|path| Location::new(fs.clone(), path))
                .collect::<Vec<_>>()
        };
        let mut folders = match self {
            Action::Copy(transfer) => vec![transfer.to.clone()],
            Action::Extract { packages, to, .. } => {
                let folders = packages
                    .iter()
                    .filter_map(|package| package.folder.as_ref());
                let folders = folders.map(|folder| to.child(folder));
                folders.chain([to.clone()]).collect()
            }
            Action::Move(transfer) => {
                let mut folders = parents(&transfer.from, &transfer.items);
                folders.push(transfer.to.clone());
                folders
            }
            Action::Check(_) | Action::Verify(_) => Vec::new(),
            Action::Restore(items) => {
                let items: Vec<_> = items.iter().map(|item| item.original.clone()).collect();
                let local: Arc<dyn Vfs> = Arc::new(LocalFs);
                parents(&local, &items)
            }
            Action::Purge(_) => Vec::new(),
            Action::Split { to, .. } | Action::Combine { to, .. } | Action::Link { to, .. } => {
                vec![to.clone()]
            }
            Action::List(list) => {
                let folder = list.to.above().map(|(folder, _)| folder);
                folder.into_iter().collect()
            }
            Action::Sum {
                fs, items, save, ..
            } => match save {
                Save::Nowhere => Vec::new(),
                Save::Together(file) => {
                    file.above().map(|(folder, _)| folder).into_iter().collect()
                }
                Save::Apart => {
                    // Some of them are folders, with files that get neighbours.
                    let mut folders = parents(fs, items);
                    folders.extend(
                        items
                            .iter()
                            .map(|item| Location::new(fs.clone(), item.clone())),
                    );
                    folders
                }
            },
            Action::Change {
                fs,
                items,
                attributes,
            } => {
                let mut folders = parents(fs, items);
                if attributes.inside.is_some() {
                    let items = items.iter().cloned();
                    folders.extend(items.map(|item| Location::new(fs.clone(), item)));
                }
                folders
            }
            Action::Delete { fs, items } | Action::Trash { fs, items } => parents(fs, items),
            Action::Sync { plan, .. } => Side::BOTH.map(|side| changed_by(plan, side)).concat(),
        };
        // An archive has another size after that.
        for place in folders.clone() {
            let files = std::iter::successors(place.file(), Location::file);
            folders.extend(files.filter_map(|file| Some(file.above()?.0)));
        }
        folders
    }

    /// Whether this deletes, moves or replaces a file, or a folder that it is in.
    pub fn takes_away(&self, file: &Location) -> bool {
        let is_among = |fs: &Arc<dyn Vfs>, items: &[VPath]| {
            let mut items = items.iter();
            items.any(|item| file.is_in(&Location::new(fs.clone(), item.clone())))
        };
        let is_replaced = |transfer: &Transfer| {
            let new_name = transfer.new_name.as_deref();
            let new_name = new_name.filter(|_| transfer.items.len() == 1);
            file.is_in(&transfer.to)
                && transfer.items.iter().any(|item| {
                    let name = new_name.or(item.name()).unwrap_or_default();
                    file.is_in(&transfer.to.child(name))
                })
        };
        match self {
            Action::Copy(transfer) => is_replaced(transfer),
            Action::Move(transfer) => {
                is_among(&transfer.from, &transfer.items) || is_replaced(transfer)
            }
            Action::Delete { fs, items } | Action::Trash { fs, items } => is_among(fs, items),
            Action::Sync { plan, .. } => Side::BOTH.into_iter().any(|side| {
                let fs = &plan.places[side].fs;
                file.is_in(&plan.places[side])
                    && changed_items(plan, side)
                        .any(|path| file.is_in(&Location::new(fs.clone(), path.clone())))
            }),
            _ => false,
        }
    }
}

/// Whatever is replaced or deleted on one side.
fn changed_items(plan: &Plan, side: Side) -> impl Iterator<Item = &VPath> {
    let is_changed =
        move |step: Step| matches!(step, Step::Copy(to) | Step::Delete(to) if to == side);
    let changed = plan
        .items()
        .iter()
        .filter(move |item| is_changed(item.step));
    changed.map(move |item| &item.paths[side])
}

/// The folders on one side in which something changes.
fn changed_by(plan: &Plan, side: Side) -> Vec<Location> {
    let folders: BTreeSet<_> = changed_items(plan, side)
        .filter_map(VPath::parent)
        .collect();
    let fs = &plan.places[side].fs;
    let folders = folders.into_iter();
    folders
        .map(|path| Location::new(fs.clone(), path))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// More may belong to this, see [`Patience`].
    Gathering,
    /// Other jobs have to end first.
    Queued,
    /// Finding out how much there is to do.
    Scanning,
    Running,
    /// Waiting until the drive has everything.
    Finishing,
    Finished,
    Cancelled,
}

impl State {
    pub fn is_over(self) -> bool {
        matches!(self, State::Finished | State::Cancelled)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Progress {
    /// Item being worked on.
    pub current: Option<VPath>,
    pub current_done: u64,
    pub current_size: u64,
    pub items_done: u64,
    pub items_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// Whether every byte is read again after it was written.
    pub verifies: bool,
    /// Bytes that were read again so far.
    pub bytes_checked: u64,
    /// Whether this is what happens to the current item right now.
    pub is_checking: bool,
    /// Which of several archives this is about, or which of two sides changes.
    pub package: usize,
    /// Items left out because of an answer.
    pub skipped: u64,
    /// Recent speed in bytes per second.
    pub speed: f64,
}

impl Progress {
    /// Between 0 and 1.
    pub fn fraction(&self) -> f32 {
        let part = |done: u64, total: u64| (done as f64 / total.max(1) as f64).min(1.0);
        if self.bytes_total > 0 {
            let (done, total) = self.work();
            part(done, total) as f32
        } else {
            part(self.items_done, self.items_total) as f32
        }
    }

    /// Bytes that were written or read again, and how many there will be.
    fn work(&self) -> (u64, u64) {
        let times = 1 + u64::from(self.verifies);
        let total = self.bytes_total.saturating_mul(times);
        (self.bytes_done + self.bytes_checked, total)
    }

    pub fn time_left(&self) -> Option<Duration> {
        let (done, total) = self.work();
        let left = total.saturating_sub(done);
        (self.speed >= 1.0 && left > 0)
            .then(|| Duration::from_secs_f64((left as f64 / self.speed).min(1e8)))
    }
}

/// Whether new data can be written right over the old one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direct {
    Possible,
    /// There is too little space even without the old file.
    NoSpace,
    /// The target is a link to a file elsewhere, or perhaps the source itself.
    Unsafe,
}

/// What is in the folder that receives files, by name.
#[derive(Clone, Default)]
pub struct Names(Arc<HashMap<String, Entry>>);

impl Names {
    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }
}

impl fmt::Debug for Names {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} names", self.0.len())
    }
}

/// Something only the user can decide.
#[derive(Debug, Clone)]
pub enum Question {
    /// The target exists. Folders with the same name are merged without asking.
    Exists {
        source: Entry,
        /// Where the source is.
        original: VPath,
        target: Entry,
        /// Where the target is.
        path: VPath,
        /// Whether [`Answer::Overwrite`] is possible. A folder never replaces a
        /// file or the other way round.
        replaceable: bool,
        /// Whether the target may be the beginning of the source, so that
        /// [`Answer::Resume`] is possible.
        resumable: bool,
        /// A free name, for [`Answer::Rename`].
        suggestion: String,
        /// The other names that are not free.
        taken: Names,
    },
    /// The target will be replaced, but the new file is large, or there is no
    /// room for it next to the old one.
    Replace {
        source: Entry,
        original: VPath,
        target: Entry,
        path: VPath,
        /// Free bytes, if known.
        free: Option<u64>,
        /// Whether there is room for both. [`Answer::Safely`] is possible in
        /// any case, because the old file stays if it fails.
        fits: bool,
        /// Whether [`Answer::Directly`] is possible.
        direct: Direct,
    },
    Failed {
        path: VPath,
        error: VfsError,
        /// Bytes that were copied so far, and need not be copied again with
        /// [`Answer::Retry`].
        done: u64,
    },
    /// A folder cannot be put into itself.
    IntoItself { path: VPath },
    /// There is less room somewhere than is needed.
    NoSpace(Shortage),
    /// Files that have to be read are only online. Everything goes on with
    /// [`Answer::Retry`], and without these files with [`Answer::Skip`].
    OnlineOnly(Missing),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Skip,
    /// Skips this and everything that fails or conflicts for the same reason.
    SkipAll,
    /// Tries again after an error, goes on despite too little space, or fetches files. For
    /// [`Question::Replace`], looks again how much space there is.
    Retry,
    Overwrite,
    OverwriteAll,
    /// Overwrites this and all others that are older than their source, and
    /// skips the rest.
    OverwriteOlder,
    /// Adds what is missing to a target that is incomplete. Asks again if it
    /// turns out to be something else.
    Resume,
    /// Does this for all others that are incomplete, and leaves those that are
    /// complete.
    ResumeAll,
    /// Keeps both, giving the new item this name.
    Rename(String),
    /// Keeps both here and in all other conflicts, choosing names.
    RenameAll,
    /// Replaces the old file once the new one is complete.
    Safely,
    SafelyAll,
    /// Writes over the old file, which is lost if something goes wrong.
    Directly,
    DirectlyAll,
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub state: State,
    pub paused: bool,
    pub progress: Progress,
    pub question: Option<Question>,
}

struct Status {
    state: State,
    paused: bool,
    cancelled: bool,
    progress: Progress,
    question: Option<Question>,
    answer: Option<Answer>,
    problems: Vec<Problem>,
    sums: Vec<(VPath, String)>,
}

struct Shared {
    /// What to do, until that begins.
    action: Mutex<Waiting>,
    status: Mutex<Status>,
    changed: Condvar,
    /// The same as `cancelled`, for others.
    stop: Arc<AtomicBool>,
    /// Called when the user should see something new right away.
    notify: Box<dyn Fn() + Send + Sync>,
}

struct Waiting {
    action: Option<Action>,
    /// When the last part of it came.
    since: Instant,
}

/// What a job waits for before it begins, so that more can be added with [`Job::add`].
pub struct Patience {
    /// How long to wait after each part.
    pub time: Duration,
    /// Whether nothing else is in the way.
    pub is_ready: Box<dyn Fn() -> bool + Send>,
}

impl Shared {
    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        self.action.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until nothing more is added. Returns whether to go on then.
    fn gather(&self, patience: &Patience) -> bool {
        // Being cancelled is noticed after this time at the latest.
        const LOOKING: Duration = Duration::from_millis(100);
        self.update(|status| status.state = State::Gathering);
        loop {
            if self.lock().cancelled {
                return false;
            }
            let left = patience.time.checked_sub(self.waiting().since.elapsed());
            let left = left.filter(|left| !left.is_zero());
            if left.is_none() && (patience.is_ready)() {
                break;
            }
            if left.is_none() {
                self.lock().state = State::Queued;
            }
            std::thread::sleep(left.unwrap_or(LOOKING).min(LOOKING));
        }
        self.update(|status| status.state = State::Queued);
        true
    }

    fn lock(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, change: impl FnOnce(&mut Status)) {
        change(&mut self.lock());
        self.changed.notify_all();
        (self.notify)();
    }
}

/// Limits how many jobs run at the same time.
pub struct Queue {
    turns: Mutex<Turns>,
    released: Condvar,
}

struct Turns {
    taken: usize,
    limit: usize,
}

impl Queue {
    pub fn new(parallel: usize) -> Arc<Self> {
        Arc::new(Self {
            turns: Mutex::new(Turns {
                taken: 0,
                limit: parallel.max(1),
            }),
            released: Condvar::new(),
        })
    }

    /// Changes the limit. Jobs that are running already go on.
    pub fn set_parallel(&self, parallel: usize) {
        self.lock().limit = parallel.max(1);
        self.released.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, Turns> {
        self.turns.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for a turn. Gives up when `cancelled` says so.
    fn enter(self: Arc<Self>, cancelled: impl Fn() -> bool) -> Option<Turn> {
        let mut turns = self.lock();
        loop {
            if cancelled() {
                return None;
            }
            if turns.taken < turns.limit {
                turns.taken += 1;
                drop(turns);
                return Some(Turn(self));
            }
            // Being cancelled is noticed after this time at the latest.
            (turns, _) = self
                .released
                .wait_timeout(turns, Duration::from_millis(100))
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

struct Turn(Arc<Queue>);

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.lock().taken -= 1;
        self.0.released.notify_one();
    }
}

pub struct Job {
    pub action: Action,
    pub started: Instant,
    shared: Arc<Shared>,
}

impl Job {
    /// Starts working as soon as the queue allows. `notify` is called from
    /// another thread whenever the job has news that cannot wait.
    pub fn start(
        action: Action,
        queue: &Arc<Queue>,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> Job {
        Self::start_after(action, queue, notify, None, |_| ())
    }

    /// Does something else right before the work begins, and may wait before that.
    pub fn start_after(
        action: Action,
        queue: &Arc<Queue>,
        notify: impl Fn() + Send + Sync + 'static,
        patience: Option<Patience>,
        before: impl FnOnce(&Action) + Send + 'static,
    ) -> Job {
        let shared = Arc::new(Shared {
            action: Mutex::new(Waiting {
                action: Some(action.clone()),
                since: Instant::now(),
            }),
            status: Mutex::new(Status {
                state: State::Queued,
                paused: false,
                cancelled: false,
                progress: Progress::default(),
                question: None,
                answer: None,
                problems: Vec::new(),
                sums: Vec::new(),
            }),
            changed: Condvar::new(),
            stop: Arc::default(),
            notify: Box::new(notify),
        });
        let job = Job {
            action,
            started: Instant::now(),
            shared: shared.clone(),
        };
        let queue = queue.clone();
        std::thread::Builder::new()
            .name("job".into())
            // Folders are walked recursively, and can be nested deeply.
            .stack_size(16 << 20)
            .spawn(move || {
                let mut end = End {
                    state: State::Cancelled,
                    shared: &shared,
                };
                if patience.is_some_and(|patience| !shared.gather(&patience)) {
                    return;
                }
                let turn = queue.enter(|| shared.lock().cancelled);
                let action = shared.waiting().action.take();
                let (Some(_turn), Some(action)) = (turn, action) else {
                    return;
                };
                let _busy = doing(Doing::Files);
                before(&action);
                if run::run(&action, &shared).is_ok() {
                    end.state = State::Finished;
                }
            })
            .expect("the system can start threads");
        job
    }

    /// Tells whether it is over, also when somebody else has the job.
    pub fn watch(&self) -> impl Fn() -> bool + Send + 'static {
        let shared = self.shared.clone();
        move || shared.lock().state.is_over()
    }

    /// Adds what another action puts into the same archive, if this has not begun yet.
    /// Returns whether that was possible.
    pub fn add(&mut self, more: &Action) -> bool {
        let mut waiting = self.shared.waiting();
        let is_added = !self.shared.lock().cancelled
            && waiting
                .action
                .as_mut()
                .is_some_and(|action| action.add(more));
        if is_added {
            waiting.since = Instant::now();
            drop(waiting);
            self.action.add(more);
        }
        is_added
    }

    pub fn snapshot(&self) -> Snapshot {
        let status = self.shared.lock();
        Snapshot {
            state: status.state,
            paused: status.paused,
            progress: status.progress.clone(),
            question: status.question.clone(),
        }
    }

    /// What [`Action::Check`], [`Action::Verify`] or [`Action::Change`] has found so far.
    pub fn problems(&self) -> Vec<Problem> {
        self.shared.lock().problems.clone()
    }

    /// What [`Action::Sum`] has calculated so far.
    pub fn sums(&self) -> Vec<(VPath, String)> {
        self.shared.lock().sums.clone()
    }

    pub fn answer(&self, answer: Answer) {
        self.shared.update(|status| {
            if status.question.take().is_some() {
                status.answer = Some(answer);
            }
        });
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.update(|status| status.paused = paused);
    }

    /// Stops soon. What was finished stays, and no half-written file is left.
    pub fn cancel(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.update(|status| {
            status.cancelled = true;
            status.question = None;
        });
    }
}

/// Announces the end of the job in every case, even if the thread panics.
struct End<'a> {
    state: State,
    shared: &'a Shared,
}

impl Drop for End<'_> {
    fn drop(&mut self) {
        self.shared.update(|status| {
            status.state = self.state;
            status.question = None;
        });
    }
}
