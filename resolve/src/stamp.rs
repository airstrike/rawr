//! A unit's resolution stamp (#2698): a value its resolution keeps while
//! what the program holds of the unit stays as it was, and that moves
//! when it may have changed. A later pass that keeps what it read of a
//! source reuses it while the source's stamp is the one it read.
//!
//! Stamps are minted from one counter per process, so two resolutions
//! that may differ never share one. A piece that joins a compile holds
//! what its content says, so each piece of the same content shares the
//! one stamp its process minted for that content ([`Stamp::of_piece`]).
//! They are never written to disk: a respawned runner's stamps are its
//! own, and it reads nothing an earlier runner kept by them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

/// The stamp of one unit's resolution.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Stamp(u64);

impl Stamp {
    /// A stamp no resolution holds yet.
    pub fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    /// The stamp of a piece whose content, everything the program holds
    /// of it, is written as `content`: the one this process minted for
    /// that content, or a fresh one. A later compile that joins the same
    /// piece keeps what it read of it, as a resolved unit whose stamp
    /// holds does (#2698).
    pub fn of_piece(content: String) -> Self {
        static PIECES: Mutex<Option<HashMap<String, Stamp>>> = Mutex::new(None);
        let mut pieces = PIECES.lock().unwrap_or_else(PoisonError::into_inner);
        *pieces
            .get_or_insert_with(HashMap::new)
            .entry(content)
            .or_insert_with(Self::fresh)
    }
}

#[cfg(test)]
mod tests {
    use super::Stamp;

    /// A piece's stamp is its content's: the same content shares one,
    /// and other content has another.
    #[test]
    fn a_pieces_stamp_is_its_contents() {
        let first = Stamp::of_piece("piece|a".to_owned());
        assert_eq!(first, Stamp::of_piece("piece|a".to_owned()));
        assert_ne!(first, Stamp::of_piece("piece|b".to_owned()));
    }

    #[test]
    fn each_fresh_stamp_is_new() {
        let first = Stamp::fresh();
        let second = Stamp::fresh();
        assert_ne!(first, second);
        assert_eq!(first, first);
    }
}
