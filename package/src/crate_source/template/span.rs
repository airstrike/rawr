//! Where a row's text is (D1197.1): a file Cargo resolved, a registry
//! source or a git checkout, by its path and the digest of its bytes when
//! the row filled. A row keeps byte ranges of that file, never its text,
//! and reads the text from the file at use. A file whose bytes no longer
//! have the digest holds no text for the row: the row is stale and fills
//! again.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The SHA-256 of a file's bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Digest([u8; 32]);

impl Digest {
    /// The digest of `bytes`.
    pub(crate) fn of(bytes: &[u8]) -> Self {
        use sha2::Digest as _;
        Self(sha2::Sha256::digest(bytes).into())
    }

    /// The digest of the file at `file` as it holds now: none when it
    /// can't be read.
    pub(crate) fn read(file: &Path) -> Option<Self> {
        Some(Self::of(&std::fs::read(file).ok()?))
    }
}

/// A file a row's ranges are in, with the digest its bytes had then.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Source {
    file: PathBuf,
    digest: Digest,
}

impl Source {
    /// The file at `file`, whose bytes have `digest`.
    pub(crate) fn new(file: PathBuf, digest: Digest) -> Self {
        Self { file, digest }
    }

    /// The file's path.
    pub(crate) fn file(&self) -> &Path {
        &self.file
    }

    /// The digest its bytes had when the row filled.
    pub(crate) fn digest(&self) -> Digest {
        self.digest
    }

    /// The text at `bytes` of the file, read from it now: none when the
    /// file no longer holds the bytes it held. No save reads a row's text
    /// yet: a piece reads its module's file through its crate's index.
    #[cfg(test)]
    pub(crate) fn text(&self, bytes: std::ops::Range<usize>) -> Option<String> {
        let read = std::fs::read(&self.file).ok()?;
        if Digest::of(&read) != self.digest {
            return None;
        }
        let read = String::from_utf8(read).ok()?;
        read.get(bytes).map(str::to_owned)
    }
}
