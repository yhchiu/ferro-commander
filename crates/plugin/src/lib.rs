//! Plugin interface of Ferro Commander.
//!
//! A plugin is a shared library that adds a kind of file system. The interface
//! is a small C ABI, described in [`abi`], so plugins can be written in any
//! language. Plugins written in Rust use [`sdk`] and never see the ABI:
//!
//! ```
//! use ferro_plugin::{ConnectRequest, Manifest, Plugin, Text};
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
//!             fields: vec![],
//!         }
//!     }
//!
//!     fn connect(_request: &ConnectRequest) -> Result<Box<dyn Vfs>> {
//!         Ok(Box::new(LocalFs))
//!     }
//! }
//!
//! ferro_plugin::export_plugin!(MyPlugin);
//! # fn main() {}
//! ```

pub mod abi;
#[cfg(feature = "host")]
pub mod host;
mod manifest;
mod protocol;
pub mod sdk;

pub use ferro_vfs as vfs;
pub use manifest::{Choice, ConnectRequest, Field, FieldKind, Manifest, Text, keys};
pub use protocol::{Info, OpenRequest, Request};
pub use sdk::Plugin;
