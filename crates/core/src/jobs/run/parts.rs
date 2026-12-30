//! Cutting files into parts, and putting them together again.

use super::*;
use crate::{
    checksum::{Hasher, Kind as Sum},
    parts::{self, Parts, Whole},
};
use std::io::Read;

/// What tells about the parts of a file is short.
const MAX_NOTES: u64 = 64 << 10;

/// What the parts of a file are called, and what they are.
struct Cut {
    name: String,
    replaces: bool,
    count: u64,
    part: u64,
    with_notes: bool,
}

impl Cut {
    fn names(&self) -> impl Iterator<Item = String> {
        let parts = (1..=self.count).map(|number| parts::part_name(&self.name, number));
        parts.chain(self.with_notes.then(|| parts::notes_name(&self.name)))
    }
}

/// Parts that belong together.
struct Set {
    folder: VPath,
    whole: Whole,
    parts: Vec<Entry>,
    size: u64,
}

impl Runner<'_> {
    /// Cuts files into parts of `part` bytes.
    pub(super) fn split(
        &mut self,
        fs: &Arc<dyn Vfs>,
        items: &[VPath],
        to: &Location,
        part: u64,
        with_notes: bool,
    ) -> Step<()> {
        if !self.prepare_places(fs, items, to)? {
            return Ok(());
        }
        let mut files = Vec::new();
        for item in items {
            self.begin(item, 0);
            let entry = self.attempt(item, |_| match fs.stat(item)? {
                entry if entry.kind.is_dir_like() => Err(ErrorKind::IsADirectory.into()),
                entry if parts::count(entry.size, part) > parts::MOST => Err(VfsError::new(
                    ErrorKind::Unsupported,
                    format!("more than {} parts", parts::MOST),
                )),
                entry => Ok(entry),
            })?;
            match entry {
                Some(entry) => files.push((item.clone(), entry)),
                None => self.shared.lock().progress.skipped += 1,
            }
        }
        let needed = files.iter().map(|(_, entry)| entry.size).sum();
        self.work_in(fs, to, files.len(), needed, |runner, from, view| {
            let Some(mut names) = runner.read_names(view, &to.path)? else {
                runner.shared.lock().progress.skipped += files.len() as u64;
                return Ok(());
            };
            for (path, entry) in &files {
                let count = parts::count(entry.size, part);
                let cut = Cut {
                    name: path.name().unwrap_or_default().to_owned(),
                    replaces: false,
                    count,
                    part,
                    with_notes,
                };
                let before = runner.progress();
                runner.begin(path, entry.size);
                let is_done = match runner.name_parts(path, entry, cut, &to.path, &names)? {
                    Some(cut) => {
                        let is_done = runner.cut(&**from, (path, entry), view, &to.path, &cut)?;
                        for name in cut.names().filter(|_| is_done) {
                            names.insert(entry, &name);
                        }
                        is_done
                    }
                    None => false,
                };
                runner.end_item(&before, entry.size, is_done);
            }
            Ok(())
        })
    }

    /// Finds names for the parts of a file. If some are taken, there is a single question
    /// about all of them. `None` means to leave the file out.
    fn name_parts(
        &mut self,
        path: &VPath,
        entry: &Entry,
        mut cut: Cut,
        folder: &VPath,
        names: &Names,
    ) -> Step<Option<Cut>> {
        loop {
            let old = cut.names().find_map(|name| names.0.get(&name));
            let Some(old) = old.filter(|_| !cut.replaces) else {
                return Ok(Some(cut));
            };
            let mut new = Entry::new(old.name.clone(), Kind::File);
            new.size = entry.size.min(cut.part);
            let place = folder.child(&old.name);
            match self.decide((path, &new), &place, old.clone(), names, &old.name, false)? {
                Decision::Put(_, true) => cut.replaces = true,
                Decision::Put(name, false) => {
                    let whole = parts::whole_name(&name).map(str::to_owned);
                    cut.name = whole.unwrap_or(name);
                }
                _ => return Ok(None),
            }
        }
    }

    /// Writes the parts of a file. Returns whether all of them are there. Otherwise none
    /// is left, because they are of no use.
    fn cut(
        &mut self,
        from: &dyn Vfs,
        (path, entry): (&VPath, &Entry),
        to: &Arc<dyn Vfs>,
        folder: &VPath,
        cut: &Cut,
    ) -> Step<bool> {
        let mut made = Vec::new();
        let result = self.write_parts(from, (path, entry), to, folder, cut, &mut made);
        if !matches!(result, Ok(true)) {
            for place in made {
                remove_leftover(&**to, &place);
            }
        }
        result
    }

    fn write_parts(
        &mut self,
        from: &dyn Vfs,
        (path, entry): (&VPath, &Entry),
        to: &Arc<dyn Vfs>,
        folder: &VPath,
        cut: &Cut,
        made: &mut Vec<VPath>,
    ) -> Step<bool> {
        let mut hasher = Hasher::new(&[Sum::Crc32]);
        // Stays open for the next part, because some file systems read from the start.
        let mut reader = None;
        for number in 1..=cut.count {
            let start = (number - 1) * cut.part;
            let size = cut.part.min(entry.size - start);
            let place = folder.child(&parts::part_name(&cut.name, number));
            let before = self.progress();
            let written = self.attempt(&place, |runner| {
                runner.rewind(&before);
                runner.shared.lock().progress.current_done = before.current_done;
                let mut source = match reader.take() {
                    Some(source) => source,
                    None => from.open_read(path, start)?,
                };
                let mut hasher = hasher.clone();
                let mut file = NewFile::create(to.clone(), place.clone(), Some(size))?;
                runner.pour(&mut source, size, &mut file, &mut hasher)?;
                file.finish(cut.replaces)?;
                Ok((source, hasher))
            })?;
            let Some((source, so_far)) = written else {
                return Ok(false);
            };
            made.push(place);
            reader = Some(source);
            hasher = so_far;
        }
        if !cut.with_notes {
            return Ok(true);
        }
        let notes = Whole {
            name: path.name().map(str::to_owned),
            size: Some(entry.size),
            crc32: hasher.finish().pop(),
        };
        let (place, notes) = (folder.child(&parts::notes_name(&cut.name)), notes.write());
        let written = self.attempt(&place, |_| {
            let mut file = NewFile::create(to.clone(), place.clone(), Some(notes.len() as u64))?;
            file.write_all(&notes)?;
            file.finish(cut.replaces)
        })?;
        Ok(written.is_some())
    }

    /// Puts files together again. `items` are parts, of which one is enough for every file.
    pub(super) fn combine(
        &mut self,
        fs: &Arc<dyn Vfs>,
        items: &[VPath],
        to: &Location,
    ) -> Step<()> {
        if !self.prepare_places(fs, items, to)? {
            return Ok(());
        }
        let mut sets = Vec::new();
        let mut known = HashSet::new();
        for item in items {
            let name = item.name().and_then(parts::whole_name).map(str::to_owned);
            let folder = item.parent().unwrap_or_else(VPath::root);
            if !known.insert((folder.clone(), name.clone())) {
                continue;
            }
            self.begin(item, 0);
            let set = self.attempt(item, |_| match &name {
                Some(name) => find_set(&**fs, &folder, name),
                None => Err(damaged("this is no part of a file")),
            })?;
            match set {
                Some(set) => sets.push(set),
                None => self.shared.lock().progress.skipped += 1,
            }
        }
        let needed = sets.iter().map(|set| set.size).sum();
        self.work_in(fs, to, sets.len(), needed, |runner, from, view| {
            for set in &sets {
                let before = runner.progress();
                let is_done = runner.put_together(&**from, set, view, &to.path)?;
                runner.end_item(&before, set.size, is_done);
            }
            Ok(())
        })
    }

    /// Writes a file from its parts. Returns whether it is there.
    fn put_together(
        &mut self,
        from: &dyn Vfs,
        set: &Set,
        to: &Arc<dyn Vfs>,
        folder: &VPath,
    ) -> Step<bool> {
        let Some(names) = self.read_names(to, folder)? else {
            return Ok(false);
        };
        let first = set.folder.child(&set.parts[0].name);
        let mut name = set.whole.name.clone().unwrap_or_default();
        self.begin(&folder.child(&name), set.size);
        let mut replaces = false;
        while let Some(old) = names.0.get(&name).filter(|_| !replaces) {
            let new = Entry {
                name: name.clone(),
                size: set.size,
                ..set.parts[0].clone()
            };
            let place = folder.child(&name);
            match self.decide((&first, &new), &place, old.clone(), &names, &name, false)? {
                Decision::Put(new, replace) => (name, replaces) = (new, replace),
                _ => return Ok(false),
            }
        }
        let place = folder.child(&name);
        let before = self.progress();
        let written = self.attempt(&place, |runner| {
            runner.rewind(&before);
            runner.begin(&place, set.size);
            let mut hasher = Hasher::new(&[Sum::Crc32]);
            let mut file = NewFile::create(to.clone(), place.clone(), Some(set.size))?;
            for part in &set.parts {
                let mut source = from.open_read(&set.folder.child(&part.name), 0)?;
                runner.pour(&mut source, part.size, &mut file, &mut hasher)?;
            }
            let found = hasher.finish().pop();
            if set.whole.crc32.is_some() && found != set.whole.crc32 {
                let value = |value: &Option<String>| value.clone().unwrap_or_default();
                let (found, wanted) = (value(&found), value(&set.whole.crc32));
                let text = format!("the CRC32 checksum is {found} instead of {wanted}");
                return Err(damaged(text));
            }
            file.finish(replaces)
        })?;
        Ok(written.is_some())
    }

    /// Moves a certain number of bytes into a new file.
    fn pour(
        &mut self,
        source: &mut ReadStream,
        mut count: u64,
        file: &mut NewFile,
        hasher: &mut Hasher,
    ) -> Result<()> {
        let mut buffer = std::mem::take(&mut self.buffer);
        buffer.resize(BUFFER, 0);
        while count > 0 {
            self.checkpoint().map_err(|Stop| ErrorKind::Cancelled)?;
            let length = count.min(BUFFER as u64) as usize;
            let length = self.read(source, &mut buffer[..length])?;
            if length == 0 {
                return Err(damaged("a file is shorter than it was"));
            }
            file.write_all(&buffer[..length])?;
            hasher.update(&buffer[..length]);
            self.add_bytes(length as u64);
            count -= length as u64;
        }
        self.buffer = buffer;
        Ok(())
    }

    /// Does the work for some files with `work`, which gets where to read and where to
    /// write. Asks before if there is too little space.
    pub(super) fn work_in(
        &mut self,
        fs: &Arc<dyn Vfs>,
        to: &Location,
        count: usize,
        needed: u64,
        work: impl FnOnce(&mut Self, &Arc<dyn Vfs>, &Arc<dyn Vfs>) -> Step<()>,
    ) -> Step<()> {
        if count == 0 {
            return Ok(());
        }
        {
            let progress = &mut self.shared.lock().progress;
            progress.items_total = count as u64;
            progress.bytes_total = needed;
        }
        let Some(view) = self.begin_changes(&to.fs, &to.path)? else {
            self.shared.lock().progress.skipped += count as u64;
            return Ok(());
        };
        if let Some(free) = free_space(&*to.fs, &to.path)
            && free < needed
        {
            self.ask(Question::NoSpace { needed, free })?;
        }
        let into_archive = to.fs.origin().is_some();
        // Within an archive, everything has to happen in the same view of it.
        let is_same = into_archive && same_fs(fs, &to.fs);
        let from = if is_same { view.clone() } else { fs.clone() };
        self.enter(State::Running);
        self.speed_mark = (Instant::now(), 0);
        work(self, &from, &view)?;
        if !self.complete(&*view, &to.path)? && into_archive {
            // Nothing of it is there.
            let progress = &mut self.shared.lock().progress;
            progress.skipped += progress.items_done;
            progress.items_done = 0;
        }
        Ok(())
    }

    pub(super) fn read_names(&mut self, fs: &Arc<dyn Vfs>, folder: &VPath) -> Step<Option<Names>> {
        self.attempt(folder, |_| Names::read_or_create(&**fs, folder))
    }

    fn end_item(&mut self, before: &Progress, size: u64, is_done: bool) {
        if is_done {
            return self.item_done();
        }
        self.leave_out(before, size);
        self.shared.lock().progress.skipped += 1;
    }
}

/// Looks for all parts of the file `name`, and for what is known about it.
fn find_set(fs: &dyn Vfs, folder: &VPath, name: &str) -> Result<Set> {
    let names = Names::read(fs, folder)?;
    let is_notes = |other: &&String| parts::whole_name(other) == Some(name) && !is_part(other);
    let mut whole = match names.0.keys().find(is_notes) {
        Some(notes) => {
            let mut data = Vec::new();
            let reader = fs.open_read(&folder.child(notes), 0)?;
            reader.take(MAX_NOTES).read_to_end(&mut data)?;
            Whole::read(&data)
        }
        None => Whole::default(),
    };
    whole.name.get_or_insert_with(|| name.to_owned());
    let parts = match parts::find(names.0.values(), name, whole.size) {
        Parts::Found(parts) => parts,
        Parts::Missing(name) => return Err(damaged(format!("{name} is missing"))),
    };
    let size = parts.iter().map(|part| part.size).sum();
    match whole.size {
        Some(wanted) if wanted != size => {
            let text = format!("the parts have {size} bytes instead of {wanted}");
            Err(damaged(text))
        }
        _ => Ok(Set {
            folder: folder.clone(),
            whole,
            parts,
            size,
        }),
    }
}

fn is_part(name: &str) -> bool {
    parts::split_name(name).is_some()
}

fn damaged(text: impl Into<String>) -> VfsError {
    VfsError::new(ErrorKind::Damaged, text)
}
