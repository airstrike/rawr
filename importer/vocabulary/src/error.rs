//! What the vocabulary's constructors refuse: the identities, instances,
//! constants and applications the lowering and the resolver build. The
//! model's `surface::Error` and `classify::Error` convert from it.

/// A vocabulary value that could not be built.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("cannot allocate an importer vocabulary value")]
    Allocation,
    #[error("an index exceeds the versioned u32 schema")]
    IndexOverflow,
    #[error("instance arguments do not match the selected declaration")]
    InstanceMismatch,
    #[error("instance leaves a generic argument unconstrained")]
    UnconstrainedGeneric,
    #[error("{resource} exceeded limit {limit} with observed size {actual}")]
    Limit {
        resource: &'static str,
        limit: usize,
        actual: usize,
    },
    #[error("cannot encode or decode a canonical vocabulary value")]
    Encoding,
}

impl From<rawr_identity::Allocation> for Error {
    fn from(_: rawr_identity::Allocation) -> Self {
        Self::Allocation
    }
}
