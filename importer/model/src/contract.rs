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
    /// Each item, at no path, in key order (`keys`).
    outcomes: std::sync::Arc<[crate::classify::OutcomeRecord]>,
    #[allow(dead_code, reason = "read only by the classification evidence lane")]
    keys: std::sync::Arc<[crate::classify::ItemKey]>,
    /// The paths the items are read at.
    places: std::sync::Arc<crate::classify::Places>,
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

/// The items each identity's binding is found under, each item walked
/// once: an identity is the same at every path to its item (D1208.1).
#[derive(Default)]
struct Bindings {
    /// Each binding of an item or an item of its ledgers, with the index of
    /// each item it is under.
    own: std::collections::HashMap<rawr_import_vocabulary::surface::identity::Binding, Vec<u32>>,
    /// Each implementation an item's ledgers hold.
    implementations:
        std::collections::HashSet<rawr_import_vocabulary::surface::identity::Implementation>,
}

impl Bindings {
    /// The items whose ledgers may hold `identity`, in order.
    fn candidates(&self, identity: &rawr_import_vocabulary::surface::identity::Identity) -> &[u32] {
        self.own.get(&identity.binding()).map_or(&[], Vec::as_slice)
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
    /// Each other root's alias of one of this root's modules, root alias
    /// first, and the module's path below this root: a crate's hidden
    /// segment or a whole re-export of it, which a table spells as a
    /// module re-export of the crate's own root alias (D1207.2).
    aliases: Box<[(Segments, Segments)]>,
}

/// A path's segments.
type Segments = Box<[Box<str>]>;

/// What a contract holds, in items and bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Usage {
    pub(crate) items: usize,
    pub(crate) bytes: usize,
}

/// Opaque cumulative P2 allocation proof transferred between compiler transforms.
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
        keys: std::sync::Arc<[crate::classify::ItemKey]>,
        places: std::sync::Arc<crate::classify::Places>,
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
            keys,
            places,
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
        crate::classify::resolved_digests(
            &self.graph,
            &self.outcomes,
            &self.keys,
            &self.places,
            &self.definitions,
        )
    }

    /// Each item's outcome, read at the first path that reads it.
    #[cfg(test)]
    pub(crate) fn items(&self) -> impl Iterator<Item = crate::classify::Outcome<'_>> {
        (0..self.outcomes.len()).filter_map(|index| self.item(u32::try_from(index).ok()?))
    }

    /// Iterate over exactly one closed outcome per path the bindings
    /// spell: each item read at each path that reaches it (D1208.1).
    pub fn outcomes(&self) -> impl ExactSizeIterator<Item = crate::classify::Outcome<'_>> {
        crate::classify::outcomes(&self.outcomes, &self.places, &self.definitions)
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
        // Another root whose table holds no copy of `alias`'s crate reaches
        // it by a module alias, as ratzilla's hidden segment of ratatui is
        // ratatui's own root (D1207.2): the type is below the alias there.
        for (alias, module) in &reach.aliases {
            let within = module.len() <= rest.len()
                && module
                    .iter()
                    .zip(&rest)
                    .all(|(segment, own)| **segment == **own);
            if !within {
                continue;
            }
            hidden.push(
                alias
                    .iter()
                    .map(AsRef::as_ref)
                    .chain(rest[module.len()..].iter().copied())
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
            let segment = unit.crate_segment();
            let below = definition.display_path().collect::<Vec<_>>().join("::");
            for (alias, first) in self.segments() {
                if **alias != *root && **first == *segment {
                    hidden.push(format!("{alias}::{segment}::{below}"));
                }
            }
        }
        // A type of a crate no root alias opens, held in that crate's own
        // table under its segment (D1211.1): under each root that reaches
        // the segment.
        if rawr_import_vocabulary::api::segment::named(root).is_some() {
            for (alias, segment) in self.segments() {
                if **segment == *root {
                    hidden.push(format!("{alias}::{owner}"));
                }
            }
        }
        // A crate no root is, named as rustc names it, as `tracing_core::
        // Level` is named where only one crate's `log` reaches tracing: under
        // each root whose table reaches that crate's segment, the type at
        // the same path there.
        if reach.own.is_empty() {
            for (alias, segment) in self.segments() {
                if rawr_import_vocabulary::api::segment::named(segment)
                    .is_some_and(|named| named.name == root)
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
        let aliases = self
            .graph
            .module_aliases()
            .into_iter()
            .filter(|alias| *alias.to_root == *root && *alias.root_alias != *root)
            .map(|alias| {
                (
                    std::iter::once(alias.root_alias)
                        .chain(alias.path)
                        .collect(),
                    alias.to,
                )
            })
            .collect();
        let reach = std::sync::Arc::new(Reach {
            own,
            prefixes: prefixes.into_boxed_slice(),
            aliases,
        });
        reaches.insert(root.into(), std::sync::Arc::clone(&reach));
        reach
    }

    /// Each selected root alias with a crate's segment its walk reached
    /// that crate's root under (`<alias>::<segment>`), as the roots record
    /// it. Only a segment that names a crate counts (`segment::named`).
    fn segments(&self) -> &[Segment] {
        self.segments.get_or_init(|| {
            let mut segments = self
                .graph
                .roots()
                .filter_map(|root| {
                    let mut path = root.path();
                    let first = path.next().filter(|_| path.next().is_none())?;
                    rawr_import_vocabulary::api::segment::named(first)?;
                    Some((Box::from(root.root_alias()), Box::from(first)))
                })
                .collect::<Vec<_>>();
            segments.sort_unstable();
            segments.dedup();
            segments.into_boxed_slice()
        })
    }

    /// `path` as a demand names it: one whose root is a crate's own table
    /// under its segment (D1211.1), as a type's path there is, is that
    /// crate's root under the first selected root alias that reaches it
    /// (`<alias>::<segment>::..`), which the alias's walk resolves; any
    /// other path is itself.
    #[must_use]
    pub fn demand_path<'p>(&self, path: &'p str) -> std::borrow::Cow<'p, str> {
        let root = path.split("::").next().unwrap_or_default();
        if rawr_import_vocabulary::api::segment::named(root).is_none() {
            return std::borrow::Cow::Borrowed(path);
        }
        self.segments()
            .iter()
            .find(|(_, segment)| **segment == *root)
            .map_or(std::borrow::Cow::Borrowed(path), |(alias, _)| {
                std::borrow::Cow::Owned(format!("{alias}::{path}"))
            })
    }

    /// What the name index of the dependency `path` (`alias::a::b`)
    /// starts with says about it, or `None` when that dependency was extracted
    /// whole (its exports are then complete) or is not a dependency. A path
    /// whose root is a crate's segment, that crate's own table (D1211.1),
    /// runs through a crate the index doesn't walk.
    #[must_use]
    pub fn rust_lookup(&self, path: &str) -> Option<rawr_import_vocabulary::api::ledger::Lookup> {
        let mut segments = path.split("::");
        let root = segments.next()?;
        if rawr_import_vocabulary::api::segment::named(root).is_some() {
            return Some(rawr_import_vocabulary::api::ledger::Lookup::ThroughCrate);
        }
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
    pub fn allocation(
        &self,
        limits: &rawr_import_vocabulary::limits::Limits,
    ) -> Result<Allocation, crate::surface::Error> {
        Allocation::new(self.fingerprint, self.allocation, limits)
    }

    /// Inspect the sealed cumulative Contract usage at the driver audit boundary.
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
            &self.keys,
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
            .filter_map(|index| self.item(*index))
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
            .filter_map(|index| self.item(*index))
            .find(|outcome| {
                outcome
                    .implementations()
                    .flat_map(crate::classify::ImplementationOutcome::associated)
                    .any(|associated| binding_outcome(associated, identity).is_some())
            })
    }

    /// Where another crate's table holds `identity`, an item of a trait
    /// impl that crate writes for another crate's type: the root alias of
    /// that table and the impl's segment there (D1209.2). `None` for an
    /// item its type's own entry holds.
    pub(crate) fn moved(
        &self,
        identity: &rawr_import_vocabulary::surface::identity::Identity,
    ) -> Option<(&str, String)> {
        let bindings = self.bindings.get_or_init(|| self.index_bindings());
        let (extends, implementation) = bindings
            .candidates(identity)
            .iter()
            .filter_map(|index| self.item(*index))
            .find_map(|outcome| {
                let extends = outcome.identity().definition()?;
                outcome
                    .implementations()
                    .find(|implementation| {
                        implementation.associated().any(|associated| {
                            binds(associated, identity)
                                && crate::surface::facade::contribution::extends_type(
                                    associated,
                                    extends.as_bytes(),
                                )
                        })
                    })
                    .map(|implementation| (extends, implementation))
            })?;
        let writer = implementation.writer()?;
        let root = crate::surface::facade::Homes::new(&self.graph).get(writer)?;
        Some((
            root,
            crate::surface::facade::segment(
                implementation.identity().as_bytes(),
                extends.as_bytes(),
                implementation.role(),
            ),
        ))
    }

    /// The item at `index`, read at the first path that reads it.
    fn item(&self, index: u32) -> Option<crate::classify::Outcome<'_>> {
        crate::classify::item_outcome(&self.outcomes, &self.places, &self.definitions, index)
    }

    /// Each binding the items and their associated items have, with the
    /// items, in order, it is found under: one walk of each item in place
    /// of one per lookup.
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
        for index in 0..self.outcomes.len() {
            let Ok(index) = u32::try_from(index) else {
                break;
            };
            let Some(outcome) = self.item(index) else {
                continue;
            };
            bindings
                .implementations
                .extend(outcome.implementations().map(|ledger| ledger.identity()));
            walk(outcome, index, &mut bindings.own);
        }
        bindings
    }

    /// Derive one exact alias-bound operation identity from a classified selector.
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

    /// An allocation of the same contract and limits that has retained
    /// nothing: what work done apart, as on another thread, charges, to be
    /// [`join`](Self::join)ed back in the order the work is taken.
    #[must_use = "a fork's charges count only once joined"]
    pub const fn fork(&self) -> Self {
        Self {
            contract: self.contract,
            usage: Usage { items: 0, bytes: 0 },
            item_limit: self.item_limit,
            byte_limit: self.byte_limit,
        }
    }

    /// Retain what `fork`, a [`fork`](Self::fork) of this allocation,
    /// retained.
    pub fn join(&mut self, fork: Self) -> Result<(), crate::surface::Error> {
        assert!(
            fork.contract == self.contract,
            "a fork is joined back into the allocation it was forked from"
        );
        self.retain(fork.usage.items, fork.usage.bytes)
    }

    pub(crate) fn matches(&self, contract: fingerprint::Fingerprint) -> bool {
        self.contract == contract
    }

    pub const fn limits(&self) -> (usize, usize) {
        (self.item_limit, self.byte_limit)
    }

    /// The items and bytes retained so far, which a compiler that shares
    /// what an earlier check retained charges again.
    #[must_use]
    pub const fn retained_usage(&self) -> (usize, usize) {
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
    if binds(outcome, identity) {
        return Some(outcome);
    }
    outcome
        .implementations()
        .flat_map(crate::classify::ImplementationOutcome::associated)
        .find_map(|associated| binding_outcome(associated, identity))
}

/// Whether `outcome` itself binds `identity`.
fn binds(
    outcome: crate::classify::Outcome<'_>,
    identity: &rawr_import_vocabulary::surface::identity::Identity,
) -> bool {
    outcome.identity().same_binding(identity)
        && outcome
            .representability()
            .contains_selector(outcome.identity().selector(), identity.selector())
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
