//! Rust export and declaration positions retained together.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Set {
    source: crate::api::model::Span,
    declaration: crate::api::model::Span,
}

impl Set {
    pub(crate) const fn new(
        source: crate::api::model::Span,
        declaration: crate::api::model::Span,
    ) -> Self {
        Self {
            source,
            declaration,
        }
    }

    #[must_use]
    pub const fn source(&self) -> &crate::api::model::Span {
        &self.source
    }

    #[must_use]
    pub const fn declaration(&self) -> &crate::api::model::Span {
        &self.declaration
    }
}

/// An origin where a path reads it: an associated item's declaration, with
/// the source of the path that reads the set it is in (D1162.3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct At<'a> {
    source: &'a crate::api::model::Span,
    declaration: &'a crate::api::model::Span,
}

impl<'a> At<'a> {
    /// `origin` as it is.
    #[must_use]
    pub const fn own(origin: &'a Set) -> Self {
        Self {
            source: &origin.source,
            declaration: &origin.declaration,
        }
    }

    /// `origin`'s declaration, at `source`.
    pub(crate) const fn placed(origin: &'a Set, source: &'a crate::api::model::Span) -> Self {
        Self {
            source,
            declaration: &origin.declaration,
        }
    }

    #[must_use]
    pub const fn source(&self) -> &'a crate::api::model::Span {
        self.source
    }

    #[must_use]
    pub const fn declaration(&self) -> &'a crate::api::model::Span {
        self.declaration
    }

    /// The origin, owned.
    #[must_use]
    pub fn to_set(&self) -> Set {
        Set::new(self.source.clone(), self.declaration.clone())
    }
}

impl PartialEq<Set> for At<'_> {
    fn eq(&self, other: &Set) -> bool {
        *self == At::own(other)
    }
}
