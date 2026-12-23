use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    time::{Duration, Instant},
};

/// How long something is worth keeping.
const LIFE: Duration = Duration::from_secs(3);

/// Something that was used a moment ago, such as an open file, and is likely to be
/// needed again. If not, it is dropped after a few seconds: nobody can remove a drive
/// with an open file.
pub struct Idle<T>(Arc<Mutex<Slot<T>>>);

struct Slot<T> {
    value: Option<(T, Instant)>,
    /// Whether a thread looks after it.
    is_watched: bool,
}

fn lock<T>(slot: &Mutex<Slot<T>>) -> MutexGuard<'_, Slot<T>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T: Send + 'static> Idle<T> {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Slot {
            value: None,
            is_watched: false,
        })))
    }

    /// Takes it if it is of use.
    pub fn take(&self, is_useful: impl FnOnce(&T) -> bool) -> Option<T> {
        let mut slot = lock(&self.0);
        let is_useful = slot.value.as_ref().is_some_and(|(it, _)| is_useful(it));
        slot.value.take_if(|_| is_useful).map(|(it, _)| it)
    }

    pub fn put(&self, value: T) {
        let mut slot = lock(&self.0);
        let old = slot.value.replace((value, Instant::now()));
        if !slot.is_watched {
            let watched = Arc::downgrade(&self.0);
            let thread = std::thread::Builder::new().name("idle".into());
            slot.is_watched = thread.spawn(move || watch(&watched)).is_ok();
        }
        drop(slot);
        // This may take a while.
        drop(old);
    }
}

fn watch<T>(watched: &Weak<Mutex<Slot<T>>>) {
    loop {
        std::thread::sleep(LIFE / 3);
        let Some(slot) = watched.upgrade() else {
            return;
        };
        let mut slot = lock(&slot);
        let old = slot.value.take_if(|(_, since)| since.elapsed() > LIFE);
        if slot.value.is_none() {
            slot.is_watched = false;
            drop(slot);
            drop(old);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn things_are_kept_for_a_while() {
        let idle = Idle::new();
        let thing = Arc::new(());
        idle.put(thing.clone());
        assert!(idle.take(|_| false).is_none());
        assert!(idle.take(|_| true).is_some());
        assert!(idle.take(|_| true).is_none());
        idle.put(thing.clone());
        assert_eq!(Arc::strong_count(&thing), 2);
        std::thread::sleep(LIFE * 2);
        assert_eq!(Arc::strong_count(&thing), 1);
        idle.put(thing.clone());
        drop(idle);
        assert_eq!(Arc::strong_count(&thing), 1);
    }
}
