//! The project's remembered crate demand, `cache/demand` in its Rawr
//! directory, and the demanded path it holds.
//!
//! Each line is one Rust path Rawr names through a wholesale crate re-export
//! (`iced::futures::stream`), after its level (`selected iced::futures::stream`).
//! Every preparation starts from this set, so a demanded path is discovered
//! once, not on every launch. The file is sorted and joined; a missing or
//! malformed file is an empty set.

mod demanded;
#[cfg(not(target_arch = "wasm32"))]
mod remembered;

pub use demanded::{covers, drop_qualifiers, join, line, parse, Demanded, Level};
#[cfg(not(target_arch = "wasm32"))]
pub use remembered::{load, load_file, load_in, store, store_file, store_in};
