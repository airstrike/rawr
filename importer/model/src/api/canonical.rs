//! A graph's canonical encoding: whole, or a head before the body its
//! stored form holds.
//!
//! A graph differs from its stored bytes in its head alone (`frame`), so
//! one captured or replayed holds its own head and the stored buffer's
//! body, never a second encoding of the body: a large workspace's is
//! hundreds of megabytes.

// A browser build replays no stored graph.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use std::borrow::Cow;
use std::sync::Arc;

use sha2::{Digest as _, Sha256};

use super::{Error, Fingerprint, Result, Shared};

/// A graph's canonical encoding.
pub(super) enum Canonical {
    /// The encoding in one buffer, as a test's graph has it.
    Whole(Arc<[u8]>),
    /// `head`, then `body`, a range of a stored graph's buffer: the one a
    /// capture wrote, or the one a replay read.
    Framed { head: Arc<[u8]>, body: Shared },
}

impl From<Vec<u8>> for Canonical {
    fn from(whole: Vec<u8>) -> Self {
        Self::Whole(whole.into())
    }
}

impl Shared {
    /// This range from `offset` on, of the same buffer.
    pub(super) fn after(&self, offset: usize) -> Self {
        let start = self.range.start.saturating_add(offset).min(self.range.end);
        Self {
            buffer: Arc::clone(&self.buffer),
            range: start..self.range.end,
        }
    }
}

impl Canonical {
    /// `head` before `body`.
    pub(super) fn framed(head: Vec<u8>, body: Shared) -> Self {
        Self::Framed {
            head: head.into(),
            body,
        }
    }

    /// The encoding's two runs of bytes, in order.
    fn parts(&self) -> [&[u8]; 2] {
        match self {
            Self::Whole(whole) => [whole, &[]],
            Self::Framed { head, body } => [head, body],
        }
    }

    /// The encoding from `offset` on, as runs of bytes in order.
    pub(super) fn after(&self, offset: usize) -> [&[u8]; 2] {
        let [first, second] = self.parts();
        let within = offset.min(first.len());
        let past = (offset - within).min(second.len());
        [&first[within..], &second[past..]]
    }

    pub(super) fn len(&self) -> usize {
        let [first, second] = self.parts();
        first.len() + second.len()
    }

    /// The SHA-256 of the encoding.
    pub(super) fn fingerprint(&self) -> Fingerprint {
        self.fingerprint_before(&[])
    }

    /// The SHA-256 of the encoding followed by `rest`.
    pub(super) fn fingerprint_before(&self, rest: &[u8]) -> Fingerprint {
        let mut digest = Sha256::new();
        for part in self.parts() {
            digest.update(part);
        }
        digest.update(rest);
        Fingerprint(digest.finalize().into())
    }

    /// This encoding, a head held whole, before `body`, a range of a
    /// stored graph's buffer. An encoding already framed is as it was.
    pub(super) fn before(&self, body: Shared) -> Self {
        match self {
            Self::Whole(head) => Self::Framed {
                head: Arc::clone(head),
                body,
            },
            Self::Framed { .. } => self.share(),
        }
    }

    /// The encoding's bytes: lent when it is whole, joined when it is not.
    pub(super) fn bytes(&self) -> Cow<'_, [u8]> {
        match self {
            Self::Whole(whole) => Cow::Borrowed(whole),
            Self::Framed { head, body } => Cow::Owned([&head[..], &body[..]].concat()),
        }
    }

    /// Give back what follows this encoding's body in its buffer, when
    /// this encoding alone holds the buffer, and say how many bytes that
    /// was: a stored graph's selected ledger follows its body, and is
    /// decoded by the time a replay holds the buffer alone. A buffer
    /// another holder shares stays as it is.
    pub(super) fn release_rest(&mut self) -> usize {
        let Self::Framed { body, .. } = self else {
            return 0;
        };
        let end = body.range.end;
        let Some(buffer) = Arc::get_mut(&mut body.buffer) else {
            return 0;
        };
        let rest = buffer.len().saturating_sub(end);
        if rest != 0 {
            let mut bytes = std::mem::take(buffer).into_vec();
            bytes.truncate(end);
            bytes.shrink_to_fit();
            *buffer = bytes.into_boxed_slice();
        }
        rest
    }

    /// This encoding again, sharing its buffers.
    pub(super) fn share(&self) -> Self {
        match self {
            Self::Whole(whole) => Self::Whole(Arc::clone(whole)),
            Self::Framed { head, body } => Self::Framed {
                head: Arc::clone(head),
                body: body.duplicate(),
            },
        }
    }

    /// `head` before this encoding's body, which begins `length` bytes in:
    /// a stored body is shared, and a whole encoding's is copied once.
    ///
    /// # Errors
    ///
    /// [`Error::Allocation`] when the copy can't be allocated.
    pub(super) fn reframed(&self, length: usize, head: Vec<u8>) -> Result<Self> {
        match self {
            Self::Framed { head: own, body } if own.len() == length => {
                Ok(Self::framed(head, body.duplicate()))
            }
            _ => {
                let body = self.after(length);
                let mut whole = head;
                whole
                    .try_reserve_exact(body[0].len() + body[1].len())
                    .map_err(|source| Error::Allocation {
                        operation: "framed canonical graph",
                        source,
                    })?;
                whole.extend_from_slice(body[0]);
                whole.extend_from_slice(body[1]);
                Ok(whole.into())
            }
        }
    }
}
