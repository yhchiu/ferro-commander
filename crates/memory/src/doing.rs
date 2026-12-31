use std::{
    cell::Cell,
    marker::PhantomData,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

/// What can need much memory.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    /// None of these.
    Something,
    Viewing,
    Pictures,
    Editing,
    Comparing,
    Searching,
    /// Opens an archive.
    Archives,
    /// Makes or changes an archive.
    Packing,
    /// Copies files and the like.
    Files,
}

impl Doing {
    /// Those that take long and need much come first.
    pub const ALL: [Doing; 9] = [
        Doing::Packing,
        Doing::Archives,
        Doing::Comparing,
        Doing::Pictures,
        Doing::Searching,
        Doing::Files,
        Doing::Editing,
        Doing::Viewing,
        Doing::Something,
    ];
}

thread_local! {
    static HERE: Cell<Doing> = const { Cell::new(Doing::Something) };
}

/// How many threads do it, by [`Doing`].
static BUSY: [AtomicU32; Doing::ALL.len()] = [const { AtomicU32::new(0) }; Doing::ALL.len()];

/// Ends what [`doing`] has begun.
#[must_use]
pub struct Busy {
    before: Doing,
    now: Doing,
    /// Belongs to its thread.
    _here: PhantomData<*const ()>,
}

/// Says what this thread does from now on. While it does something else in between, that is
/// what counts.
pub fn doing(now: Doing) -> Busy {
    BUSY[now as usize].fetch_add(1, Relaxed);
    Busy {
        before: set(now),
        now,
        _here: PhantomData,
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY[self.now as usize].fetch_sub(1, Relaxed);
        set(self.before);
    }
}

/// Returns what it was before.
fn set(now: Doing) -> Doing {
    // Fails when the thread is ending.
    HERE.try_with(|here| here.replace(now))
        .unwrap_or(Doing::Something)
}

/// What this thread does, for one that it starts.
pub fn inherited() -> Doing {
    HERE.try_with(Cell::get).unwrap_or(Doing::Something)
}

/// What this thread does, or what others do if it does nothing that is known. Those of
/// libraries say nothing about it. Depending on the system, this can need some bytes of
/// memory when a thread does it for the first time.
pub fn likely() -> Doing {
    match inherited() {
        Doing::Something => {
            let mut all = Doing::ALL.into_iter();
            all.find(|doing| BUSY[*doing as usize].load(Relaxed) > 0)
                .unwrap_or(Doing::Something)
        }
        known => known,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whoever_says_nothing_works_for_others() {
        assert_eq!(likely(), Doing::Something);
        let viewing = doing(Doing::Viewing);
        let opening = doing(Doing::Archives);
        assert_eq!((inherited(), likely()), (Doing::Archives, Doing::Archives));
        drop(opening);
        assert_eq!(inherited(), Doing::Viewing);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                assert_eq!((inherited(), likely()), (Doing::Something, Doing::Viewing));
                let _packing = doing(Doing::Packing);
                scope.spawn(|| assert_eq!(likely(), Doing::Packing)).join()
            });
        });
        assert_eq!(likely(), Doing::Viewing);
        drop(viewing);
        assert_eq!(likely(), Doing::Something);
        for (index, doing) in Doing::ALL.into_iter().enumerate() {
            assert!(!Doing::ALL[..index].contains(&doing));
        }
    }
}
