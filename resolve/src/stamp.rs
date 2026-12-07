//! A unit's resolution stamp (#2698): a value its resolution keeps while
//! what the program holds of the unit stays as it was, and that moves
//! when it may have changed. A later pass that keeps what it read of a
//! source reuses it while the source's stamp is the one it read.
//!
//! Stamps are minted from one counter per process, so two resolutions
//! that may differ never share one. They are never written to disk: a
//! respawned runner's stamps are its own, and it reads nothing an earlier
//! runner kept by them.

use std::sync::atomic::{AtomicU64, Ordering};

/// The stamp of one unit's resolution.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Stamp(u64);

impl Stamp {
    /// A stamp no resolution holds yet.
    pub fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::Stamp;

    #[test]
    fn each_fresh_stamp_is_new() {
        let first = Stamp::fresh();
        let second = Stamp::fresh();
        assert_ne!(first, second);
        assert_eq!(first, first);
    }
}
