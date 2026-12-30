//! Searching for files, and measuring folders, in the background.

use crate::{
    Location, encoding,
    online::{Consent, Missing},
    pattern::{self, Names, Pattern},
    walk::walk,
};
use encoding_rs::{
    BIG5, CoderResult, Decoder, Encoding, GBK, SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE,
};
use ferro_vfs::{Entry, Kind, Need, Result, VPath, Vfs, VfsError};
use regex::bytes::{Regex, RegexBuilder};
use std::{
    cell::{Cell, RefCell},
    fmt::Write as _,
    io::Read,
    ops::ControlFlow,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

/// How many archives may be in each other. Some contain themselves, without an end.
const MAX_ARCHIVES: usize = 8;

/// What to look for. The default finds everything.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub name: Pattern,
    /// What the file has to contain, if that matters.
    pub text: Option<Needle>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    /// Milliseconds since the Unix epoch.
    pub modified_after: Option<i64>,
    pub modified_before: Option<i64>,
    /// Whether to leave out hidden files, and what is in hidden folders.
    pub skip_hidden: bool,
    /// Folders to leave out with everything in them.
    pub skip: Names,
    /// How many levels of folders to enter. All if `None`.
    pub max_depth: Option<usize>,
}

/// Returns the top folder of an archive, or `None` if a file is none. It is asked about
/// every file, so opening the archive has to wait until somebody reads from it.
///
/// If the archive has to be copied first, and nobody agreed to that, preparing it fails with
/// [`VfsError::copy_first`]. The second value says whether somebody did.
///
/// [`VfsError::copy_first`]: ferro_vfs::VfsError::copy_first
pub type OpenArchive = Box<dyn Fn(&Location, bool) -> Option<Location> + Send>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The archives around the item, beginning with the outermost one. Each path is one
    /// in the archive before.
    pub archives: Arc<[VPath]>,
    /// The folder that contains the item.
    pub dir: VPath,
    pub entry: Entry,
}

#[derive(Debug, Clone, Default)]
pub struct Status {
    /// Folder being looked at, with the archives around it like in [`Found`].
    pub current: Option<(Arc<[VPath]>, VPath)>,
    /// Folders and archives.
    pub folders: u64,
    /// Folders, archives and files that could not be read.
    pub unreadable: u64,
    /// Files to look into that are only online, and archives that have to be copied for
    /// that. The search waits until somebody says whether to do so, see [`Search::fetch`].
    pub missing: Option<Missing>,
    /// Files that nobody looked into, because they are only online.
    pub left_out: u64,
    /// Archives that nobody looked into, because they were not copied.
    pub archives_left_out: u64,
    pub over: bool,
}

#[derive(Default)]
struct Shared {
    found: Vec<Found>,
    status: Status,
}

/// A running search. Dropping it stops the search.
pub struct Search {
    shared: Arc<Mutex<Shared>>,
    consent: Arc<Consent>,
    stop: Arc<AtomicBool>,
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Search {
    /// Starts looking in `place`, and in archives if there is something that opens them.
    /// `notify` is called when it is over.
    pub fn start(
        place: Location,
        query: Query,
        open: Option<OpenArchive>,
        notify: impl Fn() + Send + 'static,
    ) -> Self {
        let search = Self {
            shared: Arc::default(),
            consent: Arc::default(),
            stop: Arc::default(),
        };
        let shared = search.shared.clone();
        let seeker = Seeker {
            query,
            open,
            later: RefCell::default(),
            may_fetch: Cell::default(),
            shared: shared.clone(),
            consent: search.consent.clone(),
            stop: search.stop.clone(),
        };
        std::thread::spawn(move || {
            let _ = seeker.look(&place);
            lock(&shared).status.over = true;
            notify();
        });
        search
    }

    /// Takes what was found since the last call.
    pub fn take(&self) -> Vec<Found> {
        std::mem::take(&mut lock(&self.shared).found)
    }

    pub fn status(&self) -> Status {
        let missing = self.consent.question();
        Status {
            missing,
            ..lock(&self.shared).status.clone()
        }
    }

    /// Says whether to fetch the files that are only online, and to copy the archives.
    /// Otherwise nobody looks into them.
    pub fn fetch(&self, may_fetch: bool) {
        self.consent.answer(may_fetch);
    }

    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.consent.stop();
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// A file that has to be read, and where it is.
struct Reading {
    place: Location,
    archives: Arc<[VPath]>,
    dir: VPath,
    entry: Entry,
    /// Whether it has to contain the text. All the rest matches.
    has_text: bool,
    /// What it contains, if it is an archive to look into.
    top: Option<Location>,
    /// How much has to be copied before that.
    to_copy: Option<u64>,
}

impl Reading {
    fn missing(&self) -> Missing {
        match self.to_copy {
            Some(bytes) => Missing {
                archives: 1,
                archive_bytes: bytes,
                ..Missing::default()
            },
            None => [&self.entry].into_iter().collect(),
        }
    }
}

struct Seeker {
    query: Query,
    open: Option<OpenArchive>,
    /// Files that are only online, and archives that have to be copied. They come last, so
    /// that the rest is found without them.
    later: RefCell<Vec<Reading>>,
    /// Whether somebody agreed to that.
    may_fetch: Cell<bool>,
    shared: Arc<Mutex<Shared>>,
    consent: Arc<Consent>,
    stop: Arc<AtomicBool>,
}

impl Seeker {
    fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn look(&self, place: &Location) -> ControlFlow<()> {
        let depth = self.query.max_depth.unwrap_or(usize::MAX);
        self.look_in(place, &Arc::default(), depth)?;
        let later = self.later.take();
        if later.is_empty() {
            return ControlFlow::Continue(());
        }
        let missing = later.iter().map(Reading::missing).sum();
        let may_fetch = self.consent.ask(missing, &self.stop);
        if self.is_stopped() {
            return ControlFlow::Break(());
        }
        if !may_fetch {
            let archives = later.iter().filter(|reading| reading.to_copy.is_some());
            let archives = archives.count();
            let status = &mut lock(&self.shared).status;
            status.archives_left_out = archives as u64;
            status.left_out = (later.len() - archives) as u64;
            return ControlFlow::Continue(());
        }
        self.may_fetch.set(true);
        for mut reading in later {
            {
                let status = &mut lock(&self.shared).status;
                status.current = Some((reading.archives.clone(), reading.dir.clone()));
            }
            if reading.to_copy.is_none() {
                self.look_for_text(&reading)?;
            }
            reading.top = self.open(&reading.place, &reading.dir, &reading.entry);
            self.look_into(reading)?;
        }
        ControlFlow::Continue(())
    }

    /// Looks for files in a folder and, if they may be this deep, those below it. Breaks
    /// if the search is stopped.
    fn look_in(
        &self,
        place: &Location,
        archives: &Arc<[VPath]>,
        max_depth: usize,
    ) -> ControlFlow<()> {
        let query = &self.query;
        let is_skipped = |entry: &Entry| {
            query.skip_hidden && entry.hidden
                || entry.kind == Kind::Dir && query.skip.have(&entry.name)
        };
        let enter = |entry: &Entry| !is_skipped(entry);
        let mut end = ControlFlow::Continue(());
        walk(&*place.fs, &place.path, max_depth, enter, |dir, listing| {
            {
                let status = &mut lock(&self.shared).status;
                status.current = Some((archives.clone(), dir.clone()));
                status.folders += 1;
                status.unreadable += u64::from(listing.is_err());
            }
            let entries = listing.unwrap_or_default();
            end = self.look_at(place, archives, dir, entries, is_skipped);
            end
        });
        end
    }

    fn look_at(
        &self,
        place: &Location,
        archives: &Arc<[VPath]>,
        dir: &VPath,
        entries: Vec<Entry>,
        is_skipped: impl Fn(&Entry) -> bool,
    ) -> ControlFlow<()> {
        let mut inside = Vec::new();
        for entry in entries {
            if self.is_stopped() {
                return ControlFlow::Break(());
            }
            if is_skipped(&entry) {
                continue;
            }
            let is_file = matches!(entry.kind, Kind::File | Kind::LinkToFile);
            let top = is_file.then(|| self.open(place, dir, &entry)).flatten();
            let is_match = matches(&self.query, &entry);
            let has_text = is_match && is_file && self.query.text.is_some();
            if is_match && self.query.text.is_none() {
                lock(&self.shared).found.push(Found {
                    archives: archives.clone(),
                    dir: dir.clone(),
                    entry: entry.clone(),
                });
            }
            if !has_text && top.is_none() {
                continue;
            }
            let reading = Reading {
                place: place.clone(),
                archives: archives.clone(),
                dir: dir.clone(),
                entry,
                has_text,
                top,
                to_copy: None,
            };
            if reading.entry.online_only {
                self.later.borrow_mut().push(reading);
                continue;
            }
            self.look_for_text(&reading)?;
            if reading.top.is_some() {
                inside.push(reading);
            }
        }
        inside.into_iter().try_for_each(|file| self.look_into(file))
    }

    fn open(&self, place: &Location, dir: &VPath, entry: &Entry) -> Option<Location> {
        let file = Location::new(place.fs.clone(), dir.child(&entry.name));
        self.open.as_ref()?(&file, self.may_fetch.get())
    }

    /// Finds out whether a file contains the text.
    fn look_for_text(&self, file: &Reading) -> ControlFlow<()> {
        let Some(needle) = self.query.text.as_ref().filter(|_| file.has_text) else {
            return ControlFlow::Continue(());
        };
        let path = file.dir.child(&file.entry.name);
        let result = needle.is_in_file(&*file.place.fs, &path, || self.is_stopped());
        if self.is_stopped() {
            return ControlFlow::Break(());
        }
        let shared = &mut lock(&self.shared);
        match result {
            Ok(true) => shared.found.push(Found {
                archives: file.archives.clone(),
                dir: file.dir.clone(),
                entry: file.entry.clone(),
            }),
            Ok(false) => {}
            Err(_) => shared.status.unreadable += 1,
        }
        ControlFlow::Continue(())
    }

    /// Looks for files in an archive, if it is one.
    fn look_into(&self, mut file: Reading) -> ControlFlow<()> {
        let top = file.top.take();
        let Some(top) = top.filter(|_| file.archives.len() < MAX_ARCHIVES) else {
            return ControlFlow::Continue(());
        };
        let need = match self.query.text {
            Some(_) => Need::Contents,
            None => Need::Names,
        };
        let result = top.fs.prepare(need, &self.stop);
        if self.is_stopped() {
            return ControlFlow::Break(());
        }
        let to_copy = result.as_ref().err().and_then(VfsError::bytes_to_copy);
        if to_copy.is_some() && !self.may_fetch.get() {
            self.later.borrow_mut().push(Reading { to_copy, ..file });
            return ControlFlow::Continue(());
        }
        if result.is_err() {
            lock(&self.shared).status.unreadable += 1;
            return ControlFlow::Continue(());
        }
        // An archive is one file, however many folders are in it.
        let path = file.dir.child(&file.entry.name);
        let archives = file.archives.iter().cloned().chain([path]).collect();
        self.look_in(&top, &archives, usize::MAX)
    }
}

fn matches(query: &Query, entry: &Entry) -> bool {
    let sized = query.min_size.is_some() || query.max_size.is_some();
    query.name.matches(&entry.name)
        && !(sized && entry.kind.is_dir_like())
        && query.min_size.is_none_or(|min| entry.size >= min)
        && query.max_size.is_none_or(|max| entry.size <= max)
        && query
            .modified_after
            .is_none_or(|after| entry.modified.is_some_and(|time| time >= after))
        && query
            .modified_before
            .is_none_or(|before| entry.modified.is_some_and(|time| time <= before))
}

/// Text to find in files, in any of the encodings it may be stored in.
#[derive(Debug, Clone)]
pub struct Needle {
    regex: Regex,
    /// Bytes that may belong to a match which is cut off at the end of a block.
    overlap: usize,
    /// Whether this is a regular expression. Files have to be decoded for that:
    /// without it, a character of some other encoding is not a character.
    is_regex: bool,
}

impl Needle {
    pub fn new(text: &str, match_case: bool) -> Self {
        let mut pattern = regex::escape(text);
        if !text.is_ascii() {
            // Files from the time before Unicode.
            for encoding in [BIG5, GBK, SHIFT_JIS] {
                let (bytes, _, lossy) = encoding.encode(text);
                if !lossy {
                    pattern.push_str("|(?-u:");
                    for byte in &*bytes {
                        let _ = write!(pattern, "\\x{byte:02X}");
                    }
                    pattern.push(')');
                }
            }
        }
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!match_case)
            .size_limit(100 << 20)
            .build()
            .expect("the text is escaped");
        Self {
            regex,
            // A different case can take more bytes, but never this many.
            overlap: text.len() * 4,
            is_regex: false,
        }
    }

    /// A regular expression, in which `^` and `$` stand for the start and the
    /// end of a line. Matches that are longer than 64 KB may be missed. Fails
    /// with the reason if it is not valid.
    pub fn regex(text: &str, match_case: bool) -> Result<Self, String> {
        let regex = RegexBuilder::new(text)
            .case_insensitive(!match_case)
            .multi_line(true)
            .crlf(true)
            .build()
            .map_err(|error| pattern::reason(&error))?;
        Ok(Self {
            regex,
            overlap: 64 << 10,
            is_regex: true,
        })
    }

    /// What is needed to read a file that starts like this as UTF-8.
    fn decoder(&self, start: &[u8]) -> Option<Decoder> {
        let marked = Encoding::for_bom(start).map(|(encoding, _)| encoding);
        let encoding = match marked {
            None if self.is_regex && !encoding::is_binary(start) => encoding::detect(start).0,
            marked => marked?,
        };
        let is_needed =
            encoding != UTF_8 && (self.is_regex || [UTF_16LE, UTF_16BE].contains(&encoding));
        is_needed.then(|| encoding.new_decoder())
    }

    fn is_in_file(&self, fs: &dyn Vfs, path: &VPath, stop: impl Fn() -> bool) -> Result<bool> {
        /// Tells what `^` and similar signs mean where the last block ended.
        const CONTEXT: usize = 8;
        let mut reader = fs.open_read(path, 0)?;
        let mut block = vec![0; 256 << 10];
        let mut text: Vec<u8> = Vec::new();
        // Where matches can begin
        let mut from = 0;
        let mut decoder: Option<Decoder> = None;
        let mut first = true;
        loop {
            let count = fill(&mut *reader, &mut block)?;
            let mut data = &block[..count];
            if first {
                first = false;
                decoder = self.decoder(data);
                // Lines start after the mark.
                data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
            }
            match &mut decoder {
                Some(decoder) => decode(decoder, data, count == 0, &mut text),
                None => text.extend_from_slice(data),
            }
            let is_over = count == 0;
            if let Some(found) = self.regex.find_at(&text, from) {
                // More text can change what matches at the end, for example
                // because it is not the end of a line.
                let is_open = self.is_regex
                    && !is_over
                    && found.end() == text.len()
                    && found.len() < self.overlap;
                if !is_open {
                    return Ok(true);
                }
            }
            if is_over || stop() {
                return Ok(false);
            }
            from = text.len().saturating_sub(self.overlap).max(from);
            let done = from.saturating_sub(CONTEXT);
            text.drain(..done);
            from -= done;
        }
    }
}

/// Reads until the buffer is full or the file ends.
fn fill(reader: &mut dyn Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut count = 0;
    while count < buffer.len() {
        match reader.read(&mut buffer[count..]) {
            Ok(0) => break,
            Ok(more) => count += more,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(count)
}

fn decode(decoder: &mut Decoder, mut data: &[u8], last: bool, text: &mut Vec<u8>) {
    let mut buffer = [0; 8192];
    loop {
        let (result, read, written, _) = decoder.decode_to_utf8(data, &mut buffer, last);
        text.extend_from_slice(&buffer[..written]);
        data = &data[read..];
        if result == CoderResult::InputEmpty {
            return;
        }
    }
}

/// Size of a folder with everything in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Size {
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
    /// Whether everything was counted.
    pub complete: bool,
}

/// A folder being measured. Dropping it stops the count.
pub struct Measure(Arc<Mutex<(Size, bool)>>);

impl Measure {
    pub fn start(place: Location, notify: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new(Mutex::new((Size::default(), false)));
        let measure = Self(shared.clone());
        std::thread::spawn(move || {
            let everything = |_: &Entry| true;
            walk(
                &*place.fs,
                &place.path,
                usize::MAX,
                everything,
                |_, listing| {
                    let mut shared = lock(&shared);
                    let (size, cancelled) = &mut *shared;
                    for entry in listing.unwrap_or_default() {
                        if entry.kind == Kind::Dir {
                            size.folders += 1;
                        } else {
                            size.files += 1;
                        }
                        if entry.kind == Kind::File {
                            size.bytes += entry.size;
                        }
                    }
                    if *cancelled {
                        ControlFlow::Break(())
                    } else {
                        ControlFlow::Continue(())
                    }
                },
            );
            lock(&shared).0.complete = true;
            notify();
        });
        measure
    }

    pub fn size(&self) -> Size {
        lock(&self.0).0
    }
}

impl Drop for Measure {
    fn drop(&mut self) {
        lock(&self.0).1 = true;
    }
}
