//! The user interface of Ferro Commander.

pub mod app;
pub mod archives;
mod background;
mod borrowed;
mod clipboard;
mod content;
pub mod crash;
pub mod dragging;
pub mod drives;
mod format;
pub mod grid;
pub mod i18n;
pub mod jobs;
pub mod keys;
mod long_text;
pub mod network;
pub mod pane;
mod picture;
pub mod plugins;
pub mod programs;
pub mod questions;
pub mod secrets;
pub mod settings;
pub mod source;
pub mod syntax;
mod system;
mod system_fonts;
pub mod tab;
pub mod theme;
pub mod thumbnails;
pub mod toolbar;
pub mod ui;
pub mod visits;
mod watcher;
mod words;

pub use app::{App, Options};
