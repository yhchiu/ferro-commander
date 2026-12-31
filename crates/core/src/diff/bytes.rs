//! Files of any size and kind, byte by byte at the same positions.

use crate::{
    Location,
    streams::{read_full, unless},
    sync::{Pair, Side},
};
use ferro_memory::{Doing, doing};
use ferro_vfs::{ErrorKind, VfsError};
use std::{
    ops::Range,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

const BLOCK: usize = 1 << 20;
/// So many equal bytes lie between two differences. With less it is one.
const GAP: u64 = 16;
/// Nobody goes through more of them.
const MOST: usize = 10_000;

/// Where two files differ, as far as they were compared.
#[derive(Debug, Clone, Default)]
pub struct Runs {
    pub runs: Vec<Range<u64>>,
    pub compared: u64,
    /// The size of the larger file.
    pub total: u64,
    pub over: bool,
    /// There were so many differences that the rest was not compared.
    pub is_cut: bool,
    pub error: Option<(Side, VfsError)>,
}

/// Compares two files in the background. Dropping it stops it.
pub struct Search {
    shared: Arc<Mutex<Runs>>,
    stop: Arc<AtomicBool>,
}

impl Search {
    /// The files have these sizes. `notify` is called when it is over.
    pub fn start(
        places: Pair<Location>,
        sizes: Pair<u64>,
        notify: impl Fn() + Send + 'static,
    ) -> Self {
        let total = sizes.left.max(sizes.right);
        let search = Self {
            shared: Arc::new(Mutex::new(Runs {
                total,
                ..Runs::default()
            })),
            stop: Arc::default(),
        };
        let (shared, stop) = (search.shared.clone(), search.stop.clone());
        std::thread::spawn(move || {
            let _busy = doing(Doing::Comparing);
            let result = compare(&places, &shared, &stop);
            let mut runs = lock(&shared);
            runs.error = result.err();
            runs.over = true;
            drop(runs);
            notify();
        });
        search
    }

    pub fn runs(&self) -> Runs {
        lock(&self.shared).clone()
    }

    pub fn is_over(&self) -> bool {
        lock(&self.shared).over
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn lock(shared: &Mutex<Runs>) -> MutexGuard<'_, Runs> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn compare(
    places: &Pair<Location>,
    shared: &Mutex<Runs>,
    stop: &AtomicBool,
) -> Result<(), (Side, VfsError)> {
    let open = |side: Side| {
        let place = &places[side];
        let stream = place.fs.open_read(&place.path, 0);
        stream.map_err(|error| (side, error))
    };
    let mut streams = [open(Side::Left)?, open(Side::Right)?];
    let mut blocks = [vec![0; BLOCK], vec![0; BLOCK]];
    let mut start = 0;
    let is_stopped = || stop.load(Ordering::Relaxed);
    while !is_stopped() {
        let mut counts = [0; 2];
        for (index, side) in Side::BOTH.into_iter().enumerate() {
            let block = &mut blocks[index];
            match read_full(&mut streams[index], block, &mut unless(is_stopped)) {
                Ok(count) => counts[index] = count,
                Err(error) if error.kind == ErrorKind::Cancelled && is_stopped() => return Ok(()),
                Err(error) => return Err((side, error)),
            }
        }
        let common = counts[0].min(counts[1]);
        let found = differences(&blocks[0][..common], &blocks[1][..common]);
        let mut runs = lock(shared);
        for run in found {
            add(
                &mut runs.runs,
                start + run.start as u64..start + run.end as u64,
            );
        }
        start += common as u64;
        if counts[0] != counts[1] {
            let end = runs.total.max(start + counts[0].abs_diff(counts[1]) as u64);
            add(&mut runs.runs, start..end);
            (runs.total, runs.compared) = (end, end);
            return Ok(());
        }
        runs.compared = start;
        if common < BLOCK {
            runs.total = start;
            return Ok(());
        }
        if runs.runs.len() > MOST {
            runs.is_cut = true;
            return Ok(());
        }
    }
    Ok(())
}

fn add(runs: &mut Vec<Range<u64>>, run: Range<u64>) {
    match runs.last_mut() {
        Some(last) if run.start < last.end + GAP => last.end = run.end,
        _ => runs.push(run),
    }
}

/// Runs of bytes that are different. Many bytes are looked at together, because most of
/// them are the same.
fn differences(left: &[u8], right: &[u8]) -> Vec<Range<usize>> {
    const STEP: usize = 4096;
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (index, (a, b)) in left.chunks(STEP).zip(right.chunks(STEP)).enumerate() {
        if a == b {
            continue;
        }
        let pairs = a.iter().zip(b).enumerate();
        for (offset, _) in pairs.filter(|(_, (a, b))| a != b) {
            let at = index * STEP + offset;
            match runs.last_mut() {
                Some(last) if at < last.end + GAP as usize => last.end = at + 1,
                _ => runs.push(at..at + 1),
            }
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::{ErrorKind, LocalFs};
    use std::{fs, path::Path, sync::mpsc};

    fn search(folder: &Path, left: &[u8], right: &[u8]) -> Runs {
        let write = |name: &str, data: &[u8]| {
            let path = folder.join(name);
            fs::write(&path, data).unwrap();
            Location::new(Arc::new(LocalFs), LocalFs::from_native(&path))
        };
        let places = Pair {
            left: write("left", left),
            right: write("right", right),
        };
        let sizes = Pair {
            left: left.len() as u64,
            right: right.len() as u64,
        };
        compare_all(places, sizes)
    }

    fn compare_all(places: Pair<Location>, sizes: Pair<u64>) -> Runs {
        let (over, wait) = mpsc::channel();
        let search = Search::start(places, sizes, move || over.send(()).unwrap());
        wait.recv().unwrap();
        assert!(search.is_over());
        search.runs()
    }

    #[test]
    fn runs_of_different_bytes_are_found() {
        let folder = tempfile::tempdir().unwrap();
        let left = vec![0; 3 * BLOCK + 100];
        let mut right = left.clone();
        assert_eq!(search(folder.path(), &left, &right).runs, []);
        for at in [0, 10, 40, BLOCK - 1, BLOCK, 2 * BLOCK + 5, 3 * BLOCK + 99] {
            right[at] = 1;
        }
        let block = BLOCK as u64;
        let found = search(folder.path(), &left, &right);
        let expected = [
            0..11,
            40..41,
            block - 1..block + 1,
            2 * block + 5..2 * block + 6,
            3 * block + 99..3 * block + 100,
        ];
        assert_eq!(found.runs, expected);
        assert_eq!(
            (found.compared, found.total),
            (3 * block + 100, 3 * block + 100)
        );
        assert!(!found.is_cut && found.error.is_none());
    }

    #[test]
    fn the_rest_of_the_longer_file_is_a_difference() {
        let folder = tempfile::tempdir().unwrap();
        let long = vec![7; BLOCK + 50];
        let of = |left: &[u8], right: &[u8]| search(folder.path(), left, right).runs;
        let block = BLOCK as u64;
        assert_eq!(
            of(&long, &long[..BLOCK]),
            [Range {
                start: block,
                end: block + 50
            }]
        );
        assert_eq!(
            of(&long[..5], &long),
            [Range {
                start: 5,
                end: block + 50
            }]
        );
        assert_eq!(of(b"", b"abc"), [Range { start: 0, end: 3 }]);
        assert_eq!(of(b"ab", b"abc"), [Range { start: 2, end: 3 }]);
        assert_eq!(of(b"", b""), []);
    }

    #[test]
    fn too_many_differences_end_the_search() {
        let folder = tempfile::tempdir().unwrap();
        let left = vec![0; 3 * BLOCK];
        let right: Vec<_> = (0..left.len()).map(|at| u8::from(at % 50 == 0)).collect();
        let found = search(folder.path(), &left, &right);
        assert!(found.is_cut && found.over);
        assert_eq!(
            (found.compared, found.total),
            (BLOCK as u64, 3 * BLOCK as u64)
        );
    }

    #[test]
    fn a_file_that_cannot_be_read_is_named() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| {
            let path = LocalFs::from_native(&folder.path().join(name));
            Location::new(Arc::new(LocalFs), path)
        };
        fs::write(folder.path().join("left"), "x").unwrap();
        let places = Pair {
            left: path("left"),
            right: path("nothing"),
        };
        let (side, error) = compare_all(places, Pair::default()).error.unwrap();
        assert_eq!((side, error.kind), (Side::Right, ErrorKind::NotFound));
    }
}
