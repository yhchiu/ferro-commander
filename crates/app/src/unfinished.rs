//! Files that are not complete yet, for the case that the program ends suddenly.
//!
//! Every running program has a list of its own, which is locked as long as it runs. The next
//! one that starts finds the lists of those that ended, and asks the user what to do with the
//! files. On servers it does not look for them.

use ferro_vfs::{
    Caps, Entry, ErrorKind, Kind, LocalFs, Unfinished, VPath, Vfs, WriteOptions,
    unfinished::is_part,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, SystemTime},
};

/// The names of the lists.
const START: &str = "unfinished-";
const END: &str = ".txt";
/// The drive must know about a file from this size on before the file begins. Those that are
/// smaller are complete before that would be done.
const LARGE: u64 = 16 << 20;
/// A list with more than that is written anew.
const LONG: u64 = 1 << 20;
/// Files whose folder is not there, such as those on a drive that is not connected, are
/// forgotten after so many days.
const FORGOTTEN: Duration = Duration::from_secs(90 * 24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Place {
    /// `None` for this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    pub path: VPath,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub place: Place,
    /// What it was going to be.
    pub target: VPath,
    /// Milliseconds since the Unix epoch.
    since: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Line {
    Begins(Note),
    Ends(Place),
}

/// What other programs have left.
#[derive(Debug, Clone, Default)]
pub struct Found {
    /// Those that are still there, on this computer.
    pub files: Vec<(Note, Entry)>,
    /// Nobody knows whether they are still there.
    pub on_servers: Vec<Note>,
}

impl Found {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.on_servers.is_empty()
    }
}

/// The list of this program.
pub struct Notes {
    folder: PathBuf,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    file: Option<List>,
    /// What this program is writing.
    own: HashMap<Place, Note>,
    /// What others have left, until the user has decided.
    left: Vec<Note>,
    /// Whether there cannot be a list. Nobody has to know that more than once.
    has_failed: bool,
}

/// A locked file.
struct List {
    path: PathBuf,
    file: File,
    len: u64,
}

impl List {
    fn new(folder: &Path) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let (time, count) = (now(), COUNTER.fetch_add(1, Ordering::Relaxed));
        let name = format!("{START}{}-{time}-{count}{END}", std::process::id());
        let (path, new) = (folder.join(&name), folder.join(format!("{name}.new")));
        let file = File::create(&new)?;
        // Without that, another program could take it for one that was left.
        file.try_lock()?;
        fs::rename(new, &path)?;
        Ok(Self { path, file, len: 0 })
    }

    fn write(&mut self, line: &Line) -> io::Result<()> {
        let mut text = serde_json::to_string(line)?;
        text.push('\n');
        // All at once, so that there are only whole lines.
        self.file.write_all(text.as_bytes())?;
        self.len += text.len() as u64;
        Ok(())
    }

    fn write_anew<'a>(&mut self, notes: impl Iterator<Item = &'a Note>) -> io::Result<()> {
        self.file.set_len(0)?;
        self.file.seek(SeekFrom::Start(0))?;
        self.len = 0;
        for note in notes {
            self.write(&Line::Begins(note.clone()))?;
        }
        Ok(())
    }
}

impl State {
    /// Changes the list. Without one, everything goes on, but nobody finds the files.
    fn change(&mut self, folder: &Path, change: impl FnOnce(&mut List) -> io::Result<()>) {
        if self.has_failed {
            return;
        }
        let attempt = || {
            let list = match &mut self.file {
                Some(list) => list,
                None => self.file.insert(List::new(folder)?),
            };
            change(list)
        };
        if let Err(error) = attempt() {
            self.has_failed = true;
            log::warn!("cannot remember which files are unfinished: {error}");
        }
    }

    fn remove(&mut self, folder: &Path, place: &Place) {
        let is_own = self.own.remove(place).is_some();
        let before = self.left.len();
        self.left.retain(|note| note.place != *place);
        if is_own || self.left.len() < before {
            self.shorten(folder, Some(place));
        }
    }

    /// Writes that something has ended, or the whole list if that is as good.
    fn shorten(&mut self, folder: &Path, ended: Option<&Place>) {
        let notes: Vec<_> = self.own.values().chain(&self.left).cloned().collect();
        self.change(folder, |list| match ended {
            Some(place) if !notes.is_empty() && list.len < LONG => {
                list.write(&Line::Ends(place.clone()))
            }
            _ => list.write_anew(notes.iter()),
        });
    }
}

fn now() -> i64 {
    let time = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    time.map_or(0, |time| time.as_millis() as i64)
}

fn place_of(fs: &dyn Vfs, path: &VPath) -> Place {
    Place {
        server: (!fs.caps().has(Caps::LOCAL)).then(|| fs.label()),
        path: path.clone(),
    }
}

impl Unfinished for Notes {
    fn begins(&self, fs: &dyn Vfs, place: &VPath, options: &WriteOptions) {
        let Some(target) = &options.part_of else {
            return;
        };
        let place = place_of(fs, place);
        let note = Note {
            place: place.clone(),
            target: target.clone(),
            since: now(),
        };
        let is_large = options.size.is_none_or(|size| size >= LARGE);
        let mut state = self.lock();
        state.change(&self.folder, |list| {
            list.write(&Line::Begins(note.clone()))?;
            if is_large {
                list.file.sync_data()?;
            }
            Ok(())
        });
        state.own.insert(place, note);
    }

    fn ends(&self, fs: &dyn Vfs, place: &VPath) {
        self.lock().remove(&self.folder, &place_of(fs, place));
    }
}

impl Notes {
    /// Lists are in this folder, which only has to exist if there are any.
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            state: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes over the lists of programs that have ended, and looks what is still there of all
    /// that. This can take some time.
    pub fn look(&self) -> Found {
        self.take_over();
        let left = self.lock().left.clone();
        let mut found = Found::default();
        let mut gone = Vec::new();
        for note in left {
            let path = &note.place.path;
            if note.place.server.is_some() {
                found.on_servers.push(note);
                continue;
            }
            let folder = path.parent().unwrap_or_default();
            match LocalFs.stat(path) {
                Ok(entry) if entry.kind == Kind::File => found.files.push((note, entry)),
                Err(error) if error.kind != ErrorKind::NotFound || !exists(&folder) => {
                    if now() - note.since > FORGOTTEN.as_millis() as i64 {
                        gone.push(note);
                    }
                }
                _ => gone.push(note),
            }
        }
        self.forget(&gone);
        found.files.sort_by_key(|(note, _)| -note.since);
        found
    }

    fn take_over(&self) {
        let Ok(entries) = fs::read_dir(&self.folder) else {
            return;
        };
        let own = self.lock().file.as_ref().map(|list| list.path.clone());
        for entry in entries.flatten() {
            let (path, name) = (entry.path(), entry.file_name());
            let is_list = |name: &str| name.starts_with(START) && name.ends_with(END);
            if !name.to_str().is_some_and(is_list) || own.as_ref() == Some(&path) {
                continue;
            }
            let read = || {
                let mut file = File::options().read(true).write(true).open(&path)?;
                file.try_lock()?;
                let mut text = Vec::new();
                file.read_to_end(&mut text)?;
                io::Result::Ok((file, parse(&String::from_utf8_lossy(&text))))
            };
            // Mostly because that program still runs.
            let Ok((file, notes)) = read() else {
                continue;
            };
            let mut state = self.lock();
            if !notes.is_empty() {
                state.left.extend(notes);
                state.shorten(&self.folder, None);
                state.change(&self.folder, |list| list.file.sync_data());
            }
            if notes_are_safe(&state) {
                drop(file);
                let _ = fs::remove_file(&path);
            }
        }
    }

    /// The user has seen these, and knows what to do.
    pub fn forget(&self, notes: &[Note]) {
        if notes.is_empty() {
            return;
        }
        let mut state = self.lock();
        state.left.retain(|note| !notes.contains(note));
        state.shorten(&self.folder, None);
    }

    /// Removes the list if there is nothing in it, because the program ends.
    pub fn close(&self) {
        let mut state = self.lock();
        if state.own.is_empty()
            && state.left.is_empty()
            && let Some(list) = state.file.take()
        {
            drop(list.file);
            let _ = fs::remove_file(list.path);
            // Only works if there are no others.
            let _ = fs::remove_dir(&self.folder);
        }
    }
}

/// Whether this program has written everything into its own list.
fn notes_are_safe(state: &State) -> bool {
    !state.has_failed
}

fn exists(folder: &VPath) -> bool {
    LocalFs.stat(folder).is_ok()
}

fn parse(text: &str) -> Vec<Note> {
    let mut notes: Vec<Note> = Vec::new();
    for line in text.lines() {
        match serde_json::from_str(line) {
            // Nothing else is ever deleted because of such a list.
            Ok(Line::Begins(note)) if is_part(&note.place.path) => notes.push(note),
            Ok(Line::Ends(place)) => notes.retain(|note| note.place != place),
            // The computer may have stopped in the middle of it.
            _ => {}
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn options(target: &VPath, size: u64) -> WriteOptions {
        WriteOptions {
            size: Some(size),
            part_of: Some(target.clone()),
            ..WriteOptions::new(ferro_vfs::WriteMode::CreateNew)
        }
    }

    fn lists(folder: &Path) -> Vec<String> {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        entries
            .map(|entry| fs::read_to_string(entry.path()).unwrap())
            .collect()
    }

    /// A folder with an unfinished file, that file and what it is going to be.
    fn unfinished() -> (tempfile::TempDir, VPath, VPath) {
        let folder = tempfile::tempdir().unwrap();
        let place = LocalFs::from_native(&folder.path().join(".1-2-3.ferro-part"));
        let target = LocalFs::from_native(&folder.path().join("a.iso"));
        fs::write(folder.path().join(".1-2-3.ferro-part"), "abc").unwrap();
        (folder, place, target)
    }

    #[test]
    fn a_program_that_ends_normally_leaves_no_list() {
        let (folder, place, target) = unfinished();
        let list = folder.path().join("lists");
        let notes = Notes::new(list.clone());
        notes.close();
        assert!(notes.look().is_empty() && !list.exists());
        for _ in 0..3 {
            notes.begins(&LocalFs, &place, &options(&target, 5));
            assert!(lists(&list)[0].contains("a.iso"));
            // It is being written, not left.
            assert!(notes.look().is_empty());
            notes.ends(&LocalFs, &place);
            assert_eq!(lists(&list), [""]);
        }
        notes.close();
        assert!(!list.exists());
    }

    #[test]
    fn a_list_does_not_grow_forever() {
        let (folder, place, target) = unfinished();
        let list = folder.path().join("lists");
        let notes = Notes::new(list.clone());
        notes.begins(&LocalFs, &place, &options(&target, 5));
        let other = place.parent().unwrap().child(".4-5-6.ferro-part");
        for _ in 0..10_000 {
            notes.begins(&LocalFs, &other, &options(&target, 5));
            notes.ends(&LocalFs, &other);
        }
        assert!(lists(&list)[0].len() < 2 * LONG as usize);
        drop(notes);
        let found = Notes::new(list).look();
        assert_eq!(found.files.len(), 1);
        assert_eq!(found.files[0].0.target, target);
    }

    #[test]
    fn damaged_lists_are_no_danger() {
        let (folder, place, target) = unfinished();
        let list = folder.path().join("lists");
        let notes = Notes::new(list.clone());
        notes.begins(&LocalFs, &place, &options(&target, 5));
        // This is no unfinished file, whatever the list says.
        notes.begins(&LocalFs, &target, &options(&target, 5));
        fs::write(folder.path().join("a.iso"), "a").unwrap();
        drop(notes);
        let path = fs::read_dir(&list).unwrap().next().unwrap();
        let path = path.unwrap().path();
        let mut text = fs::read(&path).unwrap();
        text.extend(b"nonsense\n\xff\xfe\n{\"begins\":{\"place\":{\"pa");
        fs::write(&path, &text).unwrap();
        fs::write(list.join("unfinished-notes.md"), "of somebody else").unwrap();

        let notes = Arc::new(Notes::new(list.clone()));
        let found = notes.look();
        let places = found.files.iter().map(|(note, _)| &note.place.path);
        assert_eq!(places.collect::<Vec<_>>(), [&place]);
        assert!(!path.exists());
        assert!(list.join("unfinished-notes.md").exists());

        // The drive with the file is not there now.
        let away = folder.path().join("lists/away");
        fs::rename(folder.path().join(".1-2-3.ferro-part"), away).unwrap();
        assert!(notes.look().is_empty());
        assert!(notes.lock().left.is_empty(), "the folder is there");
    }

    #[test]
    fn files_on_drives_that_are_not_connected_are_not_forgotten() {
        let (folder, _, _) = unfinished();
        let (drive, list) = (folder.path().join("drive"), folder.path().join("lists"));
        fs::create_dir(&drive).unwrap();
        let place = LocalFs::from_native(&drive.join(".1-2-3.ferro-part"));
        let notes = Notes::new(list.clone());
        notes.begins(&LocalFs, &place, &options(&place, 5));
        fs::write(drive.join(".1-2-3.ferro-part"), "abc").unwrap();
        drop(notes);
        let away = folder.path().join("away");
        fs::rename(&drive, &away).unwrap();
        for _ in 0..2 {
            assert!(Notes::new(list.clone()).look().is_empty());
        }
        fs::rename(&away, &drive).unwrap();
        assert_eq!(Notes::new(list).look().files.len(), 1);
    }

    #[test]
    fn everything_goes_on_without_a_list() {
        let (folder, place, target) = unfinished();
        // A file is in the way.
        let list = folder.path().join("lists");
        fs::write(&list, "").unwrap();
        let notes = Notes::new(list.clone());
        notes.begins(&LocalFs, &place, &options(&target, 5));
        notes.ends(&LocalFs, &place);
        assert!(notes.look().is_empty());
        notes.close();
        assert!(list.is_file());
    }
}
