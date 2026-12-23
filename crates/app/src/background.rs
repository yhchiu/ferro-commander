//! Work that must not hold up the user interface.

use egui::Context;
use ferro_vfs::{Result, VfsError};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};

/// Something that runs on another thread. Dropping it means that nobody is
/// interested in the result anymore; the work itself goes on until it notices.
pub struct Task<T>(Receiver<Result<T>>);

impl<T: Send + 'static> Task<T> {
    pub fn start(context: &Context, work: impl FnOnce() -> Result<T> + Send + 'static) -> Self {
        let (sender, receiver) = sync_channel(1);
        let context = context.clone();
        std::thread::spawn(move || {
            let result = work();
            // Fails if nobody waits anymore.
            let _ = sender.send(result);
            context.request_repaint();
        });
        Self(receiver)
    }

    /// The result, once, as soon as there is one.
    pub fn poll(&self) -> Option<Result<T>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            // The thread panicked. A plugin can do that.
            Err(TryRecvError::Disconnected) => Some(Err(VfsError::other("internal error"))),
        }
    }
}
