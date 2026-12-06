//! Request-local profile authority, before the actual renderer consumes inputs.

/// The profile proof a runner is generated from: one no node evaluated,
/// such as the neutral proof, or one beside its generated-profile node.
#[allow(
    clippy::large_enum_variant,
    reason = "one per request and per manifest, moved whole; boxing would allocate per request"
)]
pub(crate) enum Current {
    Plain(rawr_import_model::profile::Proof),
    Evaluated(crate::node::Evaluated<rawr_import_model::profile::Proof>),
}

impl Current {
    pub(crate) const fn value(&self) -> &rawr_import_model::profile::Proof {
        match self {
            Self::Plain(value) => value,
            Self::Evaluated(evaluated) => evaluated.value(),
        }
    }

    /// The generated-profile node, the parent of the runner's joins.
    pub(crate) const fn chain(&self) -> Option<&crate::node::Chain> {
        match self {
            Self::Plain(_) => None,
            Self::Evaluated(evaluated) => Some(evaluated.chain()),
        }
    }
}

// Historical is boxed; boxing the usual Current proof too would allocate per request.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Profile {
    Current(Current),
    /// Boxed: a cached replay is the cold path, and the pair is large.
    Historical(Box<crate::composition::profile::Pair>),
}

impl From<rawr_import_model::profile::Proof> for Profile {
    fn from(value: rawr_import_model::profile::Proof) -> Self {
        Self::Current(Current::Plain(value))
    }
}

impl From<crate::node::Evaluated<rawr_import_model::profile::Proof>> for Profile {
    fn from(value: crate::node::Evaluated<rawr_import_model::profile::Proof>) -> Self {
        Self::Current(Current::Evaluated(value))
    }
}

impl Profile {
    pub(crate) const fn value(&self) -> &rawr_import_model::profile::Proof {
        match self {
            Self::Current(current) => current.value(),
            Self::Historical(pair) => pair.proof.value(),
        }
    }
    pub(crate) const fn node_chain(&self) -> Option<&crate::node::Chain> {
        match self {
            Self::Current(current) => current.chain(),
            Self::Historical(_) => None,
        }
    }
    pub(crate) fn into_current(self) -> Result<Current, super::request::Error> {
        match self {
            Self::Current(current) => Ok(current),
            Self::Historical(_) => Err(super::request::drift(
                "historical profile escaped renderer boundary",
            )),
        }
    }
}
