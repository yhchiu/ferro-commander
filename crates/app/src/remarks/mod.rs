//! What the system itself says about a file, such as the author of a document. It has to
//! open the file for that, so it is only asked for the hint that is open, by a thread that
//! may take as long as it needs.

#[cfg(windows)]
mod windows;

use crate::copying;
use egui::{Context, Id};
use ferro_core::Location;
use ferro_vfs::{Caps, Entry, Kind};
use std::{
    collections::VecDeque,
    mem,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
};

/// Answers that are kept.
const REMEMBERED: usize = 200;

/// What the system says about a file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Remarks {
    pub owner: Option<String>,
    /// Lines of text, most of them with a title, like `Length: 00:03:12`.
    pub lines: Vec<String>,
}

/// One version of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub path: PathBuf,
    /// Folders and links have no contents of their own to tell about.
    pub has_contents: bool,
    size: u64,
    modified: Option<i64>,
}

impl File {
    /// `None` if the file is not on this computer, so that asking would have to fetch it.
    fn new(place: &Location, entry: &Entry) -> Option<Self> {
        if entry.online_only || entry.kind == Kind::Other || !place.fs.caps().has(Caps::LOCAL) {
            return None;
        }
        Some(Self {
            path: place.fs.native_path(&place.path)?,
            has_contents: entry.kind == Kind::File,
            size: entry.size,
            modified: entry.modified,
        })
    }
}

/// Where the remarks come from.
pub trait Provider {
    fn about(&mut self, file: &File) -> Remarks;
}

/// Makes the provider, in the thread that uses it.
pub type Start = Box<dyn FnOnce() -> Box<dyn Provider> + Send>;

/// `None` if the system has nothing to say about files.
pub fn of_the_system() -> Option<Start> {
    #[cfg(windows)]
    return Some(Box::new(|| Box::new(windows::Explorer::start())));
    #[cfg(not(windows))]
    None
}

#[derive(Default)]
struct State {
    /// The file with a hint in this frame.
    shown: Option<File>,
    /// What the thread has to ask next.
    wanted: Option<File>,
    /// The latest answers, with the oldest one first.
    known: VecDeque<(File, Remarks)>,
    is_over: bool,
}

impl State {
    fn find(&self, file: &File) -> Option<&Remarks> {
        let mut known = self.known.iter();
        known
            .find(|(one, _)| one == file)
            .map(|(_, remarks)| remarks)
    }

    fn learn(&mut self, file: File, remarks: Remarks) {
        if self.known.len() >= REMEMBERED {
            self.known.pop_front();
        }
        self.known.push_back((file, remarks));
    }
}

#[derive(Default)]
struct Work {
    state: Mutex<State>,
    is_waiting: Condvar,
}

impl Work {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// How hints find the remarks without getting them handed through everything.
#[derive(Clone)]
struct Shown(Arc<Work>);

pub struct Source {
    context: Context,
    work: Arc<Work>,
    /// `None` as soon as the thread runs.
    start: Option<Start>,
    is_possible: bool,
    is_used: bool,
}

impl Source {
    pub fn new(context: &Context, start: Option<Start>) -> Self {
        Self {
            context: context.clone(),
            work: Arc::default(),
            is_possible: start.is_some(),
            start,
            is_used: false,
        }
    }

    /// Whether the system has something to say about files.
    pub fn is_possible(&self) -> bool {
        self.is_possible
    }

    /// Whether hints have what the system says, if it says anything.
    pub fn show(&mut self, is_used: bool) {
        let is_used = is_used && self.is_possible;
        if mem::replace(&mut self.is_used, is_used) == is_used {
            return;
        }
        let shown = Shown(self.work.clone());
        if is_used {
            self.context
                .data_mut(|data| data.insert_temp(Id::NULL, shown));
        } else {
            self.context.data_mut(|data| data.remove::<Shown>(Id::NULL));
            *self.work.lock() = State::default();
        }
    }

    /// Ends a frame. Only the file with a hint in it is asked about.
    pub fn end_frame(&mut self) {
        let mut state = self.work.lock();
        let shown = state.shown.take();
        let wanted = shown.filter(|file| state.find(file).is_none());
        if state.wanted == wanted {
            return;
        }
        let is_wanted = wanted.is_some();
        state.wanted = wanted;
        drop(state);
        if !is_wanted {
            return;
        }
        self.work.is_waiting.notify_all();
        if let Some(start) = self.start.take() {
            let (work, context) = (self.work.clone(), self.context.clone());
            let run = move || {
                let _quiet = copying::quietly();
                run(start, &work, &context)
            };
            let thread = thread::Builder::new().name("remarks".to_owned());
            if let Err(error) = thread.spawn(run) {
                log::error!("cannot start a thread: {error}");
            }
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.show(false);
        self.work.lock().is_over = true;
        self.work.is_waiting.notify_all();
    }
}

/// What the system says about a file, as soon as it has. To be called in every frame that
/// shows a hint about the file.
pub fn get(context: &Context, place: &Location, entry: &Entry) -> Option<Remarks> {
    let shown = context.data(|data| data.get_temp::<Shown>(Id::NULL))?;
    let file = File::new(place, entry)?;
    let mut state = shown.0.lock();
    let remarks = state.find(&file).cloned();
    state.shown = Some(file);
    remarks
}

/// What the thread does until the program ends.
fn run(start: Start, work: &Work, context: &Context) {
    let mut provider = start();
    let mut state = work.lock();
    while !state.is_over {
        let Some(file) = state.wanted.clone() else {
            let waiting = work.is_waiting.wait(state);
            state = waiting.unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        drop(state);
        let remarks = catch_unwind(AssertUnwindSafe(|| provider.about(&file)));
        state = work.lock();
        // Whoever has moved on does not need it now, but may come back.
        state.learn(file.clone(), remarks.unwrap_or_default());
        if state.wanted.as_ref() == Some(&file) {
            state.wanted = None;
            context.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::LocalFs;
    use std::path::Path;

    fn file(size: u64) -> File {
        File {
            path: "a".into(),
            has_contents: true,
            size,
            modified: None,
        }
    }

    #[test]
    fn only_the_last_answers_are_kept() {
        let mut state = State::default();
        let remarks = |text: &str| Remarks {
            lines: vec![text.to_owned()],
            ..Remarks::default()
        };
        for size in 0..=REMEMBERED as u64 {
            state.learn(file(size), remarks(&size.to_string()));
        }
        assert_eq!(state.known.len(), REMEMBERED);
        // Another size is another version of the file.
        assert_eq!(state.find(&file(0)), None);
        assert_eq!(state.find(&file(1)), Some(&remarks("1")));
    }

    #[test]
    fn only_files_on_this_computer_are_asked_about() {
        let place = |path: &Path| Location::new(Arc::new(LocalFs), LocalFs::from_native(path));
        let path = std::env::temp_dir().join("a");
        let entry = Entry::new("a", Kind::File);
        let known = File::new(&place(&path), &entry).unwrap();
        assert_eq!((known.path, known.has_contents), (path.clone(), true));
        let folder = File::new(&place(&path), &Entry::new("a", Kind::Dir)).unwrap();
        assert!(!folder.has_contents);

        let online = Entry {
            online_only: true,
            ..entry
        };
        assert_eq!(File::new(&place(&path), &online), None);
        let device = Entry::new("a", Kind::Other);
        assert_eq!(File::new(&place(&path), &device), None);
    }
}
