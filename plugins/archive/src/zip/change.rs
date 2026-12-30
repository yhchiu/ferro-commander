//! Zip archives as file systems. Changes are only remembered at first, apart from new
//! files, which are packed at once. In the end, everything goes into a new archive that
//! replaces the old one.

use super::{Zip, arrange, raw};
use crate::{
    error::needs_password,
    pack::{
        self, Destination, Item, Line, NOT_YET, Order, Writing,
        target::{Place, Stream, Target},
        zip::{Adder, Packed, Part},
    },
    source::File,
    tree::{Content, TOP, Tree},
};
use ferro_plugin::vfs::*;
use raw::{Edit, Extent, Header};
use std::{
    collections::{HashMap, HashSet},
    io::{self, Seek, SeekFrom, Write},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use zip::read::OwnedZipFileEntry;

/// Some programs expect these at the beginning of a file that is a zip archive only on the
/// inside.
const FIRST: [&[u8]; 4] = [
    b"mimetype",
    b"META-INF/",
    b"META-INF/MANIFEST.MF",
    b"[Content_Types].xml",
];

pub struct ZipFs(Arc<Inner>);

struct Inner {
    target: Target,
    state: Mutex<State>,
}

struct State {
    zip: Arc<Zip>,
    tree: Tree,
    /// Where the entries of the archive are in the tree.
    places: Vec<usize>,
    /// What is new, by its place.
    new: HashMap<usize, New>,
    /// Other attributes, by the place.
    changed: HashMap<usize, MetaChange>,
    /// The places of what has another path, and of folders with that.
    moved: HashSet<usize>,
    /// Whether the archive is different from the file.
    is_different: bool,
    line: Line,
    part: Option<Arc<Mutex<Part>>>,
    /// Entries that are in the part already, and where.
    first: HashMap<usize, u64>,
    /// How many files were sent to be packed.
    sent: usize,
}

enum New {
    /// A folder or a link.
    Small,
    /// The number of the file in the [`Part`].
    File(usize),
}

impl State {
    fn new(zip: Zip) -> Result<Self> {
        let (tree, places) = arrange(&zip)?;
        Ok(Self {
            line: Line::new(Arc::default()),
            zip: Arc::new(zip),
            tree,
            places,
            new: HashMap::new(),
            changed: HashMap::new(),
            moved: HashSet::new(),
            is_different: false,
            part: None,
            first: HashMap::new(),
            sent: 0,
        })
    }

    /// Fails if nothing can be changed now, or never.
    fn check(&self) -> Result<()> {
        let reason = if self.zip.file.is_split() {
            "archives that consist of several files cannot be changed"
        } else if self.zip.has_others {
            "archives that are programs cannot be changed"
        } else {
            return self.line.check();
        };
        Err(VfsError::new(ErrorKind::ReadOnly, reason))
    }

    /// The folder for something new, and its name.
    fn slot<'a>(&self, path: &'a VPath) -> Result<(usize, &'a str)> {
        let (Some(parent), Some(name)) = (path.parent(), path.name()) else {
            return Err(ErrorKind::AlreadyExists.into());
        };
        let folder = self.tree.folder(&parent)?;
        match self.tree.child(folder, name) {
            Some(_) => Err(ErrorKind::AlreadyExists.into()),
            None => Ok((folder, name)),
        }
    }

    /// Something that is there, and its name.
    fn existing<'a>(&self, path: &'a VPath) -> Result<(usize, &'a str)> {
        let place = self.tree.find(path, false).ok_or(ErrorKind::NotFound)?;
        let name = path.name().filter(|_| place != TOP);
        let name = name.ok_or_else(|| VfsError::other("this is the archive itself"))?;
        Ok((place, name))
    }

    fn is_folder(&self, place: usize) -> bool {
        self.tree.item(place).content == Content::Folder
    }

    fn insert_small(&mut self, path: &VPath, content: Content) -> Result<()> {
        self.check()?;
        let (folder, name) = self.slot(path)?;
        let item = Item::new(String::new(), &MetaChange::default());
        let place = self.tree.insert(folder, name, item.describe(content, 0))?;
        self.new.insert(place, New::Small);
        self.is_different = true;
        Ok(())
    }
}

/// Where a file goes that is being written.
enum Slot {
    /// It replaces the one with this place.
    Old(usize),
    New(usize, String),
}

struct Arrival {
    archive: Arc<Inner>,
    slot: Slot,
}

impl Destination for Arrival {
    fn send(&self, order: Order) -> Result<()> {
        let mut state = self.archive.state();
        self.archive.send(&mut state, order)
    }

    fn failure(&self) -> VfsError {
        self.archive.state().line.failure()
    }

    fn arrived(&self, item: &Item, size: u64) -> Result<()> {
        let state = &mut *self.archive.state();
        let entry = item.describe(Content::File(0), size);
        let place = match &self.slot {
            Slot::Old(place) => {
                *state.tree.item_mut(*place) = entry;
                state.changed.remove(place);
                *place
            }
            Slot::New(folder, name) => state.tree.insert(*folder, name, entry)?,
        };
        state.new.insert(place, New::File(state.sent - 1));
        state.is_different = true;
        Ok(())
    }
}

impl Drop for Arrival {
    fn drop(&mut self) {
        self.archive.state().line.let_go();
    }
}

impl ZipFs {
    pub(super) fn new(zip: Zip, around: Arc<dyn Vfs>, path: VPath) -> Result<Self> {
        Ok(Self(Arc::new(Inner {
            target: Target {
                around,
                path,
                replaces: true,
            },
            state: Mutex::new(State::new(zip)?),
        })))
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Has a file packed.
    fn send(&self, state: &mut State, order: Order) -> Result<()> {
        let part = match &state.part {
            Some(part) => part.clone(),
            None => {
                let mut place = self.target.place()?;
                if self.target.is_near() {
                    state.first = copy_first(&state.zip, &mut place)?;
                }
                let part = Arc::new(Mutex::new(Part::new(place)));
                state.part.insert(part).clone()
            }
        };
        let adder = Adder {
            part,
            level: state.zip.choices.level,
            password: state.zip.choices.password.clone(),
        };
        state.line.send(order, || Ok(Box::new(adder)))?;
        state.sent += 1;
        Ok(())
    }

    /// Writes the archive as it is now, and goes on with that.
    fn save(&self, state: &mut State) -> Result<()> {
        state.line.finish()?;
        if !state.is_different {
            return Ok(());
        }
        // Without this, there would be no use in trying again.
        state
            .line
            .close(VfsError::other("the archive could not be written"));
        let part = state.part.take().and_then(Arc::into_inner);
        let part = part.map(|part| part.into_inner().unwrap_or_else(PoisonError::into_inner));
        let (place, files) = part.map_or((None, Vec::new()), |part| (Some(part.place), part.files));

        let sources = Sources { place, files };
        self.write(state, sources)?;

        let old = state.zip.clone();
        let file = File::new(self.target.around.clone(), self.target.path.clone())?;
        let mut zip = super::read(file)?;
        zip.choices = old.choices.clone();
        *state = State::new(zip)?;
        Ok(())
    }

    fn write(&self, state: &State, sources: Sources) -> Result<()> {
        let Sources { mut place, files } = sources;
        let zip = &*state.zip;
        let paths = state.paths();
        let edits = state.edits(&paths);

        // The new files are where they should be if every one of them is still wanted.
        let is_unchanged = |path: &Path| {
            let New::File(number) = state.new.get(&path.place)? else {
                return None;
            };
            let packed = files.get(*number)?.as_ref()?;
            let is_same = packed.path == path.path && !state.changed.contains_key(&path.place);
            is_same.then_some(())
        };
        let kept = paths.iter().filter_map(is_unchanged).count();
        let is_first_kept = |index: &usize| matches!(edits[*index], Fate::Stays);
        let goes_on = self.target.is_near()
            && kept == files.iter().flatten().count()
            && state.first.keys().all(is_first_kept);
        let mut output = match place.take_if(|_| goes_on) {
            Some(place) => Output::Place(place),
            None => Output::Stream(self.target.stream()?, 0),
        };

        let mut starts = vec![None; zip.entries.len()];
        self.copy_old(state, &edits, goes_on, &mut starts, &mut output)?;
        let mut list = Vec::new();
        let mut headers = zip.file.read_at(0);
        for (index, start) in starts.iter().enumerate() {
            let Some(start) = *start else {
                continue;
            };
            let at = zip.entries[index].central_header_start();
            headers.seek(SeekFrom::Start(at))?;
            let mut header = Header::read(&mut headers, false)?;
            if let Fate::Changes(edit) = &edits[index] {
                header.edit(edit, zip.choices.names);
            }
            list.push((header, start));
        }
        headers.rest();

        for path in &paths {
            let Some(new) = state.new.get(&path.place) else {
                if path.is_lost {
                    // Otherwise the folder would be gone with the last file in it.
                    list.push(add_small(state, path, &mut output)?);
                }
                continue;
            };
            let New::File(number) = new else {
                list.push(add_small(state, path, &mut output)?);
                continue;
            };
            let packed = files.get(*number).and_then(Option::as_ref);
            let packed = packed.ok_or_else(|| VfsError::other("a new file is missing"))?;
            let mut header = packed.header.clone();
            let mut start = packed.start;
            if let Some(place) = &mut place {
                let edit = Edit {
                    name: (packed.path != path.path).then(|| names::encode(&path.path)),
                    ..state.attributes(path.place)
                };
                let extent = Extent {
                    start,
                    limit: packed.end,
                    packed: header.packed(),
                    size: 0,
                    crc: 0,
                };
                start = output.position();
                let file = place.written()?;
                raw::copy(file, &extent, Some(&edit), zip.choices.names, &mut output)?;
                header.edit(&edit, zip.choices.names);
            }
            list.push((header, start));
        }

        let start = output.position();
        let count = list.len() as u64;
        for (mut header, start) in list {
            header.set_offset(start);
            header.write(&mut output)?;
        }
        let size = output.position() - start;
        output.write_all(&raw::ending(count, start, size, &zip.comment))?;
        // Some systems do not replace a file that is open.
        zip.file.close();
        output.finish()
    }

    /// Copies what stays in the archive, in the order that it has there.
    fn copy_old(
        &self,
        state: &State,
        edits: &[Fate],
        goes_on: bool,
        starts: &mut [Option<u64>],
        output: &mut Output,
    ) -> Result<()> {
        let zip = &*state.zip;
        let extents = extents(zip);
        let mut order: Vec<_> = (0..extents.len()).collect();
        order.sort_by_key(|index| extents[*index].start);
        let mut source = zip.file.read_at(0);
        // Several items of the list can share a file.
        let mut last = None;
        for index in order {
            let extent = &extents[index];
            let edit = match &edits[index] {
                Fate::Goes => continue,
                Fate::Stays => None,
                Fate::Changes(edit) => Some(edit),
            };
            if let Some(start) = state.first.get(&index).filter(|_| goes_on) {
                starts[index] = Some(*start);
                continue;
            }
            if let Some((old, new)) = last
                && old == extent.start
            {
                starts[index] = Some(new);
                continue;
            }
            let start = output.position();
            raw::copy(&mut source, extent, edit, zip.choices.names, output)?;
            starts[index] = Some(start);
            last = Some((extent.start, start));
        }
        source.rest();
        Ok(())
    }
}

/// What was packed so far.
struct Sources {
    place: Option<Place>,
    files: Vec<Option<Packed>>,
}

/// Where the new archive goes.
enum Output {
    /// After the new files, which are there already.
    Place(Place),
    /// Next to the old archive, with the number of bytes so far.
    Stream(Stream, u64),
}

impl Output {
    fn position(&self) -> u64 {
        match self {
            Self::Place(place) => place.position(),
            Self::Stream(_, written) => *written,
        }
    }

    fn finish(self) -> Result<()> {
        match self {
            Self::Place(place) => place.finish(),
            Self::Stream(stream, _) => stream.finish(),
        }
    }
}

impl Write for Output {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match self {
            Self::Place(place) => place.write(data),
            Self::Stream(stream, written) => {
                let count = stream.write(data)?;
                *written += count as u64;
                Ok(count)
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Place(place) => place.flush(),
            Self::Stream(stream, _) => stream.flush(),
        }
    }
}

/// What becomes of an entry of the old archive.
enum Fate {
    Goes,
    Stays,
    Changes(Edit),
}

/// Something in the new archive.
struct Path {
    place: usize,
    path: String,
    /// Whether the path is another one than in the old archive.
    is_moved: bool,
    /// Whether this is a folder that is nowhere mentioned, and has nothing in it.
    is_lost: bool,
}

impl State {
    /// Everything that is there now, folders before what is in them.
    fn paths(&self) -> Vec<Path> {
        let mentioned: HashSet<_> = self.places.iter().collect();
        let mut paths = vec![Path {
            place: TOP,
            path: String::new(),
            is_moved: false,
            is_lost: false,
        }];
        let mut next = 0;
        while next < paths.len() {
            let folder = &paths[next];
            let start = match folder.path.as_str() {
                "" => String::new(),
                path => format!("{path}/"),
            };
            let is_moved = folder.is_moved;
            let children = self.tree.children(folder.place);
            let children: Vec<_> = children
                .map(|(name, place)| Path {
                    place,
                    path: format!("{start}{name}"),
                    is_moved: is_moved || self.moved.contains(&place),
                    is_lost: self.is_folder(place)
                        && !mentioned.contains(&place)
                        && self.tree.children(place).len() == 0,
                })
                .collect();
            paths.extend(children);
            next += 1;
        }
        paths.remove(0);
        paths
    }

    /// What becomes of the entries of the old archive.
    fn edits(&self, paths: &[Path]) -> Vec<Fate> {
        let paths: HashMap<_, _> = paths.iter().map(|path| (path.place, path)).collect();
        let entries = self.zip.entries.iter().zip(&self.places);
        let fate = |(entry, place): (&OwnedZipFileEntry, &usize)| {
            if *place == TOP {
                return Fate::Stays;
            }
            let Some(path) = paths.get(place).filter(|_| !self.new.contains_key(place)) else {
                return Fate::Goes;
            };
            let mut edit = self.attributes(*place);
            // Old programs for Windows had no permissions, and may have encoded the name
            // in some way of their own.
            if path.is_moved || edit.mode.is_some() && super::is_dos(entry) {
                let is_folder = entry.name_raw().ends_with(b"/") || entry.is_dir();
                let end = if is_folder { "/" } else { "" };
                edit.name = Some(names::encode(&format!("{}{end}", path.path)));
            }
            if edit.name.is_none() && edit.modified.is_none() && edit.mode.is_none() {
                Fate::Stays
            } else {
                Fate::Changes(edit)
            }
        };
        entries.map(fate).collect()
    }

    /// The attributes that were changed.
    fn attributes(&self, place: usize) -> Edit {
        let change = self.changed.get(&place);
        let kind = match self.tree.item(place).content {
            Content::Folder => 0o040_000,
            Content::Link(_) => 0o120_000,
            _ => 0o100_000,
        };
        Edit {
            name: None,
            modified: change.and_then(|change| change.modified),
            mode: change
                .and_then(|change| change.mode)
                .map(|mode| kind | mode & 0o7777),
        }
    }
}

/// Adds a folder or link. Returns what goes into the list, and where it is.
fn add_small(state: &State, path: &Path, output: &mut Output) -> Result<(Header, u64)> {
    let entry = state.tree.item(path.place);
    let change = MetaChange {
        modified: entry.modified,
        mode: entry.mode,
        ..MetaChange::default()
    };
    let item = Item::new(path.path.clone(), &change);
    let target = match &entry.content {
        Content::Link(target) => Some(target.as_str()),
        _ => None,
    };
    let (bytes, header) = pack::zip::small(&item, target)?;
    let start = output.position();
    output.write_all(&bytes)?;
    Ok((header, start))
}

/// Where the files of an archive are.
fn extents(zip: &Zip) -> Vec<Extent> {
    let mut starts: Vec<_> = zip.entries.iter().map(|it| it.header_start()).collect();
    starts.sort_unstable();
    let extent = |entry: &OwnedZipFileEntry| {
        let start = entry.header_start();
        let next = starts.partition_point(|other| *other <= start);
        Extent {
            start,
            limit: starts.get(next).copied().unwrap_or(zip.list),
            packed: entry.compressed_size(),
            size: entry.size(),
            crc: entry.crc32(),
        }
    };
    zip.entries.iter().map(extent).collect()
}

/// Copies the files that have to stay at the beginning. Returns where they are.
fn copy_first(zip: &Zip, place: &mut Place) -> Result<HashMap<usize, u64>> {
    let mut entries: Vec<_> = zip.entries.iter().enumerate().collect();
    entries.sort_by_key(|(_, entry)| entry.header_start());
    let first = entries
        .iter()
        .take_while(|(_, entry)| FIRST.contains(&entry.name_raw()));
    let extents = extents(zip);
    let mut source = zip.file.read_at(0);
    let mut starts = HashMap::new();
    for (index, _) in first {
        starts.insert(*index, place.position());
        raw::copy(
            &mut source,
            &extents[*index],
            None,
            zip.choices.names,
            place,
        )?;
    }
    source.rest();
    Ok(starts)
}

impl Vfs for ZipFs {
    fn label(&self) -> String {
        String::new()
    }

    fn caps(&self) -> Caps {
        let zip = &self.0.state().zip;
        if zip.file.is_split() || zip.has_others {
            return Caps::default();
        }
        let mut caps = Caps::WRITE
            | Caps::RENAME
            | Caps::SET_MODIFIED
            | Caps::SET_MODE
            | Caps::SYMLINK
            | Caps::WHOLE_FILES
            | Caps::APPEARS_COMPLETE;
        if !self.0.target.is_near() {
            caps |= Caps::DRAFTS;
        }
        caps
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.0.state().tree.list(dir)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.0.state().tree.stat(path)
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let (zip, number) = {
            let state = self.0.state();
            let number = state.tree.file(path)?;
            let place = state.tree.find(path, true);
            if place.is_some_and(|place| state.new.contains_key(&place)) {
                return pack::unsupported(NOT_YET);
            }
            (state.zip.clone(), number)
        };
        zip.open(number, offset)
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        pack::refuse_to_append(options)?;
        let state = &mut *self.0.state();
        state.check()?;
        if state.zip.choices.password.is_none() && state.zip.is_encrypted() {
            return Err(needs_password());
        }
        let slot = match state.tree.find(path, true) {
            Some(_) if options.mode == WriteMode::CreateNew => {
                return Err(ErrorKind::AlreadyExists.into());
            }
            Some(place) if state.is_folder(place) => return Err(ErrorKind::IsADirectory.into()),
            Some(place) => Slot::Old(place),
            None => {
                let (folder, name) = state.slot(path)?;
                Slot::New(folder, name.to_owned())
            }
        };
        let path = match &slot {
            Slot::Old(place) => state.tree.path(*place),
            Slot::New(folder, name) => match state.tree.path(*folder).as_str() {
                "" => name.clone(),
                folder => format!("{folder}/{name}"),
            },
        };
        let arrival = Arrival {
            archive: self.0.clone(),
            slot,
        };
        let item = Item::new(path, &options.meta);
        Ok(Writing::begin(&mut state.line, arrival, item, options))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.0.state().insert_small(path, Content::Folder)
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        let target = Content::Link(pack::link_target(target));
        self.0.state().insert_small(path, target)
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        let state = &mut *self.0.state();
        state.check()?;
        let (place, _) = state.existing(path)?;
        let item = state.tree.item_mut(place);
        item.modified = change.modified.or(item.modified);
        item.mode = change.mode.or(item.mode);
        if !matches!(state.new.get(&place), Some(New::Small)) {
            if state.is_folder(place) && !state.places.contains(&place) {
                // Nobody has said anything about this folder so far.
                state.new.insert(place, New::Small);
            } else {
                let known = state.changed.entry(place).or_default();
                known.modified = change.modified.or(known.modified);
                known.mode = change.mode.or(known.mode);
            }
        }
        state.is_different = true;
        Ok(())
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        let state = &mut *self.0.state();
        state.check()?;
        let (place, name) = state.existing(path)?;
        if state.is_folder(place) {
            return Err(ErrorKind::IsADirectory.into());
        }
        state.tree.detach(place, name);
        state.is_different = true;
        Ok(())
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        let state = &mut *self.0.state();
        state.check()?;
        let (place, name) = state.existing(path)?;
        if !state.is_folder(place) {
            return Err(ErrorKind::NotADirectory.into());
        }
        if state.tree.children(place).len() > 0 {
            return Err(ErrorKind::NotEmpty.into());
        }
        state.tree.detach(place, name);
        state.is_different = true;
        Ok(())
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        let state = &mut *self.0.state();
        state.check()?;
        let (place, old_name) = state.existing(from)?;
        let (Some(parent), Some(name)) = (to.parent(), to.name()) else {
            return Err(ErrorKind::AlreadyExists.into());
        };
        let folder = state.tree.folder(&parent)?;
        if state.tree.is_below(place, folder) {
            return Err(VfsError::other("cannot move a folder into itself"));
        }
        if let Some(other) = state.tree.child(folder, name) {
            if other == place {
                return Ok(());
            }
            if !overwrite {
                return Err(ErrorKind::AlreadyExists.into());
            }
            match (state.is_folder(place), state.is_folder(other)) {
                (false, true) => return Err(ErrorKind::IsADirectory.into()),
                (true, false) => return Err(ErrorKind::NotADirectory.into()),
                (true, true) if state.tree.children(other).len() > 0 => {
                    return Err(ErrorKind::NotEmpty.into());
                }
                _ => state.tree.detach(other, name),
            }
        }
        state.tree.detach(place, old_name);
        state.tree.attach(folder, name, place);
        state.moved.insert(place);
        state.is_different = true;
        Ok(())
    }

    /// Replaces the file.
    fn sync(&self, _: &VPath) -> Result<()> {
        let state = &mut *self.0.state();
        self.0.save(state)
    }
}
