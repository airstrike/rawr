//! The selected ledger a stored API writes beside its canonical body
//! (#2167).
//!
//! A graph's canonical body holds every definition, implementation and
//! binding its build's sidecars gave, and its selected ledgers keep the
//! definitions and implementations the closure retained: the same values.
//! A stored API writes each of them once, in the body. The selected ledger
//! names the definitions and implementations it keeps as runs of their
//! places in the body. The body and the selected ledger name their
//! re-export hops and units by key (`keyed::Tables`), and the selected
//! ledger's tables hold only the ones the body's do not.

use std::ops::Range;

use serde::Serialize;

use super::{layout, Error, Graph, Result};
use rawr_import_vocabulary::api::{keyed, ledger, model};

/// Where a graph's selected ledgers sit in its canonical body.
#[derive(Clone, Default)]
pub struct Places {
    /// The re-export hops and units the body names, by key.
    tables: keyed::Tables,
    /// The kept definitions, as runs of their places in the body's.
    definitions: Box<[Range<u32>]>,
    /// The kept implementations, as runs of their places in the body's.
    implementations: Box<[Range<u32>]>,
}

/// The selected ledger as the store writes it: support in source order
/// (`layout`).
#[derive(Serialize)]
struct Written<'graph> {
    #[serde(with = "rawr_import_vocabulary::hex::option")]
    universe: Option<[u8; 32]>,
    definitions: &'graph [Range<u32>],
    implementations: &'graph [Range<u32>],
    scalar_predicate_proofs: &'graph [model::ScalarPredicateProof],
    support: &'graph [&'graph ledger::Support],
    index: &'graph [ledger::Index],
    bindings: &'graph [ledger::Binding],
    roots: &'graph [ledger::Root],
    rejections: &'graph [ledger::Rejection],
}

impl Places {
    /// The places of the ledgers selected from a body whose hops and units
    /// `tables` names: `definitions` and `implementations` say, for each of the
    /// body's in its order, whether it is kept.
    ///
    /// # Errors
    ///
    /// [`Error::Extraction`] when a body holds 2^32 entries or more.
    pub fn new(
        tables: keyed::Tables,
        definitions: impl IntoIterator<Item = bool>,
        implementations: impl IntoIterator<Item = bool>,
    ) -> Result<Self> {
        Ok(Self {
            tables,
            definitions: runs(definitions)?,
            implementations: runs(implementations)?,
        })
    }

    /// The places of a graph whose body is its selected ledgers and names
    /// their hops and units in `tables`.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) fn whole(
        tables: keyed::Tables,
        definitions: usize,
        implementations: usize,
    ) -> Result<Self> {
        Self::new(
            tables,
            std::iter::repeat_n(true, definitions),
            std::iter::repeat_n(true, implementations),
        )
    }

    /// The selected ledger of `graph`, whose body these places are in.
    pub(super) fn encode(&self, graph: &Graph) -> Result<Vec<u8>> {
        if length(&self.definitions) != Some(graph.definitions.len())
            || length(&self.implementations) != Some(graph.implementations.len())
        {
            return Err(Error::Extraction {
                code: "stored-api-places",
                reason: "the selected ledgers differ from their places in the body".into(),
            });
        }
        let mut support = super::references(&graph.support)?;
        layout::support(&mut support, &graph.definitions, &graph.implementations);
        let written = Written {
            universe: graph.universe,
            definitions: &self.definitions,
            implementations: &self.implementations,
            scalar_predicate_proofs: &graph.scalar_predicate_proofs,
            support: &support,
            index: &graph.index,
            bindings: &graph.bindings,
            roots: &graph.roots,
            rejections: &graph.rejections,
        };
        let (encoded, taken) = self.tables.write(|| super::semantic::encode_once(&written));
        let mut encoded = encoded?;
        taken
            .close(&self.tables, &mut encoded)
            .map_err(|error| Error::Extraction {
                code: "semantic-api-encoding",
                reason: error.to_string().into_boxed_str(),
            })?;
        Ok(encoded)
    }
}

/// The runs of places whose `kept` is true.
fn runs(kept: impl IntoIterator<Item = bool>) -> Result<Box<[Range<u32>]>> {
    let mut runs: Vec<Range<u32>> = Vec::new();
    for (place, kept) in kept.into_iter().enumerate() {
        if !kept {
            continue;
        }
        let place = u32::try_from(place).map_err(|_| Error::Extraction {
            code: "stored-api-places",
            reason: "a body holds 2^32 entries or more".into(),
        })?;
        match runs.last_mut() {
            Some(run) if run.end == place => run.end += 1,
            _ => runs.push(place..place + 1),
        }
    }
    Ok(runs.into_boxed_slice())
}

/// How many places `runs` name.
fn length(runs: &[Range<u32>]) -> Option<usize> {
    runs.iter()
        .try_fold(0_usize, |sum, run| sum.checked_add(run.len()))
}
