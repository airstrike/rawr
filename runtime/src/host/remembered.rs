//! What a registry was asked and answered, remembered for as long as the
//! registry is unchanged.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The answers to one question of a registry, each by what was asked. A
/// program's bodies ask the same of the same path again and again, and
/// each answer reads the paths of every facade. A registry that changes
/// forgets them all ([`Self::forget`]).
pub(super) struct Remembered<K, V>(Mutex<Option<Answers<K, V>>>);

/// Each answer by what was asked: `None` before the first, as a registry
/// is made in a constant.
type Answers<K, V> = HashMap<K, V, ahash::RandomState>;

impl<K, V> Remembered<K, V> {
    pub(super) const fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn answers(&self) -> MutexGuard<'_, Option<Answers<K, V>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drop every answer, as the registry they were read from changes.
    pub(super) fn forget(&self) {
        *self.answers() = None;
    }

    /// How many answers are held.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.answers().as_ref().map_or(0, HashMap::len)
    }
}

impl<K: Eq + Hash, V: Clone> Remembered<K, V> {
    /// The answer to `asked`, as `find` gives it the first time.
    pub(super) fn answer(&self, asked: &K, find: impl FnOnce() -> V) -> V
    where
        K: Clone,
    {
        if let Some(found) = self.answers().as_ref().and_then(|known| known.get(asked)) {
            return found.clone();
        }
        // Not held while `find` runs, which may ask the same question of
        // another path.
        let found = find();
        self.answers()
            .get_or_insert_default()
            .insert(asked.clone(), found.clone());
        found
    }
}

/// A copy of a registry asks its own questions again.
impl<K, V> Clone for Remembered<K, V> {
    fn clone(&self) -> Self {
        Self::new()
    }
}

impl<K, V> std::fmt::Debug for Remembered<K, V> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Remembered")
    }
}
