//! Everything that can go away is known to the whole process, so this is a test of its own.

use ferro_temporary::{Spare, make_room, offer};
use std::{
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

struct Kept {
    age: Option<u64>,
    is_gone: AtomicBool,
}

impl Spare for Kept {
    fn last_use(&self) -> Option<Instant> {
        let age = self.age.filter(|_| !self.is_gone.load(Relaxed))?;
        Instant::now().checked_sub(Duration::from_secs(age))
    }

    fn give_up(&self) -> bool {
        !self.is_gone.swap(true, Relaxed)
    }
}

#[test]
fn the_oldest_goes_first() {
    assert!(!make_room());
    let all = [Some(20), Some(40), None, Some(5), Some(30)].map(|age| {
        let kept = Arc::new(Kept {
            age,
            is_gone: AtomicBool::default(),
        });
        let spare: Weak<dyn Spare> = Arc::downgrade(&kept) as _;
        offer(spare.clone());
        offer(spare);
        kept
    });
    let mut gone = Vec::new();
    while make_room() {
        let is_new = |i: &usize| all[*i].is_gone.load(Relaxed) && !gone.contains(i);
        let new = (0..all.len()).find(is_new).unwrap();
        gone.push(new);
    }
    assert_eq!(
        gone,
        [1, 4, 0],
        "the others are in use, or were a moment ago"
    );
    drop(all);
    assert!(!make_room());
}
