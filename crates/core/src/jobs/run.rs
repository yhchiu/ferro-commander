//! The work of a job.

mod attributes;
mod checksum;
mod links;
mod listing;
mod parts;
mod sync;
mod trash;

use super::{
    Action, Answer, CopyOptions, Direct, Names, Package, Problem, Progress, Question, Shared,
    State, Transfer,
};
use crate::{
    Location,
    location::{keeps_links, same_fs},
    online::Missing,
    room,
    streams::{is_same, read},
    trash::trash,
};
use ferro_memory::{Busy, Doing, doing};
use ferro_vfs::*;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    io::Write,
    sync::{Arc, PoisonError},
    time::Instant,
};
use xxhash_rust::xxh3::Xxh3;

/// Bytes to move at once.
const BUFFER: usize = 1 << 20;
/// How much of the end of an incomplete copy has to be like the original. What
/// was on its way when a connection broke may have left holes, and some of our
/// plugins send this much without waiting for an answer.
const COMPARED: u64 = 4 << 20;
/// How often the speed is measured.
const SPEED_INTERVAL: f64 = 0.25;

/// The user cancelled the job.
pub struct Stop;

type Step<T> = Result<T, Stop>;

pub fn run(action: &Action, shared: &Shared) -> Step<()> {
    let mut runner = Runner {
        shared,
        ignored: HashSet::new(),
        rule: None,
        replacing: None,
        options: CopyOptions::default(),
        buffer: Vec::new(),
        speed_mark: (Instant::now(), 0),
        kept: 0,
        digest: Xxh3::new(),
        archive: None,
        can_replace: true,
        goal: None,
        packing: None,
        agreed: Vec::new(),
        originals: Vec::new(),
        unchecked: Vec::new(),
        open_folders: Vec::new(),
        real_paths: HashMap::new(),
    };
    match action {
        Action::Copy(transfer) => {
            runner.use_options(transfer.options);
            if runner.prepare_both(transfer)? {
                runner.copy(transfer)?;
            }
            Ok(())
        }
        Action::Extract {
            packages,
            to,
            options,
        } => {
            runner.use_options(*options);
            runner.extract(packages, to, *options)
        }
        Action::Move(transfer) => {
            runner.use_options(transfer.options);
            if runner.prepare_both(transfer)? {
                runner.move_items(transfer)?;
            }
            Ok(())
        }
        Action::Check(archives) => runner.check(archives),
        Action::Sum {
            fs,
            items,
            kind,
            save,
        } => runner.sum(fs, items, *kind, save),
        Action::Verify(proofs) => runner.verify(proofs),
        Action::List(list) => runner.write_names(list),
        Action::Split {
            fs,
            items,
            to,
            part,
            with_notes,
        } => runner.split(fs, items, to, *part, *with_notes),
        Action::Combine { fs, items, to } => runner.combine(fs, items, to),
        Action::Change {
            fs,
            items,
            attributes,
        } => runner.change(fs, items, attributes),
        Action::Link {
            fs,
            items,
            to,
            new_name,
            kind,
        } => runner.link(fs, items, to, new_name.as_deref(), *kind),
        Action::Delete { fs, items } => runner.delete(fs, items),
        Action::Trash { fs, items } => runner.trash(fs.as_ref(), items),
        Action::Restore(items) => runner.restore(items),
        Action::Purge(items) => runner.purge(items),
        Action::Sync {
            plan,
            trash,
            options,
        } => {
            runner.use_options(*options);
            runner.sync(plan, *trash)
        }
    }
}

/// What became of an archive that has to be opened.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Readiness {
    Ready,
    /// It cannot be read, and the user goes on without it.
    Skipped,
    /// The user did not want to answer a question, such as for the password.
    Refused,
}

/// An item together with everything in it.
struct Node {
    entry: Entry,
    children: Vec<Node>,
    /// This is a link to a folder, and the contents are those of the folder.
    followed: bool,
}

impl Names {
    fn read(fs: &dyn Vfs, dir: &VPath) -> Result<Self> {
        let entries = fs.list(dir)?.into_iter();
        Ok(Self(Arc::new(
            entries.map(|e| (e.name.clone(), e)).collect(),
        )))
    }

    /// Reads the folder that items go into, which need not exist yet.
    fn read_or_create(fs: &dyn Vfs, dir: &VPath) -> Result<Self> {
        match Self::read(fs, dir) {
            Err(error) if error.kind == ErrorKind::NotFound => {
                create_folders(fs, dir)?;
                Self::read(fs, dir)
            }
            result => result,
        }
    }

    fn insert(&mut self, entry: &Entry, name: &str) {
        let entry = Entry {
            name: name.to_owned(),
            ..entry.clone()
        };
        Arc::make_mut(&mut self.0).insert(name.to_owned(), entry);
    }

    /// Turns `photo.jpg` into `photo (2).jpg`, or a higher number if needed.
    fn free_name(&self, entry: &Entry, name: &str) -> String {
        let renamed = Entry {
            name: name.to_owned(),
            ..entry.clone()
        };
        let (stem, extension) = renamed.split_name();
        let dot = if extension.is_empty() { "" } else { "." };
        (2..)
            .map(|number| format!("{stem} ({number}){dot}{extension}"))
            .find(|name| !self.has(name))
            .expect("numbers do not run out")
    }
}

/// Creates a folder and those above it as far as they are missing.
fn create_folders(fs: &dyn Vfs, dir: &VPath) -> Result<()> {
    match fs.create_dir(dir) {
        Err(error) if error.kind == ErrorKind::NotFound => {
            let parent = dir.parent().ok_or(error)?;
            create_folders(fs, &parent)?;
            fs.create_dir(dir)
        }
        result => result,
    }
}

/// How to treat existing targets without asking again.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
    Skip,
    Overwrite,
    OverwriteOlder,
    Rename,
    /// Completes what is incomplete, and leaves what is complete.
    Resume,
}

/// How to replace files without asking again.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Replacing {
    Skip,
    Safely {
        /// The user knows that there may be too little space.
        anyway: bool,
    },
    Directly,
}

/// How a file gets to its place.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    /// Nothing is there yet.
    New,
    /// The old file goes once the new one is complete.
    Safely,
    /// The new data is written over the old one.
    Directly,
    /// The beginning is there already, and the rest is added to it.
    Resuming,
}

/// What became of a copy.
enum Copied {
    Done,
    /// This is in the way.
    Exists(Entry),
    /// What is there is not the beginning of the file.
    Differs,
}

/// What to do with one item.
enum Decision {
    Skip,
    /// Put it under this name, replacing what is there if the flag is set.
    Put(String, bool),
    /// Add what is missing to the target.
    Resume,
    /// Both are folders.
    Merge,
}

struct Runner<'a> {
    shared: &'a Shared,
    /// Kinds of errors the user no longer wants to hear about.
    ignored: HashSet<ErrorKind>,
    rule: Option<Rule>,
    replacing: Option<Replacing>,
    options: CopyOptions,
    buffer: Vec<u8>,
    speed_mark: (Instant, u64),
    /// Bytes that stay after an error, so that the next attempt goes on there.
    kept: u64,
    /// Tells what was read from the original of the current file.
    digest: Xxh3,
    /// The archive that everything goes into, if it is where the items are from.
    archive: Option<VPath>,
    /// Whether the target can replace files. A new archive only gets longer.
    can_replace: bool,
    /// Where everything goes, and how much it can be if that is only known roughly.
    goal: Option<(Location, Option<u64>)>,
    /// From the first change in an archive on.
    packing: Option<Busy>,
    /// Archives that the user wants to change.
    agreed: Vec<Arc<dyn Vfs>>,
    /// What a move deletes once the archive has everything, and whether it is a folder.
    originals: Vec<(VPath, bool)>,
    /// Files that can only be read again when the archive is complete, with their size and
    /// what they have to be like.
    unchecked: Vec<(VPath, u64, u128)>,
    /// Where the folders really are that are being read, each in the one before.
    open_folders: Vec<VPath>,
    /// Where paths on a server really lead.
    real_paths: HashMap<VPath, VPath>,
}

impl Runner<'_> {
    fn use_options(&mut self, options: CopyOptions) {
        if options.overwrite {
            self.rule = Some(Rule::Overwrite);
        }
        self.options = options;
        self.shared.lock().progress.verifies = options.verify;
    }

    // --- Talking to the user interface ---

    /// Waits while the job is paused, and ends it when it was cancelled.
    fn checkpoint(&self) -> Step<()> {
        let mut status = self.shared.lock();
        while status.paused && !status.cancelled {
            status = self
                .shared
                .changed
                .wait(status)
                .unwrap_or_else(PoisonError::into_inner);
        }
        if status.cancelled { Err(Stop) } else { Ok(()) }
    }

    /// Reads something, unless the user cancels the job meanwhile.
    fn read(&self, reader: &mut ReadStream, buffer: &mut [u8]) -> Result<usize> {
        let mut go_on = || {
            self.checkpoint()
                .map_err(|Stop| ErrorKind::Cancelled.into())
        };
        read(reader, buffer, &mut go_on)
    }

    fn ask(&self, question: Question) -> Step<Answer> {
        self.shared.update(|status| {
            status.answer = None;
            status.question = Some(question);
        });
        let mut status = self.shared.lock();
        loop {
            if status.cancelled {
                return Err(Stop);
            }
            if let Some(answer) = status.answer.take() {
                return Ok(answer);
            }
            status = self
                .shared
                .changed
                .wait(status)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn enter(&self, state: State) {
        self.shared.update(|status| status.state = state);
    }

    fn begin(&self, path: &VPath, size: u64) {
        let progress = &mut self.shared.lock().progress;
        progress.current = Some(path.clone());
        progress.current_done = 0;
        progress.current_size = size;
        progress.is_checking = false;
    }

    fn item_done(&self) {
        self.shared.lock().progress.items_done += 1;
    }

    /// Takes an item that will not be processed out of the calculation.
    fn skip(&self, node: &Node) {
        let (items, bytes) = totals(std::slice::from_ref(node));
        let progress = &mut self.shared.lock().progress;
        progress.skipped += 1;
        progress.items_total = progress.items_total.saturating_sub(items);
        progress.bytes_total = progress.bytes_total.saturating_sub(bytes);
    }

    /// Counts bytes that need not be written, because they are there already.
    fn add_known(&self, count: u64) {
        let progress = &mut self.shared.lock().progress;
        progress.current_done += count;
        progress.bytes_done += count;
    }

    fn progress(&self) -> Progress {
        self.shared.lock().progress.clone()
    }

    /// Forgets the progress of the current item, which was not there `before`.
    fn rewind(&self, before: &Progress) {
        let progress = &mut self.shared.lock().progress;
        progress.current_done = 0;
        progress.bytes_done = before.bytes_done;
        progress.bytes_checked = before.bytes_checked;
        progress.is_checking = false;
    }

    fn add_bytes(&mut self, count: u64) {
        let progress = &mut self.shared.lock().progress;
        if progress.is_checking {
            progress.bytes_checked += count;
        } else {
            progress.current_done += count;
            progress.bytes_done += count;
        }
        let (since, bytes) = &mut self.speed_mark;
        *bytes += count;
        let elapsed = since.elapsed().as_secs_f64();
        if elapsed >= SPEED_INTERVAL {
            let speed = *bytes as f64 / elapsed;
            // Smooth over about two seconds, starting with the first value.
            let weight = if progress.speed == 0.0 {
                1.0
            } else {
                1.0 - (-elapsed / 2.0).exp()
            };
            progress.speed += (speed - progress.speed) * weight;
            self.speed_mark = (Instant::now(), 0);
        }
    }

    /// Runs `work` until it succeeds or the user chooses to go on without it,
    /// which results in `None`.
    fn attempt<T>(
        &mut self,
        path: &VPath,
        mut work: impl FnMut(&mut Self) -> Result<T>,
    ) -> Step<Option<T>> {
        loop {
            self.checkpoint()?;
            self.kept = 0;
            let error = match work(self) {
                Ok(value) => return Ok(Some(value)),
                Err(error) => error,
            };
            // A cancelled transfer ends with an error too.
            self.checkpoint()?;
            let error = self.explain(error);
            if self.ignored.contains(&error.kind) {
                return Ok(None);
            }
            let kind = error.kind;
            let path = path.clone();
            let done = self.kept;
            match self.ask(Question::Failed { path, error, done })? {
                Answer::Retry => {}
                Answer::SkipAll => {
                    self.ignored.insert(kind);
                    return Ok(None);
                }
                _ => return Ok(None),
            }
        }
    }

    /// Says which disk is full. Only the job knows where everything goes.
    fn explain(&self, error: VfsError) -> VfsError {
        let Some((place, expected)) = &self.goal else {
            return error;
        };
        let needed = match expected {
            Some(bytes) => Some((*bytes, true)),
            None => {
                let progress = &self.shared.lock().progress;
                let rest = progress.current_size.saturating_sub(self.kept);
                (rest > 0).then_some((rest, false))
            }
        };
        room::explain(error, place, needed)
    }

    // --- Finding out what there is to do ---

    /// Gets a file system ready that `items` are in.
    fn prepare(&mut self, fs: &Arc<dyn Vfs>, items: &[VPath]) -> Step<Readiness> {
        self.enter(State::Scanning);
        let place = items.first().cloned().unwrap_or_else(VPath::root);
        let readiness = self.attempt(&place, |runner| {
            match fs.prepare(Need::Contents, &runner.shared.stop) {
                Err(error) if error.kind == ErrorKind::Cancelled => Ok(Readiness::Refused),
                result => result.map(|()| Readiness::Ready),
            }
        })?;
        Ok(readiness.unwrap_or(Readiness::Skipped))
    }

    /// Gets both sides ready. Returns whether there is something to do then.
    fn prepare_both(&mut self, transfer: &Transfer) -> Step<bool> {
        self.prepare_places(&transfer.from, &transfer.items, &transfer.to)
    }

    fn prepare_places(
        &mut self,
        from: &Arc<dyn Vfs>,
        items: &[VPath],
        to: &Location,
    ) -> Step<bool> {
        let places = [(from, items), (&to.fs, std::slice::from_ref(&to.path))];
        let count = if Arc::ptr_eq(places[0].0, places[1].0) {
            1
        } else {
            2
        };
        for (fs, paths) in &places[..count] {
            match self.prepare(fs, paths)? {
                Readiness::Ready => {}
                Readiness::Refused => return Err(Stop),
                Readiness::Skipped => {
                    self.shared.lock().progress.skipped += items.len() as u64;
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    // --- Changing archives ---

    /// Finds out whether the user wants to change something in an archive, although it is
    /// expensive. Each of them is only asked about once. Returns whether that worked.
    fn agree(&mut self, fs: &Arc<dyn Vfs>, path: &VPath) -> Step<bool> {
        if fs.origin().is_none() || self.agreed.iter().any(|agreed| Arc::ptr_eq(agreed, fs)) {
            return Ok(true);
        }
        let mut is_refused = false;
        let agreed = self.attempt(path, |runner| {
            let result = fs.prepare(Need::Changes, &runner.shared.stop);
            is_refused = matches!(&result, Err(e) if e.kind == ErrorKind::Cancelled);
            if is_refused { Ok(()) } else { result }
        })?;
        if is_refused {
            return Err(Stop);
        }
        if agreed.is_some() {
            self.agreed.push(fs.clone());
        }
        Ok(agreed.is_some())
    }

    /// Returns what to make changes in. All changes of a job in an archive take effect
    /// together, with [`Runner::complete`]. `None` means that the user goes on without it.
    ///
    /// The archive is written anew for that, so this asks if there may be no room for it with
    /// `bytes` more. How many there are going to be is only known after they are packed.
    fn begin_changes(
        &mut self,
        fs: &Arc<dyn Vfs>,
        path: &VPath,
        bytes: u64,
    ) -> Step<Option<Arc<dyn Vfs>>> {
        let place = Location::new(fs.clone(), path.clone());
        let Some(file) = place.file() else {
            self.goal = Some((place, None));
            return Ok(Some(fs.clone()));
        };
        if !self.agree(fs, path)? {
            return Ok(None);
        }
        self.packing = Some(doing(Doing::Packing));
        let old = file.fs.stat(&file.path).map_or(0, |entry| entry.size);
        let needed = old.saturating_add(bytes);
        self.goal = Some((place.clone(), Some(needed)));
        let view = self.attempt(path, |runner| {
            let view = fs.begin(&runner.shared.stop)?;
            let view = view.unwrap_or_else(|| fs.clone());
            match view.caps().has(Caps::WRITE) {
                true => Ok(view),
                false => Err(ErrorKind::ReadOnly.into()),
            }
        })?;
        let Some(view) = view else {
            return Ok(None);
        };
        if view.caps().has(Caps::DRAFTS) {
            let is_all = file.fs.caps().has(Caps::DRAFTS);
            self.check_temporary_space(if is_all { needed } else { bytes })?;
        }
        if let Some(shortage) = room::missing(&place, needed, true) {
            self.ask(Question::NoSpace(shortage))?;
        }
        Ok(Some(view))
    }

    /// Asks if there may be no room for up to so many bytes in temporary files.
    fn check_temporary_space(&mut self, bytes: u64) -> Step<()> {
        let room = ferro_temporary::room();
        let result = room.folder().and_then(|folder| room.check(&folder, bytes));
        if let Some(shortage) = result.err().and_then(|error| error.shortage) {
            self.ask(Question::NoSpace(Shortage {
                is_most: true,
                ..*shortage
            }))?;
        }
        Ok(())
    }

    /// Waits until the target has everything. Returns whether that worked.
    fn complete(&mut self, fs: &dyn Vfs, path: &VPath) -> Step<bool> {
        self.enter(State::Finishing);
        Ok(self.attempt(path, |_| fs.sync(path))?.is_some())
    }

    /// Reads what went into an archive again, if the user wants that. Returns whether all
    /// of it is what it should be.
    fn check_archive(&mut self, fs: &dyn Vfs) -> Step<bool> {
        let mut is_right = true;
        let files = std::mem::take(&mut self.unchecked);
        if !files.is_empty() {
            self.enter(State::Running);
        }
        for (path, size, expected) in files {
            self.begin(&path, size);
            let checked = self.attempt(&path, |runner| {
                let before = runner.progress();
                let found = runner.read_again(fs, &path);
                if !matches!(found, Ok(found) if found == expected) {
                    runner.rewind(&before);
                }
                match found? == expected {
                    true => Ok(()),
                    false => Err(ErrorKind::Damaged.into()),
                }
            })?;
            if checked.is_none() {
                self.shared.lock().progress.skipped += 1;
                is_right = false;
            }
        }
        Ok(is_right)
    }

    /// Deletes what is in an archive now, or no longer in one.
    fn delete_originals(&mut self, fs: &Arc<dyn Vfs>) -> Step<()> {
        let originals = std::mem::take(&mut self.originals);
        let Some((first, _)) = originals.first() else {
            return Ok(());
        };
        let folder = first.parent().unwrap_or_else(VPath::root);
        let Some(view) = self.begin_changes(fs, &folder, 0)? else {
            self.shared.lock().progress.skipped += 1;
            return Ok(());
        };
        for (path, is_folder) in &originals {
            let deleted = self.attempt(path, |_| match is_folder {
                true => view.remove_dir(path),
                false => view.remove_file(path),
            })?;
            if deleted.is_none() {
                self.shared.lock().progress.skipped += 1;
            }
        }
        if fs.origin().is_some() && !self.complete(&*view, &folder)? {
            self.shared.lock().progress.skipped += 1;
        }
        Ok(())
    }

    /// Deletes something that a move has copied, or remembers to do that later. Returns
    /// whether that worked.
    fn delete_original(&mut self, copier: &Copier, path: &VPath, is_folder: bool) -> Step<bool> {
        if copier.deletes_later {
            self.originals.push((path.clone(), is_folder));
            return Ok(true);
        }
        let deleted = self.attempt(path, |_| match is_folder {
            true => copier.from.remove_dir(path),
            false => copier.from.remove_file(path),
        })?;
        Ok(deleted.is_some())
    }

    /// Reads an item and everything in it.
    fn scan(&mut self, fs: &dyn Vfs, path: &VPath, links: Links) -> Step<Option<Node>> {
        if self.archive.as_ref() == Some(path) {
            return Ok(None);
        }
        self.begin(path, 0);
        let Some(mut entry) = self.attempt(path, |_| fs.stat(path))? else {
            self.shared.lock().progress.skipped += 1;
            return Ok(None);
        };
        if links == Links::FollowAll {
            self.open_folders.clear();
            return self.scan_entry(fs, path, entry, links);
        }
        // Links to folders are followed only if the user chose them directly:
        // inside a folder they may lead back to where they are.
        let followed = links == Links::Follow && entry.kind == Kind::LinkToDir;
        if followed {
            entry.kind = Kind::Dir;
        }
        let node = self.scan_entry(fs, path, entry, links)?;
        Ok(node.map(|node| Node { followed, ..node }))
    }

    /// Finds out where a folder really is, and follows a link to it. Fails if that is a
    /// folder that is being read already, because there would be no end.
    fn enter_folder(&mut self, fs: &dyn Vfs, path: &VPath, entry: &Entry) -> Result<VPath> {
        let is_link = entry.kind.is_link();
        if !is_link && let Some(parent) = self.open_folders.last() {
            return Ok(parent.child(&entry.name));
        }
        let place = links::real_path(fs, path, &mut self.real_paths)?;
        if self
            .open_folders
            .iter()
            .any(|open| open.starts_with(&place))
        {
            let reason = "the link leads back to a folder that it is in";
            return Err(VfsError::new(ErrorKind::Unsupported, reason));
        }
        Ok(place)
    }

    fn scan_entry(
        &mut self,
        fs: &dyn Vfs,
        path: &VPath,
        mut entry: Entry,
        links: Links,
    ) -> Step<Option<Node>> {
        if links != Links::Keep && entry.kind == Kind::LinkToFile {
            entry.kind = Kind::File;
        }
        let mut followed = false;
        if links == Links::FollowAll && entry.kind.is_dir_like() {
            let place = self.attempt(path, |runner| runner.enter_folder(fs, path, &entry))?;
            let Some(place) = place else {
                self.shared.lock().progress.skipped += 1;
                return Ok(None);
            };
            self.open_folders.push(place);
            followed = entry.kind == Kind::LinkToDir;
            entry.kind = Kind::Dir;
        }
        let mut children = Vec::new();
        if entry.kind == Kind::Dir {
            self.begin(path, 0);
            let entries = self.attempt(path, |_| fs.list(path))?;
            let is_read = entries.is_some();
            for entry in entries.unwrap_or_default() {
                let path = path.child(&entry.name);
                // An archive cannot be in itself.
                if self.archive.as_ref() != Some(&path) {
                    children.extend(self.scan_entry(fs, &path, entry, links)?);
                }
            }
            if links == Links::FollowAll {
                self.open_folders.pop();
            }
            if !is_read {
                self.shared.lock().progress.skipped += 1;
                return Ok(None);
            }
        }
        let mut status = self.shared.lock();
        status.progress.items_total += 1;
        if entry.kind == Kind::File {
            status.progress.bytes_total += entry.size;
        }
        drop(status);
        Ok(Some(Node {
            entry,
            children,
            followed,
        }))
    }

    // --- Copying ---

    fn copy(&mut self, transfer: &Transfer) -> Step<()> {
        self.enter(State::Scanning);
        let items = in_stored_order(&*transfer.from, &transfer.items);
        let nodes = self.scan_items(transfer, &items, false)?;
        self.transfer_nodes(transfer, nodes, false)
    }

    /// Unpacks archives. All questions about opening them come first.
    fn extract(&mut self, packages: &[Package], to: &Location, options: CopyOptions) -> Step<()> {
        let mut scanned = Vec::new();
        for (index, package) in packages.iter().enumerate() {
            self.shared.lock().progress.package = index;
            let Location { fs, path } = &package.top;
            match self.prepare(fs, std::slice::from_ref(path))? {
                Readiness::Ready => {}
                Readiness::Refused if packages.len() == 1 => return Err(Stop),
                _ => {
                    self.shared.lock().progress.skipped += 1;
                    continue;
                }
            }
            let Some(entries) = self.attempt(path, |_| fs.list(path))? else {
                self.shared.lock().progress.skipped += 1;
                continue;
            };
            let transfer = Transfer {
                from: fs.clone(),
                items: entries
                    .iter()
                    .map(|entry| path.child(&entry.name))
                    .collect(),
                to: match &package.folder {
                    Some(folder) => to.child(folder),
                    None => to.clone(),
                },
                new_name: None,
                options,
            };
            let nodes = self.scan_items(&transfer, &transfer.items, false)?;
            scanned.push((index, transfer, nodes));
        }
        for (index, transfer, nodes) in scanned {
            self.shared.lock().progress.package = index;
            self.transfer_nodes(&transfer, nodes, false)?;
        }
        Ok(())
    }

    // --- Checking archives ---

    /// Reads everything in archives and notes what cannot be read.
    fn check(&mut self, archives: &[Location]) -> Step<()> {
        let mut scanned = Vec::new();
        for (archive, place) in archives.iter().enumerate() {
            let Location { fs, path } = place;
            self.shared.lock().progress.package = archive;
            self.enter(State::Scanning);
            if self.make_ready(archive, place, archives.len() == 1)? {
                let mut files = Vec::new();
                self.find_files(archive, &**fs, path, &mut files)?;
                scanned.push((archive, fs, files));
            }
        }
        self.enter(State::Running);
        for (archive, fs, files) in scanned {
            self.shared.lock().progress.package = archive;
            for (path, size) in files {
                self.begin(&path, size);
                let before = self.progress();
                let read = self.examine(archive, &path, |runner| {
                    runner.rewind(&before);
                    runner.read_through(&**fs, &path, |_| {})
                })?;
                if read.is_none() {
                    self.rewind(&before);
                    let progress = &mut self.shared.lock().progress;
                    progress.bytes_total = progress.bytes_total.saturating_sub(size);
                }
                self.item_done();
            }
        }
        Ok(())
    }

    /// Opens the archive that something is in, if there is one. `is_only` tells that there
    /// is nothing else to do.
    fn make_ready(&mut self, index: usize, place: &Location, is_only: bool) -> Step<bool> {
        let mut is_refused = false;
        let is_ready = self.examine(index, &place.path, |runner| {
            let result = place.fs.prepare(Need::Contents, &runner.shared.stop);
            is_refused = matches!(&result, Err(e) if e.kind == ErrorKind::Cancelled);
            result
        })?;
        if is_refused && is_only {
            return Err(Stop);
        }
        Ok(is_ready.is_some())
    }

    /// Runs `work` and notes its error. There is only a question if the connection is
    /// lost, because it may come back.
    fn examine<T>(
        &mut self,
        archive: usize,
        path: &VPath,
        mut work: impl FnMut(&mut Self) -> Result<T>,
    ) -> Step<Option<T>> {
        let mut problem = None;
        let result = self.attempt(path, |runner| {
            let error = match work(runner) {
                Ok(value) => return Ok(Some(value)),
                Err(error) => error,
            };
            problem = Some(error.clone());
            match is_lost(&error) {
                true => Err(error),
                false => Ok(None),
            }
        })?;
        // Everything fails once the job is cancelled.
        self.checkpoint()?;
        let result = result.flatten();
        if let Some(error) = problem.filter(|_| result.is_none()) {
            self.note(archive, path, error);
        }
        Ok(result)
    }

    fn note(&self, archive: usize, path: &VPath, error: VfsError) {
        self.shared.lock().problems.push(Problem {
            archive,
            path: path.clone(),
            error,
        });
    }

    /// Finds the files of an archive in the order that they are listed in, which is mostly
    /// the one that they are stored in.
    fn find_files(
        &mut self,
        archive: usize,
        fs: &dyn Vfs,
        folder: &VPath,
        files: &mut Vec<(VPath, u64)>,
    ) -> Step<()> {
        self.begin(folder, 0);
        let entries = self.examine(archive, folder, |_| fs.list(folder))?;
        for entry in entries.unwrap_or_default() {
            let path = folder.child(&entry.name);
            match entry.kind {
                Kind::Dir => self.find_files(archive, fs, &path, files)?,
                Kind::File => {
                    let progress = &mut self.shared.lock().progress;
                    progress.items_total += 1;
                    progress.bytes_total += entry.size;
                    files.push((path, entry.size));
                }
                // What links lead to is in the archive as well, or not a part of it.
                _ => {}
            }
        }
        Ok(())
    }

    /// Reads a file to its end, which is where wrong checksums of archives turn up.
    fn read_through(
        &mut self,
        fs: &dyn Vfs,
        path: &VPath,
        mut take: impl FnMut(&[u8]),
    ) -> Result<()> {
        let mut reader = fs.open_read(path, 0)?;
        let mut buffer = std::mem::take(&mut self.buffer);
        buffer.resize(BUFFER, 0);
        loop {
            self.checkpoint().map_err(|Stop| ErrorKind::Cancelled)?;
            match self.read(&mut reader, &mut buffer)? {
                0 => break,
                count => {
                    take(&buffer[..count]);
                    self.add_bytes(count as u64);
                }
            }
        }
        self.buffer = buffer;
        Ok(())
    }

    fn scan_items<'t>(
        &mut self,
        transfer: &Transfer,
        items: impl IntoIterator<Item = &'t VPath>,
        moving: bool,
    ) -> Step<Vec<(VPath, Node)>> {
        self.archive = archive_among(&transfer.from, &transfer.to.fs);
        let links = if self.options.follow_links {
            Links::FollowAll
        } else if keeps_links(&transfer.from, &transfer.to.fs) {
            Links::Keep
        } else {
            Links::Follow
        };
        let mut nodes = Vec::new();
        for path in items {
            if self.leads_into_itself(transfer, path, moving)? {
                continue;
            }
            if let Some(node) = self.scan(transfer.from.as_ref(), path, links)? {
                nodes.push((path.clone(), node));
            }
        }
        Ok(nodes)
    }

    /// Refuses to put a folder into itself.
    fn leads_into_itself(&mut self, transfer: &Transfer, path: &VPath, moving: bool) -> Step<bool> {
        let mut inside =
            same_fs(&transfer.from, &transfer.to.fs) && transfer.to.path.starts_with(path);
        // It can be copied into an archive that is in it, but not deleted then.
        let archive = self.archive.as_ref().filter(|_| moving);
        inside |= archive.is_some_and(|archive| archive.starts_with(path));
        if inside {
            self.ask(Question::IntoItself { path: path.clone() })?;
            self.shared.lock().progress.skipped += 1;
        }
        Ok(inside)
    }

    /// Copies what was scanned, deleting the originals when moving.
    fn transfer_nodes(
        &mut self,
        transfer: &Transfer,
        nodes: Vec<(VPath, Node)>,
        moving: bool,
    ) -> Step<()> {
        if nodes.is_empty() {
            return Ok(());
        }
        let to = &transfer.to;
        let progress = self.shared.lock().progress.clone();
        let left = progress.bytes_total.saturating_sub(progress.bytes_done);
        let Some(view) = self.begin_changes(&to.fs, &to.path, left)? else {
            nodes.iter().for_each(|(_, node)| self.skip(node));
            return Ok(());
        };
        let Some(mut listing) =
            self.attempt(&to.path, |_| Names::read_or_create(view.as_ref(), &to.path))?
        else {
            nodes.iter().for_each(|(_, node)| self.skip(node));
            return Ok(());
        };
        self.check_space(transfer, &nodes, &listing, left)?;
        let caps = view.caps();
        self.can_replace = caps.has(Caps::RENAME) || !caps.has(Caps::APPEARS_COMPLETE);
        let into_archive = to.fs.origin().is_some();
        let same_fs = same_fs(&transfer.from, &to.fs);
        // Within an archive, everything has to happen in the same view of it.
        let from = if same_fs && into_archive {
            &view
        } else {
            &transfer.from
        };
        let is_archive = into_archive || from.origin().is_some();
        self.enter(State::Running);
        self.speed_mark = (Instant::now(), 0);
        for (path, node) in &nodes {
            let name = new_name(transfer, &node.entry);
            let copier = Copier {
                from: from.as_ref(),
                to: view.as_ref(),
                same_fs,
                into_archive,
                keeps_links: keeps_links(&transfer.from, &to.fs),
                moving,
                deletes_later: is_archive && !same_fs,
            };
            self.put(&copier, path, node, &to.path, &mut listing, &name)?;
        }
        let is_complete = self.complete(&*view, &to.path)?;
        // Others can change the archive again.
        drop(view);
        if into_archive && !is_complete {
            // Nothing of it is there.
            let progress = &mut self.shared.lock().progress;
            progress.skipped += progress.items_done;
            progress.items_done = 0;
            self.unchecked.clear();
            self.originals.clear();
            return Ok(());
        }
        if self.check_archive(&*to.fs)? && is_complete {
            self.delete_originals(&transfer.from)?;
        }
        self.originals.clear();
        Ok(())
    }

    /// Asks before starting something that cannot succeed. The room that
    /// replaced files make is taken into account as far as it is known.
    fn check_space(
        &mut self,
        transfer: &Transfer,
        nodes: &[(VPath, Node)],
        listing: &Names,
        left: u64,
    ) -> Step<()> {
        let to = &transfer.to;
        if to.file().is_some() {
            return Ok(());
        }
        let replaced = nodes.iter().filter_map(|(path, node)| {
            let name = new_name(transfer, &node.entry);
            let is_itself = same_fs(&transfer.from, &to.fs) && to.path.child(&name) == *path;
            let old = listing.0.get(&name).filter(|_| !is_itself)?;
            (node.entry.kind == Kind::File && old.kind == Kind::File).then_some(old.size)
        });
        let replaced: u64 = replaced.sum();
        let needed = left.saturating_sub(replaced);
        if let Some(shortage) = room::missing(to, needed, false) {
            self.ask(Question::NoSpace(shortage))?;
        }
        Ok(())
    }

    /// Copies one item into the folder `dir`, whose contents are `listing`.
    /// Returns whether all of it arrived, so that the original is not needed.
    fn put(
        &mut self,
        copier: &Copier,
        path: &VPath,
        node: &Node,
        dir: &VPath,
        listing: &mut Names,
        name: &str,
    ) -> Step<bool> {
        if copier.moving && node.followed {
            // The contents belong to another place. Only the link goes away.
            let copier = Copier {
                moving: false,
                ..*copier
            };
            let complete = self.put(&copier, path, node, dir, listing, name)?;
            return Ok(complete && self.delete_original(&copier, path, false)?);
        }
        let mut name = name.to_owned();
        let mut discovered = None;
        // Until it turns out that the target is something else.
        let can_append = !copier.to.caps().has(Caps::WHOLE_FILES);
        let mut may_resume = can_append;
        loop {
            let target = dir.child(&name);
            let onto_itself = copier.same_fs && target == *path;
            let existing = discovered.take().or_else(|| listing.0.get(&name).cloned());
            let decision = match existing.clone() {
                None => Decision::Put(name.clone(), false),
                Some(_) if onto_itself && copier.moving => Decision::Skip,
                // Copying to the same place asks for a duplicate.
                Some(_) if onto_itself => {
                    Decision::Put(listing.free_name(&node.entry, &name), false)
                }
                Some(existing) => self.decide(
                    (path, &node.entry),
                    &target,
                    existing,
                    listing,
                    &name,
                    may_resume,
                )?,
            };
            let is_resuming = matches!(decision, Decision::Resume);
            let replace = match decision {
                Decision::Resume => false,
                Decision::Skip => {
                    self.skip(node);
                    return Ok(false);
                }
                Decision::Merge => {
                    return self.put_folder(copier, path, node, &target, false);
                }
                Decision::Put(new, replace) if new == name => replace,
                Decision::Put(new, _) => {
                    // A name typed by the user can exist as well.
                    name = new;
                    may_resume = can_append;
                    if listing.has(&name) {
                        continue;
                    }
                    false
                }
            };
            let target = dir.child(&name);
            if node.entry.kind == Kind::Dir {
                let created = self.attempt(&target, |_| match copier.to.create_dir(&target) {
                    Err(e) if e.kind == ErrorKind::AlreadyExists => {
                        copier.to.stat(&target).map(Some)
                    }
                    result => result.map(|()| None),
                })?;
                match created {
                    None => {
                        self.skip(node);
                        return Ok(false);
                    }
                    // Appeared in the meantime, or the names differ in case only.
                    Some(Some(entry)) => {
                        discovered = Some(entry);
                        continue;
                    }
                    Some(None) => {}
                }
                listing.insert(&node.entry, &name);
                return self.put_folder(copier, path, node, &target, true);
            }
            let way = match existing.filter(|_| replace) {
                None if is_resuming => Way::Resuming,
                None => Way::New,
                Some(old) => match self.choose(copier, path, &node.entry, &target, old)? {
                    Some(way) => way,
                    None => {
                        self.skip(node);
                        return Ok(false);
                    }
                },
            };
            let mut unfinished = None;
            let copied = self.attempt(path, |runner| {
                match runner.copy_file(copier, path, &node.entry, &target, way, &mut unfinished) {
                    Err(e) if e.kind == ErrorKind::AlreadyExists && way == Way::New => {
                        copier.to.stat(&target).map(Copied::Exists)
                    }
                    Ok(false) => Ok(Copied::Differs),
                    result => result.map(|_| Copied::Done),
                }
            });
            if let Some(place) = unfinished {
                // Half a file must not look like a whole one.
                remove_leftover(copier.to, &place);
            }
            match copied? {
                None => {
                    self.skip(node);
                    return Ok(false);
                }
                Some(Copied::Exists(entry)) => {
                    discovered = Some(entry);
                    continue;
                }
                Some(Copied::Differs) => {
                    may_resume = false;
                    continue;
                }
                Some(Copied::Done) => {}
            }
            listing.insert(&node.entry, &name);
            if copier.moving && !self.delete_original(copier, path, false)? {
                self.shared.lock().progress.skipped += 1;
                return Ok(false);
            }
            self.item_done();
            return Ok(true);
        }
    }

    fn put_folder(
        &mut self,
        copier: &Copier,
        path: &VPath,
        node: &Node,
        target: &VPath,
        created: bool,
    ) -> Step<bool> {
        let mut listing = Names::default();
        if !created {
            let read = self.attempt(target, |_| Names::read(copier.to, target))?;
            let Some(read) = read else {
                self.skip(node);
                return Ok(false);
            };
            listing = read;
        }
        // Going into an archive does not change the time of its folder, and some have to
        // be written in this order.
        if created && copier.into_archive {
            keep_attributes(copier, path, target, &node.entry);
        }
        let mut complete = true;
        for child in &node.children {
            let name = &child.entry.name;
            complete &= self.put(copier, &path.child(name), child, target, &mut listing, name)?;
        }
        if created && !copier.into_archive {
            keep_attributes(copier, path, target, &node.entry);
        }
        if copier.moving && complete {
            complete = self.delete_original(copier, path, true)?;
        }
        self.item_done();
        Ok(complete)
    }

    /// Finds out what to do about an existing target.
    fn decide(
        &mut self,
        (original, source): (&VPath, &Entry),
        path: &VPath,
        target: Entry,
        listing: &Names,
        name: &str,
        may_resume: bool,
    ) -> Step<Decision> {
        if source.kind == Kind::Dir && target.kind.is_dir_like() {
            return Ok(Decision::Merge);
        }
        let are_folders = source.kind == Kind::Dir || target.kind == Kind::Dir;
        let replaceable = self.can_replace && !are_folders;
        // Without both times nobody can tell which one is older.
        let older = matches!((target.modified, source.modified), (Some(t), Some(s)) if t < s);
        // Files of others count as well, as long as the source is not newer. Some
        // file systems know the time in steps of two seconds.
        let is_same_version = match (source.modified, target.modified) {
            (Some(source), Some(target)) => source <= target.saturating_add(2000),
            _ => true,
        };
        let are_files = source.kind == Kind::File && target.kind == Kind::File;
        let may_resume = may_resume && are_files && is_same_version;
        let resumable = may_resume && (1..source.size).contains(&target.size);
        let suggestion = listing.free_name(source, name);
        let keep_both = Decision::Put(suggestion.clone(), false);
        let replace = Decision::Put(name.to_owned(), true);
        match self.rule {
            Some(Rule::Skip) => return Ok(Decision::Skip),
            Some(Rule::Rename) => return Ok(keep_both),
            Some(Rule::Overwrite) if replaceable => return Ok(replace),
            Some(Rule::OverwriteOlder) if replaceable => {
                return Ok(if older { replace } else { Decision::Skip });
            }
            Some(Rule::Resume) if resumable => return Ok(Decision::Resume),
            Some(Rule::Resume) if may_resume && target.size == source.size => {
                return Ok(Decision::Skip);
            }
            _ => {}
        }
        let answer = self.ask(Question::Exists {
            source: source.clone(),
            original: original.clone(),
            target,
            path: path.clone(),
            replaceable,
            resumable,
            suggestion,
            taken: listing.clone(),
        })?;
        Ok(match answer {
            Answer::Overwrite | Answer::Retry if replaceable => replace,
            Answer::OverwriteAll if replaceable => {
                self.rule = Some(Rule::Overwrite);
                replace
            }
            Answer::OverwriteOlder if replaceable => {
                self.rule = Some(Rule::OverwriteOlder);
                if older { replace } else { Decision::Skip }
            }
            Answer::Resume if resumable => Decision::Resume,
            Answer::ResumeAll if resumable => {
                self.rule = Some(Rule::Resume);
                Decision::Resume
            }
            Answer::Rename(name) if !name.is_empty() => Decision::Put(name, false),
            Answer::RenameAll => {
                self.rule = Some(Rule::Rename);
                keep_both
            }
            Answer::SkipAll => {
                self.rule = Some(Rule::Skip);
                Decision::Skip
            }
            _ => Decision::Skip,
        })
    }

    /// Finds out how to replace the file `old`. `None` means to leave it.
    ///
    /// Both files exist for a while, unless the user prefers to write over the
    /// old one. That is worth a question if the files are large, or if there is
    /// too little space.
    fn choose(
        &mut self,
        copier: &Copier,
        path: &VPath,
        source: &Entry,
        target: &VPath,
        old: Entry,
    ) -> Step<Option<Way>> {
        if source.kind != Kind::File {
            return Ok(Some(Way::Safely));
        }
        if copier.into_archive {
            // Both the old archive and the new one exist for a while anyway.
            return Ok(Some(Way::Safely));
        }
        if !copier.to.caps().has(Caps::RENAME) {
            return Ok(Some(Way::Directly));
        }
        let folder = target.parent().unwrap_or_else(VPath::root);
        let is_large = self
            .options
            .ask_above
            .is_some_and(|limit| source.size > limit);
        loop {
            let free = room::free(copier.to, &folder);
            let fits = free.is_none_or(|free| free >= source.size);
            if fits && !is_large {
                return Ok(Some(Way::Safely));
            }
            let direct = if old.kind != Kind::File
                || may_be_same_file(copier, (path, source), (target, &old))
            {
                Direct::Unsafe
            } else if free.is_some_and(|free| free.saturating_add(old.size) < source.size) {
                Direct::NoSpace
            } else {
                Direct::Possible
            };
            match self.replacing {
                _ if fits && direct != Direct::Possible => return Ok(Some(Way::Safely)),
                Some(Replacing::Skip) => return Ok(None),
                Some(Replacing::Safely { anyway }) if fits || anyway => {
                    return Ok(Some(Way::Safely));
                }
                Some(Replacing::Directly) if direct == Direct::Possible => {
                    return Ok(Some(Way::Directly));
                }
                _ => {}
            }
            let answer = self.ask(Question::Replace {
                source: source.clone(),
                original: path.clone(),
                target: old.clone(),
                path: target.clone(),
                free,
                fits,
                direct,
            })?;
            let is_possible = direct == Direct::Possible;
            return Ok(match answer {
                Answer::Retry => continue,
                Answer::Safely => Some(Way::Safely),
                Answer::SafelyAll => {
                    self.replacing = Some(Replacing::Safely { anyway: !fits });
                    Some(Way::Safely)
                }
                Answer::Directly if is_possible => Some(Way::Directly),
                Answer::DirectlyAll if is_possible => {
                    self.replacing = Some(Replacing::Directly);
                    Some(Way::Directly)
                }
                Answer::SkipAll => {
                    self.replacing = Some(Replacing::Skip);
                    None
                }
                _ => None,
            });
        }
    }

    /// Copies a file or link. Unless it goes right over an old file, the target
    /// appears only once it is complete.
    ///
    /// Returns whether that was possible: with [`Way::Resuming`], the target has
    /// to be the beginning of the file. After an error, `unfinished` is what is
    /// there so far. The next attempt goes on with it.
    fn copy_file(
        &mut self,
        copier: &Copier,
        path: &VPath,
        entry: &Entry,
        target: &VPath,
        way: Way,
        unfinished: &mut Option<VPath>,
    ) -> Result<bool> {
        let before = self.progress();
        self.digest.reset();
        let result = match entry.kind {
            Kind::LinkToFile | Kind::LinkToDir => {
                self.begin(path, 0);
                copy_link(copier, entry, target, way).map(|()| true)
            }
            Kind::File => {
                self.begin(path, entry.size);
                if way == Way::Resuming {
                    // The target is not ours, and stays whatever happens.
                    self.resume(copier, path, entry, target, copier.moving)
                        .and_then(|is_whole| Ok(is_whole && self.is_intact(copier, target, entry)?))
                } else {
                    self.write_file(copier, path, entry, target, way, unfinished)
                        .map(|()| true)
                }
            }
            Kind::Dir | Kind::Other => Err(ErrorKind::Unsupported.into()),
        };
        if result.is_err() && (unfinished.is_some() || way == Way::Resuming) {
            self.kept = self.shared.lock().progress.current_done;
        }
        if !matches!(result, Ok(true)) {
            self.rewind(&before);
        }
        result
    }

    fn write_file(
        &mut self,
        copier: &Copier,
        path: &VPath,
        entry: &Entry,
        target: &VPath,
        way: Way,
        unfinished: &mut Option<VPath>,
    ) -> Result<()> {
        let caps = copier.to.caps();
        let appears_complete = caps.has(Caps::APPEARS_COMPLETE);
        let via_part = way != Way::Directly && caps.has(Caps::RENAME) && !appears_complete;
        let mut complete = None;
        if let Some(place) = unfinished.as_ref() {
            let before = self.progress();
            if is_unchanged(copier.from, path, entry)?
                && self.resume(copier, path, entry, place, false)?
            {
                complete = Some(place.clone());
            } else {
                self.rewind(&before);
                self.digest.reset();
                remove_leftover(copier.to, place);
                *unfinished = None;
            }
        }
        let place = match complete {
            Some(place) => place,
            None => {
                let place = if via_part {
                    part_beside(target)
                } else {
                    target.clone()
                };
                let mode = if way == Way::New || via_part {
                    WriteMode::CreateNew
                } else {
                    WriteMode::Overwrite
                };
                let mut begun = via_part;
                let options = WriteOptions {
                    part_of: via_part.then(|| target.clone()),
                    ..WriteOptions::new(mode)
                };
                let result = copier.from.open_read(path, 0).and_then(|mut reader| {
                    self.copy_contents(copier.to, &mut reader, entry, &place, options, &mut begun)
                });
                if begun && !appears_complete {
                    // What was never written to is somebody else's.
                    *unfinished = Some(place.clone());
                }
                result?;
                if !copier.into_archive {
                    keep_attributes(copier, path, &place, entry);
                }
                place
            }
        };
        if !self.is_intact(copier, &place, entry)? {
            // Going on with it would be of no use.
            remove_leftover(copier.to, &place);
            *unfinished = None;
            return Err(ErrorKind::Damaged.into());
        }
        if via_part {
            copier.to.rename(&place, target, way != Way::New)?;
        }
        *unfinished = None;
        Ok(())
    }

    /// Adds what is missing to an incomplete copy. Returns `false` if `place` is
    /// something else. Only the end of it is compared, unless `completely` is
    /// set or copies are verified.
    fn resume(
        &mut self,
        copier: &Copier,
        path: &VPath,
        entry: &Entry,
        place: &VPath,
        completely: bool,
    ) -> Result<bool> {
        if copier.to.caps().has(Caps::WHOLE_FILES) {
            return Ok(false);
        }
        let there = match copier.to.stat(place) {
            Ok(entry) => entry.size,
            Err(error) if error.kind == ErrorKind::NotFound => 0,
            Err(error) => return Err(error),
        };
        if !(1..=entry.size).contains(&there) {
            return Ok(false);
        }
        let start = if completely || self.options.verify {
            0
        } else {
            there.saturating_sub(COMPARED)
        };
        self.add_known(start);
        let mut original = copier.from.open_read(path, start)?;
        let mut copy = copier.to.open_read(place, start)?;
        let is_beginning = is_same(&mut original, &mut copy, there - start, |data| {
            self.add_known(data.len() as u64);
            self.digest.update(data);
            self.checkpoint()
                .map_err(|Stop| ErrorKind::Cancelled.into())
        })?;
        drop(copy);
        if !is_beginning {
            return Ok(false);
        }
        let options = WriteOptions::new(WriteMode::Append);
        let more =
            self.copy_contents(copier.to, &mut original, entry, place, options, &mut false)?;
        // A server that has not noticed yet that a connection is gone can still
        // be writing what came over it.
        let size = copier.to.stat(place)?.size;
        if size != there + more {
            let detail = format!("{size} instead of {} bytes arrived", there + more);
            return Err(VfsError::new(ErrorKind::Other, detail));
        }
        keep_attributes(copier, path, place, entry);
        Ok(true)
    }

    /// Writes the rest of `reader` and returns how much that was. Sets `begun`
    /// as soon as the target is no longer what it was.
    fn copy_contents(
        &mut self,
        to: &dyn Vfs,
        reader: &mut ReadStream,
        entry: &Entry,
        target: &VPath,
        options: WriteOptions,
        begun: &mut bool,
    ) -> Result<u64> {
        let mut buffer = std::mem::take(&mut self.buffer);
        buffer.resize(BUFFER, 0);
        // Opening an old file for writing empties it. Find out before whether
        // there is something to put into it.
        let mut count = self.read(reader, &mut buffer)?;
        // Documents of Google look empty, because they are only made when somebody wants
        // to have them.
        let is_known = count as u64 <= entry.size;
        let size = (is_known && options.mode != WriteMode::Append).then_some(entry.size);
        let mut meta = attributes(to, entry);
        if to.caps().has(Caps::KEEPS_MODIFIED) {
            meta.modified = entry.modified;
        }
        let options = WriteOptions {
            size,
            meta,
            ..options
        };
        let mut writer = to.open_write(target, &options)?;
        *begun = true;
        let mut written = 0;
        while count > 0 {
            writer.write_all(&buffer[..count])?;
            written += count as u64;
            if self.options.verify {
                self.digest.update(&buffer[..count]);
            }
            self.add_bytes(count as u64);
            if self.checkpoint().is_err() {
                return Err(ErrorKind::Cancelled.into());
            }
            count = self.read(reader, &mut buffer)?;
        }
        self.buffer = buffer;
        writer.finish()?;
        Ok(written)
    }

    /// Reads a copy again if the user wants that. Returns whether it is what was
    /// read from the original.
    fn is_intact(&mut self, copier: &Copier, place: &VPath, entry: &Entry) -> Result<bool> {
        if !self.options.verify {
            return Ok(true);
        }
        let expected = self.digest.digest128();
        if copier.into_archive {
            self.unchecked.push((place.clone(), entry.size, expected));
            return Ok(true);
        }
        Ok(self.read_again(copier.to, place)? == expected)
    }

    /// Returns the digest of a copy.
    fn read_again(&mut self, to: &dyn Vfs, place: &VPath) -> Result<u128> {
        self.shared.lock().progress.is_checking = true;
        let mut reader = to.open_check(place)?;
        let mut digest = Xxh3::new();
        let mut buffer = std::mem::take(&mut self.buffer);
        buffer.resize(BUFFER, 0);
        loop {
            let count = self.read(&mut reader, &mut buffer)?;
            if count == 0 {
                break;
            }
            digest.update(&buffer[..count]);
            self.add_bytes(count as u64);
            self.checkpoint().map_err(|Stop| ErrorKind::Cancelled)?;
        }
        self.buffer = buffer;
        Ok(digest.digest128())
    }

    // --- Moving ---

    fn move_items(&mut self, transfer: &Transfer) -> Step<()> {
        let mut to_copy = transfer.items.clone();
        // The originals are deleted when everything else is done.
        let first = transfer.items.first().unwrap_or(&transfer.to.path);
        if !self.agree(&transfer.from, first)? {
            self.shared.lock().progress.skipped += to_copy.len() as u64;
            return Ok(());
        }
        if same_fs(&transfer.from, &transfer.to.fs) {
            self.archive = archive_among(&transfer.from, &transfer.to.fs);
            to_copy = self.rename_items(transfer)?;
            // What was renamed is no longer part of the calculation.
            let progress = &mut self.shared.lock().progress;
            progress.items_total = progress.items_done;
        }
        if to_copy.is_empty() {
            return Ok(());
        }
        self.enter(State::Scanning);
        let nodes = self.scan_items(transfer, &to_copy, true)?;
        self.transfer_nodes(transfer, nodes, true)
    }

    /// Moves by renaming, and returns the items for which that is impossible.
    fn rename_items(&mut self, transfer: &Transfer) -> Step<Vec<VPath>> {
        self.shared.lock().progress.items_total = transfer.items.len() as u64;
        self.enter(State::Running);
        let to = &transfer.to;
        let is_archive = to.fs.origin().is_some();
        // Files on this computer have the same names on both sides.
        let view = if is_archive { &to.fs } else { &transfer.from };
        let view = self.begin_changes(view, &to.path, 0)?;
        let read = match &view {
            Some(view) => {
                self.attempt(&to.path, |_| Names::read_or_create(view.as_ref(), &to.path))?
            }
            None => None,
        };
        let (Some(view), Some(mut listing)) = (view, read) else {
            self.shared.lock().progress.skipped += transfer.items.len() as u64;
            return Ok(Vec::new());
        };
        let fs = view.as_ref();
        let mut to_copy = Vec::new();
        for path in &transfer.items {
            self.begin(path, 0);
            if self.leads_into_itself(transfer, path, true)? {
                continue;
            }
            let Some(entry) = self.attempt(path, |_| fs.stat(path))? else {
                self.shared.lock().progress.skipped += 1;
                continue;
            };
            let name = new_name(transfer, &entry);
            match self.rename_item(fs, path, &entry, &to.path, &mut listing, &name)? {
                Renamed::Yes => self.item_done(),
                Renamed::Skipped => self.shared.lock().progress.skipped += 1,
                Renamed::NeedsCopy => to_copy.push(path.clone()),
            }
        }
        if is_archive && !self.complete(fs, &to.path)? {
            let progress = &mut self.shared.lock().progress;
            progress.skipped += progress.items_done;
            progress.items_done = 0;
        }
        Ok(to_copy)
    }

    fn rename_item(
        &mut self,
        fs: &dyn Vfs,
        path: &VPath,
        entry: &Entry,
        dir: &VPath,
        listing: &mut Names,
        name: &str,
    ) -> Step<Renamed> {
        let mut name = name.to_owned();
        let mut discovered = None;
        loop {
            let target = dir.child(&name);
            if target == *path {
                return Ok(Renamed::Yes);
            }
            let existing = discovered.take().or_else(|| listing.0.get(&name).cloned());
            let replace = match existing {
                None => false,
                Some(existing) => {
                    match self.decide((path, entry), &target, existing, listing, &name, false)? {
                        Decision::Skip | Decision::Resume => return Ok(Renamed::Skipped),
                        Decision::Merge => return self.merge_folder(fs, path, &target),
                        Decision::Put(new, replace) if new == name => replace,
                        Decision::Put(new, _) => {
                            name = new;
                            continue;
                        }
                    }
                }
            };
            let renamed = self.attempt(path, |_| match fs.rename(path, &target, replace) {
                Ok(()) => Ok(Outcome::Done),
                Err(e) if e.kind == ErrorKind::CrossDevice => Ok(Outcome::OtherDevice),
                Err(e) if e.kind == ErrorKind::AlreadyExists && !replace => {
                    fs.stat(&target).map(Outcome::Exists)
                }
                Err(error) => Err(error),
            })?;
            return Ok(match renamed {
                None => Renamed::Skipped,
                Some(Outcome::Done) => {
                    listing.insert(entry, &name);
                    Renamed::Yes
                }
                Some(Outcome::OtherDevice) => Renamed::NeedsCopy,
                Some(Outcome::Exists(entry)) => {
                    discovered = Some(entry);
                    continue;
                }
            });
        }
    }

    /// Moves the contents of a folder into an existing one.
    fn merge_folder(&mut self, fs: &dyn Vfs, path: &VPath, target: &VPath) -> Step<Renamed> {
        let read = self.attempt(path, |_| Ok((fs.list(path)?, Names::read(fs, target)?)))?;
        let Some((entries, mut listing)) = read else {
            return Ok(Renamed::Skipped);
        };
        let mut complete = true;
        for entry in entries {
            let from = path.child(&entry.name);
            self.begin(&from, 0);
            match self.rename_item(fs, &from, &entry, target, &mut listing, &entry.name)? {
                Renamed::Yes => {}
                Renamed::Skipped => complete = false,
                // The rest of this folder is on the same device, so copy it all.
                Renamed::NeedsCopy => return Ok(Renamed::NeedsCopy),
            }
        }
        if !complete {
            return Ok(Renamed::Skipped);
        }
        Ok(match self.attempt(path, |_| fs.remove_dir(path))? {
            Some(()) => Renamed::Yes,
            None => Renamed::Skipped,
        })
    }

    // --- Deleting ---

    fn delete(&mut self, fs: &Arc<dyn Vfs>, items: &[VPath]) -> Step<()> {
        self.enter(State::Scanning);
        let place = items.first().cloned().unwrap_or_else(VPath::root);
        let Some(view) = self.begin_changes(fs, &place, 0)? else {
            self.shared.lock().progress.skipped += items.len() as u64;
            return Ok(());
        };
        let is_archive = fs.origin().is_some();
        let fs = view.as_ref();
        let mut nodes = Vec::new();
        for path in items {
            if let Some(node) = self.scan(fs, path, Links::Keep)? {
                nodes.push((path, node));
            }
        }
        // Progress of deleting is a matter of items, not of bytes.
        self.shared.lock().progress.bytes_total = 0;
        self.enter(State::Running);
        for (path, node) in &nodes {
            self.delete_node(fs, path, node)?;
        }
        if is_archive && !self.complete(fs, &VPath::root())? {
            let progress = &mut self.shared.lock().progress;
            progress.skipped += progress.items_done;
            progress.items_done = 0;
        }
        Ok(())
    }

    fn delete_node(&mut self, fs: &dyn Vfs, path: &VPath, node: &Node) -> Step<bool> {
        let mut complete = true;
        for child in &node.children {
            complete &= self.delete_node(fs, &path.child(&child.entry.name), child)?;
        }
        if !complete {
            // Something inside stays because the user said so.
            return Ok(false);
        }
        self.begin(path, 0);
        let deleted = self.attempt(path, |_| {
            let result = if node.entry.kind == Kind::Dir {
                fs.remove_dir(path)
            } else {
                fs.remove_file(path)
            };
            match result {
                // Somebody else was faster.
                Err(error) if error.kind == ErrorKind::NotFound => Ok(()),
                result => result,
            }
        })?;
        match deleted {
            Some(()) => self.item_done(),
            None => self.shared.lock().progress.skipped += 1,
        }
        Ok(deleted.is_some())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Links {
    /// Links are items of their own.
    Keep,
    /// The target cannot have the same links, so files take their place.
    Follow,
    /// The user wants what they lead to, also inside of folders.
    FollowAll,
}

struct Copier<'a> {
    from: &'a dyn Vfs,
    to: &'a dyn Vfs,
    same_fs: bool,
    /// Whether the target takes effect as a whole.
    into_archive: bool,
    /// Whether links stay links.
    keeps_links: bool,
    /// Whether to delete each original once its copy is complete.
    moving: bool,
    /// Whether to do that only after everything else.
    deletes_later: bool,
}

enum Renamed {
    Yes,
    Skipped,
    /// The target is on another device.
    NeedsCopy,
}

enum Outcome {
    Done,
    OtherDevice,
    Exists(Entry),
}

/// Whether the connection is lost, which may come back.
fn is_lost(error: &VfsError) -> bool {
    matches!(error.kind, ErrorKind::ConnectionFailed | ErrorKind::Timeout)
}

/// Where the archive `to` is, if that is in `from`.
fn archive_among(from: &Arc<dyn Vfs>, to: &Arc<dyn Vfs>) -> Option<VPath> {
    let (fs, path) = to.origin()?;
    same_fs(&fs, from).then_some(path)
}

/// Files of an archive are read fastest in the order that they are stored in, which is
/// that of its lists.
fn in_stored_order(fs: &dyn Vfs, items: &[VPath]) -> Vec<VPath> {
    let mut items = items.to_vec();
    if items.len() < 2 || fs.origin().is_none() {
        return items;
    }
    let mut places = HashMap::new();
    let folders: BTreeSet<_> = items.iter().filter_map(VPath::parent).collect();
    for folder in folders {
        // Whatever is wrong with it turns up later.
        for entry in fs.list(&folder).unwrap_or_default() {
            places.insert(folder.child(&entry.name), places.len());
        }
    }
    items.sort_by_key(|path| places.get(path).copied());
    items
}

fn new_name(transfer: &Transfer, entry: &Entry) -> String {
    match &transfer.new_name {
        Some(name) if transfer.items.len() == 1 => name.clone(),
        _ => entry.name.clone(),
    }
}

fn totals(nodes: &[Node]) -> (u64, u64) {
    nodes.iter().fold((0, 0), |(items, bytes), node| {
        let (inner_items, inner_bytes) = totals(&node.children);
        let own = if node.entry.kind == Kind::File {
            node.entry.size
        } else {
            0
        };
        (items + 1 + inner_items, bytes + own + inner_bytes)
    })
}

/// Creates the same link at the target.
fn copy_link(copier: &Copier, entry: &Entry, target: &VPath, way: Way) -> Result<()> {
    let link = entry.link_target.as_deref().filter(|_| copier.keeps_links);
    let link = link
        .ok_or_else(|| VfsError::new(ErrorKind::Unsupported, "a link to a folder is not copied"))?;
    if way == Way::New {
        copier.to.create_symlink(target, link)?;
        if copier.into_archive {
            set_attributes(copier.to, target, entry);
        }
        return Ok(());
    }
    if way == Way::Directly || copier.into_archive || !copier.to.caps().has(Caps::RENAME) {
        copier.to.remove_file(target)?;
        return copier.to.create_symlink(target, link);
    }
    let place = part_beside(target);
    copier.to.create_symlink(&place, link)?;
    copier.to.rename(&place, target, true).inspect_err(|_| {
        remove_leftover(copier.to, &place);
    })
}

/// Removes what is left of a copy that was given up.
fn remove_leftover(fs: &dyn Vfs, place: &VPath) {
    match fs.remove_file(place) {
        Err(error) if error.kind != ErrorKind::NotFound => {
            log::info!("cannot remove {place}: {error}");
        }
        _ => {}
    }
}

/// Whether the original is still what it was when the copy began.
fn is_unchanged(fs: &dyn Vfs, path: &VPath, before: &Entry) -> Result<bool> {
    let is_same = |now: &Entry| (now.size, now.modified) == (before.size, before.modified);
    if is_same(&fs.stat(path)?) {
        return Ok(true);
    }
    // Some servers tell the time less precisely when they list a folder.
    let folder = path.parent().unwrap_or_else(VPath::root);
    let entries = fs.list(&folder)?;
    let now = entries
        .iter()
        .find(|entry| Some(&*entry.name) == path.name());
    Ok(now.is_some_and(is_same))
}

/// Whether both could be one file that is reached in different ways, such as a
/// hard link, or a share that is mounted as well. Writing over such a file
/// would empty it before it is read.
fn may_be_same_file(copier: &Copier, source: (&VPath, &Entry), target: (&VPath, &Entry)) -> bool {
    let native = (
        copier.from.native_path(source.0),
        copier.to.native_path(target.0),
    );
    if let (Some(source), Some(target)) = native {
        return same_file::is_same_file(source, target).unwrap_or(true);
    }
    if source.1.size != target.1.size {
        return false;
    }
    match (source.1.modified, target.1.modified) {
        // Servers often know the time in whole seconds only.
        (Some(a), Some(b)) => a.abs_diff(b) <= 2000,
        _ => true,
    }
}

/// Gives a copy what the original has besides its contents, where possible. A
/// failure is no reason to give up on a file that arrived.
fn keep_attributes(copier: &Copier, original: &VPath, copy: &VPath, entry: &Entry) {
    let native = (
        copier.from.native_path(original),
        copier.to.native_path(copy),
    );
    // Before the permissions, which may forbid it.
    if let (Some(from), Some(to)) = native
        && let Err(error) = LocalFs::copy_extras(&from, &to)
    {
        log::info!("cannot copy extended attributes to {copy}: {error}");
    }
    set_attributes(copier.to, copy, entry);
}

fn set_attributes(fs: &dyn Vfs, path: &VPath, entry: &Entry) {
    let change = attributes(fs, entry);
    if change != MetaChange::default()
        && let Err(error) = fs.set_meta(path, &change)
    {
        log::info!("cannot set attributes of {path}: {error}");
    }
}

/// What a copy can keep of the original.
fn attributes(fs: &dyn Vfs, entry: &Entry) -> MetaChange {
    let caps = fs.caps();
    // A program must not run with the rights of whoever copied it.
    let is_risky = entry.kind == Kind::File && fs.origin().is_none();
    let mode = entry.mode.filter(|_| caps.has(Caps::SET_MODE));
    // Where there are permissions, the marks only repeat them, and what the name says.
    let has_marks = caps.has(Caps::SET_MARKS) && entry.mode.is_none();
    let is_hidden = entry.hidden && !entry.name.starts_with('.');
    MetaChange {
        modified: entry.modified.filter(|_| caps.has(Caps::SET_MODIFIED)),
        mode: mode.map(|mode| if is_risky { mode & !0o6000 } else { mode }),
        readonly: (has_marks && entry.readonly && entry.kind == Kind::File).then_some(true),
        hidden: (has_marks && is_hidden).then_some(true),
    }
}
