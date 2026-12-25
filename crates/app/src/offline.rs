//! Servers that are not connected.

use ferro_vfs::{
    Caps, Entry, ErrorKind, ReadStream, Result, VPath, Vfs, VfsError, WriteOptions, WriteStream,
};

/// Stands for a server in tabs of the last time until the user connects to it. Nothing
/// connects by itself.
pub struct Offline {
    label: String,
}

impl Offline {
    /// `label` is what the server is called in addresses.
    pub fn new(label: String) -> Self {
        Self { label }
    }
}

fn no<T>() -> Result<T> {
    Err(VfsError::from(ErrorKind::ConnectionFailed))
}

impl Vfs for Offline {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn caps(&self) -> Caps {
        Caps::default()
    }

    fn list(&self, _: &VPath) -> Result<Vec<Entry>> {
        no()
    }

    fn stat(&self, _: &VPath) -> Result<Entry> {
        no()
    }

    fn open_read(&self, _: &VPath, _: u64) -> Result<ReadStream> {
        no()
    }

    fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        no()
    }

    fn create_dir(&self, _: &VPath) -> Result<()> {
        no()
    }

    fn remove_file(&self, _: &VPath) -> Result<()> {
        no()
    }

    fn remove_dir(&self, _: &VPath) -> Result<()> {
        no()
    }

    fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
        no()
    }
}
