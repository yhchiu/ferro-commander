//! Work that must not hold up the user interface.

use egui::Context;
use ferro_vfs::{Result, VfsError};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, TryRecvError, sync_channel},
};

/// Something that runs on another thread. Dropping it means that nobody is
/// interested in the result anymore; the work itself goes on until it notices.
pub struct Task<T> {
    result: Receiver<Result<T>>,
    wish: Arc<AtomicBool>,
}

/// Tells work whether somebody still waits for it.
pub struct Wish(Arc<AtomicBool>);

impl Wish {
    pub fn is_gone(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// Is set as soon as nobody waits for it anymore.
    pub fn stop(&self) -> &Arc<AtomicBool> {
        &self.0
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.wish.store(true, Ordering::Relaxed);
    }
}

impl<T: Send + 'static> Task<T> {
    pub fn start(context: &Context, work: impl FnOnce() -> Result<T> + Send + 'static) -> Self {
        Self::start_with(context, |_| work())
    }

    /// For work that ends early when nobody waits for it anymore. It counts as a part of what
    /// this thread does.
    pub fn start_with(
        context: &Context,
        work: impl FnOnce(&Wish) -> Result<T> + Send + 'static,
    ) -> Self {
        let (sender, receiver) = sync_channel(1);
        let wish = Arc::<AtomicBool>::default();
        let seen = Wish(wish.clone());
        let context = context.clone();
        let reason = ferro_memory::inherited();
        std::thread::spawn(move || {
            let _busy = ferro_memory::doing(reason);
            let result = work(&seen);
            // Fails if nobody waits anymore.
            let _ = sender.send(result);
            context.request_repaint();
        });
        Self {
            result: receiver,
            wish,
        }
    }

    /// The result, once, as soon as there is one.
    pub fn poll(&self) -> Option<Result<T>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            // The thread panicked. A plugin can do that.
            Err(TryRecvError::Disconnected) => Some(Err(VfsError::other("internal error"))),
        }
    }
}
