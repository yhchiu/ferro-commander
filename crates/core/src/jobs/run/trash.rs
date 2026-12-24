//! Getting things back from the trash, or out of it for good.

use super::*;
use crate::trash::{Trashed, has_changed};

impl Runner<'_> {
    pub(super) fn trash(&mut self, fs: &dyn Vfs, items: &[VPath]) -> Step<()> {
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

    /// Puts items from the trash back to where they were.
    pub(super) fn restore(&mut self, items: &[Trashed]) -> Step<()> {
        let result = self.restore_all(items);
        has_changed();
        result
    }

    fn restore_all(&mut self, items: &[Trashed]) -> Step<()> {
        self.shared.lock().progress.items_total = items.len() as u64;
        self.enter(State::Running);
        let mut listings = HashMap::new();
        let mut to_copy = Vec::new();
        for item in items {
            match self.restore_item(item, &mut listings)? {
                Renamed::Yes => {
                    item.forget();
                    self.item_done();
                }
                Renamed::Skipped => self.shared.lock().progress.skipped += 1,
                Renamed::NeedsCopy => to_copy.push(item),
            }
        }
        // What has to be copied is counted anew, with everything in it.
        self.shared.lock().progress.items_total -= to_copy.len() as u64;
        for item in to_copy {
            self.restore_far(item)?;
        }
        Ok(())
    }

    fn restore_item(
        &mut self,
        item: &Trashed,
        listings: &mut HashMap<VPath, Names>,
    ) -> Step<Renamed> {
        self.begin(&item.original, 0);
        let folder = item.original.parent().unwrap_or_default();
        if !listings.contains_key(&folder) {
            // The folder may be gone as well.
            let names = self.attempt(&folder, |_| Names::read_or_create(&LocalFs, &folder))?;
            let Some(names) = names else {
                return Ok(Renamed::Skipped);
            };
            listings.insert(folder.clone(), names);
        }
        let names = listings.entry(folder.clone()).or_default();
        let (place, entry) = (&item.place, &item.entry);
        self.rename_item(&LocalFs, place, entry, &folder, names, &entry.name)
    }

    /// Copies an item back to another drive, and deletes it in the trash after that.
    fn restore_far(&mut self, item: &Trashed) -> Step<()> {
        let fs: Arc<dyn Vfs> = Arc::new(LocalFs);
        let transfer = Transfer {
            from: fs.clone(),
            items: vec![item.place.clone()],
            to: Location::new(fs, item.original.parent().unwrap_or_default()),
            new_name: Some(item.entry.name.clone()),
            options: self.options,
        };
        self.enter(State::Scanning);
        let nodes = self.scan_items(&transfer, &transfer.items, true)?;
        self.transfer_nodes(&transfer, nodes, true)?;
        if is_gone(&item.place) {
            item.forget();
        }
        Ok(())
    }

    /// Deletes items in the trash.
    pub(super) fn purge(&mut self, items: &[Trashed]) -> Step<()> {
        let fs: Arc<dyn Vfs> = Arc::new(LocalFs);
        let places: Vec<_> = items.iter().map(|item| item.place.clone()).collect();
        let result = self.delete(&fs, &places);
        let gone = items.iter().filter(|item| is_gone(&item.place));
        gone.for_each(Trashed::forget);
        has_changed();
        result
    }
}

fn is_gone(place: &VPath) -> bool {
    LocalFs
        .stat(place)
        .is_err_and(|error| error.kind == ErrorKind::NotFound)
}
