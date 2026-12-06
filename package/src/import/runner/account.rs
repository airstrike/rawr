//! Retained generated-child metadata and the refusal latch its scopes share.
//!
//! Ownership does not authenticate a live native generation. The compiler
//! owner must independently bind its engine, profile and process epoch.
//!
//! No figure is counted here (D674). A scope keeps the decoded metadata
//! alive, and a producer whose checked arithmetic could not size a retained
//! value refuses. That refusal latches every scope sharing the account and
//! keeps its first cause.

#[cfg(any(test, feature = "test-fixtures"))]
pub mod fixtures;
#[cfg(test)]
pub(crate) mod tests;

pub(crate) mod support;

use std::{
    fmt,
    sync::{Arc, OnceLock},
};

use rawr_import_model::runner::manifest::Carrier;
use rawr_import_model::surface::Error;
use rawr_runtime::host::ImportAllocation;

/// Decoded native metadata held with its compiler/runtime owner.
///
/// Keep this owner until all reconstructed native metadata has retired.
/// A clone is another handle to the same account, its carrier and latch.
#[doc(hidden)]
#[derive(Clone)]
pub struct Native {
    inner: Arc<Baseline>,
}

struct Baseline {
    carrier: Carrier,
    // The account's whole state. A refusal sets it through `&self`, so every
    // scope reaches it through a shared `Arc` and nothing else changes.
    latch: Arc<OnceLock<Refusal>>,
}

/// One candidate's scope in the shared account.
///
/// A successful candidate consumes this scope into a receipt held by its
/// executable owner, which keeps the decoded metadata alive.
#[doc(hidden)]
#[must_use]
pub struct Attempt {
    latch: Arc<OnceLock<Refusal>>,
    // The baseline scope itself has no owner, so this cannot form a cycle.
    baseline: Option<Arc<Baseline>>,
}

/// The scope retained until the last owner of one candidate retires.
///
/// This cannot be constructed or cloned independently of an actual attempt.
#[doc(hidden)]
#[derive(Debug)]
#[must_use]
pub struct Receipt {
    // Held only to keep the scope's decoded metadata alive.
    _allocation: Attempt,
}

/// The axis whose amount a producer's checked arithmetic could not represent.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Axis {
    /// Retained metadata items.
    Items,
    /// Retained metadata bytes.
    Bytes,
}

/// The first refused charge, which latches the whole shared account.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Refusal {
    /// The first axis the producer could not size, items before bytes.
    pub axis: Axis,
}

impl fmt::Debug for Native {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Native")
            .field("carrier", self.carrier().identity())
            .finish_non_exhaustive()
    }
}

impl Native {
    /// Decode the compiled carrier and retain its metadata.
    pub fn decode(manifest: &[u8]) -> Result<Self, super::Error> {
        Ok(Self::transform(Carrier::transform(manifest)?))
    }

    /// Retain already-decoded metadata in a fresh account.
    pub fn transform(carrier: Carrier) -> Self {
        Self::retain(carrier, Attempt::fresh())
    }

    fn retain(carrier: Carrier, allocation: Attempt) -> Self {
        Self {
            inner: Arc::new(Baseline {
                carrier,
                latch: allocation.latch,
            }),
        }
    }

    /// A fresh compiler's metadata, decoded from `manifest`, under this
    /// account's latch.
    ///
    /// Each compiler keeps its own carrier, facades and module cache. This
    /// shares only the latch and grants no artifact or reuse authority.
    ///
    /// # Errors
    ///
    /// Returns the manifest's decoding failure, or the account's refusal
    /// once it has latched.
    pub fn reconstruct(&self, manifest: &[u8]) -> Result<Self, super::Error> {
        let carrier = Carrier::transform(manifest)?;
        // A replacement owns its own carrier and facade scope. Only the latch
        // is shared: retaining the previous baseline would build an
        // ever-growing chain of retired engines' metadata.
        let allocation = Attempt {
            latch: Arc::clone(&self.inner.latch),
            baseline: None,
        };
        allocation.admit()?;
        Ok(Self::retain(carrier, allocation))
    }

    /// Borrow inventory metadata; this alone grants no live reuse authority.
    #[must_use]
    pub fn carrier(&self) -> &Carrier {
        &self.inner.carrier
    }

    /// Begin a candidate scope in this same account.
    pub fn attempt(&self) -> Result<Attempt, Error> {
        let attempt = Attempt {
            latch: Arc::clone(&self.inner.latch),
            baseline: Some(Arc::clone(&self.inner)),
        };
        attempt.admit()?;
        Ok(attempt)
    }

    /// The first refusal that latched this account, if any.
    #[must_use]
    pub fn first_refusal(&self) -> Option<Refusal> {
        self.inner.latch.get().copied()
    }

    /// How many scopes keep this decoded metadata alive.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[must_use]
    pub fn owners(&self) -> usize {
        Arc::strong_count(&self.inner)
    }

    /// The baseline's own scope: the account's latch and no retained owner.
    pub(super) fn allocation(&self) -> Attempt {
        Attempt {
            latch: Arc::clone(&self.inner.latch),
            baseline: None,
        }
    }
}

impl Attempt {
    /// A scope in a fresh account that shares no native owner.
    pub(super) fn fresh() -> Self {
        Self {
            latch: Arc::new(OnceLock::new()),
            baseline: None,
        }
    }

    /// Refuse a new scope once the account has latched.
    fn admit(&self) -> Result<(), Error> {
        match self.latch.get() {
            Some(_) => Err(Error::Allocation),
            None => Ok(()),
        }
    }

    /// Transfer this scope to its successful candidate owner.
    pub fn finish(self) -> Receipt {
        Receipt { _allocation: self }
    }
}

impl Receipt {
    /// The keep-alive a runtime registry holds of this receipt: one per
    /// receipt, which every next generation's registry clones.
    pub(crate) fn into_keep(self) -> rawr_runtime::keep::Keep {
        rawr_runtime::keep::Keep::new(Arc::new(self))
    }
}

impl ImportAllocation for Attempt {
    fn retain_checked(
        &mut self,
        items: Option<usize>,
        bytes: Option<usize>,
    ) -> Result<(), rawr_runtime::host::Error> {
        // A refusal is terminal for the whole shared account. Every later
        // admission (a charge, a fresh attempt or a reconstruction sharing
        // the account) is refused and the first cause is preserved.
        if self.latch.get().is_some() {
            return Err(rawr_runtime::host::Error::Allocation);
        }
        let axis = match (items, bytes) {
            (Some(_), Some(_)) => return Ok(()),
            (None, _) => Axis::Items,
            (Some(_), None) => Axis::Bytes,
        };
        // Of two scopes that refuse at once, the first to set the latch
        // keeps its cause.
        let _ = self.latch.set(Refusal { axis });
        Err(rawr_runtime::host::Error::Allocation)
    }
}

/// The importer's contract allocation, charged as the runtime's
/// [`ImportAllocation`]: a charge the contract refuses, over a limit or
/// past what can be represented, is the runtime's allocation refusal,
/// which keeps the limit's axis and amounts ([`refusal`]).
pub(crate) struct Contract<'a>(&'a mut rawr_import_model::contract::Allocation);

impl<'a> Contract<'a> {
    /// `allocation`, charged as the runtime's [`ImportAllocation`].
    pub(crate) fn new(allocation: &'a mut rawr_import_model::contract::Allocation) -> Self {
        Self(allocation)
    }
}

impl ImportAllocation for Contract<'_> {
    fn retain_checked(
        &mut self,
        items: Option<usize>,
        bytes: Option<usize>,
    ) -> Result<(), rawr_runtime::host::Error> {
        self.0.retain_checked(items, bytes).map_err(refusal)
    }
}

/// The runtime's refusal for the importer's `error`: a limit keeps its axis
/// and amounts, and any other refusal is the runtime's allocation refusal.
pub(crate) fn refusal(error: Error) -> rawr_runtime::host::Error {
    match error {
        Error::Limit {
            resource,
            limit,
            actual,
        } => rawr_runtime::host::Error::Limit {
            resource,
            limit,
            actual,
        },
        _ => rawr_runtime::host::Error::Allocation,
    }
}

impl fmt::Debug for Attempt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Attempt")
            .field("retains_native", &self.baseline.is_some())
            .finish_non_exhaustive()
    }
}
