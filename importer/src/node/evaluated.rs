//! A model value beside the chain of the node whose evaluation gave it.

use super::{read_set, Chain, Error, Validated, Value};

/// A model value beside the chain of the node whose evaluation gave it.
///
/// Only node evaluation makes one: each constructor takes the validated node
/// output the value was read from, so the chain is born beside its value and
/// the two never part. Readers borrow the value; a join borrows the chain as
/// its parent.
pub struct Evaluated<T> {
    value: T,
    chain: Chain,
}

impl<T> Evaluated<T> {
    /// `value`, read from `node`, a current node of the store `context` opens.
    pub(crate) fn validated<K: Value>(
        context: crate::context::Context,
        node: &Validated<K>,
        value: T,
    ) -> Self {
        Self {
            value,
            chain: Chain::validated(context, node),
        }
    }

    /// `value`, read from `node`, whose ancestry `retention` keeps.
    pub(crate) fn validated_retained<K: Value>(
        context: crate::context::Context,
        node: &Validated<K>,
        retention: read_set::Retention,
        value: T,
    ) -> Result<Self, Error> {
        Ok(Self {
            value,
            chain: Chain::validated_retained(context, node, retention)?,
        })
    }

    /// `value`, read from `node`, which was evaluated under `parent`.
    #[cfg(test)]
    pub(crate) fn child<K: Value>(parent: &Chain, node: &Validated<K>, value: T) -> Self {
        Self {
            value,
            chain: parent.child(node),
        }
    }

    /// Pair `value` with `chain`, a parent no evaluation of `value` gave.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[must_use]
    pub fn fixture(value: T, chain: Chain) -> Self {
        Self { value, chain }
    }

    /// Borrow the value.
    #[must_use]
    pub const fn value(&self) -> &T {
        &self.value
    }

    /// Borrow the chain of the value's node, the parent of a join.
    #[must_use]
    pub const fn chain(&self) -> &Chain {
        &self.chain
    }
}
