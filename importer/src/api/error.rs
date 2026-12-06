//! What the API graph's own transformations refuse.

/// A failure of the API graph's own transformations: sealing, framing or
/// encoding a graph, or the account they charge refusing work.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The ledgers or encodings rawr's driver gave don't hold together: a
    /// bug in rawr, never in the program, so it says so as rustc's own ICEs
    /// do.
    #[error("internal error: rawr misread rustc's output (`{code}`): {reason}")]
    Extraction {
        /// Stable machine-readable rejection code.
        code: &'static str,
        /// Positioned or identity-bearing rejection detail.
        reason: Box<str>,
    },

    /// Owned graph storage could not be allocated.
    #[error("failed to allocate {operation}: {source}")]
    Allocation {
        /// The owned value whose capacity could not be reserved.
        operation: &'static str,
        /// Original allocator or capacity-overflow failure.
        #[source]
        source: std::collections::TryReserveError,
    },

    /// A bounded graph resource exceeded its sealed limit.
    #[error("{resource} exceeded limit {limit} with observed size {actual}")]
    Limit {
        /// The bounded resource.
        resource: &'static str,
        /// The configured maximum.
        limit: usize,
        /// The observed size.
        actual: usize,
    },

    /// The account refused work: an allocator failure or a checked count
    /// that overflowed latched it, and a latched account does no more.
    #[error("the API account refused {operation}: an allocation failed or a count overflowed")]
    Refused {
        /// The charge the account refused.
        operation: &'static str,
    },
}

impl Error {
    /// The invariant this failure breaks, when only a rawr bug can cause it.
    #[must_use]
    pub fn invariant(&self) -> Option<String> {
        match self {
            Self::Extraction { code, reason } => {
                Some(format!("rawr misread rustc's output (`{code}`): {reason}"))
            }
            Self::Allocation { .. } | Self::Limit { .. } | Self::Refused { .. } => None,
        }
    }
}
