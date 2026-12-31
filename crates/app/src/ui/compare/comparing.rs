//! A comparison of two texts that goes on while the user sees what it has found so far.

use crate::background::{Task, Wish};
use egui::Context;
use ferro_core::{
    diff::{Options, Part, Texts, Wanted, compare},
    sync::Pair,
};
use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

/// Most comparisons are done before this. Nobody has to see half of one.
const SOON: Duration = Duration::from_millis(500);
/// After this, the rest is only compared line by line.
const LIMIT: Duration = Duration::from_secs(20);

pub struct Comparing {
    task: Task<()>,
    shared: Arc<Shared>,
    options: Options,
    since: Instant,
    is_shown: bool,
}

#[derive(Default)]
struct Shared {
    /// What was found and nobody has seen yet.
    parts: Mutex<Vec<Part>>,
    is_enough: AtomicBool,
}

impl Comparing {
    pub fn start(context: &Context, texts: &Texts, options: Options) -> Self {
        let shared = Arc::<Shared>::default();
        let (ours, lines, owned) = (shared.clone(), texts.share(), context.clone());
        let work = move |wish: &Wish| {
            let start = Instant::now();
            compare(&lines, options, &mut |part| {
                if part.until != Pair::default() {
                    let mut parts = ours.parts.lock().unwrap_or_else(PoisonError::into_inner);
                    parts.push(part);
                    owned.request_repaint();
                }
                if wish.is_gone() {
                    Wanted::Nothing
                } else if ours.is_enough.load(Relaxed) || start.elapsed() > LIMIT {
                    Wanted::Rough
                } else {
                    Wanted::More
                }
            });
            Ok(())
        };
        context.request_repaint_after(SOON);
        Self {
            task: Task::start_with(context, work),
            shared,
            options,
            since: Instant::now(),
            is_shown: false,
        }
    }

    /// Gives the texts what was found. Before anything takes long, they stay as they are.
    /// Returns whether that is all.
    pub fn poll(&mut self, texts: &mut Texts) -> bool {
        // In this order, nothing is missing at the end.
        let is_over = self.task.poll().is_some();
        if !self.is_shown {
            if !is_over && self.since.elapsed() < SOON {
                return false;
            }
            texts.start_again(self.options);
            self.is_shown = true;
        }
        let mut parts = self.shared.parts.lock();
        let parts = parts.as_mut().map(|parts| std::mem::take(&mut **parts));
        for part in parts.unwrap_or_default() {
            texts.add(part);
        }
        if is_over {
            texts.give_up();
        }
        is_over
    }

    /// Waits as long as the user would not notice it. Returns whether that is all.
    pub fn wait(&mut self, texts: &mut Texts, wish: &Wish) -> bool {
        while !self.poll(texts) {
            if self.is_shown || wish.is_gone() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }

    /// Whether the texts have the results by now.
    pub fn is_shown(&self) -> bool {
        self.is_shown
    }

    /// The user does not want to wait any longer.
    pub fn hurry(&self) {
        self.shared.is_enough.store(true, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_core::diff::to_lines;

    /// Lines in no order, of which there are only few different ones. They take long.
    fn mixed(count: usize, kinds: u64, seed: u64) -> String {
        let mut state = seed;
        let lines = (0..count).map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            format!("{}\n", (state >> 33) % kinds)
        });
        lines.collect()
    }

    fn wait(what: &str, mut is_so: impl FnMut() -> bool) {
        let start = Instant::now();
        while !is_so() {
            assert!(start.elapsed().as_secs() < 60, "waited too long for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_long_comparison_ends_when_nobody_waits_for_it() {
        let context = Context::default();
        let texts = Pair::new(mixed(2_000_000, 40, 3), mixed(2_000_000, 50, 4));
        let lines = Pair::new(to_lines(&texts.left), to_lines(&texts.right));
        let mut texts = Texts::uncompared(lines, Options::default());
        let lines = texts.share();
        let start = || Comparing::start(&context, &Texts::clone(&texts), Options::default());
        // The one here, the one of the texts and the one of the work.
        let comparing = start();
        assert_eq!(Arc::strong_count(&lines), 3);
        drop(comparing);
        wait("the end of the work", || Arc::strong_count(&lines) == 2);

        let mut comparing = start();
        wait("the first results", || {
            comparing.poll(&mut texts);
            texts.progress() > 0.0
        });
        assert!(comparing.is_shown() && !texts.is_complete());
        comparing.hurry();
        wait("the rest", || comparing.poll(&mut texts));
        assert!(texts.is_complete() && texts.is_rough());
    }
}
