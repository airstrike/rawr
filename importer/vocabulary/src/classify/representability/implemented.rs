//! The traits a crate type's own crate implements for it, read whole
//! (D1190).

use serde::{Deserialize, Serialize};

/// The traits the type's own crate implements for it, or for a reference
/// to it, each by its definition identity, sorted. The list is whole: a
/// trait it lacks has no impl for the type in the type's crate, though the
/// trait's own crate may hold one.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Implemented {
    traits: Box<[[u8; 32]]>,
}

impl Implemented {
    /// The traits of `traits`, sorted, each once.
    #[must_use]
    pub fn new(mut traits: Vec<[u8; 32]>) -> Self {
        traits.sort_unstable();
        traits.dedup();
        Self {
            traits: traits.into_boxed_slice(),
        }
    }

    /// The identities of the traits the type's crate implements for it,
    /// sorted.
    #[must_use]
    pub fn traits(&self) -> &[[u8; 32]] {
        &self.traits
    }
}
