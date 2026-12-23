//! Files of servers that other programs work with.
//!
//! The programs get a copy of the file on this computer. What they change there
//! has to go back to the server, which happens when the user agrees.

use crate::background::Task;
use egui::Context;
use ferro_core::{
    Location,
    jobs::{Action, CopyOptions, Transfer},
};
use ferro_vfs::{Entry, LocalFs};
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Tells versions of a file apart. The time is that of the system or the server.
type Version<T> = (u64, Option<T>);

fn version(entry: &Entry) -> Version<i64> {
    (entry.size, entry.modified)
}

fn version_of_copy(path: &Path) -> Option<Version<SystemTime>> {
    // Some programs take the file away for a moment to write a new one.
    let found = fs::metadata(path).ok()?;
    Some((found.len(), found.modified().ok()))
}

enum Stage {
    /// Waits for changes.
    Calm,
    /// The user has to say what should happen with the changes.
    Asking,
    /// Looks whether the original is still what it was.
    Comparing(Task<Entry>),
    /// Remembers what the copy was before, as this may fail.
    Returning(Version<SystemTime>),
}

struct Loan {
    id: u64,
    place: Location,
    copy: PathBuf,
    /// What the copy was when nobody had to ask about it.
    known: Version<SystemTime>,
    /// What the original was when both were the same. `None` if that is not known.
    original: Option<Version<i64>>,
    /// Finds that out.
    looking: Option<Task<Entry>>,
    stage: Stage,
}

impl Loan {
    fn look(&self, context: &Context) -> Task<Entry> {
        let place = self.place.clone();
        Task::start(context, move || place.fs.stat(&place.path))
    }
}

#[derive(Default)]
pub struct Borrowed {
    loans: Vec<Loan>,
    last_id: u64,
    /// There may have been changes while nobody could notice them.
    is_unsure: bool,
}

impl Borrowed {
    /// A copy of the file at `place` was made for another program.
    pub fn add(&mut self, place: Location, copy: PathBuf, context: &Context) {
        let Some(known) = version_of_copy(&copy) else {
            return;
        };
        self.last_id += 1;
        let mut loan = Loan {
            id: self.last_id,
            place,
            copy,
            known,
            original: None,
            looking: None,
            stage: Stage::Calm,
        };
        loan.looking = Some(loan.look(context));
        self.loans.push(loan);
        self.is_unsure = true;
    }

    /// The folders in which something can change.
    pub fn folders(&self) -> impl Iterator<Item = &Path> {
        self.loans.iter().filter_map(|loan| loan.copy.parent())
    }

    /// Whether to look for changes even if the system tells about none. The
    /// folders have to be watched before.
    pub fn take_unsure(&mut self) -> bool {
        std::mem::take(&mut self.is_unsure)
    }

    /// The files that were changed since the last question about them. The user
    /// has to be asked about them now.
    pub fn take_changed(&mut self) -> Vec<(u64, Location)> {
        let mut changed = Vec::new();
        for loan in &mut self.loans {
            let is_calm = matches!(loan.stage, Stage::Calm);
            if is_calm && version_of_copy(&loan.copy).is_some_and(|now| now != loan.known) {
                loan.stage = Stage::Asking;
                changed.push((loan.id, loan.place.clone()));
            }
        }
        changed
    }

    fn find(&mut self, id: u64) -> Option<&mut Loan> {
        self.loans.iter_mut().find(|loan| loan.id == id)
    }

    /// The user does not want the present changes on the server.
    pub fn keep_original(&mut self, id: u64) {
        if let Some(loan) = self.find(id) {
            loan.known = version_of_copy(&loan.copy).unwrap_or(loan.known);
            loan.stage = Stage::Calm;
        }
    }

    /// The user wants them there.
    pub fn give_back(&mut self, id: u64, context: &Context) {
        if let Some(loan) = self.find(id) {
            loan.stage = Stage::Comparing(loan.look(context));
        }
    }

    /// Returns what has to be done now, together with the number of the loan.
    pub fn poll(&mut self) -> Vec<(u64, Action)> {
        let mut ready = Vec::new();
        for loan in &mut self.loans {
            if let Some(result) = loan.looking.as_ref().and_then(Task::poll) {
                loan.looking = None;
                loan.original = result.ok().map(|entry| version(&entry));
            }
            let Stage::Comparing(task) = &loan.stage else {
                continue;
            };
            let Some(result) = task.poll() else { continue };
            let now = result.ok().map(|entry| version(&entry));
            let before = loan.known;
            loan.known = version_of_copy(&loan.copy).unwrap_or(before);
            loan.stage = Stage::Returning(before);
            let from = crate::pane::local(LocalFs::from_native(&loan.copy));
            let (Some(folder), Some(name)) = (loan.place.path.parent(), loan.place.path.name())
            else {
                continue;
            };
            ready.push((
                loan.id,
                Action::Copy(Transfer {
                    from: from.fs,
                    items: vec![from.path],
                    to: Location::new(loan.place.fs.clone(), folder),
                    new_name: Some(name.to_owned()),
                    options: CopyOptions {
                        // If somebody else changed it, the user has to decide.
                        overwrite: now.is_some() && now == loan.original,
                        ..CopyOptions::default()
                    },
                }),
            ));
        }
        ready
    }

    /// The changes are on the server, or that did not work.
    pub fn returned(&mut self, id: u64, success: bool, context: &Context) {
        if let Some(loan) = self.find(id) {
            if let Stage::Returning(before) = loan.stage
                && !success
            {
                loan.known = before;
            } else {
                loan.looking = Some(loan.look(context));
            }
            loan.stage = Stage::Calm;
            self.is_unsure = true;
        }
    }

    /// For tests: whether nothing happens in the background.
    pub fn is_idle(&self) -> bool {
        let is_idle =
            |loan: &Loan| loan.looking.is_none() && !matches!(loan.stage, Stage::Comparing(_));
        self.loans.iter().all(is_idle)
    }
}
