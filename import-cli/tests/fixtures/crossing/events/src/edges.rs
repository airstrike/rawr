//! A private module a public one re-exports from by `crate::`, as
//! futures-util's `stream` writes `pub use crate::abortable::{..}` of the
//! root's private `mod abortable;`.

/// `text` between two `edge`s.
#[must_use]
pub fn edged(edge: char, text: &str) -> String {
    format!("{edge}{text}{edge}")
}
