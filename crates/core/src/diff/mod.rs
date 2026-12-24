//! How two files differ: by their lines, or by their bytes.

mod bytes;
mod text;
mod words;

pub use bytes::{Runs, Search};
pub use text::{Hunk, Line, Options, Row, Texts, to_lines};
pub use words::words;
