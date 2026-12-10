//! The traits a crate type's own crate implements for it, read whole
//! (D1190).

/// The traits the type's own crate implements for it, or for a reference
/// to it, each by its definition identity, sorted. The list is whole: a
/// trait it lacks has no impl for the type in the type's crate, though the
/// trait's own crate may hold one.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Implemented {
    traits: Box<[[u8; 32]]>,
}

impl Implemented {
    /// The traits of `traits`, which the importer gives sorted, each once.
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub fn new(traits: &[[u8; 32]]) -> Self {
        Self {
            traits: traits.into(),
        }
    }

    /// Whether the type's own crate implements the trait of definition
    /// identity `identity` for it.
    #[must_use]
    pub fn implements(&self, identity: &[u8; 32]) -> bool {
        self.traits.binary_search(identity).is_ok()
    }

    /// The identities of the traits the type's crate implements for it,
    /// sorted.
    #[must_use]
    pub fn traits(&self) -> &[[u8; 32]] {
        &self.traits
    }
}
