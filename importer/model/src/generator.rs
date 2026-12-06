//! The version of the generator that writes a runner's files. It is a value
//! each request carries, not a constant below the generator, so a generator
//! edit rebuilds the generator alone.

/// A generator's version: what a request's build request key, rendering key
/// and meaning, its overlay and its runner's carrier hold, so no lookup
/// finds what another generator wrote. It names the generator twice: by the
/// number its authors bump and by the digest of the sources it was built
/// from, so a build whose sources changed without a bump has other keys.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Version {
    number: u32,
    sources: u64,
}

impl Version {
    /// The generator version `number`, built from the sources whose digest
    /// is `sources`.
    #[must_use]
    pub const fn new(number: u32, sources: u64) -> Self {
        Self { number, sources }
    }

    /// The version's number, as a carrier writes it.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.number
    }

    /// The version as a key digests it: its number, then its sources'
    /// digest, little-endian.
    #[must_use]
    pub fn to_le_bytes(self) -> [u8; 12] {
        let mut bytes = [0; 12];
        bytes[..4].copy_from_slice(&self.number.to_le_bytes());
        bytes[4..].copy_from_slice(&self.sources.to_le_bytes());
        bytes
    }
}
