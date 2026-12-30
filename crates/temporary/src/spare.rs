//! Files that go away when others need the room.

use std::{
    sync::{Arc, Mutex, PoisonError, Weak},
    time::{Duration, Instant},
};

/// Whoever used something a moment ago is likely to need it again.
const RECENT: Duration = Duration::from_secs(10);

/// Something that takes room for temporary files, but only saves time.
pub trait Spare: Send + Sync {
    /// When somebody used it for the last time. `None` if there is nothing, or somebody uses
    /// it right now.
    fn last_use(&self) -> Option<Instant>;

    /// Removes it, and says whether there was anything. Whoever calls this may need room for
    /// something else of the same owner, so it must never wait.
    fn give_up(&self) -> bool;
}

static ALL: Mutex<Vec<Weak<dyn Spare>>> = Mutex::new(Vec::new());

/// Lets others know that this can go away.
pub fn offer(spare: Weak<dyn Spare>) {
    let mut all = ALL.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|other| other.strong_count() > 0 && !other.ptr_eq(&spare));
    all.push(spare);
}

/// Removes what nobody has used for the longest time. Returns whether there was anything that
/// nobody needs at the moment.
pub fn make_room() -> bool {
    let all: Vec<Arc<dyn Spare>> = {
        let all = ALL.lock().unwrap_or_else(PoisonError::into_inner);
        all.iter().filter_map(Weak::upgrade).collect()
    };
    let mut unused: Vec<_> = all
        .iter()
        .filter_map(|spare| Some((spare.last_use()?, spare)))
        .filter(|(last_use, _)| last_use.elapsed() >= RECENT)
        .collect();
    unused.sort_by_key(|(last_use, _)| *last_use);
    unused.iter().any(|(_, spare)| spare.give_up())
}
