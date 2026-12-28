//! A reader that digests what it gives.
//!
//! A stored classification is some gigabytes of JSON. Decoding it from a
//! reader holds one block of it at a time, and its length and digest, which
//! a slice gives in one pass over the whole, are those of the blocks read.

use sha2::{Digest as _, Sha256};

use super::Error;

/// How much of the input is held at once. A decoder asks for a byte at a
/// time, so each is served from the block.
const BLOCK: usize = 64 * 1024;

/// `inner`'s bytes, with the length and digest of every one read from it.
pub(super) struct Reader<R> {
    inner: R,
    block: Box<[u8]>,
    /// What of the block is still to give.
    rest: std::ops::Range<usize>,
    length: usize,
    digest: Sha256,
}

impl<R: std::io::Read> Reader<R> {
    pub(super) fn new(inner: R) -> Result<Self, Error> {
        let mut block = Vec::new();
        block
            .try_reserve_exact(BLOCK)
            .map_err(|_| Error::Allocation)?;
        block.resize(BLOCK, 0);
        Ok(Self {
            inner,
            block: block.into_boxed_slice(),
            rest: 0..0,
            length: 0,
            digest: Sha256::new(),
        })
    }

    /// The next block of the input, digested. `false` at the input's end.
    fn fill(&mut self) -> std::io::Result<bool> {
        let read = loop {
            match self.inner.read(&mut self.block) {
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                read => break read?,
            }
        };
        self.digest.update(&self.block[..read]);
        self.length = self
            .length
            .checked_add(read)
            .ok_or_else(|| std::io::Error::other("the input's length overflows"))?;
        self.rest = 0..read;
        Ok(read != 0)
    }

    /// The length and digest of the whole input, reading what of it is
    /// left. `None` when the rest can't be read.
    pub(super) fn finish(mut self) -> Option<(usize, [u8; 32])> {
        while self.fill().ok()? {}
        Some((self.length, self.digest.finalize().into()))
    }
}

impl<R: std::io::Read> std::io::Read for Reader<R> {
    #[inline]
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.rest.is_empty() && !self.fill()? {
            return Ok(0);
        }
        let given = self.rest.len().min(buffer.len());
        let from = self.rest.start;
        buffer[..given].copy_from_slice(&self.block[from..from + given]);
        self.rest.start += given;
        Ok(given)
    }
}
