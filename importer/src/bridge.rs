//! Deterministic transform from a sealed symbolic demand to runner source.

#[cfg(not(target_arch = "wasm32"))]
mod generation;
#[cfg(not(target_arch = "wasm32"))]
mod generator;
#[cfg(not(target_arch = "wasm32"))]
mod key;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod profile;
pub mod request;

#[cfg(all(not(target_arch = "wasm32"), feature = "test-fixtures"))]
pub use generator::fixture_generator;
#[cfg(not(target_arch = "wasm32"))]
pub use generator::{Generator, Rendered, Rendering};
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use key::request_schema;
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) use key::semantic_digest;
#[cfg(not(target_arch = "wasm32"))]
pub use key::{facade_item_path, GenerationRequestKey};
#[cfg(all(not(target_arch = "wasm32"), feature = "test-fixtures"))]
pub use key::{
    fixture_generation, fixture_generation_from_demand, fixture_lifecycle_generation,
    fixture_runner_harness,
};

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
    /// Borrow the digest.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl BuildRequestKey {
    /// Borrow the complete pre-build digest.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) const fn fixture(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
}
