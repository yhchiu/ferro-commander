//! Formats that need a program of their own: RAR, and rare ones that 7-Zip can read.
//!
//! The program writes everything to its standard output, one file after the other, so
//! nothing that an archive says about paths has any effect. It is told which files are
//! wanted if it would take too long to go through all of them.

mod find;
mod listing;
mod local;
mod run;

use crate::{
    Contents, Listing,
    error::{explain, needs_password},
    password,
    solid::{Solid, Unpacker},
    source::File,
    tree::{Content, Item, Tree},
    verified,
};
use ferro_plugin::{FileRequest, User, temporary, vfs::*};
use find::{Kind, Program};
use jiff::{
    civil::DateTime,
    tz::{Offset, TimeZone},
};
use listing::{Found, Listed, What};
use local::Local;
use run::Process;
use std::{
    collections::HashSet,
    ffi::OsString,
    io::{self, BufReader, Read, Write},
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// The file types that nothing but a program can read.
pub const TYPES: [&str; 2] = ["rar", "others"];

const RAR: &[u8] = b"Rar!\x1A\x07";
const DEBIAN: &[u8] = b"!<arch>\n";
/// How programs begin on Windows and Linux.
const PROGRAMS: [&[u8]; 2] = [b"MZ", b"\x7FELF"];
/// How far the beginning of an archive may be from that of a program that unpacks itself.
const PROGRAM: u64 = 1 << 20;
/// Data that are unpacked for nothing rather than starting the program again.
const NEAR: u64 = 4 << 20;
/// Names that a program gets at once. It compares each with everything in the archive.
const NAMES: usize = 500;
/// The same if starting again means to unpack everything again.
const SOLID_NAMES: usize = 20_000;
/// How much is unpacked to find out whether a password is right.
const TRIED: u64 = 16 << 20;
/// Links are not longer than this, and only that many are looked at.
const LINK: u64 = 4096;
const LINKS: usize = 1000;
/// Files whose size can only be found out by unpacking them.
const MEASURED: usize = 20;

/// Whether this is a RAR archive, or a program with one.
pub fn is_rar(file: &File, start: &[u8]) -> io::Result<bool> {
    if start.starts_with(RAR) {
        return Ok(true);
    }
    if !PROGRAMS.iter().any(|magic| start.starts_with(magic)) {
        return Ok(false);
    }
    let mut beginning = Vec::new();
    let end = file.len().min(PROGRAM);
    file.slice(0, end).read_to_end(&mut beginning)?;
    Ok(beginning.windows(RAR.len()).any(|window| window == RAR))
}

/// Whether there is any use in asking for a program because of a file that nobody knows.
pub fn is_worth_a_try(request: &FileRequest, start: &[u8]) -> bool {
    TYPES.contains(&&*request.file_type) || start.starts_with(DEBIAN) || find::has_seven_zip()
}

/// Whether it is sure that this is no program with a zip archive at its end. Looking there
/// would mean to copy the whole file if it is in another archive.
pub fn is_no_zip(request: &FileRequest, start: &[u8]) -> bool {
    let is_program = PROGRAMS.iter().any(|magic| start.starts_with(magic));
    !is_program && (start.starts_with(RAR) || TYPES.contains(&&*request.file_type))
}

/// Whether there are other files that belong to this one, as `a.z01` does to `a.zip`.
/// Parts like `a.zip.001` do not count, because [`File`] joins them.
pub fn has_parts(around: &dyn Vfs, request: &FileRequest) -> bool {
    let name = request.path.name().unwrap_or_default();
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    if ending.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    if names::first_part(name).is_some() {
        return true;
    }
    let others = request.path.parent().map(|folder| around.list(&folder));
    let is_part = |entry: &Entry| {
        let first = names::first_part(&entry.name);
        first.is_some_and(|first| first.eq_ignore_ascii_case(name))
    };
    matches!(others, Some(Ok(others)) if others.iter().any(is_part))
}

/// A file in the archive that the program can unpack.
#[derive(Debug, Clone, Default)]
struct Place {
    /// As the program writes it.
    name: String,
    /// Where it is if all of them come out one after the other. This is only true for
    /// files whose sizes are known.
    start: u64,
    end: u64,
    is_measured: bool,
    checksum: Option<u32>,
    is_encrypted: bool,
    /// Whether the program can be told to unpack this one.
    can_be_named: bool,
    /// The first file from which on all others up to this one can be named.
    group: usize,
}

impl Place {
    fn is_empty(&self) -> bool {
        self.end == self.start
    }
}

/// An archive that a program reads.
struct Source {
    program: Program,
    local: Arc<Local>,
    /// An option for the format, if the program should not find that out.
    format: Option<&'static str>,
    password: Option<String>,
    places: Vec<Place>,
    is_solid: bool,
    /// Whether nothing else comes out if all files are unpacked, and whether this is
    /// possible.
    is_exact: bool,
    can_be_whole: bool,
    /// Something could not be unpacked. What comes after it can still be reached by name.
    has_errors: AtomicBool,
    /// The program did not say which file it was.
    is_unsure: AtomicBool,
    /// Whether the password was good enough once.
    is_proven: AtomicBool,
}

fn is_about_password(text: &str) -> bool {
    text.to_ascii_lowercase().contains("password")
}

/// Turns the words of a program into an error.
fn failure(text: &str) -> VfsError {
    let lower = text.to_ascii_lowercase();
    if is_about_password(text) {
        let text = "this can only be read with the right password";
        return VfsError::new(ErrorKind::AuthFailed, text);
    }
    if lower.contains("memory") || lower.contains("unsupported method") {
        return VfsError::new(ErrorKind::Unsupported, text);
    }
    if lower.contains("no space") || lower.contains("write error") {
        return VfsError::new(ErrorKind::NoSpace, text);
    }
    VfsError::new(ErrorKind::Damaged, text)
}

/// A line that says that a file could not be unpacked: which one, if the program says
/// so, and why.
fn complaint(kind: Kind, line: &str) -> Option<(Option<&str>, &str)> {
    match kind {
        Kind::SevenZip => {
            // Everything else is about the archive, which is known already.
            let line = line.strip_prefix("ERROR: ")?;
            let (reason, name) = line.split_once(" : ").unzip();
            Some((name, reason.unwrap_or(line)))
        }
        Kind::Unrar => {
            // It may be longer, in which case it is about the same file.
            if line.starts_with("Enter password") || line.starts_with("Unexpected end") {
                return None;
            }
            if let Some(end) = line.rfind(" - checksum error") {
                return Some((Some(line[..end].trim_end()), "checksum error"));
            }
            let name = line.strip_prefix("Checksum error in the encrypted file ");
            let name = name.and_then(|name| name.split_once(". Corrupt file"));
            let name = name.map(|(name, _)| name);
            Some((name.or(line.strip_prefix("Incorrect password for ")), line))
        }
    }
}

impl Source {
    /// Starts the program, which writes these files, or all of them.
    fn start(&self, command: &str, files: Option<&Range<usize>>) -> Result<Process> {
        let names = match files {
            None => None,
            Some(files) => {
                let places = self.places[files.clone()].iter();
                let names = places.filter(|place| place.can_be_named);
                let names: Vec<_> = names.map(|place| &*place.name).collect();
                let mut file = tempfile::NamedTempFile::new_in(temporary::room().folder()?)?;
                file.write_all(names.join("\n").as_bytes())?;
                file.write_all(b"\n")?;
                Some(file.into_temp_path())
            }
        };
        let list = |prefix: &str| {
            let mut argument = OsString::from(prefix);
            argument.push(names.as_ref()?);
            Some(argument)
        };
        let is_listing = files.is_none() && command == self.listing();
        let mut arguments = vec![OsString::from(command)];
        let mut add = |new: &[&str]| arguments.extend(new.iter().map(OsString::from));
        match self.program.kind {
            Kind::SevenZip => {
                add(&["-sccUTF-8", "-spd"]);
                add(self.format.as_slice());
                match is_listing {
                    true => add(&["-slt"]),
                    false => add(&["-so", "-bd", "-bso0", "-bsp0"]),
                }
                if self.password.is_none() {
                    // It would ask otherwise.
                    add(&["-p"]);
                }
                arguments.extend(list("-i@"));
                arguments.extend(["--".into(), self.local.path.clone().into()]);
            }
            Kind::Unrar => {
                add(&["-cfg-"]);
                match is_listing {
                    // All parts, without the comment.
                    true => add(&["-v", "-c-"]),
                    // Older versions of files are listed as well.
                    false => add(&["-idq", "-ver"]),
                }
                add(match self.password {
                    None => &["-p-"],
                    Some(_) => &["-p"],
                });
                arguments.extend(["--".into(), self.local.path.clone().into()]);
                arguments.extend(list("@"));
            }
        }
        let password = self.password.as_deref();
        Process::start(&self.program.path, arguments, password, names)
    }

    fn listing(&self) -> &'static str {
        match self.program.kind {
            Kind::SevenZip => "l",
            Kind::Unrar => "vt",
        }
    }

    fn unpacking(&self) -> &'static str {
        match self.program.kind {
            Kind::SevenZip => "e",
            Kind::Unrar => "p",
        }
    }

    /// Asks the program for the contents. An error is about a password if the names are
    /// encrypted.
    fn list(&self) -> Result<Listed> {
        let mut process = self.start(self.listing(), None)?;
        let listed = listing::read(self.program.kind, BufReader::new(&mut process));
        let mut listed = listed.map_err(explain)?;
        let complaints = process.end();
        if listed.items.is_empty() {
            if complaints.iter().any(|line| is_about_password(line)) {
                return Err(needs_password());
            }
            let is_unknown = |line: &String| {
                line.contains("not RAR archive")
                    || (line.contains("open the file as") && line.contains("archive"))
            };
            if complaints.iter().any(is_unknown) {
                return Err(ErrorKind::Unsupported.into());
            }
        }
        // It repeats the name of the file, which may be that of a copy.
        let path = self.local.path.to_string_lossy();
        let complaints = complaints.into_iter().filter_map(|line| {
            let line = line.strip_prefix("ERROR: ").unwrap_or(&line);
            let line = line.replace(&*path, "");
            let line = line.trim().trim_start_matches(": ");
            let is_useful = !line.is_empty()
                && !line.starts_with("Enter password")
                && !line.starts_with("Errors: ")
                && !line.starts_with("Warnings: ");
            is_useful.then(|| line.to_owned())
        });
        listed.problems.extend(complaints);
        Ok(listed)
    }

    /// The file with the data at this position.
    fn at(&self, position: u64) -> usize {
        self.places.partition_point(|place| place.end <= position)
    }

    /// Where the program can start in order to get to this position.
    fn enter(&self, position: u64) -> u64 {
        let index = self.at(position);
        let Some(place) = self.places.get(index).filter(|place| place.can_be_named) else {
            return 0;
        };
        if self.has_errors.load(Ordering::Relaxed) {
            return place.start;
        }
        let first = match self.can_be_whole {
            true => 0,
            false => self.places[place.group].start,
        };
        if self.is_solid || place.start - first <= NEAR {
            first
        } else {
            place.start
        }
    }

    /// Starts the program so that it writes this file first, or everything. Returns the
    /// files that it writes.
    fn unpack(&self, index: usize) -> Result<(Process, Range<usize>)> {
        let can_be_named = self.places[index].can_be_named;
        let is_first = self.places[index].start == 0;
        if self.can_be_whole && (is_first || !can_be_named) {
            return Ok((self.start(self.unpacking(), None)?, 0..self.places.len()));
        }
        if !can_be_named {
            return Err(unreachable_name());
        }
        let limit = match (self.is_unsure.load(Ordering::Relaxed), self.is_solid) {
            (true, _) => 1,
            (false, true) => SOLID_NAMES,
            (false, false) => NAMES,
        };
        let first = &self.places[index];
        let others = self.places[index + 1..].iter().take(limit - 1);
        let others = others.take_while(|place| {
            let is_reachable = place.can_be_named || place.is_empty();
            place.group == first.group && is_reachable && !self.is_doubtful(place)
        });
        let count = match self.is_doubtful(first) {
            true => 1,
            false => 1 + others.count(),
        };
        let files = index..index + count;
        Ok((self.start(self.unpacking(), Some(&files))?, files))
    }

    /// 7-Zip replaces some characters in names with this one, so there may be no such file.
    /// Nobody would notice that the next one comes instead.
    fn is_doubtful(&self, place: &Place) -> bool {
        self.program.kind == Kind::SevenZip && place.checksum.is_none() && place.name.contains('_')
    }

    /// The same archive with a password. An empty one is none.
    fn with_password(&self, password: &str) -> Self {
        // The program reads no more than one line.
        let password = password.replace(['\r', '\n'], "");
        Self {
            program: self.program.clone(),
            local: self.local.clone(),
            password: Some(password).filter(|password| !password.is_empty()),
            places: self.places.clone(),
            has_errors: AtomicBool::new(false),
            is_unsure: AtomicBool::new(false),
            is_proven: AtomicBool::new(false),
            ..*self
        }
    }

    /// Decides how the files can be reached.
    fn arrange(&mut self) {
        let all: Vec<_> = self
            .places
            .iter()
            .map(|it| it.name.to_lowercase())
            .collect();
        let mut seen = HashSet::new();
        let twice: HashSet<_> = all.iter().filter(|name| !seen.insert(*name)).collect();
        // unrar puts the version behind a semicolon.
        let old = all.iter().filter_map(|name| name.rsplit_once(';'));
        let old: HashSet<_> = match self.program.kind {
            Kind::Unrar => old.map(|(name, _)| name).collect(),
            Kind::SevenZip => HashSet::new(),
        };
        let has_password = self.password.is_some();
        let mut group = 0;
        for (index, (place, name)) in self.places.iter_mut().zip(&all).enumerate() {
            let is_unique = !twice.contains(name) && !old.contains(&**name);
            place.can_be_named = is_unique
                && is_simple(self.program.kind, &place.name)
                && (has_password || !place.is_encrypted);
            place.group = group;
            // Without contents, it does not matter if it is left out.
            if !place.can_be_named && !place.is_empty() {
                group = index + 1;
            }
        }
        let is_whole = |place: &Place| place.is_measured && (has_password || !place.is_encrypted);
        self.can_be_whole = self.is_exact && self.places.iter().all(is_whole);
    }

    /// Unpacks a file whose size nobody knows.
    fn alone(&self, index: usize) -> Result<Alone> {
        let is_only = self.places.len() == 1;
        let names = index..index + 1;
        if !is_only && !self.places[index].can_be_named {
            return Err(unreachable_name());
        }
        Ok(Alone {
            process: self.start(self.unpacking(), (!is_only).then_some(&names))?,
            kind: self.program.kind,
        })
    }
}

fn unreachable_name() -> VfsError {
    let text = "this file cannot be unpacked because of its name";
    VfsError::new(ErrorKind::Unsupported, text)
}

/// Whether a program that gets this name looks for the file with exactly this name.
fn is_simple(kind: Kind, name: &str) -> bool {
    let separators: &[char] = match cfg!(windows) {
        true => &['/', '\\'],
        false => &['/'],
    };
    let mut segments = name.split(separators);
    let is_odd = |c: char| {
        c.is_control()
            || matches!(c, '*' | '?' | '"' | '\u{FFFD}' | '\u{E000}'..='\u{F8FF}')
            || (kind == Kind::Unrar && matches!(c, ';' | '\\'))
    };
    name.trim() == name
        && !name.contains(is_odd)
        && segments.all(|segment| !matches!(segment, "" | "." | ".."))
}

/// Everything from a certain file on, as one stream. The program is started as often as
/// necessary.
struct Run {
    process: Option<Process>,
    source: Arc<Source>,
    /// What the program writes.
    files: Range<usize>,
    position: u64,
    /// What was read too early, to find out whether there are complaints about the file
    /// before.
    ahead: Vec<u8>,
    /// Where the first file is that cannot be unpacked.
    failure: Option<(u64, VfsError)>,
    /// A complaint that does not say which file it is about. The program may be far ahead.
    vague: Option<VfsError>,
}

impl Run {
    fn new(source: Arc<Source>, position: u64) -> Self {
        Self {
            process: None,
            files: 0..0,
            source,
            position,
            ahead: Vec::new(),
            failure: None,
            vague: None,
        }
    }

    /// Where the data of this program end.
    fn end(&self) -> u64 {
        let last = self.files.end.checked_sub(1);
        last.map_or(0, |last| self.source.places[last].end)
    }

    /// Goes on with the next files.
    fn go_on(&mut self) -> Result<()> {
        // Not two at the same time.
        self.process = None;
        self.ahead.clear();
        self.vague = None;
        let next = self.source.at(self.position);
        let (mut process, files) = self.source.unpack(next)?;
        let start = self.source.places[files.start].start;
        // Some files can only be reached together with all others.
        let mut before = (&mut process).take(self.position - start);
        io::copy(&mut before, &mut io::sink())?;
        self.files = files;
        self.process = Some(process);
        Ok(())
    }

    fn take(&mut self, data: &mut [u8]) -> io::Result<usize> {
        if !self.ahead.is_empty() {
            let count = data.len().min(self.ahead.len());
            data[..count].copy_from_slice(&self.ahead[..count]);
            self.ahead.drain(..count);
            return Ok(count);
        }
        let process = self.process.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        loop {
            match process.read(data) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                result => return result,
            }
        }
    }

    /// Looks whether the program complains about a file that comes now or later.
    fn listen(&mut self, lines: &[String]) {
        for line in lines {
            log::debug!("{}: {line}", self.source.program.path.display());
            let Some((name, reason)) = complaint(self.source.program.kind, line) else {
                continue;
            };
            if self.failure.is_some() {
                continue;
            }
            let places = &self.source.places[self.files.clone()];
            let is_it = |place: &&Place| Some(&*place.name) == name;
            let ours = |place: &&Place| place.end > self.position && is_it(place);
            let mut error = failure(reason);
            if error.kind == ErrorKind::AuthFailed && self.source.is_proven.load(Ordering::Relaxed)
            {
                error = VfsError::new(ErrorKind::Damaged, reason);
            }
            if let Some(place) = places.iter().find(ours) {
                self.failure = Some((place.start, error));
            } else if !places.iter().any(|place| is_it(&place)) {
                self.source.is_unsure.store(true, Ordering::Relaxed);
                self.vague = Some(error);
            }
            // Otherwise it was read already, and whoever did that knows.
        }
    }

    fn listen_now(&mut self) {
        if let Some(process) = &mut self.process {
            let is_whole = |line: &str| {
                line.ends_with(" - checksum error") || line.ends_with("wrong password.")
            };
            let lines = process.complaints(is_whole);
            self.listen(&lines);
        }
    }

    /// The program has ended.
    fn listen_to_the_end(&mut self) -> Vec<String> {
        let lines = self.process.as_mut().map(Process::end).unwrap_or_default();
        self.listen(&lines);
        lines
    }

    fn check(&self) -> io::Result<()> {
        match &self.failure {
            Some((start, error)) if self.position >= *start => {
                self.source.has_errors.store(true, Ordering::Relaxed);
                Err(error.clone().into())
            }
            _ => Ok(()),
        }
    }
}

impl Read for Run {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.check()?;
        while self.process.is_none() || self.position >= self.end() {
            if self.source.at(self.position) >= self.source.places.len() {
                return Ok(0);
            }
            self.go_on()?;
        }
        if data.is_empty() {
            return Ok(0);
        }
        let place = &self.source.places[self.source.at(self.position)];
        // If there is no checksum, only the program notices that something is wrong, which
        // it says after the last byte.
        let is_checked = place.checksum.is_some();
        let can_be_named = place.can_be_named;
        let end = if is_checked { self.end() } else { place.end };
        let left = end - self.position;
        let len = data.len().min(left.try_into().unwrap_or(usize::MAX));
        let mut count = self.take(&mut data[..len])?;
        if count == 0 {
            let lines = self.listen_to_the_end();
            self.check()?;
            self.source.has_errors.store(true, Ordering::Relaxed);
            let error = self.vague.take().unwrap_or_else(|| {
                let line = lines.last().map(String::as_str);
                failure(line.unwrap_or("the end of the data is missing"))
            });
            return Err(error.into());
        }
        self.listen_now();
        if !is_checked && count as u64 == left && self.ahead.is_empty() {
            let mut ahead = vec![0; 64 << 10];
            let more = self.take(&mut ahead)?;
            ahead.truncate(more);
            self.ahead = ahead;
            match more {
                0 => drop(self.listen_to_the_end()),
                _ => self.listen_now(),
            }
        }
        if let Some(error) = self.vague.take_if(|_| !is_checked) {
            self.source.has_errors.store(true, Ordering::Relaxed);
            if self.files.len() == 1 || !can_be_named {
                return Err(error.into());
            }
            // This file gets a program of its own, so that there is no doubt.
            self.process = None;
            return self.read(data);
        }
        if let Some((start, _)) = &self.failure {
            let good = start.saturating_sub(self.position);
            count = count.min(good.try_into().unwrap_or(usize::MAX));
            if count == 0 {
                self.check()?;
            }
        }
        self.position += count as u64;
        Ok(count)
    }
}

/// The output of a program that unpacks one file.
struct Alone {
    process: Process,
    kind: Kind,
}

impl Read for Alone {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let count = self.process.read(data)?;
        if count == 0 && !data.is_empty() {
            let lines = self.process.end();
            let mut reasons = lines.iter().filter_map(|line| complaint(self.kind, line));
            if let Some((_, reason)) = reasons.next() {
                return Err(failure(reason).into());
            }
        }
        Ok(count)
    }
}

struct Unpacked {
    source: Arc<Source>,
    solid: Arc<Solid>,
}

impl Unpacked {
    fn new(mut source: Source) -> Self {
        source.arrange();
        let source = Arc::new(source);
        let (begin, enter) = (source.clone(), source.clone());
        let begin = move |position| Ok(Box::new(Run::new(begin.clone(), position)) as Unpacker);
        Self {
            source,
            solid: Solid::with_entries(begin, move |position| enter.enter(position)),
        }
    }
}

impl Contents for Unpacked {
    fn open(&self, number: usize, offset: u64) -> Result<ReadStream> {
        let place = &self.source.places[number];
        if place.is_encrypted && self.source.password.is_none() {
            return Err(needs_password());
        }
        if !place.is_measured {
            let mut stream = self.source.alone(number)?;
            io::copy(&mut (&mut stream).take(offset), &mut io::sink())?;
            return Ok(Box::new(stream));
        }
        let start = place.start + offset;
        if start >= place.end {
            return Ok(Box::new(io::empty()));
        }
        if !place.can_be_named && !self.source.can_be_whole {
            return Err(unreachable_name());
        }
        let stream = self.solid.read(start, Some(place.end))?;
        Ok(match place.checksum.filter(|_| offset == 0) {
            None => stream,
            Some(checksum) => verified::stream(stream, place.end - start, checksum),
        })
    }
}

/// Whether the password fits the file that takes the least.
fn is_right(contents: &Unpacked) -> Result<bool> {
    let places = contents.source.places.iter().enumerate();
    let encrypted = places.filter(|(_, place)| place.is_encrypted && place.end > place.start);
    let Some((number, _)) = encrypted.min_by_key(|(_, place)| place.end - place.start) else {
        return Ok(true);
    };
    let mut data = contents.open(number, 0)?.take(TRIED);
    match io::copy(&mut data, &mut io::sink()).map_err(explain) {
        Err(error) if error.kind == ErrorKind::AuthFailed => Ok(false),
        // The password was good enough to find out that the file is damaged.
        Err(error) if error.kind == ErrorKind::Damaged => Ok(true),
        result => result.map(|_| true),
    }
}

/// How the program writes times.
struct Clock {
    is_local: bool,
    /// The difference to UTC that a program on Windows adds, which is that of today.
    offset: Offset,
}

impl Clock {
    fn new(kind: Kind, format: &str, start: &[u8]) -> Self {
        // Old formats have the time on the clock of whoever made the archive.
        let is_local = match (kind, format) {
            (Kind::Unrar, format) => !format.starts_with("RAR 5"),
            // Only the newer versions of this format have times that are right everywhere.
            (_, "Lzh") => start.get(20).is_none_or(|level| *level < 2),
            (_, format) => matches!(format, "Rar" | "Cab" | "Arj" | "FAT" | "zip"),
        };
        let now = jiff::Timestamp::now();
        let offset = match cfg!(windows) {
            true => TimeZone::system().to_offset(now),
            false => Offset::UTC,
        };
        Self { is_local, offset }
    }

    /// Milliseconds since the Unix epoch.
    fn read(&self, found: &Found, time: Option<DateTime>) -> Option<i64> {
        let time = time?;
        let time = if self.is_local && !found.is_utc {
            time.to_zoned(TimeZone::system()).ok()?.timestamp()
        } else {
            self.offset.to_timestamp(time).ok()?
        };
        Some(time.as_millisecond())
    }
}

/// The path in the tree.
fn path_of(name: &str) -> String {
    match cfg!(windows) {
        true => name.replace('\\', "/"),
        false => name.to_owned(),
    }
}

/// Old versions of 7-Zip take every byte of a name in such an archive for a letter.
fn repair(format: &str, name: String) -> String {
    if format != "Cpio" || name.is_ascii() {
        return name;
    }
    let bytes: Option<Vec<_>> = name.chars().map(|c| u8::try_from(c).ok()).collect();
    let repaired = bytes.and_then(|bytes| String::from_utf8(bytes).ok());
    repaired.unwrap_or(name)
}

/// The name of the only file in an archive that has no names.
fn only_name(request: &FileRequest) -> String {
    let name = request.path.name().unwrap_or_default();
    match name.rsplit_once('.') {
        Some((stem, "taz" | "TAZ")) => format!("{stem}.tar"),
        Some((stem, _)) if !stem.is_empty() => stem.to_owned(),
        _ => format!("{name}~"),
    }
}

pub fn open(
    file: &File,
    start: &[u8],
    is_rar: bool,
    around: &dyn Vfs,
    request: &FileRequest,
    user: &dyn User,
) -> Result<Listing> {
    let program = find::find(is_rar, user)?;
    let local = Local::new(file, around, &request.path, &program, user)?;
    let mut source = Source {
        // It would show what is in the larger of the two archives in the package.
        format: start.starts_with(DEBIAN).then_some("-tar"),
        program,
        local: Arc::new(local),
        password: None,
        places: Vec::new(),
        is_solid: false,
        is_exact: false,
        can_be_whole: false,
        has_errors: AtomicBool::new(false),
        is_unsure: AtomicBool::new(false),
        is_proven: AtomicBool::new(false),
    };
    let listed = match source.list() {
        // The names are encrypted as well.
        Err(error) if error.kind == ErrorKind::AuthFailed => {
            let mut found = None;
            password::find(request, user, true, |password| {
                source = source.with_password(password);
                match source.list() {
                    Ok(listed) => found = Some(listed),
                    Err(error) if error.kind == ErrorKind::AuthFailed => {}
                    Err(error) => return Err(error),
                }
                Ok(found.is_some())
            })?;
            found.ok_or_else(needs_password)?
        }
        result => result?,
    };
    if listed.items.is_empty() && !listed.problems.is_empty() {
        return Err(failure(&listed.problems.join("\n")));
    }

    let mut position = 0;
    // The number of an item among those that can be unpacked.
    let mut numbers = Vec::with_capacity(listed.items.len());
    for found in &listed.items {
        let is_stored = match &found.what {
            What::File => true,
            // In some formats, such a file contains the path that it leads to.
            What::Link(_) => {
                let has_contents = found.size.is_some_and(|size| size > 0);
                has_contents && !found.is_odd && source.program.kind == Kind::SevenZip
            }
            _ => false,
        };
        numbers.push(is_stored.then_some(source.places.len()));
        if is_stored {
            let start = position;
            position += found.size.unwrap_or_default();
            source.places.push(Place {
                name: found.name.clone().unwrap_or_default(),
                start,
                end: position,
                is_measured: found.size.is_some(),
                // The program knows more about these.
                checksum: found.checksum.filter(|_| !found.is_encrypted),
                is_encrypted: found.is_encrypted,
                ..Place::default()
            });
        }
    }
    source.is_solid = listed.is_solid;
    source.is_exact = !listed.items.iter().any(|found| found.is_odd);
    let is_locked = source.password.is_none() && source.places.iter().any(|it| it.is_encrypted);
    let mut contents = Unpacked::new(source);
    if is_locked {
        let locked = contents.source.clone();
        let password = password::find(request, user, false, |password| {
            contents = Unpacked::new(locked.with_password(password));
            is_right(&contents)
        })?;
        if password.is_none() {
            contents = Unpacked::new(locked.with_password(""));
        }
    }
    contents.source.is_proven.store(true, Ordering::Relaxed);

    let source = &contents.source;
    let clock = Clock::new(source.program.kind, &listed.format, start);
    let mut tree = Tree::new();
    let (mut links, mut measured) = (0, 0);
    for (found, number) in listed.items.iter().zip(numbers) {
        let content = match (&found.what, number) {
            (What::File, Some(number)) => Content::File(number),
            (What::Folder, _) => Content::Folder,
            (What::Link(Some(target)), _) => Content::Link(path_of(target)),
            (What::Link(None), Some(number)) if links < LINKS => {
                links += 1;
                target(&contents, number)
            }
            (What::Same(name), _) => Content::Same(path_of(name)),
            _ => Content::Other,
        };
        let mut size = found.size.unwrap_or_default();
        if let (Content::File(number), None) = (&content, found.size)
            && measured < MEASURED
        {
            measured += 1;
            size = measure(&contents, *number)?;
        }
        let item = Item {
            size: if matches!(content, Content::File(_)) {
                size
            } else {
                0
            },
            content,
            modified: clock.read(found, found.modified),
            mode: found.mode,
            is_hidden: found.attributes.is_some_and(|all| all & 2 != 0),
            is_readonly: found.attributes.is_some_and(|all| all & 1 != 0),
            created: clock.read(found, found.created),
            accessed: clock.read(found, found.accessed),
            owner: found.owner.clone(),
            group: found.group.clone(),
            attributes: found.attributes.filter(|all| *all != 0),
            is_stored: false,
        };
        let name = found.name.as_deref().map(path_of);
        let name = name.map(|name| repair(&listed.format, name));
        tree.add(&name.unwrap_or_else(|| only_name(request)), item)?;
    }
    tree.connect();
    let problems = listed.problems.join("\n");
    Ok(Listing {
        tree,
        contents: Arc::new(contents),
        damage: (!problems.is_empty()).then(|| VfsError::new(ErrorKind::Damaged, problems)),
    })
}

/// Where a link leads whose target is stored like the contents of a file.
fn target(contents: &Unpacked, number: usize) -> Content {
    let mut target = String::new();
    let stream = contents.open(number, 0);
    let result = stream.map(|stream| stream.take(LINK).read_to_string(&mut target));
    match result {
        Ok(Ok(_)) => Content::Link(target),
        Ok(Err(error)) => {
            log::info!("a link cannot be read: {error}");
            Content::Other
        }
        Err(error) => {
            log::info!("a link cannot be read: {error}");
            Content::Other
        }
    }
}

/// Finds out the size of a file.
fn measure(contents: &Unpacked, number: usize) -> Result<u64> {
    let result = contents
        .open(number, 0)
        .and_then(|mut stream| io::copy(&mut stream, &mut io::sink()).map_err(explain));
    match result {
        // Somebody may want to know the others.
        Err(error) if contents.source.places.len() > 1 => {
            log::info!("a file cannot be unpacked: {error}");
            Ok(0)
        }
        result => result,
    }
}
