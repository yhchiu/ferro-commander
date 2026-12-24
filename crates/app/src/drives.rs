//! The drives in the sidebar.

use crate::background::Task;
use egui::Context;
use ferro_vfs::{LocalFs, Result, Space, VPath, Vfs, VfsError};
use ferro_volumes::{Volume, Volumes};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// The drives of the computer. Tests replace them.
pub trait Provider: Send + Sync {
    fn list(&self) -> Vec<Volume>;
    fn mount(&self, id: &str) -> Result<PathBuf>;
    fn unlock(&self, id: &str, password: &str) -> Result<PathBuf>;
    fn unmount(&self, id: &str) -> Result<()>;
    fn eject(&self, id: &str) -> Result<()>;
}

impl Provider for Volumes {
    fn list(&self) -> Vec<Volume> {
        self.list()
    }

    fn mount(&self, id: &str) -> Result<PathBuf> {
        self.mount(id)
    }

    fn unlock(&self, id: &str, password: &str) -> Result<PathBuf> {
        self.unlock(id, password)
    }

    fn unmount(&self, id: &str) -> Result<()> {
        self.unmount(id)
    }

    fn eject(&self, id: &str) -> Result<()> {
        self.eject(id)
    }
}

/// Tells that the list of drives may be outdated.
#[derive(Clone)]
pub struct Notify {
    context: Context,
    outdated: Arc<AtomicBool>,
}

impl Notify {
    pub fn call(&self) {
        self.outdated.store(true, Ordering::Release);
        self.context.request_repaint();
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Drive {
    pub volume: Volume,
    pub path: Option<VPath>,
    pub space: Option<Space>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    /// Mount, and open it in the active pane.
    Open,
    /// The same with a password.
    Unlock,
    /// This also locks it.
    Unmount,
    Eject,
}

/// A wish that came true or not.
pub struct Outcome {
    pub drive: Drive,
    pub wish: Wish,
    pub result: Result<Option<VPath>, VfsError>,
}

pub struct Drives {
    provider: Arc<dyn Provider>,
    notify: Notify,
    pub list: Vec<Drive>,
    loading: Option<Task<Vec<Drive>>>,
    working: Vec<(Drive, Wish, Task<Option<VPath>>)>,
}

impl Drives {
    pub fn new(context: &Context, provider: impl FnOnce(Notify) -> Arc<dyn Provider>) -> Self {
        let notify = Notify {
            context: context.clone(),
            outdated: Arc::new(AtomicBool::new(true)),
        };
        Self {
            provider: provider(notify.clone()),
            notify,
            list: Vec::new(),
            loading: None,
            working: Vec::new(),
        }
    }

    pub fn of_this_computer(notify: Notify) -> Arc<dyn Provider> {
        Arc::new(Volumes::new(move || notify.call()))
    }

    /// Asks for a new list, for example because files were deleted.
    pub fn refresh(&self) {
        self.notify.call();
    }

    pub fn is_busy(&self, id: &str) -> bool {
        self.working.iter().any(|(drive, ..)| drive.volume.id == id)
    }

    /// Only [`Wish::Unlock`] needs a password.
    pub fn start(&mut self, drive: &Drive, wish: Wish, password: String, context: &Context) {
        if self.is_busy(&drive.volume.id) {
            return;
        }
        let provider = self.provider.clone();
        let id = drive.volume.id.clone();
        let task = Task::start(context, move || {
            let place = match wish {
                Wish::Open => provider.mount(&id)?,
                Wish::Unlock => provider.unlock(&id, &password)?,
                Wish::Unmount => return provider.unmount(&id).map(|()| None),
                Wish::Eject => return provider.eject(&id).map(|()| None),
            };
            Ok(Some(LocalFs::from_native(&place)))
        });
        self.working.push((drive.clone(), wish, task));
    }

    /// Brings the list up to date and returns what was finished.
    pub fn poll(&mut self, context: &Context) -> Vec<Outcome> {
        if let Some(Ok(list)) = self.loading.as_ref().and_then(Task::poll) {
            self.loading = None;
            self.list = list;
        }
        // One stick causes many events, and the answer to one of them may miss
        // the last.
        if self.loading.is_none() && self.notify.outdated.swap(false, Ordering::AcqRel) {
            let provider = self.provider.clone();
            self.loading = Some(Task::start(context, move || {
                std::thread::sleep(Duration::from_millis(50));
                Ok(provider.list().into_iter().map(describe).collect())
            }));
        }
        let mut outcomes = Vec::new();
        self.working.retain(|(drive, wish, task)| {
            let Some(result) = task.poll() else {
                return true;
            };
            outcomes.push(Outcome {
                drive: drive.clone(),
                wish: *wish,
                result,
            });
            false
        });
        if !outcomes.is_empty() {
            self.refresh();
        }
        outcomes
    }

    /// The mounted drive that holds a folder of this computer.
    pub fn holding(&self, path: &VPath) -> Option<&Drive> {
        self.list
            .iter()
            .filter(|drive| drive.path.as_ref().is_some_and(|p| path.starts_with(p)))
            .max_by_key(|drive| drive.path.as_ref().map(|p| p.as_str().len()))
    }
}

fn describe(volume: Volume) -> Drive {
    let path = volume.mount_point.as_deref().map(LocalFs::from_native);
    // A server that does not answer must not hold up the others.
    let space = match &path {
        Some(path) if volume.kind != ferro_volumes::Kind::Network => LocalFs.space(path).ok(),
        _ => None,
    };
    Drive {
        volume,
        path,
        space,
    }
}
