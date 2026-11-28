//! The edge `made`'s helpers frame with, in a private child module its
//! parent names by its own name and globs, as softbuffer's root writes
//! `mod backend_dispatch; use backend_dispatch::*;`.

/// The edge of a plain frame.
pub fn hash() -> char {
    '#'
}
