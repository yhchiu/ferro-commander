//! Copying, moving and deleting that is under way.

use crate::{format, programs::Registered, tab::Tab};
use egui::Context;
use ferro_core::{
    Location,
    jobs::{Action, Job, Problem, Queue, Snapshot},
};
use ferro_vfs::VPath;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};

/// What opens a file.
#[derive(Clone)]
pub enum Program {
    /// The one that the desktop has for it.
    Usual,
    /// A command line, such as those in the settings.
    Line(String),
    /// One that the user chose from the list of the system.
    Registered(Registered),
    /// Whatever the user chooses in the dialog of the system, if it has one.
    Ask,
}

/// What happens when a job is done.
pub enum Then {
    Nothing,
    /// Opens a file that was fetched from a server.
    Open {
        copy: PathBuf,
        place: Location,
        program: Program,
    },
    /// Changes went back to the server, see [`crate::borrowed`].
    Returned(u64),
    /// There is a new archive in this file, with these values.
    Packed(Location, BTreeMap<String, String>),
}

pub struct Running {
    pub job: Job,
    pub id: u64,
    then: Then,
    /// Finished, but the user should know what was left out.
    pub skipped: Option<u64>,
    /// The name in a question, if the user edits it.
    pub rename: Option<String>,
    pub for_all: bool,
}

pub struct Finished {
    pub action: Action,
    pub then: Then,
    pub success: bool,
    /// How many files and folders there were.
    pub items: u64,
    /// What is wrong with archives that were checked.
    pub problems: Vec<Problem>,
    /// Checksums, if the job was not cancelled.
    pub sums: Vec<(VPath, String)>,
}

pub struct Jobs {
    queue: Arc<Queue>,
    pub list: Vec<Running>,
    last_id: u64,
}

impl Jobs {
    pub fn new(parallel: usize) -> Self {
        Self {
            queue: Queue::new(parallel),
            list: Vec::new(),
            last_id: 0,
        }
    }

    pub fn set_parallel(&self, parallel: usize) {
        self.queue.set_parallel(parallel);
    }

    pub fn start(&mut self, action: Action, then: Then, context: &Context) {
        self.last_id += 1;
        let context = context.clone();
        let job = Job::start(action, &self.queue, move || context.request_repaint());
        self.list.push(Running {
            job,
            id: self.last_id,
            then,
            skipped: None,
            rename: None,
            for_all: false,
        });
    }

    pub fn is_busy(&self) -> bool {
        self.list.iter().any(|running| running.skipped.is_none())
    }

    /// Removes finished jobs and returns them.
    pub fn poll(&mut self, context: &Context) -> Vec<Finished> {
        let mut finished = Vec::new();
        for running in &mut self.list {
            if running.skipped.is_some() {
                continue;
            }
            let Snapshot {
                state, progress, ..
            } = running.job.snapshot();
            if state.is_over() {
                let success = state == ferro_core::jobs::State::Finished;
                running.skipped = Some(if success { progress.skipped } else { 0 });
                finished.push(Finished {
                    action: running.job.action.clone(),
                    then: std::mem::replace(&mut running.then, Then::Nothing),
                    success: success && progress.skipped == 0,
                    items: progress.items_total,
                    problems: running.job.problems(),
                    sums: match success {
                        true => running.job.sums(),
                        false => Vec::new(),
                    },
                });
            }
        }
        self.list.retain(|running| running.skipped != Some(0));
        if self.is_busy() {
            // Progress is not worth a message, it is just looked at.
            context.request_repaint_after(Duration::from_millis(100));
        }
        finished
    }

    pub fn cancel_all(&self) {
        for running in &self.list {
            running.job.cancel();
        }
    }
}

/// Where a job puts things.
pub fn target(action: &Action) -> Option<String> {
    match action {
        Action::Copy(transfer) | Action::Move(transfer) => Some(format::location(&transfer.to)),
        Action::Extract { to, .. }
        | Action::Split { to, .. }
        | Action::Combine { to, .. }
        | Action::Link { to, .. } => Some(format::location(to)),
        _ => None,
    }
}

/// Whether a tab has to be read again after a job.
pub fn is_touched(touched: &[Location], tab: &Tab) -> bool {
    touched.iter().any(|folder| tab.is_about(folder))
}
