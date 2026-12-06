//! A keep-alive the runtime holds for a higher tier without reading it.

use std::fmt;
use std::sync::Arc;

/// An allocation a higher tier owns, kept alive while a runtime value
/// holds this.
///
/// The runtime never reads what it keeps. The tier that owns the
/// allocation makes one `Keep` of it and clones that, so two keeps name
/// the same allocation exactly when [`Keep::same_as`] says so.
#[derive(Clone)]
pub struct Keep(Arc<dyn Send + Sync>);

impl Keep {
    /// A keep-alive of `allocation`. Every keep made from a clone of the
    /// same `Arc` names the same allocation.
    pub fn new<T: Send + Sync + 'static>(allocation: Arc<T>) -> Self {
        Self(allocation)
    }

    /// Whether `other` keeps the same allocation as this.
    #[must_use]
    pub fn same_as(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for Keep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Keep(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::Keep;
    use std::sync::Arc;

    #[test]
    fn a_keep_is_the_same_as_its_clones_and_no_other_allocation() {
        let allocation = Arc::new(41_u8);
        let keep = Keep::new(Arc::clone(&allocation));
        assert!(keep.same_as(&keep.clone()));
        assert!(keep.same_as(&Keep::new(allocation)));
        assert!(!keep.same_as(&Keep::new(Arc::new(41_u8))));
    }
}
