//! Copying, moving and deleting that is under way.

use crate::{archives, background::Task, fetched::Fetched, format, programs::Registered, tab::Tab};
use egui::Context;
use ferro_core::{
    Location,
    jobs::{Action, Job, Patience, Problem, Queue, Snapshot},
};
use ferro_vfs::{Entry, VPath};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};

/// How long a job lies over the panes before they make room for it, in seconds. Most are over
/// until then, and the names in the panes stay where they are.
const OVER_PANES: f64 = 2.0;
/// How long the user can see that a job has ended.
const STAYS: f64 = 1.5;
/// How many jobs can be seen at once.
pub const MOST: usize = 4;

/// What opens a file.
#[derive(Clone, PartialEq)]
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
        folder: Arc<Fetched>,
        place: Location,
        /// What the original was before.
        looking: Task<Entry>,
        /// The user can choose more while it is fetched.
        programs: Vec<Program>,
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
    /// The time of the window in seconds
    started: f64,
    /// It is over, but the user can still see it.
    pub end: Option<End>,
    /// The name in a question, if the user edits it.
    pub rename: Option<String>,
    pub for_all: bool,
}

pub struct End {
    at: f64,
    /// Without it, the user has to close it.
    until: Option<f64>,
    /// How many files and folders were left out, which the user should know.
    pub skipped: u64,
}

impl Running {
    /// Whether the panes make room for it, and it does not lie over them.
    pub fn has_room(&self, now: f64) -> bool {
        let last = self.end.as_ref().filter(|end| end.until.is_some());
        last.map_or(now, |end| end.at) - self.started >= OVER_PANES
    }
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
    /// The user changes the settings before answering a question.
    pub is_put_off: bool,
}

impl Jobs {
    pub fn new(parallel: usize) -> Self {
        Self {
            queue: Queue::new(parallel),
            list: Vec::new(),
            last_id: 0,
            is_put_off: false,
        }
    }

    pub fn set_parallel(&self, parallel: usize) {
        self.queue.set_parallel(parallel);
    }

    pub fn start(&mut self, action: Action, then: Then, context: &Context) {
        self.start_with(action, then, None, context);
    }

    /// Adds files to an archive. All of it is written again for that, so this adds them to
    /// another job that does the same if there is one, and waits for so long whether there
    /// are more.
    pub fn add(&mut self, action: Action, to: &Location, time: Duration, context: &Context) {
        let mut others = Vec::new();
        for running in self.list.iter_mut().filter(|it| it.end.is_none()) {
            if matches!(running.then, Then::Nothing) && running.job.add(&action) {
                return;
            }
            let touched = running.job.action.touched();
            if touched.iter().any(|place| Arc::ptr_eq(&place.fs, &to.fs)) {
                others.push(running.job.watch());
            }
        }
        let is_ready = Box::new(move || others.iter().all(|is_over| is_over()));
        let patience = Some(Patience { time, is_ready });
        self.start_with(action, Then::Nothing, patience, context);
    }

    fn start_with(
        &mut self,
        action: Action,
        then: Then,
        patience: Option<Patience>,
        context: &Context,
    ) {
        self.last_id += 1;
        let other = context.clone();
        let notify = move || other.request_repaint();
        let job = Job::start_after(action, &self.queue, notify, patience, |action| {
            archives::let_go(|file| action.takes_away(file));
        });
        self.list.push(Running {
            job,
            id: self.last_id,
            then,
            started: time(context),
            end: None,
            rename: None,
            for_all: false,
        });
    }

    /// Opens a file with another program as soon as it is there, if it is being fetched
    /// already. Returns whether it is.
    pub fn open_as_well(&mut self, file: &Location, program: &Program) -> bool {
        let running = self.list.iter_mut().filter(|running| running.end.is_none());
        let mut fetched = running.filter_map(|running| match &mut running.then {
            Then::Open {
                place, programs, ..
            } => (place == file).then_some(programs),
            _ => None,
        });
        let Some(programs) = fetched.next() else {
            return false;
        };
        if !programs.contains(program) {
            programs.push(program.clone());
        }
        true
    }

    pub fn is_busy(&self) -> bool {
        self.list.iter().any(|running| running.end.is_none())
    }

    /// Returns the jobs that have ended since the last time.
    pub fn poll(&mut self, context: &Context) -> Vec<Finished> {
        let now = time(context);
        let mut finished = Vec::new();
        for running in &mut self.list {
            if running.end.is_some() {
                continue;
            }
            let Snapshot {
                state, progress, ..
            } = running.job.snapshot();
            if state.is_over() {
                let success = state == ferro_core::jobs::State::Finished;
                let skipped = if success { progress.skipped } else { 0 };
                // What the user stopped is of no interest, and there is another window for a file
                // that was fetched for a program.
                let is_seen = success && !matches!(running.then, Then::Open { .. });
                let is_seen = is_seen && !has_message(&running.job.action);
                let until = if is_seen { now + STAYS } else { now };
                running.end = Some(End {
                    at: now,
                    until: (skipped == 0).then_some(until),
                    skipped,
                });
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
        let last = |running: &Running| running.end.as_ref()?.until;
        self.list
            .retain(|running| last(running).is_none_or(|until| until > now));
        // Those that go away by themselves make room for the others.
        while self.list.len() > MOST
            && let Some((index, _)) = (self.list.iter().map(last).enumerate())
                .filter_map(|(index, until)| Some((index, until?)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
        {
            self.list.remove(index);
        }
        if let Some(next) = self.list.iter().filter_map(last).min_by(f64::total_cmp) {
            context.request_repaint_after(Duration::from_secs_f64(next - now));
        }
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

/// The clock of the window. Tests have their own.
pub fn time(context: &Context) -> f64 {
    context.input(|input| input.time)
}

/// Whether there is a message about the result of a job in any case.
fn has_message(action: &Action) -> bool {
    matches!(
        action,
        Action::Check(_)
            | Action::Sum { .. }
            | Action::Verify(_)
            | Action::Sync { .. }
            | Action::List(_)
    )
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::local;
    use ferro_core::jobs::{Answer, CopyOptions, Transfer};
    use ferro_vfs::LocalFs;
    use std::{fs, path::Path};

    /// Jobs with a clock that only the tests move.
    struct Watched {
        folder: tempfile::TempDir,
        context: Context,
        jobs: Jobs,
    }

    impl Watched {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            for name in ["from/a", "from/b", "to/b"] {
                let path = folder.path().join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, name).unwrap();
            }
            let watched = Self {
                folder,
                context: Context::default(),
                jobs: Jobs::new(1),
            };
            watched.set_time(100.0);
            watched
        }

        fn set_time(&self, time: f64) {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let _ = self.context.run_ui(input, |_| {});
        }

        /// Starts to copy one of the files. There is a question about the second one.
        fn copy(&mut self, name: &str, then: Then) {
            let place = |name: &str| local(LocalFs::from_native(&self.folder.path().join(name)));
            let from = place(&format!("from/{name}"));
            let transfer = Transfer {
                from: from.fs,
                items: vec![from.path],
                to: place("to"),
                new_name: None,
                options: CopyOptions::default(),
            };
            let action = Action::Copy(transfer);
            self.jobs.start(action, then, &self.context);
        }

        /// Waits until the last job is over or asks something.
        fn wait(&self) {
            let is_waiting = || {
                let snapshot = self.jobs.list.last().unwrap().job.snapshot();
                !snapshot.state.is_over() && snapshot.question.is_none()
            };
            while is_waiting() {
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        fn wait_for_end(&self) {
            let last = &self.jobs.list.last().unwrap().job;
            while !last.snapshot().state.is_over() {
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        fn answer(&self, answer: Answer) {
            self.jobs.list.last().unwrap().job.answer(answer);
            self.wait();
        }

        /// How many jobs are there at a time, and how many have ended since the last one.
        fn at(&mut self, time: f64) -> (usize, usize) {
            self.set_time(time);
            let ended = self.jobs.poll(&self.context).len();
            (self.jobs.list.len(), ended)
        }

        fn has_room(&self, time: f64) -> bool {
            self.jobs.list[0].has_room(time)
        }
    }

    #[test]
    fn short_jobs_are_there_for_a_moment() {
        let mut watched = Watched::new();
        watched.copy("a", Then::Nothing);
        watched.wait();
        assert_eq!(watched.at(100.1), (1, 1));
        assert!(!watched.jobs.is_busy(), "nothing waits for it");
        assert_eq!(watched.at(101.5), (1, 0));
        assert!(!watched.has_room(101.5));
        assert_eq!(watched.at(101.7), (0, 0));

        // Files for other programs come with these.
        let then = Then::Open {
            copy: Path::new("a").to_owned(),
            folder: Arc::new(Fetched::new(Arc::default()).unwrap()),
            place: local(VPath::root()),
            looking: Task::start(&Context::default(), || {
                Err(ferro_vfs::ErrorKind::NotFound.into())
            }),
            programs: vec![Program::Usual],
        };
        fs::remove_file(watched.folder.path().join("to/a")).unwrap();
        watched.copy("a", then);
        watched.wait();
        assert_eq!(watched.at(102.0), (0, 1));
    }

    #[test]
    fn long_jobs_get_room() {
        let mut watched = Watched::new();
        watched.copy("b", Then::Nothing);
        watched.wait();
        assert_eq!(watched.at(101.9), (1, 0));
        assert!(!watched.has_room(101.9));
        assert_eq!(watched.at(102.1), (1, 0));
        assert!(watched.has_room(102.1));
        watched.answer(Answer::Overwrite);
        assert_eq!(watched.at(110.0), (1, 1));
        assert!(watched.has_room(111.0), "it stays where it is");
        assert_eq!(watched.at(111.4), (1, 0));
        assert_eq!(watched.at(111.6), (0, 0));

        // One that ends just before does not move the panes afterwards.
        watched.copy("b", Then::Nothing);
        watched.wait();
        watched.answer(Answer::Overwrite);
        assert_eq!(watched.at(113.5), (1, 1));
        assert!(!watched.has_room(114.9));
    }

    #[test]
    fn what_the_user_stops_goes_away_at_once() {
        let mut watched = Watched::new();
        watched.copy("b", Then::Nothing);
        watched.wait();
        watched.jobs.cancel_all();
        watched.wait_for_end();
        assert_eq!(watched.at(100.5), (0, 1));
    }

    #[test]
    fn what_was_left_out_stays() {
        let mut watched = Watched::new();
        watched.copy("b", Then::Nothing);
        watched.wait();
        watched.answer(Answer::Skip);
        assert_eq!(watched.at(100.5), (1, 1));
        assert!(!watched.has_room(101.0));
        assert_eq!(watched.at(1000.0), (1, 0));
        assert!(
            watched.has_room(1000.0),
            "it does not cover the names forever"
        );
        assert_eq!(watched.jobs.list[0].end.as_ref().unwrap().skipped, 1);
    }

    #[test]
    fn those_that_have_ended_make_room_first() {
        let mut watched = Watched::new();
        let mut time = 100.0;
        for _ in 0..MOST + 1 {
            time += 0.1;
            watched.set_time(time);
            watched.copy("b", Then::Nothing);
            watched.wait();
            watched.answer(Answer::Overwrite);
            watched.at(time);
        }
        assert_eq!(watched.jobs.list.len(), MOST);
        let ids = |jobs: &Jobs| -> Vec<_> { jobs.list.iter().map(|job| job.id).collect() };
        assert_eq!(ids(&watched.jobs), [2, 3, 4, 5]);
        // Those that are not over yet are all there.
        for _ in 0..MOST + 1 {
            watched.copy("b", Then::Nothing);
        }
        watched.at(time);
        assert_eq!(ids(&watched.jobs), [6, 7, 8, 9, 10]);
        watched.jobs.cancel_all();
    }
}
