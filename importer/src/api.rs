//! Phase-indexed canonical normal-build Rust API evidence.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
#[cfg(not(target_arch = "wasm32"))]
use sha2::{Digest as _, Sha256};

#[cfg(feature = "rustc-driver")]
use crate::cargo::{self, unit};
use crate::{Error, Result};

pub(crate) mod decode;
pub(crate) mod frame;
pub mod identity;
pub(crate) mod keyed;
pub(crate) mod layout;
pub mod ledger;
pub mod model;
pub(crate) mod reads;
pub(crate) mod recorded;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod selected;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod semantic;
pub(crate) mod units;

#[cfg(feature = "rustc-driver")]
pub(crate) mod cached;
#[cfg(feature = "rustc-driver")]
pub(crate) mod memo;
#[cfg(feature = "rustc-driver")]
pub(crate) mod retained;
#[cfg(feature = "rustc-driver")]
pub use retained::Continuation;
#[cfg(feature = "rustc-driver")]
pub use retained::{Deferred, Kept};

const CANONICALIZER_VERSION: u32 = 26;

/// The stored API product's schema: its codec with the versions the action
/// key carries, so an entry an older canonicalizer or extraction protocol
/// wrote has another schema and the store evicts it (#630).
#[cfg(any(test, feature = "rustc-driver"))]
pub(crate) const SCHEMA: u32 = crate::node::reader_schema(
    4,
    &[CANONICALIZER_VERSION, crate::extract::protocol::SCHEMA],
);

/// Uninhabited marker proving compiler sidecars were captured and canonicalized.
pub enum Captured {}

/// Uninhabited marker reserved for freshness-proven normal-build extraction.
///
/// ```compile_fail
/// let _ = rawr_import::api::Extracted {};
/// ```
pub enum Extracted {}

mod phase {
    pub trait Sealed {}
}

/// A closed compiler-evidence phase used by [`Graph`].
pub trait Phase: phase::Sealed {
    #[doc(hidden)]
    type Evidence;
}

impl phase::Sealed for Captured {}
impl Phase for Captured {
    type Evidence = ();
}

impl phase::Sealed for Extracted {}
impl Phase for Extracted {
    type Evidence = FreshEvidence;
}

/// Fresh input proof plus the optional current content-addressed API receipt.
#[doc(hidden)]
pub struct FreshEvidence {
    #[cfg(not(target_arch = "wasm32"))]
    input: crate::input::proof::Proof,
    chain: Option<crate::node_parts::Chain>,
}

/// A SHA-256 identity of canonical semantic API evidence.
///
/// ```compile_fail
/// let _ = rawr_import::api::Fingerprint([0; 32]);
/// ```
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Fingerprint([u8; 32]);

/// A phase-indexed immutable API proof bundle.
///
/// ```compile_fail
/// let _ = rawr_import::api::Graph::<rawr_import::api::Extracted> {};
/// ```
///
/// ```compile_fail
/// # fn clone_graph(graph: &rawr_import::api::Graph<rawr_import::api::Extracted>) {
/// let _: rawr_import::api::Graph<rawr_import::api::Extracted> = graph.clone();
/// # }
/// ```
pub struct Graph<P: Phase> {
    // The ledgers are shared, never copied: an owner that keeps a graph
    // between saves hands each save the same ledgers (#1822).
    invocations: Arc<[Invocation]>,
    definitions: Arc<[model::Definition]>,
    exports: Arc<[ledger::Path]>,
    implementations: Arc<[model::Implementation]>,
    scalar_predicate_proofs: Arc<[model::ScalarPredicateProof]>,
    support: Arc<[ledger::Support]>,
    anonymous: Arc<[ledger::AnonymousImport]>,
    /// Each demanded dependency's name index, outside the fingerprint.
    index: Arc<[ledger::Index]>,
    canonical: Arc<[u8]>,
    fingerprint: Fingerprint,
    semantic_fingerprint: Fingerprint,
    /// Where `canonical`'s body begins after its context and invocations,
    /// when known: a graph with one can be framed by another build's.
    head: Option<frame::Head>,
    stored: Option<StoredGraph>,
    universe: Option<[u8; 32]>,
    transaction: Usage,
    retained: Usage,
    evidence: P::Evidence,
    /// What the graph's ledgers give at the first ask, shared with the
    /// graph's copies.
    lookup: Arc<Memo>,
}

/// What a graph reads from its ledgers once, at the first ask.
#[derive(Default)]
struct Memo {
    /// Definitions and implementations by their identity's hash.
    lookup: std::sync::OnceLock<Lookup>,
    /// Each definition's semantic identity, by its index.
    surface: std::sync::OnceLock<Box<[crate::surface::identity::Definition]>>,
    /// Each implementation's semantic identity, by its index.
    implementations: std::sync::OnceLock<Box<[crate::surface::identity::Implementation]>>,
    /// Each entry's digest, for what a recorded read gave (`reads`).
    digests: reads::Digests,
}

/// Indexes of a graph's definitions and implementations keyed by rustc's
/// definition-path hash, so a lookup compares one hash instead of whole
/// unit identities.
#[derive(Default)]
struct Lookup {
    definitions: std::collections::HashMap<Box<str>, u32>,
    implementations: std::collections::HashMap<Box<str>, u32>,
    /// Each trait's implementations, by the trait's hash: one group, in
    /// graph order, for each trait identity of that hash, so a lookup
    /// compares the whole identity once, not once for each implementation.
    by_trait: Groups,
    /// Each nominal type's implementations, by the hash of the self type's
    /// definition, grouped as `by_trait` is.
    by_self: Groups,
    /// Each definition's relevant implementations, by its hash, in graph
    /// order.
    relevant: std::collections::HashMap<Box<str>, Box<[u32]>>,
    /// The implementations whose self type is one of their own parameters,
    /// in graph order.
    blankets: Box<[u32]>,
}

/// Implementation indices by an identity's hash, one group for each
/// identity of that hash.
type Groups = std::collections::HashMap<Box<str>, Box<[Box<[u32]>]>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Usage {
    pub(crate) items: usize,
    pub(crate) bytes: usize,
}

/// Allocation-free recursive ownership audit for an immutable Graph.
///
/// Fixed-size values are charged by the containing slice or box. Every
/// semantic node and owned string is one retained item; dynamically owned
/// storage contributes its exact byte length. A compiler unit is charged
/// once, where an identity first names it: every identity of one unit
/// shares it, as a stored graph's identities read back share each unit of
/// its table (#2166). A re-export hop is charged once the same way, where
/// an export first names it (#2169).
pub(crate) struct Retained {
    items: usize,
    bytes: usize,
    category: RetainedCategory,
    categories: [Usage; RetainedCategory::COUNT],
    /// The allocations of the units charged so far.
    allocations: std::collections::BTreeSet<*const identity::Unit>,
    /// The units charged so far. Two allocations of one unit are one
    /// unit, so a graph is charged the same whichever its identities share.
    units: std::collections::BTreeSet<Arc<identity::Unit>>,
    /// The allocations of the re-export hops charged so far.
    hop_allocations: std::collections::BTreeSet<*const ledger::Hop>,
    /// The re-export hops charged so far, each once, as for units.
    hops: std::collections::BTreeSet<Arc<ledger::Hop>>,
}

#[derive(Clone, Copy)]
pub(crate) enum RetainedCategory {
    Context,
    Invocation,
    Definition,
    Kind,
    Type,
    Predicate,
    Generic,
    Instantiation,
    Export,
    Implementation,
    Support,
    Anonymous,
    Canonical,
}

impl RetainedCategory {
    const COUNT: usize = 13;

    const fn index(self) -> usize {
        self as usize
    }
}

/// Fixed scalar decomposition of exact recursively retained Graph ownership.
#[cfg(feature = "rustc-driver")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RetainedEvidence {
    pub(crate) context: Usage,
    pub(crate) invocation: Usage,
    pub(crate) definition: Usage,
    pub(crate) kind: Usage,
    pub(crate) ty: Usage,
    pub(crate) predicate: Usage,
    pub(crate) generic: Usage,
    pub(crate) instantiation: Usage,
    pub(crate) export: Usage,
    pub(crate) implementation: Usage,
    pub(crate) support: Usage,
    pub(crate) anonymous: Usage,
    pub(crate) canonical: Usage,
    pub(crate) total: Usage,
}

#[cfg(feature = "rustc-driver")]
impl RetainedEvidence {
    pub(crate) fn category_sum(self) -> Option<Usage> {
        [
            self.context,
            self.invocation,
            self.definition,
            self.kind,
            self.ty,
            self.predicate,
            self.generic,
            self.instantiation,
            self.export,
            self.implementation,
            self.support,
            self.anonymous,
            self.canonical,
        ]
        .into_iter()
        .try_fold(Usage { items: 0, bytes: 0 }, |sum, category| {
            Some(Usage {
                items: sum.items.checked_add(category.items)?,
                bytes: sum.bytes.checked_add(category.bytes)?,
            })
        })
    }
}

impl Retained {
    const fn new() -> Self {
        Self {
            items: 0,
            bytes: 0,
            category: RetainedCategory::Context,
            categories: [Usage { items: 0, bytes: 0 }; RetainedCategory::COUNT],
            allocations: std::collections::BTreeSet::new(),
            units: std::collections::BTreeSet::new(),
            hop_allocations: std::collections::BTreeSet::new(),
            hops: std::collections::BTreeSet::new(),
        }
    }

    /// Charge `unit` the first time an identity names it.
    pub(crate) fn unit(&mut self, unit: &Arc<identity::Unit>) -> Option<()> {
        if !self.allocations.insert(Arc::as_ptr(unit)) || !self.units.insert(Arc::clone(unit)) {
            return Some(());
        }
        unit.retain(self)
    }

    /// Charge `hop` the first time an export names it.
    pub(crate) fn hop(&mut self, hop: &Arc<ledger::Hop>) -> Option<()> {
        if !self.hop_allocations.insert(Arc::as_ptr(hop)) || !self.hops.insert(Arc::clone(hop)) {
            return Some(());
        }
        hop.retain(self)
    }

    pub(crate) fn node(&mut self) -> Option<()> {
        self.items = self.items.checked_add(1)?;
        let category = &mut self.categories[self.category.index()];
        category.items = category.items.checked_add(1)?;
        Some(())
    }

    pub(crate) fn bytes(&mut self, bytes: usize) -> Option<()> {
        self.bytes = self.bytes.checked_add(bytes)?;
        let category = &mut self.categories[self.category.index()];
        category.bytes = category.bytes.checked_add(bytes)?;
        Some(())
    }

    pub(crate) fn category<T>(
        &mut self,
        category: RetainedCategory,
        retain: impl FnOnce(&mut Self) -> Option<T>,
    ) -> Option<T> {
        let previous = self.category;
        self.category = category;
        let result = retain(self);
        self.category = previous;
        result
    }

    pub(crate) fn string(&mut self, value: &str) -> Option<()> {
        self.node()?;
        self.bytes(value.len())
    }

    pub(crate) fn slice<T>(&mut self, values: &[T]) -> Option<()> {
        self.bytes(std::mem::size_of_val(values))
    }

    pub(crate) fn boxed<T>(&mut self) -> Option<()> {
        self.bytes(std::mem::size_of::<T>())
    }

    const fn usage(&self) -> Usage {
        Usage {
            items: self.items,
            bytes: self.bytes,
        }
    }

    fn categories_sum(&self) -> Option<Usage> {
        self.categories
            .iter()
            .try_fold(Usage { items: 0, bytes: 0 }, |sum, category| {
                Some(Usage {
                    items: sum.items.checked_add(category.items)?,
                    bytes: sum.bytes.checked_add(category.bytes)?,
                })
            })
    }

    #[cfg(feature = "rustc-driver")]
    fn evidence(&self) -> Option<RetainedEvidence> {
        let total = self.usage();
        if self.categories_sum()? != total {
            return None;
        }
        let category = |category: RetainedCategory| self.categories[category.index()];
        Some(RetainedEvidence {
            context: category(RetainedCategory::Context),
            invocation: category(RetainedCategory::Invocation),
            definition: category(RetainedCategory::Definition),
            kind: category(RetainedCategory::Kind),
            ty: category(RetainedCategory::Type),
            predicate: category(RetainedCategory::Predicate),
            generic: category(RetainedCategory::Generic),
            instantiation: category(RetainedCategory::Instantiation),
            export: category(RetainedCategory::Export),
            implementation: category(RetainedCategory::Implementation),
            support: category(RetainedCategory::Support),
            anonymous: category(RetainedCategory::Anonymous),
            canonical: category(RetainedCategory::Canonical),
            total,
        })
    }
}

/// Pre-policy semantic evidence encoded before selected-outcome filtering.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Raw {
    canonical: Vec<u8>,
    semantic: Vec<u8>,
    universe: Option<[u8; 32]>,
    head: Option<frame::Head>,
    /// Where the selected ledgers sit in the body.
    places: Arc<selected::Places>,
}

/// Capability-free graph bytes retained by the content store.
pub(crate) struct StoredGraph {
    canonical: Shared,
    selected: Shared,
    selected_usage: Usage,
}

pub(crate) const MAGIC: &[u8; 8] = b"RAWRAPI3";
pub(crate) const HEADER_BYTES: usize = 40;

/// Lay out captured semantic storage as its node payload: the header, the
/// semantic canonical bytes, then the selected ledger `write` appends.
fn stored(
    canonical: Vec<u8>,
    selected: usize,
    usage: Usage,
    write: impl FnOnce(&mut Vec<u8>) -> crate::Result<()>,
) -> crate::Result<StoredGraph> {
    let canonical_end = HEADER_BYTES + canonical.len();
    let mut encoded = Vec::new();
    encoded
        .try_reserve_exact(canonical_end.saturating_add(selected))
        .map_err(|source| crate::Error::Allocation {
            operation: "stored API graph",
            source,
        })?;
    encoded.extend_from_slice(&header(usage, canonical.len(), selected));
    encoded.extend_from_slice(&canonical);
    drop(canonical);
    write(&mut encoded)?;
    let end = encoded.len();
    let [canonical, selected] = Shared::split(
        encoded.into_boxed_slice(),
        [HEADER_BYTES..canonical_end, canonical_end..end],
    );
    Ok(StoredGraph {
        canonical,
        selected,
        selected_usage: usage,
    })
}

/// A reference to each of `values`, for a ledger the store writes in an
/// order of its own (`layout`).
fn references<T>(values: &[T]) -> crate::Result<Vec<&T>> {
    let mut references = Vec::new();
    references
        .try_reserve_exact(values.len())
        .map_err(|source| crate::Error::Allocation {
            operation: "stored API layout",
            source,
        })?;
    references.extend(values);
    Ok(references)
}

pub(crate) fn header(usage: Usage, canonical: usize, selected: usize) -> [u8; HEADER_BYTES] {
    let mut header = [0; HEADER_BYTES];
    header[..8].copy_from_slice(MAGIC);
    for (index, value) in [usage.items, usage.bytes, canonical, selected]
        .into_iter()
        .enumerate()
    {
        header[8 + 8 * index..16 + 8 * index].copy_from_slice(&(value as u64).to_le_bytes());
    }
    header
}

/// A range of one shared buffer, so a decoded store payload is viewed in
/// place rather than copied into fresh boxes.
pub(crate) struct Shared {
    buffer: std::sync::Arc<Box<[u8]>>,
    range: std::ops::Range<usize>,
}

impl StoredGraph {
    fn duplicate(&self) -> Self {
        Self {
            canonical: self.canonical.duplicate(),
            selected: self.selected.duplicate(),
            selected_usage: self.selected_usage,
        }
    }

    /// The most decoding the selected ledgers allocates, from a scan of
    /// both documents they are read from: the selected ledger and the
    /// canonical body whose entries it keeps. A scan failure is reported
    /// through `allocation`.
    #[cfg(feature = "rustc-driver")]
    pub(crate) fn preflight(
        &self,
        limits: &cargo::Limits,
        allocation: &crate::extract::Allocation,
    ) -> Result<crate::extract::protocol::Preflight> {
        let selected = crate::extract::protocol::selected_preflight_accounted(
            &self.selected,
            limits,
            allocation,
        )?;
        let body = crate::extract::protocol::selected_preflight_accounted(
            &self.canonical,
            limits,
            allocation,
        )?;
        Ok(crate::extract::protocol::Preflight {
            items: selected.items.saturating_add(body.items),
            bytes: selected.bytes.saturating_add(body.bytes),
        })
    }
}

impl Shared {
    fn duplicate(&self) -> Self {
        Self {
            buffer: std::sync::Arc::clone(&self.buffer),
            range: self.range.clone(),
        }
    }

    pub(crate) fn split<const N: usize>(
        buffer: Box<[u8]>,
        ranges: [std::ops::Range<usize>; N],
    ) -> [Self; N] {
        let buffer = std::sync::Arc::new(buffer);
        ranges.map(|range| Self {
            buffer: std::sync::Arc::clone(&buffer),
            range,
        })
    }
}

impl From<Vec<u8>> for Shared {
    fn from(bytes: Vec<u8>) -> Self {
        let range = 0..bytes.len();
        let [shared] = Self::split(bytes.into_boxed_slice(), [range]);
        shared
    }
}

impl std::ops::Deref for Shared {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.buffer[self.range.clone()]
    }
}

impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

#[cfg(not(target_arch = "wasm32"))]
enum Semantic {
    /// The semantic encoding, and where the selected ledgers sit in its
    /// body.
    Captured {
        semantic: Vec<u8>,
        places: Arc<selected::Places>,
    },
    Replayed(Fingerprint),
}

/// Canonical semantic evidence for one Cargo artifact and metadata-probe correlation.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(crate) struct Invocation {
    package_id: Box<str>,
    root_aliases: Box<[Box<str>]>,
    target: Box<str>,
    target_kind: Box<str>,
    crate_types: Box<[Box<str>]>,
    crate_name: Box<str>,
    edition: Box<str>,
    compilation: Box<str>,
    host: Box<str>,
    selected_target: Box<str>,
    features: Box<[Box<str>]>,
    artifact: Artifact,
    compiler_commit: Box<str>,
    unit_correlation: Box<str>,
    unit_key: Box<str>,
    dependencies: Box<[Box<str>]>,
    sysroot: Box<[identity::Sysroot]>,
}

/// One invocation's artifact as the graph records it. Whether Cargo reused
/// it (its `fresh`) is not here: that is the build directory's state, not
/// the build's, and the graph a cold build gives is the graph a warm one
/// gives, byte for byte.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(crate) struct Artifact {
    pub(crate) length: u64,
    pub(crate) digest: Box<str>,
    pub(crate) profile: Box<str>,
    pub(crate) crate_hash: Box<str>,
    pub(crate) stable_crate_id: Box<str>,
}

/// Exact Cargo/toolchain inputs that contextualize one extracted graph.
#[derive(Deserialize, Serialize)]
pub struct Context {
    graph_schema: u32,
    probe_schema: u32,
    canonicalizer: u32,
    #[serde(with = "crate::hex")]
    metadata: [u8; 32],
    #[serde(with = "crate::hex")]
    build_unit: [u8; 32],
    toolchain_channel: Box<str>,
    compiler_commit: Box<str>,
    cargo_commit: Box<str>,
    host: Box<str>,
    target: Box<str>,
    profile: Box<str>,
    #[serde(with = "crate::hex")]
    resolution_universe: [u8; 32],
    #[serde(with = "crate::hex")]
    resolution_proof: [u8; 32],
    #[serde(with = "crate::hex::option")]
    final_lock: Option<[u8; 32]>,
    selections: Box<[Selection]>,
}

#[derive(Deserialize, Serialize)]
struct Selection {
    alias: Box<str>,
    package_id: Box<str>,
    roles: Box<[Box<str>]>,
}

#[cfg(any(test, feature = "test-fixtures"))]
#[derive(Serialize)]
struct Canonical<'a, C: Serialize, I: Serialize> {
    context: C,
    invocations: I,
    definitions: &'a [model::Definition],
    exports: &'a [ledger::Path],
    implementations: &'a [model::Implementation],
    scalar_predicate_proofs: &'a [model::ScalarPredicateProof],
    support: &'a [ledger::Support],
    anonymous: &'a [ledger::AnonymousImport],
}

struct ExactCanonical<'expected> {
    expected: &'expected [u8],
    offset: usize,
    matches: bool,
}

impl std::io::Write for ExactCanonical<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let end = self.offset.saturating_add(bytes.len());
        if self.expected.get(self.offset..end) != Some(bytes) {
            self.matches = false;
        }
        self.offset = end;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Charge a full intrinsic fact copy through the model's existing recursive
/// retention authority before cloning the ordinary candidate's facts.
#[cfg(feature = "rustc-driver")]
pub(crate) fn intrinsic_usage<'a>(
    definitions: impl ExactSizeIterator<Item = &'a model::Definition>,
    implementations: &[model::Implementation],
) -> Option<(usize, usize)> {
    let mut retained = Retained::new();
    retained.bytes(
        definitions
            .len()
            .checked_mul(std::mem::size_of::<model::Definition>())?,
    )?;
    for definition in definitions {
        definition.retain(&mut retained)?;
    }
    retained.slice(implementations)?;
    for implementation in implementations {
        implementation.retain(&mut retained)?;
    }
    let usage = retained.usage();
    Some((usage.items, usage.bytes))
}

impl<P: Phase> Graph<P> {
    /// Borrow the preselected Rawr-owned resolution universe identity, when present.
    #[doc(hidden)]
    #[must_use]
    pub const fn resolution_universe(&self) -> Option<&[u8; 32]> {
        self.universe.as_ref()
    }

    /// The number of exactly correlated normal-build compiler invocations.
    pub fn invocation_count(&self) -> usize {
        self.invocations.len()
    }

    /// Canonical definitions, each present exactly once.
    pub fn definitions(&self) -> impl ExactSizeIterator<Item = &model::Definition> {
        reads::ledger(reads::Ledger::Definitions);
        self.definitions.iter()
    }

    /// The definition at `index`, in graph order.
    pub fn definition_at(&self, index: usize) -> Option<&model::Definition> {
        let definition = self.definitions.get(index)?;
        reads::definition(index);
        Some(definition)
    }

    /// How many definitions the graph has: what a table of one entry per
    /// definition sizes itself by, not a read of any.
    pub fn definition_count(&self) -> usize {
        self.definitions.len()
    }

    /// Canonically ordered selected-path outcomes.
    pub fn exports(&self) -> impl ExactSizeIterator<Item = &ledger::Path> {
        reads::ledger(reads::Ledger::Exports);
        self.exports.iter()
    }

    /// Canonically ordered relevant implementation edges.
    pub fn implementations(&self) -> impl ExactSizeIterator<Item = &model::Implementation> {
        reads::ledger(reads::Ledger::Implementations);
        self.implementations.iter()
    }

    /// The implementation at `index`, in graph order.
    pub fn implementation_at(&self, index: usize) -> Option<&model::Implementation> {
        let implementation = self.implementations.get(index)?;
        reads::implementation(index);
        Some(implementation)
    }

    /// Canonically ordered completed closed-scalar predicate queries.
    pub fn scalar_predicate_proofs(
        &self,
    ) -> impl ExactSizeIterator<Item = &model::ScalarPredicateProof> {
        reads::ledger(reads::Ledger::ScalarProofs);
        self.scalar_predicate_proofs.iter()
    }

    /// Canonically ordered transitive-support outcomes.
    pub fn support(&self) -> impl ExactSizeIterator<Item = &ledger::Support> {
        reads::ledger(reads::Ledger::Support);
        self.support.iter()
    }

    /// The name index of each dependency extracted from demand.
    pub fn name_index(&self) -> impl ExactSizeIterator<Item = &ledger::Index> {
        reads::ledger(reads::Ledger::Index);
        self.index.iter()
    }

    /// Canonical compiler-authenticated imports that intentionally bind no name.
    pub fn anonymous_imports(&self) -> impl ExactSizeIterator<Item = &ledger::AnonymousImport> {
        reads::ledger(reads::Ledger::Anonymous);
        self.anonymous.iter()
    }

    /// The fingerprint of the exact current canonical graph.
    pub const fn fingerprint(&self) -> Fingerprint {
        self.fingerprint
    }

    pub(crate) const fn semantic_fingerprint(&self) -> Fingerprint {
        self.semantic_fingerprint
    }

    /// Existing callback-visible exact evidence and accounting, without changing
    /// when a callback runs or certifying its treatment of external inputs.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn callback_observations(
        &self,
        input: crate::input::fingerprint::Fingerprint,
    ) -> [u8; 96] {
        let mut bytes = [0; 96];
        bytes[..32].copy_from_slice(self.fingerprint.as_bytes());
        bytes[32..64].copy_from_slice(input.as_bytes());
        for (slot, value) in bytes[64..].as_chunks_mut::<8>().0.iter_mut().zip([
            self.retained.items,
            self.retained.bytes,
            self.transaction.items,
            self.transaction.bytes,
        ]) {
            slot.copy_from_slice(&u64::try_from(value).unwrap_or(u64::MAX).to_le_bytes());
        }
        bytes
    }

    /// Borrow the exact current canonical encoding.
    pub fn canonical_bytes(&self) -> &[u8] {
        &self.canonical
    }

    pub(crate) const fn allocation(&self) -> Usage {
        self.retained
    }

    pub(crate) const fn transaction(&self) -> Usage {
        self.transaction
    }

    /// Inspect the sealed Phase 1 allocation seed at the driver audit boundary.
    #[cfg(feature = "rustc-driver")]
    #[doc(hidden)]
    #[must_use]
    pub const fn driver_retained_usage(&self) -> (usize, usize) {
        (self.retained.items, self.retained.bytes)
    }

    /// Inspect the distinct cumulative canonical transaction proof.
    #[cfg(feature = "rustc-driver")]
    #[doc(hidden)]
    #[must_use]
    pub const fn driver_transaction_usage(&self) -> (usize, usize) {
        let usage = self.transaction();
        (usage.items, usage.bytes)
    }

    /// Independently recount the recursively retained immutable Graph.
    #[cfg(feature = "rustc-driver")]
    #[doc(hidden)]
    #[must_use]
    pub fn driver_recount_retained_usage(&self) -> Option<(usize, usize)> {
        let usage = self.recount_retained()?.usage();
        Some((usage.items, usage.bytes))
    }

    #[cfg(feature = "rustc-driver")]
    pub(crate) fn retained_evidence(&self) -> Option<RetainedEvidence> {
        self.recount_retained()?.evidence()
    }

    fn recount_retained(&self) -> Option<Retained> {
        let mut retained = Retained::new();
        retained.node()?;
        retained.category(RetainedCategory::Invocation, |retained| {
            retained.slice(&self.invocations)?;
            for invocation in self.invocations.iter() {
                invocation.retain(retained)?;
            }
            Some(())
        })?;
        retained.category(RetainedCategory::Definition, |retained| {
            retained.slice(&self.definitions)?;
            for definition in self.definitions.iter() {
                definition.retain(retained)?;
            }
            Some(())
        })?;
        retained.category(RetainedCategory::Export, |retained| {
            retained.slice(&self.exports)?;
            for export in self.exports.iter() {
                export.retain(retained)?;
            }
            retained.slice(&self.index)?;
            for index in self.index.iter() {
                index.retain(retained)?;
            }
            Some(())
        })?;
        retained.category(RetainedCategory::Implementation, |retained| {
            retained.slice(&self.implementations)?;
            for implementation in self.implementations.iter() {
                implementation.retain(retained)?;
            }
            Some(())
        })?;
        retained.category(RetainedCategory::Predicate, |retained| {
            retained.slice(&self.scalar_predicate_proofs)?;
            for proof in self.scalar_predicate_proofs.iter() {
                proof.retain(retained)?;
            }
            Some(())
        })?;
        retained.category(RetainedCategory::Support, |retained| {
            retained.slice(&self.support)?;
            for support in self.support.iter() {
                support.retain(retained)?;
            }
            Some(())
        })?;
        retained.category(RetainedCategory::Anonymous, |retained| {
            retained.slice(&self.anonymous)?;
            for anonymous in self.anonymous.iter() {
                anonymous.retain(retained)?;
            }
            Some(())
        })?;
        retained.category(RetainedCategory::Canonical, |retained| {
            retained.node()?;
            retained.bytes(self.canonical.len())?;
            if let Some(stored) = &self.stored {
                retained.node()?;
                retained.bytes(stored.canonical.len())?;
                retained.node()?;
                retained.bytes(stored.selected.len())?;
            }
            Some(())
        })?;
        if retained.categories_sum()? != retained.usage() {
            return None;
        }
        Some(retained)
    }

    fn selected_usage(&self) -> Result<Usage> {
        let retained = self.recount_retained().ok_or_else(|| Error::Extraction {
            code: "api-ownership-overflow",
            reason: "recursive API ownership overflowed".into(),
        })?;
        let invocations = retained.categories[RetainedCategory::Invocation.index()];
        let canonical = retained.categories[RetainedCategory::Canonical.index()];
        Ok(Usage {
            items: retained.items - invocations.items - canonical.items,
            bytes: retained.bytes - invocations.bytes - canonical.bytes,
        })
    }

    #[cfg(test)]
    pub(crate) fn with_transaction_activity_for_test(mut self, items: usize, bytes: usize) -> Self {
        self.transaction = Usage { items, bytes };
        self
    }
}

impl Fingerprint {
    pub(crate) const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Borrow the exact SHA-256 bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl<P: Phase> Graph<P> {
    /// This graph as captured, sharing its ledgers, its stored bytes and
    /// its lookup, without its phase's evidence: a long-running owner hands
    /// each save the graph it kept without copying it (`retained::Kept`,
    /// #1822), and classification's workers share it while the evidence's
    /// read set stays on the owner's thread.
    pub(crate) fn share(&self) -> Graph<Captured> {
        Graph {
            invocations: Arc::clone(&self.invocations),
            definitions: Arc::clone(&self.definitions),
            exports: Arc::clone(&self.exports),
            implementations: Arc::clone(&self.implementations),
            scalar_predicate_proofs: Arc::clone(&self.scalar_predicate_proofs),
            support: Arc::clone(&self.support),
            anonymous: Arc::clone(&self.anonymous),
            index: Arc::clone(&self.index),
            canonical: Arc::clone(&self.canonical),
            fingerprint: self.fingerprint,
            semantic_fingerprint: self.semantic_fingerprint,
            head: self.head,
            stored: self.stored.as_ref().map(StoredGraph::duplicate),
            universe: self.universe,
            transaction: self.transaction,
            retained: self.retained,
            evidence: (),
            lookup: Arc::clone(&self.lookup),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Graph<Captured> {
    #[cfg(test)]
    pub(crate) fn raw(canonical: Vec<u8>, universe: Option<[u8; 32]>) -> Raw {
        Raw {
            semantic: canonical.clone(),
            canonical,
            universe,
            head: None,
            places: Arc::default(),
        }
    }

    /// The raw and semantic encodings of one graph, each a head that names
    /// its context and invocations, of `head` bytes in `canonical`,
    /// followed by the same body, in which the selected ledgers sit at
    /// `places`.
    pub(crate) const fn raw_pair(
        canonical: Vec<u8>,
        semantic: Vec<u8>,
        universe: Option<[u8; 32]>,
        head: Option<frame::Head>,
        places: Arc<selected::Places>,
    ) -> Raw {
        Raw {
            canonical,
            semantic,
            universe,
            head,
            places,
        }
    }

    pub(crate) fn take_stored(&mut self) -> Result<StoredGraph> {
        let stored = self.stored.take().ok_or_else(|| Error::Extraction {
            code: "semantic-api-storage",
            reason: "captured semantic API storage was already consumed".into(),
        })?;
        self.retained = self
            .recount_retained()
            .ok_or_else(|| Error::Extraction {
                code: "semantic-api-retained",
                reason: "retained API accounting overflowed".into(),
            })?
            .usage();
        Ok(stored)
    }

    #[cfg(all(test, feature = "rustc-driver"))]
    pub(crate) fn into_stored(mut self) -> Result<StoredGraph> {
        self.take_stored()
    }

    #[cfg(feature = "rustc-driver")]
    pub(crate) fn from_stored(
        stored: &StoredGraph,
        context: &Context,
        invocations: Vec<Invocation>,
        limits: &cargo::Limits,
        allocation: &mut crate::extract::Allocation,
    ) -> Result<Self> {
        (|| {
            // The scan folds the targets it crossed into this canonical
            // transaction on every exit, including a scan that then fails.
            let decode = stored.preflight(limits, allocation)?;
            allocation.admit_decode()?;
            allocation.items(decode.items)?;
            allocation.bytes(decode.bytes)?;
            // The stored ledgers are content-addressed and were encoded
            // canonically when captured: they are decoded once, never
            // encoded again to prove it.
            let sections = semantic::Sections::of(&stored.canonical)?;
            let selected = selected::read(&stored.selected, &sections)?;
            if selected.universe != context.resolution_universe() {
                return Err(Error::Extraction {
                    code: "stored-api-universe",
                    reason: "current API universe differs".into(),
                });
            }
            let (canonical, schema) =
                semantic::current(&sections, context, &invocations, allocation)?;
            let head = frame::Head::of(&canonical, schema, context, &invocations);
            let graph = Self::seal_canonical(
                invocations,
                selected.definitions,
                selected.exports,
                selected.implementations,
                selected.scalar_predicate_proofs,
                selected.support,
                selected.anonymous,
                selected.index,
                canonical,
                Semantic::Replayed(semantic::Home::current().fingerprint([&stored.canonical[..]])),
                selected.universe,
                head,
                allocation,
            )?;
            if graph.selected_usage()? != stored.selected_usage {
                return Err(Error::Extraction {
                    code: "stored-api-ownership",
                    reason: "semantic API ownership audit differs".into(),
                });
            }
            Ok(graph)
        })()
        .map_err(|error| allocation.retained_failure(error))
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    #[allow(
        clippy::too_many_arguments,
        reason = "sealing transforms all canonical ledgers and their allocation proof together"
    )]
    pub(crate) fn seal(
        context: &Context,
        invocations: Vec<Invocation>,
        definitions: Vec<model::Definition>,
        exports: Vec<ledger::Path>,
        implementations: Vec<model::Implementation>,
        scalar_predicate_proofs: Vec<model::ScalarPredicateProof>,
        support: Vec<ledger::Support>,
        anonymous: Vec<ledger::AnonymousImport>,
        allocation: &mut crate::extract::Allocation,
    ) -> Result<Self> {
        let encoding = |error: serde_json::Error| Error::Extraction {
            code: "canonical-encoding",
            reason: error.to_string().into_boxed_str(),
        };
        // The semantic encoding names the canonical's hops and units by the
        // same keys: it is the canonical under another head.
        let (canonical, tables) = keyed::Tables::default().write(|| {
            semantic::encode_once(
                &Canonical {
                    context,
                    invocations: &invocations,
                    definitions: &definitions,
                    exports: &exports,
                    implementations: &implementations,
                    scalar_predicate_proofs: &scalar_predicate_proofs,
                    support: &support,
                    anonymous: &anonymous,
                },
                allocation,
            )
        });
        let mut canonical = canonical?;
        tables
            .close(&keyed::Tables::default(), &mut canonical)
            .map_err(encoding)?;
        semantic::admit(canonical.len(), allocation)?;
        let head = frame::Head::of(&canonical, None, context, &invocations);
        let (semantic, _) = tables.write(|| {
            semantic::encode_once(
                &Canonical {
                    context: semantic::Context(context),
                    invocations: semantic::Invocations(&invocations),
                    definitions: &definitions,
                    exports: &exports,
                    implementations: &implementations,
                    scalar_predicate_proofs: &scalar_predicate_proofs,
                    support: &support,
                    anonymous: &anonymous,
                },
                allocation,
            )
        });
        let mut semantic = semantic?;
        tables
            .close(&keyed::Tables::default(), &mut semantic)
            .map_err(encoding)?;
        semantic::admit(semantic.len(), allocation)?;
        let places = Arc::new(selected::Places::whole(
            tables,
            definitions.len(),
            implementations.len(),
            exports.len(),
        )?);
        Self::seal_canonical(
            invocations,
            definitions.into(),
            exports.into(),
            implementations.into(),
            scalar_predicate_proofs.into(),
            support.into(),
            anonymous.into(),
            Arc::default(),
            canonical,
            Semantic::Captured { semantic, places },
            context.resolution_universe(),
            head,
            allocation,
        )
    }

    /// The graph of the selected ledgers, shared, never copied: a kept
    /// settlement hands each save the same ones.
    #[allow(
        clippy::too_many_arguments,
        reason = "sealing transforms the selected ledgers with their independent raw proof"
    )]
    pub(crate) fn seal_with_raw(
        invocations: Vec<Invocation>,
        definitions: Arc<[model::Definition]>,
        exports: Arc<[ledger::Path]>,
        implementations: Arc<[model::Implementation]>,
        scalar_predicate_proofs: Arc<[model::ScalarPredicateProof]>,
        support: Arc<[ledger::Support]>,
        anonymous: Arc<[ledger::AnonymousImport]>,
        index: Arc<[ledger::Index]>,
        raw: Raw,
        allocation: &mut crate::extract::Allocation,
    ) -> Result<Self> {
        let Raw {
            canonical,
            semantic,
            universe,
            head,
            places,
        } = raw;
        Self::seal_canonical(
            invocations,
            definitions,
            exports,
            implementations,
            scalar_predicate_proofs,
            support,
            anonymous,
            index,
            canonical,
            Semantic::Captured { semantic, places },
            universe,
            head,
            allocation,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn seal_canonical(
        invocations: Vec<Invocation>,
        definitions: Arc<[model::Definition]>,
        exports: Arc<[ledger::Path]>,
        implementations: Arc<[model::Implementation]>,
        scalar_predicate_proofs: Arc<[model::ScalarPredicateProof]>,
        support: Arc<[ledger::Support]>,
        anonymous: Arc<[ledger::AnonymousImport]>,
        index: Arc<[ledger::Index]>,
        canonical: Vec<u8>,
        semantic: Semantic,
        universe: Option<[u8; 32]>,
        head: Option<frame::Head>,
        allocation: &mut crate::extract::Allocation,
    ) -> Result<Self> {
        let semantic_fingerprint = match &semantic {
            Semantic::Captured {
                semantic: bytes, ..
            } => semantic::Home::current().fingerprint([bytes.as_slice()]),
            Semantic::Replayed(fingerprint) => *fingerprint,
        };
        let fingerprint = Fingerprint(Sha256::digest(&canonical).into());
        let mut graph = Self {
            invocations: invocations.into(),
            definitions,
            exports,
            implementations,
            scalar_predicate_proofs,
            support,
            anonymous,
            index,
            canonical: canonical.into(),
            fingerprint,
            semantic_fingerprint,
            head,
            stored: None,
            universe,
            transaction: Usage { items: 0, bytes: 0 },
            retained: Usage { items: 0, bytes: 0 },
            evidence: (),
            lookup: Arc::default(),
        };
        graph
            .validate_cardinality(allocation)
            .map_err(|error| allocation.failure(error))?;
        if let Semantic::Captured {
            semantic: canonical,
            places,
        } = semantic
        {
            // The selected ledger is stored as node content; its size is
            // recorded on `allocation`, never refused.
            let selected = places.encode(&graph, allocation)?;
            semantic::admit(selected.len(), allocation)?;
            let selected_usage = graph.selected_usage()?;
            let stored = stored(canonical, selected.len(), selected_usage, |output| {
                output.extend_from_slice(&selected);
                Ok(())
            })?;
            graph.stored = Some(stored);
        }
        let (items, bytes) = allocation.usage();
        graph.transaction = Usage { items, bytes };
        graph.retained = graph
            .recount_retained()
            .ok_or_else(|| {
                allocation.retained_failure(Error::Limit {
                    resource: "retained graph usage",
                    limit: usize::MAX,
                    actual: usize::MAX,
                })
            })?
            .usage();
        allocation.validate_retained()?;
        Ok(graph)
    }

    pub(crate) fn publish(self, input: crate::input::proof::Proof) -> Result<Graph<Extracted>> {
        self.publish_with_chain(input, None)
    }

    pub(crate) fn publish_with_chain(
        self,
        input: crate::input::proof::Proof,
        chain: Option<crate::node_parts::Chain>,
    ) -> Result<Graph<Extracted>> {
        Ok(Graph {
            invocations: self.invocations,
            definitions: self.definitions,
            exports: self.exports,
            implementations: self.implementations,
            scalar_predicate_proofs: self.scalar_predicate_proofs,
            support: self.support,
            anonymous: self.anonymous,
            index: self.index,
            canonical: self.canonical,
            fingerprint: self.fingerprint,
            semantic_fingerprint: self.semantic_fingerprint,
            head: self.head,
            stored: self.stored,
            universe: self.universe,
            transaction: self.transaction,
            retained: self.retained,
            evidence: FreshEvidence { input, chain },
            lookup: self.lookup,
        })
    }

    fn validate_cardinality(&self, allocation: &mut crate::extract::Allocation) -> Result<()> {
        let mut invocations = Vec::new();
        allocation.temporary_conversions(self.invocations.len());
        allocation.reserve(&mut invocations, self.invocations.len())?;
        for invocation in self.invocations.iter() {
            invocations.push(invocation.unit_key.as_ref());
        }
        allocation.sort_keys(invocations.len());
        invocations.sort_unstable();
        if invocations.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(Error::Extraction {
                code: "invocation-ledger-cardinality",
                reason: "a canonical compiler unit occurs more than once".into(),
            });
        }
        if self
            .definitions
            .windows(2)
            .any(|pair| pair[0].id() >= pair[1].id())
        {
            return Err(Error::Extraction {
                code: "definition-ledger-cardinality",
                reason: "canonical definitions are duplicated or out of identity order".into(),
            });
        }
        let mut paths = Vec::new();
        allocation.temporary_conversions(self.exports.len());
        allocation.reserve(&mut paths, self.exports.len())?;
        for path in self.exports.iter() {
            paths.push(path.key());
        }
        allocation.sort_keys(paths.len());
        paths.sort_unstable();
        if paths.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(Error::Extraction {
                code: "export-ledger-cardinality",
                reason: "a selected public path has more than one outcome".into(),
            });
        }
        if self.anonymous.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(Error::Extraction {
                code: "anonymous-import-ledger-cardinality",
                reason: "anonymous imports are duplicated or out of canonical order".into(),
            });
        }
        for import in self.anonymous.iter() {
            if import.binding_path().len() == 0
                || import.aliases().len() == 0
                || !import.reexports().last().is_some_and(|hop| {
                    hop.item().is_some() && hop.kind() == ledger::ReexportKind::Single
                })
            {
                return Err(Error::Extraction {
                    code: "anonymous-import-ledger-evidence",
                    reason: import.target().def_path_hash().into(),
                });
            }
        }
        for path in self.exports.iter() {
            if let ledger::Path::Imported(export) = path
                && self
                    .definitions
                    .binary_search_by(|definition| definition.id().cmp(export.target()))
                    .is_err()
            {
                return Err(Error::Extraction {
                    code: "imported-definition-cardinality",
                    reason: export.target().def_path_hash().into(),
                });
            }
        }
        let mut support = Vec::new();
        allocation.temporary_conversions(self.support.len());
        allocation.reserve(&mut support, self.support.len())?;
        for outcome in self.support.iter() {
            support.push((outcome.id(), outcome.provenance(), outcome.role()));
        }
        allocation.sort_keys(support.len());
        support.sort_unstable();
        if support.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(Error::Extraction {
                code: "support-ledger-cardinality",
                reason: "a support edge/role has more than one outcome".into(),
            });
        }
        for outcome in self.support.iter() {
            if matches!(outcome, ledger::Support::Complete { .. })
                && self
                    .definitions
                    .binary_search_by(|definition| definition.id().cmp(outcome.id()))
                    .is_err()
            {
                return Err(Error::Extraction {
                    code: "complete-support-cardinality",
                    reason: outcome.id().def_path_hash().into(),
                });
            }
            if !retains_support_provenance(outcome, &self.definitions, &self.implementations) {
                return Err(Error::Extraction {
                    code: "support-provenance-cardinality",
                    reason: outcome.provenance().def_path_hash().into(),
                });
            }
        }
        if self
            .implementations
            .windows(2)
            .any(|pair| pair[0].id() >= pair[1].id())
        {
            return Err(Error::Extraction {
                code: "implementation-ledger-cardinality",
                reason: "canonical implementations are duplicated or out of identity order".into(),
            });
        }
        if self
            .scalar_predicate_proofs
            .windows(2)
            .any(|pair| pair[0] >= pair[1])
        {
            return Err(Error::Extraction {
                code: "scalar-predicate-proof-cardinality",
                reason: "scalar predicate proofs are duplicated or out of canonical order".into(),
            });
        }
        for proof in self.scalar_predicate_proofs.iter() {
            if self
                .definitions
                .binary_search_by(|definition| definition.id().cmp(proof.owner()))
                .is_err()
                || self
                    .definitions
                    .binary_search_by(|definition| definition.id().cmp(proof.trait_id()))
                    .is_err()
            {
                return Err(Error::Extraction {
                    code: "scalar-predicate-proof-owner",
                    reason: proof.owner().def_path_hash().into(),
                });
            }
            if let model::ScalarPredicateOutcome::Positive { implementation } = proof.outcome()
                && self
                    .implementations
                    .binary_search_by(|candidate| candidate.id().cmp(implementation))
                    .is_err()
            {
                return Err(Error::Extraction {
                    code: "scalar-predicate-proof-implementation",
                    reason: implementation.def_path_hash().into(),
                });
            }
        }
        for definition in self.definitions.iter() {
            if let model::Owner::Implementation(owner) = definition.owner() {
                let Ok(index) = self
                    .implementations
                    .binary_search_by(|implementation| implementation.id().cmp(owner))
                else {
                    // Name the member whose impl is missing, as a hash
                    // alone names nothing a reader can find.
                    let path = definition.display_path().collect::<Vec<_>>().join("::");
                    return Err(Error::Extraction {
                        code: "implementation-owner-cardinality",
                        reason: format!(
                            "{} (the impl of `{}` in crate `{}`)",
                            owner.def_path_hash(),
                            path,
                            owner.unit().crate_name()
                        )
                        .into(),
                    });
                };
                let implementation = &self.implementations[index];
                if implementation
                    .associated_slice()
                    .binary_search(definition.id())
                    .is_err()
                {
                    return Err(Error::Extraction {
                        code: "implementation-owner-associated",
                        reason: definition.id().def_path_hash().into(),
                    });
                }
            }
        }
        for implementation in self.implementations.iter() {
            for associated in implementation.associated() {
                let Ok(index) = self
                    .definitions
                    .binary_search_by(|definition| definition.id().cmp(associated))
                else {
                    return Err(Error::Extraction {
                        code: "implementation-associated-cardinality",
                        reason: associated.def_path_hash().into(),
                    });
                };
                let definition = &self.definitions[index];
                if !implementation.retains_associated_owner(definition) {
                    return Err(Error::Extraction {
                        code: "implementation-associated-owner",
                        reason: associated.def_path_hash().into(),
                    });
                }
            }
        }
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn retains_support_provenance(
    outcome: &ledger::Support,
    definitions: &[model::Definition],
    implementations: &[model::Implementation],
) -> bool {
    match outcome.role() {
        ledger::SupportRole::Definition => definitions
            .binary_search_by(|definition| definition.id().cmp(outcome.provenance()))
            .is_ok(),
        ledger::SupportRole::Implementation => implementations
            .binary_search_by(|implementation| implementation.id().cmp(outcome.provenance()))
            .is_ok(),
    }
}

impl Graph<Extracted> {
    /// The content identity of the exact normal-build inputs sealed at publication.
    #[cfg(not(target_arch = "wasm32"))]
    pub const fn freshness_fingerprint(&self) -> crate::input::fingerprint::Fingerprint {
        self.evidence.input.fingerprint()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn into_freshness_proof(self) -> crate::input::proof::Proof {
        self.evidence.input
    }

    /// Borrow the current content-addressed API parent, when this graph came
    /// through the shared DAG rather than a legacy or evidence-only path.
    #[doc(hidden)]
    #[must_use]
    pub const fn node_chain(&self) -> Option<&crate::node_parts::Chain> {
        self.evidence.chain.as_ref()
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[cfg(any(test, feature = "test-fixtures"))]
    #[doc(hidden)]
    pub fn with_node_chain_for_test(mut self, chain: crate::node_parts::Chain) -> Self {
        self.evidence.chain = Some(chain);
        self
    }
}

impl<P: Phase> Graph<P> {
    /// A hash names one definition, so the sorted search runs only when two
    /// identities share one.
    pub(crate) fn definition_index(&self, id: &identity::Definition) -> Option<usize> {
        let index = self.find_definition(id);
        match index {
            Some(index) => reads::definition(index),
            None => reads::absent_definition(id),
        }
        index
    }

    fn find_definition(&self, id: &identity::Definition) -> Option<usize> {
        let index = *self.lookup().definitions.get(id.def_path_hash())? as usize;
        if self.definitions.get(index)?.id() == id {
            return Some(index);
        }
        self.definitions
            .binary_search_by(|definition| definition.id().cmp(id))
            .ok()
    }

    pub(crate) fn implementation_index(&self, id: &identity::Definition) -> Option<usize> {
        let index = self.find_implementation(id);
        match index {
            Some(index) => reads::implementation(index),
            None => reads::absent_implementation(id),
        }
        index
    }

    fn find_implementation(&self, id: &identity::Definition) -> Option<usize> {
        let index = *self.lookup().implementations.get(id.def_path_hash())? as usize;
        if self.implementations.get(index)?.id() == id {
            return Some(index);
        }
        self.implementations
            .binary_search_by(|implementation| implementation.id().cmp(id))
            .ok()
    }

    /// The implementations of the trait `id`, in graph order.
    pub(crate) fn implementations_of(
        &self,
        id: &identity::Definition,
    ) -> impl Iterator<Item = &model::Implementation> {
        reads::group(reads::Group::Trait, id);
        self.implementation_group(&self.lookup().by_trait, id, trait_of)
    }

    /// The implementations whose self type is the nominal type `id`, at
    /// any arguments, in graph order.
    pub(crate) fn implementations_for(
        &self,
        id: &identity::Definition,
    ) -> impl Iterator<Item = &model::Implementation> {
        reads::group(reads::Group::SelfType, id);
        self.implementation_group(&self.lookup().by_self, id, nominal_self_of)
    }

    /// The implementations of the group in `groups` whose first one
    /// `named` names `id` for.
    fn implementation_group<'graph>(
        &'graph self,
        groups: &'graph Groups,
        id: &identity::Definition,
        named: fn(&model::Implementation) -> Option<&identity::Definition>,
    ) -> impl Iterator<Item = &'graph model::Implementation> {
        groups
            .get(id.def_path_hash())
            .into_iter()
            .flat_map(|groups| groups.iter())
            .find(|group| {
                group
                    .first()
                    .is_some_and(|first| named(&self.implementations[*first as usize]) == Some(id))
            })
            .map_or(&[][..], AsRef::as_ref)
            .iter()
            .map(|index| &self.implementations[*index as usize])
    }

    /// The implementations whose self type is one of their own parameters,
    /// as `impl<T: Display> ToString for T`, in graph order.
    pub(crate) fn blanket_implementations(&self) -> impl Iterator<Item = &model::Implementation> {
        reads::ledger(reads::Ledger::Blankets);
        self.blanket_indices()
            .iter()
            .map(|index| &self.implementations[*index as usize])
    }

    pub(crate) fn blanket_indices(&self) -> &[u32] {
        &self.lookup().blankets
    }

    /// The implementations relevant to the definition `id`, in graph order.
    pub(crate) fn relevant_implementations(
        &self,
        id: &identity::Definition,
    ) -> impl Iterator<Item = &model::Implementation> {
        reads::group(reads::Group::Relevant, id);
        let indices = self
            .lookup()
            .relevant
            .get(id.def_path_hash())
            .map_or(&[][..], AsRef::as_ref);
        indices
            .iter()
            .map(|index| &self.implementations[*index as usize])
            .filter(move |implementation| implementation.relevance().any(|actual| actual == id))
    }

    /// Each selected root alias with the crate it selects: its crate name
    /// and stable crate id, as its invocation records them. Where work on
    /// the graph is kept, not a read of it.
    #[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
    pub(crate) fn root_crates(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        self.invocations.iter().flat_map(|invocation| {
            invocation.root_aliases.iter().map(|alias| {
                (
                    alias.as_ref(),
                    invocation.crate_name.as_ref(),
                    invocation.artifact.stable_crate_id.as_ref(),
                )
            })
        })
    }

    /// The unit of each definition, once each. Where work on the graph is
    /// kept, not a read of it.
    #[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
    pub(crate) fn definition_units(&self) -> Vec<&Arc<identity::Unit>> {
        let mut seen = std::collections::HashSet::<*const identity::Unit>::new();
        self.definitions
            .iter()
            .map(|definition| definition.id().shared_unit())
            .filter(|unit| seen.insert(Arc::as_ptr(unit)))
            .collect()
    }

    /// Each definition's identity. Where work on the graph is kept, not a
    /// read of it.
    #[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
    pub(crate) fn definition_ids(&self) -> impl Iterator<Item = &identity::Definition> {
        self.definitions.iter().map(model::Definition::id)
    }

    /// Each export's path. Where work on the graph is kept, not a read of
    /// it.
    #[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
    pub(crate) fn export_keys(&self) -> impl Iterator<Item = &identity::Export> {
        self.exports.iter().map(ledger::Path::key)
    }

    /// Each export's path with the definition it reaches, none for a path
    /// policy excluded or the compiler rejected. Where work on the graph is
    /// kept, not a read of it.
    #[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
    pub(crate) fn export_targets(
        &self,
    ) -> impl Iterator<Item = (&identity::Export, Option<&identity::Definition>)> {
        self.exports.iter().map(|path| match path {
            ledger::Path::Imported(export) => (export.key(), Some(export.target())),
            ledger::Path::Excluded { key, .. } | ledger::Path::Rejected { key, .. } => (key, None),
        })
    }

    /// Each definition's semantic identity, by its index, digested once for
    /// the graph and its copies.
    pub(crate) fn surface_definitions(&self) -> &[crate::surface::identity::Definition] {
        reads::ledger(reads::Ledger::Definitions);
        self.surface_identities()
    }

    /// Each implementation's semantic identity, by its index, digested
    /// once for the graph and its copies.
    pub(crate) fn surface_implementations(&self) -> &[crate::surface::identity::Implementation] {
        reads::ledger(reads::Ledger::Implementations);
        self.lookup.implementations.get_or_init(|| {
            self.implementations
                .iter()
                .map(crate::surface::identity::Implementation::of)
                .collect()
        })
    }

    fn surface_identities(&self) -> &[crate::surface::identity::Definition] {
        self.lookup.surface.get_or_init(|| {
            self.definitions
                .iter()
                .map(|definition| crate::surface::identity::Definition::of(definition.id()))
                .collect()
        })
    }

    /// The semantic identity of `id`: the one digested for the graph when
    /// the graph defines it.
    pub(crate) fn surface_definition(
        &self,
        id: &identity::Definition,
    ) -> crate::surface::identity::Definition {
        // The identity of `id` either way, digested once when the graph
        // defines it: no read of the graph.
        self.find_definition(id)
            .and_then(|index| self.surface_identities().get(index).copied())
            .unwrap_or_else(|| crate::surface::identity::Definition::of(id))
    }

    fn lookup(&self) -> &Lookup {
        self.lookup.lookup.get_or_init(|| {
            let mut lookup = Lookup::default();
            for (index, definition) in self.definitions.iter().enumerate() {
                lookup
                    .definitions
                    .entry(definition.id().def_path_hash().into())
                    .or_insert(index as u32);
            }
            let mut by_trait = std::collections::HashMap::<&str, Vec<Group<'_>>>::new();
            let mut by_self = std::collections::HashMap::<&str, Vec<Group<'_>>>::new();
            let mut relevant = std::collections::HashMap::<&str, Vec<u32>>::new();
            for (index, implementation) in self.implementations.iter().enumerate() {
                lookup
                    .implementations
                    .entry(implementation.id().def_path_hash().into())
                    .or_insert(index as u32);
                if let Some(id) = trait_of(implementation) {
                    let groups = by_trait.entry(id.def_path_hash()).or_default();
                    Group::add(groups, id, index as u32);
                }
                if let Some(id) = nominal_self_of(implementation) {
                    let groups = by_self.entry(id.def_path_hash()).or_default();
                    Group::add(groups, id, index as u32);
                }
                for id in implementation.relevance() {
                    let indices = relevant.entry(id.def_path_hash()).or_default();
                    if indices.last() != Some(&(index as u32)) {
                        indices.push(index as u32);
                    }
                }
            }
            lookup.blankets = self
                .implementations
                .iter()
                .enumerate()
                .filter(|(_, implementation)| {
                    matches!(implementation.self_type(),
                        model::Type::Parameter { owner, .. } if owner == implementation.id())
                })
                .map(|(index, _)| index as u32)
                .collect();
            lookup.by_trait = Group::seal(by_trait);
            lookup.by_self = Group::seal(by_self);
            lookup.relevant = relevant
                .into_iter()
                .map(|(hash, indices)| (hash.into(), indices.into_boxed_slice()))
                .collect();
            lookup
        })
    }
}

/// The implementations of one exact identity among those that share its
/// hash, while a [`Lookup`] is built.
struct Group<'graph> {
    id: &'graph identity::Definition,
    indices: Vec<u32>,
}

impl<'graph> Group<'graph> {
    /// Add the implementation `index` to the group in `groups` for `id`,
    /// or to a new one.
    fn add(groups: &mut Vec<Self>, id: &'graph identity::Definition, index: u32) {
        match groups.iter_mut().find(|group| group.id == id) {
            Some(group) => group.indices.push(index),
            None => groups.push(Self {
                id,
                indices: vec![index],
            }),
        }
    }

    fn seal(groups: std::collections::HashMap<&str, Vec<Self>>) -> Groups {
        groups
            .into_iter()
            .map(|(hash, groups)| {
                let groups = groups
                    .into_iter()
                    .map(|group| group.indices.into_boxed_slice())
                    .collect();
                (hash.into(), groups)
            })
            .collect()
    }
}

/// The trait `implementation` implements, when it is a trait impl.
fn trait_of(implementation: &model::Implementation) -> Option<&identity::Definition> {
    match implementation.trait_ref() {
        model::Trait::Trait { id, .. } => Some(id),
        _ => None,
    }
}

/// The nominal type `implementation` is for, when its self type is one.
fn nominal_self_of(implementation: &model::Implementation) -> Option<&identity::Definition> {
    match implementation.self_type() {
        model::Type::Definition { id, .. } => Some(id),
        _ => None,
    }
}

impl Invocation {
    #[allow(
        clippy::too_many_arguments,
        reason = "the proof-bundle constructor requires every correlated invocation authority"
    )]
    pub(crate) fn new(
        package_id: Box<str>,
        root_aliases: Box<[Box<str>]>,
        target: Box<str>,
        target_kind: Box<str>,
        crate_types: Box<[Box<str>]>,
        crate_name: Box<str>,
        edition: Box<str>,
        compilation: Box<str>,
        host: Box<str>,
        selected_target: Box<str>,
        features: Box<[Box<str>]>,
        artifact: Artifact,
        compiler_commit: Box<str>,
        unit_correlation: Box<str>,
        unit_key: Box<str>,
        dependencies: Box<[Box<str>]>,
        sysroot: Box<[identity::Sysroot]>,
    ) -> Self {
        Self {
            package_id,
            root_aliases,
            target,
            target_kind,
            crate_types,
            crate_name,
            edition,
            compilation,
            host,
            selected_target,
            features,
            artifact,
            compiler_commit,
            unit_correlation,
            unit_key,
            dependencies,
            sysroot,
        }
    }

    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        retained.string(&self.package_id)?;
        retained.slice(&self.root_aliases)?;
        for value in &self.root_aliases {
            retained.string(value)?;
        }
        retained.string(&self.target)?;
        retained.string(&self.target_kind)?;
        retained.slice(&self.crate_types)?;
        for value in &self.crate_types {
            retained.string(value)?;
        }
        retained.string(&self.crate_name)?;
        retained.string(&self.edition)?;
        retained.string(&self.compilation)?;
        retained.string(&self.host)?;
        retained.string(&self.selected_target)?;
        retained.slice(&self.features)?;
        for value in &self.features {
            retained.string(value)?;
        }
        self.artifact.retain(retained)?;
        retained.string(&self.compiler_commit)?;
        retained.string(&self.unit_correlation)?;
        retained.string(&self.unit_key)?;
        retained.slice(&self.dependencies)?;
        for value in &self.dependencies {
            retained.string(value)?;
        }
        retained.slice(&self.sysroot)?;
        for sysroot in &self.sysroot {
            sysroot.retain(retained)?;
        }
        Some(())
    }
}

impl Artifact {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        retained.string(&self.digest)?;
        retained.string(&self.profile)?;
        retained.string(&self.crate_hash)?;
        retained.string(&self.stable_crate_id)
    }
}

impl Context {
    #[cfg(feature = "rustc-driver")]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_resolution_parts(
        metadata: &unit::Metadata,
        build_unit: &unit::BuildGraph,
        selected: &[cargo::Selection],
        toolchain: &cargo::toolchain::Proof,
        target: &str,
        profile: &str,
        universe: Option<cargo::universe::Proof>,
        allocation: &mut crate::extract::Allocation,
    ) -> Result<Self> {
        let build_unit = build_unit.digest();
        allocation.items(1)?;
        let mut selections = Vec::new();
        allocation.reserve(&mut selections, selected.len())?;
        for selection in selected {
            allocation.items(1)?;
            let mut roles = Vec::new();
            let selected_roles = selection.roles();
            for role in selected_roles.iter() {
                allocation.reserve(&mut roles, 1)?;
                roles.push(allocation.owned(role.as_str())?);
            }
            selections.push(Selection {
                alias: allocation.owned(selection.alias())?,
                package_id: allocation.owned(selection.package_id())?,
                roles: roles.into_boxed_slice(),
            });
        }
        selections.sort_unstable_by(|left, right| left.alias.cmp(&right.alias));
        Ok(Self {
            graph_schema: toolchain.schemas().graph(),
            probe_schema: toolchain.schemas().probe(),
            canonicalizer: CANONICALIZER_VERSION,
            metadata: *metadata.digest().as_bytes(),
            build_unit: *build_unit.as_bytes(),
            toolchain_channel: allocation.owned(toolchain.channel())?,
            compiler_commit: allocation.owned(toolchain.rustc_commit())?,
            cargo_commit: allocation.owned(toolchain.cargo_commit())?,
            host: allocation.owned(toolchain.host())?,
            target: allocation.owned(target)?,
            profile: allocation.owned(profile)?,
            // The universe as it resolves, so another Rawr build of the
            // same universe names the same API.
            resolution_universe: universe.map_or([0; 32], |proof| *proof.semantic().as_bytes()),
            resolution_proof: universe.map_or([0; 32], |proof| *proof.complete().as_bytes()),
            final_lock: universe.map(|proof| *proof.final_lock().as_bytes()),
            selections: selections.into_boxed_slice(),
        })
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) fn fixture() -> Self {
        Self::fixture_with_universe(None)
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) fn fixture_with_universe(universe: Option<[u8; 32]>) -> Self {
        Self::fixture_with_universe_proof(universe, universe)
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    fn fixture_with_universe_proof(universe: Option<[u8; 32]>, proof: Option<[u8; 32]>) -> Self {
        Self {
            graph_schema: 1,
            probe_schema: crate::extract::protocol::SCHEMA,
            canonicalizer: CANONICALIZER_VERSION,
            metadata: [6; 32],
            build_unit: [9; 32],
            toolchain_channel: "nightly-2026-07-11".into(),
            compiler_commit: "375b1431b7d89d1c2e2bc168c011848ae12b7d14".into(),
            cargo_commit: "59800466c5c41c444d264b1010b4d57e85a7117f".into(),
            host: "aarch64-apple-darwin".into(),
            target: "aarch64-apple-darwin".into(),
            profile: "dev".into(),
            resolution_universe: universe.unwrap_or([0; 32]),
            resolution_proof: proof.unwrap_or([0; 32]),
            final_lock: universe,
            selections: Box::default(),
        }
    }

    pub(crate) fn compiler_commit(&self) -> &str {
        &self.compiler_commit
    }

    pub(crate) fn host(&self) -> &str {
        &self.host
    }

    pub(crate) fn target(&self) -> &str {
        &self.target
    }

    pub(crate) const fn probe_schema(&self) -> u32 {
        self.probe_schema
    }

    pub(crate) fn selected_package(&self, alias: &str) -> Option<&str> {
        self.selections
            .iter()
            .find(|selection| selection.alias.as_ref() == alias)
            .map(|selection| selection.package_id.as_ref())
    }

    pub(crate) fn has_selections(&self) -> bool {
        !self.selections.is_empty()
    }

    pub(crate) fn resolution_universe(&self) -> Option<[u8; 32]> {
        (self.resolution_universe != [0; 32]).then_some(self.resolution_universe)
    }

    /// This context, pinned as a complete resolution pins its own: by the
    /// `universe` it resolved in, as it resolves, and the bytes of the
    /// lockfile it settled, the package versions and sources the unit graph
    /// was resolved from, without the paths Cargo's metadata names, which
    /// move with each Rawr build's host directory. So the API read from
    /// shared tables names what the extraction that made them named.
    #[cfg(feature = "rustc-driver")]
    pub(crate) fn locked(mut self, universe: &[u8; 32], lock: &[u8]) -> Self {
        self.resolution_universe = *universe;
        self.final_lock = Some(Sha256::digest(lock).into());
        self
    }
}

#[cfg(all(test, feature = "rustc-driver"))]
mod selected_preflight {
    use super::{Captured, Context, Graph, StoredGraph, Usage};
    use crate::extract::Allocation;
    use crate::Error;

    /// A stored selected ledger that fails to scan charges nothing.
    #[test]
    fn scan_failure_charges_nothing() {
        let limits = crate::limits::Limits::standard();
        for selected in [
            &br#"[[],["ab","\"#[..],
            &br#"["abc","\"#[..],
            &br#"[[],[]"#[..],
        ] {
            let stored = StoredGraph {
                canonical: Vec::new().into(),
                selected: selected.to_vec().into(),
                selected_usage: Usage { items: 0, bytes: 0 },
            };
            let mut allocation = Allocation::new(&limits);
            let error = Graph::<Captured>::from_stored(
                &stored,
                &Context::fixture(),
                Vec::new(),
                &limits,
                &mut allocation,
            )
            .err()
            .expect("malformed input fails");
            assert!(
                matches!(
                    error,
                    Error::Extraction {
                        code: "sidecar-schema",
                        ..
                    }
                ),
                "{error:?}"
            );
            assert_eq!(allocation.usage(), (0, 0));
            assert!(!allocation.is_refused());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{retains_support_provenance, Artifact, Context, Graph, Invocation};
    use crate::api::identity::{Authority, Compilation, Definition, Namespace, Package, Unit};
    use crate::api::ledger::{Support, SupportRole};
    use crate::extract::Allocation;
    use crate::Error;

    fn invocation(unit_key: &str) -> Invocation {
        Invocation::new(
            "root 0.1.0 (path+root)".into(),
            Box::from([Box::<str>::from("root")]),
            "/root/Cargo.toml:lib".into(),
            "lib".into(),
            Box::from([Box::<str>::from("rlib")]),
            "root".into(),
            "2024".into(),
            "target".into(),
            "aarch64-apple-darwin".into(),
            "aarch64-apple-darwin".into(),
            Box::default(),
            Artifact {
                length: 1,
                digest: "11".repeat(32).into_boxed_str(),
                profile: "dev".into(),
                crate_hash: "crate-hash".into(),
                stable_crate_id: "1111111111111111".into(),
            },
            "375b1431b7d89d1c2e2bc168c011848ae12b7d14".into(),
            "22".repeat(32).into_boxed_str(),
            unit_key.into(),
            Box::default(),
            Box::default(),
        )
    }

    fn identity(hash: &str) -> Definition {
        Definition::new(
            Unit::new(
                Authority::Cargo(Package::new(
                    "path+file:///fixture#fixture@0.1.0".into(),
                    "fixture".into(),
                    "0.1.0".into(),
                    "path+file:///fixture".into(),
                )),
                "fixture".into(),
                "lib".into(),
                "fixture".into(),
                Compilation::Target,
                Box::default(),
                "0000000000000001".into(),
            ),
            hash.into(),
            Namespace::Type,
        )
    }

    fn seal_with_context(
        context: &Context,
        allocation: &mut Allocation,
    ) -> crate::Result<Graph<super::Captured>> {
        Graph::seal(
            context,
            vec![invocation("unit-a"), invocation("unit-b")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            allocation,
        )
    }

    fn seal(allocation: &mut Allocation) -> crate::Result<Graph<super::Captured>> {
        seal_with_context(&Context::fixture(), allocation)
    }

    /// A graph an owner keeps is shared with each save, never copied (#1822).
    #[test]
    fn a_shared_graph_copies_no_ledger() {
        let mut allocation = Allocation::with_limits(usize::MAX, usize::MAX);
        let graph = seal(&mut allocation).expect("graph seals");
        let shared = graph.share();
        assert!(std::sync::Arc::ptr_eq(
            &graph.invocations,
            &shared.invocations
        ));
        assert!(std::sync::Arc::ptr_eq(&graph.canonical, &shared.canonical));
        assert!(std::sync::Arc::ptr_eq(&graph.lookup, &shared.lookup));
        assert_eq!(shared.fingerprint(), graph.fingerprint());
    }

    /// A new build of the same API, as after a private field, frames the
    /// kept graph: the graph that build seals, sharing the kept ledgers.
    /// A build whose API differs is not framed (#1786).
    #[test]
    fn a_kept_graph_framed_by_a_build_of_the_same_api_is_the_graph_it_seals() {
        let rebuilt = |unit_key: &str| {
            let mut invocation = invocation(unit_key);
            invocation.artifact.digest = "33".repeat(32).into_boxed_str();
            invocation.artifact.crate_hash = "another-crate-hash".into();
            invocation
        };
        let mut allocation = Allocation::with_limits(usize::MAX, usize::MAX);
        let kept = seal(&mut allocation).expect("graph seals");
        let invocations = vec![rebuilt("unit-a"), rebuilt("unit-b")];
        let sealed = Graph::seal(
            &Context::fixture(),
            invocations.clone(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            &mut Allocation::with_limits(usize::MAX, usize::MAX),
        )
        .expect("the new build's graph seals");
        let framed = kept
            .framed(&Context::fixture(), invocations, &mut allocation)
            .expect("framing fits")
            .expect("the same API frames");
        assert_ne!(framed.fingerprint(), kept.fingerprint());
        assert_eq!(framed.fingerprint(), sealed.fingerprint());
        assert_eq!(framed.canonical_bytes(), sealed.canonical_bytes());
        assert_eq!(framed.semantic_fingerprint(), kept.semantic_fingerprint());
        assert!(std::sync::Arc::ptr_eq(
            &framed.definitions,
            &kept.definitions
        ));
        assert!(std::sync::Arc::ptr_eq(&framed.lookup, &kept.lookup));
        let other = vec![invocation("unit-a"), invocation("unit-c")];
        assert!(kept
            .framed(&Context::fixture(), other, &mut allocation)
            .expect("framing fits")
            .is_none());
    }

    #[test]
    fn cross_universe_context_changes_api_fingerprint() {
        let mut first_allocation = Allocation::with_limits(usize::MAX, usize::MAX);
        let first = seal_with_context(
            &Context::fixture_with_universe_proof(Some([1; 32]), Some([3; 32])),
            &mut first_allocation,
        )
        .expect("first universe graph seals");
        let mut second_allocation = Allocation::with_limits(usize::MAX, usize::MAX);
        let second = seal_with_context(
            &Context::fixture_with_universe_proof(Some([1; 32]), Some([4; 32])),
            &mut second_allocation,
        )
        .expect("changed completed proof graph seals");
        let mut third_allocation = Allocation::with_limits(usize::MAX, usize::MAX);
        let third = seal_with_context(
            &Context::fixture_with_universe_proof(Some([2; 32]), Some([4; 32])),
            &mut third_allocation,
        )
        .expect("changed base universe graph seals");

        assert_ne!(first.fingerprint(), second.fingerprint());
        assert_ne!(first.canonical_bytes(), second.canonical_bytes());
        assert_ne!(second.fingerprint(), third.fingerprint());
        assert_ne!(second.canonical_bytes(), third.canonical_bytes());
    }

    #[test]
    fn raw_canonical_sealing_preserves_the_context_universe_through_publication() {
        let expected = [7; 32];
        let raw = Graph::<super::Captured>::raw(
            b"{\"context\":{\"resolution_universe\":\"fixture\"}}".to_vec(),
            Some(expected),
        );
        let mut allocation = Allocation::with_limits(usize::MAX, usize::MAX);
        let captured = Graph::seal_with_raw(
            vec![invocation("unit-a"), invocation("unit-b")],
            std::sync::Arc::default(),
            std::sync::Arc::default(),
            std::sync::Arc::default(),
            std::sync::Arc::default(),
            std::sync::Arc::default(),
            std::sync::Arc::default(),
            std::sync::Arc::default(),
            raw,
            &mut allocation,
        )
        .expect("raw canonical graph seals with its context universe");

        assert_eq!(captured.resolution_universe(), Some(&expected));
        let extracted = captured
            .publish(crate::input::proof::Proof::fixture())
            .expect("captured graph publishes");
        assert_eq!(extracted.resolution_universe(), Some(&expected));
    }

    #[test]
    fn retained_graph_usage_is_history_independent_and_recounted() {
        let mut first = Allocation::with_limits(usize::MAX, usize::MAX);
        let first = seal(&mut first).expect("the first graph seals");

        let mut second = Allocation::with_limits(usize::MAX, usize::MAX);
        second.items(17).expect("history item charge fits");
        second.bytes(19).expect("history byte charge fits");
        let second = seal(&mut second).expect("the second graph seals");

        assert_eq!(first.fingerprint(), second.fingerprint());
        assert_eq!(first.retained.items, second.retained.items);
        assert_eq!(first.retained.bytes, second.retained.bytes);
        assert_eq!(
            first.recount_retained().map(|retained| retained.usage()),
            Some(first.retained)
        );
        assert_eq!(
            second.recount_retained().map(|retained| retained.usage()),
            Some(second.retained)
        );
        assert_ne!(first.transaction.items, second.transaction.items);
        assert_ne!(first.transaction.bytes, second.transaction.bytes);
    }

    #[cfg(feature = "rustc-driver")]
    #[test]
    fn retained_graph_categories_are_scalar_exact_and_allocation_free() {
        let mut allocation = Allocation::with_limits(usize::MAX, usize::MAX);
        let graph = seal(&mut allocation).expect("the retained graph is measured");
        let evidence = graph
            .retained_evidence()
            .expect("the scalar categories recount exactly");

        assert_eq!(evidence.category_sum(), Some(evidence.total));
        assert_eq!(evidence.total, graph.retained);
        assert!(evidence.context.items > 0);
        assert!(evidence.invocation.items > 0);
        assert!(evidence.canonical.items > 0);
        assert!(!std::mem::needs_drop::<super::RetainedEvidence>());
    }

    #[test]
    fn duplicate_invocation_cardinality_rejects_without_a_tree_allocation() {
        let mut allocation = Allocation::with_limits(usize::MAX, usize::MAX);
        let result = Graph::seal(
            &Context::fixture(),
            vec![invocation("duplicate"), invocation("duplicate")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            &mut allocation,
        );
        assert!(matches!(
            result,
            Err(Error::Extraction {
                code: "invocation-ledger-cardinality",
                ..
            })
        ));
    }

    #[test]
    fn support_role_rejects_orphan_definition_and_implementation_provenance() {
        let target = identity("target");
        let provenance = identity("orphan");
        for role in [SupportRole::Definition, SupportRole::Implementation] {
            let outcome = Support::Complete {
                id: target.clone(),
                provenance: provenance.clone(),
                role,
            };
            assert!(!retains_support_provenance(&outcome, &[], &[]));
            let rejected = Support::Rejected {
                id: target.clone(),
                provenance: provenance.clone(),
                role,
                reason: crate::api::ledger::Reason::UnresolvedDefinition(target.clone()),
                span: crate::api::model::Span::new("fixture.rs".into(), 0, 1, 1, 0, 1, 1),
            };
            assert!(!retains_support_provenance(&rejected, &[], &[]));
        }
    }

    #[test]
    fn support_ledger_does_not_promote_body_only_dependencies() {
        let body_only = identity("body-only-method");
        let surface = identity("surface-owner");
        let body_local_constant = identity("body-local-constant");
        let unrelated = identity("unrelated-provenance");
        let support = [
            Support::Complete {
                id: surface.clone(),
                provenance: body_only.clone(),
                role: SupportRole::Definition,
            },
            Support::Complete {
                id: identity("unrelated-target"),
                provenance: unrelated,
                role: SupportRole::Definition,
            },
        ];

        let mut body_edges = support
            .iter()
            .filter(|outcome| outcome.provenance() == &body_only);
        let edge = body_edges
            .next()
            .expect("the public method retains its shape owner");
        assert_eq!(edge.id(), &surface);
        assert!(body_edges.next().is_none());
        assert!(support
            .iter()
            .all(|outcome| outcome.id() != &body_local_constant));
    }
}
