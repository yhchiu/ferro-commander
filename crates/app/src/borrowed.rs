//! Files of servers that other programs work with.
//!
//! The programs get a copy of the file on this computer. What they change there
//! has to go back to the server, which happens when the user agrees.

use crate::{
    background::Task,
    fetched::{self, Fetched},
    jobs::Program,
};
use egui::Context;
use ferro_core::{
    Location,
    jobs::{Action, CopyOptions, Transfer},
};
use ferro_vfs::{Caps, Entry, LocalFs};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Tells versions of an original apart. The time is that of the server.
type Version = (u64, Option<i64>);

fn version(entry: &Entry) -> Version {
    (entry.size, entry.modified)
}

/// Finds out which version the original at this place is.
pub fn look(place: &Location, context: &Context) -> Task<Entry> {
    let place = place.clone();
    Task::start(context, move || place.fs.stat(&place.path))
}

enum Stage {
    /// Waits for changes.
    Calm,
    /// The user has to say what should happen with the changes.
    Asking,
    /// Looks whether the original is still what it was.
    Comparing(Task<Entry>),
    /// Remembers what the copy was before, as this may fail, and what the original was.
    Returning(fetched::Version, Option<Version>),
}

struct Loan {
    id: u64,
    place: Location,
    copy: PathBuf,
    folder: Arc<Fetched>,
    /// Whether changes can go back. Otherwise the copy cannot be changed either, but some
    /// programs do not care.
    can_return: bool,
    /// What the copy was when nobody had to ask about it.
    known: fetched::Version,
    /// What the original was when both were the same. `None` if that is not known.
    original: Option<Version>,
    /// Finds that out.
    looking: Option<Task<Entry>>,
    /// What the original was before the changes went back. If it still is that, they are
    /// somewhere else, because the user wanted both.
    replaced: Option<Version>,
    stage: Stage,
}

impl Loan {
    /// Whether the original is what it was when both were the same.
    fn is_current(&self, now: &Entry) -> bool {
        // Some servers only tell the minute, in which much can happen. Files in archives can
        // have any time, but nobody changes them alone.
        let is_exact = |time| time % 60_000 != 0 || self.place.file().is_some();
        self.original == Some(version(now)) && now.modified.is_some_and(is_exact)
    }
}

/// Somebody wants to open a file of which there is a copy already.
struct Wish {
    loan: u64,
    place: Location,
    program: Program,
    /// What the original is now.
    looking: Task<Entry>,
}

/// What to do about that.
pub enum Reopen {
    /// The copy is as good as the original.
    Copy(PathBuf, Program),
    /// It is not, or it is gone.
    Fetch(Location, Program),
    /// Only the copy has some changes, so the user has to say which one to open.
    Ask(u64, Location, Program),
}

#[derive(Default)]
pub struct Borrowed {
    loans: Vec<Loan>,
    wishes: Vec<Wish>,
    last_id: u64,
    /// There may have been changes while nobody could notice them.
    is_unsure: bool,
}

impl Borrowed {
    /// A copy of the file at `place` was made for another program. `looking` has begun before
    /// that, so that changes of the original in the meantime are noticed.
    pub fn add(
        &mut self,
        place: Location,
        copy: PathBuf,
        folder: Arc<Fetched>,
        looking: Task<Entry>,
    ) {
        let Some(known) = fetched::version(&copy) else {
            return;
        };
        let can_return = place.fs.caps().has(Caps::WRITE);
        folder.is_same(&copy, known, !can_return);
        ferro_temporary::offer(Arc::downgrade(&folder) as _);
        self.last_id += 1;
        self.loans.push(Loan {
            id: self.last_id,
            place,
            copy,
            folder,
            can_return,
            known,
            original: None,
            looking: Some(looking),
            replaced: None,
            stage: Stage::Calm,
        });
        self.is_unsure = true;
    }

    /// Opens a file with another program, if there is a copy of it already. Returns whether
    /// there is. What happens then is in [`Borrowed::poll_wishes`].
    pub fn reopen(&mut self, place: &Location, program: &Program, context: &Context) -> bool {
        let is_known = |wish: &Wish| wish.place == *place && wish.program == *program;
        if self.wishes.iter().any(is_known) {
            return true;
        }
        // Those before the last one are of old versions, or the user did not want them.
        let last = self.loans.iter().rev().find(|loan| loan.place == *place);
        let Some(loan) = last.filter(|loan| loan.copy.exists()) else {
            return false;
        };
        self.wishes.push(Wish {
            loan: loan.id,
            place: place.clone(),
            program: program.clone(),
            looking: look(place, context),
        });
        true
    }

    pub fn poll_wishes(&mut self) -> Vec<Reopen> {
        let mut ready = Vec::new();
        self.wishes.retain(|wish| {
            let Some(loan) = self.loans.iter().find(|loan| loan.id == wish.loan) else {
                return false;
            };
            // The user is about to say what happens with changes, or both were the same a
            // moment ago.
            if matches!(loan.stage, Stage::Asking) || loan.looking.is_some() {
                return true;
            }
            let Some(now) = wish.looking.poll() else {
                return true;
            };
            let is_on_its_way = !matches!(loan.stage, Stage::Calm);
            let is_changed = loan.folder.is_changed();
            let is_current = || now.is_ok_and(|now| loan.is_current(&now));
            let (place, program) = (wish.place.clone(), wish.program.clone());
            ready.push(if is_changed && !is_on_its_way {
                Reopen::Ask(loan.id, place, program)
            } else if (is_on_its_way || is_current())
                && let Some(copy) = loan.folder.open()
            {
                Reopen::Copy(copy, program)
            } else {
                Reopen::Fetch(place, program)
            });
            false
        });
        ready
    }

    /// The copy for another program, whatever is in it. `None` if it is gone.
    pub fn open(&mut self, id: u64) -> Option<PathBuf> {
        self.find(id)?.folder.open()
    }

    /// Removes all copies.
    pub fn clear(&mut self) {
        self.wishes.clear();
        self.loans.clear();
    }

    /// The folders in which something can change.
    pub fn folders(&self) -> impl Iterator<Item = &Path> {
        let loans = self.loans.iter().filter(|loan| loan.can_return);
        loans.filter_map(|loan| loan.copy.parent())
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
            let is_calm = matches!(loan.stage, Stage::Calm) && loan.can_return;
            if is_calm && fetched::version(&loan.copy).is_some_and(|now| now != loan.known) {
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
            loan.known = fetched::version(&loan.copy).unwrap_or(loan.known);
            loan.stage = Stage::Calm;
        }
    }

    /// The user wants them there.
    pub fn give_back(&mut self, id: u64, context: &Context) {
        if let Some(loan) = self.find(id) {
            loan.stage = Stage::Comparing(look(&loan.place, context));
        }
    }

    /// Returns what has to be done now, together with the number of the loan.
    pub fn poll(&mut self) -> Vec<(u64, Action)> {
        let mut ready = Vec::new();
        for loan in &mut self.loans {
            if let Some(result) = loan.looking.as_ref().and_then(Task::poll) {
                loan.looking = None;
                let found = result.ok().map(|entry| version(&entry));
                loan.original = found.filter(|_| found != loan.replaced);
            }
            let Stage::Comparing(task) = &loan.stage else {
                continue;
            };
            let Some(result) = task.poll() else { continue };
            let now = result.ok().map(|entry| version(&entry));
            let before = loan.known;
            loan.known = fetched::version(&loan.copy).unwrap_or(before);
            loan.stage = Stage::Returning(before, now);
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
            if let Stage::Returning(before, original) = loan.stage {
                if success {
                    loan.folder.is_same(&loan.copy, loan.known, false);
                    loan.looking = Some(look(&loan.place, context));
                    loan.replaced = original;
                } else {
                    loan.known = before;
                }
            }
            loan.stage = Stage::Calm;
            self.is_unsure = true;
        }
    }

    /// For tests: whether nothing happens in the background.
    pub fn is_idle(&self) -> bool {
        let is_idle =
            |loan: &Loan| loan.looking.is_none() && !matches!(loan.stage, Stage::Comparing(_));
        // Those wait for the user.
        let is_asking = |loan: &Loan| matches!(loan.stage, Stage::Asking);
        let is_put_off = |wish: &Wish| {
            let mut loans = self.loans.iter();
            loans.any(|loan| loan.id == wish.loan && is_asking(loan))
        };
        self.wishes.iter().all(is_put_off) && self.loans.iter().all(is_idle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fetched::tests::unused, pane};
    use ferro_temporary::Spare;
    use ferro_vfs::VPath;
    use std::fs;

    #[test]
    fn a_copy_that_had_to_make_room_is_still_watched() {
        let context = Context::default();
        let mut borrowed = Borrowed::default();
        let (original, file) = unused("a.txt", "text", false);
        let place = pane::local(LocalFs::from_native(&file));
        let (folder, copy) = unused("a.txt", "text", false);
        let looking = look(&place, &context);
        borrowed.add(place.clone(), copy.clone(), folder.clone(), looking);
        assert!(borrowed.reopen(&place, &Program::Usual, &context));
        // The same again changes nothing, but another program does.
        assert!(borrowed.reopen(&place, &Program::Usual, &context));
        assert!(borrowed.reopen(&place, &Program::Ask, &context));
        let mut reopened = Vec::new();
        while reopened.len() < 2 {
            borrowed.poll();
            reopened.extend(borrowed.poll_wishes());
        }
        let is_copy = |it: &Reopen| matches!(it, Reopen::Copy(file, _) if *file == copy);
        assert!(reopened.iter().all(is_copy));
        assert!(borrowed.is_idle());

        assert!(folder.give_up());
        assert!(!borrowed.reopen(&place, &Program::Usual, &context));
        assert!(borrowed.take_changed().is_empty());
        // The program had read it, and saves it now.
        fs::write(&copy, "text and more").unwrap();
        assert_eq!(borrowed.take_changed(), [(1, place.clone())]);
        borrowed.keep_original(1);
        assert!(!folder.give_up());
        borrowed.clear();
        drop(folder);
        assert!(!copy.exists() && original.path().exists());
        let elsewhere = pane::local(VPath::new("/elsewhere"));
        assert!(!borrowed.reopen(&elsewhere, &Program::Usual, &context));
    }
}
