//! What happens if the system has no memory left.
//!
//! Rust ends the program at once then, and nothing can be shown in that moment. [`Watched`]
//! tells somebody first, who can write it down for the next start, together with what the
//! program was [`doing`]. Plugins have an allocator of their own, so their copy of this crate
//! tells the program.

mod allocator;
mod doing;

pub use allocator::{Missing, Watched, tell, watch};
pub use doing::{Busy, Doing, doing, inherited, likely};
