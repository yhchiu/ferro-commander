//! Plugin interface of Ferro Commander.
//!
//! A plugin is a shared library that adds a kind of file system. The interface
//! is a small C ABI, described in [`abi`], so plugins can be written in any
//! language. Plugins written in Rust use [`sdk`] and never see the ABI:
//!
//! ```
//! use ferro_plugin::{ConnectRequest, Manifest, Plugin, Text, User};
//! use ferro_vfs::{LocalFs, Result, Vfs};
//!
//! struct MyPlugin;
//!
//! impl Plugin for MyPlugin {
//!     fn manifest() -> Manifest {
//!         Manifest {
//!             id: "my".into(),
//!             name: Text::new("My storage"),
//!             version: env!("CARGO_PKG_VERSION").into(),
//!             schemes: vec!["my".into()],
//!             ..Manifest::default()
//!         }
//!     }
//!
//!     fn connect(_request: &ConnectRequest, _user: &dyn User) -> Result<Box<dyn Vfs>> {
//!         Ok(Box::new(LocalFs))
//!     }
//! }
//!
//! ferro_plugin::export_plugin!(MyPlugin);
//! # fn main() {}
//! ```
//!
//! Plugins that need temporary files make them with [`temporary`]. The program then decides
//! where they are, and whether there is room for them.

pub mod abi;
mod ffi;
#[cfg(feature = "host")]
pub mod host;
#[cfg(feature = "host")]
mod inspect;
mod manifest;
#[cfg(feature = "host")]
mod opened;
mod protocol;
mod question;
pub mod sdk;
mod serve;
mod session;

pub use ferro_memory as memory;
pub use ferro_temporary as temporary;
pub use ferro_vfs as vfs;
pub use manifest::{Choice, ConnectRequest, Field, FieldKind, FileType, Manifest, Text, keys};
pub use protocol::{FileMode, FileRequest, Info, OpenRequest, Request};
pub use question::{Answer, Keeper, Nobody, Page, Question, User};
pub use sdk::Plugin;
