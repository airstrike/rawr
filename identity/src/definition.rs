//! A Rust definition's semantic identity.

use serde::{Deserialize, Serialize};

/// Stable semantic identity of one Rust definition: a digest rawr-import
/// computes from the definition's crate, path hash and namespace, or one of
/// the identities rawr declares for Rust values no imported crate declares.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Definition(#[serde(with = "crate::hex")] [u8; 32]);

impl Definition {
    /// Reconstitute one semantic definition digest, as rawr-import computes
    /// it or an authenticated installed imported facade carries it.
    #[must_use]
    pub const fn authenticated(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Borrow the semantic digest bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}
