//! A published API value beside what proves it current.

use super::{Captured, Extracted, Graph};
use crate::node;

/// A published API value beside what proves it current: the proof of the
/// build inputs its graph was extracted from and, when the node store
/// evaluated it, the chain of the graph's API node.
///
/// Publication makes one from a captured graph, and classification turns a
/// graph's into the contract's that holds the same graph. The value never
/// leaves it but through such a transformation; readers borrow it.
pub struct Fresh<T = Graph<Extracted>> {
    value: T,
    input: crate::input::proof::Proof,
    api: Option<node::Chain>,
}

impl Fresh {
    /// `graph`, published under `input`, the proof of its build inputs,
    /// with no API node: an extraction the node store didn't evaluate.
    pub(crate) fn published(graph: Graph<Captured>, input: crate::input::proof::Proof) -> Self {
        Self {
            value: graph.publish(),
            input,
            api: None,
        }
    }

    /// `graph`, published under `input` beside `api`, its API node, a
    /// current node of the store `context` opens.
    #[cfg(feature = "rustc-driver")]
    pub(crate) fn evaluated<K: node::Value>(
        graph: Graph<Captured>,
        input: crate::input::proof::Proof,
        context: crate::context::Context,
        api: &node::Validated<K>,
    ) -> Self {
        Self {
            value: graph.publish(),
            input,
            api: Some(node::Chain::validated(context, api)),
        }
    }

    /// [`evaluated`](Self::evaluated), with the API node's ancestry
    /// `retention` keeps.
    #[cfg(feature = "rustc-driver")]
    pub(crate) fn evaluated_retained<K: node::Value>(
        graph: Graph<Captured>,
        input: crate::input::proof::Proof,
        context: crate::context::Context,
        api: &node::Validated<K>,
        retention: node::read_set::Retention,
    ) -> Result<Self, node::Error> {
        Ok(Self {
            value: graph.publish(),
            input,
            api: Some(node::Chain::validated_retained(context, api, retention)?),
        })
    }

    /// A fixture graph under the fixture proof, beside `api`, a parent no
    /// evaluation of the graph gave.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[must_use]
    pub fn fixture(graph: Graph<Extracted>, api: Option<node::Chain>) -> Self {
        Self {
            value: graph,
            input: crate::input::proof::Proof::fixture(),
            api,
        }
    }
}

impl<T> Fresh<T> {
    /// The value transformed into one that holds it, such as the contract
    /// classified from the graph, under the same evidence. The API node is
    /// lent to the transformation, whose node is its child.
    pub(crate) fn transform<U, E>(
        self,
        transform: impl FnOnce(T, Option<&node::Chain>) -> Result<U, E>,
    ) -> Result<Fresh<U>, E> {
        Ok(Fresh {
            value: transform(self.value, self.api.as_ref())?,
            input: self.input,
            api: self.api,
        })
    }

    /// The value without its evidence, for a test that reads only the
    /// value: nothing pairs it with evidence again.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[must_use]
    pub fn into_value(self) -> T {
        self.value
    }

    /// Borrow the value.
    #[must_use]
    pub const fn value(&self) -> &T {
        &self.value
    }

    /// The content identity of the exact normal-build inputs sealed at
    /// publication.
    #[must_use]
    pub const fn freshness_fingerprint(&self) -> crate::input::fingerprint::Fingerprint {
        self.input.fingerprint()
    }

    /// Borrow the API node, when the node store evaluated the graph.
    #[must_use]
    pub const fn api_chain(&self) -> Option<&node::Chain> {
        self.api.as_ref()
    }

    /// Consume the value and hand its build inputs' proof to runner
    /// generation.
    #[must_use]
    pub fn into_native_proof(self) -> crate::input::proof::Proof {
        self.input
    }
}
