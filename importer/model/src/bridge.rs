//! What a runner is found under: a generation request's build request key
//! and the meaning of what its runner serves. The pipeline's generation
//! request (`GenerationRequestKey`) computes both and generates the runner.

/// Exact pre-build cache lookup identity.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct BuildRequestKey([u8; 32]);

/// What a runner serves: the meaning of the API it was generated for,
/// which leaves out rawr's home (`api::semantic::Home`), and the program
/// it runs. A request whose build request key changed only in identities,
/// such as a table extracted again under the project's build-script output
/// (D742, D609.4), has the meaning of the runner already built for it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Meaning([u8; 32]);

impl Meaning {
    /// The meaning whose digest is `digest`. It proves nothing: a
    /// generation request computes it from the API and the program its
    /// runner serves.
    #[must_use]
    pub const fn new(digest: [u8; 32]) -> Self {
        Self(digest)
    }

    /// Borrow the digest.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl BuildRequestKey {
    /// The key whose digest is `digest`. It proves nothing: a generation
    /// request computes it from everything its runner's build reads.
    #[must_use]
    pub const fn new(digest: [u8; 32]) -> Self {
        Self(digest)
    }

    /// Borrow the complete pre-build digest.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}
