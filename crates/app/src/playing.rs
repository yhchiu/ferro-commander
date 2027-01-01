//! Films and music on servers that other programs play without a copy.
//!
//! The programs get an address of this computer, and read from there whatever they need, see
//! ADR 0013. All of this is only there if the user wants it.

mod subtitles;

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
    subtitles: Vec<Entry>,
    since: Instant,
    looking: Task<Found>,
}

/// What is known about it then.
struct Found {
    program: Registered,
    entry: Entry,
}

/// A file with an address, which is there until the program ends. The player may come back.
struct Given {
    place: Location,
    entry: Entry,
    offered: Offered,
    steady: Steady,
}

struct Show {
    film: Given,
    subtitles: Vec<Given>,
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
    /// Plays a file with a program. `folder` are the files next to it, as far as they are
    /// known. Returns whether that is possible, as far as it is known now. Everything else is
    /// in [`Playing::poll`].
    pub fn start<'a>(
        &mut self,
        place: &Location,
        program: &Program,
        folder: impl Iterator<Item = &'a Entry>,
        programs: &Arc<dyn Provider>,
        context: &Context,
    ) -> bool {
        let is_chosen = matches!(program, Program::Usual | Program::Registered(_));
        let name = place.path.name().unwrap_or_default();
        if !is_chosen || !is_playable(name) {
            return false;
        }
        let is_known = |wish: &Wish| wish.place == *place && wish.program == *program;
        if !self.wishes.iter().any(is_known) {
            let (at, by, programs) = (place.clone(), program.clone(), programs.clone());
            self.wishes.push(Wish {
                place: place.clone(),
                program: program.clone(),
                subtitles: subtitles::find(name, folder),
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
            let show = match self.show(&wish, &found, context) {
                Ok(show) => show,
                Err(error) => {
                    log::warn!("films cannot be played from servers: {error}");
                    outcomes.push(Outcome::Copy(wish.place, wish.program));
                    continue;
                }
            };
            let film = &show.film.offered;
            let subtitles = show.subtitles.iter();
            let subtitles: Vec<_> = subtitles
                .map(|given| given.offered.address().to_owned())
                .collect();
            match programs.play(&found.program, film.address(), &subtitles) {
                Ok(()) => {
                    show.waiting = Some((Instant::now(), film.asked()));
                    show.program = found.program;
                }
                Err(error) => outcomes.push(Outcome::Unstarted(found.program, error)),
            }
        }
        for show in &mut self.shows {
            let film = &show.film;
            let asked = film.offered.asked();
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
            if let Some(error) = film.offered.take_failure() {
                trouble = Some(match film.steady.has_changed() {
                    true => Trouble::Changed,
                    false => Trouble::Failed(error),
                });
            }
            if let Some(trouble) = trouble {
                let (place, program) = (film.place.clone(), show.program.clone());
                outcomes.push(Outcome::Stopped(place, program, trouble));
            }
        }
        outcomes
    }

    /// Gives a film and its subtitles addresses.
    fn show(&mut self, wish: &Wish, found: &Found, context: &Context) -> Result<&mut Show> {
        let service = match &self.service {
            Some(service) => service,
            None => {
                let context = context.clone();
                let service = Service::start(move || context.request_repaint())?;
                self.service.insert(service)
            }
        };
        let give = |place: &Location, entry: &Entry| -> Result<Given> {
            let name = names::display(place.path.name().unwrap_or_default());
            let steady = Steady::new(place.clone(), entry, self.patience.breaks);
            Ok(Given {
                offered: service.offer(&name, entry.size, Box::new(steady.opener()))?,
                place: place.clone(),
                entry: entry.clone(),
                steady,
            })
        };
        let mut shows = self.shows.iter();
        let index = match shows.position(|show| show.film.is(&wish.place, &found.entry)) {
            Some(index) => index,
            None => {
                // Somebody may still play an older one.
                let is_needed = |film: &Given| film.place != wish.place || film.is_read();
                let film = give(&wish.place, &found.entry)?;
                self.shows.retain(|show| is_needed(&show.film));
                self.shows.push(Show {
                    film,
                    subtitles: Vec::new(),
                    program: found.program.clone(),
                    waiting: None,
                });
                self.shows.len() - 1
            }
        };
        let show = &mut self.shows[index];
        if wish.subtitles.is_empty() {
            // Maybe nobody knows the folder any longer.
            return Ok(show);
        }
        let mut before = std::mem::take(&mut show.subtitles);
        for entry in &wish.subtitles {
            let folder = wish.place.path.parent().unwrap_or_default();
            let place = Location::new(wish.place.fs.clone(), folder.child(&entry.name));
            let known = before.iter().position(|given| given.is(&place, entry));
            show.subtitles.push(match known {
                Some(index) => before.swap_remove(index),
                None => give(&place, entry)?,
            });
        }
        Ok(show)
    }

    /// The films that somebody reads at the moment, out of those at such places.
    pub fn read_now(&self, is_there: impl Fn(&Location) -> bool) -> Vec<String> {
        let films = self.shows.iter().map(|show| &show.film);
        let read = films.filter(|film| film.is_read() && is_there(&film.place));
        read.map(|film| names::display(film.place.path.name().unwrap_or_default()).into_owned())
            .collect()
    }

    /// Lets go of a file system for good.
    pub fn forget(&mut self, fs: &Arc<dyn Vfs>) {
        self.wishes.retain(|wish| !Arc::ptr_eq(&wish.place.fs, fs));
        self.shows
            .retain(|show| !Arc::ptr_eq(&show.film.place.fs, fs));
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

impl Given {
    /// Whether this is such a file, and nobody has changed it since then.
    fn is(&self, place: &Location, entry: &Entry) -> bool {
        let version = |entry: &Entry| (entry.size, entry.modified);
        self.place == *place && version(&self.entry) == version(entry)
    }

    fn is_read(&self) -> bool {
        self.offered.readers() > 0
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
