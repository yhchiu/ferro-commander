//! Calculating checksums, and comparing files with them.

use super::*;
use crate::{
    checksum::{self, Hasher, common_folder, read_list, relative, write_list},
    jobs::{Proof, Save},
    sort::natural,
};
use std::io::Read;

/// Lists are read into memory, so that something else must not be taken for one.
const MAX_LIST: u64 = 64 << 20;

/// A file to read.
struct Reading {
    path: VPath,
    entry: Entry,
}

/// A file that has to have a certain checksum.
struct Check {
    /// The index of its proof.
    proof: usize,
    file: Reading,
    kinds: Vec<checksum::Kind>,
    value: String,
}

impl Runner<'_> {
    /// Calculates checksums, and saves them.
    pub(super) fn sum(
        &mut self,
        fs: &Arc<dyn Vfs>,
        items: &[VPath],
        kind: checksum::Kind,
        save: &Save,
    ) -> Step<()> {
        match self.prepare(fs, items)? {
            Readiness::Ready => {}
            Readiness::Refused => return Err(Stop),
            Readiness::Skipped => {
                self.shared.lock().progress.skipped += items.len() as u64;
                return Ok(());
            }
        }
        self.enter(State::Scanning);
        let mut files = Vec::new();
        for item in items {
            self.begin(item, 0);
            match self.attempt(item, |_| fs.stat(item))? {
                Some(entry) => self.find_readable(&**fs, item, &entry, true, &mut files)?,
                None => self.shared.lock().progress.skipped += 1,
            }
        }
        if let Save::Together(list) = save
            && same_fs(&list.fs, fs)
        {
            // The list of the last time may be in a chosen folder.
            files.retain(|file: &Reading| file.path != list.path);
        }
        if !self.may_fetch(files.iter().map(|file| &file.entry))? {
            let before = files.len();
            files.retain(|file| !file.entry.online_only);
            let left_out = (before - files.len()) as u64;
            self.shared.lock().progress.skipped += left_out;
        }
        {
            let progress = &mut self.shared.lock().progress;
            progress.items_total = files.len() as u64;
            progress.bytes_total = files.iter().map(|file| file.entry.size).sum();
        }
        self.enter(State::Running);
        let mut sums = Vec::new();
        for Reading { path, entry } in files {
            let size = entry.size;
            self.begin(&path, size);
            let before = self.progress();
            let values = self.attempt(&path, |runner| {
                runner.rewind(&before);
                runner.digest(&**fs, &path, &[kind])
            })?;
            match values {
                Some(values) => {
                    let sum = (path, values.concat());
                    self.shared.lock().sums.push(sum.clone());
                    sums.push(sum);
                }
                None => {
                    self.leave_out(&before, size);
                    self.shared.lock().progress.skipped += 1;
                }
            }
            self.item_done();
        }
        self.save_sums(fs, items, kind, save, &sums)
    }

    fn save_sums(
        &mut self,
        fs: &Arc<dyn Vfs>,
        items: &[VPath],
        kind: checksum::Kind,
        save: &Save,
        sums: &[(VPath, String)],
    ) -> Step<()> {
        let mut lists = Vec::new();
        let place = match save {
            _ if sums.is_empty() => return Ok(()),
            Save::Nowhere => return Ok(()),
            Save::Together(list) => {
                // From another place there is no way to the files.
                let folder = match same_fs(&list.fs, fs) {
                    true => list.path.parent().unwrap_or_else(VPath::root),
                    false => common_folder(items),
                };
                let sums = sums.iter();
                let sums = sums.map(|(path, value)| (relative(&folder, path), value.clone()));
                lists.push((list.path.clone(), sums.collect()));
                list.clone()
            }
            Save::Apart => {
                for (path, value) in sums {
                    let (Some(folder), Some(name)) = (path.parent(), path.name()) else {
                        continue;
                    };
                    let list = folder.child(&format!("{name}.{}", kind.ending()));
                    lists.push((list, vec![(name.to_owned(), value.clone())]));
                }
                Location::new(fs.clone(), sums[0].0.clone())
            }
        };
        let Some(view) = self.begin_changes(&place.fs, &place.path, 0)? else {
            self.shared.lock().progress.skipped += 1;
            return Ok(());
        };
        for (path, sums) in lists {
            self.begin(&path, 0);
            let text = self.attempt(&path, |_| write_list(kind, &sums))?;
            let is_saved = match text {
                Some(text) => self.create(&view, &path, &text)?,
                None => false,
            };
            if !is_saved {
                self.shared.lock().progress.skipped += 1;
            }
        }
        if place.fs.origin().is_some() && !self.complete(&*view, &VPath::root())? {
            self.shared.lock().progress.skipped += 1;
        }
        Ok(())
    }

    /// Asks before files are fetched that are only online.
    fn may_fetch<'e>(&self, files: impl Iterator<Item = &'e Entry>) -> Step<bool> {
        let missing: Missing = files.collect();
        if missing.is_empty() {
            return Ok(true);
        }
        Ok(self.ask(Question::OnlineOnly(missing))? == Answer::Retry)
    }

    /// Finds the files in something that the user chose.
    fn find_readable(
        &mut self,
        fs: &dyn Vfs,
        path: &VPath,
        entry: &Entry,
        is_chosen: bool,
        files: &mut Vec<Reading>,
    ) -> Step<()> {
        match entry.kind {
            Kind::File | Kind::LinkToFile => files.push(Reading {
                path: path.clone(),
                entry: entry.clone(),
            }),
            // Inside of folders, these may lead back to where they are.
            Kind::LinkToDir if !is_chosen => {}
            Kind::Dir | Kind::LinkToDir => {
                self.begin(path, 0);
                let Some(mut entries) = self.attempt(path, |_| fs.list(path))? else {
                    self.shared.lock().progress.skipped += 1;
                    return Ok(());
                };
                entries.sort_by(|a, b| natural(&a.name, &b.name));
                for entry in entries {
                    self.find_readable(fs, &path.child(&entry.name), &entry, false, files)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn digest(
        &mut self,
        fs: &dyn Vfs,
        path: &VPath,
        kinds: &[checksum::Kind],
    ) -> Result<Vec<String>> {
        let mut hasher = Hasher::new(kinds);
        self.read_through(fs, path, |data| hasher.update(data))?;
        Ok(hasher.finish())
    }

    /// Takes a file that could not be read out of the calculation.
    pub(super) fn leave_out(&mut self, before: &Progress, size: u64) {
        self.rewind(before);
        let progress = &mut self.shared.lock().progress;
        progress.bytes_total = progress.bytes_total.saturating_sub(size);
    }

    /// Writes a file that is no copy of another one. Returns whether it is there now.
    pub(super) fn create(&mut self, fs: &Arc<dyn Vfs>, path: &VPath, data: &[u8]) -> Step<bool> {
        let mut path = path.clone();
        let mut replaces = false;
        loop {
            let Some((folder, name)) = path.parent().zip(path.name().map(str::to_owned)) else {
                return Ok(false);
            };
            let old = self.attempt(&path, |_| match fs.stat(&path) {
                Ok(entry) => Ok(Some(entry)),
                Err(error) if error.kind == ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error),
            })?;
            let Some(old) = old else { return Ok(false) };
            if let Some(old) = old
                && !replaces
            {
                let Some(listing) = self.attempt(&folder, |_| Names::read(&**fs, &folder))? else {
                    return Ok(false);
                };
                let mut new = Entry::new(name.clone(), Kind::File);
                new.size = data.len() as u64;
                match self.decide((&path, &new), &path, old, &listing, &name, false)? {
                    Decision::Put(name, replace) => {
                        path = folder.child(&name);
                        replaces = replace;
                    }
                    _ => return Ok(false),
                }
                // Somebody else may have taken the new name as well.
                continue;
            }
            let written = self.attempt(&path, |_| {
                let mut file = NewFile::create(fs.clone(), path.clone(), Some(data.len() as u64))?;
                file.write_all(data)?;
                match file.finish(replaces) {
                    Err(error) if error.kind == ErrorKind::AlreadyExists => Ok(false),
                    result => result.map(|()| true),
                }
            })?;
            match written {
                Some(false) => {}
                written => return Ok(written.is_some()),
            }
        }
    }

    /// Compares files with their checksums and notes which ones are different.
    pub(super) fn verify(&mut self, proofs: &[Proof]) -> Step<()> {
        let mut checks = Vec::new();
        for (index, proof) in proofs.iter().enumerate() {
            self.shared.lock().progress.package = index;
            self.enter(State::Scanning);
            if self.make_ready(index, proof.file(), proofs.len() == 1)? {
                self.find_checks(index, proof, &mut checks)?;
            }
        }
        if !self.may_fetch(checks.iter().map(|check| &check.file.entry))? {
            checks.retain(|Check { proof, file, .. }| {
                if file.entry.online_only {
                    // Nobody may take it for a file that is fine.
                    self.note(*proof, &file.path, VfsError::online_only());
                }
                !file.entry.online_only
            });
        }
        {
            let progress = &mut self.shared.lock().progress;
            progress.items_total = checks.len() as u64;
            progress.bytes_total = checks.iter().map(|check| check.file.entry.size).sum();
        }
        self.enter(State::Running);
        for check in checks {
            let (proof, path, size) = (check.proof, &check.file.path, check.file.entry.size);
            let fs = &proofs[proof].file().fs;
            self.shared.lock().progress.package = proof;
            self.begin(path, size);
            let before = self.progress();
            let values = self.examine(proof, path, |runner| {
                runner.rewind(&before);
                runner.digest(&**fs, path, &check.kinds)
            })?;
            match values {
                Some(values) if values.contains(&check.value) => {}
                Some(values) => {
                    let (kind, found) = (check.kinds[0].name(), &values[0]);
                    let wanted = &check.value;
                    let text = format!("the {kind} checksum is {found} instead of {wanted}");
                    self.note(proof, path, VfsError::new(ErrorKind::Damaged, text));
                }
                None => self.leave_out(&before, size),
            }
            self.item_done();
        }
        Ok(())
    }

    /// Finds the files that a proof is about.
    fn find_checks(&mut self, index: usize, proof: &Proof, checks: &mut Vec<Check>) -> Step<()> {
        let Location { fs, path: list } = proof.file();
        self.begin(list, 0);
        if let Proof::Value { value, .. } = proof {
            let entry = self.examine(index, list, |_| match fs.stat(list)? {
                entry if entry.kind.is_dir_like() => Err(ErrorKind::IsADirectory.into()),
                entry => Ok(entry),
            })?;
            let value = value.trim().to_ascii_lowercase();
            checks.extend(entry.map(|entry| Check {
                proof: index,
                file: Reading {
                    path: list.clone(),
                    entry,
                },
                kinds: checksum::Kind::of_value(&value),
                value,
            }));
            return Ok(());
        }
        let data = self.examine(index, list, |_| {
            let mut data = Vec::new();
            let mut reader = fs.open_read(list, 0)?.take(MAX_LIST + 1);
            reader.read_to_end(&mut data)?;
            let is_list = data.len() as u64 <= MAX_LIST;
            is_list.then_some(data).ok_or_else(no_checksums)
        })?;
        let Some(data) = data else { return Ok(()) };
        let found = read_list(list.name().unwrap_or_default(), &data);
        if found.claims.is_empty() {
            self.note(index, list, no_checksums());
            return Ok(());
        }
        if !found.unclear.is_empty() {
            let numbers = found.unclear.iter().take(10).map(usize::to_string);
            let numbers = numbers.collect::<Vec<_>>().join(", ");
            let more = if found.unclear.len() > 10 {
                ", …"
            } else {
                ""
            };
            let text = format!("lines without a known checksum: {numbers}{more}");
            self.note(index, list, VfsError::new(ErrorKind::Damaged, text));
        }
        let folder = list.parent().unwrap_or_else(VPath::root);
        // Asking for every single file takes long on a server.
        let mut listings = HashMap::new();
        for claim in found.claims {
            let mut files = claim.files.iter().map(|file| folder.resolve(file));
            let first = files.next().unwrap_or_else(VPath::root);
            self.begin(&first, 0);
            let found = self.examine(index, &first, |_| {
                let entry = find(&**fs, &first, &mut listings);
                match (entry, files.next()) {
                    (Err(error), Some(other)) if error.kind == ErrorKind::NotFound => {
                        let entry = find(&**fs, &other, &mut listings);
                        entry.map(|entry| (other, entry)).map_err(|_| error)
                    }
                    (entry, _) => entry.map(|entry| (first.clone(), entry)),
                }
            })?;
            checks.extend(found.map(|(path, entry)| Check {
                proof: index,
                file: Reading { path, entry },
                kinds: claim.kinds,
                value: claim.value,
            }));
        }
        Ok(())
    }
}

fn no_checksums() -> VfsError {
    VfsError::new(ErrorKind::Damaged, "there are no checksums in this file")
}

/// Looks for a file in the listing of its folder.
fn find(fs: &dyn Vfs, path: &VPath, listings: &mut HashMap<VPath, Names>) -> Result<Entry> {
    let (Some(folder), Some(name)) = (path.parent(), path.name()) else {
        return Err(ErrorKind::IsADirectory.into());
    };
    let listing = listings
        .entry(folder)
        .or_insert_with_key(|folder| Names::read(fs, folder).unwrap_or_default());
    let entry = match listing.0.get(name) {
        Some(entry) => entry.clone(),
        // The system may know it by another name, or the folder cannot be listed.
        None => fs.stat(path)?,
    };
    match entry.kind.is_dir_like() {
        true => Err(ErrorKind::IsADirectory.into()),
        false => Ok(entry),
    }
}
