//! The empty scope a script call runs in, kept for this thread's next call
//! once the call ends, so a call allocates no scope of its own.

use crate::Scope;
use std::cell::RefCell;
use std::ops::{Deref, DerefMut};

/// How many ended calls' scopes a thread keeps.
const KEPT: usize = 64;

thread_local! {
    static KEPT_SCOPES: RefCell<Vec<Scope<'static>>> = const { RefCell::new(Vec::new()) };
}

/// An empty scope for one call, given back to the thread when dropped.
pub(crate) struct Pooled<'a>(Scope<'a>);

impl Pooled<'_> {
    /// An empty scope: one an ended call left, or a new one.
    pub(crate) fn take() -> Self {
        let kept = KEPT_SCOPES
            .try_with(|kept| kept.try_borrow_mut().ok()?.pop())
            .ok()
            .flatten();
        Self(kept.unwrap_or_default())
    }
}

impl<'a> Deref for Pooled<'a> {
    type Target = Scope<'a>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Pooled<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for Pooled<'_> {
    fn drop(&mut self) {
        let mut scope = std::mem::take(&mut self.0).detached();
        scope.rewind(0);
        let _ = KEPT_SCOPES.try_with(|kept| {
            if let Ok(mut kept) = kept.try_borrow_mut()
                && kept.len() < KEPT
            {
                kept.push(scope);
            }
        });
    }
}
