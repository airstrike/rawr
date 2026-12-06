//! The version of the generator that writes a runner's files. It is a value
//! each request carries, not a constant below the generator, so a generator
//! edit rebuilds the generator alone.

/// A generator's version: what a request's build request key, rendering key
/// and meaning, its overlay and its runner's carrier hold, so no lookup
/// finds what another generator wrote.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Version(u32);

impl Version {
    /// The generator version `version`.
    #[must_use]
    pub const fn new(version: u32) -> Self {
        Self(version)
    }

    /// The version's number, as a key digests it and a carrier writes it.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}
