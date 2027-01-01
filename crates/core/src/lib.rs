//! What Ferro Commander does with files, independent of its user interface.
//!
//! Everything here works on [`ferro_vfs::Vfs`], so it makes no difference
//! whether a folder is local or on a server.

pub mod attributes;
pub mod checksum;
pub mod compare;
pub mod diff;
pub mod duplicates;
pub mod encoding;
pub mod jobs;
pub mod listing;
mod location;
pub mod online;
pub mod parts;
pub mod pattern;
pub mod rename;
pub mod room;
pub mod search;
pub mod seek;
pub mod sort;
pub mod steady;
mod streams;
pub mod sync;
pub mod trash;
mod walk;

pub use location::Location;
pub use streams::Reading;
pub use walk::walk;
