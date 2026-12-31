//! Archives and other files that are used like folders.

use crate::{
    copying::{Agreement, Around, Gate, Rules},
    i18n::t,
    questions::{Asked, Asker},
    settings::Settings,
};
use egui::Context;
use ferro_core::{
    Location,
    search::{Found, OpenArchive},
};
use ferro_memory::{Doing, doing};
use ferro_plugin::{
    Answer, Field, FileMode, FileRequest, FileType, Nobody, Question, User,
    host::{LoadedPlugin, OpenedFile},
    keys,
};
use ferro_temporary::{Spare, Store};
use ferro_vfs::*;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, Sender, channel, sync_channel},
    },
    time::{Duration, Instant},
};

type Values = BTreeMap<String, String>;

/// How long an archive stays open after somebody needed it. Many go back at once.
const PATIENCE: Duration = Duration::from_secs(60);
/// How long to wait for more files that are to be added to an archive on a server.
const GATHERING: Duration = Duration::from_secs(3);
/// From this size on, that is shorter than what it saves.
const WORTH_WAITING: u64 = 16 << 20;

/// Everything that was opened in this program.
static ALL: Mutex<Vec<Weak<Archive>>> = Mutex::new(Vec::new());

/// Closes the archives in files that are about to be deleted, moved or renamed. Some systems do
/// not do that with files that are open, nor with the folders that they are in. An archive that
/// is still needed after that is opened again.
pub fn let_go(is_wanted: impl Fn(&Location) -> bool) {
    let all: Vec<_> = lock(&ALL).iter().filter_map(Weak::upgrade).collect();
    // Those in other archives may read from them.
    for archive in all.iter().rev().filter(|archive| archive.is_working()) {
        let files = std::iter::successors(Some(archive.file.clone()), Location::file);
        if files.into_iter().any(|file| is_wanted(&file)) {
            archive.let_go();
        }
    }
}

/// Everything that somebody went to, and the plugins that can open more.
pub struct Archives {
    maker: Maker,
    /// There is only one for each file, so that all tabs see the same file system. Whoever
    /// has been there may keep it, and it is only open while somebody needs it.
    open: Vec<Weak<Archive>>,
    /// See [`PATIENCE`].
    pub patience: Duration,
    /// See [`GATHERING`].
    pub gathering: Duration,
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
    copying: Arc<Rules>,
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
    pub fn new(context: &Context, temporary: Arc<Store>) -> Self {
        let (sender, questions) = channel();
        Self {
            maker: Maker {
                plugins: Vec::new(),
                known: Arc::default(),
                sender,
                context: context.clone(),
                manner: Manner::Ask,
                copying: Arc::new(Rules::new(temporary)),
            },
            open: Vec::new(),
            patience: PATIENCE,
            gathering: GATHERING,
            questions,
        }
    }

    /// Closes what nobody has needed for some time. `shown` are the places that somebody sees
    /// or goes to.
    pub fn close_unused<'a>(&self, shown: impl Iterator<Item = &'a Location>) {
        let open: Vec<_> = self.open.iter().filter_map(Weak::upgrade).collect();
        if !open.iter().any(|archive| archive.is_working()) {
            return;
        }
        let mut needed = HashSet::new();
        for place in shown {
            let mut place = Some(place.clone());
            while let Some(archive) = place.and_then(|place| self.find(&place.fs)) {
                needed.insert(Arc::as_ptr(&archive));
                place = Some(archive.file.clone());
            }
        }
        let mut unused = Vec::new();
        // Those in other archives may read from them.
        for archive in open.into_iter().rev() {
            let is_shown = needed.contains(&Arc::as_ptr(&archive));
            archive.is_shown.store(is_shown, Ordering::Relaxed);
            if is_shown {
                archive.gate.touch();
            } else if let Some(last_use) = archive.last_use() {
                match self.patience.checked_sub(last_use.elapsed()) {
                    Some(rest) if !rest.is_zero() => self.maker.context.request_repaint_after(rest),
                    _ => unused.push(archive),
                }
            }
        }
        if !unused.is_empty() {
            let context = self.maker.context.clone();
            // It may be on a server, or have large files.
            std::thread::spawn(move || {
                unused.iter().for_each(|archive| drop(archive.take()));
                // Then it is the turn of those that they are in.
                context.request_repaint();
            });
        }
    }

    /// Follows the settings about archives that have to be copied.
    pub fn choose(&self, settings: &Settings) {
        self.maker.copying.choose(settings);
        // There may be room now.
        for archive in self.open.iter().filter_map(Weak::upgrade) {
            archive.gate.forget_shortage();
        }
    }

    /// How long to wait for more files before one is added to the archive with this place.
    pub fn time_to_gather(&self, place: &Location) -> Duration {
        let outermost = place.outermost();
        if outermost.fs.native_path(&outermost.path).is_some() {
            return Duration::ZERO;
        }
        let mut place = Some(place.clone());
        while let Some(archive) = place.and_then(|place| self.find(&place.fs)) {
            if archive.size().is_some_and(|size| size >= WORTH_WAITING) {
                return self.gathering;
            }
            place = Some(archive.file.clone());
        }
        Duration::ZERO
    }

    /// Why it takes long to go back in the archive with this place, or in one around it.
    pub fn shortage(&self, place: &Location) -> Option<Shortage> {
        let mut place = Some(place.clone());
        while let Some(archive) = place.and_then(|place| self.find(&place.fs)) {
            if let Some(shortage) = archive.gate.shortage() {
                return Some(shortage);
            }
            place = Some(archive.file.clone());
        }
        None
    }

    /// How much has been copied, and how much there is, of an archive that somebody needs
    /// to get to this place. It can be in others, which come first.
    pub fn progress(&self, place: &Location) -> Option<(u64, u64)> {
        let mut progress = None;
        let mut place = Some(place.clone());
        while let Some(archive) = place.and_then(|place| self.find(&place.fs)) {
            progress = archive.gate.progress().or(progress);
            place = Some(archive.file.clone());
        }
        progress
    }

    pub fn set_plugins(&mut self, mut plugins: Vec<Arc<LoadedPlugin>>) {
        plugins.retain(|plugin| !plugin.manifest.files.is_empty());
        self.maker.copying.set_plugins(plugins.clone());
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
            let archive = self.maker.archive(file, Agreement::ToAsk);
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
            archive.gate.is_quiet.store(is_quiet, Ordering::Relaxed);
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
        Location::new(maker.archive(file, Agreement::ToAsk), VPath::root())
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
        let copied = Arc::<AtomicU64>::default();
        Box::new(move |file, may_copy| {
            let name = file.path.name()?;
            // The first part leads to everything.
            let is_wanted = maker.is_archive(name) && names::first_part(name).is_none();
            is_wanted.then(|| {
                let agreement = match may_copy {
                    true => Agreement::Given,
                    false => Agreement::Missing(copied.clone()),
                };
                let archive = maker.archive(file.clone(), agreement);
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

    fn archive(&self, file: Location, agreement: Agreement) -> Arc<Archive> {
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
        let label = match file.fs.native_path(&file.path) {
            Some(native) => native.display().to_string(),
            None => format!("{}{}", file.fs.label(), file.path),
        };
        let asker = Asker::new(self.sender.clone(), &self.context);
        let rules = self.copying.clone();
        let gate = Arc::new(Gate::new(&label, rules, asker, agreement, brake.clone()));
        let around = Arc::new(Around::new(file.clone(), gate.clone()));
        let archive = Arc::new(Archive {
            label,
            file_type: file_type.map(|(_, kind)| kind.clone()),
            openers: openers.collect(),
            around: Arc::new(Braked {
                fs: around.clone(),
                brake,
                before_replacing: None,
            }),
            file,
            language,
            known: self.known.clone(),
            copies: around,
            gate,
            manner: self.manner,
            has_answered: AtomicBool::default(),
            opened: Mutex::default(),
            opening: Mutex::default(),
            last_caps: Mutex::default(),
            is_shown: AtomicBool::default(),
        });
        ferro_temporary::offer(Arc::downgrade(&archive) as Weak<dyn Spare>);
        let mut all = lock(&ALL);
        all.retain(|archive| archive.strong_count() > 0);
        all.push(Arc::downgrade(&archive));
        archive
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
    /// The same without the brake.
    copies: Arc<Around>,
    gate: Arc<Gate>,
    manner: Manner,
    /// Whether a password was refused while the archive is being opened.
    has_answered: AtomicBool,
    /// Only locked for a moment, as the user interface asks for some of it.
    opened: Mutex<Option<Arc<OpenedFile>>>,
    /// Held while somebody opens it.
    opening: Mutex<()>,
    /// What could be done with it before it was closed.
    last_caps: Mutex<Option<Caps>>,
    /// Whether somebody sees it, or something in it.
    is_shown: AtomicBool,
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

    /// Whether it is known what can be done with it. It may be closed since then.
    pub fn is_known(&self) -> bool {
        self.is_working() || lock(&self.last_caps).is_some()
    }

    /// How many bytes the file has, if it is open.
    fn size(&self) -> Option<u64> {
        lock(&self.opened).clone()?.size()
    }

    /// Whether it is open.
    pub fn is_working(&self) -> bool {
        lock(&self.opened).is_some()
    }

    /// Closes it although somebody may need it. It is opened again after that.
    fn let_go(&self) {
        // Two of them could not take care of changes.
        let opened = lock(&self.opened).take_if(|opened| !opened.is_changing());
        if let Some(opened) = opened {
            *lock(&self.last_caps) = Some(opened.caps());
            drop(opened);
            self.copies.take_copies();
        }
    }

    /// Takes everything that is needed to use it. Nothing can be done with that anymore, and to
    /// drop it can take some time.
    fn take(&self) -> Option<Box<dyn Send>> {
        let mut opened = self.opened.try_lock().ok()?;
        self.last_use_of(opened.as_ref()?)?;
        let opened = opened.take()?;
        *lock(&self.last_caps) = Some(opened.caps());
        // In this order.
        Some(Box::new((opened, self.copies.take_copies())))
    }

    /// When somebody used it for the last time, unless somebody needs it right now.
    fn last_use_of(&self, opened: &Arc<OpenedFile>) -> Option<Instant> {
        let is_used = self.is_shown.load(Ordering::Relaxed)
            || Arc::strong_count(opened) > 1
            || opened.is_changing();
        self.gate.last_use().filter(|_| !is_used)
    }

    /// Opens it anew with other choices as soon as it is needed.
    pub fn choose(&self, values: Values) {
        let mut known = lock(&self.known);
        known.entry(self.label.clone()).or_default().extend(values);
        *lock(&self.last_caps) = None;
        *lock(&self.opened) = None;
    }

    fn opened(&self, need: Need, stop: Option<&Arc<AtomicBool>>) -> Result<Arc<OpenedFile>> {
        self.gate.touch();
        let known = || {
            // Somebody who only wanted to see the names may know the password after all.
            let has_all = need != Need::Contents || !self.is_without_password();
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
        self.gate.begin();
        let result = self.open(&values);
        self.gate.end();
        self.copies.tidy();
        // The reason for errors after that is that the user has left.
        let is_wanted = brake.check();
        // What is read later is for others as well.
        brake.release();
        is_wanted?;
        let opened = Arc::new(result?);
        let values = opened.values();
        lock(&self.known).insert(self.label.clone(), values);
        self.gate.touch();
        *lock(&self.opened) = Some(opened.clone());
        Ok(opened)
    }

    /// For a single change. Whoever makes more of them asks once, see [`Need::Changes`].
    fn to_change(&self) -> Result<Arc<OpenedFile>> {
        let opened = self.opened(Need::Changes, None)?;
        self.gate.may_change(&self.file)?;
        Ok(opened)
    }

    fn is_without_password(&self) -> bool {
        let values = self.values();
        values.get(keys::PASSWORD).is_some_and(String::is_empty)
    }

    fn open(&self, values: &Values) -> Result<OpenedFile> {
        let _busy = doing(Doing::Archives);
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
                // The plugin does not know why it could not read the file.
                Err(error) if self.gate.refusal().is_some() => {
                    return Err(self.gate.refusal().unwrap_or(error));
                }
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

impl Spare for Archive {
    fn last_use(&self) -> Option<Instant> {
        self.last_use_of(self.opened.try_lock().ok()?.as_ref()?)
    }

    fn give_up(&self) -> bool {
        let Some(unused) = self.take() else {
            return false;
        };
        // To close files on a server means to wait for it, and whoever needs the room may be
        // using that one.
        let (sender, done) = sync_channel::<()>(0);
        std::thread::spawn(move || {
            drop(unused);
            drop(sender);
        });
        let _ = done.recv_timeout(Duration::from_secs(1));
        true
    }
}

impl User for Archive {
    fn ask(&self, question: &Question) -> Result<Answer> {
        self.around.brake.check()?;
        let manner = match self.manner {
            Manner::Ask if self.gate.is_quiet.load(Ordering::Relaxed) => Manner::Silent,
            manner => manner,
        };
        match manner {
            // The error says what is wrong with the archive.
            Manner::Strict if question.is_risky => Err(ErrorKind::Cancelled.into()),
            Manner::Ask | Manner::Strict => self.gate.asker().ask(question),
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
    fn may_copy(&self, bytes: u64) -> Result<()> {
        self.gate.may_plugin_copy(bytes)
    }
}

impl Vfs for Archive {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn caps(&self) -> Caps {
        let opened = lock(&self.opened).clone();
        let caps = opened.map(|opened| opened.caps());
        caps.or(*lock(&self.last_caps)).unwrap_or_default()
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.opened(Need::Names, None)?.list(dir)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.opened(Need::Names, None)?.stat(path)
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let opened = self.opened(Need::Names, None)?;
        self.gate.open(|| opened.open_read(path, offset))
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        self.to_change()?.open_write(path, options)
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.to_change()?.create_dir(path)
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.to_change()?.remove_file(path)
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.to_change()?.remove_dir(path)
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        self.to_change()?.rename(from, to, overwrite)
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        self.to_change()?.set_meta(path, change)
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        self.to_change()?.create_symlink(path, target)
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
                prepare()?;
            }
            result => result?,
        }
        if need == Need::Changes {
            self.gate.may_change(&self.file)?;
            // The question can have been open for a long time.
            if stop.load(Ordering::Relaxed) {
                return Err(ErrorKind::Cancelled.into());
            }
        }
        Ok(())
    }

    fn begin(&self, stop: &Arc<AtomicBool>) -> Result<Option<Arc<dyn Vfs>>> {
        self.opened(Need::Names, Some(stop))?.begin(stop)
    }
}
