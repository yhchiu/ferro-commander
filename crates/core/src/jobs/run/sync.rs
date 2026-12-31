//! Carrying out a plan for two folders.

use super::*;
use crate::sync::{Item, Pair, Plan, Side, Step as Wanted};

/// The folders on the way to the one that is being worked on, with what is in them. Plans
/// go through a tree folder by folder, so every one is read only once.
#[derive(Default)]
struct Folders(Vec<(VPath, Names)>);

/// What a side has to go through before it is as planned.
struct Changing<'a> {
    plan: &'a Plan,
    side: Side,
    /// Where the changes are made.
    view: Arc<dyn Vfs>,
}

impl Runner<'_> {
    pub(super) fn sync(&mut self, plan: &Plan, trash: bool) -> Step<()> {
        let totals = plan.totals();
        for side in Side::BOTH {
            let place = &plan.places[side];
            match self.prepare(&place.fs, std::slice::from_ref(&place.path))? {
                Readiness::Ready => {}
                Readiness::Refused => return Err(Stop),
                Readiness::Skipped => {
                    self.shared.lock().progress.skipped +=
                        items(&totals.copies) + totals.deleted.left + totals.deleted.right;
                    return Ok(());
                }
            }
        }
        let count = |side: Side| totals.copies[side].items + totals.deleted[side];
        for side in Side::BOTH.into_iter().filter(|side| count(*side) > 0) {
            let place = &plan.places[side];
            if !self.agree(&place.fs, &place.path)? {
                self.shared.lock().progress.skipped += count(Side::Left) + count(Side::Right);
                return Ok(());
            }
        }
        {
            let progress = &mut self.shared.lock().progress;
            progress.items_total =
                items(&totals.copies) + totals.deleted.left + totals.deleted.right;
            progress.bytes_total = totals.copies.left.bytes + totals.copies.right.bytes;
        }
        for side in Side::BOTH {
            if count(side) > 0 {
                self.sync_side(plan, side, trash, count(side))?;
            }
        }
        Ok(())
    }

    /// Makes all changes on one side.
    fn sync_side(&mut self, plan: &Plan, side: Side, trash: bool, count: u64) -> Step<()> {
        let place = &plan.places[side];
        let before = self.progress();
        let copies = plan.items().iter();
        let copies = copies.filter(|item| item.step == Wanted::Copy(side));
        let bytes = copies.map(Item::bytes).sum();
        let Some(view) = self.begin_changes(&place.fs, &place.path, bytes)? else {
            self.shared.lock().progress.skipped += count;
            return Ok(());
        };
        self.shared.lock().progress.package = usize::from(side == Side::Right);
        let changing = Changing { plan, side, view };
        self.enter(State::Running);
        // What goes makes room for what comes.
        if trash && place.fs.caps().has(Caps::LOCAL) {
            self.trash_planned(&changing)?;
        } else {
            self.delete_planned(&changing)?;
        }
        self.copy_planned(&changing)?;
        let is_complete = self.complete(&*changing.view, &place.path)?;
        // Others can change the archive again.
        drop(changing);
        if !is_complete && place.fs.origin().is_some() {
            // Nothing of it is there.
            let progress = &mut self.shared.lock().progress;
            progress.skipped = before.skipped + count;
            progress.items_done = before.items_done;
            self.unchecked.clear();
            return Ok(());
        }
        self.check_archive(&*place.fs)?;
        Ok(())
    }

    /// Reads the folder of an item, or `None` if the user goes on without it.
    fn folder_of(
        &mut self,
        fs: &dyn Vfs,
        path: &VPath,
        folders: &mut Folders,
    ) -> Step<Option<Names>> {
        let folder = path.parent().unwrap_or_else(VPath::root);
        while let Some((open, names)) = folders.0.last() {
            if *open == folder {
                return Ok(Some(names.clone()));
            }
            if folder.starts_with(open) {
                break;
            }
            folders.0.pop();
        }
        let names = self.attempt(&folder, |_| Names::read(fs, &folder))?;
        if let Some(names) = &names {
            folders.0.push((folder, names.clone()));
        }
        Ok(names)
    }

    /// Finds an item that will be deleted. `None` means that it stays, and `Some(None)` that
    /// it is gone already.
    fn find_doomed(
        &mut self,
        changing: &Changing,
        item: &Item,
        folders: &mut Folders,
    ) -> Step<Option<Option<Entry>>> {
        let path = &item.paths[changing.side];
        let Some(names) = self.folder_of(&*changing.view, path, folders)? else {
            return Ok(None);
        };
        let planned = item.entries[changing.side].as_ref();
        let name = path.name().unwrap_or_default();
        let folder = path.parent().unwrap_or_else(VPath::root);
        let mut known = Some(names);
        self.attempt(path, |_| {
            let names = match known.take() {
                Some(names) => names,
                None => Names::read(&*changing.view, &folder)?,
            };
            match (planned, names.0.get(name)) {
                // The user has not seen what is there now.
                (Some(planned), Some(found)) if !is_as_planned(planned, found) => Err(changed()),
                (_, found) => Ok(found.cloned()),
            }
        })
    }

    fn delete_planned(&mut self, changing: &Changing) -> Step<()> {
        let items = changing.plan.items();
        let fs = &*changing.view;
        let mut folders = Folders::default();
        // Folders in which something stays, by index.
        let mut kept = HashSet::new();
        // Backwards, so that the contents of a folder go before the folder.
        for (index, item) in items.iter().enumerate().rev() {
            if item.step != Wanted::Delete(changing.side) {
                continue;
            }
            self.checkpoint()?;
            let path = &item.paths[changing.side];
            self.begin(path, 0);
            let mut is_gone = false;
            if !kept.contains(&index)
                && let Some(found) = self.find_doomed(changing, item, &mut folders)?
            {
                let deleted = self.attempt(path, |_| {
                    let result = match &found {
                        None => Ok(()),
                        Some(entry) if entry.kind == Kind::Dir => fs.remove_dir(path),
                        Some(_) => fs.remove_file(path),
                    };
                    match result {
                        // Somebody else was faster.
                        Err(error) if error.kind == ErrorKind::NotFound => Ok(()),
                        result => result,
                    }
                })?;
                is_gone = deleted.is_some();
            }
            if is_gone {
                self.item_done();
            } else {
                self.shared.lock().progress.skipped += 1;
                kept.extend(item.folder);
            }
        }
        Ok(())
    }

    /// Moves whole folders to the trash, and with them everything in them.
    fn trash_planned(&mut self, changing: &Changing) -> Step<()> {
        let mut folders = Folders::default();
        let mut next = 0;
        while let Some(item) = changing.plan.items().get(next) {
            let index = next;
            next += 1;
            if item.step != Wanted::Delete(changing.side) {
                continue;
            }
            let inside = changing.plan.inside(index);
            next = inside.end;
            let count = 1 + inside.len() as u64;
            let path = &item.paths[changing.side];
            self.begin(path, 0);
            let found = self.find_doomed(changing, item, &mut folders)?;
            let done = match found {
                None => None,
                Some(None) => Some(()),
                Some(Some(_)) => self.attempt(path, |_| {
                    let native = changing.view.native_path(path);
                    trash(&native.ok_or(ErrorKind::Unsupported)?)
                })?,
            };
            let progress = &mut self.shared.lock().progress;
            match done {
                Some(()) => progress.items_done += count,
                None => progress.skipped += count,
            }
        }
        Ok(())
    }

    fn copy_planned(&mut self, changing: &Changing) -> Step<()> {
        let &Changing {
            plan,
            side,
            ref view,
        } = changing;
        let (target, source) = (&plan.places[side], &plan.places[side.other()]);
        let is_wanted = |item: &Item| item.step == Wanted::Copy(side);
        if !plan.items().iter().any(is_wanted) {
            return Ok(());
        }
        let same_fs = same_fs(&source.fs, &target.fs);
        let into_archive = target.fs.origin().is_some();
        // Within an archive, everything has to happen in the same view of it.
        let from = match same_fs && into_archive {
            true => view,
            false => &source.fs,
        };
        let caps = view.caps();
        self.can_replace = caps.has(Caps::RENAME) || !caps.has(Caps::APPEARS_COMPLETE);
        let copier = Copier {
            from: from.as_ref(),
            to: view.as_ref(),
            same_fs,
            into_archive,
            keeps_links: keeps_links(&source.fs, &target.fs),
            moving: false,
            deletes_later: false,
        };
        self.check_planned_space(plan, side)?;
        self.speed_mark = (Instant::now(), 0);
        let (mut sources, mut targets) = (Folders::default(), Folders::default());
        let mut next = 0;
        while let Some(item) = plan.items().get(next) {
            let index = next;
            next += 1;
            if !is_wanted(item) {
                continue;
            }
            next = plan.inside(index).end;
            let path = &item.paths[side.other()];
            let node = self.planned_node(changing, &copier, index, &mut sources)?;
            let target = &item.paths[side];
            let (Some(node), Some(mut names)) =
                (node, self.folder_of(copier.to, target, &mut targets)?)
            else {
                let inside = plan.items()[index..next].iter();
                let count = inside.filter(|item| is_wanted(item)).count() as u64;
                self.shared.lock().progress.skipped += count;
                continue;
            };
            let name = target.name().unwrap_or_default();
            // The user has agreed to replace this file, but not any other.
            let is_agreed = match (&item.entries[side], names.0.get(name)) {
                (Some(planned), Some(found)) => is_as_planned(planned, found),
                _ => false,
            };
            let rule = self.rule;
            if is_agreed {
                self.rule = Some(Rule::Overwrite);
            }
            let folder = target.parent().unwrap_or_else(VPath::root);
            self.put(&copier, path, &node, &folder, &mut names, name)?;
            if is_agreed {
                self.rule = rule;
            }
        }
        Ok(())
    }

    /// Finds the original of an item, and of everything in it that will be copied as well.
    fn planned_node(
        &mut self,
        changing: &Changing,
        copier: &Copier,
        index: usize,
        folders: &mut Folders,
    ) -> Step<Option<Node>> {
        let item = &changing.plan.items()[index];
        let path = &item.paths[changing.side.other()];
        let Some(names) = self.folder_of(copier.from, path, folders)? else {
            return Ok(None);
        };
        let planned = item.entries[changing.side.other()].as_ref();
        let mut found = names.0.get(path.name().unwrap_or_default()).cloned();
        let entry = self.attempt(path, |_| {
            let mut entry = match found.take() {
                Some(entry) => entry,
                None => copier.from.stat(path)?,
            };
            if !copier.keeps_links && entry.kind == Kind::LinkToFile {
                entry.kind = Kind::File;
            }
            // Another version of a file is just newer, but this is something else.
            match planned.is_some_and(|planned| planned.kind == entry.kind) {
                true => Ok(entry),
                false => Err(changed()),
            }
        })?;
        let Some(entry) = entry else {
            return Ok(None);
        };
        let mut children = Vec::new();
        for inner in changing.plan.inside(index) {
            let item = &changing.plan.items()[inner];
            if item.folder != Some(index) || item.step != Wanted::Copy(changing.side) {
                continue;
            }
            match self.planned_node(changing, copier, inner, folders)? {
                Some(node) => children.push(node),
                None => self.shared.lock().progress.skipped += 1,
            }
        }
        Ok(Some(Node {
            entry,
            children,
            followed: false,
        }))
    }

    /// Asks before starting something that cannot succeed.
    fn check_planned_space(&mut self, plan: &Plan, side: Side) -> Step<()> {
        let place = &plan.places[side];
        if place.file().is_some() {
            return Ok(());
        }
        let copies = plan.items().iter();
        let copies = copies.filter(|item| item.step == Wanted::Copy(side));
        let (mut needed, mut replaced) = (0, 0);
        for item in copies {
            needed += item.bytes();
            let old = item.entries[side].as_ref();
            replaced += old.map_or(0, |entry| entry.size);
        }
        let needed = needed.saturating_sub(replaced);
        if let Some(shortage) = room::missing(place, needed, false) {
            self.ask(Question::NoSpace(shortage))?;
        }
        Ok(())
    }
}

fn items(copies: &Pair<crate::sync::Amount>) -> u64 {
    copies.left.items + copies.right.items
}

/// Whether an item is still what the user has seen in the plan.
fn is_as_planned(planned: &Entry, found: &Entry) -> bool {
    let is_link = |entry: &Entry| entry.kind == Kind::LinkToFile;
    let is_same_kind = planned.kind == found.kind || (planned.kind == Kind::File && is_link(found));
    // A folder has another time as soon as something in it is deleted.
    is_same_kind
        && (planned.kind == Kind::Dir
            || (planned.size, planned.modified) == (found.size, found.modified))
}

fn changed() -> VfsError {
    VfsError::other("this has changed since the folders were compared")
}
