//! The demanded path a project's remembered crate demand holds
//! (`cache/demand` in its Rawr directory, which the pipeline keeps).
//!
//! Each line is one Rust path Rawr names through a wholesale crate re-export
//! (`iced::futures::stream`), after its level (`selected iced::futures::stream`).
//! Every preparation starts from this set, so a demanded path is discovered
//! once, not on every launch. The file is sorted and joined; a missing or
//! malformed file is an empty set.

mod demanded;

pub use demanded::{covers, drop_qualifiers, join, line, parse, Demanded, Level};
