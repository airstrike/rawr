//! How an imported item's output borrows.

use serde::{Deserialize, Serialize};

/// How an item's output borrows (D558 tier 1). The call opens a native
/// scope frame, which holds what the output borrows and puts the output
/// in the frame's region, and the rest of the Rust scope the output is
/// bound in runs inside it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Scope {
    /// The output borrows its `&str` inputs, as `Parser::new(&text)`'s
    /// does, or `&mut Vec<T>` inputs, as `read_event_into(&mut buf)`'s
    /// does: the frame owns a copy of each.
    Opens,
    /// The output borrows the receiver, as `BytesStart::name(&self)`'s
    /// does: the frame holds the receiver borrowed.
    Borrows,
    /// The output keeps slices of crate values borrowed that the program
    /// lends from places, as iced's `layout.iter_mut(&mut tree.children)`
    /// does: the frame holds each lend for the rest of the scope, and
    /// each element an item borrows is lent from the frame's region.
    Lends,
}
