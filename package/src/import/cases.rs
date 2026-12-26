//! The host registry's case lists, each converted once for every signature
//! that names it (`representability::converted`): a relation's cases are
//! every impl of its trait, and each signature of the trait held its own
//! copy of them as patterns.

use rawr_import_vocabulary::classify::representability::{converted, signature};
use rawr_runtime::host;

/// Each classified relation's and projection's case list as host patterns,
/// held through one install.
#[derive(Default)]
pub(super) struct Converted {
    /// A relation's cases: those that can be patterns.
    pub(super) relations: converted::Converted<signature::Case, super::Cases>,
    /// A projection's cases: `None` when one of them can't be a pattern.
    pub(super) projections: converted::Converted<converted::Pair, Option<Projections>>,
}

/// A projection's cases as host patterns.
type Projections = rawr_runtime::Shared<[(host::signature::Pattern, host::signature::Pattern)]>;
