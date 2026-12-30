//! Files that are only online. Reading one fetches it first, so somebody has to agree. The
//! same is true for archives that have to be copied before anybody can look into them.

use ferro_vfs::Entry;
use std::{
    iter::Sum,
    ops::AddAssign,
    sync::{
        Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

/// How much would have to be fetched.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Missing {
    pub files: u64,
    pub bytes: u64,
    /// Archives that have to be copied to this computer. They are not among the files.
    pub archives: u64,
    pub archive_bytes: u64,
}

impl Missing {
    pub fn is_empty(self) -> bool {
        self.files == 0 && self.archives == 0
    }
}

/// Counts the files that are only online.
impl<'a> FromIterator<&'a Entry> for Missing {
    fn from_iter<T: IntoIterator<Item = &'a Entry>>(entries: T) -> Self {
        let mut missing = Self::default();
        for entry in entries {
            if entry.online_only {
                missing.files += 1;
                missing.bytes += entry.size;
            }
        }
        missing
    }
}

impl AddAssign for Missing {
    fn add_assign(&mut self, more: Self) {
        self.files += more.files;
        self.bytes += more.bytes;
        self.archives += more.archives;
        self.archive_bytes += more.archive_bytes;
    }
}

impl Sum for Missing {
    fn sum<I: Iterator<Item = Self>>(all: I) -> Self {
        all.fold(Self::default(), |mut sum, more| {
            sum += more;
            sum
        })
    }
}

#[derive(Default)]
struct State {
    question: Option<Missing>,
    answer: Option<bool>,
}

/// How something in the background asks whether it may fetch files.
#[derive(Default)]
pub(crate) struct Consent {
    state: Mutex<State>,
    changed: Condvar,
}

impl Consent {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for the answer. It is no as well if there is nobody left to ask.
    pub fn ask(&self, missing: Missing, stop: &AtomicBool) -> bool {
        let mut state = self.lock();
        state.question = Some(missing);
        while state.answer.is_none() && !stop.load(Ordering::Relaxed) {
            let changed = self.changed.wait(state);
            state = changed.unwrap_or_else(PoisonError::into_inner);
        }
        state.question = None;
        state.answer.take().unwrap_or(false)
    }

    pub fn question(&self) -> Option<Missing> {
        let state = self.lock();
        state.question.filter(|_| state.answer.is_none())
    }

    pub fn answer(&self, may_fetch: bool) {
        self.lock().answer = Some(may_fetch);
        self.changed.notify_all();
    }

    /// Has to be called after `stop` was set.
    pub fn stop(&self) {
        // Whoever is about to wait has to do so first.
        drop(self.lock());
        self.changed.notify_all();
    }
}
