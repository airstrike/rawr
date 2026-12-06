//! Stable profile identity and rule version.

use sha2::{Digest as _, Sha256};

/// Stable semantic identity of one framework profile.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Identity(pub(super) [u8; 32]);

/// Nonzero semantic rule version chosen by the profile owner.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Version(pub(super) u32);

impl Identity {
    /// Transform one bounded canonical profile name into its stable identity.
    /// rawr names its profiles itself, so an empty name panics (D664).
    #[must_use]
    pub fn new(name: &str) -> Self {
        assert!(!name.is_empty(), "a profile's name is empty");
        let mut digest = Sha256::new();
        digest.update(b"rawr.import.profile.identity/v1");
        digest.update(u64::try_from(name.len()).unwrap_or(u64::MAX).to_le_bytes());
        digest.update(name.as_bytes());
        Self(digest.finalize().into())
    }

    /// The identity whose bytes are `bytes`, which names no profile.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[must_use]
    pub const fn fixture(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Borrow the stable identity bytes for observational evidence.
    #[must_use]
    pub const fn digest(&self) -> &[u8; 32] {
        &self.0
    }
}

impl Version {
    /// Transform a nonzero profile rule version into sealed evidence.
    /// rawr numbers its profiles itself, so version 0 panics (D664).
    #[must_use]
    pub const fn new(version: u32) -> Self {
        assert!(version != 0, "a profile's version is 0");
        Self(version)
    }

    pub const fn get(self) -> u32 {
        self.0
    }

    /// Return the semantic rule version for observational evidence.
    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }
}
