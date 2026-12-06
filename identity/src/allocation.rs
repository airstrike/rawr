//! The failure to reserve what a fallible clone retains.

use std::fmt;

/// A fallible clone could not reserve the memory its copy retains.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Allocation;

impl fmt::Display for Allocation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("cannot allocate an imported identity")
    }
}

impl std::error::Error for Allocation {}
