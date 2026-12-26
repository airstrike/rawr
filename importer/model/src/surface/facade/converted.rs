//! The facade's case lists, each converted once for every signature that
//! names it (`representability::converted`).

use std::sync::Arc;

use rawr_import_vocabulary::classify::representability::{converted, signature};

use super::cases::Pair;
use super::Case;

/// Each classified relation's and projection's case list as the facade
/// writes it, held through one facade build.
#[derive(Default)]
pub(crate) struct Converted {
    /// A relation's cases: those the facade can write.
    pub(super) relations: converted::Converted<signature::Case, Arc<[Case]>>,
    /// A projection's cases: `None` when one of them can't be written.
    pub(super) projections: converted::Converted<converted::Pair, Option<Arc<[Pair]>>>,
}
