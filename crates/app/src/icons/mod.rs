//! Icons of the system for files. They are found in the background, only for files that
//! are visible. Lists show the icons of this program until then.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
pub(crate) mod windows;

use crate::{copying, toolbar::words};
use egui::{Color32, ColorImage, Context, Id, TextureHandle, TextureOptions};
use ferro_core::Location;
use ferro_vfs::{Caps, Entry, Kind};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    mem,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
};

/// For all icons that are not visible, in bytes.
const KEPT: usize = 32 << 20;
/// Types and files that are not visible, but whose icons are known.
const REMEMBERED: usize = 20_000;

/// What files that share an icon have in common.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    Folder,
    /// A program whose name does not say so, as is usual on Linux.
    Program,
    /// How the name ends, beginning with a dot. Names without one are here as a whole.
    Ending(String),
}

impl Type {
    pub fn of(entry: &Entry) -> Self {
        if entry.kind.is_dir_like() {
            return Self::Folder;
        }
        let name = entry.name.as_str();
        let (rest, extension) = entry.split_name();
        if extension.is_empty() {
            let is_program = entry.mode.is_some_and(|mode| mode & 0o111 != 0);
            return match is_program {
                true => Self::Program,
                false => Self::Ending(name.to_owned()),
            };
        }
        // What is compressed can be a type of its own, such as ".tar.gz".
        let is_compressed = ["gz", "bz2", "xz", "zst", "lz", "lzma", "Z"].contains(&extension);
        let dot = match rest.rfind('.') {
            Some(dot) if is_compressed && dot > 0 => dot,
            _ => rest.len(),
        };
        Self::Ending(name[dot..].to_owned())
    }
}

/// What is known about a type.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Look {
    /// The name that the provider has for the icon.
    pub icon: Option<String>,
    /// Whether files of this type have icons in them.
    pub has_own: bool,
}

/// How an icon has to look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Style {
    /// Of the longer side at most
    pub pixels: u32,
    /// The color of texts next to it, which parts of some icons have as well.
    pub text: Color32,
}

/// Where icons come from. Everything happens in a thread of its own, which may take as long
/// as it needs.
pub trait Provider {
    /// Does not open any file.
    fn of_type(&mut self, kind: &Type) -> Look;

    /// The name of the icon in a file. Files that would be slow to read have none.
    fn of_file(&mut self, file: &Path) -> Option<String>;

    /// The name of the icon of a program that a command line with these words starts.
    fn of_program(&mut self, words: &[String]) -> Option<String>;

    fn draw(&mut self, icon: &str, style: Style) -> Option<ColorImage>;

    /// What was found before can have changed.
    fn refresh(&mut self) {}
}

/// Makes the provider, in the thread that uses it.
pub type Start = Box<dyn FnOnce() -> Box<dyn Provider> + Send>;

/// `None` if the system has no icons for files.
pub fn of_the_system() -> Option<Start> {
    #[cfg(windows)]
    return Some(Box::new(|| Box::new(windows::Explorer::start())));
    #[cfg(target_os = "linux")]
    return Some(Box::new(|| Box::new(linux::Themes::start())));
    #[cfg(not(any(target_os = "linux", windows)))]
    None
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Question {
    Type(Type),
    /// One version of a file
    File(PathBuf, u64, Option<i64>),
    /// The command line of a program
    Program(String),
    Icon(String, Style),
}

impl Question {
    /// Lists should look complete soon. Files take longest.
    fn rank(&self) -> usize {
        match self {
            Self::Type(_) => 0,
            Self::Icon(..) => 1,
            Self::File(..) | Self::Program(_) => 2,
        }
    }
}

enum Answer {
    Look(Look),
    Icon(Option<ColorImage>),
}

struct Found {
    look: Look,
    /// The last frame that used it.
    used: u64,
    /// Whether it has to be asked again, although it is good enough until then.
    is_old: bool,
}

struct Drawn {
    style: Style,
    texture: Option<TextureHandle>,
    used: u64,
    is_old: bool,
}

impl Drawn {
    fn bytes(&self) -> usize {
        let size = |texture: &TextureHandle| texture.size()[0] * texture.size()[1] * 4;
        self.texture.as_ref().map_or(0, size)
    }
}

/// What lists can use while they are drawn.
#[derive(Default)]
struct State {
    found: HashMap<Question, Found>,
    /// Icons in all styles that were needed.
    drawn: HashMap<String, Vec<Drawn>>,
    /// What this frame needs and does not have, with the order.
    wanted: HashMap<Question, usize>,
    frame: u64,
    /// Whether the user wants them in lists. Programs have their icons anyway.
    is_in_lists: bool,
}

impl State {
    fn look(&mut self, question: Question) -> Option<Look> {
        let found = self.found.get_mut(&question);
        let look = found.map(|found| {
            found.used = self.frame;
            (found.look.clone(), found.is_old)
        });
        if look.as_ref().is_none_or(|(_, is_old)| *is_old) {
            let next = self.wanted.len();
            self.wanted.entry(question).or_insert(next);
        }
        look.map(|(look, _)| look)
    }

    /// The icon in this style, or in another one until that is there.
    fn draw(&mut self, icon: &str, style: Style) -> Option<TextureHandle> {
        let all = self.drawn.get_mut(icon);
        let all = all.map(Vec::as_mut_slice).unwrap_or_default();
        let exact = all.iter().position(|one| one.style == style);
        if exact.is_none_or(|index| all[index].is_old) {
            let next = self.wanted.len();
            let question = Question::Icon(icon.to_owned(), style);
            self.wanted.entry(question).or_insert(next);
        }
        let another = || all.iter().rposition(|one| one.texture.is_some());
        let one = &mut all[exact.or_else(another)?];
        one.used = self.frame;
        one.texture.clone()
    }

    fn get(
        &mut self,
        entry: &Entry,
        style: Style,
        place: impl FnOnce() -> Option<Location>,
    ) -> Option<TextureHandle> {
        // Such as devices, which no type is made for
        if entry.kind == Kind::Other {
            return None;
        }
        let look = self.look(Question::Type(Type::of(entry)))?;
        if look.has_own && !entry.online_only {
            let place = place().filter(|place| place.fs.caps().has(Caps::LOCAL));
            let file = place.and_then(|place| place.fs.native_path(&place.path));
            let question = |file| Question::File(file, entry.size, entry.modified);
            let own = file.and_then(|file| self.look(question(file)));
            let own = own.and_then(|own| self.draw(&own.icon?, style));
            if own.is_some() {
                return own;
            }
        }
        self.draw(&look.icon?, style)
    }

    fn get_program(&mut self, line: &str, style: Style) -> Option<TextureHandle> {
        let look = self.look(Question::Program(line.to_owned()))?;
        self.draw(&look.icon?, style)
    }

    /// Drops all icons in lists.
    fn forget_lists(&mut self) {
        let is_program = |question: &Question| matches!(question, Question::Program(_));
        self.found.retain(|question, _| is_program(question));
        let icons = self
            .found
            .values()
            .filter_map(|found| found.look.icon.as_deref());
        let icons: HashSet<&str> = icons.collect();
        self.drawn.retain(|icon, _| icons.contains(icon.as_str()));
        self.wanted.clear();
    }

    fn is_known(&self, question: &Question) -> bool {
        match question {
            Question::Icon(icon, style) => {
                let all = self.drawn.get(icon);
                all.is_some_and(|all| all.iter().any(|one| one.style == *style && !one.is_old))
            }
            _ => self.found.get(question).is_some_and(|found| !found.is_old),
        }
    }

    fn learn(&mut self, question: Question, answer: Answer, context: &Context) {
        let used = self.frame;
        match (question, answer) {
            (Question::Icon(icon, style), Answer::Icon(image)) => {
                let options = TextureOptions::LINEAR;
                let load = |image| context.load_texture("icon", image, options);
                let texture = image.map(load);
                let all = self.drawn.entry(icon).or_default();
                all.retain(|one| one.style != style);
                all.push(Drawn {
                    style,
                    texture,
                    used,
                    is_old: false,
                });
            }
            (question, Answer::Look(look)) => {
                let found = Found {
                    look,
                    used,
                    is_old: false,
                };
                self.found.insert(question, found);
            }
            (_, Answer::Icon(_)) => {}
        }
    }

    /// Drops what was not used for the longest time.
    fn forget_some(&mut self) {
        let frame = self.frame;
        if self.found.len() > REMEMBERED {
            let mut old: Vec<u64> = self.found.values().map(|found| found.used).collect();
            old.sort_unstable();
            // Some room, so that this does not happen in every frame.
            let first = old[old.len() - REMEMBERED / 4 * 3].min(frame);
            self.found.retain(|_, found| found.used >= first);
        }
        let all = self.drawn.values().flatten();
        let old = all.filter(|one| one.used < frame);
        let mut old: Vec<_> = old.map(|one| (one.used, one.bytes())).collect();
        let mut bytes: usize = old.iter().map(|(_, bytes)| bytes).sum();
        if bytes <= KEPT && old.len() <= REMEMBERED {
            return;
        }
        old.sort_unstable();
        let (mut count, mut last) = (old.len(), 0);
        for (used, size) in old {
            if bytes <= KEPT / 4 * 3 && count <= REMEMBERED / 4 * 3 {
                break;
            }
            bytes -= size;
            count -= 1;
            last = used;
        }
        self.drawn.retain(|_, all| {
            all.retain(|one| one.used > last);
            !all.is_empty()
        });
    }
}

#[derive(Default)]
struct Queue {
    questions: VecDeque<Question>,
    /// What is being answered.
    current: Option<Question>,
    answers: Vec<(Question, Answer)>,
    has_changes: bool,
    is_over: bool,
}

#[derive(Default)]
struct Work {
    queue: Mutex<Queue>,
    is_waiting: Condvar,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How all that shows icons finds them without getting them handed through everything.
#[derive(Clone)]
struct Shown(Arc<Mutex<State>>);

pub struct Icons {
    context: Context,
    state: Arc<Mutex<State>>,
    work: Arc<Work>,
    /// `None` as soon as the thread runs.
    start: Option<Start>,
    is_possible: bool,
    /// Whether the next frame can use something new.
    has_news: bool,
}

impl Icons {
    pub fn new(context: &Context, start: Option<Start>) -> Self {
        let state: Arc<Mutex<State>> = Arc::default();
        if start.is_some() {
            let shown = Shown(state.clone());
            context.data_mut(|data| data.insert_temp(Id::NULL, shown));
        }
        Self {
            context: context.clone(),
            state,
            work: Arc::default(),
            is_possible: start.is_some(),
            start,
            has_news: false,
        }
    }

    /// Whether the system has icons for files.
    pub fn is_possible(&self) -> bool {
        self.is_possible
    }

    /// Whether lists show the icons of the system, if there are any.
    pub fn show_in_lists(&mut self, is_shown: bool) {
        let mut state = lock(&self.state);
        if mem::replace(&mut state.is_in_lists, is_shown) && !is_shown {
            state.forget_lists();
        }
    }

    /// Ends a frame. Work goes on only for what this frame wanted.
    pub fn end_frame(&mut self) {
        let mut state = lock(&self.state);
        let answers = mem::take(&mut lock(&self.work.queue).answers);
        self.has_news = !answers.is_empty();
        if self.has_news {
            // Whoever wants it has asked too early.
            self.context.request_repaint();
        }
        for (question, answer) in answers {
            state.learn(question, answer, &self.context);
        }
        let mut wanted: Vec<_> = mem::take(&mut state.wanted).into_iter().collect();
        wanted.retain(|(question, _)| !state.is_known(question));
        // From top to bottom
        wanted.sort_by_key(|(question, order)| (question.rank(), *order));
        state.forget_some();
        state.frame += 1;
        drop(state);

        let mut queue = lock(&self.work.queue);
        let questions = wanted.into_iter().map(|(question, _)| question);
        let is_new = |question: &Question| {
            let is_answered = queue
                .answers
                .iter()
                .any(|(answered, _)| answered == question);
            queue.current.as_ref() != Some(question) && !is_answered
        };
        queue.questions = questions.filter(is_new).collect();
        if queue.questions.is_empty() {
            return;
        }
        drop(queue);
        self.work.is_waiting.notify_all();
        if let Some(start) = self.start.take() {
            let (work, context) = (self.work.clone(), self.context.clone());
            let run = move || {
                let _quiet = copying::quietly();
                run(start, &work, &context)
            };
            let thread = thread::Builder::new().name("icons".to_owned());
            if let Err(error) = thread.spawn(run) {
                log::error!("cannot start a thread: {error}");
            }
        }
    }

    /// Asks for everything again, and shows what there is until then.
    pub fn refresh(&mut self) {
        let mut state = lock(&self.state);
        for found in state.found.values_mut() {
            found.is_old = true;
        }
        for one in state.drawn.values_mut().flatten() {
            one.is_old = true;
        }
        lock(&self.work.queue).has_changes = true;
    }

    /// For tests: whether nothing is being asked.
    pub fn is_idle(&self) -> bool {
        let queue = lock(&self.work.queue);
        let has_work = queue.current.is_some() || !queue.questions.is_empty();
        !has_work && queue.answers.is_empty() && !self.has_news
    }
}

impl Drop for Icons {
    fn drop(&mut self) {
        self.context.data_mut(|data| data.remove::<Shown>(Id::NULL));
        let mut queue = lock(&self.work.queue);
        queue.is_over = true;
        drop(queue);
        self.work.is_waiting.notify_all();
    }
}

/// The icon of the system for an entry, if there is one and the user wants it. Has to be
/// called again in every frame that shows the entry. `place` is where the entry is, and only
/// needed for types with icons in their files.
pub fn get(
    context: &Context,
    entry: &Entry,
    style: Style,
    place: impl FnOnce() -> Option<Location>,
) -> Option<TextureHandle> {
    let shown = context.data(|data| data.get_temp::<Shown>(Id::NULL))?;
    let mut state = lock(&shown.0);
    let state = Some(&mut *state).filter(|state| state.is_in_lists);
    state?.get(entry, style, place)
}

/// The same for the program that a command line starts. It makes no difference what the user
/// wants in lists.
pub fn of_program(context: &Context, line: &str, style: Style) -> Option<TextureHandle> {
    let shown = context.data(|data| data.get_temp::<Shown>(Id::NULL))?;
    lock(&shown.0).get_program(line, style)
}

/// What the thread does until the program ends.
fn run(start: Start, work: &Work, context: &Context) {
    let mut provider = start();
    let mut queue = lock(&work.queue);
    while !queue.is_over {
        let Some(question) = queue.questions.pop_front() else {
            let waiting = work.is_waiting.wait(queue);
            queue = waiting.unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        queue.current = Some(question.clone());
        let has_changes = mem::take(&mut queue.has_changes);
        drop(queue);

        let answer = catch_unwind(AssertUnwindSafe(|| {
            if has_changes {
                provider.refresh();
            }
            match &question {
                Question::Type(kind) => Answer::Look(provider.of_type(kind)),
                Question::File(file, ..) => Answer::Look(Look {
                    icon: provider.of_file(file),
                    has_own: false,
                }),
                Question::Program(line) => Answer::Look(Look {
                    icon: words(line).and_then(|words| provider.of_program(&words)),
                    has_own: false,
                }),
                Question::Icon(icon, style) => Answer::Icon(provider.draw(icon, *style)),
            }
        }));
        let answer = answer.unwrap_or_else(|_| match &question {
            Question::Icon(..) => Answer::Icon(None),
            _ => Answer::Look(Look::default()),
        });
        queue = lock(&work.queue);
        queue.current = None;
        queue.answers.push((question, answer));
        context.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::{LocalFs, ReadStream, Result, VPath, Vfs, WriteOptions, WriteStream};

    /// Files that are not on this computer.
    struct Server;

    impl Vfs for Server {
        fn label(&self) -> String {
            "server".into()
        }
        fn caps(&self) -> Caps {
            Caps::default()
        }
        fn list(&self, _: &VPath) -> Result<Vec<Entry>> {
            unreachable!()
        }
        fn stat(&self, _: &VPath) -> Result<Entry> {
            unreachable!()
        }
        fn open_read(&self, _: &VPath, _: u64) -> Result<ReadStream> {
            unreachable!()
        }
        fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
            unreachable!()
        }
        fn create_dir(&self, _: &VPath) -> Result<()> {
            unreachable!()
        }
        fn remove_file(&self, _: &VPath) -> Result<()> {
            unreachable!()
        }
        fn remove_dir(&self, _: &VPath) -> Result<()> {
            unreachable!()
        }
        fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
            unreachable!()
        }
    }

    #[test]
    fn only_files_that_are_here_are_opened() {
        let folder = std::env::temp_dir();
        let place = |fs: Arc<dyn Vfs>, path| Some(Location::new(fs, path));
        let here = LocalFs::from_native(&folder.join("a.exe"));
        let style = Style {
            pixels: 16,
            text: Color32::WHITE,
        };
        let usual = Entry::new("a.exe", Kind::File);
        let elsewhere = Entry {
            online_only: true,
            ..usual.clone()
        };
        let opened = |entry: &Entry, place: Option<Location>, has_own: bool| {
            let mut state = State::default();
            let look = Look {
                icon: Some("program".into()),
                has_own,
            };
            let question = Question::Type(Type::of(entry));
            state.learn(question, Answer::Look(look), &Context::default());
            assert!(state.get(entry, style, || place).is_none());
            let files = state.wanted.keys();
            files.filter(|q| matches!(q, Question::File(..))).count()
        };
        assert_eq!(
            opened(&usual, place(Arc::new(LocalFs), here.clone()), true),
            1
        );
        assert_eq!(
            opened(&usual, place(Arc::new(LocalFs), here.clone()), false),
            0
        );
        assert_eq!(
            opened(&elsewhere, place(Arc::new(LocalFs), here.clone()), true),
            0
        );
        assert_eq!(opened(&usual, place(Arc::new(Server), here), true), 0);
        assert_eq!(opened(&usual, None, true), 0);
    }

    #[test]
    fn icons_that_nobody_sees_are_forgotten() {
        let mut state = State::default();
        let context = Context::default();
        let style = Style {
            pixels: 512,
            text: Color32::WHITE,
        };
        // A megabyte each
        for index in 0..100 {
            state.frame = index;
            let question = Question::Icon(index.to_string(), style);
            let image = ColorImage::filled([512; 2], Color32::RED);
            state.learn(question, Answer::Icon(Some(image)), &context);
            // This one is always there.
            assert!(state.draw("0", style).is_some());
            state.forget_some();
        }
        assert!(
            state.drawn.len() > 10 && state.drawn.len() < 40,
            "{}",
            state.drawn.len()
        );
        assert!(state.drawn.contains_key("0") && state.drawn.contains_key("99"));
        assert!(!state.drawn.contains_key("1"));

        for index in 0..30_000 {
            state.frame = 200 + index;
            let question = Question::File(format!("{index}").into(), 0, None);
            state.learn(question, Answer::Look(Look::default()), &context);
            state.forget_some();
        }
        let last = Question::File("29999".into(), 0, None);
        assert!(state.found.contains_key(&last) && state.found.len() <= REMEMBERED);
    }
}
