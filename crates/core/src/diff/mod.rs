//! How two files differ: by their lines, or by their bytes.

mod bytes;
mod parts;
mod text;
mod words;

pub use bytes::{Runs, Search};
pub use parts::{Part, Wanted, compare};
pub use text::{Hunk, Line, Options, Row, Texts, to_lines};
pub use words::words;
