//! A target's implementation ledgers, classified, held and written once
//! for every path to the target (D1145.2, D1162).
//!
//! An export's outcome reads the ledger of each impl of its target, and
//! each associated item there names the path: its export, its identity's
//! export digest (and so its semantic digest) and its origin's source. A
//! type's ledgers can run to megabytes, as `Clone`'s hold every impl of it
//! the graph has, and a crate that re-exports all of `core` reaches each
//! of its types by a dozen paths. So the first path to a target that is
//! classified classifies its ledgers and moves them to
//! [`Export::NOWHERE`], a set ([`Held`]) that every other path to the
//! target takes without classifying them again ([`Sets::target`]). An
//! outcome holds its set by reference, with the places of the set's items
//! its own path rejects as unnameable ([`Placed`]), and its view reads
//! each item at its own path (`Outcome::implementations`).
//!
//! A target whose ledgers name a path of their own, as an alias that
//! passes its parameters on names the type it passes them to, holds no
//! set: each path to it classifies and keeps its own.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::premise::{self, Digest};
use super::{layout, Error, ImplementationRecord, OutcomeRecord};
use rawr_import_vocabulary::api::model::Span;
use rawr_import_vocabulary::classify::representability::{self, Representability};
use rawr_import_vocabulary::surface::identity::Export;

/// An implementation set: an outcome's ledgers at no path, with their
/// digest.
#[derive(Debug)]
pub(crate) struct Held {
    pub(super) digest: Digest,
    pub(super) records: Box<[ImplementationRecord]>,
}

impl Held {
    /// The set's digest.
    pub(crate) const fn digest(&self) -> &Digest {
        &self.digest
    }

    /// Give `visit` the identity of each item of the set, at no path, at
    /// any depth.
    pub(crate) fn items(
        &self,
        visit: &mut impl FnMut(&rawr_import_vocabulary::surface::identity::Identity),
    ) {
        fn items(
            set: &[ImplementationRecord],
            visit: &mut impl FnMut(&rawr_import_vocabulary::surface::identity::Identity),
        ) {
            for item in set
                .iter()
                .flat_map(|implementation| &implementation.associated)
            {
                visit(&item.identity);
                items(&item.implementations, visit);
            }
        }
        items(&self.records, visit);
    }
}

/// A set, shared by every record and outcome that names it.
pub(super) type Set = Arc<Held>;

/// A record's reference to its set: the set's digest, as a record writes
/// it, and the set once its layer's sets are read.
#[derive(Clone)]
pub(super) struct Shared {
    pub(super) digest: Digest,
    pub(super) set: Option<Set>,
}

impl Serialize for Shared {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        rawr_import_vocabulary::hex::serialize(&self.digest, serializer)
    }
}

impl<'de> Deserialize<'de> for Shared {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self {
            digest: rawr_import_vocabulary::hex::deserialize(deserializer)?,
            set: None,
        })
    }
}

/// An outcome's set, as its path reads it: the set, and the items of it
/// the path rejects as unnameable.
#[derive(Clone, Debug)]
pub(crate) struct Placed {
    pub(super) set: Set,
    pub(super) rejected: Arc<Rejections>,
}

impl Placed {
    /// `set`, of which its path rejects no item.
    pub(super) fn whole(set: Set) -> Self {
        Self {
            set,
            rejected: Arc::default(),
        }
    }

    /// The set's digest.
    pub(super) fn digest(&self) -> &Digest {
        &self.set.digest
    }

    /// The set's records, at no path.
    pub(super) fn records(&self) -> &[ImplementationRecord] {
        &self.set.records
    }
}

impl PartialEq for Placed {
    fn eq(&self, other: &Self) -> bool {
        self.set.digest == other.set.digest && self.rejected == other.rejected
    }
}

impl Eq for Placed {}

impl PartialOrd for Placed {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Placed {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.set.digest, &self.rejected).cmp(&(other.set.digest, &other.rejected))
    }
}

/// The items of a set one path rejects as unnameable, each by its place
/// and with its rejection. The path's outcome is place 0, and each
/// associated item of the set follows in order, each before the items
/// under it.
#[derive(Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Rejections(Box<[Rejection]>);

/// One item of a set a path rejects: its place and its rejection.
#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Rejection {
    pub(super) place: u32,
    pub(super) representability: Representability,
}

impl Rejections {
    /// The rejection of the item at `place`, if it is rejected.
    pub(super) fn get(&self, place: u32) -> Option<&Representability> {
        self.0
            .binary_search_by_key(&place, |rejection| rejection.place)
            .ok()
            .map(|found| &self.0[found].representability)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The places rejected, in order.
    pub(super) fn places(&self) -> impl ExactSizeIterator<Item = u32> + '_ {
        self.0.iter().map(|rejection| rejection.place)
    }

    /// The rejections of `set`'s items at `places`, each its declaration
    /// unnameable: what a stored outcome's places read back as.
    pub(super) fn of_places(set: &[ImplementationRecord], places: &[u32]) -> Result<Self, Error> {
        let mut rejections = Vec::new();
        rejections
            .try_reserve_exact(places.len())
            .map_err(|_| Error::Allocation)?;
        let mut wanted = places.iter().copied().peekable();
        let mut place = 0_u32;
        walk(set, &mut place, &mut |place, item| {
            if wanted.peek() == Some(&place) {
                wanted.next();
                let span = item.origin.as_ref().ok_or(Error::Canonical)?.declaration();
                rejections.push(Rejection {
                    place,
                    representability: unnameable(span),
                });
            }
            Ok(())
        })?;
        if wanted.next().is_some() {
            return Err(Error::Canonical);
        }
        Ok(Self(rejections.into_boxed_slice()))
    }
}

/// The rejection of an item whose types Rawr code can't name, declared at
/// `span`.
pub(super) fn unnameable(span: &Span) -> Representability {
    Representability::Rejected(representability::reject::Reason::classification(
        representability::reject::Kind::UnnameableType,
        span.clone(),
    ))
}

/// Give `visit` each associated item of `set` with its place, in order,
/// each before the items under it; `place` is the place before the first.
pub(super) fn walk(
    set: &[ImplementationRecord],
    place: &mut u32,
    visit: &mut impl FnMut(u32, &OutcomeRecord) -> Result<(), Error>,
) -> Result<(), Error> {
    for implementation in set {
        for item in &implementation.associated {
            *place = place.checked_add(1).ok_or(Error::IndexOverflow)?;
            visit(*place, item)?;
            walk(&item.implementations, place, visit)?;
        }
    }
    Ok(())
}

/// How many places `item` and the items under it take.
pub(super) fn places(item: &OutcomeRecord) -> u32 {
    item.implementations
        .iter()
        .flat_map(|implementation| implementation.associated.iter())
        .map(places)
        .fold(1, u32::saturating_add)
}

/// A set read at a path: its root, and whether the path's own segments
/// are nameable, all a placed item's nameability reads of its path.
#[derive(Eq, Hash, PartialEq)]
struct Reading {
    digest: Digest,
    root: Box<str>,
    nameable: bool,
}

/// What a target's first fresh path found of its ledgers.
#[derive(Clone)]
pub(super) enum Target {
    /// A set every path to the target takes, with what classifying it read.
    Shared(Set, Arc<premise::Part>),
    /// No ledgers, and what finding none read.
    Empty(Arc<premise::Part>),
    /// Ledgers that name a path of their own: each path classifies its own.
    Own,
}

/// The sets a classification's records and outcomes share, each held
/// once; the set each target's paths share; and the items of each set a
/// root rejects as unnameable.
#[derive(Default)]
pub(super) struct Sets {
    sets: Mutex<HashMap<Digest, Set>>,
    targets: Mutex<BTreeMap<rawr_import_vocabulary::api::identity::Definition, Target>>,
    rejections: Mutex<HashMap<Reading, Arc<Rejections>>>,
    /// The graph's implementations, by identity: the order a set keeps.
    layout: std::sync::OnceLock<layout::Implementations>,
}

impl Sets {
    /// Keep `layout`, the order each set keeps its ledgers in.
    pub(super) fn lay_out(&self, layout: layout::Implementations) {
        let _ = self.layout.set(layout);
    }

    /// The set of `digest`, `set` unless one is held already.
    pub(super) fn intern(&self, digest: Digest, set: impl FnOnce() -> Set) -> Set {
        let mut sets = self.sets.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(sets.entry(digest).or_insert_with(set))
    }

    /// The set of `digest`, if one is held.
    pub(super) fn get(&self, digest: &Digest) -> Option<Set> {
        self.sets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(digest)
            .cloned()
    }

    /// What the first fresh path to `target` found of its ledgers, if one
    /// was classified.
    pub(super) fn target(
        &self,
        target: &rawr_import_vocabulary::api::identity::Definition,
    ) -> Option<Target> {
        self.targets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(target)
            .cloned()
    }

    /// `records`, `target`'s ledgers as the path `here` classified them
    /// reading `reads`, as the set every path to the target takes: `None`
    /// when they name a path of their own, which each path keeps.
    pub(super) fn share(
        &self,
        target: &rawr_import_vocabulary::api::identity::Definition,
        records: &[ImplementationRecord],
        here: &Place,
        reads: premise::Part,
    ) -> Result<Option<Set>, Error> {
        if records.is_empty() {
            self.targets
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(target.clone())
                .or_insert_with(|| Target::Empty(Arc::new(reads)));
            return Ok(None);
        }
        let nowhere = Place::nowhere();
        let mut set = moved(records, here, &nowhere);
        if !at(&set, &nowhere) {
            self.targets
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(target.clone())
                .or_insert(Target::Own);
            return Ok(None);
        }
        let layout = self.layout.get().ok_or(Error::Cardinality)?;
        layout.restore_ledgers(&mut set);
        // The set's canonical bytes, which name each plan by its
        // definition, never by its index in one graph's plans: one set
        // has one digest in every graph that holds it.
        let digest = super::set_digest(&set, layout)?;
        let set = self.intern(digest, || {
            Arc::new(Held {
                digest,
                records: set,
            })
        });
        let target = self
            .targets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(target.clone())
            .or_insert_with(|| Target::Shared(Arc::clone(&set), Arc::new(reads)))
            .clone();
        Ok(match target {
            Target::Shared(set, _) => Some(set),
            Target::Empty(_) | Target::Own => None,
        })
    }

    /// The items of `set` a path at `root`, whose own segments are
    /// `nameable` or not, rejects: `reject` reads them once for each.
    pub(super) fn rejections(
        &self,
        set: &Held,
        root: &str,
        nameable: bool,
        reject: impl FnOnce() -> Result<Rejections, Error>,
    ) -> Result<Arc<Rejections>, Error> {
        let key = Reading {
            digest: set.digest,
            root: Box::from(root),
            nameable,
        };
        if let Some(found) = self
            .rejections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            return Ok(Arc::clone(found));
        }
        let rejections = Arc::new(reject()?);
        Ok(Arc::clone(
            self.rejections
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key)
                .or_insert(rejections),
        ))
    }
}

impl Rejections {
    /// The rejections of `rejected`, each place with its rejection, in
    /// order of place.
    pub(super) fn new(mut rejected: Vec<Rejection>) -> Self {
        rejected.sort_unstable_by_key(|rejection| rejection.place);
        Self(rejected.into_boxed_slice())
    }
}

/// `outcome` without its ledgers, which are never copied.
pub(super) fn bare(outcome: &OutcomeRecord) -> OutcomeRecord {
    OutcomeRecord {
        export: outcome.export.clone(),
        identity: outcome.identity.clone(),
        name: outcome.name.clone(),
        origin: outcome.origin.clone(),
        evidence: outcome.evidence.clone(),
        implementations: Box::default(),
        shared: None,
        variant: outcome.variant.clone(),
        member: outcome.member,
        trait_of: outcome.trait_of,
        std_trait: outcome.std_trait.clone(),
        outputs: outcome.outputs.clone(),
    }
}

/// Where an outcome's ledgers name its path.
pub(super) struct Place {
    export: rawr_import_vocabulary::api::identity::Export,
    identity: Export,
    source: Option<Span>,
}

impl Place {
    /// The path of an outcome at `export`, of identity export `identity`,
    /// from `source`.
    pub(super) const fn new(
        export: rawr_import_vocabulary::api::identity::Export,
        identity: Export,
        source: Option<Span>,
    ) -> Self {
        Self {
            export,
            identity,
            source,
        }
    }

    /// No path: an export no root alias spells, and a source in no file.
    pub(super) fn nowhere() -> Self {
        Self {
            export: nowhere_export(),
            identity: Export::NOWHERE,
            source: Some(nowhere_source()),
        }
    }
}

/// The export of an item at no path.
pub(super) fn nowhere_export() -> rawr_import_vocabulary::api::identity::Export {
    rawr_import_vocabulary::api::identity::Export::new(
        Box::default(),
        Box::default(),
        rawr_import_vocabulary::api::identity::Namespace::Type,
    )
}

/// The source of an item at no path.
pub(super) fn nowhere_source() -> Span {
    Span::new(Box::default(), 0, 0, 0, 0, 0, 0)
}

/// Whether every item of `implementations`, at any depth, is at `place`.
fn at(implementations: &[ImplementationRecord], place: &Place) -> bool {
    implementations.iter().all(|implementation| {
        implementation.associated.iter().all(|item| {
            item.export == place.export
                && item.identity.export() == place.identity
                && item
                    .origin
                    .as_ref()
                    .is_none_or(|origin| Some(origin.source()) == place.source.as_ref())
                && at(&item.implementations, place)
        })
    })
}

/// `implementations` with each item, at any depth, that names `from`
/// naming `to` instead.
pub(super) fn moved(
    implementations: &[ImplementationRecord],
    from: &Place,
    to: &Place,
) -> Box<[ImplementationRecord]> {
    implementations
        .iter()
        .map(|implementation| ImplementationRecord {
            identity: implementation.identity,
            span: implementation.span.clone(),
            associated: implementation
                .associated
                .iter()
                .map(|associated| moved_item(associated, from, to))
                .collect(),
        })
        .collect()
}

fn moved_item(item: &OutcomeRecord, from: &Place, to: &Place) -> OutcomeRecord {
    let mut item = OutcomeRecord {
        implementations: moved(&item.implementations, from, to),
        ..bare(item)
    };
    if item.export == from.export {
        item.export.clone_from(&to.export);
    }
    if item.identity.export() == from.identity {
        item.identity = item.identity.at_export(to.identity);
    }
    if let (Some(origin), Some(from), Some(to)) = (&mut item.origin, &from.source, &to.source)
        && origin.source() == from
    {
        *origin = representability::origin::Set::new(to.clone(), origin.declaration().clone());
    }
    item
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::super::{Authority, Outcome, Policy, SHARING};
    use crate::api;

    fn fixtures() -> [api::Graph; 6] {
        [
            crate::test_fixture::iced_profile(),
            crate::test_fixture::graph(),
            crate::test_fixture::native_shapes(),
            crate::test_fixture::opaque_left_out_functions(),
            crate::test_fixture::classification_implementation_outcomes(),
            crate::test_fixture::representability_families(),
        ]
    }

    /// `graph` classified, each target's ledgers shared or each path's
    /// classified on its own.
    fn classified(
        graph: &api::Graph,
        sharing: bool,
    ) -> (super::super::ClassifiedParts, super::super::items::Items) {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        SHARING.set(sharing);
        let classified =
            graph.classify_items_on(&Policy::standard(), Authority::production(&limits), 8, &[]);
        SHARING.set(true);
        let (parts, _, items) = classified.expect("the fixture classifies");
        (parts, items)
    }

    /// `view`, read where its path reads it, is `own`, the path's own
    /// classification, field by field, with each ledger and each item
    /// under it.
    fn same(view: Outcome<'_>, own: Outcome<'_>, path: &str) {
        assert_eq!(view.export(), own.export(), "{path}: export");
        assert_eq!(
            view.identity().to_identity(),
            own.identity().to_identity(),
            "{path}: identity"
        );
        assert_eq!(
            view.identity().semantic(),
            *own.identity().to_identity().as_bytes(),
            "{path}: identity digest"
        );
        assert_eq!(view.name(), own.name(), "{path}: name");
        assert_eq!(view.origin(), own.origin(), "{path}: origin");
        assert_eq!(
            view.representability(),
            own.representability(),
            "{path}: representability"
        );
        assert_eq!(view.variant(), own.variant(), "{path}: variant");
        assert_eq!(view.member(), own.member(), "{path}: member");
        assert_eq!(view.trait_of(), own.trait_of(), "{path}: trait");
        assert_eq!(view.outputs(), own.outputs(), "{path}: outputs");
        assert_eq!(
            view.implementations().len(),
            own.implementations().len(),
            "{path}: ledgers"
        );
        for (index, (view, own)) in view
            .implementations()
            .zip(own.implementations())
            .enumerate()
        {
            assert_eq!(view.identity(), own.identity(), "{path}: ledger {index}");
            assert_eq!(view.span(), own.span(), "{path}: ledger {index} span");
            assert_eq!(
                view.associated().len(),
                own.associated().len(),
                "{path}: ledger {index} items"
            );
            for (view, own) in view.associated().zip(own.associated()) {
                same(view, own, &format!("{path}::{}", own.name()));
            }
        }
    }

    /// Every outcome read through the set its path shares equals the
    /// path's own classification of its ledgers, field by field, at every
    /// depth: the copy each path held before (D1162.3).
    #[test]
    fn a_set_read_at_a_path_is_the_paths_own_classification() {
        let mut shared = 0;
        for graph in fixtures() {
            let (views, _) = classified(&graph, true);
            let (own, _) = classified(&graph, false);
            assert_eq!(views.outcomes().len(), own.outcomes().len());
            for (view, own) in views.outcomes().zip(own.outcomes()) {
                shared += usize::from(view.set().is_some());
                assert!(own.set().is_none());
                same(view, own, own.name());
            }
        }
        assert!(shared > 0, "a fixture's path reads a set");
    }

    /// The first fresh path to a target classifies its ledgers, and every
    /// other path to it takes that set, held once; each records what
    /// classifying the set read, as a path that classifies its own does.
    #[test]
    fn the_paths_to_a_target_take_its_first_paths_set() {
        let mut taken = 0;
        for graph in fixtures() {
            let (views, items) = classified(&graph, true);
            let (_, own) = classified(&graph, false);
            let mut sets = std::collections::BTreeMap::new();
            for outcome in views.outcomes() {
                let Some(set) = outcome.set() else {
                    continue;
                };
                let held = sets.entry(*set.digest()).or_insert((set, 0));
                assert!(std::ptr::eq(held.0, set), "a set is held once");
                held.1 += 1;
            }
            taken += sets.values().filter(|(_, paths)| *paths > 1).count();
            // What each path's record read, by its key.
            let reads = |items: &super::super::items::Items| {
                items
                    .exports
                    .iter()
                    .map(|(export, records)| {
                        let keys = records[0]
                            .premises()
                            .iter()
                            .map(|index| items.keys[*index as usize].0.clone())
                            .collect::<BTreeSet<_>>();
                        (export.clone(), keys)
                    })
                    .collect::<std::collections::BTreeMap<_, _>>()
            };
            assert_eq!(reads(&items), reads(&own));
        }
        assert!(
            taken > 0,
            "a fixture reaches a target with impls by two paths"
        );
    }

    /// The items of an impl with no member of the target name one
    /// rejection, held once for the impl; an item rejected otherwise, or
    /// classified, keeps its own (D1162.4).
    #[test]
    fn an_impl_with_no_member_of_the_target_holds_one_rejection() {
        use super::super::{shared_rejection, OutcomeEvidence};
        use super::{Arc, Representability};
        use rawr_import_vocabulary::classify::representability::reject;
        let span = |start| super::Span::new("lib.rs".into(), start, start + 1, 1, 1, 1, 2);
        let rejected = |kind, start| {
            OutcomeEvidence::Inline(Arc::new(Representability::Rejected(
                reject::Reason::classification(kind, span(start)),
            )))
        };
        let inline = |evidence: &OutcomeEvidence| match evidence {
            OutcomeEvidence::Inline(representability) => Arc::clone(representability),
            OutcomeEvidence::Plan { .. } => unreachable!("an item rejected inline"),
        };
        let mut rejection = None;
        let first = inline(&shared_rejection(
            rejected(reject::Kind::GenericImplementation, 4),
            &mut rejection,
        ));
        let second = inline(&shared_rejection(
            rejected(reject::Kind::GenericImplementation, 4),
            &mut rejection,
        ));
        assert!(Arc::ptr_eq(&first, &second), "the impl's items share it");
        let other = inline(&shared_rejection(
            rejected(reject::Kind::UnsafeImplementation, 4),
            &mut rejection,
        ));
        assert!(!Arc::ptr_eq(&first, &other), "another rejection is its own");
        assert_eq!(
            *other,
            *inline(&rejected(reject::Kind::UnsafeImplementation, 4))
        );
    }
}
