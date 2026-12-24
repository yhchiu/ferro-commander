//! Systems on which drives appear as folders without our doing.

use crate::Volume;
use ferro_vfs::{ErrorKind, Result};
use std::path::PathBuf;

pub struct Volumes;

impl Volumes {
    pub fn new(_notify: impl Fn() + Clone + Send + 'static) -> Self {
        Self
    }

    pub fn list(&self) -> Vec<Volume> {
        Vec::new()
    }

    pub fn mount(&self, _id: &str) -> Result<PathBuf> {
        Err(ErrorKind::Unsupported.into())
    }

    pub fn unlock(&self, _id: &str, _password: &str) -> Result<PathBuf> {
        Err(ErrorKind::Unsupported.into())
    }

    pub fn unmount(&self, _id: &str) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }

    pub fn eject(&self, _id: &str) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
}
