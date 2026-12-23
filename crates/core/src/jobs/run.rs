//! The work of a job.

use super::{Action, Answer, Question, Shared, State, Transfer};
use crate::{Location, location::same_fs, trash::trash};
use ferro_vfs::*;
use std::{
    collections::{HashMap, HashSet},
    io::{self, Read, Write},
    sync::{
        PoisonError,
        atomic::{AtomicU32, Ordering},
    },
    time::Instant,
};

/// Bytes to move at once.
const BUFFER: usize = 1 << 20;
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
        buffer: Vec::new(),
        speed_mark: (Instant::now(), 0),
    };
    match action {
        Action::Copy(transfer) => runner.copy(transfer),
        Action::Move(transfer) => runner.move_items(transfer),
        Action::Delete { fs, items } => runner.delete(fs.as_ref(), items),
        Action::Trash { fs, items } => runner.trash(fs.as_ref(), items),
    }
}

/// An item together with everything in it.
struct Node {
    entry: Entry,
    children: Vec<Node>,
    /// This is a link to a folder, and the contents are those of the folder.
    followed: bool,
}

/// What is in the folder that receives files.
#[derive(Default)]
struct Listing(HashMap<String, Entry>);

impl Listing {
    fn read(fs: &dyn Vfs, dir: &VPath) -> Result<Self> {
        let entries = fs.list(dir)?.into_iter();
        Ok(Self(entries.map(|e| (e.name.clone(), e)).collect()))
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
        self.0.insert(name.to_owned(), entry);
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
            .find(|name| !self.0.contains_key(name))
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
}

/// What to do with one item.
enum Decision {
    Skip,
    /// Put it under this name, replacing what is there if the flag is set.
    Put(String, bool),
    /// Both are folders.
    Merge,
}

struct Runner<'a> {
    shared: &'a Shared,
    /// Kinds of errors the user no longer wants to hear about.
    ignored: HashSet<ErrorKind>,
    rule: Option<Rule>,
    buffer: Vec<u8>,
    speed_mark: (Instant, u64),
}

impl Runner<'_> {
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

    fn add_bytes(&mut self, count: u64) {
        let progress = &mut self.shared.lock().progress;
        progress.current_done += count;
        progress.bytes_done += count;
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
            let error = match work(self) {
                Ok(value) => return Ok(Some(value)),
                Err(error) => error,
            };
            // A cancelled transfer ends with an error too.
            self.checkpoint()?;
            if self.ignored.contains(&error.kind) {
                return Ok(None);
            }
            let kind = error.kind;
            let path = path.clone();
            match self.ask(Question::Failed { path, error })? {
                Answer::Retry => {}
                Answer::SkipAll => {
                    self.ignored.insert(kind);
                    return Ok(None);
                }
                _ => return Ok(None),
            }
        }
    }

    // --- Finding out what there is to do ---

    /// Reads an item and everything in it.
    fn scan(&mut self, fs: &dyn Vfs, path: &VPath, links: Links) -> Step<Option<Node>> {
        self.begin(path, 0);
        let Some(mut entry) = self.attempt(path, |_| fs.stat(path))? else {
            self.shared.lock().progress.skipped += 1;
            return Ok(None);
        };
        // Links to folders are followed only if the user chose them directly:
        // inside a folder they may lead back to where they are.
        let followed = links == Links::Follow && entry.kind == Kind::LinkToDir;
        if followed {
            entry.kind = Kind::Dir;
        }
        let node = self.scan_entry(fs, path, entry, links)?;
        Ok(node.map(|node| Node { followed, ..node }))
    }

    fn scan_entry(
        &mut self,
        fs: &dyn Vfs,
        path: &VPath,
        mut entry: Entry,
        links: Links,
    ) -> Step<Option<Node>> {
        if links == Links::Follow && entry.kind == Kind::LinkToFile {
            entry.kind = Kind::File;
        }
        let mut children = Vec::new();
        if entry.kind == Kind::Dir {
            self.begin(path, 0);
            let Some(entries) = self.attempt(path, |_| fs.list(path))? else {
                self.shared.lock().progress.skipped += 1;
                return Ok(None);
            };
            for entry in entries {
                let path = path.child(&entry.name);
                children.extend(self.scan_entry(fs, &path, entry, links)?);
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
            followed: false,
        }))
    }

    // --- Copying ---

    fn copy(&mut self, transfer: &Transfer) -> Step<()> {
        self.enter(State::Scanning);
        let nodes = self.scan_items(transfer, &transfer.items)?;
        self.transfer_nodes(transfer, nodes, false)
    }

    fn scan_items<'t>(
        &mut self,
        transfer: &Transfer,
        items: impl IntoIterator<Item = &'t VPath>,
    ) -> Step<Vec<(VPath, Node)>> {
        // Where a link on a server leads makes no sense anywhere else.
        let links = if same_fs(&transfer.from, &transfer.to.fs)
            && transfer.to.fs.caps().has(Caps::SYMLINK)
        {
            Links::Keep
        } else {
            Links::Follow
        };
        let mut nodes = Vec::new();
        for path in items {
            if self.leads_into_itself(transfer, path)? {
                continue;
            }
            if let Some(node) = self.scan(transfer.from.as_ref(), path, links)? {
                nodes.push((path.clone(), node));
            }
        }
        Ok(nodes)
    }

    /// Refuses to put a folder into itself.
    fn leads_into_itself(&mut self, transfer: &Transfer, path: &VPath) -> Step<bool> {
        let inside = same_fs(&transfer.from, &transfer.to.fs) && transfer.to.path.starts_with(path);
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
        self.check_space(&transfer.to)?;
        self.enter(State::Running);
        self.speed_mark = (Instant::now(), 0);
        let to = &transfer.to;
        let Some(mut listing) = self.attempt(&to.path, |_| {
            Listing::read_or_create(to.fs.as_ref(), &to.path)
        })?
        else {
            nodes.iter().for_each(|(_, node)| self.skip(node));
            return Ok(());
        };
        for (path, node) in &nodes {
            let name = new_name(transfer, &node.entry);
            let copier = Copier {
                from: transfer.from.as_ref(),
                to: to.fs.as_ref(),
                same_fs: same_fs(&transfer.from, &to.fs),
                moving,
            };
            self.put(&copier, path, node, &to.path, &mut listing, &name)?;
        }
        self.enter(State::Finishing);
        self.attempt(&to.path, |_| to.fs.sync(&to.path))?;
        Ok(())
    }

    /// Asks before starting something that cannot succeed.
    fn check_space(&mut self, to: &Location) -> Step<()> {
        if !to.fs.caps().has(Caps::SPACE) {
            return Ok(());
        }
        let needed = self.shared.lock().progress.bytes_total;
        match to.fs.space(&to.path) {
            Ok(space) if space.free < needed => {
                let free = space.free;
                self.ask(Question::NoSpace { needed, free })?;
            }
            Ok(_) => {}
            Err(error) => log::info!("free space unknown: {error}"),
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
        listing: &mut Listing,
        name: &str,
    ) -> Step<bool> {
        if copier.moving && node.followed {
            // The contents belong to another place. Only the link goes away.
            let copier = Copier {
                moving: false,
                ..*copier
            };
            let complete = self.put(&copier, path, node, dir, listing, name)?;
            return Ok(complete
                && self
                    .attempt(path, |_| copier.from.remove_file(path))?
                    .is_some());
        }
        let mut name = name.to_owned();
        let mut discovered = None;
        loop {
            let target = dir.child(&name);
            let onto_itself = copier.same_fs && target == *path;
            let existing = discovered.take().or_else(|| listing.0.get(&name).cloned());
            let decision = match existing {
                None => Decision::Put(name.clone(), false),
                Some(_) if onto_itself && copier.moving => Decision::Skip,
                // Copying to the same place asks for a duplicate.
                Some(_) if onto_itself => {
                    Decision::Put(listing.free_name(&node.entry, &name), false)
                }
                Some(existing) => self.decide(&node.entry, &target, existing, listing, &name)?,
            };
            let replace = match decision {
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
                    if listing.0.contains_key(&name) {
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
            let copied = self.attempt(path, |runner| {
                match runner.copy_file(copier, path, &node.entry, &target, replace) {
                    Err(e) if e.kind == ErrorKind::AlreadyExists && !replace => {
                        copier.to.stat(&target).map(Some)
                    }
                    result => result.map(|()| None),
                }
            })?;
            match copied {
                None => {
                    self.skip(node);
                    return Ok(false);
                }
                Some(Some(entry)) => {
                    discovered = Some(entry);
                    continue;
                }
                Some(None) => {}
            }
            listing.insert(&node.entry, &name);
            if copier.moving
                && self
                    .attempt(path, |_| copier.from.remove_file(path))?
                    .is_none()
            {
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
        let mut listing = Listing::default();
        if !created {
            let read = self.attempt(target, |_| Listing::read(copier.to, target))?;
            let Some(read) = read else {
                self.skip(node);
                return Ok(false);
            };
            listing = read;
        }
        let mut complete = true;
        for child in &node.children {
            let name = &child.entry.name;
            complete &= self.put(copier, &path.child(name), child, target, &mut listing, name)?;
        }
        if created {
            keep_attributes(copier.to, target, &node.entry);
        }
        if copier.moving && complete {
            complete = self
                .attempt(path, |_| copier.from.remove_dir(path))?
                .is_some();
        }
        self.item_done();
        Ok(complete)
    }

    /// Finds out what to do about an existing target.
    fn decide(
        &mut self,
        source: &Entry,
        path: &VPath,
        target: Entry,
        listing: &Listing,
        name: &str,
    ) -> Step<Decision> {
        if source.kind == Kind::Dir && target.kind.is_dir_like() {
            return Ok(Decision::Merge);
        }
        let replaceable = source.kind != Kind::Dir && target.kind != Kind::Dir;
        // Without both times nobody can tell which one is older.
        let older = matches!((target.modified, source.modified), (Some(t), Some(s)) if t < s);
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
            _ => {}
        }
        let answer = self.ask(Question::Exists {
            source: source.clone(),
            target,
            path: path.clone(),
            replaceable,
            suggestion,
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

    /// Copies a file or link. The target appears only once it is complete.
    fn copy_file(
        &mut self,
        copier: &Copier,
        path: &VPath,
        entry: &Entry,
        target: &VPath,
        replace: bool,
    ) -> Result<()> {
        match entry.kind {
            Kind::LinkToFile | Kind::LinkToDir => {
                self.begin(path, 0);
                let link = entry.link_target.as_deref().filter(|_| copier.same_fs);
                let link = link.ok_or_else(|| {
                    VfsError::new(ErrorKind::Unsupported, "a link to a folder is not copied")
                })?;
                if replace {
                    copier.to.remove_file(target)?;
                }
                return copier.to.create_symlink(target, link);
            }
            Kind::File => {}
            Kind::Dir | Kind::Other => return Err(ErrorKind::Unsupported.into()),
        }
        self.begin(path, entry.size);
        let via_part = copier.to.caps().has(Caps::RENAME);
        let part = if via_part {
            part_beside(target)
        } else {
            target.clone()
        };
        let before = self.shared.lock().progress.bytes_done;
        let result = self.copy_contents(copier, path, entry, &part, replace && !via_part);
        let result = result.and_then(|()| {
            keep_attributes(copier.to, &part, entry);
            if via_part {
                copier.to.rename(&part, target, replace)
            } else {
                Ok(())
            }
        });
        if let Err(error) = &result {
            // Without a part file, an existing target is somebody else's.
            if (via_part || error.kind != ErrorKind::AlreadyExists)
                && let Err(leftover) = copier.to.remove_file(&part)
            {
                log::info!("cannot remove {part}: {leftover}");
            }
            self.shared.lock().progress.bytes_done = before;
        }
        result
    }

    fn copy_contents(
        &mut self,
        copier: &Copier,
        path: &VPath,
        entry: &Entry,
        target: &VPath,
        replace: bool,
    ) -> Result<()> {
        let mut reader = copier.from.open_read(path, 0)?;
        let mode = if replace {
            WriteMode::Overwrite
        } else {
            WriteMode::CreateNew
        };
        let mut writer = copier.to.open_write(
            target,
            &WriteOptions {
                mode,
                size: Some(entry.size),
            },
        )?;
        let mut buffer = std::mem::take(&mut self.buffer);
        buffer.resize(BUFFER, 0);
        let result = loop {
            if self.checkpoint().is_err() {
                break Err(ErrorKind::Cancelled.into());
            }
            let count = match reader.read(&mut buffer) {
                Ok(0) => break Ok(()),
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => break Err(error.into()),
            };
            if let Err(error) = writer.write_all(&buffer[..count]) {
                break Err(error.into());
            }
            self.add_bytes(count as u64);
        };
        self.buffer = buffer;
        result.and_then(|()| writer.finish())
    }

    // --- Moving ---

    fn move_items(&mut self, transfer: &Transfer) -> Step<()> {
        let mut to_copy = transfer.items.clone();
        if same_fs(&transfer.from, &transfer.to.fs) {
            to_copy = self.rename_items(transfer)?;
            // What was renamed is no longer part of the calculation.
            let progress = &mut self.shared.lock().progress;
            progress.items_total = progress.items_done;
        }
        if to_copy.is_empty() {
            return Ok(());
        }
        self.enter(State::Scanning);
        let nodes = self.scan_items(transfer, &to_copy)?;
        self.transfer_nodes(transfer, nodes, true)
    }

    /// Moves by renaming, and returns the items for which that is impossible.
    fn rename_items(&mut self, transfer: &Transfer) -> Step<Vec<VPath>> {
        self.shared.lock().progress.items_total = transfer.items.len() as u64;
        self.enter(State::Running);
        let (fs, to) = (transfer.from.as_ref(), &transfer.to);
        let read = self.attempt(&to.path, |_| {
            Listing::read_or_create(to.fs.as_ref(), &to.path)
        })?;
        let Some(mut listing) = read else {
            self.shared.lock().progress.skipped += transfer.items.len() as u64;
            return Ok(Vec::new());
        };
        let mut to_copy = Vec::new();
        for path in &transfer.items {
            self.begin(path, 0);
            if self.leads_into_itself(transfer, path)? {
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
        Ok(to_copy)
    }

    fn rename_item(
        &mut self,
        fs: &dyn Vfs,
        path: &VPath,
        entry: &Entry,
        dir: &VPath,
        listing: &mut Listing,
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
                Some(existing) => match self.decide(entry, &target, existing, listing, &name)? {
                    Decision::Skip => return Ok(Renamed::Skipped),
                    Decision::Merge => return self.merge_folder(fs, path, &target),
                    Decision::Put(new, replace) if new == name => replace,
                    Decision::Put(new, _) => {
                        name = new;
                        continue;
                    }
                },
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
        let read = self.attempt(path, |_| Ok((fs.list(path)?, Listing::read(fs, target)?)))?;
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

    fn delete(&mut self, fs: &dyn Vfs, items: &[VPath]) -> Step<()> {
        self.enter(State::Scanning);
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

    fn trash(&mut self, fs: &dyn Vfs, items: &[VPath]) -> Step<()> {
        self.shared.lock().progress.items_total = items.len() as u64;
        self.enter(State::Running);
        for path in items {
            self.begin(path, 0);
            let done = self.attempt(path, |_| {
                let native = fs.native_path(path).ok_or(ErrorKind::Unsupported)?;
                trash(&native)
            })?;
            match done {
                Some(()) => self.item_done(),
                None => self.shared.lock().progress.skipped += 1,
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Links {
    /// Links are items of their own.
    Keep,
    /// The target cannot have the same links, so files take their place.
    Follow,
}

struct Copier<'a> {
    from: &'a dyn Vfs,
    to: &'a dyn Vfs,
    same_fs: bool,
    /// Whether to delete each original once its copy is complete.
    moving: bool,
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

/// Name for an incomplete file next to its final place. The original name is
/// left out because it may already be as long as names can be.
fn part_beside(target: &VPath) -> VPath {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let folder = target.parent().unwrap_or_else(VPath::root);
    folder.child(&format!(".{:x}-{number:x}.ferro-part", std::process::id()))
}

/// Gives a copy the time and permissions of the original, where possible. A
/// failure is no reason to give up on a file that arrived.
fn keep_attributes(fs: &dyn Vfs, path: &VPath, entry: &Entry) {
    let caps = fs.caps();
    let change = MetaChange {
        modified: entry.modified.filter(|_| caps.has(Caps::SET_MODIFIED)),
        mode: entry.mode.filter(|_| caps.has(Caps::SET_MODE)),
    };
    if change != MetaChange::default()
        && let Err(error) = fs.set_meta(path, &change)
    {
        log::info!("cannot set attributes of {path}: {error}");
    }
}
