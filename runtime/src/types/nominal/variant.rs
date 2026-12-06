//! Stable identifiers for Rawr enum variants.

use crate::{item, ImmutableString};
use std::fmt;

/// A source-stable enum variant identifier.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Id(ImmutableString);

impl fmt::Display for Id {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Id {
    /// Transform a parser-validated source name into a stable variant ID.
    pub fn from_name(name: &item::Name) -> Self {
        Self(name.text.clone())
    }

    /// The ID of a crate enum's variant, by the name its definition gives.
    pub fn from_text(name: &str) -> Self {
        Self(name.into())
    }

    pub fn name(&self) -> &str {
        &self.0
    }
}
