//! Drives on Linux: UDisks2 does the work, as in every desktop environment.
//! Without it, mounted volumes are still listed.

mod mounts;
mod udisks;

use crate::Volume;
use ferro_vfs::{ErrorKind, Result};
use std::path::PathBuf;
use udisks::UDisks;

pub struct Volumes {
    udisks: Option<UDisks>,
}

impl Volumes {
    pub fn new(notify: impl Fn() + Clone + Send + 'static) -> Self {
        let watcher = notify.clone();
        std::thread::spawn(move || mounts::watch(watcher));
        let udisks = UDisks::connect(notify);
        if let Err(error) = &udisks {
            log::warn!("UDisks2 is not available, drives cannot be mounted: {error}");
        }
        Self {
            udisks: udisks.ok(),
        }
    }

    pub fn list(&self) -> Vec<Volume> {
        let mounts = mounts::read();
        let from_udisks = self
            .udisks
            .as_ref()
            .and_then(|udisks| match udisks.volumes() {
                Ok(volumes) => Some(volumes),
                Err(error) => {
                    log::warn!("UDisks2: {error}");
                    None
                }
            });
        let Some(mut volumes) = from_udisks else {
            return mounts.into_iter().filter_map(|m| m.volume()).collect();
        };
        let network = mounts.into_iter().filter(|mount| mount.is_network());
        volumes.extend(network.filter_map(|mount| mount.volume()));
        volumes
    }

    fn udisks(&self) -> Result<&UDisks> {
        self.udisks
            .as_ref()
            .ok_or_else(|| ErrorKind::Unsupported.into())
    }

    pub fn mount(&self, id: &str) -> Result<PathBuf> {
        self.udisks()?.mount(id)
    }

    pub fn unlock(&self, id: &str, password: &str) -> Result<PathBuf> {
        self.udisks()?.unlock(id, password)
    }

    pub fn unmount(&self, id: &str) -> Result<()> {
        self.udisks()?.unmount(id)
    }

    pub fn eject(&self, id: &str) -> Result<()> {
        self.udisks()?.eject(id)
    }
}
