//! One list of files with its cursor, marks and history.

use crate::{
    background::Task,
    grid::Grid,
    offline::Offline,
    orders::{Order, Orders},
    pane,
    settings::View,
    source::{Item, Progress, Source, follow},
    ui::{
        files::{again::Again, naming::Naming},
        viewer::Series,
    },
    visits::Visit,
};
use egui::Context;
use ferro_core::{
    Location,
    pattern::Pattern,
    sort::{self, Column},
};
use ferro_vfs::{Caps, Entry, ErrorKind, Kind, Space, VPath, Vfs, VfsError};
use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

struct Listing {
    items: Vec<Item>,
    space: Option<Space>,
}

/// Why there is no list.
struct Failure {
    error: VfsError,
    /// If the folder is gone, one that is still there, and what leads back from it.
    instead: Option<Box<(Location, String)>>,
}

/// The next folder that is still there. If `gone` was in an archive, whoever comes back
/// wants to see that archive, or that it is missing.
fn instead_of(gone: &Location) -> Option<(Location, String)> {
    let first = gone.file().unwrap_or_else(|| gone.clone());
    let mut next = first.above();
    while let Some((folder, _)) = &next {
        if folder.fs.stat(&folder.path).is_ok() {
            break;
        }
        next = folder.above();
    }
    next
}

/// How a loaded folder changes the history.
#[derive(Clone, Copy)]
enum Step {
    New,
    Stay,
    To(usize),
}

struct Loading {
    task: Task<Result<Listing, Failure>>,
    progress: Arc<Progress>,
    to: Location,
    source: Source,
    /// Key of the item for the cursor.
    select: Option<String>,
    /// Items to mark.
    marked: HashSet<VPath>,
    step: Step,
    /// Nobody asked for it, so nobody needs to hear if it does not work right now.
    is_quiet: bool,
    /// See [`Tab::copied`].
    copied: Option<(u64, u64)>,
    started: Instant,
}

impl Drop for Loading {
    fn drop(&mut self) {
        self.progress.stop();
    }
}

/// Whether there is nothing there anymore, or something else.
fn is_gone(error: &VfsError) -> bool {
    matches!(
        error.kind,
        ErrorKind::NotFound
            | ErrorKind::NotADirectory
            | ErrorKind::IsADirectory
            | ErrorKind::Damaged
            | ErrorKind::Unsupported
    )
}

struct Visited {
    location: Location,
    source: Source,
    cursor: Option<String>,
}

/// Why a tab of the last time has no files to show yet.
#[derive(Debug, Clone)]
pub enum Waiting {
    /// Nobody went there since the program started.
    Unseen,
    Failed(VfsError),
    /// Nothing connects by itself. This is the number of the server if it was saved.
    Offline(Option<u64>),
    /// Its archive asks something, and the user did nothing yet that leads to a question.
    Unanswered,
    /// So many bytes have to be copied first to open its archive.
    ToCopy(u64),
}

/// What became of loading a folder.
pub enum Arrival {
    Loaded,
    Failed(Location, VfsError),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Row<'a> {
    /// Leads to the folder above, or from a mixed list to its folder.
    Parent,
    Entry(&'a Item),
}

/// The item where the mouse begins to mark a range.
#[derive(Clone)]
struct Start {
    /// `None` for the row that leads to the folder above.
    key: Option<String>,
    /// Whether the user went there to choose it, and did not mark or unmark it.
    is_choice: bool,
}

pub struct Tab {
    /// Different for every tab.
    pub id: u64,
    pub location: Location,
    source: Source,
    /// Sorted.
    entries: Vec<Item>,
    /// Indices of the entries that pass the filters.
    visible: Vec<usize>,
    pub space: Option<Space>,
    /// Folders that are missing in a mixed list.
    pub unreadable: usize,
    /// Index of a row.
    cursor: usize,
    /// `None` for the cursor.
    start: Option<Start>,
    /// Keys of items, see [`Item::key`].
    marked: HashSet<String>,
    /// What was marked before, and in which folder.
    before: Option<(Location, HashSet<String>)>,
    /// Kept because adding up many sizes takes too long for every frame.
    marked_size: OnceCell<u64>,
    /// What folders hold, as far as it was asked for.
    folder_sizes: HashMap<String, u64>,
    order: Order,
    /// Whether the user chose this order, for this tab or for its folder.
    is_own_order: bool,
    orders: Orders,
    view: View,
    /// The entries whose names probably need the most room.
    widest: OnceCell<Vec<usize>>,
    filter: String,
    show_hidden: bool,
    history: Vec<Visited>,
    /// Place in the history.
    now: usize,
    loading: Option<Loading>,
    /// Whether it is on its way from a folder that is not there anymore.
    is_fleeing: bool,
    /// Only until it shows something for the first time.
    waiting: Option<Waiting>,
    /// Whether the place is in a file that is used like a folder, and nobody looked for this
    /// file so far.
    is_in_archive: bool,
    /// Whether something was ever loaded.
    pub is_loaded: bool,
    /// The cursor moved and must be visible.
    pub reveal: bool,
    /// A name that the user is changing in the list.
    pub naming: Option<Naming>,
    /// A click that may lead to it
    pub again: Option<Again>,
    /// What the user calls this tab. Empty for the name of the folder.
    pub label: String,
    /// Whether it stays in its folder and cannot be closed.
    pub is_locked: bool,
    /// How the list was drawn last, which tells where keys lead to.
    pub grid: Grid,
    /// When the folder was read and how long that took.
    read: (Instant, Duration),
}

impl Tab {
    pub fn new(location: Location, show_hidden: bool, orders: &Orders, context: &Context) -> Self {
        let mut tab = Self::waiting(&Visit::default(), show_hidden, orders);
        (tab.location, tab.waiting) = (location.clone(), None);
        tab.go(location, None, context);
        tab
    }

    /// A tab that comes back from the last time. Its folder is not read until somebody goes
    /// there, and may be missing for now.
    pub fn waiting(place: &Visit, show_hidden: bool, orders: &Orders) -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let mut tab = Self {
            id: LAST.fetch_add(1, Ordering::Relaxed),
            location: pane::local(VPath::root()),
            source: Source::Folder,
            entries: Vec::new(),
            visible: Vec::new(),
            space: None,
            unreadable: 0,
            cursor: 0,
            start: None,
            marked: HashSet::new(),
            before: None,
            marked_size: OnceCell::new(),
            folder_sizes: HashMap::new(),
            order: orders.usual(),
            is_own_order: false,
            orders: orders.clone(),
            view: View::default(),
            widest: OnceCell::new(),
            filter: String::new(),
            show_hidden,
            history: Vec::new(),
            now: 0,
            loading: None,
            is_fleeing: false,
            waiting: None,
            is_in_archive: false,
            is_loaded: false,
            reveal: true,
            naming: None,
            again: None,
            label: String::new(),
            is_locked: false,
            grid: Grid::default(),
            read: (Instant::now(), Duration::ZERO),
        };
        tab.wait_at(place);
        tab
    }

    /// Makes this a tab that waits.
    pub fn wait_at(&mut self, place: &Visit) {
        self.loading = None;
        self.is_in_archive = place.is_in_archive;
        let path = place.path.clone();
        (self.location, self.waiting) = match place.server.as_str() {
            "" => (pane::local(path), Some(Waiting::Unseen)),
            server => {
                let server = Arc::new(Offline::new(server.to_owned()));
                let place_there = Location::new(server, path);
                (place_there, Some(Waiting::Offline(place.site)))
            }
        };
    }

    /// A tab for another folder with the same view.
    pub fn beside(&self, to: Location, context: &Context) -> Self {
        let mut tab = match self.is_waiting() && to == self.location {
            true => Self::waiting(&self.visit(), self.show_hidden, &self.orders),
            false => Self::new(to, self.show_hidden, &self.orders, context),
        };
        tab.view = self.view;
        tab
    }

    /// A tab with the same items and look.
    pub fn duplicate(&self, context: &Context) -> Self {
        let mut tab = self.beside(self.location.clone(), context);
        if tab.is_from_last_time() {
            return tab;
        }
        (tab.order, tab.is_own_order) = (self.order, self.is_own_order);
        tab.show(
            self.location.clone(),
            self.source.clone(),
            self.current_key(),
            context,
        );
        tab
    }

    // Loading

    pub fn go(&mut self, to: Location, select: Option<String>, context: &Context) {
        self.show(to, Source::Folder, select, context);
    }

    /// Shows items from anywhere. `base` is what they are seen from, and where
    /// new files go.
    pub fn show(
        &mut self,
        base: Location,
        source: Source,
        select: Option<String>,
        context: &Context,
    ) {
        self.load(base, source, select, Step::New, context);
    }

    /// Marks items as soon as the list is there that was asked for last.
    pub fn mark_when_loaded(&mut self, places: HashSet<VPath>) {
        if let Some(loading) = &mut self.loading {
            loading.marked = places;
        }
    }

    /// Reads a folder of the last time, now that somebody sees the tab. If it is in an
    /// archive, somebody has to find that first.
    pub fn wake(&mut self, context: &Context) {
        if self.is_waiting() && self.is_unseen() && !self.is_in_archive {
            self.try_again(context);
        }
    }

    pub fn is_unseen(&self) -> bool {
        matches!(self.waiting, Some(Waiting::Unseen))
    }

    pub fn is_offline(&self) -> bool {
        matches!(self.waiting, Some(Waiting::Offline(_)))
    }

    /// Whether somebody has to look for the archive that this is in.
    pub fn is_in_archive(&self) -> bool {
        self.is_in_archive
    }

    /// Tells where it really is, because there is a file on the way that is used like a
    /// folder. `None` if there is none.
    pub fn enter(&mut self, inside: Option<Location>) {
        self.is_in_archive = false;
        if let Some(inside) = inside {
            self.location = inside;
        }
    }

    /// Lets it use its server, which is connected now.
    pub fn go_online(&mut self, server: &Arc<dyn Vfs>, number: u64) {
        let Some(Waiting::Offline(site)) = &self.waiting else {
            return;
        };
        if *site == Some(number) || self.location.fs.label() == server.label() {
            self.location.fs = server.clone();
            self.waiting = Some(Waiting::Unseen);
        }
    }

    /// Reads the folder of a tab of the last time, whatever happened to it before.
    pub fn try_again(&mut self, context: &Context) {
        if self.is_waiting() {
            self.load(
                self.location.clone(),
                Source::Folder,
                None,
                Step::New,
                context,
            );
        }
    }

    /// Where it is, in the way that is written down.
    pub fn visit(&self) -> Visit {
        let mut visit = Visit::new(&self.location, false);
        visit.is_in_archive |= self.is_in_archive;
        if let Some(Waiting::Offline(site)) = &self.waiting {
            visit.site = *site;
        }
        visit
    }

    /// Whether this is a tab of the last time that never showed anything since then.
    pub fn is_from_last_time(&self) -> bool {
        self.waiting.is_some()
    }

    /// The same, and nothing is about to be shown.
    pub fn is_waiting(&self) -> bool {
        self.is_from_last_time() && self.loading.is_none()
    }

    /// Why a tab of the last time has nothing to show, if that is so.
    pub fn problem(&self) -> Option<&Waiting> {
        let problem = self.waiting.as_ref().filter(|_| self.is_waiting());
        problem.filter(|_| !self.is_unseen())
    }

    /// Lets a tab of the last time stay in its folder, which cannot be read now. Returns
    /// whether it is one, and if this is about its folder.
    pub fn wait(&mut self, failed: &Location, error: &VfsError) -> bool {
        let is_it = self.is_from_last_time() && *failed == self.location;
        if is_it {
            // Nobody else cancels what the user did not begin.
            let is_question = error.kind == ErrorKind::Cancelled && failed.file().is_some();
            let was_quiet = matches!(
                self.waiting,
                Some(Waiting::Unseen | Waiting::Unanswered | Waiting::ToCopy(_))
            );
            self.waiting = Some(match error.bytes_to_copy() {
                Some(bytes) => Waiting::ToCopy(bytes),
                None if is_question && was_quiet => Waiting::Unanswered,
                None => Waiting::Failed(error.clone()),
            });
        }
        is_it
    }

    pub fn reload(&mut self, context: &Context) {
        self.load_again(None, context);
    }

    /// Reloads because something near has changed.
    pub fn look_again(&mut self, context: &Context) {
        self.reload(context);
        if let Some(loading) = &mut self.loading {
            loading.is_quiet = matches!(loading.step, Step::Stay);
        }
    }

    /// Reloads and puts the cursor on something new.
    pub fn reload_at(&mut self, key: String, context: &Context) {
        self.load_again(Some(key), context);
    }

    fn load_again(&mut self, select: Option<String>, context: &Context) {
        let (to, source) = (self.location.clone(), self.source.clone());
        if self.is_loaded {
            self.load(to, source, select, Step::Stay, context);
        } else if matches!(self.waiting, None | Some(Waiting::Failed(_))) && self.loading.is_none()
        {
            self.load(to, source, select, Step::New, context);
        }
    }

    pub fn back(&mut self, context: &Context) {
        if self.can_go_back() {
            self.travel(self.now - 1, context);
        }
    }

    pub fn forward(&mut self, context: &Context) {
        if self.can_go_forward() {
            self.travel(self.now + 1, context);
        }
    }

    /// Leaves a folder that is not there anymore, or will not be soon. What the
    /// user said about the tab was about that folder.
    pub fn flee(&mut self, to: Location, context: &Context) {
        self.label.clear();
        self.is_locked = false;
        self.go(to, None, context);
        self.is_fleeing = true;
    }

    pub fn is_fleeing(&self) -> bool {
        self.is_fleeing
    }

    /// Lets go of a file system for good. `home` takes the place of its folders.
    pub fn forget(&mut self, fs: &Arc<dyn Vfs>, home: Location, context: &Context) {
        let is_on_it = |location: &Location| Arc::ptr_eq(&location.fs, fs);
        if self.loading.as_ref().is_some_and(|l| is_on_it(&l.to)) {
            self.loading = None;
        }
        let before = self.history.iter().take(self.now + 1);
        let kept = before.filter(|v| !is_on_it(&v.location)).count();
        self.history.retain(|v| !is_on_it(&v.location));
        self.now = kept.saturating_sub(1);
        if is_on_it(&self.location) {
            self.label.clear();
            self.is_locked = false;
            self.location = home.clone();
            self.source = Source::Folder;
            self.entries.clear();
            self.folder_sizes.clear();
            self.unmark_all();
            self.before = None;
            (self.order, self.is_own_order) = self.order_for(&home, &Source::Folder);
            self.arrange();
            self.clamp();
            self.history.truncate(kept);
            self.history.push(Visited {
                location: home,
                source: Source::Folder,
                cursor: None,
            });
            self.now = kept;
            self.reload(context);
        }
    }

    /// Where the user has been is gone, so the same step leads to another folder from now on.
    fn replace_visited(&mut self, index: usize, folder: Location, name: String) {
        if index >= self.history.len() || index == self.now {
            return;
        }
        if folder == self.location && !self.is_mixed() {
            // The user is there already.
            self.history.remove(index);
            self.now -= usize::from(index < self.now);
            return;
        }
        self.history[index] = Visited {
            location: folder,
            source: Source::Folder,
            cursor: Some(name),
        };
    }

    /// What it shows, and where the user is going.
    pub fn places(&self) -> impl Iterator<Item = &Location> {
        let to = self.loading.as_ref().map(|loading| &loading.to);
        [&self.location].into_iter().chain(to)
    }

    fn travel(&mut self, index: usize, context: &Context) {
        let visited = &self.history[index];
        let (to, source) = (visited.location.clone(), visited.source.clone());
        self.load(to, source, visited.cursor.clone(), Step::To(index), context);
    }

    pub fn can_go_back(&self) -> bool {
        self.now > 0 && self.may_travel(self.now - 1)
    }

    pub fn can_go_forward(&self) -> bool {
        self.now + 1 < self.history.len() && self.may_travel(self.now + 1)
    }

    fn may_travel(&self, index: usize) -> bool {
        !self.is_locked || self.history[index].location == self.location
    }

    /// Leads out of a mixed list, or to the folder above.
    pub fn go_up(&mut self, context: &Context) {
        if let Some((to, select)) = self.above() {
            self.go(to, select, context);
        }
    }

    /// What is above this list, and the name of the item in it that leads back.
    pub fn above(&self) -> Option<(Location, Option<String>)> {
        if self.is_mixed() {
            // The cursor goes to where the item is.
            let key = self.current_key().unwrap_or_default();
            let first = key.split('/').next().map(str::to_owned);
            return Some((self.location.clone(), first));
        }
        let (folder, name) = self.location.above()?;
        Some((folder, Some(name)))
    }

    fn load(
        &mut self,
        to: Location,
        source: Source,
        select: Option<String>,
        step: Step,
        context: &Context,
    ) {
        let (place, from) = (to.clone(), source.clone());
        let progress = Arc::new(Progress::default());
        let (order, _) = self.order_for(&to, &source);
        let told = progress.clone();
        let read = move || -> ferro_vfs::Result<Listing> {
            let mut items = from.list(&place, &told)?;
            // This takes long for many items, and hardly any time once more.
            sort::sort(&mut items, order.column, order.descending);
            let space = if place.fs.caps().has(Caps::SPACE) {
                place.fs.space(&place.path).ok()
            } else {
                None
            };
            Ok(Listing { items, space })
        };
        let (place, is_back) = (to.clone(), matches!(step, Step::To(_)));
        let task = Task::start(context, move || {
            Ok(read().map_err(|error| {
                let is_wanted = is_back && is_gone(&error);
                let instead = is_wanted.then(|| instead_of(&place)).flatten();
                let instead = instead.map(Box::new);
                Failure { error, instead }
            }))
        });
        // An automatic reload must not lose where the user wants to go.
        if let (Step::Stay, Some(loading)) = (step, &self.loading)
            && !matches!(loading.step, Step::Stay)
        {
            return;
        }
        self.is_fleeing = false;
        self.loading = Some(Loading {
            task,
            progress,
            to,
            source,
            select,
            marked: HashSet::new(),
            step,
            is_quiet: false,
            copied: None,
            started: Instant::now(),
        });
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    /// Where the user is going and for how long, unless it is just a reload.
    pub fn destination(&self) -> Option<(&Location, Duration)> {
        self.loading
            .as_ref()
            .filter(|loading| !matches!(loading.step, Step::Stay))
            .map(|loading| (&loading.to, loading.started.elapsed()))
    }

    /// How much of an archive on the way has been copied to this computer, and how much
    /// there is.
    pub fn copied(&self) -> Option<(u64, u64)> {
        self.loading.as_ref()?.copied
    }

    pub fn set_copied(&mut self, copied: Option<(u64, u64)>) {
        if let Some(loading) = &mut self.loading {
            loading.copied = copied;
        }
    }

    /// Items that have been read so far.
    pub fn arrived(&self) -> usize {
        let loading = self.loading.as_ref();
        loading.map_or(0, |loading| loading.progress.items())
    }

    /// Stays here instead of going elsewhere.
    pub fn stop_going(&mut self) {
        if self.destination().is_some() {
            self.stop_loading();
        }
    }

    pub fn stop_loading(&mut self) {
        self.loading = None;
        if !self.is_loaded {
            // It says so, and how to go on.
            self.waiting = Some(Waiting::Failed(ErrorKind::Cancelled.into()));
        }
    }

    /// Whether an automatic reload would not keep the computer busy.
    pub fn may_reload(&self) -> bool {
        let (when, duration) = self.read;
        when.elapsed() >= (duration * 10).max(Duration::from_millis(250))
    }

    pub fn poll(&mut self) -> Option<Arrival> {
        let result = self.loading.as_ref()?.task.poll()?;
        let mut loading = self.loading.take()?;
        self.read = (Instant::now(), loading.started.elapsed());
        let instead = None;
        let result = result.map_err(|error| Failure { error, instead });
        let listing = match result.and_then(|result| result) {
            Ok(listing) => listing,
            Err(Failure { error, instead }) => {
                if let (Step::To(index), Some(instead)) = (loading.step, instead) {
                    let (folder, name) = *instead;
                    self.replace_visited(index, folder, name);
                }
                // Somebody else may be writing the archive just now.
                let is_unfinished = matches!(
                    error.kind,
                    ErrorKind::Damaged | ErrorKind::Unsupported | ErrorKind::Other
                );
                if loading.is_quiet && is_unfinished && loading.to.file().is_some() {
                    return None;
                }
                return Some(Arrival::Failed(loading.to.clone(), error));
            }
        };
        self.is_loaded = true;
        self.waiting = None;
        self.space = listing.space;
        self.unreadable = loading.progress.unreadable();
        self.marked_size.take();
        let before = self.current_key();
        let select = loading.select.take();
        match loading.step {
            Step::Stay => {
                let exists: HashSet<_> = listing.items.iter().map(Item::key).collect();
                self.marked.retain(|key| exists.contains(&**key));
                self.folder_sizes.retain(|key, _| exists.contains(&**key));
                drop(exists);
                let position = self.cursor;
                self.entries = listing.items;
                self.arrange();
                match select {
                    Some(key) => self.select(&key),
                    // If the item is gone, the cursor stays at its height.
                    None => {
                        self.cursor = before.and_then(|key| self.find(&key)).unwrap_or(position);
                    }
                }
                self.clamp();
            }
            Step::New | Step::To(_) => {
                if let Some(visited) = self.history.get_mut(self.now) {
                    visited.cursor = before;
                }
                if let Step::To(index) = loading.step {
                    self.now = index;
                } else if self.history.is_empty()
                    || self.location != loading.to
                    || self.source != loading.source
                {
                    self.history.truncate(self.now + 1);
                    self.history.push(Visited {
                        location: loading.to.clone(),
                        source: loading.source.clone(),
                        cursor: None,
                    });
                    self.now = self.history.len() - 1;
                }
                if self.location != loading.to {
                    self.unmark_all();
                }
                self.location = loading.to.clone();
                self.source = loading.source.clone();
                // Another tab may have changed it in the meantime.
                (self.order, self.is_own_order) = self.order_for(&loading.to, &loading.source);
                self.entries = listing.items;
                let marked = std::mem::take(&mut loading.marked);
                let items = self.entries.iter();
                let items = items.filter(|item| marked.contains(&self.place(item).path));
                self.marked = items.map(|item| item.key().into_owned()).collect();
                self.folder_sizes.clear();
                self.filter.clear();
                (self.cursor, self.start) = (0, None);
                self.arrange();
                if let Some(key) = select {
                    self.select(&key);
                }
                self.reveal = true;
            }
        }
        Some(Arrival::Loaded)
    }

    /// Where to go instead of a folder that cannot be shown: the next one above
    /// that might still exist.
    pub fn refuge(&self, failed: &Location, error: &VfsError) -> Option<Location> {
        let is_gone = match error.kind {
            ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::Other => true,
            // What Windows says about a folder that is just being deleted.
            ErrorKind::PermissionDenied => self.is_loaded,
            // A new tab has to show something.
            _ => !self.is_loaded && failed.file().is_some(),
        };
        (is_gone && (self.is_fleeing || *failed == self.location))
            .then(|| failed.above())
            .flatten()
            .map(|(folder, _)| folder)
    }

    // Rows

    fn arrange(&mut self) {
        self.widest.take();
        let Order { column, descending } = self.order;
        sort::sort(&mut self.entries, column, descending);
        if column == Column::Size && !self.folder_sizes.is_empty() {
            let sizes = &self.folder_sizes;
            let folders = self.entries.iter().take_while(|e| e.kind.is_dir_like());
            let count = folders.count();
            self.entries[..count]
                .sort_by_key(|e| sizes.get(&*e.key()).copied().unwrap_or_default());
            if descending {
                self.entries[..count].reverse();
            }
        }
        let pattern = Pattern::new(&self.filter);
        self.visible = (0..self.entries.len())
            .filter(|&index| {
                let entry = &self.entries[index];
                (self.show_hidden || !entry.is_hidden())
                    && (self.filter.is_empty() || pattern.matches(&entry.name))
            })
            .collect();
    }

    /// Arranges the rows anew and keeps the cursor on its item.
    fn rearrange(&mut self) {
        let key = self.current_key();
        self.arrange();
        match key.and_then(|key| self.find(&key)) {
            Some(row) => self.cursor = row,
            // The first real match is what the user is looking for.
            None if !self.filter.is_empty() => self.cursor = self.parent_rows(),
            None => {}
        }
        self.clamp();
        self.reveal = true;
    }

    pub fn order(&self) -> Order {
        self.order
    }

    /// The order of a list, and whether the user chose it.
    fn order_for(&self, to: &Location, source: &Source) -> (Order, bool) {
        let is_mixed = source.is_mixed();
        let chosen = match !is_mixed && self.orders.keeps() {
            true => self.orders.of(to),
            false => {
                // Folders have nothing to sort by this column.
                let is_possible = is_mixed || self.order.column != Column::Folder;
                (self.is_own_order && is_possible).then_some(self.order)
            }
        };
        match chosen {
            Some(order) => (order, true),
            None => (self.orders.usual(), false),
        }
    }

    /// Whether the order belongs to the folder and not to this tab.
    fn shares_order(&self) -> bool {
        !self.is_mixed() && self.orders.keeps()
    }

    /// Sorts by a column, or in the other direction if it already is sorted by it.
    pub fn sort_by(&mut self, column: Column) {
        let descending = self.order.column == column && !self.order.descending;
        let order = Order { column, descending };
        if self.shares_order() {
            self.orders.remember(&self.location, order);
        }
        self.is_own_order = true;
        self.set_order(order);
    }

    /// Goes back to the usual order.
    pub fn unsort(&mut self) {
        if self.shares_order() {
            self.orders.forget(&self.location);
        }
        self.is_own_order = false;
        self.follow_orders();
    }

    fn set_order(&mut self, order: Order) {
        if order != self.order {
            self.order = order;
            self.rearrange();
        }
    }

    /// Takes over what became the order of this list elsewhere.
    pub fn follow_orders(&mut self) {
        let (order, is_own) = self.order_for(&self.location, &self.source);
        self.is_own_order = is_own;
        self.set_order(order);
    }

    pub fn view(&self) -> View {
        self.view
    }

    pub fn set_view(&mut self, view: View) {
        self.view = view;
        self.reveal = true;
    }

    /// Entries among which the longest name is, as far as that can be told
    /// without measuring all of them.
    pub fn widest(&self) -> impl Iterator<Item = &Item> {
        const CANDIDATES: usize = 24;
        let widest = self.widest.get_or_init(|| {
            // Letters of Asian scripts are twice as wide as Latin ones.
            let width = |text: &str| -> usize {
                let wide = |c: char| if c >= '\u{1100}' { 2 } else { 1 };
                text.chars().map(wide).sum()
            };
            let mut all: Vec<_> = self
                .visible
                .iter()
                .map(|&index| (width(&self.entries[index].name), index))
                .collect();
            if all.len() > CANDIDATES {
                all.select_nth_unstable_by(CANDIDATES, |a, b| b.cmp(a));
                all.truncate(CANDIDATES);
            }
            all.into_iter().map(|(_, index)| index).collect()
        });
        widest.iter().map(|&index| &self.entries[index])
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn set_filter(&mut self, filter: String) {
        if filter != self.filter {
            self.filter = filter;
            self.rearrange();
        }
    }

    pub fn set_show_hidden(&mut self, show: bool) {
        if show != self.show_hidden {
            self.show_hidden = show;
            self.rearrange();
        }
    }

    pub fn set_folder_size(&mut self, key: String, size: u64) {
        self.folder_sizes.insert(key, size);
        self.marked_size.take();
        if self.order.column == Column::Size {
            self.rearrange();
        }
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    /// Whether the files of all subfolders are shown.
    pub fn is_flat(&self) -> bool {
        self.source == Source::Below
    }

    /// Whether the items can be in different folders.
    pub fn is_mixed(&self) -> bool {
        self.source.is_mixed()
    }

    /// Whether other programs can see an item, or without one this folder. They know nothing
    /// about servers and archives.
    pub fn is_known_to_others(&self, item: Option<&Item>) -> bool {
        let fs = &self.location.fs;
        let place = item.map(|item| self.place(item).path);
        let place = place.as_ref().unwrap_or(&self.location.path);
        fs.native_path(place).is_some()
    }

    /// The folder that an item is in.
    pub fn holder(&self, item: &Item) -> Location {
        item.holder(&self.location)
    }

    pub fn place(&self, item: &Item) -> Location {
        self.holder(item).child(&item.name)
    }

    /// Everything that is in the same folder as a file, if that is in the list.
    pub fn folder_of(&self, file: &Location) -> Option<Vec<&Entry>> {
        if !Arc::ptr_eq(&self.location.fs, &file.fs) {
            return None;
        }
        let folder = file.path.parent()?;
        let is_there = |item: &&Item| self.holder(item).path == folder;
        let items: Vec<&Entry> = self
            .entries
            .iter()
            .filter(is_there)
            .map(|item| &**item)
            .collect();
        let name = file.path.name()?;
        items
            .iter()
            .any(|entry| entry.name == name)
            .then_some(items)
    }

    /// How the list tells an item from others, see [`Item::key`].
    fn key_of(&self, path: &VPath) -> String {
        let text = path.relative_to(&self.location.path);
        text.unwrap_or(path.as_str()).to_owned()
    }

    /// Items were renamed: what the list knew about the old paths is true for
    /// the new ones. In pairs of folders and what is in them, folders are last.
    pub fn follow(&mut self, moves: &[(VPath, VPath)], context: &Context) {
        let current = self.current_key();
        let current = current.map(|key| follow(self.location.path.resolve(&key), moves));
        self.source.follow(moves);
        if let Some(visited) = self.history.get_mut(self.now) {
            visited.source = self.source.clone();
        }
        self.load_again(current.map(|path| self.key_of(&path)), context);
    }

    /// Whether changes in a folder can concern this list.
    pub fn is_about(&self, folder: &Location) -> bool {
        *folder == self.location
            || self.is_mixed()
                && folder.path.starts_with(&self.location.path)
                && Location::new(folder.fs.clone(), self.location.path.clone()) == self.location
    }

    /// Whether there is a row that leads up.
    pub fn has_parent(&self) -> bool {
        // Tabs that wait have no rows at all.
        let is_below = !self.location.path.is_root() || self.location.file().is_some();
        !self.is_from_last_time() && (self.is_mixed() || is_below)
    }

    fn parent_rows(&self) -> usize {
        usize::from(self.has_parent())
    }

    pub fn row_count(&self) -> usize {
        self.parent_rows() + self.visible.len()
    }

    pub fn row(&self, index: usize) -> Option<Row<'_>> {
        match index.checked_sub(self.parent_rows()) {
            None => Some(Row::Parent),
            Some(index) => {
                let entry = *self.visible.get(index)?;
                Some(Row::Entry(&self.entries[entry]))
            }
        }
    }

    /// The row of an item.
    pub fn find(&self, key: &str) -> Option<usize> {
        let position = self
            .visible
            .iter()
            .position(|&index| self.entries[index].has_key(key))?;
        Some(position + self.parent_rows())
    }

    /// Everything in the list, shown or not.
    pub fn entries(&self) -> &[Item] {
        &self.entries
    }

    pub fn shown_count(&self) -> usize {
        self.visible.len()
    }

    pub fn shown(&self) -> impl Iterator<Item = &Item> {
        self.visible.iter().map(|&index| &self.entries[index])
    }

    // Cursor

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The item under the cursor, unless that is the way up.
    pub fn current(&self) -> Option<&Item> {
        match self.row(self.cursor)? {
            Row::Parent => None,
            Row::Entry(entry) => Some(entry),
        }
    }

    fn current_key(&self) -> Option<String> {
        self.current().map(|item| item.key().into_owned())
    }

    fn clamp(&mut self) {
        self.cursor = self.cursor.min(self.row_count().saturating_sub(1));
    }

    pub fn set_cursor(&mut self, row: usize) {
        self.cursor = row;
        self.start = None;
        self.clamp();
        self.reveal = true;
    }

    /// Moves the cursor to an item that the user chooses.
    fn choose(&mut self, row: usize) {
        self.set_cursor(row);
        self.start_here(true);
    }

    fn start_here(&mut self, is_choice: bool) {
        let key = self.current_key();
        self.start = Some(Start { key, is_choice });
    }

    pub fn select(&mut self, key: &str) {
        if let Some(row) = self.find(key) {
            self.set_cursor(row);
        }
    }

    /// Moves the cursor to an item if it is in the list.
    pub fn select_place(&mut self, place: &Location) {
        let is_here = Location::new(place.fs.clone(), self.location.path.clone()) == self.location;
        if is_here && place.path.starts_with(&self.location.path) {
            self.select(&self.key_of(&place.path));
        }
    }

    /// The files in the list to look at, beginning with the current one. There
    /// has to be one.
    pub fn series(&self) -> Series {
        let current = self.current();
        let is_current = |item: &Item| current.is_some_and(|current| std::ptr::eq(item, current));
        let files = self.shown().filter(|item| match item.kind {
            Kind::File | Kind::LinkToFile => true,
            // Reading from pipes waits for somebody to write into them.
            Kind::Other => is_current(item),
            Kind::Dir | Kind::LinkToDir => false,
        });
        let files: Vec<_> = files.collect();
        let at = files.iter().position(|item| is_current(item));
        let files = files.into_iter();
        let files = files.map(|item| (self.place(item), item.clone().into()));
        Series::new(files.collect(), at.unwrap_or(0))
    }

    /// Moves the cursor. `mark` gives all rows on the way the opposite of what
    /// the first one has.
    pub fn move_cursor(&mut self, to: usize, mark: bool) {
        let from = self.cursor;
        if !mark {
            return self.choose(to);
        }
        self.set_cursor(to);
        let to = self.cursor;
        // At the end of the list, the last row is on the way too.
        let rows = match from.cmp(&to) {
            std::cmp::Ordering::Less if to + 1 == self.row_count() && to - from > 1 => from..to + 1,
            std::cmp::Ordering::Less => from..to,
            std::cmp::Ordering::Greater => to + 1..from + 1,
            std::cmp::Ordering::Equal => from..from + 1,
        };
        let set = match self.row(from) {
            Some(Row::Entry(entry)) => !self.is_marked(entry),
            _ => true,
        };
        self.mark_rows(rows, set);
    }

    // Marks

    /// What a click on a row does to the cursor and the marks. `adds` keeps the marks of other
    /// items, and `is_range` is about all items since the last one.
    pub fn click(&mut self, row: usize, adds: bool, is_range: bool) {
        if is_range {
            return self.mark_range(row, adds);
        }
        if !adds {
            return self.press(row);
        }
        // Without marks, the chosen item is what everything is about, so it stays with the
        // new one.
        if self.marked.is_empty()
            && row != self.cursor
            && self.start.as_ref().is_some_and(|start| start.is_choice)
        {
            self.toggle_mark(self.cursor);
        }
        self.toggle_mark(row);
        self.set_cursor(row);
        self.start_here(false);
    }

    /// Chooses an item. If it is marked, it is about all marked ones.
    pub fn press(&mut self, row: usize) {
        let is_marked = match self.row(row) {
            Some(Row::Entry(entry)) => self.is_marked(entry),
            _ => false,
        };
        if !is_marked {
            self.unmark_all();
        }
        self.choose(row);
    }

    fn mark_range(&mut self, to: usize, adds: bool) {
        let start = self.start.take().unwrap_or_else(|| Start {
            key: self.current_key(),
            is_choice: false,
        });
        let from = match &start.key {
            Some(key) => self.find(key).unwrap_or(self.cursor),
            None if self.has_parent() => 0,
            None => self.cursor,
        };
        if !adds {
            self.unmark_all();
        }
        self.mark_rows(from.min(to)..from.max(to) + 1, true);
        self.set_cursor(to);
        // The next range begins at the same item.
        self.start = Some(Start {
            is_choice: false,
            ..start
        });
    }

    pub fn is_marked(&self, item: &Item) -> bool {
        self.marked.contains(&*item.key())
    }

    /// Whether the user has chosen the item of a row, and nothing else. The cursor alone does
    /// not say that, since it is always somewhere.
    pub fn is_only_choice(&self, row: usize) -> bool {
        let Some(Row::Entry(item)) = self.row(row) else {
            return false;
        };
        match (&self.start, self.marked.len()) {
            (Some(start), 0) => {
                let is_here = start.key.as_ref().is_some_and(|key| *key == item.key());
                row == self.cursor && start.is_choice && is_here
            }
            (_, 1) => self.is_marked(item),
            _ => false,
        }
    }

    /// Whether names can change here, as far as it is known.
    pub fn can_rename(&self) -> bool {
        self.location.fs.caps().has(Caps::WRITE)
    }

    pub fn marked_count(&self) -> usize {
        self.marked.len()
    }

    pub fn mark_rows(&mut self, rows: impl Iterator<Item = usize>, set: bool) {
        for row in rows {
            if let Some(Row::Entry(entry)) = self.row(row) {
                let key = entry.key().into_owned();
                self.set_marked(key, set);
            }
        }
    }

    fn set_marked(&mut self, key: String, set: bool) {
        self.marked_size.take();
        if set {
            self.marked.insert(key);
        } else {
            self.marked.remove(&key);
        }
    }

    pub fn toggle_mark(&mut self, row: usize) {
        if let Some(Row::Entry(entry)) = self.row(row) {
            let set = !self.is_marked(entry);
            self.mark_rows(row..row + 1, set);
        }
    }

    pub fn mark_all(&mut self) {
        let keys = self.shown().map(|item| item.key().into_owned());
        self.set_marks(keys.collect());
    }

    /// Marks all files and no folders.
    pub fn mark_files(&mut self) {
        let files = self.shown().filter(|item| !item.kind.is_dir_like());
        let keys = files.map(|item| item.key().into_owned());
        self.set_marks(keys.collect());
    }

    pub fn unmark_all(&mut self) {
        if !self.marked.is_empty() {
            let marked = std::mem::take(&mut self.marked);
            self.before = Some((self.location.clone(), marked));
        }
        self.set_marks(HashSet::new());
    }

    /// Marks again what was marked before in this folder, as far as it is still there. Once
    /// more, and everything is as it was.
    pub fn restore_marks(&mut self) {
        let is_here = |before: &mut (Location, _)| before.0 == self.location;
        let Some((_, keys)) = self.before.take_if(is_here) else {
            return;
        };
        self.unmark_all();
        let there = self.shown().map(|item| item.key().into_owned());
        self.set_marks(there.filter(|key| keys.contains(key)).collect());
    }

    /// Marks all files with the extension of the one under the cursor, or all folders.
    pub fn mark_alike(&mut self, set: bool) {
        let kind = |item: &Item| {
            let extension = item.split_name().1.to_lowercase();
            (item.kind.is_dir_like(), extension)
        };
        let Some(wanted) = self.current().map(kind) else {
            return;
        };
        let alike = self.shown().filter(|item| kind(item) == wanted);
        let keys: Vec<_> = alike.map(|item| item.key().into_owned()).collect();
        for key in keys {
            self.set_marked(key, set);
        }
    }

    pub fn invert_marks(&mut self) {
        let others = self.shown().filter(|item| !self.is_marked(item));
        self.set_marks(others.map(|item| item.key().into_owned()).collect());
    }

    /// The same for files. Folders keep what they have.
    pub fn invert_marks_of_files(&mut self) {
        let marked = self.shown().filter(|item| {
            let is_folder = item.kind.is_dir_like();
            self.is_marked(item) == is_folder
        });
        self.set_marks(marked.map(|item| item.key().into_owned()).collect());
    }

    pub fn mark_pattern(&mut self, pattern: &Pattern, set: bool) {
        let keys: Vec<_> = self
            .shown()
            .filter(|item| pattern.matches(&item.name))
            .map(|item| item.key().into_owned())
            .collect();
        for key in keys {
            self.set_marked(key, set);
        }
    }

    /// Marks the items with these keys and no others.
    pub fn set_marks(&mut self, keys: HashSet<String>) {
        self.marked = keys;
        self.marked_size.take();
    }

    /// What the next operation is about: the marked items or else the one under
    /// the cursor.
    pub fn chosen(&self) -> Vec<&Item> {
        if self.marked.is_empty() {
            return self.current().into_iter().collect();
        }
        // Marked items stay chosen when a filter hides them.
        self.entries
            .iter()
            .filter(|item| self.is_marked(item))
            .collect()
    }

    /// The same as paths. What is in a chosen folder goes with it.
    pub fn chosen_paths(&self) -> Vec<VPath> {
        let chosen = self.chosen().into_iter();
        let mut paths: Vec<_> = chosen.map(|item| self.place(item).path).collect();
        if self.is_mixed() {
            let all: HashSet<_> = paths.iter().cloned().collect();
            paths.retain(|path| {
                let mut above = std::iter::successors(path.parent(), VPath::parent);
                !above.any(|folder| all.contains(&folder))
            });
        }
        paths
    }

    /// Size of an item, if it is known.
    pub fn size_of(&self, item: &Item) -> Option<u64> {
        if item.kind.is_dir_like() {
            self.folder_sizes.get(&*item.key()).copied()
        } else {
            Some(item.size)
        }
    }

    pub fn marked_size(&self) -> u64 {
        *self.marked_size.get_or_init(|| {
            self.entries
                .iter()
                .filter(|item| self.is_marked(item))
                .filter_map(|item| self.size_of(item))
                .sum()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::LocalFs;
    use std::{fs, path::Path};

    fn arrive(tab: &mut Tab) -> Arrival {
        for _ in 0..1000 {
            if let Some(arrival) = tab.poll() {
                return arrival;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("nothing loaded");
    }

    fn open(folder: &Path) -> Tab {
        let location = Location::new(Arc::new(LocalFs), LocalFs::from_native(folder));
        let mut tab = Tab::new(location, false, &Orders::default(), &Context::default());
        assert!(matches!(arrive(&mut tab), Arrival::Loaded));
        tab
    }

    fn names(tab: &Tab) -> Vec<&str> {
        tab.shown().map(|entry| entry.name.as_str()).collect()
    }

    fn sample() -> (tempfile::TempDir, Tab) {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir_all(folder.path().join("sub/inner")).unwrap();
        for name in ["a.txt", "b.jpg", "c.txt"] {
            fs::write(folder.path().join(name), name).unwrap();
        }
        let mut hidden = fs::File::options();
        hidden.write(true).create(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::attributes(&mut hidden, 2);
        hidden.open(folder.path().join(".hidden")).unwrap();
        let tab = open(folder.path());
        (folder, tab)
    }

    #[test]
    fn a_file_system_is_let_go() {
        let folder = tempfile::tempdir().unwrap();
        let context = Context::default();
        let home = crate::pane::local(LocalFs::from_native(folder.path()));
        std::fs::create_dir(folder.path().join("sub")).unwrap();
        let mut tab = Tab::new(home.child("sub"), false, &Orders::default(), &context);
        arrive(&mut tab);
        let server: Arc<dyn Vfs> = Arc::new(LocalFs);
        for path in [home.path.clone(), home.path.child("sub")] {
            let place = Location::new(server.clone(), path);
            tab.go(place, None, &context);
            arrive(&mut tab);
        }
        tab.go_up(&context);
        assert!(Arc::strong_count(&server) > 1);
        tab.forget(&server, home.clone(), &context);
        arrive(&mut tab);
        // The list that nobody needs any more may still be on its way.
        let start = std::time::Instant::now();
        while Arc::strong_count(&server) > 1 {
            assert!(start.elapsed().as_secs() < 10, "still in use");
            std::thread::yield_now();
        }
        assert_eq!(names(&tab), ["sub"]);
        assert!(tab.can_go_back() && !tab.can_go_forward());
        tab.back(&context);
        arrive(&mut tab);
        assert_eq!(tab.location.path, home.path.child("sub"));
        // Nothing changes for a tab that was never there.
        tab.forget(&server, home, &context);
        assert!(!tab.is_loading() && tab.can_go_forward());
    }

    #[test]
    fn history_remembers_the_cursor() {
        let (_folder, mut tab) = sample();
        let context = Context::default();
        let start = tab.location.clone();
        tab.select("sub");
        tab.go(start.child("sub"), None, &context);
        arrive(&mut tab);
        assert_eq!(names(&tab), ["inner"]);
        assert!(tab.can_go_back() && !tab.can_go_forward());

        tab.back(&context);
        arrive(&mut tab);
        assert!(tab.location == start);
        assert_eq!(tab.current().unwrap().name, "sub");
        assert!(!tab.can_go_back() && tab.can_go_forward());

        tab.forward(&context);
        arrive(&mut tab);
        tab.go_up(&context);
        arrive(&mut tab);
        assert!(tab.location == start);
        assert_eq!(tab.current().unwrap().name, "sub");
        assert!(!tab.can_go_forward(), "a new way replaces the old one");
    }

    #[test]
    fn a_reload_keeps_cursor_and_marks() {
        let (folder, mut tab) = sample();
        let context = Context::default();
        tab.select("b.jpg");
        tab.mark_all();
        fs::remove_file(folder.path().join("a.txt")).unwrap();
        fs::write(folder.path().join("0.txt"), "").unwrap();
        tab.reload(&context);
        arrive(&mut tab);
        assert_eq!(names(&tab), ["sub", "0.txt", "b.jpg", "c.txt"]);
        assert_eq!(tab.current().unwrap().name, "b.jpg");
        assert_eq!(tab.marked_count(), 3);

        fs::remove_file(folder.path().join("b.jpg")).unwrap();
        tab.reload(&context);
        arrive(&mut tab);
        assert_eq!(tab.current().unwrap().name, "c.txt", "same height");
    }

    #[test]
    fn filters_hide_rows() {
        let (_folder, mut tab) = sample();
        assert_eq!(names(&tab), ["sub", "a.txt", "b.jpg", "c.txt"]);
        tab.set_show_hidden(true);
        assert_eq!(names(&tab), ["sub", ".hidden", "a.txt", "b.jpg", "c.txt"]);
        tab.set_filter("*.txt".into());
        assert_eq!(names(&tab), ["a.txt", "c.txt"]);
        assert_eq!(tab.current().unwrap().name, "a.txt");
        tab.set_filter("C".into());
        assert_eq!(names(&tab), ["c.txt"]);
    }

    #[test]
    fn marks_follow_the_cursor() {
        let (_folder, mut tab) = sample();
        assert_eq!(tab.row(0), Some(Row::Parent));
        assert!(tab.chosen().is_empty());
        tab.move_cursor(1, false);
        tab.move_cursor(3, true);
        let chosen: Vec<_> = tab.chosen().iter().map(|e| e.name.clone()).collect();
        assert_eq!(chosen, ["sub", "a.txt"]);
        tab.move_cursor(1, true);
        assert_eq!(tab.marked_count(), 3, "b.jpg was not marked");
        tab.invert_marks();
        assert_eq!(tab.chosen()[0].name, "c.txt");
        tab.mark_pattern(&Pattern::new("*.jpg"), true);
        assert_eq!(tab.marked_size(), 10);
        tab.unmark_all();
        tab.move_cursor(usize::MAX, false);
        assert_eq!(tab.chosen()[0].name, "c.txt");
    }

    /// The names of the marked items in their order, with a star for the cursor.
    fn marks(tab: &Tab) -> String {
        let row = |index| match tab.row(index) {
            Some(Row::Entry(item)) => (item.name.as_str(), tab.is_marked(item)),
            _ => ("..", false),
        };
        let rows = (0..tab.row_count()).filter_map(|index| {
            let (name, is_marked) = row(index);
            let is_cursor = index == tab.cursor();
            let star = if is_cursor { "*" } else { "" };
            let open = if is_marked { "" } else { "-" };
            (is_cursor || is_marked).then(|| format!("{open}{star}{name}"))
        });
        rows.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn clicks_choose_and_mark() {
        /// Whether Ctrl and Shift are held.
        type Held = (bool, bool);
        const PLAIN: Held = (false, false);
        const CTRL: Held = (true, false);
        const SHIFT: Held = (false, true);
        const BOTH: Held = (true, true);
        let folder = tempfile::tempdir().unwrap();
        for name in ["a", "b", "c", "d", "e", "f"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        // A row and what is marked after the click. The row above is the first one.
        type Click = (usize, Held, &'static str);
        let cases: &[&[Click]] = &[
            // Another item loses the marks, a marked one does not.
            &[
                (1, PLAIN, "-*a"),
                (3, CTRL, "a *c"),
                (1, PLAIN, "*a c"),
                (3, PLAIN, "a *c"),
                (4, PLAIN, "-*d"),
                (0, PLAIN, "-*.."),
                // The row above is not marked with others.
                (2, CTRL, "*b"),
                (0, PLAIN, "-*.."),
            ],
            // Nobody went to the item under the cursor.
            &[(3, CTRL, "*c")],
            // What was unmarked does not come back.
            &[
                (1, PLAIN, "-*a"),
                (1, CTRL, "*a"),
                (1, CTRL, "-*a"),
                (2, CTRL, "*b"),
            ],
            // Ranges begin at the same item and take the place of other marks.
            &[
                (2, PLAIN, "-*b"),
                (5, SHIFT, "b c d *e"),
                (3, SHIFT, "b *c"),
                (1, SHIFT, "*a b"),
                (5, CTRL, "a b *e"),
                (6, BOTH, "a b e *f"),
                (3, SHIFT, "*c d e"),
            ],
            // Without a beginning, they begin at the cursor.
            &[(2, SHIFT, "a *b"), (3, SHIFT, "a b *c"), (0, SHIFT, "-*..")],
        ];
        for clicks in cases {
            let mut tab = open(folder.path());
            for (index, &(row, (adds, is_range), expected)) in clicks.iter().enumerate() {
                tab.click(row, adds, is_range);
                assert_eq!(marks(&tab), expected, "click {index} of {clicks:?}");
            }
        }
    }

    #[test]
    fn only_the_user_chooses() {
        let (_folder, mut tab) = sample();
        let choice = |tab: &Tab| {
            let rows = (0..tab.row_count()).filter(|&row| tab.is_only_choice(row));
            rows.map(|row| row.to_string()).collect::<String>()
        };
        // The row above can be chosen, but is no item.
        tab.click(0, false, false);
        assert_eq!(choice(&tab), "");
        tab.click(1, false, false);
        assert_eq!(choice(&tab), "1");
        tab.move_cursor(2, false);
        assert_eq!(choice(&tab), "2");
        // Something else moves the cursor.
        tab.set_cursor(1);
        assert_eq!(choice(&tab), "");
        tab.click(1, true, false);
        assert_eq!(choice(&tab), "1", "it is marked");
        tab.click(2, true, false);
        assert_eq!(choice(&tab), "", "it is not the only one");
        tab.unmark_all();
        assert_eq!(choice(&tab), "");
    }

    #[test]
    fn ranges_begin_at_an_item_and_not_at_a_row() {
        let folder = tempfile::tempdir().unwrap();
        for (name, size) in [("a", 3), ("b", 1), ("c", 2), ("d", 4)] {
            fs::write(folder.path().join(name), "x".repeat(size)).unwrap();
        }
        let mut tab = open(folder.path());
        tab.click(2, false, false);
        tab.sort_by(Column::Size);
        // Now b c a d.
        tab.click(3, false, true);
        assert_eq!(marks(&tab), "b c *a");
        // The keyboard goes somewhere else.
        tab.move_cursor(4, false);
        tab.click(3, false, true);
        assert_eq!(marks(&tab), "*a d");
        // Marked by nobody, and then hidden.
        tab.unmark_all();
        tab.click(1, false, false);
        tab.set_filter("[!b]".into());
        tab.click(2, true, false);
        assert!(!marks(&tab).contains('b'), "{}", marks(&tab));
        // `/` brings back what a click unmarked.
        tab.set_filter(String::new());
        tab.click(1, false, false);
        tab.click(2, true, false);
        tab.click(4, false, false);
        assert_eq!(marks(&tab), "-*d");
        tab.restore_marks();
        assert_eq!(marks(&tab), "b c -*d");
    }

    #[test]
    fn files_are_marked_without_folders() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("dir")).unwrap();
        fs::create_dir(folder.path().join("other")).unwrap();
        for name in ["a", "b", "c"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        #[cfg(unix)]
        for (name, to) in [("la", "a"), ("ldir", "dir")] {
            std::os::unix::fs::symlink(to, folder.path().join(name)).unwrap();
        }
        let link = |text: &str| {
            let text = if cfg!(unix) { text } else { "" };
            text.to_owned()
        };
        let names = |tab: &Tab| {
            let marked = tab.shown().filter(|item| tab.is_marked(item));
            let mut names: Vec<_> = marked.map(|item| item.name.clone()).collect();
            names.sort();
            names.join(" ")
        };
        let mut tab = open(folder.path());
        let mark = |tab: &mut Tab, name: &str| {
            let row = tab.find(name).unwrap();
            tab.toggle_mark(row);
        };

        mark(&mut tab, "dir");
        mark(&mut tab, "b");
        tab.invert_marks_of_files();
        assert_eq!(names(&tab), format!("a c dir{}", link(" la")));
        tab.mark_files();
        assert_eq!(names(&tab), format!("a b c{}", link(" la")));
        tab.invert_marks_of_files();
        assert_eq!(names(&tab), "");
        // Only what can be seen
        tab.set_filter("[a-b]".into());
        tab.mark_files();
        tab.set_filter(String::new());
        assert!(!names(&tab).contains('c'), "{}", names(&tab));
    }

    #[test]
    fn items_of_a_kind_are_marked() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.TXT", "c.txt.gz", "d", "txt"] {
            fs::write(folder.path().join(name), name).unwrap();
        }
        fs::create_dir(folder.path().join("e.txt")).unwrap();
        let mut tab = open(folder.path());
        let chosen = |tab: &Tab| {
            let names = tab.chosen().into_iter().map(|item| item.name.clone());
            names.collect::<Vec<_>>()
        };
        tab.select("b.TXT");
        tab.mark_alike(true);
        assert_eq!(chosen(&tab), ["a.txt", "b.TXT"]);
        tab.select("d");
        tab.mark_alike(true);
        assert_eq!(chosen(&tab), ["a.txt", "b.TXT", "d", "txt"]);
        tab.select("a.txt");
        tab.mark_alike(false);
        assert_eq!(chosen(&tab), ["d", "txt"]);
        tab.unmark_all();
        tab.select("e.txt");
        tab.mark_alike(true);
        tab.select("d");
        assert_eq!(chosen(&tab), ["e.txt"]);
    }

    #[test]
    fn marks_come_back() {
        let (folder, mut tab) = sample();
        let context = Context::default();
        tab.restore_marks();
        assert_eq!(tab.marked_count(), 0);
        tab.mark_pattern(&Pattern::new("*.txt"), true);
        tab.unmark_all();
        tab.unmark_all();
        fs::remove_file(folder.path().join("a.txt")).unwrap();
        tab.reload(&context);
        arrive(&mut tab);
        tab.restore_marks();
        assert_eq!(tab.marked_count(), 1, "one is not there any more");
        // Both change places.
        tab.unmark_all();
        tab.mark_pattern(&Pattern::new("*.jpg"), true);
        for name in ["c.txt", "b.jpg", "c.txt"] {
            tab.restore_marks();
            assert_eq!(tab.chosen()[0].name, name);
        }
        // Also after a look at another folder, but not there.
        let here = tab.location.clone();
        fs::write(folder.path().join("sub/c.txt"), "").unwrap();
        tab.go(here.child("sub"), None, &context);
        arrive(&mut tab);
        tab.restore_marks();
        assert_eq!(tab.marked_count(), 0);
        tab.go(here, None, &context);
        arrive(&mut tab);
        assert_eq!(tab.marked_count(), 0);
        tab.restore_marks();
        assert_eq!(tab.chosen()[0].name, "c.txt");
        assert_eq!(tab.marked_count(), 1);
    }

    #[test]
    fn marks_do_not_move_to_another_file_system() {
        let (_folder, mut tab) = sample();
        tab.mark_all();
        assert_eq!(tab.marked_count(), 4);
        // The home folder has files with the same names.
        let server = tab.location.fs.clone();
        let home = crate::pane::local(tab.location.path.clone());
        tab.forget(&server, home, &Context::default());
        arrive(&mut tab);
        assert_eq!(names(&tab).len(), 4);
        assert_eq!(tab.marked_count(), 0);
    }

    #[test]
    fn the_size_of_marked_items_is_always_right() {
        let (folder, mut tab) = sample();
        assert_eq!(tab.marked_size(), 0);
        tab.mark_all();
        assert_eq!(tab.marked_size(), 15);
        tab.set_folder_size("sub".into(), 100);
        assert_eq!(tab.marked_size(), 115);
        tab.toggle_mark(tab.find("a.txt").unwrap());
        assert_eq!(tab.marked_size(), 110);
        tab.invert_marks();
        assert_eq!(tab.marked_size(), 5);
        fs::write(folder.path().join("a.txt"), "longer than before").unwrap();
        tab.reload(&Context::default());
        arrive(&mut tab);
        assert_eq!(tab.marked_size(), 18);
        tab.unmark_all();
        assert_eq!(tab.marked_size(), 0);
    }

    /// A list of items from many folders, some of which have the same name.
    fn mixed() -> (tempfile::TempDir, Tab) {
        let folder = tempfile::tempdir().unwrap();
        for (name, size) in [
            ("one/a.txt", 3),
            ("one/deep/a.txt", 1),
            ("two/a.txt", 2),
            ("two/b.jpg", 9),
            ("a.txt", 4),
            ("not found", 1),
        ] {
            let path = folder.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x".repeat(size)).unwrap();
        }
        let mut tab = open(folder.path());
        let paths = ["one", "one/a.txt", "one/deep/a.txt", "two/a.txt"];
        let paths = paths.into_iter().chain(["two/b.jpg", "a.txt"]);
        let paths = paths.map(|path| tab.location.path.resolve(path)).collect();
        let source = Source::Places(Arc::new(paths));
        tab.show(tab.location.clone(), source, None, &Context::default());
        arrive(&mut tab);
        (folder, tab)
    }

    fn keys(tab: &Tab) -> String {
        let keys: Vec<_> = tab.shown().map(Item::key).collect();
        keys.join(" ")
    }

    #[test]
    fn items_of_many_folders_are_sorted_and_filtered() {
        let (_folder, mut tab) = mixed();
        assert_eq!(tab.row(0), Some(Row::Parent));
        let by_name = "one a.txt one/a.txt one/deep/a.txt two/a.txt two/b.jpg";
        assert_eq!(keys(&tab), by_name);
        tab.select("one/a.txt");
        tab.sort_by(Column::Size);
        let by_size = "one one/deep/a.txt two/a.txt one/a.txt a.txt two/b.jpg";
        assert_eq!(keys(&tab), by_size);
        assert_eq!(tab.current().unwrap().key(), "one/a.txt", "keeps its item");
        tab.sort_by(Column::Folder);
        let by_folder = "one a.txt one/a.txt one/deep/a.txt two/a.txt two/b.jpg";
        assert_eq!(keys(&tab), by_folder);
        tab.sort_by(Column::Folder);
        let backwards = "one two/b.jpg two/a.txt one/deep/a.txt one/a.txt a.txt";
        assert_eq!(keys(&tab), backwards);
        tab.set_filter("*.jpg".into());
        assert_eq!(keys(&tab), "two/b.jpg");
    }

    #[test]
    fn marks_tell_items_with_the_same_name_apart() {
        let (folder, mut tab) = mixed();
        tab.select("one/a.txt");
        tab.toggle_mark(tab.cursor());
        assert_eq!(tab.marked_size(), 3);
        tab.invert_marks();
        assert_eq!((tab.marked_count(), tab.marked_size()), (5, 16));
        tab.mark_pattern(&Pattern::new("a.*"), false);
        let paths = |tab: &Tab| {
            let paths = tab.chosen_paths().into_iter();
            let relative = |path: VPath| path.relative_to(&tab.location.path).map(str::to_owned);
            paths.filter_map(relative).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(paths(&tab), "one two/b.jpg");
        tab.mark_all();
        assert_eq!(
            paths(&tab),
            "one a.txt two/a.txt two/b.jpg",
            "what is in a chosen folder goes with it"
        );
        fs::remove_file(folder.path().join("two/a.txt")).unwrap();
        tab.reload(&Context::default());
        arrive(&mut tab);
        assert_eq!(tab.marked_count(), 5);
        assert!(!keys(&tab).contains("two/a.txt"));
    }

    #[test]
    fn mixed_lists_are_places_to_come_back_to() {
        let (_folder, mut tab) = mixed();
        let context = Context::default();
        let all = keys(&tab);
        tab.select("one/deep/a.txt");
        tab.sort_by(Column::Folder);
        tab.go_up(&context);
        arrive(&mut tab);
        assert_eq!(names(&tab), ["one", "two", "a.txt", "not found"]);
        assert_eq!(tab.order(), Order::default(), "folders are all the same");
        tab.back(&context);
        arrive(&mut tab);
        assert_eq!(keys(&tab), all);
        assert_eq!(tab.current().unwrap().key(), "one/deep/a.txt");
        let mut copy = tab.duplicate(&context);
        arrive(&mut copy);
        assert_eq!(keys(&copy), all);
        assert_eq!(copy.current().unwrap().key(), "one/deep/a.txt");
    }

    #[test]
    fn mixed_lists_follow_renamed_items() {
        let (folder, mut tab) = mixed();
        let context = Context::default();
        let start = tab.location.path.clone();
        tab.select("one/deep/a.txt");
        for (from, to) in [("one/deep/a.txt", "one/deep/z.txt"), ("one", "new")] {
            fs::rename(folder.path().join(from), folder.path().join(to)).unwrap();
        }
        let moves = [
            (
                start.resolve("one/deep/a.txt"),
                start.resolve("one/deep/z.txt"),
            ),
            (start.child("one"), start.child("new")),
        ];
        tab.follow(&moves, &context);
        arrive(&mut tab);
        let renamed = "new a.txt new/a.txt two/a.txt two/b.jpg new/deep/z.txt";
        assert_eq!(keys(&tab), renamed);
        assert_eq!(tab.current().unwrap().key(), "new/deep/z.txt");
        tab.go_up(&context);
        arrive(&mut tab);
        tab.back(&context);
        arrive(&mut tab);
        assert_eq!(keys(&tab), renamed);
    }

    #[test]
    fn a_lost_folder_leads_to_its_parent() {
        let (folder, mut tab) = sample();
        let context = Context::default();
        tab.go(tab.location.child("sub"), None, &context);
        arrive(&mut tab);
        fs::remove_dir_all(folder.path().join("sub")).unwrap();
        tab.reload(&context);
        let Arrival::Failed(location, error) = arrive(&mut tab) else {
            panic!("the folder is gone");
        };
        let refuge = tab.refuge(&location, &error).unwrap();
        assert_eq!(refuge.path, LocalFs::from_native(folder.path()));
        // Somewhere else, the user stays where they are.
        let elsewhere = location.child("nowhere");
        assert!(tab.refuge(&elsewhere, &error).is_none());
    }
}
