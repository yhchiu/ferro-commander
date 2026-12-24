//! Drives of the computer: listing, mounting, unmounting and ejecting them, and
//! noticing when that changes.

use ferro_vfs::Result;
use std::path::PathBuf;

#[cfg(target_os = "linux")]
#[path = "linux/mod.rs"]
mod os;
#[cfg(windows)]
#[path = "windows.rs"]
mod os;
#[cfg(not(any(target_os = "linux", windows)))]
#[path = "unsupported.rs"]
mod os;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Built into the computer.
    Fixed,
    /// A stick, card, external disk or disk image.
    Removable,
    Optical,
    /// A folder of another computer that the system presents as a drive.
    Network,
}

/// Whether a password protects what is on a volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Protection {
    #[default]
    None,
    /// Somebody has given the password since the volume was connected.
    Unlocked,
    /// Nothing is known about what is inside. [`Volumes::unlock`] helps.
    Locked,
}

/// A partition or disc known to the operating system, mounted or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// Identifies the volume as long as it is connected.
    pub id: String,
    /// Name given by its owner. Often empty.
    pub label: String,
    /// Short technical name such as `/dev/sdb1` or `E:`.
    pub device: String,
    pub file_system: String,
    pub kind: Kind,
    /// Capacity in bytes, 0 if unknown.
    pub size: u64,
    /// Where its files are. `None` if it is not mounted.
    pub mount_point: Option<PathBuf>,
    pub protection: Protection,
    pub can_mount: bool,
    /// Also `true` for volumes that are only unlocked.
    pub can_unmount: bool,
    /// Whether [`Volumes::eject`] works, after which the drive can be unplugged.
    pub can_eject: bool,
}

/// Access to the drives. Calls can take long, because the system may have to
/// write data first or ask for a password.
pub struct Volumes(os::Volumes);

impl Volumes {
    /// `notify` is called from another thread whenever a list may be outdated,
    /// possibly several times for one event, until the program ends.
    pub fn new(notify: impl Fn() + Clone + Send + 'static) -> Self {
        Self(os::Volumes::new(notify))
    }

    /// Lists drives, without those that only matter to the system.
    pub fn list(&self) -> Vec<Volume> {
        let mut volumes = self.0.list();
        volumes.sort_by(|a, b| (a.kind, &a.device).cmp(&(b.kind, &b.device)));
        volumes
    }

    /// Makes the files of a volume accessible and tells where they are.
    pub fn mount(&self, id: &str) -> Result<PathBuf> {
        self.0.mount(id)
    }

    /// Makes the files of a volume accessible that a password protects, and tells
    /// where they are. Fails with [`ferro_vfs::ErrorKind::AuthFailed`] if it is
    /// another password.
    pub fn unlock(&self, id: &str, password: &str) -> Result<PathBuf> {
        self.0.unlock(id, password)
    }

    /// Writes everything, detaches the files, and locks the volume again if a
    /// password protects it. Fails with [`ferro_vfs::ErrorKind::InUse`] if a
    /// program still uses them.
    pub fn unmount(&self, id: &str) -> Result<()> {
        self.0.unmount(id)
    }

    /// Unmounts and locks all volumes of the drive that holds this one, and makes
    /// the drive safe to unplug or opens its tray.
    pub fn eject(&self, id: &str) -> Result<()> {
        self.0.eject(id)
    }
}
