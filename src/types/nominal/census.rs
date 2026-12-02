//! Which script types the process holds a value of (#1746). Each value of
//! a script type counts itself in its type's [`Entry`] while it lives,
//! and every generation of the process counts the values it makes in the
//! same entry, so a save that removes a type or changes its fields asks
//! one count whether anything still holds a value of it: the program's
//! state, a value native code holds as a handle, a pending task or a
//! captured closure. The count is kept where values are made and
//! dropped, so a save walks no value to learn that. A save that rewrites
//! the live values of a type whose fields changed checks that its walk
//! found as many as the count says live (#2026).

use crate::type_def;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// The count of one script type's live values, which every model of the
/// process shares and each value adds itself to.
#[derive(Clone)]
pub(crate) struct Entry(Arc<AtomicUsize>);

type Entries = HashMap<type_def::Identity, Entry>;

/// Each script type's entry, by its identity, for the process's life: a
/// type keeps its count whatever generation makes its values.
static ENTRIES: std::sync::LazyLock<std::sync::Mutex<Entries>> =
    std::sync::LazyLock::new(std::sync::Mutex::default);

fn with_entries<R>(work: impl FnOnce(&mut Entries) -> R) -> R {
    work(
        &mut ENTRIES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
}

impl Entry {
    /// The entry of the script type `identity`, which every model of the
    /// process shares.
    pub(crate) fn of(identity: &type_def::Identity) -> Self {
        with_entries(|entries| entries.entry(identity.clone()).or_default().clone())
    }

    /// Counts a new value of this type.
    pub(crate) fn enter(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }

    /// Counts a value of this type gone.
    pub(crate) fn leave(&self) {
        self.0.fetch_sub(1, Ordering::Release);
    }

    fn live(&self) -> usize {
        self.0.load(Ordering::Acquire)
    }
}

impl Default for Entry {
    fn default() -> Self {
        Self(Arc::new(AtomicUsize::new(0)))
    }
}

/// The values a check of the values that live leaves out, by their type:
/// those of the statics a swap leaves behind (#2519), set [`aside`].
static ASIDE: std::sync::Mutex<Option<HashMap<type_def::Identity, usize>>> =
    std::sync::Mutex::new(None);

/// What `run` gives, while every count leaves out `aside`, values of each
/// script type that no longer live for the program though they aren't
/// dropped yet.
#[cfg(feature = "rust-import")]
pub(crate) fn aside<R>(aside: HashMap<type_def::Identity, usize>, run: impl FnOnce() -> R) -> R {
    let set = |counts| {
        *ASIDE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = counts;
    };
    set(Some(aside));
    let ran = run();
    set(None);
    ran
}

/// Whether a value of the script type `identity` lives in this process.
#[must_use]
pub(crate) fn holds(identity: &type_def::Identity) -> bool {
    count(identity) > 0
}

/// How many values of the script type `identity` live in this process.
#[must_use]
pub(crate) fn count(identity: &type_def::Identity) -> usize {
    let held = with_entries(|entries| entries.get(identity).map_or(0, Entry::live));
    let aside = ASIDE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .and_then(|aside| aside.get(identity).copied())
        .unwrap_or(0);
    held.saturating_sub(aside)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_is_held_while_a_value_counts_in_its_entry() {
        let identity = type_def::Identity::Script(type_def::Key::new(
            "census".into(),
            Box::default(),
            "Held".into(),
        ));
        assert!(!holds(&identity));
        let entry = Entry::of(&identity);
        let again = Entry::of(&identity);
        assert!(!holds(&identity));
        entry.enter();
        again.enter();
        assert!(holds(&identity));
        entry.leave();
        assert!(holds(&identity));
        again.leave();
        assert!(!holds(&identity));
    }
}
