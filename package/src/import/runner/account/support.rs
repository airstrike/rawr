//! One original contribution shared by executable and closure-captured support.

use std::sync::{Arc, OnceLock};

use rawr_runtime::host::ImportAllocation;
use rawr_runtime::keep::Keep;

use super::{Attempt, Receipt};

/// Private construction retains the attempt up to its single completion.
///
/// Its receipt's cell is kept by one `Keep`, which the executable and each
/// closure-captured copy of the support clone, so cloning retains the same
/// contribution without refunding any part. The cell never points back to
/// an executable, AST, module or support model.
pub(crate) struct Pending {
    allocation: Attempt,
    receipt: Arc<OnceLock<Receipt>>,
    keep: Keep,
}

/// Completion is consumed by the executable that was lowered with this
/// contribution's keep.
pub(crate) struct Completed {
    keep: Keep,
}

impl Pending {
    pub(crate) fn transform(allocation: Attempt) -> Self {
        let receipt = Arc::new(OnceLock::new());
        let keep = Keep::new(Arc::clone(&receipt));
        Self {
            allocation,
            receipt,
            keep,
        }
    }

    pub(crate) fn finish(self) -> Completed {
        let Self {
            allocation,
            receipt,
            keep,
        } = self;
        receipt
            .set(allocation.finish())
            .expect("only the consumed support construction can complete its receipt");
        Completed { keep }
    }
}

impl Completed {
    /// Checks that `kept`, what an executable keeps of the support it was
    /// lowered with, is this contribution.
    ///
    /// # Panics
    ///
    /// Panics if the executable keeps no support or another contribution's.
    pub(crate) fn require(self, kept: Option<&Keep>) {
        let kept = kept.expect("private imported lowering retains its original support owner");
        assert!(
            self.keep.same_as(kept),
            "support completion must belong to the same lowered executable",
        );
    }
}

impl ImportAllocation for Pending {
    fn retain_checked(
        &mut self,
        items: Option<usize>,
        bytes: Option<usize>,
    ) -> Result<(), rawr_runtime::host::Error> {
        self.allocation.retain_checked(items, bytes)
    }

    fn support_owner(&self) -> Option<Keep> {
        Some(self.keep.clone())
    }
}

#[cfg(test)]
mod tests;
