//! Finding out what has to be done so that two folders have the same contents,
//! including everything in them.
//!
//! A [`Comparison`] looks at both sides in the background and ends with a [`Plan`]. Nothing
//! is changed until the user has seen the plan and [`crate::jobs::Action::Sync`] carries
//! it out.

use crate::{
    Location,
    compare::newer,
    location::keeps_links,
    online::{Consent, Missing},
    pattern::Pattern,
    streams::is_same,
};
use ferro_memory::{Doing, doing};
use ferro_vfs::*;
use std::{
    collections::HashMap,
    ops::{Index, IndexMut, Range},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub const BOTH: [Side; 2] = [Side::Left, Side::Right];

    pub fn other(self) -> Self {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }
}

/// Something that there is one of for each side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pair<T> {
    pub left: T,
    pub right: T,
}

impl<T> Pair<T> {
    pub fn new(left: T, right: T) -> Self {
        Self { left, right }
    }

    /// Asks for each side.
    pub fn of(mut get: impl FnMut(Side) -> T) -> Self {
        Self::new(get(Side::Left), get(Side::Right))
    }
}

impl<T> Index<Side> for Pair<T> {
    type Output = T;
    fn index(&self, side: Side) -> &T {
        match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        }
    }
}

impl<T> IndexMut<Side> for Pair<T> {
    fn index_mut(&mut self, side: Side) -> &mut T {
        match side {
            Side::Left => &mut self.left,
            Side::Right => &mut self.right,
        }
    }
}

/// What to compare, and how.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    /// Reads files that have the same size on both sides. Otherwise they are the same if
    /// their times are.
    pub by_content: bool,
    /// Which files to look at. What this excludes counts for folders as well.
    pub names: Pattern,
    pub hidden: bool,
}

/// How the sides differ in one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relation {
    Same,
    /// It is on this side only.
    Only(Side),
    /// The one on this side was changed later.
    Newer(Side),
    /// Nobody can tell which one was changed later.
    Different,
    /// This is a file on one side and a folder on the other.
    Clash,
    /// This cannot be read, or was not, because it is only online.
    Unknown(VfsError),
}

/// What will happen to one item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Step {
    #[default]
    Nothing,
    /// Copies it to this side.
    Copy(Side),
    /// Deletes it on this side.
    Delete(Side),
}

/// Which way everything goes, unless the user decides otherwise for some of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Whatever is newer or missing goes to the other side.
    #[default]
    Both,
    /// Whatever is newer or missing goes to this side. Nothing else changes.
    Update(Side),
    /// This side becomes like the other one. What the other one does not have is deleted.
    Mirror(Side),
}

/// One file, link or folder. Folders that are on both sides are only here if there is
/// something to tell about them.
#[derive(Debug, Clone)]
pub struct Item {
    /// Where this is, or would be. The names can differ in case.
    pub paths: Pair<VPath>,
    pub entries: Pair<Option<Entry>>,
    pub relation: Relation,
    pub step: Step,
    /// The index of the folder that this is in, if that is an item as well.
    pub(crate) folder: Option<usize>,
    /// How many of the items after this one are in it.
    inside: usize,
    /// Whether these are all there is in this folder. Something may have been left out.
    is_whole: bool,
}

impl Item {
    pub fn is_folder(&self) -> bool {
        let mut entries = Side::BOTH.iter().filter_map(|&s| self.entries[s].as_ref());
        entries.any(|entry| entry.kind == Kind::Dir)
    }

    /// Bytes that a step has to copy.
    pub fn bytes(&self) -> u64 {
        self.source().map_or(0, |entry| entry.size)
    }

    /// The file that a step copies.
    fn source(&self) -> Option<&Entry> {
        let from = match self.step {
            Step::Copy(to) => self.entries[to.other()].as_ref(),
            _ => None,
        };
        from.filter(|entry| entry.kind == Kind::File)
    }

    /// How much has to be fetched to read the file on both sides.
    fn missing(&self) -> Missing {
        let entries = Side::BOTH.iter().filter_map(|&s| self.entries[s].as_ref());
        entries.collect()
    }
}

/// Everything that was compared, and what to do about it. What is in a folder follows the
/// folder.
#[derive(Debug, Clone)]
pub struct Plan {
    /// The two folders.
    pub places: Pair<Location>,
    items: Vec<Item>,
    /// How many files and folders were not compared.
    pub left_out: u64,
}

impl Plan {
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn is_writable(&self, side: Side) -> bool {
        self.places[side].fs.caps().has(Caps::WRITE)
    }

    /// The items in a folder, given by its index.
    pub fn inside(&self, index: usize) -> Range<usize> {
        index + 1..index + 1 + self.items[index].inside
    }

    /// Decides about all items.
    pub fn suggest(&mut self, mode: Mode) {
        // Backwards, so that the contents of a folder come before the folder.
        for index in (0..self.items.len()).rev() {
            let mut step = suggestion(&self.items[index], mode);
            let is_possible = match step {
                Step::Nothing => true,
                Step::Copy(side) => self.is_writable(side),
                Step::Delete(side) => self.is_writable(side) && self.can_delete(index, side),
            };
            if !is_possible {
                step = Step::Nothing;
            }
            self.items[index].step = step;
        }
    }

    /// Whether nothing of a folder stays, so that the folder can go as well.
    fn can_delete(&self, index: usize, side: Side) -> bool {
        self.items[index].is_whole
            && self.items[self.inside(index)]
                .iter()
                .all(|item| item.step == Step::Delete(side))
    }

    /// What the user can choose for an item.
    pub fn choices(&self, index: usize) -> Vec<Step> {
        let item = &self.items[index];
        let mut steps = vec![Step::Nothing];
        let copies = match item.relation {
            Relation::Only(side) => &[side.other()][..],
            Relation::Newer(_) | Relation::Different => &Side::BOTH,
            Relation::Same | Relation::Clash | Relation::Unknown(_) => &[],
        };
        steps.extend(copies.iter().map(|&side| Step::Copy(side)));
        if let Relation::Only(side) = item.relation
            && item.is_whole
        {
            steps.push(Step::Delete(side));
        }
        steps.retain(|step| match step {
            Step::Nothing => true,
            Step::Copy(side) | Step::Delete(side) => self.is_writable(*side),
        });
        steps
    }

    /// Decides about an item, and everything in it. Returns whether that is possible.
    ///
    /// The folders around it follow where they have to: a copy needs a folder to be in, and
    /// a folder cannot go while something in it stays.
    pub fn set(&mut self, index: usize, step: Step) -> bool {
        if !self.choices(index).contains(&step) {
            return false;
        }
        for inner in std::iter::once(index).chain(self.inside(index)) {
            if self.choices(inner).contains(&step) {
                self.items[inner].step = step;
            }
        }
        let mut outer = self.items[index].folder;
        while let Some(index) = outer {
            let folder = &mut self.items[index];
            match (step, folder.step) {
                (Step::Copy(_), _) | (Step::Nothing, Step::Delete(_)) => folder.step = step,
                _ => {}
            }
            outer = folder.folder;
        }
        true
    }

    /// What there is to do.
    pub fn totals(&self) -> Totals {
        let mut totals = Totals::default();
        for item in &self.items {
            match item.step {
                Step::Nothing => {}
                Step::Copy(side) => {
                    let copies = &mut totals.copies[side];
                    copies.items += 1;
                    copies.bytes += item.bytes();
                    if item.entries[side].is_some() {
                        totals.replaced[side] += 1;
                    }
                    totals.missing[side] += item.source().into_iter().collect();
                }
                Step::Delete(side) => totals.deleted[side] += 1,
            }
        }
        totals
    }
}

/// How much a [`Plan`] changes on each side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Totals {
    pub copies: Pair<Amount>,
    /// How many of the copies take the place of something.
    pub replaced: Pair<u64>,
    /// The files that are only online, and have to be fetched to be copied to this side.
    pub missing: Pair<Missing>,
    pub deleted: Pair<u64>,
}

impl Totals {
    pub fn is_nothing(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Amount {
    pub items: u64,
    pub bytes: u64,
}

fn suggestion(item: &Item, mode: Mode) -> Step {
    let source = match item.relation {
        Relation::Same | Relation::Clash | Relation::Unknown(_) => return Step::Nothing,
        Relation::Only(side) | Relation::Newer(side) => Some(side),
        Relation::Different => None,
    };
    let is_missing = matches!(item.relation, Relation::Only(_));
    match (mode, source) {
        (Mode::Both, Some(side)) => Step::Copy(side.other()),
        (Mode::Both, None) => Step::Nothing,
        (Mode::Update(to), Some(side)) if side == to => Step::Nothing,
        (Mode::Mirror(to), Some(side)) if side == to && is_missing => Step::Delete(to),
        (Mode::Update(to) | Mode::Mirror(to), _) => Step::Copy(to),
    }
}

/// How far a comparison is.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub over: bool,
    /// Folders that were looked at.
    pub folders: u64,
    /// Files and folders that were found.
    pub items: u64,
    /// The file or folder that is being read, on the left.
    pub current: Option<VPath>,
    /// Bytes that were compared, and that there are.
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// Files whose contents are to be compared, but that are only online. The comparison
    /// waits until somebody says whether to fetch them, see [`Comparison::fetch`].
    pub missing: Option<Missing>,
}

/// Why there is no plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// One of the folders is in the other one, or both are the same.
    Overlap,
    /// One of the folders cannot be read. This is [`ErrorKind::Cancelled`] if the user did
    /// not want to give a password.
    Unreadable(VfsError),
}

#[derive(Default)]
struct Shared {
    status: Status,
    plan: Option<Result<Plan, Failure>>,
}

/// Two folders being compared in the background. Dropping it stops that.
pub struct Comparison {
    shared: Arc<Mutex<Shared>>,
    consent: Arc<Consent>,
    stop: Arc<AtomicBool>,
}

impl Comparison {
    /// `notify` is called from another thread when it is over.
    pub fn start(places: Pair<Location>, rules: Rules, notify: impl Fn() + Send + 'static) -> Self {
        let comparison = Self {
            shared: Arc::default(),
            consent: Arc::default(),
            stop: Arc::default(),
        };
        let shared = comparison.shared.clone();
        let consent = comparison.consent.clone();
        let stop = comparison.stop.clone();
        std::thread::Builder::new()
            .name("compare".into())
            // Folders can be nested deeply.
            .stack_size(16 << 20)
            .spawn(move || {
                let _busy = doing(Doing::Comparing);
                let plan = if overlap(&places) {
                    Err(Failure::Overlap)
                } else {
                    let comparer = Comparer::new(&places, &rules, &shared, &consent, &stop);
                    comparer.run().map_err(Failure::Unreadable)
                };
                let mut shared = lock(&shared);
                shared.plan = Some(plan);
                shared.status.over = true;
                drop(shared);
                notify();
            })
            .expect("the system can start threads");
        comparison
    }

    pub fn status(&self) -> Status {
        let missing = self.consent.question();
        Status {
            missing,
            ..lock(&self.shared).status.clone()
        }
    }

    /// Says whether to fetch the files that are only online. Otherwise their contents are
    /// not compared.
    pub fn fetch(&self, may_fetch: bool) {
        self.consent.answer(may_fetch);
    }

    /// The result, once it is there.
    pub fn take(&self) -> Option<Result<Plan, Failure>> {
        lock(&self.shared).plan.take()
    }
}

impl Drop for Comparison {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.consent.stop();
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether one of the folders is in the other one, so that they cannot become the same.
fn overlap(places: &Pair<Location>) -> bool {
    let native = Pair::of(|side| {
        let place = &places[side];
        let path = place.fs.native_path(&place.path)?;
        // The same folder can be reached in different ways.
        std::fs::canonicalize(path).ok()
    });
    if let Pair {
        left: Some(left),
        right: Some(right),
    } = &native
    {
        return left.starts_with(right) || right.starts_with(left);
    }
    let (left, right) = (&places.left, &places.right);
    crate::location::same_fs(&left.fs, &right.fs)
        && (left.path.starts_with(&right.path) || right.path.starts_with(&left.path))
}

struct Comparer<'a> {
    places: &'a Pair<Location>,
    rules: &'a Rules,
    shared: &'a Mutex<Shared>,
    consent: &'a Consent,
    stop: &'a Arc<AtomicBool>,
    /// Whether links from this side stay links on the other one.
    keeps_links: Pair<bool>,
    /// Whether files that are written to this side have the time of that instead of their
    /// own.
    forgets_times: Pair<bool>,
    items: Vec<Item>,
    /// The index of the item that is being looked at, if it is a folder.
    folder: Option<usize>,
    left_out: u64,
}

/// What a folder has, by name.
type Listing = HashMap<String, Entry>;

impl<'a> Comparer<'a> {
    fn new(
        places: &'a Pair<Location>,
        rules: &'a Rules,
        shared: &'a Mutex<Shared>,
        consent: &'a Consent,
        stop: &'a Arc<AtomicBool>,
    ) -> Self {
        Self {
            places,
            rules,
            shared,
            consent,
            stop,
            keeps_links: Pair::of(|side| keeps_links(&places[side].fs, &places[side.other()].fs)),
            forgets_times: Pair::of(|side| {
                let caps = places[side].fs.caps();
                let keeps_times = caps.has(Caps::SET_MODIFIED) || caps.has(Caps::KEEPS_MODIFIED);
                caps.has(Caps::WRITE) && !keeps_times
            }),
            items: Vec::new(),
            folder: None,
            left_out: 0,
        }
    }

    fn run(mut self) -> Result<Plan> {
        let need = match self.rules.by_content {
            true => Need::Contents,
            false => Need::Names,
        };
        for side in Side::BOTH {
            self.places[side].fs.prepare(need, self.stop)?;
        }
        let top = Pair::of(|side| Some(self.places[side].path.clone()));
        let paths = Pair::of(|side| self.places[side].path.clone());
        self.look_in(&paths, &top)?;
        if self.rules.by_content {
            self.read_contents()?;
        }
        let mut plan = Plan {
            places: self.places.clone(),
            items: self.items,
            left_out: self.left_out,
        };
        plan.suggest(Mode::default());
        Ok(plan)
    }

    fn checkpoint(&self) -> Result<()> {
        match self.stop.load(Ordering::Relaxed) {
            true => Err(ErrorKind::Cancelled.into()),
            false => Ok(()),
        }
    }

    /// Compares two folders, or notes what is in the only one that there is. Returns whether
    /// nothing was left out.
    fn look_in(&mut self, paths: &Pair<VPath>, there: &Pair<Option<VPath>>) -> Result<bool> {
        self.checkpoint()?;
        lock(self.shared).status.current = Some(paths.left.clone());
        let mut is_whole = true;
        let mut listings = Pair::<Listing>::default();
        for side in Side::BOTH {
            if let Some(path) = &there[side] {
                listings[side] = self.list(side, path, &mut is_whole)?;
            }
        }
        let mut found = self.pair_up(paths, listings)?;
        found.sort_by(|a, b| {
            let name = |pair: &Pair<Option<Entry>>| {
                let entry = pair.left.as_ref().or(pair.right.as_ref());
                entry.map(|entry| entry.name.clone()).unwrap_or_default()
            };
            crate::sort::natural(&name(a), &name(b))
        });
        {
            let status = &mut lock(self.shared).status;
            status.folders += 1;
            status.items += found.len() as u64;
        }
        for entries in found {
            is_whole &= self.add(paths, entries)?;
        }
        Ok(is_whole)
    }

    /// Lists a folder without what the user does not want to compare.
    fn list(&mut self, side: Side, folder: &VPath, is_whole: &mut bool) -> Result<Listing> {
        let fs = &self.places[side].fs;
        let archive = self.places[side.other()].file();
        let mut listing = Listing::new();
        for mut entry in fs.list(folder)? {
            if !self.keeps_links[side] && entry.kind == Kind::LinkToFile {
                entry.kind = Kind::File;
            }
            let is_wanted = match entry.kind {
                Kind::Dir => !self.rules.names.excludes(&entry.name),
                Kind::Other => false,
                Kind::LinkToDir if !self.keeps_links[side] => false,
                _ => self.rules.names.matches(&entry.name),
            };
            // An archive is not compared with its own contents.
            let is_other_side = archive.as_ref().is_some_and(|archive| {
                *archive == Location::new(fs.clone(), folder.child(&entry.name))
            });
            if is_wanted && (self.rules.hidden || !entry.hidden) && !is_other_side {
                listing.insert(entry.name.clone(), entry);
            } else {
                self.left_out += 1;
                *is_whole = false;
            }
        }
        Ok(listing)
    }

    /// Finds out which entries belong together.
    fn pair_up(
        &self,
        paths: &Pair<VPath>,
        mut listings: Pair<Listing>,
    ) -> Result<Vec<Pair<Option<Entry>>>> {
        let mut pairs = Vec::new();
        let mut alone = Vec::new();
        for (name, left) in std::mem::take(&mut listings.left) {
            match listings.right.remove(&name) {
                Some(right) => pairs.push(Pair::new(Some(left), Some(right))),
                None => alone.push(left),
            }
        }
        // On some file systems, names that differ in case only are the same name.
        let fold = |name: &str| {
            name.chars()
                .flat_map(char::to_lowercase)
                .collect::<String>()
        };
        let mut folded: HashMap<String, Vec<String>> = HashMap::new();
        if !alone.is_empty() {
            for name in listings.right.keys() {
                folded.entry(fold(name)).or_default().push(name.clone());
            }
        }
        for left in alone {
            let similar = folded.get_mut(&fold(&left.name));
            let mut other = None;
            if let Some(names) = similar
                && let [name] = &names[..]
                && self.is_one_name(paths, &left.name, name)?
            {
                other = listings.right.remove(name);
                names.clear();
            }
            pairs.push(Pair::new(Some(left), other));
        }
        let only_right = listings.right.into_values();
        pairs.extend(only_right.map(|right| Pair::new(None, Some(right))));
        Ok(pairs)
    }

    /// Whether one of the sides sees no difference between these names.
    fn is_one_name(&self, paths: &Pair<VPath>, left: &str, right: &str) -> Result<bool> {
        let names = Pair::new(left, right);
        for side in Side::BOTH {
            let path = paths[side].child(names[side.other()]);
            match self.places[side].fs.stat(&path) {
                Ok(_) => return Ok(true),
                Err(error) if error.kind == ErrorKind::Cancelled => return Err(error),
                Err(_) => {}
            }
        }
        Ok(false)
    }

    /// Adds an item and what is in it. Returns whether nothing was left out.
    fn add(&mut self, folders: &Pair<VPath>, entries: Pair<Option<Entry>>) -> Result<bool> {
        let any = entries.left.as_ref().or(entries.right.as_ref());
        let any = any.map(|entry| entry.name.clone()).unwrap_or_default();
        let paths = Pair::of(|side| {
            let name = entries[side].as_ref().map_or(&any, |entry| &entry.name);
            folders[side].child(name)
        });
        let folder = Pair::of(|side| {
            let entry = entries[side].as_ref();
            entry.is_some_and(|entry| entry.kind == Kind::Dir)
        });
        let relation = match (&entries.left, &entries.right) {
            (Some(_), None) => Relation::Only(Side::Left),
            (None, _) => Relation::Only(Side::Right),
            (Some(_), Some(_)) if folder.left != folder.right => Relation::Clash,
            (Some(_), Some(_)) if folder.left => Relation::Same,
            (Some(left), Some(right)) => self.relation(left, right),
        };
        let is_file = !folder.left && !folder.right;
        let mut item = Item {
            paths,
            entries,
            relation,
            step: Step::Nothing,
            folder: self.folder,
            inside: 0,
            is_whole: true,
        };
        if is_file || item.relation == Relation::Clash {
            self.items.push(item);
            return Ok(true);
        }
        let paths = item.paths.clone();
        let there = Pair::of(|side| folder[side].then(|| paths[side].clone()));
        // Unless the folder is on both sides, it is an item itself.
        let index = self.items.len();
        let is_alone = item.relation != Relation::Same;
        if is_alone {
            self.items.push(item.clone());
            self.folder = Some(index);
        }
        let result = self.look_in(&paths, &there);
        self.folder = item.folder;
        match result {
            Ok(is_whole) => {
                let inside = self.items.len() - index - usize::from(is_alone);
                if is_alone && inside == 0 && !is_whole {
                    // Nothing that the user wants to know about is in it.
                    self.items.pop();
                } else if is_alone {
                    self.items[index].inside = inside;
                    self.items[index].is_whole = is_whole;
                }
                Ok(is_whole)
            }
            Err(error) => {
                self.checkpoint()?;
                if is_fatal(&error) {
                    return Err(error);
                }
                self.items.truncate(index);
                self.left_out += 1;
                item.relation = Relation::Unknown(error);
                item.is_whole = false;
                self.items.push(item);
                Ok(false)
            }
        }
    }

    fn relation(&self, left: &Entry, right: &Entry) -> Relation {
        if left.kind.is_link() || right.kind.is_link() {
            let is_same = left.kind == right.kind && left.link_target == right.link_target;
            return match is_same {
                true => Relation::Same,
                false => Relation::Different,
            };
        }
        let relation = match newer(left, right) {
            (false, false) => Relation::Same,
            (true, true) => Relation::Different,
            (true, false) => Relation::Newer(Side::Left),
            (false, true) => Relation::Newer(Side::Right),
        };
        match relation {
            // It was copied there after the other one was changed.
            Relation::Newer(side) if self.forgets_times[side] && left.size == right.size => {
                Relation::Same
            }
            relation => relation,
        }
    }

    /// Compares files that have the same size on both sides.
    fn read_contents(&mut self) -> Result<()> {
        let is_open = |item: &Item| match (&item.entries.left, &item.entries.right) {
            (Some(left), Some(right)) => {
                left.kind == Kind::File && right.kind == Kind::File && left.size == right.size
            }
            _ => false,
        };
        let mut items = std::mem::take(&mut self.items);
        let mut open: Vec<_> = items.iter_mut().filter(|item| is_open(item)).collect();
        self.ask_to_fetch(&mut open)?;
        let size = |item: &Item| item.entries.left.as_ref().map_or(0, |entry| entry.size);
        lock(self.shared).status.bytes_total = open.iter().map(|item| size(item)).sum();
        let mut done = 0;
        for item in open {
            self.checkpoint()?;
            lock(self.shared).status.current = Some(item.paths.left.clone());
            match self.has_same_contents(item, size(item)) {
                Ok(true) => item.relation = Relation::Same,
                // The times are the same, or say nothing.
                Ok(false) if item.relation == Relation::Same => {
                    item.relation = Relation::Different;
                }
                Ok(false) => {}
                Err(error) => {
                    self.checkpoint()?;
                    if is_fatal(&error) {
                        return Err(error);
                    }
                    item.relation = Relation::Unknown(error);
                }
            }
            done += size(item);
            lock(self.shared).status.bytes_done = done;
        }
        self.items = items;
        Ok(())
    }

    /// Takes out the files that are only online, unless they may be fetched. Nobody knows
    /// whether these are the same, so nothing will be done with them.
    fn ask_to_fetch(&mut self, open: &mut Vec<&mut Item>) -> Result<()> {
        let missing: Missing = open.iter().map(|item| item.missing()).sum();
        if missing.is_empty() || self.consent.ask(missing, self.stop) {
            return self.checkpoint();
        }
        self.checkpoint()?;
        open.retain_mut(|item| {
            let is_here = item.missing().is_empty();
            if !is_here {
                item.relation = Relation::Unknown(VfsError::online_only());
                self.left_out += 1;
            }
            is_here
        });
        Ok(())
    }

    fn has_same_contents(&self, item: &Item, size: u64) -> Result<bool> {
        let open = |side: Side| self.places[side].fs.open_read(&item.paths[side], 0);
        let (mut left, mut right) = (open(Side::Left)?, open(Side::Right)?);
        is_same(&mut left, &mut right, size, |data| {
            lock(self.shared).status.bytes_done += data.len() as u64;
            self.checkpoint()
        })
    }
}

/// Whether nothing else can be read after this either.
fn is_fatal(error: &VfsError) -> bool {
    matches!(
        error.kind,
        ErrorKind::ConnectionFailed | ErrorKind::Timeout | ErrorKind::Cancelled
    )
}
