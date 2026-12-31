//! Memory for all pictures that are read at the same time.
//!
//! A picture of 20 000 × 20 000 pixels needs 1.2 GB, even if its file is small. So everybody
//! who reads one says first how much that takes, and waits until there is as much.

use std::sync::{
    Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError,
    atomic::{AtomicU8, Ordering::Relaxed},
};
use std::time::Duration;

/// A program with 32 bits has 2 GB for everything.
const MOST: u64 = match cfg!(target_pointer_width = "32") {
    true => 256 << 20,
    false => 1 << 30,
};
/// Pictures that nobody looks at yet are not worth more.
pub const AHEAD: u64 = 128 << 20;
/// How often those who wait look whether somebody still needs the picture.
const PAUSE: Duration = Duration::from_millis(50);

/// Who waits longer for less important pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Rank {
    /// The one that may be looked at next.
    Ahead,
    Small,
    /// The user looks at its place.
    Shown,
}

/// How important a picture is, which can change while it waits.
#[derive(Debug, Clone)]
pub struct Urgency(Arc<AtomicU8>);

impl Urgency {
    pub fn new(rank: Rank) -> Self {
        Self(Arc::new(AtomicU8::new(rank as u8)))
    }

    pub fn is(&self, rank: Rank) -> bool {
        self.number() == rank as u8
    }

    fn number(&self) -> u8 {
        self.0.load(Relaxed)
    }

    /// From now on, the user looks at it. It is seen soon by those who wait.
    pub fn raise(&self) {
        self.0.store(Rank::Shown as u8, Relaxed);
    }
}

pub struct Room {
    limit: u64,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    used: u64,
    waiting: Vec<(Urgency, u64)>,
    /// The number of the next one who waits.
    next: u64,
}

impl State {
    /// Whether nobody else comes before this one.
    fn is_first(&self, urgency: &Urgency, number: u64) -> bool {
        let rank = urgency.number();
        let is_before = |(other, theirs): &(Urgency, u64)| {
            let other = other.number();
            other > rank || other == rank && *theirs < number
        };
        !self.waiting.iter().any(is_before)
    }
}

/// Nobody wants the picture anymore.
#[derive(Debug, PartialEq, Eq)]
pub struct Gone;

/// Room that somebody has until this is dropped.
pub struct Taken {
    room: &'static Room,
    bytes: u64,
}

impl Taken {
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Takes more if it is free. Nobody may wait while they have some, because others could
    /// wait for that.
    pub fn grow(&mut self, bytes: u64) -> bool {
        let mut state = self.room.state();
        let is_free = state.used - self.bytes + bytes <= self.room.limit;
        if is_free {
            state.used = state.used - self.bytes + bytes;
            self.bytes = bytes;
        }
        is_free
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        self.room.state().used -= self.bytes;
        self.room.changed.notify_all();
    }
}

impl Room {
    pub const fn new(limit: u64) -> Self {
        Self {
            limit,
            state: Mutex::new(State {
                used: 0,
                waiting: Vec::new(),
                next: 0,
            }),
            changed: Condvar::new(),
        }
    }

    pub fn limit(&self) -> u64 {
        self.limit
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub fn used(&self) -> u64 {
        self.state().used
    }

    #[cfg(test)]
    pub fn is_waited_for(&self) -> bool {
        !self.state().waiting.is_empty()
    }

    /// Takes room if it is there and nobody who is as important waits for some.
    pub fn take_now(&'static self, bytes: u64, urgency: &Urgency) -> Option<Taken> {
        let mut state = self.state();
        let is_free = state.used + bytes <= self.limit && state.is_first(urgency, u64::MAX);
        is_free.then(|| {
            state.used += bytes;
            Taken { room: self, bytes }
        })
    }

    /// Waits for room. Must not be called for more than the limit, and `is_gone` must not ask
    /// for the room.
    pub fn take(
        &'static self,
        bytes: u64,
        urgency: &Urgency,
        is_gone: &dyn Fn() -> bool,
    ) -> Result<Taken, Gone> {
        debug_assert!(bytes <= self.limit);
        let mut state = self.state();
        let number = state.next;
        state.next += 1;
        state.waiting.push((urgency.clone(), number));
        let taken = loop {
            if is_gone() {
                break Err(Gone);
            }
            if state.used + bytes <= self.limit && state.is_first(urgency, number) {
                state.used += bytes;
                break Ok(Taken { room: self, bytes });
            }
            let waited = self.changed.wait_timeout(state, PAUSE);
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        };
        state.waiting.retain(|(_, other)| *other != number);
        drop(state);
        // There can be room for the next one as well.
        self.changed.notify_all();
        taken
    }
}

/// The room of the program: a quarter of the memory of the computer, but not too much.
pub fn room() -> &'static Room {
    static ROOM: LazyLock<Room> = LazyLock::new(|| {
        let quarter = of_computer().map_or(MOST, |memory| memory / 4);
        // Even the smallest computer can show the picture of a camera.
        Room::new(quarter.clamp(MOST / 8, MOST))
    });
    &ROOM
}

/// How much memory the computer has.
#[cfg(unix)]
fn of_computer() -> Option<u64> {
    // SAFETY: only asks for numbers.
    let (pages, size) = unsafe {
        (
            libc::sysconf(libc::_SC_PHYS_PAGES),
            libc::sysconf(libc::_SC_PAGESIZE),
        )
    };
    let number = |number: libc::c_long| u64::try_from(number).ok().filter(|&number| number > 0);
    number(pages)?.checked_mul(number(size)?)
}

#[cfg(windows)]
fn of_computer() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure knows its size.
    let is_known = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
    is_known.then_some(status.ullTotalPhys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{atomic::AtomicBool, mpsc::channel},
        thread,
        time::Instant,
    };

    fn room(limit: u64) -> &'static Room {
        Box::leak(Box::new(Room::new(limit)))
    }

    fn wait(what: &str, mut is_so: impl FnMut() -> bool) {
        let start = Instant::now();
        while !is_so() {
            assert!(start.elapsed().as_secs() < 30, "waited too long for {what}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn important_pictures_come_first() {
        let room = room(100);
        let small = Urgency::new(Rank::Small);
        let first = room.take_now(60, &small).unwrap();
        assert!(room.take_now(50, &small).is_none());
        let (sender, receiver) = channel();
        let raised = Urgency::new(Rank::Ahead);
        let waiting = [
            ("ahead", 100, Urgency::new(Rank::Ahead)),
            ("small", 100, small.clone()),
            ("later", 100, small.clone()),
            ("raised", 100, raised.clone()),
            ("shown", 100, Urgency::new(Rank::Shown)),
        ];
        for (index, (name, bytes, urgency)) in waiting.into_iter().enumerate() {
            let sender = sender.clone();
            thread::spawn(move || {
                let _taken = room.take(bytes, &urgency, &|| false).unwrap();
                sender.send(name).unwrap();
            });
            // In this order.
            wait("the others", || room.state().waiting.len() == index + 1);
        }
        // There would be room, but others came before.
        assert!(room.take_now(10, &small).is_none());
        let shown = room.take_now(10, &Urgency::new(Rank::Shown));
        assert!(shown.is_none(), "one like this waits already");
        raised.raise();
        drop(first);
        let order: Vec<_> = receiver.iter().take(5).collect();
        assert_eq!(order, ["raised", "shown", "small", "later", "ahead"]);
        wait("the last one", || room.state().used == 0);
        assert!(room.state().waiting.is_empty());
    }

    #[test]
    fn whoever_leaves_does_not_hold_up_the_others() {
        let room = room(100);
        let urgency = Urgency::new(Rank::Shown);
        let first = room.take_now(100, &urgency).unwrap();
        let is_gone = Arc::new(AtomicBool::new(false));
        let (theirs, seen) = (urgency.clone(), is_gone.clone());
        let leaving = thread::spawn(move || room.take(90, &theirs, &|| seen.load(Relaxed)).err());
        wait("the first one", || room.state().waiting.len() == 1);
        let theirs = urgency.clone();
        let next = thread::spawn(move || room.take(80, &theirs, &|| false).unwrap().bytes());
        wait("the second one", || room.state().waiting.len() == 2);
        is_gone.store(true, Relaxed);
        assert_eq!(leaving.join().unwrap(), Some(Gone));
        drop(first);
        assert_eq!(next.join().unwrap(), 80);
        assert_eq!(room.state().used, 0);
    }

    #[test]
    fn a_picture_that_fails_gives_its_room_back() {
        let room = room(100);
        let urgency = Urgency::new(Rank::Small);
        let taken = room.take_now(100, &urgency).unwrap();
        let broken = thread::spawn(move || {
            let _taken = taken;
            panic!("no picture");
        });
        assert!(broken.join().is_err());
        let mut taken = room.take_now(70, &urgency).unwrap();
        let other = room.take_now(20, &urgency).unwrap();
        assert!(!taken.grow(90) && taken.bytes() == 70);
        drop(other);
        assert!(taken.grow(90) && taken.grow(40));
        assert_eq!(room.state().used, 40);
    }

    #[test]
    fn there_is_room_on_this_computer() {
        let limit = super::room().limit();
        assert!((32 << 20..=1 << 30).contains(&limit), "{limit}");
        assert!(of_computer().is_some_and(|memory| memory > 64 << 20));
    }
}
