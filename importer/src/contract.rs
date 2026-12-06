//! Opaque classified Rust-to-Rawr compiler contracts.

use crate::api;

pub mod fingerprint;

/// Uninhabited marker proving every selected path has one closed outcome.
///
/// ```compile_fail
/// let _ = rawr_import::Classified {};
/// ```
pub enum Classified {}

mod phase {
    pub trait Sealed {}
}

/// A closed phase accepted by [`Contract`].
pub trait Phase: phase::Sealed {}

impl phase::Sealed for Classified {}
impl Phase for Classified {}

/// A phase-indexed immutable Rawr compiler contract.
///
/// ```compile_fail
/// let _ = rawr_import::Contract::<rawr_import::Classified> {};
/// ```
///
/// ```compile_fail
/// # fn clone_contract(contract: &rawr_import::Contract<rawr_import::Classified>) {
/// let _: rawr_import::Contract<rawr_import::Classified> = contract.clone();
/// # }
/// ```
pub struct Contract<P: Phase> {
    graph: api::Graph,
    support: std::sync::Arc<crate::classify::SupportLedger>,
    definitions: std::sync::Arc<[crate::classify::DefinitionPlan]>,
    outcomes: std::sync::Arc<[crate::classify::OutcomeRecord]>,
    /// How many bytes the canonical classified encoding is.
    #[allow(dead_code, reason = "read only by the classification evidence lane")]
    canonical: usize,
    fingerprint: fingerprint::Fingerprint,
    allocation: Usage,
    /// Each binding an outcome or one of its associated outcomes has, with
    /// the outcomes it is under, built once on the first lookup
    /// ([`Contract::outcome`]).
    bindings: std::sync::OnceLock<Bindings>,
    /// What [`Contract::hidden_owner_paths`] reads of the graph for each
    /// root, made once for the root: a check that misses thousands of
    /// members walks the graph's exports once per root, not once per miss
    /// (#2698).
    reaches: std::sync::Mutex<Reaches>,
    /// Each path's root alias and first segment where that segment is a
    /// crate's hidden one, in the graph's order, listed once.
    segments: std::sync::OnceLock<Box<[Segment]>>,
    /// The crates' trait impls a seal proves a bound by, read once for the
    /// configuration (`surface::joined`, D1159).
    trait_impls: std::sync::OnceLock<crate::surface::joined::Index>,
    phase: std::marker::PhantomData<fn() -> P>,
}

/// The outcomes each binding is found under, each set of ledgers read
/// once (D1162.3).
#[derive(Default)]
struct Bindings {
    /// Each binding of an outcome or an item of its own ledgers, with the
    /// index of each outcome it is under.
    own: std::collections::HashMap<rawr_import_vocabulary::surface::identity::Binding, Vec<u32>>,
    /// Each set item's definition and implementation, at no path, with the
    /// sets that hold it, by their index in `readers`' keys.
    shared: std::collections::HashMap<
        (
            Option<rawr_identity::Definition>,
            Option<rawr_import_vocabulary::surface::identity::Implementation>,
        ),
        Vec<u32>,
    >,
    /// The outcomes that read each set, by the set and the export they
    /// read it at.
    readers: std::collections::HashMap<
        (u32, rawr_import_vocabulary::surface::identity::Export),
        Vec<u32>,
    >,
    /// Each implementation an outcome's ledgers hold.
    implementations:
        std::collections::HashSet<rawr_import_vocabulary::surface::identity::Implementation>,
}

impl Bindings {
    /// The index of each outcome `identity`'s binding may be under, in
    /// order.
    fn candidates(
        &self,
        identity: &rawr_import_vocabulary::surface::identity::Identity,
    ) -> Vec<u32> {
        let mut found = self
            .own
            .get(&identity.binding())
            .cloned()
            .unwrap_or_default();
        for set in self
            .shared
            .get(&(identity.definition(), identity.implementation()))
            .into_iter()
            .flatten()
        {
            if let Some(readers) = self.readers.get(&(*set, identity.export())) {
                found.extend_from_slice(readers);
            }
        }
        found.sort_unstable();
        found.dedup();
        found
    }
}

/// A path's root alias and its first segment, a crate's hidden one.
type Segment = (Box<str>, Box<str>);

/// What each root reaches of the others, by the root.
type Reaches = std::collections::HashMap<Box<str>, std::sync::Arc<Reach>>;

/// What one root reaches of the others (`Contract::hidden_owner_paths`).
struct Reach {
    /// The root's own paths, each with what it names.
    own: std::collections::HashMap<
        Box<[Box<str>]>,
        rawr_import_vocabulary::api::identity::Definition,
    >,
    /// Each other root's prefix, root alias first, below which it names
    /// what this root names at the same path.
    prefixes: Box<[Box<[Box<str>]>]>,
}

/// What a contract holds, in items and bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Usage {
    pub(crate) items: usize,
    pub(crate) bytes: usize,
}

/// Opaque cumulative P2 allocation proof transferred between compiler transforms.
#[doc(hidden)]
pub struct Allocation {
    contract: fingerprint::Fingerprint,
    usage: Usage,
    item_limit: usize,
    byte_limit: usize,
}

impl Contract<Classified> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn seal(
        graph: api::Graph,
        definitions: std::sync::Arc<[crate::classify::DefinitionPlan]>,
        outcomes: std::sync::Arc<[crate::classify::OutcomeRecord]>,
        support: std::sync::Arc<crate::classify::SupportLedger>,
        canonical: usize,
        fingerprint: fingerprint::Fingerprint,
        allocation: Usage,
    ) -> Self {
        Self {
            graph,
            support,
            definitions,
            outcomes,
            canonical,
            fingerprint,
            allocation,
            bindings: std::sync::OnceLock::new(),
            trait_impls: std::sync::OnceLock::new(),
            reaches: std::sync::Mutex::default(),
            segments: std::sync::OnceLock::new(),
            phase: std::marker::PhantomData,
        }
    }

    /// Borrow the authoritative raw graph consumed by classification.
    #[must_use]
    pub const fn raw_graph(&self) -> &api::Graph {
        &self.graph
    }

    /// Return the raw API identity, independent of classifier policy.
    #[must_use]
    pub const fn raw_fingerprint(&self) -> api::Fingerprint {
        self.graph.fingerprint()
    }

    /// Return the independently versioned Rawr contract identity.
    #[must_use]
    pub const fn fingerprint(&self) -> fingerprint::Fingerprint {
        self.fingerprint
    }

    /// What a facade reads of each outcome, by digest, in outcome order.
    #[cfg(test)]
    pub(crate) fn resolved(&self) -> Result<std::sync::Arc<[[u8; 32]]>, crate::classify::Error> {
        crate::classify::resolved_digests(&self.graph, &self.outcomes, &self.definitions)
    }

    /// Iterate over exactly one closed outcome per selected export path.
    pub fn outcomes(&self) -> impl ExactSizeIterator<Item = crate::classify::Outcome<'_>> {
        self.outcomes
            .iter()
            .map(|outcome| crate::classify::Outcome::new(outcome, &self.definitions))
    }

    /// Whether a Rust path Rawr names (`alias::a::b`, root alias first)
    /// lies below a wholesale crate re-export (`pub use other_crate;`).
    /// Extraction names such a crate but walks it only on demand, so a path
    /// below it that is missing here may be demanded rather than unknown.
    pub fn reaches_through_crate_alias(&self, path: &str) -> bool {
        let mut segments = path.split("::");
        let Some(root) = segments.next() else {
            return false;
        };
        let segments = segments.collect::<Vec<_>>();
        self.graph.exports().any(|outcome| {
            let rawr_import_vocabulary::api::ledger::Path::Imported(export) = outcome else {
                return false;
            };
            let key = export.key();
            let length = key.path().count();
            key.root_alias() == root
                && length < segments.len()
                && key.path().eq(segments[..length].iter().copied())
                && self
                    .graph
                    .definitions()
                    .find(|definition| definition.id() == export.target())
                    .is_some_and(crate_root)
        })
    }

    /// `owner` (`alias::a::Type`) under each other selected root whose
    /// table reaches `alias`'s crate, by its hidden segment or a whole
    /// re-export (`other::__rawr_crate_<name>_<id>::a::Type`,
    /// `other::ratatui::a::Type`), or the crate defining the type by its
    /// hidden segment, at the type's own path there. An `owner` whose root
    /// is a crate no root is, as rustc names a type only another crate
    /// reaches, is under each root that reaches that crate's hidden
    /// segment (`other::__rawr_crate_<name>_<id>::Type`). A trait of that other
    /// crate may give the type a member by an impl for it, as ratzilla's
    /// `impl<B> WebRenderer for Terminal<B>` gives ratatui's terminal
    /// `draw_web`, and only that crate's table reaches the trait (#1450).
    #[must_use]
    pub fn hidden_owner_paths(&self, owner: &str) -> Vec<String> {
        let mut segments = owner.split("::");
        let Some(root) = segments.next() else {
            return Vec::new();
        };
        let rest = segments.collect::<Vec<_>>();
        let reach = self.reach(root);
        let mut hidden = Vec::new();
        // Another root reaches `alias`'s crate at a prefix below which it
        // names what `alias` names at the same path: its hidden segment, or
        // a module re-exporting the crate whole, as ratzilla's `pub use
        // ratatui;`. The type is at `a::Type` there; the shortest prefix
        // is the crate's root.
        for prefix in &reach.prefixes {
            hidden.push(
                prefix
                    .iter()
                    .map(AsRef::as_ref)
                    .chain(rest.iter().copied())
                    .collect::<Vec<_>>()
                    .join("::"),
            );
        }
        let rest_key = rest
            .iter()
            .map(|segment| Box::from(*segment))
            .collect::<Box<[Box<str>]>>();
        // The crate that defines the type, as ratatui re-exports
        // ratatui-core's `Terminal`: under each root whose table reaches
        // that crate's segment, the type at its own path there.
        if let Some(target) = reach.own.get(&rest_key)
            && let Some(definition) = self
                .graph
                .definitions()
                .find(|definition| definition.id() == target)
        {
            let unit = target.unit();
            let segment = format!(
                "{}{}_{}",
                rawr_import_vocabulary::api::ledger::CRATE_SEGMENT,
                unit.crate_name(),
                unit.stable_crate_id()
            );
            let below = definition.display_path().collect::<Vec<_>>().join("::");
            for (alias, first) in self.segments() {
                if **alias != *root && **first == *segment {
                    hidden.push(format!("{alias}::{segment}::{below}"));
                }
            }
        }
        // A crate no root is, named as rustc names it, as `tracing_core::
        // Level` is named where only one crate's `log` reaches tracing: under
        // each root whose table reaches that crate's segment, the type at
        // the same path there.
        if reach.own.is_empty() {
            let prefix = format!(
                "{}{root}_",
                rawr_import_vocabulary::api::ledger::CRATE_SEGMENT
            );
            for (alias, segment) in self.segments() {
                if segment
                    .strip_prefix(prefix.as_str())
                    .is_some_and(|id| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    hidden.push(
                        std::iter::once(&**alias)
                            .chain(std::iter::once(&**segment))
                            .chain(rest.iter().copied())
                            .collect::<Vec<_>>()
                            .join("::"),
                    );
                }
            }
        }
        hidden.sort_unstable();
        hidden.dedup();
        hidden
    }

    /// What `root` reaches of the other roots, made on its first ask.
    fn reach(&self, root: &str) -> std::sync::Arc<Reach> {
        let mut reaches = self
            .reaches
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(reach) = reaches.get(root) {
            return std::sync::Arc::clone(reach);
        }
        let exports = || {
            self.graph.exports().filter_map(|outcome| match outcome {
                rawr_import_vocabulary::api::ledger::Path::Imported(export) => Some(export),
                _ => None,
            })
        };
        let own = exports()
            .filter(|export| export.key().root_alias() == root)
            .map(|export| {
                (
                    export.key().path().map(Box::from).collect::<Box<[_]>>(),
                    export.target().clone(),
                )
            })
            .collect::<std::collections::HashMap<_, _>>();
        let mut prefixes = Vec::new();
        for export in exports().filter(|export| export.key().root_alias() != root) {
            let path = export
                .key()
                .path()
                .map(Box::from)
                .collect::<Vec<Box<str>>>();
            let reached =
                (1..path.len()).find(|&split| own.get(&path[split..]) == Some(export.target()));
            if let Some(split) = reached {
                prefixes.push(
                    std::iter::once(Box::from(export.key().root_alias()))
                        .chain(path[..split].iter().cloned())
                        .collect(),
                );
            }
        }
        let reach = std::sync::Arc::new(Reach {
            own,
            prefixes: prefixes.into_boxed_slice(),
        });
        reaches.insert(root.into(), std::sync::Arc::clone(&reach));
        reach
    }

    /// Each path's root alias and first segment where that segment is a
    /// crate's hidden one.
    fn segments(&self) -> &[Segment] {
        self.segments.get_or_init(|| {
            self.graph
                .exports()
                .filter_map(|outcome| match outcome {
                    rawr_import_vocabulary::api::ledger::Path::Imported(export) => {
                        let key = export.key();
                        let first = key.path().next()?;
                        first
                            .starts_with(rawr_import_vocabulary::api::ledger::CRATE_SEGMENT)
                            .then(|| (Box::from(key.root_alias()), Box::from(first)))
                    }
                    _ => None,
                })
                .collect()
        })
    }

    /// What the name index of the dependency `path` (`alias::a::b`)
    /// starts with says about it, or `None` when that dependency was extracted
    /// whole (its exports are then complete) or is not a dependency.
    #[must_use]
    pub fn rust_lookup(&self, path: &str) -> Option<rawr_import_vocabulary::api::ledger::Lookup> {
        let mut segments = path.split("::");
        let root = segments.next()?;
        let index = self
            .graph
            .name_index()
            .find(|index| index.root_alias() == root)?;
        Some(index.lookup(&segments.collect::<Vec<_>>()))
    }

    /// Iterate every alias-neutral definition plan exactly once.
    pub fn definition_plans(
        &self,
    ) -> impl ExactSizeIterator<Item = &crate::classify::DefinitionPlan> {
        self.definitions.iter()
    }

    /// Iterate every recursive support outcome exactly once in canonical order.
    pub fn support(&self) -> crate::classify::SupportOutcomes<'_> {
        self.support.outcomes()
    }

    #[cfg(test)]
    pub(crate) fn support_ledger(&self) -> &crate::classify::SupportLedger {
        &self.support
    }

    /// Borrow recursive support for one exact retained definition plan.
    pub fn definition_support(
        &self,
        definition: rawr_identity::Definition,
    ) -> Option<crate::classify::SupportOutcomes<'_>> {
        self.definitions
            .binary_search_by_key(&definition, crate::classify::DefinitionPlan::definition)
            .ok()?;
        self.support.definition_outcomes(definition)
    }

    /// Borrow recursive support for one exact retained implementation
    /// outcome. A trait's members through its `Self` are an implementation
    /// the classifier makes, which retains no support of its own.
    pub fn implementation_support(
        &self,
        implementation: rawr_import_vocabulary::surface::identity::Implementation,
    ) -> Option<crate::classify::SupportOutcomes<'_>> {
        let bindings = self.bindings.get_or_init(|| self.index_bindings());
        if !bindings.implementations.contains(&implementation) {
            return None;
        }
        Some(
            self.support
                .implementation_outcomes(implementation)
                .unwrap_or_else(|| self.support.no_outcomes()),
        )
    }

    /// The sealed cumulative classified usage, without opening an allocation.
    #[must_use]
    pub const fn usage(&self) -> Usage {
        self.allocation
    }

    /// Start the cumulative allocation ledger for Rawr facade and demand transforms.
    #[doc(hidden)]
    pub fn allocation(
        &self,
        limits: &rawr_import_vocabulary::limits::Limits,
    ) -> Result<Allocation, crate::surface::Error> {
        Allocation::new(self.fingerprint, self.allocation, limits)
    }

    /// Inspect the sealed cumulative Contract usage at the driver audit boundary.
    #[doc(hidden)]
    #[must_use]
    pub const fn driver_retained_usage(&self) -> (usize, usize) {
        (self.allocation.items, self.allocation.bytes)
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    #[allow(
        dead_code,
        reason = "used only by the private nonpublishing classification evidence lane"
    )]
    pub(crate) fn classification_evidence(
        &self,
        scratch_bytes: usize,
        stage: crate::classify::instrumentation::EvidenceStage,
    ) -> Option<crate::classify::ClassificationEvidence> {
        crate::classify::classification_evidence(
            &self.graph,
            &self.definitions,
            &self.outcomes,
            &self.support,
            self.canonical,
            self.allocation,
            scratch_bytes,
            stage,
        )
    }

    /// The crates' trait impls a seal proves a bound by, read on the first
    /// seal that asks and kept with the contract (D1159).
    pub(crate) fn trait_impls(&self) -> &crate::surface::joined::Index {
        self.trait_impls
            .get_or_init(|| crate::surface::joined::Index::of(&self.graph))
    }

    /// Look up a classified outcome by its semantic surface identity.
    #[must_use]
    pub fn outcome(
        &self,
        identity: &rawr_import_vocabulary::surface::identity::Identity,
    ) -> Option<crate::classify::Outcome<'_>> {
        let bindings = self.bindings.get_or_init(|| self.index_bindings());
        bindings
            .candidates(identity)
            .iter()
            .filter_map(|index| self.outcomes.get(*index as usize))
            .map(|outcome| crate::classify::Outcome::new(outcome, &self.definitions))
            .find_map(|outcome| binding_outcome(outcome, identity))
    }

    /// The outcome whose implementations hold `identity`, an associated
    /// item's: `Text` of `Text::boxed`. `None` for an item of no type.
    pub(crate) fn owner(
        &self,
        identity: &rawr_import_vocabulary::surface::identity::Identity,
    ) -> Option<crate::classify::Outcome<'_>> {
        let bindings = self.bindings.get_or_init(|| self.index_bindings());
        bindings
            .candidates(identity)
            .iter()
            .filter_map(|index| self.outcomes.get(*index as usize))
            .map(|outcome| crate::classify::Outcome::new(outcome, &self.definitions))
            .find(|outcome| {
                outcome
                    .implementations()
                    .flat_map(crate::classify::ImplementationOutcome::associated)
                    .any(|associated| binding_outcome(associated, identity).is_some())
            })
    }

    /// Each binding the outcomes and their associated outcomes have, with
    /// the outcomes, in order, it is found under: one walk of the contract
    /// in place of one per lookup. A set's items are walked once, at no
    /// path, and found at each path that reads the set (D1162.3).
    fn index_bindings(&self) -> Bindings {
        fn walk(
            outcome: crate::classify::Outcome<'_>,
            index: u32,
            own: &mut std::collections::HashMap<
                rawr_import_vocabulary::surface::identity::Binding,
                Vec<u32>,
            >,
        ) {
            let found = own.entry(outcome.identity().binding()).or_default();
            if found.last() != Some(&index) {
                found.push(index);
            }
            for associated in outcome
                .implementations()
                .flat_map(crate::classify::ImplementationOutcome::associated)
            {
                walk(associated, index, own);
            }
        }
        let mut bindings = Bindings::default();
        let mut sets = std::collections::HashMap::<[u8; 32], u32>::new();
        for (index, outcome) in self.outcomes().enumerate() {
            let Ok(index) = u32::try_from(index) else {
                break;
            };
            bindings
                .implementations
                .extend(outcome.implementations().map(|ledger| ledger.identity()));
            let Some(set) = outcome.set() else {
                walk(outcome, index, &mut bindings.own);
                continue;
            };
            let own = bindings
                .own
                .entry(outcome.identity().binding())
                .or_default();
            if own.last() != Some(&index) {
                own.push(index);
            }
            let next = u32::try_from(sets.len()).unwrap_or(u32::MAX);
            let held = *sets.entry(*set.digest()).or_insert_with(|| {
                set.items(&mut |identity| {
                    let found = bindings
                        .shared
                        .entry((identity.definition(), identity.implementation()))
                        .or_default();
                    if found.last() != Some(&next) {
                        found.push(next);
                    }
                });
                next
            });
            let readers = bindings
                .readers
                .entry((held, outcome.identity().export()))
                .or_default();
            readers.push(index);
        }
        bindings
    }

    /// Derive one exact alias-bound operation identity from a classified selector.
    #[doc(hidden)]
    pub fn select(
        &self,
        base: &rawr_import_vocabulary::surface::identity::Identity,
        selector: rawr_identity::Selector,
    ) -> Result<Option<rawr_import_vocabulary::surface::identity::Identity>, crate::classify::Error>
    {
        let Some(outcome) = self.outcome(base) else {
            return Ok(None);
        };
        let selected = base.selected(selector);
        Ok(outcome
            .representability()
            .contains_selector(outcome.identity().selector(), selected.selector())
            .then_some(selected))
    }

    /// Check one exact selector against an alias-bound classified identity
    /// without allocating the selected identity.
    #[doc(hidden)]
    #[must_use]
    pub fn accepts(
        &self,
        base: &rawr_import_vocabulary::surface::identity::Identity,
        selector: &rawr_identity::Selector,
    ) -> bool {
        self.outcome(base).is_some_and(|outcome| {
            outcome
                .representability()
                .contains_selector(outcome.identity().selector(), selector)
        })
    }
}

impl Usage {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn classified(
        graph: &crate::api::Graph,
        definitions: &[crate::classify::DefinitionPlan],
        outcomes: &[crate::classify::OutcomeRecord],
        support: &crate::classify::SupportLedger,
        canonical_bytes: usize,
        precharged: (usize, usize),
        item_limit: usize,
        byte_limit: usize,
    ) -> Result<Self, crate::classify::Error> {
        let graph_usage = graph.allocation();
        let mut items = graph_usage
            .items
            .checked_add(1)
            .ok_or(crate::classify::Error::Limit {
                resource: "classified retained items",
                limit: item_limit,
                actual: usize::MAX,
            })?;
        items = items
            .checked_add(definitions.len())
            .and_then(|items| items.checked_add(support.groups_len()))
            .and_then(|items| items.checked_add(support.len()))
            .and_then(|items| items.checked_add(support.rejections_len()))
            .and_then(|items| {
                outcomes.iter().try_fold(items, |items, outcome| {
                    items.checked_add(outcome.retained_items()?)
                })
            })
            .and_then(|items| items.checked_add(crate::classify::shared_items(outcomes)?))
            .ok_or(crate::classify::Error::Limit {
                resource: "classified retained items",
                limit: item_limit,
                actual: usize::MAX,
            })?;
        if items > item_limit {
            return Err(crate::classify::Error::Limit {
                resource: "classified retained items",
                limit: item_limit,
                actual: items,
            });
        }
        if items != precharged.0 {
            return Err(crate::classify::Error::Cardinality);
        }
        if precharged.1 > byte_limit {
            return Err(crate::classify::Error::Limit {
                resource: "classified retained bytes",
                limit: byte_limit,
                actual: precharged.1,
            });
        }
        if canonical_bytes > precharged.1 || graph_usage.bytes > precharged.1 {
            return Err(crate::classify::Error::Cardinality);
        }
        Ok(Self {
            items,
            bytes: precharged.1,
        })
    }
}

impl Allocation {
    #[cfg(feature = "test-fixtures")]
    pub(crate) fn fixture(
        contract: fingerprint::Fingerprint,
        limits: &rawr_import_vocabulary::limits::Limits,
    ) -> Self {
        Self {
            contract,
            usage: Usage { items: 0, bytes: 0 },
            item_limit: limits.classified_contract_items,
            byte_limit: limits.classified_contract_bytes,
        }
    }

    pub(crate) fn new(
        contract: fingerprint::Fingerprint,
        usage: Usage,
        limits: &rawr_import_vocabulary::limits::Limits,
    ) -> Result<Self, crate::surface::Error> {
        let allocation = Self {
            contract,
            usage: Usage { items: 0, bytes: 0 },
            item_limit: limits.classified_contract_items,
            byte_limit: limits.classified_contract_bytes,
        };
        let mut allocation = allocation;
        allocation.retain(usage.items, usage.bytes)?;
        Ok(allocation)
    }

    /// Precharge exact newly retained items and bytes before ownership or reserve.
    #[doc(hidden)]
    pub fn retain(&mut self, items: usize, bytes: usize) -> Result<(), crate::surface::Error> {
        let actual_items =
            self.usage
                .items
                .checked_add(items)
                .ok_or(crate::surface::Error::Limit {
                    resource: "P2 cumulative retained items",
                    limit: self.item_limit,
                    actual: usize::MAX,
                })?;
        let actual_bytes =
            self.usage
                .bytes
                .checked_add(bytes)
                .ok_or(crate::surface::Error::Limit {
                    resource: "P2 cumulative retained bytes",
                    limit: self.byte_limit,
                    actual: usize::MAX,
                })?;
        self.usage = Usage {
            items: actual_items,
            bytes: actual_bytes,
        };
        Ok(())
    }

    /// Precharge checked aggregate ownership without disguising arithmetic overflow.
    #[doc(hidden)]
    pub fn retain_checked(
        &mut self,
        items: Option<usize>,
        bytes: Option<usize>,
    ) -> Result<(), crate::surface::Error> {
        let items = items.ok_or(crate::surface::Error::Limit {
            resource: "P2 cumulative retained items",
            limit: self.item_limit,
            actual: usize::MAX,
        })?;
        let bytes = bytes.ok_or(crate::surface::Error::Limit {
            resource: "P2 cumulative retained bytes",
            limit: self.byte_limit,
            actual: usize::MAX,
        })?;
        self.retain(items, bytes)
    }

    pub(crate) fn matches(&self, contract: fingerprint::Fingerprint) -> bool {
        self.contract == contract
    }

    pub(crate) const fn limits(&self) -> (usize, usize) {
        (self.item_limit, self.byte_limit)
    }

    /// The items and bytes retained so far, which a compiler that shares
    /// what an earlier check retained charges again.
    #[doc(hidden)]
    #[must_use]
    pub const fn retained_usage(&self) -> (usize, usize) {
        (self.usage.items, self.usage.bytes)
    }

    #[doc(hidden)]
    #[must_use]
    pub const fn driver_usage(&self) -> (usize, usize) {
        (self.usage.items, self.usage.bytes)
    }

    #[cfg(test)]
    pub(crate) const fn usage(&self) -> (usize, usize) {
        (self.usage.items, self.usage.bytes)
    }
}

/// A crate root module is spelled by its crate name alone, once in its own
/// crate's fragment and crate-qualified (twice) in another's.
fn crate_root(definition: &rawr_import_vocabulary::api::model::Definition) -> bool {
    let name = definition.id().unit().crate_name();
    matches!(
        definition.kind(),
        rawr_import_vocabulary::api::model::Kind::Module
    ) && matches!(definition.display_path().count(), 1 | 2)
        && definition.display_path().all(|segment| segment == name)
}

/// `outcome`, or the associated outcome below it, that binds `identity`:
/// a member of a type, or of the opaque type a trait's method gives, which
/// is below that method (`classify::method_opaque_implementations`).
fn binding_outcome<'contract>(
    outcome: crate::classify::Outcome<'contract>,
    identity: &rawr_import_vocabulary::surface::identity::Identity,
) -> Option<crate::classify::Outcome<'contract>> {
    if outcome.identity().same_binding(identity)
        && outcome
            .representability()
            .contains_selector(outcome.identity().selector(), identity.selector())
    {
        return Some(outcome);
    }
    outcome
        .implementations()
        .flat_map(crate::classify::ImplementationOutcome::associated)
        .find_map(|associated| binding_outcome(associated, identity))
}

#[cfg(test)]
mod tests {
    use super::{fingerprint, Allocation, Usage};

    /// The binding index finds what a walk of every outcome finds, for each
    /// outcome and each associated outcome of its implementations.
    #[test]
    fn an_outcome_is_found_by_its_binding_as_by_a_walk() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let contract = crate::test_fixture::graph()
            .classify(&crate::classify::Policy::standard(), &limits)
            .expect("the fixture graph classifies");
        let walked = |identity: &rawr_import_vocabulary::surface::identity::Identity| {
            contract
                .outcomes()
                .find_map(|outcome| super::binding_outcome(outcome, identity))
                .map(|outcome| outcome.identity().to_identity())
        };
        let mut checked = 0;
        for outcome in contract.outcomes() {
            let associated = outcome
                .implementations()
                .flat_map(crate::classify::ImplementationOutcome::associated);
            for each in std::iter::once(outcome).chain(associated) {
                let identity = each.identity().to_identity();
                assert_eq!(
                    contract
                        .outcome(&identity)
                        .map(|found| found.identity().to_identity()),
                    walked(&identity),
                );
                checked += 1;
            }
        }
        assert!(checked > 0);
    }

    const CONTRACT: fingerprint::Fingerprint = fingerprint::Fingerprint([0x43; 32]);

    #[test]
    fn allocation_seeds_the_exact_classified_contract_authority_atomically() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let exact = Usage {
            items: limits.classified_contract_items,
            bytes: limits.classified_contract_bytes,
        };
        let allocation = Allocation::new(CONTRACT, exact, &limits)
            .expect("the exact classified Contract boundary is accepted");
        assert_eq!(allocation.usage(), (exact.items, exact.bytes));
        assert_eq!(allocation.limits(), (exact.items, exact.bytes));
    }

    #[test]
    fn classified_contract_allocation_is_isolated_from_unrelated_authorities() {
        let standard = rawr_import_vocabulary::limits::Limits::standard();
        let mut isolated = standard;
        isolated.items = 0;
        isolated.json_bytes = 0;
        isolated.canonical_items = 0;
        isolated.canonical_bytes = 0;
        isolated.input_proof_bytes = 0;
        isolated.retained_graph_items = 0;
        isolated.retained_graph_bytes = 0;

        let usage = Usage {
            items: standard.classified_contract_items,
            bytes: standard.classified_contract_bytes,
        };
        let allocation = Allocation::new(CONTRACT, usage, &isolated)
            .expect("unrelated authorities do not constrain Contract retention");
        assert_eq!(
            allocation.limits(),
            (
                standard.classified_contract_items,
                standard.classified_contract_bytes,
            )
        );
    }

    #[test]
    fn later_retain_remains_one_atomic_cumulative_transaction() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let seed = Usage {
            items: limits.classified_contract_items - 1,
            bytes: limits.classified_contract_bytes - 1,
        };
        let mut allocation = Allocation::new(CONTRACT, seed, &limits)
            .expect("the classified Contract seed is within its authority");
        allocation
            .retain(1, 1)
            .expect("the exact later cumulative boundary is accepted");
        let retained = allocation.usage();
        assert_eq!(
            retained,
            (
                limits.classified_contract_items,
                limits.classified_contract_bytes,
            )
        );
        allocation
            .retain(usize::MAX, 0)
            .expect_err("checked overflow refuses");
        assert_eq!(allocation.usage(), retained);
    }
}
