//! Writing lists of files.

use super::*;
use crate::{
    jobs::Listing,
    listing::{Row, Style, write},
    sort::natural,
};
use std::path::MAIN_SEPARATOR;

impl Runner<'_> {
    pub(super) fn write_names(&mut self, list: &Listing) -> Step<()> {
        self.enter(State::Scanning);
        let mut rows = Vec::new();
        for (path, entry) in &list.items {
            self.add_rows(list, path, entry, &mut rows)?;
        }
        self.shared.lock().progress.items_total = rows.len() as u64;
        self.enter(State::Running);
        let is_local = list.fs.caps().has(Caps::LOCAL);
        let style = Style {
            is_detailed: list.is_detailed,
            separator: if is_local { MAIN_SEPARATOR } else { '/' },
            is_for_windows: cfg!(windows),
        };
        let text = write(&rows, style);
        let (fs, path) = (&list.to.fs, &list.to.path);
        self.begin(path, 0);
        let is_written = match self.begin_changes(fs, path, text.len() as u64)? {
            Some(view) => {
                self.create(&view, path, &text)?
                    && (fs.origin().is_none() || self.complete(&*view, &VPath::root())?)
            }
            None => false,
        };
        let progress = &mut self.shared.lock().progress;
        if is_written {
            progress.items_done = progress.items_total;
        } else {
            progress.skipped += 1;
        }
        Ok(())
    }

    /// Adds a file, or a folder and what is in it.
    fn add_rows(
        &mut self,
        list: &Listing,
        path: &VPath,
        entry: &Entry,
        rows: &mut Vec<Row>,
    ) -> Step<()> {
        if *path == list.to.path && same_fs(&list.fs, &list.to.fs) {
            // The list of the last time may be there.
            return Ok(());
        }
        let name = path.relative_to(&list.folder);
        rows.push(Row::new(name.unwrap_or(path.as_str()), entry));
        // Links may lead back to where they are.
        if !list.with_subfolders || entry.kind != Kind::Dir {
            return Ok(());
        }
        self.begin(path, 0);
        self.shared.lock().progress.items_total = rows.len() as u64;
        let Some(mut entries) = self.attempt(path, |_| list.fs.list(path))? else {
            self.shared.lock().progress.skipped += 1;
            return Ok(());
        };
        entries.retain(|entry| list.with_hidden || !entry.hidden);
        entries.sort_by(|a, b| {
            let folders_first = b.kind.is_dir_like().cmp(&a.kind.is_dir_like());
            folders_first.then_with(|| natural(&a.name, &b.name))
        });
        for entry in entries {
            self.add_rows(list, &path.child(&entry.name), &entry, rows)?;
        }
        Ok(())
    }
}
