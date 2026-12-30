//! Changing attributes.

use super::*;
use crate::attributes::{ALL_BITS, Attributes};

/// Something that may get other attributes.
struct Item {
    entry: Entry,
    /// What is in a folder. `None` if it could not be read so far.
    inside: Option<Vec<Item>>,
}

/// The permissions of something, as the folder that it is in tells them. FTP servers may not
/// tell them in another way.
fn listed_mode(fs: &dyn Vfs, path: &VPath, listings: &mut HashMap<VPath, Names>) -> Option<u32> {
    let folder = path.parent()?;
    let names = listings.entry(folder).or_insert_with_key(|folder| {
        // Without them, there is an error that says so.
        Names::read(fs, folder).unwrap_or_default()
    });
    names.0.get(path.name()?)?.mode
}

impl Runner<'_> {
    /// Changes attributes, and notes which items stay as they are because of an error.
    pub(super) fn change(
        &mut self,
        fs: &Arc<dyn Vfs>,
        items: &[VPath],
        attributes: &Attributes,
    ) -> Step<()> {
        self.enter(State::Scanning);
        let place = items.first().cloned().unwrap_or_else(VPath::root);
        let Some(view) = self.begin_changes(fs, &place, 0)? else {
            self.shared.lock().progress.skipped += items.len() as u64;
            return Ok(());
        };
        let mut found = Vec::new();
        let mut listings = HashMap::new();
        for path in items {
            self.begin(path, 0);
            if let Some(mut entry) = self.examine(0, path, |_| view.stat(path))? {
                if entry.mode.is_none() && ![0, ALL_BITS].contains(&attributes.mask) {
                    entry.mode = listed_mode(&*view, path, &mut listings);
                }
                found.push((path, self.find_items(&*view, path, entry, attributes)?));
            } else {
                self.count_item();
                self.item_done();
            }
        }
        self.enter(State::Running);
        for (path, item) in found {
            self.change_item(&*view, path, item, attributes)?;
        }
        if fs.origin().is_some() && !self.complete(&*view, &VPath::root())? {
            let progress = &mut self.shared.lock().progress;
            progress.skipped += progress.items_done;
        }
        Ok(())
    }

    fn count_item(&self) {
        self.shared.lock().progress.items_total += 1;
    }

    fn find_items(
        &mut self,
        fs: &dyn Vfs,
        path: &VPath,
        entry: Entry,
        attributes: &Attributes,
    ) -> Step<Item> {
        self.count_item();
        let mut inside = Some(Vec::new());
        if entry.kind == Kind::Dir && attributes.inside.is_some() {
            self.begin(path, 0);
            // A folder that cannot be read may only be waiting for its new permissions.
            let entries = self.attempt(path, |_| match fs.list(path) {
                Err(error) if is_lost(&error) => Err(error),
                result => Ok(result.ok()),
            })?;
            inside = match entries.flatten() {
                Some(entries) => Some(self.find_inside(fs, path, entries, attributes)?),
                None => None,
            };
        }
        Ok(Item { entry, inside })
    }

    fn find_inside(
        &mut self,
        fs: &dyn Vfs,
        folder: &VPath,
        entries: Vec<Entry>,
        attributes: &Attributes,
    ) -> Step<Vec<Item>> {
        let entries = entries.into_iter().filter(|entry| !entry.kind.is_link());
        entries
            .map(|entry| self.find_items(fs, &folder.child(&entry.name), entry, attributes))
            .collect()
    }

    fn change_item(
        &mut self,
        fs: &dyn Vfs,
        path: &VPath,
        item: Item,
        attributes: &Attributes,
    ) -> Step<()> {
        self.begin(path, 0);
        let mut change = self.examine(0, path, |_| attributes.change(&item.entry))?;
        if item.entry.kind == Kind::Dir && attributes.inside.is_some() {
            // More permissions come before everything inside, and fewer after that.
            if let (Some(old), Some(MetaChange { mode, .. })) = (item.entry.mode, &mut change)
                && let Some(new) = *mode
                && new & !old != 0
            {
                let more = MetaChange {
                    mode: Some(new | old),
                    ..MetaChange::default()
                };
                let is_done = self.examine(0, path, |_| fs.set_meta(path, &more))?;
                match is_done {
                    Some(()) => *mode = Some(new).filter(|new| *new != new | old),
                    None => change = None,
                }
            }
            let inside = match item.inside {
                Some(inside) => inside,
                None => {
                    let entries = self.examine(0, path, |_| fs.list(path))?;
                    self.find_inside(fs, path, entries.unwrap_or_default(), attributes)?
                }
            };
            for item in inside {
                let path = path.child(&item.entry.name);
                self.change_item(fs, &path, item, attributes)?;
            }
            self.begin(path, 0);
        }
        if let Some(change) = change.filter(|change| *change != MetaChange::default()) {
            self.examine(0, path, |_| fs.set_meta(path, &change))?;
        }
        self.item_done();
        Ok(())
    }
}
