//! Work that must not hold up the user interface.

use egui::Context;
use ferro_vfs::{Result, VfsError};
use std::sync::{
    Arc, Weak,
    mpsc::{Receiver, TryRecvError, sync_channel},
};

/// Something that runs on another thread. Dropping it means that nobody is
/// interested in the result anymore; the work itself goes on until it notices.
pub struct Task<T> {
    result: Receiver<Result<T>>,
    _wish: Arc<()>,
}

/// Tells work whether somebody still waits for it.
pub struct Wish(Weak<()>);

impl Wish {
    pub fn is_gone(&self) -> bool {
        self.0.strong_count() == 0
    }
}

impl<T: Send + 'static> Task<T> {
    pub fn start(context: &Context, work: impl FnOnce() -> Result<T> + Send + 'static) -> Self {
        Self::start_with(context, |_| work())
    }

    /// For work that ends early when nobody waits for it anymore.
    pub fn start_with(
        context: &Context,
        work: impl FnOnce(&Wish) -> Result<T> + Send + 'static,
    ) -> Self {
        let (sender, receiver) = sync_channel(1);
        let wish = Arc::new(());
        let seen = Wish(Arc::downgrade(&wish));
        let context = context.clone();
        std::thread::spawn(move || {
            let result = work(&seen);
            // Fails if nobody waits anymore.
            let _ = sender.send(result);
            context.request_repaint();
        });
        Self {
            result: receiver,
            _wish: wish,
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
