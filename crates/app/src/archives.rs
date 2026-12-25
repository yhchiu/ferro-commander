//! Archives and other files that are used like folders.

use crate::{
    i18n::t,
    questions::{Asked, Asker},
};
use egui::Context;
use ferro_core::{
    Location,
    search::{Found, OpenArchive},
};
use ferro_plugin::{
    Answer, Field, FileMode, FileRequest, FileType, Nobody, Question, User,
    host::{LoadedPlugin, OpenedFile},
    keys,
};
use ferro_vfs::*;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    io::{self, Read, Write},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
};

type Values = BTreeMap<String, String>;

/// Everything that is open, and the plugins that can open more.
pub struct Archives {
    maker: Maker,
    /// They close when nobody uses them anymore. There is only one for each file, so that
    /// all tabs see the same file system.
    open: Vec<Weak<Archive>>,
    questions: Receiver<Asked>,
}

/// Makes a file system of an archive.
#[derive(Clone)]
struct Maker {
    plugins: Vec<Arc<LoadedPlugin>>,
    /// What was chosen and answered for each archive, such as passwords. This is only kept
    /// in memory.
    known: Arc<Mutex<HashMap<String, Values>>>,
    sender: Sender<Asked>,
    context: Context,
    manner: Manner,
}

/// What happens to the questions of a plugin.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Manner {
    /// The user answers them.
    Ask,
    /// The user answers them, but nobody goes on if the archive is damaged.
    Strict,
    /// They remain unanswered. If there is a password, only the names are read.
    Silent,
}

/// A type of which there can be new archives.
#[derive(Clone)]
pub struct Creatable {
    plugin: Arc<LoadedPlugin>,
    pub file_type: FileType,
}

impl Creatable {
    /// What the names of new archives end with, without the dot.
    pub fn ending(&self) -> &str {
        self.file_type.endings.first().map_or("", String::as_str)
    }
}

impl Archives {
    pub fn new(context: &Context) -> Self {
        let (sender, questions) = channel();
        Self {
            maker: Maker {
                plugins: Vec::new(),
                known: Arc::default(),
                sender,
                context: context.clone(),
                manner: Manner::Ask,
            },
            open: Vec::new(),
            questions,
        }
    }

    pub fn set_plugins(&mut self, mut plugins: Vec<Arc<LoadedPlugin>>) {
        plugins.retain(|plugin| !plugin.manifest.files.is_empty());
        self.maker.plugins = plugins;
    }

    /// The next question of a plugin about an archive that is being opened.
    pub fn question(&self) -> Option<Asked> {
        self.questions.try_recv().ok()
    }

    /// Whether files with this name are used like folders.
    pub fn is_archive(&self, name: &str) -> bool {
        self.maker.is_archive(name)
    }

    /// The name of a file without the ending that makes it an archive.
    pub fn stem<'a>(&self, name: &'a str) -> &'a str {
        let types = self.maker.types();
        let length = types.filter_map(|kind| kind.ending_of(name)).max();
        // The dot goes away as well.
        length.map_or(name, |length| &name[..name.len() - length - 1])
    }

    /// The top folder in a file, whatever it is. The file is opened when somebody looks
    /// into the folder.
    pub fn contents(&mut self, file: Location) -> Location {
        self.open.retain(|archive| archive.strong_count() > 0);
        let mut open = self.open.iter().filter_map(Weak::upgrade);
        let archive = open.find(|archive| archive.file == file);
        let archive = archive.unwrap_or_else(|| {
            let archive = Arc::new(self.maker.archive(file));
            self.open.push(Arc::downgrade(&archive));
            archive
        });
        Location::new(archive, VPath::root())
    }

    /// Whether questions about archives remain unanswered, because the user did nothing that
    /// leads to them. If there is a password, only the names are read.
    pub fn be_quiet(&self, place: &Location, is_quiet: bool) {
        let mut place = Some(place.clone());
        while let Some(archive) = place.and_then(|place| self.find(&place.fs)) {
            archive.is_quiet.store(is_quiet, Ordering::Relaxed);
            place = Some(archive.file.clone());
        }
    }

    /// The place that a path leads to if a file on the way is used like a folder.
    pub fn enclosed(&mut self, place: &Location) -> Option<Location> {
        let mut path = VPath::root();
        for segment in place.path.segments() {
            path = path.child(segment);
            if self.is_archive(segment) {
                let rest = place.path.relative_to(&path).unwrap_or_default();
                let top = self.contents(Location::new(place.fs.clone(), path));
                return Some(Location::new(top.fs, VPath::new(rest)));
            }
        }
        None
    }

    /// The top folder in a file for somebody who wants to know whether it is intact.
    pub fn to_check(&self, file: Location) -> Location {
        let maker = self.maker.apart(Manner::Strict);
        Location::new(Arc::new(maker.archive(file)), VPath::root())
    }

    /// What a search needs to look into archives.
    pub fn searcher(&self) -> Searcher {
        Searcher(self.maker.clone())
    }

    /// Where items are that a search in `base` has found.
    pub fn places(&mut self, base: &Location, found: &[Found]) -> Vec<Location> {
        let mut places = Vec::new();
        // Most items are in the same archive as the one before.
        for same in found.chunk_by(|a, b| a.archives == b.archives) {
            let files = same[0].archives.iter();
            let fs = files.fold(base.fs.clone(), |fs, file| {
                self.contents(Location::new(fs, file.clone())).fs
            });
            let paths = same.iter().map(|it| it.dir.child(&it.entry.name));
            places.extend(paths.map(|path| Location::new(fs.clone(), path)));
        }
        places
    }
}

/// Opens archives for searches, without any questions.
pub struct Searcher(Maker);

impl Searcher {
    pub fn opener(&self) -> OpenArchive {
        let maker = self.0.apart(Manner::Silent);
        Box::new(move |file| {
            let name = file.path.name()?;
            // The first part leads to everything.
            let is_wanted = maker.is_archive(name) && names::first_part(name).is_none();
            is_wanted.then(|| {
                let archive = Arc::new(maker.archive(file.clone()));
                Location::new(archive, VPath::root())
            })
        })
    }
}

impl Maker {
    /// One whose archives keep what they learn to themselves.
    fn apart(&self, manner: Manner) -> Self {
        let mut known = lock(&self.known).clone();
        if manner == Manner::Strict {
            // Not that the user wanted to see what is left of a damaged archive.
            let fields = self.types().flat_map(|kind| &kind.fields);
            let mut fields: HashSet<_> = fields.map(|field| &*field.key).collect();
            fields.insert(keys::PASSWORD);
            for values in known.values_mut() {
                values.retain(|key, _| fields.contains(&**key));
            }
        }
        Self {
            known: Arc::new(Mutex::new(known)),
            manner,
            ..self.clone()
        }
    }

    fn types(&self) -> impl Iterator<Item = &FileType> {
        self.plugins.iter().flat_map(|p| &p.manifest.files)
    }

    fn is_archive(&self, name: &str) -> bool {
        self.types().any(|kind| kind.ending_of(name).is_some())
    }

    fn archive(&self, file: Location) -> Archive {
        let name = file.path.name().unwrap_or_default();
        let mut openers: Vec<_> = self
            .plugins
            .iter()
            .map(|plugin| {
                let types = plugin.manifest.files.iter();
                let fitting = types.filter_map(|kind| Some((kind.ending_of(name)?, kind)));
                // `tar.gz` says more than `gz`.
                (fitting.max_by_key(|(length, _)| *length), plugin)
            })
            .collect();
        // The name may be wrong, so the others get their chance as well.
        openers.sort_by_key(|(kind, _)| std::cmp::Reverse(kind.map(|(length, _)| length)));
        let file_type = openers.first().and_then(|(kind, _)| *kind);
        let openers = openers.iter().map(|(kind, plugin)| Opener {
            plugin: (*plugin).clone(),
            file_type: kind.map_or_else(String::new, |(_, kind)| kind.id.clone()),
        });
        // Whoever reads the program in English may still have files from elsewhere.
        let language = match t().code {
            "en" => sys_locale::get_locale().unwrap_or_default(),
            code => code.to_owned(),
        };
        let brake = Brake::default();
        Archive {
            label: match file.fs.native_path(&file.path) {
                Some(native) => native.display().to_string(),
                None => format!("{}{}", file.fs.label(), file.path),
            },
            file_type: file_type.map(|(_, kind)| kind.clone()),
            openers: openers.collect(),
            around: Arc::new(Braked {
                fs: Arc::new(Around {
                    // Reading from the middle of a compressed file means to unpack
                    // everything before.
                    copy: file.fs.origin().map(|_| Mutex::default()),
                    file: file.clone(),
                    brake: brake.clone(),
                }),
                brake,
                before_replacing: None,
            }),
            file,
            language,
            known: self.known.clone(),
            asker: Asker::new(self.sender.clone(), &self.context),
            manner: self.manner,
            is_quiet: AtomicBool::default(),
            has_answered: AtomicBool::default(),
            opened: Mutex::default(),
            opening: Mutex::default(),
        }
    }
}

impl Archives {
    /// The types of which there can be new archives.
    pub fn creatable(&self) -> Vec<Creatable> {
        let types = self.maker.plugins.iter().flat_map(|plugin| {
            let types = plugin.manifest.files.iter();
            types.map(move |file_type| Creatable {
                plugin: plugin.clone(),
                file_type: file_type.clone(),
            })
        });
        types.filter(|kind| kind.file_type.can_create).collect()
    }

    /// The top folder of a new archive. The file is only there when a job has put
    /// everything into it.
    pub fn create(
        file: &Location,
        creatable: &Creatable,
        values: Values,
        mode: FileMode,
    ) -> Result<Location> {
        let request = FileRequest {
            file_type: creatable.file_type.id.clone(),
            values,
            mode,
            language: t().code.to_owned(),
            ..FileRequest::new(file.path.clone())
        };
        let plugin = creatable.plugin.clone();
        let opened = OpenedFile::open(plugin, request, file.fs.clone(), &Nobody)?;
        Ok(Location::new(Arc::new(opened), VPath::root()))
    }

    /// The top folder of an archive that gets more files, for which these values were
    /// chosen.
    pub fn add(&mut self, file: Location, mut values: Values) -> Location {
        // The password may be known already.
        values.retain(|_, value| !value.is_empty());
        let contents = self.contents(file);
        if let Some(archive) = self.find(&contents.fs) {
            archive.choose(values);
        }
        contents
    }

    /// There is a new archive in this file, and these are its values.
    pub fn created(&mut self, file: Location, values: Values) -> Arc<dyn Vfs> {
        let contents = self.contents(file);
        if let Some(archive) = self.find(&contents.fs) {
            *lock(&self.maker.known)
                .entry(archive.label.clone())
                .or_default() = Values::new();
            archive.choose(values);
        }
        contents.fs
    }

    /// The archive with this file system.
    pub fn find(&self, fs: &Arc<dyn Vfs>) -> Option<Arc<Archive>> {
        let mut open = self.open.iter().filter_map(Weak::upgrade);
        open.find(|archive| std::ptr::addr_eq(Arc::as_ptr(archive), Arc::as_ptr(fs)))
    }

    /// The archive with this file system, if there is something to choose for it.
    pub fn with_options(&self, fs: &Arc<dyn Vfs>) -> Option<Arc<Archive>> {
        let has_options = |kind: &FileType| !kind.fields.is_empty();
        self.find(fs)
            .filter(|archive| archive.file_type.as_ref().is_some_and(has_options))
    }

    /// The archives that are in such a place, or in another archive there.
    pub fn below(&self, is_there: impl Fn(&Location) -> bool) -> Vec<Arc<dyn Vfs>> {
        let open = self.open.iter().filter_map(Weak::upgrade);
        let is_below = |archive: &Arc<Archive>| {
            let mut file = Some(archive.file.clone());
            while let Some(place) = file {
                if is_there(&place) {
                    return true;
                }
                file = place.file();
            }
            false
        };
        open.filter(is_below)
            .map(|archive| archive as Arc<dyn Vfs>)
            .collect()
    }
}

struct Opener {
    plugin: Arc<LoadedPlugin>,
    /// Empty if the name says something else.
    file_type: String,
}

/// An archive as a file system. It is opened when it is used for the first time.
pub struct Archive {
    file: Location,
    label: String,
    /// What it should be according to its name.
    pub file_type: Option<FileType>,
    /// The one that is most likely right comes first.
    openers: Vec<Opener>,
    language: String,
    /// The file system with the archive. The brake only works while it is being opened.
    around: Arc<Braked>,
    known: Arc<Mutex<HashMap<String, Values>>>,
    asker: Asker,
    manner: Manner,
    /// Whether the user does not know that it is being opened, so that nobody may ask.
    is_quiet: AtomicBool,
    /// Whether a password was refused while the archive is being opened.
    has_answered: AtomicBool,
    /// Only locked for a moment, as the user interface asks for some of it.
    opened: Mutex<Option<Arc<OpenedFile>>>,
    /// Held while somebody opens it.
    opening: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Archive {
    /// What was chosen and answered so far.
    pub fn values(&self) -> Values {
        lock(&self.known)
            .get(&self.label)
            .cloned()
            .unwrap_or_default()
    }

    /// Whether it is known what can be done with it.
    pub fn is_open(&self) -> bool {
        lock(&self.opened).is_some()
    }

    /// Opens it anew with other choices as soon as it is needed.
    pub fn choose(&self, values: Values) {
        let mut known = lock(&self.known);
        known.entry(self.label.clone()).or_default().extend(values);
        *lock(&self.opened) = None;
    }

    fn opened(&self, need: Need, stop: Option<&Arc<AtomicBool>>) -> Result<Arc<OpenedFile>> {
        let known = || {
            // Somebody who only wanted to see the names may know the password after all.
            let has_all = need == Need::Names || !self.is_without_password();
            lock(&self.opened).clone().filter(|_| has_all)
        };
        if let Some(opened) = known() {
            return Ok(opened);
        }
        let _opening = lock(&self.opening);
        if let Some(opened) = known() {
            return Ok(opened);
        }
        let mut values = self.values();
        if need == Need::Contents && self.is_without_password() {
            values.remove(keys::PASSWORD);
        }
        let brake = &self.around.brake;
        if let Some(stop) = stop {
            brake.set(stop.clone());
        }
        let result = self.open(&values);
        // The reason for errors after that is that the user has left.
        let is_wanted = brake.check();
        // What is read later is for others as well.
        brake.release();
        is_wanted?;
        let opened = Arc::new(result?);
        let values = opened.values();
        lock(&self.known).insert(self.label.clone(), values);
        *lock(&self.opened) = Some(opened.clone());
        Ok(opened)
    }

    fn is_without_password(&self) -> bool {
        let values = self.values();
        values.get(keys::PASSWORD).is_some_and(String::is_empty)
    }

    fn open(&self, values: &Values) -> Result<OpenedFile> {
        self.has_answered.store(false, Ordering::Relaxed);
        let around = &self.file.fs;
        around.prepare(
            Need::Contents,
            &self.around.brake.stop().unwrap_or_default(),
        )?;
        let mut refusal = VfsError::from(ErrorKind::Unsupported);
        for opener in &self.openers {
            let request = FileRequest {
                file_type: opener.file_type.clone(),
                values: values.clone(),
                language: self.language.clone(),
                ..FileRequest::new(self.file.path.clone())
            };
            match OpenedFile::open(opener.plugin.clone(), request, self.around.clone(), self) {
                Err(error) if error.kind == ErrorKind::Unsupported => {
                    if refusal.message.is_empty() {
                        refusal = error;
                    }
                }
                result => return result,
            }
        }
        Err(refusal)
    }
}

impl User for Archive {
    fn ask(&self, question: &Question) -> Result<Answer> {
        self.around.brake.check()?;
        let manner = match self.manner {
            Manner::Ask if self.is_quiet.load(Ordering::Relaxed) => Manner::Silent,
            manner => manner,
        };
        match manner {
            // The error says what is wrong with the archive.
            Manner::Strict if question.is_risky => Err(ErrorKind::Cancelled.into()),
            Manner::Ask | Manner::Strict => self.asker.ask(question),
            Manner::Silent => {
                let is_password = |field: &Field| field.key == keys::PASSWORD;
                let is_first = !self.has_answered.swap(true, Ordering::Relaxed);
                if !(is_first && question.fields.iter().any(is_password)) {
                    return Err(ErrorKind::Cancelled.into());
                }
                let nothing = (keys::PASSWORD.to_owned(), String::new());
                Ok(Answer {
                    values: [nothing].into(),
                })
            }
        }
    }
}

impl Vfs for Archive {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn caps(&self) -> Caps {
        let opened = lock(&self.opened).clone();
        opened.map(|opened| opened.caps()).unwrap_or_default()
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.opened(Need::Names, None)?.list(dir)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.opened(Need::Names, None)?.stat(path)
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        self.opened(Need::Names, None)?.open_read(path, offset)
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        self.opened(Need::Names, None)?.open_write(path, options)
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.opened(Need::Names, None)?.create_dir(path)
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.opened(Need::Names, None)?.remove_file(path)
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.opened(Need::Names, None)?.remove_dir(path)
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        self.opened(Need::Names, None)?.rename(from, to, overwrite)
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        self.opened(Need::Names, None)?.set_meta(path, change)
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        self.opened(Need::Names, None)?.create_symlink(path, target)
    }

    fn space(&self, path: &VPath) -> Result<Space> {
        self.opened(Need::Names, None)?.space(path)
    }

    fn origin(&self) -> Option<(Arc<dyn Vfs>, VPath)> {
        Some((self.file.fs.clone(), self.file.path.clone()))
    }

    fn prepare(&self, need: Need, stop: &Arc<AtomicBool>) -> Result<()> {
        let prepare = || self.opened(need, Some(stop))?.prepare(need, stop);
        match prepare() {
            // There is another archive now, which has another password.
            Err(error) if error.kind == ErrorKind::AuthFailed => {
                if let Some(values) = lock(&self.known).get_mut(&self.label) {
                    values.remove(keys::PASSWORD);
                }
                *lock(&self.opened) = None;
                prepare()
            }
            result => result,
        }
    }

    fn begin(&self, stop: &Arc<AtomicBool>) -> Result<Option<Arc<dyn Vfs>>> {
        self.opened(Need::Names, Some(stop))?.begin(stop)
    }
}

/// A copy of an archive that is in another one, and the size and time of the original.
type Copied = (Arc<File>, (u64, Option<i64>));

/// The file system with the archive, as the plugin sees it.
struct Around {
    /// The archive.
    file: Location,
    brake: Brake,
    /// Whether the archive is copied to be read, and the copy as soon as there is one.
    copy: Option<Mutex<Option<Copied>>>,
}

impl Around {
    /// Copies the archive to a file that the system removes as soon as nobody has it open.
    fn copied(&self, copy: &Mutex<Option<Copied>>) -> Result<Arc<File>> {
        let fs = &self.file.fs;
        let entry = fs.stat(&self.file.path)?;
        let version = (entry.size, entry.modified);
        let mut copy = lock(copy);
        if let Some((file, known)) = &*copy
            && *known == version
        {
            return Ok(file.clone());
        }
        *copy = None;
        let mut file = tempfile::tempfile()?;
        let mut reader = fs.open_read(&self.file.path, 0)?;
        let mut buffer = vec![0; 256 << 10];
        loop {
            self.brake.check()?;
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => file.write_all(&buffer[..count])?,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }
        let file = Arc::new(file);
        *copy = Some((file.clone(), version));
        Ok(file)
    }
}

/// Reads a file that others read at the same time.
struct Shared {
    file: Arc<File>,
    position: u64,
}

impl Read for Shared {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        #[cfg(unix)]
        let count = std::os::unix::fs::FileExt::read_at(&*self.file, data, self.position)?;
        #[cfg(windows)]
        let count = std::os::windows::fs::FileExt::seek_read(&*self.file, data, self.position)?;
        self.position += count as u64;
        Ok(count)
    }
}

impl Vfs for Around {
    fn label(&self) -> String {
        self.file.fs.label()
    }

    fn home(&self) -> VPath {
        self.file.fs.home()
    }

    fn caps(&self) -> Caps {
        self.file.fs.caps()
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.file.fs.list(dir)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.file.fs.stat(path)
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        match &self.copy {
            Some(copy) if *path == self.file.path => Ok(Box::new(Shared {
                file: self.copied(copy)?,
                position: offset,
            })),
            _ => self.file.fs.open_read(path, offset),
        }
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        self.file.fs.open_write(path, options)
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.file.fs.create_dir(path)
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.file.fs.remove_file(path)
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.file.fs.remove_dir(path)
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        self.file.fs.rename(from, to, overwrite)
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        self.file.fs.set_meta(path, change)
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        self.file.fs.create_symlink(path, target)
    }

    fn space(&self, path: &VPath) -> Result<Space> {
        self.file.fs.space(path)
    }

    fn sync(&self, path: &VPath) -> Result<()> {
        self.file.fs.sync(path)
    }

    fn native_path(&self, path: &VPath) -> Option<PathBuf> {
        self.file.fs.native_path(path)
    }
}
