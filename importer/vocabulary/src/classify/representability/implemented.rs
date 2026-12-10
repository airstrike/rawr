//! The traits a crate type's own crate implements for it, read whole
//! (D1190).

use serde::{Deserialize, Serialize};

/// The traits the type's own crate implements for it, or for a reference
/// to it, each by its definition identity, sorted, and whether it derefs.
/// The list is whole: a trait it lacks has no impl for the type in the
/// type's crate, though the trait's own crate may hold one.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Implemented {
    traits: Box<[[u8; 32]]>,
    #[serde(default, skip_serializing_if = "Deref::is_absent")]
    deref: Deref,
}

/// Which of `core::ops::Deref` and `DerefMut` the type's crate implements
/// for it. Only its own crate can, so this is whole too. The `Target` is
/// not read: a lookup that steps through it asks for `Type::deref` (#762).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Deref {
    /// Neither: a method lookup takes no deref step from the type.
    #[default]
    Absent,
    /// `Deref` alone: `*value` reads the target.
    Shared,
    /// `Deref` and `DerefMut`: `*value` also writes the target.
    Mutable,
}

impl Deref {
    const fn is_absent(&self) -> bool {
        matches!(self, Self::Absent)
    }
}

impl Implemented {
    /// The traits of `traits`, sorted, each once, and the type's `deref`.
    #[must_use]
    pub fn new(mut traits: Vec<[u8; 32]>, deref: Deref) -> Self {
        traits.sort_unstable();
        traits.dedup();
        Self {
            traits: traits.into_boxed_slice(),
            deref,
        }
    }

    /// The identities of the traits the type's crate implements for it,
    /// sorted.
    #[must_use]
    pub fn traits(&self) -> &[[u8; 32]] {
        &self.traits
    }

    /// Which of `Deref` and `DerefMut` the type's crate implements for it.
    #[must_use]
    pub const fn deref(&self) -> Deref {
        self.deref
    }
}
