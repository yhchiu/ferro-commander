//! Helpers for the tests of this crate.
#![allow(dead_code, reason = "not every test uses everything")]

use ferro_core::{Location, jobs::*};
use ferro_vfs::*;
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tempfile::TempDir;

/// The local file system in the role of a server: slower paths have to be used,
/// and operations can be made to fail.
#[derive(Clone)]
pub struct Remote {
    pub refuse: fn(&str, &VPath) -> Option<ErrorKind>,
    pub disk: Option<Arc<Disk>>,
    pub line: Option<Arc<Line>>,
    /// Changes the byte at this position of the next file that is long enough.
    pub damage: Option<Arc<AtomicU64>>,
    /// Refuses to append, like WebDAV.
    pub needs_whole_files: bool,
    pub lists_modes: bool,
    /// Wants to know the time of a file beforehand, and cannot change it later.
    pub keeps_times: bool,
    /// Does not know how much there is in a file, like the documents of Google.
    pub hides_sizes: bool,
    /// The names of files that are only online. Reading one fetches it.
    pub online: Option<Arc<Mutex<BTreeSet<String>>>>,
}

impl Remote {
    fn mark(&self, entry: Entry) -> Entry {
        let online = self.online.as_ref();
        Entry {
            online_only: online.is_some_and(|names| names.lock().unwrap().contains(&entry.name)),
            ..entry
        }
    }
}

impl Default for Remote {
    fn default() -> Self {
        Self {
            refuse: |_, _| None,
            disk: None,
            line: None,
            damage: None,
            needs_whole_files: false,
            lists_modes: false,
            keeps_times: false,
            hides_sizes: false,
            online: None,
        }
    }
}

/// The local file system in the role of an archive, which is a file somewhere else.
pub struct Packed {
    pub file: Location,
    /// Names in the order that they are stored in.
    pub order: &'static [&'static str],
    /// What was read.
    pub read: Mutex<Vec<String>>,
    /// Never gets ready.
    pub is_slow: bool,
    /// Why it cannot be opened.
    pub refusal: Option<VfsError>,
    /// How reading files with these names ends.
    pub failures: Vec<(&'static str, ErrorKind)>,
}

/// Fails after some data.
struct Failing(ReadStream, ErrorKind);

impl Read for Failing {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        match self.0.read(data)? {
            0 => Err(VfsError::from(self.1).into()),
            count => Ok(count),
        }
    }
}

impl Vfs for Packed {
    fn label(&self) -> String {
        "packed".into()
    }
    fn caps(&self) -> Caps {
        Caps::SYMLINK
    }
    fn origin(&self) -> Option<(Arc<dyn Vfs>, VPath)> {
        Some((self.file.fs.clone(), self.file.path.clone()))
    }
    fn prepare(&self, _: Need, stop: &Arc<AtomicBool>) -> Result<()> {
        if let Some(refusal) = &self.refusal {
            return Err(refusal.clone());
        }
        if !self.is_slow {
            return Ok(());
        }
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        Err(ErrorKind::Cancelled.into())
    }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        let mut entries = LocalFs.list(dir)?;
        entries.sort_by_key(|entry| self.order.iter().position(|name| *name == entry.name));
        Ok(entries)
    }
    fn stat(&self, path: &VPath) -> Result<Entry> {
        LocalFs.stat(path)
    }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let name = path.name().unwrap_or_default().to_owned();
        let failure = self.failures.iter().find(|(failing, _)| *failing == name);
        let stream = LocalFs.open_read(path, offset)?;
        self.read.lock().unwrap().push(name);
        Ok(match failure {
            Some((_, kind)) => Box::new(Failing(stream, *kind)),
            None => stream,
        })
    }
    fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        Err(ErrorKind::Unsupported.into())
    }
    fn create_dir(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
    fn remove_file(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
    fn remove_dir(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
    fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
}

/// An archive that can be changed: a file somewhere, whose contents are in a folder that
/// nobody else knows. Changes are made in a copy of that.
#[derive(Clone)]
pub struct Archive {
    /// Everything is a temporary file first.
    pub drafts: bool,
    pub file: Location,
    pub content: Arc<Tree>,
    /// A new archive can only get longer.
    pub is_new: bool,
    /// What the next attempts to make changes take effect lead to.
    pub failures: Arc<Mutex<Vec<ErrorKind>>>,
    /// How often changes took effect.
    pub syncs: Arc<AtomicU64>,
    /// Changes the first byte of all files that are written.
    pub is_damaging: bool,
    /// The user does not want to change it.
    pub is_refused: bool,
    /// How often somebody asked whether it may be changed.
    pub asked: Arc<AtomicU64>,
    /// Where the changes of this view go.
    target: Option<Arc<Tree>>,
}

impl Archive {
    /// `file` is where the archive seems to be.
    pub fn new(content: &str, file: Location) -> Self {
        Self {
            drafts: false,
            file,
            content: Arc::new(Tree::new(content)),
            is_new: false,
            failures: Arc::default(),
            syncs: Arc::default(),
            is_damaging: false,
            is_refused: false,
            asked: Arc::default(),
            target: None,
        }
    }

    pub fn at(&self, path: &str) -> Location {
        Location::new(Arc::new(self.clone()), VPath::new(path))
    }

    fn inside(&self, path: &VPath) -> VPath {
        self.content.path(path.as_str().trim_start_matches('/'))
    }

    /// Where a change is made.
    fn change(&self, path: &VPath) -> Result<VPath> {
        match self.target {
            Some(_) => Ok(self.inside(path)),
            None => Err(VfsError::new(ErrorKind::Other, "a single change")),
        }
    }
}

impl Vfs for Archive {
    fn label(&self) -> String {
        "archive".into()
    }
    fn caps(&self) -> Caps {
        let mut caps = Caps::WRITE | Caps::SET_MODIFIED | Caps::SYMLINK | Caps::APPEARS_COMPLETE;
        if !self.is_new {
            caps |= Caps::RENAME;
        }
        if self.drafts {
            caps |= Caps::DRAFTS;
        }
        caps
    }
    fn origin(&self) -> Option<(Arc<dyn Vfs>, VPath)> {
        Some((self.file.fs.clone(), self.file.path.clone()))
    }
    fn prepare(&self, need: Need, _: &Arc<AtomicBool>) -> Result<()> {
        if need == Need::Changes {
            self.asked.fetch_add(1, Ordering::Relaxed);
            if self.is_refused {
                return Err(ErrorKind::Cancelled.into());
            }
        }
        Ok(())
    }
    fn begin(&self, _: &Arc<AtomicBool>) -> Result<Option<Arc<dyn Vfs>>> {
        assert!(self.target.is_none(), "a view of a view");
        assert_ne!(self.asked.load(Ordering::Relaxed), 0, "nobody asked");
        let copy = Tree::new("");
        copy_folder(self.content.0.path(), copy.0.path());
        Ok(Some(Arc::new(Self {
            content: Arc::new(copy),
            target: Some(self.content.clone()),
            ..self.clone()
        })))
    }
    fn sync(&self, _: &VPath) -> Result<()> {
        let target = self.target.as_ref().expect("nothing was begun");
        if let Some(kind) = self.failures.lock().unwrap().pop() {
            return Err(kind.into());
        }
        for item in fs::read_dir(target.0.path()).unwrap() {
            let path = item.unwrap().path();
            if path.symlink_metadata().unwrap().is_dir() {
                fs::remove_dir_all(path).unwrap();
            } else {
                fs::remove_file(path).unwrap();
            }
        }
        copy_folder(self.content.0.path(), target.0.path());
        self.syncs.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        LocalFs.list(&self.inside(dir))
    }
    fn stat(&self, path: &VPath) -> Result<Entry> {
        LocalFs.stat(&self.inside(path))
    }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        LocalFs.open_read(&self.inside(path), offset)
    }
    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        assert!(!path.name().unwrap().contains("ferro"), "{path}");
        let is_part = |name: &str| ferro_core::parts::whole_name(name).is_some();
        let is_made = |name: &str| name.ends_with(".sfv") || name == "names.txt" || is_part(name);
        let is_copy = path.name().is_some_and(|name| !is_made(name));
        assert!(!is_copy || options.meta.modified.is_some(), "{path}");
        let damage = if self.is_damaging { 0 } else { u64::MAX };
        let remote = Remote {
            damage: Some(Arc::new(damage.into())),
            ..Remote::default()
        };
        remote.open_write(&self.change(path)?, options)
    }
    fn create_dir(&self, path: &VPath) -> Result<()> {
        LocalFs.create_dir(&self.change(path)?)
    }
    fn remove_file(&self, path: &VPath) -> Result<()> {
        LocalFs.remove_file(&self.change(path)?)
    }
    fn remove_dir(&self, path: &VPath) -> Result<()> {
        LocalFs.remove_dir(&self.change(path)?)
    }
    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        LocalFs.rename(&self.change(from)?, &self.change(to)?, overwrite)
    }
    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        LocalFs.set_meta(&self.change(path)?, change)
    }
    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        LocalFs.create_symlink(&self.change(path)?, target)
    }
}

fn copy_folder(from: &Path, to: &Path) {
    for item in fs::read_dir(from).unwrap() {
        let item = item.unwrap();
        let (kind, target) = (item.file_type().unwrap(), to.join(item.file_name()));
        if kind.is_dir() {
            fs::create_dir(&target).unwrap();
            copy_folder(&item.path(), &target);
        } else if kind.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(fs::read_link(item.path()).unwrap(), target).unwrap();
        } else {
            fs::copy(item.path(), &target).unwrap();
            let time = item.metadata().unwrap().modified().unwrap();
            let copy = fs::File::options().write(true).open(target).unwrap();
            copy.set_modified(time).unwrap();
        }
    }
}

/// A connection that breaks.
pub struct Line {
    /// Bytes until then, in both directions together.
    pub left: AtomicU64,
    /// Bytes that were read and written.
    pub read: AtomicU64,
    pub written: AtomicU64,
}

impl Line {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            left: AtomicU64::new(u64::MAX),
            read: AtomicU64::new(0),
            written: AtomicU64::new(0),
        })
    }

    /// How many of `wanted` bytes still go through.
    fn take(&self, wanted: usize, count: &AtomicU64) -> io::Result<usize> {
        let left = self.left.load(Ordering::Relaxed);
        if left == 0 {
            // The next connection holds.
            self.left.store(u64::MAX, Ordering::Relaxed);
            return Err(io::ErrorKind::ConnectionReset.into());
        }
        let taken = left.min(wanted as u64);
        if left != u64::MAX {
            self.left.fetch_sub(taken, Ordering::Relaxed);
        }
        count.fetch_add(taken, Ordering::Relaxed);
        Ok(taken as usize)
    }
}

struct Reader(Arc<Line>, ReadStream);

impl Read for Reader {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let length = self.0.take(data.len(), &AtomicU64::new(0))?;
        let count = self.1.read(&mut data[..length])?;
        // Less than expected went over the line.
        if self.0.left.load(Ordering::Relaxed) != u64::MAX {
            let rest = (length - count) as u64;
            self.0.left.fetch_add(rest, Ordering::Relaxed);
        }
        self.0.read.fetch_add(count as u64, Ordering::Relaxed);
        Ok(count)
    }
}

/// A volume on which files take as many bytes as they are long.
pub struct Disk {
    folder: PathBuf,
    pub total: AtomicU64,
}

impl Disk {
    fn free(&self) -> u64 {
        let used: u64 = fs::read_dir(&self.folder)
            .unwrap()
            .map(|item| item.unwrap().metadata().unwrap().len())
            .sum();
        self.total.load(Ordering::Relaxed).saturating_sub(used)
    }
}

struct Writer {
    position: u64,
    path: VPath,
    remote: Remote,
    /// For the file, once it is there.
    meta: MetaChange,
    size: Option<u64>,
    stream: Box<dyn WriteStream>,
}

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if (self.remote.refuse)("data", &self.path).is_some() {
            return Err(io::ErrorKind::ConnectionReset.into());
        }
        let disk = self.remote.disk.as_ref();
        if disk.is_some_and(|disk| disk.free() < data.len() as u64) {
            return Err(io::ErrorKind::StorageFull.into());
        }
        let mut length = data.len();
        if let Some(line) = &self.remote.line {
            length = line.take(length, &line.written)?;
        }
        let start = self.position;
        self.position += length as u64;
        let damage = self.remote.damage.as_ref();
        if let Some(damage) = damage
            && let Some(index) = damage.load(Ordering::Relaxed).checked_sub(start)
            && index < length as u64
        {
            damage.store(u64::MAX, Ordering::Relaxed);
            let mut data = data[..length].to_vec();
            data[index as usize] ^= 1;
            self.stream.write_all(&data)?;
            return Ok(length);
        }
        self.stream.write_all(&data[..length])?;
        Ok(length)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

impl WriteStream for Writer {
    fn finish(self: Box<Self>) -> Result<()> {
        if self.size.is_some_and(|size| size != self.position) {
            return Err(VfsError::other("that is not the size that was promised"));
        }
        self.stream.finish()?;
        match self.remote.keeps_times {
            true => LocalFs.set_meta(&self.path, &self.meta),
            false => Ok(()),
        }
    }
}

impl Remote {
    pub fn working() -> Arc<dyn Vfs> {
        Arc::new(Self::default())
    }

    pub fn refusing(refuse: fn(&str, &VPath) -> Option<ErrorKind>) -> Arc<dyn Vfs> {
        Arc::new(Self {
            refuse,
            ..Self::default()
        })
    }

    /// Writes something else to one position of one file.
    pub fn with_damage(position: &Arc<AtomicU64>) -> Arc<dyn Vfs> {
        Arc::new(Self {
            damage: Some(position.clone()),
            ..Self::default()
        })
    }

    pub fn with_line(line: &Arc<Line>) -> Arc<dyn Vfs> {
        Arc::new(Self {
            line: Some(line.clone()),
            ..Self::default()
        })
    }

    /// Tells permissions only in listings, like some FTP servers.
    pub fn listing_modes() -> Arc<dyn Vfs> {
        Arc::new(Self {
            lists_modes: true,
            ..Self::default()
        })
    }

    /// A tree without folders on a volume of `total` bytes.
    pub fn with_disk(tree: &Tree, total: u64) -> (Location, Arc<Disk>) {
        let disk = Arc::new(Disk {
            folder: tree.native(""),
            total: total.into(),
        });
        let remote = Self {
            disk: Some(disk.clone()),
            ..Self::default()
        };
        (Location::new(Arc::new(remote), tree.path("")), disk)
    }

    fn check(&self, operation: &str, path: &VPath) -> Result<LocalFs> {
        match (self.refuse)(operation, path) {
            Some(kind) => Err(VfsError::new(kind, format!("no {operation} today"))),
            None => Ok(LocalFs),
        }
    }
}

impl Vfs for Remote {
    fn label(&self) -> String {
        "remote://server.example".into()
    }
    fn caps(&self) -> Caps {
        let mut caps = Caps::WRITE | Caps::RENAME | Caps::SYMLINK;
        caps |= match self.keeps_times {
            true => Caps::KEEPS_MODIFIED,
            false => Caps::SET_MODIFIED,
        };
        if self.disk.is_some() {
            caps |= Caps::SPACE;
        }
        if self.needs_whole_files {
            caps |= Caps::WHOLE_FILES;
        }
        if self.lists_modes {
            caps |= Caps::SET_MODE;
        }
        caps
    }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        let entries = self.check("list", dir)?.list(dir)?.into_iter();
        Ok(entries.map(|entry| self.mark(entry)).collect())
    }
    fn stat(&self, path: &VPath) -> Result<Entry> {
        let entry = self.mark(self.check("stat", path)?.stat(path)?);
        Ok(Entry {
            mode: entry.mode.filter(|_| !self.lists_modes),
            size: if self.hides_sizes { 0 } else { entry.size },
            ..entry
        })
    }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let stream = self.check("read", path)?.open_read(path, offset)?;
        if let (Some(online), Some(name)) = (&self.online, path.name()) {
            online.lock().unwrap().remove(name);
        }
        Ok(match &self.line {
            Some(line) => Box::new(Reader(line.clone(), stream)),
            None => stream,
        })
    }
    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        if self.needs_whole_files && options.mode == WriteMode::Append {
            return Err(ErrorKind::Unsupported.into());
        }
        let stream = self.check("write", path)?.open_write(path, options)?;
        let position = match options.mode {
            WriteMode::Append => LocalFs.stat(path)?.size,
            _ => 0,
        };
        Ok(Box::new(Writer {
            position,
            path: path.clone(),
            remote: self.clone(),
            meta: options.meta,
            size: options.size,
            stream,
        }))
    }
    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.check("create_dir", path)?.create_dir(path)
    }
    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.check("remove", path)?.remove_file(path)
    }
    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.check("remove", path)?.remove_dir(path)
    }
    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        self.check("rename", from)?.rename(from, to, overwrite)
    }
    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        let fs = self.check("set_meta", path)?;
        match self.keeps_times {
            true => Err(ErrorKind::Unsupported.into()),
            false => fs.set_meta(path, change),
        }
    }
    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        self.check("write", path)?.create_symlink(path, target)
    }
    fn space(&self, _: &VPath) -> Result<Space> {
        let disk = self.disk.as_ref().ok_or(ErrorKind::Unsupported)?;
        Ok(Space {
            total: disk.total.load(Ordering::Relaxed),
            free: disk.free(),
        })
    }
}

/// A temporary folder described and checked as text: one item per line, folders
/// end with a slash, contents of files follow `=`, targets of links `->`.
pub struct Tree(pub TempDir);

impl Tree {
    pub fn new(items: &str) -> Self {
        let tree = Self(tempfile::tempdir().unwrap());
        tree.add(items);
        tree
    }

    pub fn add(&self, items: &str) {
        for item in items.lines().map(str::trim).filter(|item| !item.is_empty()) {
            if let Some((name, data)) = item.split_once('=') {
                let path = self.0.path().join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, data).unwrap();
            } else if let Some((name, target)) = item.split_once("->") {
                let path = self.0.path().join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                #[cfg(unix)]
                std::os::unix::fs::symlink(target, path).unwrap();
                #[cfg(not(unix))]
                panic!("no links here: {path:?} to {target}");
            } else {
                fs::create_dir_all(self.0.path().join(item)).unwrap();
            }
        }
    }

    pub fn native(&self, name: &str) -> std::path::PathBuf {
        self.0.path().join(name)
    }

    pub fn path(&self, name: &str) -> VPath {
        LocalFs::from_native(self.0.path()).resolve(name)
    }

    pub fn local(&self) -> Location {
        Location::new(Arc::new(LocalFs), self.path(""))
    }

    pub fn read(&self, name: &str) -> String {
        fs::read_to_string(self.native(name)).unwrap()
    }

    pub fn text(&self) -> String {
        let mut lines = Vec::new();
        describe(self.0.path(), "", &mut lines);
        lines.sort();
        lines.join("\n")
    }

    /// Compares the contents with a description like the one for [`Tree::new`].
    #[track_caller]
    pub fn expect(&self, items: &str) {
        let mut lines: Vec<_> = items
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        lines.sort();
        assert_eq!(self.text(), lines.join("\n"));
    }

    pub fn set_time(&self, name: &str, seconds: i64) {
        let change = MetaChange {
            modified: Some(seconds * 1000),
            ..MetaChange::default()
        };
        LocalFs.set_meta(&self.path(name), &change).unwrap();
    }
}

fn describe(dir: &Path, prefix: &str, lines: &mut Vec<String>) {
    let mut empty = true;
    for item in fs::read_dir(dir).unwrap() {
        let item = item.unwrap();
        empty = false;
        let name = format!("{prefix}{}", item.file_name().to_str().unwrap());
        let kind = item.file_type().unwrap();
        if kind.is_symlink() {
            let target = fs::read_link(item.path()).unwrap();
            lines.push(format!("{name}->{}", target.display()));
        } else if kind.is_dir() {
            describe(&item.path(), &format!("{name}/"), lines);
        } else {
            lines.push(format!(
                "{name}={}",
                fs::read_to_string(item.path()).unwrap()
            ));
        }
    }
    if empty && !prefix.is_empty() {
        lines.push(prefix.to_owned());
    }
}

pub fn wait_until(job: &Job, condition: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let start = Instant::now();
    loop {
        let snapshot = job.snapshot();
        if condition(&snapshot) {
            return snapshot;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "stuck: {snapshot:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Runs an action, answering its questions, and returns the end and what was
/// asked.
pub fn run(action: Action, answers: &[Answer]) -> (Snapshot, Vec<Question>) {
    let (end, asked, _) = run_job(action, answers);
    (end, asked)
}

/// The same, and returns the job as well.
pub fn run_job(action: Action, answers: &[Answer]) -> (Snapshot, Vec<Question>, Job) {
    let job = Job::start(action, &Queue::new(1), || {});
    let mut asked = Vec::new();
    for answer in answers {
        let snapshot = wait_until(&job, |s| s.question.is_some() || s.state.is_over());
        asked.push(snapshot.question.expect("the job ended early"));
        job.answer(answer.clone());
    }
    let end = wait_until(&job, |s| s.question.is_some() || s.state.is_over());
    assert!(end.question.is_none(), "unexpected {:?}", end.question);
    assert_eq!(end.state, State::Finished);
    (end, asked, job)
}

/// How much is needed and how much is free, if that is what a question is about.
pub fn shortage(question: &Question) -> (u64, u64) {
    match question {
        Question::NoSpace(shortage) => (shortage.needed.unwrap(), shortage.free.unwrap()),
        other => panic!("{other:?}"),
    }
}
