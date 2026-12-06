//! A resident compiler result bound to one live owner and original hot attempt.

/// Only the prepared branch owns a candidate awaiting commit or abort.
// Boxing `Prepared` would change this public, exhaustively matched contract.
#[allow(clippy::large_enum_variant)]
pub enum Outcome {
    Prepared(Prepared),
    /// The running program's compiler found a native use its build doesn't
    /// cover.
    NeedsPreparation,
    /// The running program compiles no save in place: it hasn't started, or
    /// its owner never sent the inputs it watches.
    Unstarted,
    Source(Box<str>),
    Obsolete,
    Resource(Box<str>),
    /// The running program can't take the generation, for this reason
    /// (D553.6): it restarts, and no native build is prepared for it.
    Refused(Box<str>),
}

/// Actual child compilation plus the exact current Rawr-file witness.
#[must_use = "resident preparation must be committed or aborted"]
pub struct Prepared {
    pub(crate) previous: rawr_import_model::supervisor::GenerationKey,
    pub(crate) next: rawr_import_model::supervisor::GenerationKey,
    pub(crate) nonce: [u8; 16],
    pub(crate) route: rawr_import_model::profile::activation::Route,
    pub(crate) freshness: crate::supervisor::snapshot::attempt::Freshness,
}

impl Prepared {
    /// Revalidate the exact snapshot using this attempt's cumulative budget.
    pub fn revalidate(&self) -> Result<(), crate::node::Error> {
        self.freshness.revalidate()
    }

    pub(crate) fn identity(&self) -> [u8; 48] {
        let mut identity = [0; 48];
        identity[..32].copy_from_slice(self.next.as_bytes());
        identity[32..].copy_from_slice(&self.nonce);
        identity
    }
}
