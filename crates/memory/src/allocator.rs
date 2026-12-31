use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

/// Gets to know how many bytes there were no longer.
pub type Missing = unsafe extern "C" fn(bytes: u64);

static MISSING: OnceLock<Missing> = OnceLock::new();

/// Says who wants to know, once and for all. Not every request that fails ends the program:
/// some code asks for much and can do with less.
///
/// # Safety
/// `missing` must work as long as this library is loaded, on any thread, also while others
/// are in it. What it needs memory for has to come last: if there is none for that either,
/// the program ends in there.
pub unsafe fn watch(missing: Missing) {
    let _ = MISSING.set(missing);
}

/// The memory of the system. To be used with `#[global_allocator]`.
pub struct Watched;

/// Looks whether there was no memory.
#[inline]
fn seen(memory: *mut u8, size: usize) -> *mut u8 {
    if memory.is_null() {
        tell(size as u64);
    }
    memory
}

/// Says that there was no memory for so many bytes.
#[cold]
pub fn tell(bytes: u64) {
    static IS_TELLING: AtomicBool = AtomicBool::new(false);
    if let Some(missing) = MISSING.get()
        && !IS_TELLING.swap(true, Ordering::Acquire)
    {
        // SAFETY: promised by whoever called `watch`.
        unsafe { missing(bytes) }
        IS_TELLING.store(false, Ordering::Release);
    }
}

// SAFETY: the system does the work, and what this does about errors needs no memory.
unsafe impl GlobalAlloc for Watched {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: promised by the caller, as in the functions below.
        seen(unsafe { System.alloc(layout) }, layout.size())
    }

    #[inline]
    unsafe fn dealloc(&self, memory: *mut u8, layout: Layout) {
        // SAFETY: as above.
        unsafe { System.dealloc(memory, layout) }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as above.
        seen(unsafe { System.alloc_zeroed(layout) }, layout.size())
    }

    #[inline]
    unsafe fn realloc(&self, memory: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: as above.
        seen(unsafe { System.realloc(memory, layout, size) }, size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        hint::black_box,
        sync::atomic::{AtomicU64, Ordering::Relaxed},
        time::{Duration, Instant},
    };

    #[global_allocator]
    static MEMORY: Watched = Watched;

    static LAST: AtomicU64 = AtomicU64::new(0);

    unsafe extern "C" fn missing(bytes: u64) {
        LAST.store(bytes, Relaxed);
        // Nobody needs to know that there is no memory for telling it.
        let _ = Vec::<u8>::new().try_reserve(TOO_MUCH - 1);
    }

    /// More than there can be.
    const TOO_MUCH: usize = isize::MAX as usize - 4096;

    #[test]
    fn requests_that_fail_are_told() {
        // SAFETY: this only stores a number.
        unsafe { watch(missing) };
        let mut data = Vec::<u8>::new();
        assert!(data.try_reserve_exact(TOO_MUCH).is_err());
        assert_eq!(LAST.swap(0, Relaxed), TOO_MUCH as u64);
        data.push(1);
        assert!(data.try_reserve_exact(TOO_MUCH - 7).is_err());
        assert_eq!(LAST.swap(0, Relaxed), TOO_MUCH as u64 - 6);
        assert_eq!(data, [1]);

        let data = vec![0_u8; 10 << 20];
        assert!(data.iter().all(|byte| *byte == 0) && LAST.load(Relaxed) == 0);
    }

    /// To be run alone, and not in a debug build.
    #[test]
    #[ignore = "takes long"]
    fn it_costs_nothing() {
        fn time(memory: &impl GlobalAlloc) -> Duration {
            let start = Instant::now();
            for index in 0..20_000_000 {
                let layout = Layout::from_size_align(black_box(16 + index % 64), 8).unwrap();
                // SAFETY: there are some bytes, and nobody else has them.
                unsafe { memory.dealloc(black_box(memory.alloc(layout)), layout) };
            }
            start.elapsed()
        }
        let mut best = [Duration::MAX; 2];
        for _ in 0..5 {
            best = [best[0].min(time(&System)), best[1].min(time(&Watched))];
        }
        println!("{best:?}");
        assert!(best[1] < best[0].mul_f32(1.1), "{best:?}");
    }
}
