//! How a method takes its receiver.

use serde::{Deserialize, Serialize};

/// Exact receiver ownership: `self`, `&self` or `&mut self`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Receiver {
    /// `self`.
    Owned,
    /// `&self`.
    Shared,
    /// `&mut self`.
    Mutable,
}
