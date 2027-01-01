//! Films and music on servers that other programs play without a copy.
//!
//! The programs get an address of this computer, and read from there whatever they need, see
//! ADR 0013. All of this is only there if the user wants it.

use crate::{
    background::Task,
    jobs::Program,
    programs::{Provider, Registered},
};
use egui::Context;
use ferro_core::{
    Location,
    steady::{self, Steady},
};
use ferro_net::service::{self, Offered, Service};
use ferro_vfs::{Entry, ErrorKind, Result, Vfs, VfsError, names};
use std::{
    io::{self, Read},
    sync::Arc,
    time::{Duration, Instant},
};

/// Whether this is a film or a piece of music, by its name.
pub fn is_playable(name: &str) -> bool {
    service::media_type(name).is_some()
}

/// How long to wait before a copy is the better way.
pub struct Patience {
    /// For the server, which has to read from the end of the file.
    pub server: Duration,
    /// For the player to ask for the file.
    pub player: Duration,
    /// Before each new try if the server fails while somebody reads.
    pub breaks: [Duration; 3],
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            server: Duration::from_secs(5),
            player: Duration::from_secs(10),
            breaks: steady::WAITS,
        }
    }
}

/// What has to be done now.
pub enum Outcome {
    /// The file cannot be played like this.
    Copy(Location, Program),
    /// The program cannot be started.
    Unstarted(Registered, io::Error),
    /// The program runs, but does not play the file, or not any longer.
    Stopped(Location, Registered, Trouble),
}

/// Why a program does not play a file.
#[derive(Clone, Debug)]
pub enum Trouble {
    /// It has not asked for the file.
    Ignored,
    /// There is another file now.
    Changed,
    Failed(VfsError),
}

/// Somebody wants to play a file.
struct Wish {
    place: Location,
    program: Program,
    since: Instant,
    looking: Task<Found>,
}

/// What is known about it then.
struct Found {
    program: Registered,
    entry: Entry,
}

/// A file with an address, which is there until the program ends. The player may come back.
struct Show {
    place: Location,
    entry: Entry,
    offered: Offered,
    steady: Steady,
    /// The last program that got it.
    program: Registered,
    /// When that was, and how often somebody had asked for the file before. Until it does.
    waiting: Option<(Instant, usize)>,
}

#[derive(Default)]
pub struct Playing {
    /// Is there from the first film on.
    service: Option<Service>,
    wishes: Vec<Wish>,
    shows: Vec<Show>,
    pub patience: Patience,
}

impl Playing {
    /// Plays a file with a program. Returns whether that is possible, as far as it is known
    /// now. Everything else is in [`Playing::poll`].
    pub fn start(
        &mut self,
        place: &Location,
        program: &Program,
        programs: &Arc<dyn Provider>,
        context: &Context,
    ) -> bool {
        let is_chosen = matches!(program, Program::Usual | Program::Registered(_));
        if !is_chosen || !is_playable(place.path.name().unwrap_or_default()) {
            return false;
        }
        let is_known = |wish: &Wish| wish.place == *place && wish.program == *program;
        if !self.wishes.iter().any(is_known) {
            let (at, by, programs) = (place.clone(), program.clone(), programs.clone());
            self.wishes.push(Wish {
                place: place.clone(),
                program: program.clone(),
                since: Instant::now(),
                looking: Task::start(context, move || look(&at, by, &*programs)),
            });
        }
        true
    }

    /// `is_wanted` is the setting. Without it, this ends at once.
    pub fn poll(
        &mut self,
        is_wanted: bool,
        programs: &dyn Provider,
        context: &Context,
    ) -> Vec<Outcome> {
        let mut outcomes = Vec::new();
        if !is_wanted {
            self.shows.clear();
            self.service = None;
        }
        let mut found = Vec::new();
        for wish in std::mem::take(&mut self.wishes) {
            let rest = self.patience.server.checked_sub(wish.since.elapsed());
            match (wish.looking.poll(), rest) {
                (Some(Ok(result)), _) if is_wanted => found.push((wish, result)),
                (None, Some(rest)) if is_wanted => {
                    context.request_repaint_after(rest);
                    self.wishes.push(wish);
                }
                (result, _) => {
                    if let Some(Err(error)) = result {
                        log::info!("a film is copied: {error}");
                    }
                    outcomes.push(Outcome::Copy(wish.place, wish.program));
                }
            }
        }
        for (wish, found) in found {
            let name = names::display(wish.place.path.name().unwrap_or_default());
            let show = match self.show(&wish.place, &name, &found, context) {
                Ok(show) => show,
                Err(error) => {
                    log::warn!("films cannot be played from servers: {error}");
                    outcomes.push(Outcome::Copy(wish.place, wish.program));
                    continue;
                }
            };
            match programs.play(&found.program, show.offered.address()) {
                Ok(()) => {
                    show.waiting = Some((Instant::now(), show.offered.asked()));
                    show.program = found.program;
                }
                Err(error) => outcomes.push(Outcome::Unstarted(found.program, error)),
            }
        }
        for show in &mut self.shows {
            let asked = show.offered.asked();
            let mut trouble = None;
            if let Some((since, before)) = show.waiting {
                let rest = self.patience.player.checked_sub(since.elapsed());
                let rest = rest.unwrap_or_default();
                if asked > before {
                    show.waiting = None;
                } else if rest.is_zero() {
                    show.waiting = None;
                    trouble = Some(Trouble::Ignored);
                } else {
                    context.request_repaint_after(rest);
                }
            }
            if let Some(error) = show.offered.take_failure() {
                trouble = Some(match show.steady.has_changed() {
                    true => Trouble::Changed,
                    false => Trouble::Failed(error),
                });
            }
            if let Some(trouble) = trouble {
                let (place, program) = (show.place.clone(), show.program.clone());
                outcomes.push(Outcome::Stopped(place, program, trouble));
            }
        }
        outcomes
    }

    /// Gives a file an address. It is the same as the last time if the file is, too.
    fn show(
        &mut self,
        place: &Location,
        name: &str,
        found: &Found,
        context: &Context,
    ) -> Result<&mut Show> {
        let entry = &found.entry;
        let version = |entry: &Entry| (entry.size, entry.modified);
        let is_same = |show: &Show| show.place == *place && version(&show.entry) == version(entry);
        if let Some(index) = self.shows.iter().position(is_same) {
            return Ok(&mut self.shows[index]);
        }
        // Somebody may still play an older one.
        self.shows
            .retain(|show| show.place != *place || show.offered.readers() > 0);
        let service = match &self.service {
            Some(service) => service,
            None => {
                let context = context.clone();
                let service = Service::start(move || context.request_repaint())?;
                self.service.insert(service)
            }
        };
        let steady = Steady::new(place.clone(), entry, self.patience.breaks);
        let offered = service.offer(name, entry.size, Box::new(steady.opener()))?;
        self.shows.push(Show {
            place: place.clone(),
            entry: entry.clone(),
            offered,
            steady,
            program: found.program.clone(),
            waiting: None,
        });
        Ok(self.shows.last_mut().expect("there is at least this one"))
    }

    /// The files that somebody reads at the moment, out of those at such places.
    pub fn read_now(&self, is_there: impl Fn(&Location) -> bool) -> Vec<String> {
        let shows = self.shows.iter();
        let read = shows.filter(|show| show.offered.readers() > 0 && is_there(&show.place));
        read.map(|show| names::display(show.place.path.name().unwrap_or_default()).into_owned())
            .collect()
    }

    /// Lets go of a file system for good.
    pub fn forget(&mut self, fs: &Arc<dyn Vfs>) {
        self.wishes.retain(|wish| !Arc::ptr_eq(&wish.place.fs, fs));
        self.shows.retain(|show| !Arc::ptr_eq(&show.place.fs, fs));
    }

    /// The port at which the service listens, if it is there.
    pub fn port(&self) -> Option<u16> {
        self.service.as_ref().map(Service::port)
    }

    /// For tests: whether nothing happens in the background.
    pub fn is_idle(&self) -> bool {
        self.wishes.is_empty()
    }
}

/// Finds out whether a file can be played, and with what. Can take a while.
fn look(place: &Location, program: Program, programs: &dyn Provider) -> Result<Found> {
    let no = |reason: &str| Err(VfsError::new(ErrorKind::Unsupported, reason));
    let name = place.path.name().unwrap_or_default();
    let program = match program {
        Program::Registered(program) => Some(program),
        _ => {
            let mut offered = programs.offer(name, &|| false).programs.into_iter();
            offered.find(|program| program.is_usual)
        }
    };
    let Some(program) = program.filter(|program| program.takes_addresses) else {
        return no("the program does not take addresses");
    };
    let entry = place.fs.stat(&place.path)?;
    if place.file().is_some() && !entry.stored {
        // Players go to the end first, and everything before that would have to be unpacked.
        return no("it is packed");
    }
    if entry.kind.is_dir_like() || entry.size == 0 {
        return no("it is empty");
    }
    // Some servers can only read from the beginning.
    const END: u64 = 64 << 10;
    let start = entry.size.saturating_sub(END);
    let end = place.fs.open_read(&place.path, start)?;
    let len = io::copy(&mut end.take(END + 1), &mut io::sink())?;
    if start + len != entry.size {
        return no("the end is somewhere else");
    }
    Ok(Found { program, entry })
}
