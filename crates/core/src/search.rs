//! Searching for files, and measuring folders, in the background.

use crate::{Location, pattern::Pattern, walk::walk};
use encoding_rs::{BIG5, CoderResult, Decoder, Encoding, GBK, SHIFT_JIS, UTF_16BE, UTF_16LE};
use ferro_vfs::{Entry, Kind, Result, VPath, Vfs};
use regex::bytes::{Regex, RegexBuilder};
use std::{
    fmt::Write as _,
    io::Read,
    ops::ControlFlow,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// What to look for. The default finds everything.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub name: Pattern,
    /// Text the file has to contain. Empty for any.
    pub text: String,
    pub match_case: bool,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    /// Milliseconds since the Unix epoch.
    pub modified_after: Option<i64>,
    pub modified_before: Option<i64>,
    pub skip_hidden: bool,
    /// How many levels of folders to enter. All if `None`.
    pub max_depth: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The folder that contains the item.
    pub dir: VPath,
    pub entry: Entry,
}

#[derive(Debug, Clone, Default)]
pub struct Status {
    /// Folder being looked at.
    pub current: Option<VPath>,
    pub folders: u64,
    /// Folders and files that could not be read.
    pub unreadable: u64,
    pub over: bool,
}

#[derive(Default)]
struct Shared {
    found: Vec<Found>,
    status: Status,
    cancelled: bool,
}

/// A running search. Dropping it stops the search.
pub struct Search(Arc<Mutex<Shared>>);

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Search {
    /// Starts looking in `place`. `notify` is called when it is over.
    pub fn start(place: Location, query: Query, notify: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let search = Self(shared.clone());
        std::thread::spawn(move || {
            run(&place, &query, &shared);
            lock(&shared).status.over = true;
            notify();
        });
        search
    }

    /// Takes what was found since the last call.
    pub fn take(&self) -> Vec<Found> {
        std::mem::take(&mut lock(&self.0).found)
    }

    pub fn status(&self) -> Status {
        lock(&self.0).status.clone()
    }

    pub fn cancel(&self) {
        lock(&self.0).cancelled = true;
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn run(place: &Location, query: &Query, shared: &Mutex<Shared>) {
    let needle = (!query.text.is_empty()).then(|| Needle::new(&query.text, query.match_case));
    let max_depth = query.max_depth.unwrap_or(usize::MAX);
    walk(&*place.fs, &place.path, max_depth, |dir, listing| {
        {
            let mut shared = lock(shared);
            shared.status.current = Some(dir.clone());
            shared.status.folders += 1;
            shared.status.unreadable += u64::from(listing.is_err());
        }
        for entry in listing.unwrap_or_default() {
            if lock(shared).cancelled {
                return ControlFlow::Break(());
            }
            if !matches(query, &entry) {
                continue;
            }
            if let Some(needle) = &needle {
                if !matches!(entry.kind, Kind::File | Kind::LinkToFile) {
                    continue;
                }
                let path = dir.child(&entry.name);
                match needle.is_in_file(&*place.fs, &path, || lock(shared).cancelled) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(_) => {
                        lock(shared).status.unreadable += 1;
                        continue;
                    }
                }
            }
            let dir = dir.clone();
            lock(shared).found.push(Found { dir, entry });
        }
        ControlFlow::Continue(())
    });
}

fn matches(query: &Query, entry: &Entry) -> bool {
    let sized = query.min_size.is_some() || query.max_size.is_some();
    query.name.matches(&entry.name)
        && !(query.skip_hidden && entry.hidden)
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
struct Needle {
    regex: Regex,
    /// Bytes that may belong to a match which is cut off at the end of a block.
    overlap: usize,
}

impl Needle {
    fn new(text: &str, match_case: bool) -> Self {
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
        }
    }

    fn is_in_file(&self, fs: &dyn Vfs, path: &VPath, stop: impl Fn() -> bool) -> Result<bool> {
        let mut reader = fs.open_read(path, 0)?;
        let mut block = vec![0; 256 << 10];
        let mut text: Vec<u8> = Vec::new();
        let mut decoder: Option<Decoder> = None;
        let mut first = true;
        loop {
            let count = reader.read(&mut block)?;
            let data = &block[..count];
            if first {
                first = false;
                decoder = Encoding::for_bom(data)
                    .map(|(encoding, _)| encoding)
                    .filter(|encoding| [UTF_16LE, UTF_16BE].contains(encoding))
                    .map(Encoding::new_decoder);
            }
            match &mut decoder {
                Some(decoder) => decode(decoder, data, count == 0, &mut text),
                None => text.extend_from_slice(data),
            }
            if self.regex.is_match(&text) {
                return Ok(true);
            }
            if count == 0 || stop() {
                return Ok(false);
            }
            let done = text.len().saturating_sub(self.overlap);
            text.drain(..done);
        }
    }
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
            walk(&*place.fs, &place.path, usize::MAX, |_, listing| {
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
            });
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
