//! What a value a runner keeps on disk names of the process that made it
//! (#1638): a Rust type by its `TypeId`, a facade by its root, an adapter
//! by the runner's carrier, a text the program holds for as long as it
//! runs.

pub(crate) mod carrier;
pub mod cases;
pub(crate) mod fingerprint;
pub(crate) mod identifier;
pub mod text;
pub(crate) mod type_id;

use crate::Shared;
use std::any::TypeId;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

thread_local! {
    /// What a write or a read under way knows (`Known::within`).
    static KNOWN: RefCell<Option<Known>> = const { RefCell::new(None) };
    /// Whether the write under way is a digest's (`digesting`).
    static DIGESTING: Cell<bool> = const { Cell::new(false) };
}

/// What `write` gives, each value it writes meanwhile written whole, for a
/// digest of it that no read decodes: a type by its text, whether a read
/// knows it or not, and a carrier by its identity.
pub fn digesting<R>(write: impl FnOnce() -> R) -> R {
    /// Puts back how values were written before, as `write` ends or
    /// unwinds.
    struct Restore(bool);

    impl Drop for Restore {
        fn drop(&mut self) {
            DIGESTING.set(self.0);
        }
    }

    let _restore = Restore(DIGESTING.replace(true));
    write()
}

/// Whether the write under way is a digest's.
fn is_digesting() -> bool {
    DIGESTING.get()
}

/// What a stored value may name: the runtime's own value types and the
/// types an engine's facades link, by their `TypeId`s' texts, the engine's
/// facades, by their roots, and its runner's carrier.
#[derive(Clone)]
pub struct Known {
    types: Shared<BTreeMap<Box<str>, TypeId>>,
    facades: Shared<BTreeMap<Box<str>, crate::host::facade::Fingerprint>>,
    carrier: Option<[u8; 32]>,
}

impl Known {
    /// The types `types` names, the facades `facades`, and the identity
    /// of the carrier `carrier`.
    pub fn new<'f>(
        types: impl IntoIterator<Item = TypeId>,
        facades: impl IntoIterator<Item = &'f crate::host::facade::Dependency>,
        carrier: Option<[u8; 32]>,
    ) -> Self {
        Self {
            types: Shared::new(
                types
                    .into_iter()
                    .map(|type_id| (type_id::text(type_id).into_boxed_str(), type_id))
                    .collect(),
            ),
            facades: Shared::new(
                facades
                    .into_iter()
                    .map(|facade| (facade.root().into(), facade.fingerprint().clone()))
                    .collect(),
            ),
            carrier,
        }
    }

    /// These, and `facade` besides: a read of facades kept in the order
    /// they were installed knows each one before it (#2735). The facades
    /// are copied only while another `Known` shares them.
    #[must_use]
    pub fn with_facade(mut self, facade: &crate::host::facade::Dependency) -> Self {
        Shared::make_mut(&mut self.facades)
            .insert(facade.root().into(), facade.fingerprint().clone());
        self
    }

    /// What `f` gives, writing and reading what these know.
    /// What was known before is known again as `f` ends or unwinds.
    pub fn within<R>(&self, f: impl FnOnce() -> R) -> R {
        /// Puts back what was known before.
        struct Restore(Option<Known>);

        impl Drop for Restore {
            fn drop(&mut self) {
                KNOWN.set(self.0.take());
            }
        }

        let _restore = Restore(KNOWN.replace(Some(self.clone())));
        f()
    }
}

/// What `find` finds among what the write or read under way knows.
fn known<T>(find: impl FnOnce(&Known) -> Option<T>) -> Option<T> {
    KNOWN.with_borrow(|known| find(known.as_ref()?))
}

#[cfg(test)]
mod tests {
    use super::{known, Known};

    /// What is known inside a `within` that unwinds is known no more once
    /// the unwind is caught: what was known before is, and nothing is
    /// after the outermost ends.
    #[test]
    fn what_was_known_before_is_known_again_after_an_unwind() {
        let carrier = || known(|known| known.carrier);
        let knowing =
            |carrier: u8| Known::new(std::iter::empty(), std::iter::empty(), Some([carrier; 32]));
        knowing(1).within(|| {
            let unwound = std::panic::catch_unwind(|| {
                knowing(2).within(|| {
                    assert_eq!(carrier(), Some([2; 32]));
                    std::panic::resume_unwind(Box::new("unwound"));
                })
            });
            assert!(unwound.is_err());
            assert_eq!(carrier(), Some([1; 32]));
        });
        assert_eq!(carrier(), None);
    }
}
