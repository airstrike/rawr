//! Each item's classification, with what it read, for a later
//! classification to take where the item reads the same (#1618).
//!
//! A classification records each definition's plan and each export's
//! outcome beside the keys it read (`premise`), with each key's digest in
//! the graph it classified. A later classification of another graph takes
//! an item's record when the item is the same and every key it read has
//! the same digest there: the item's classification would read the same,
//! so it would be the same. The rest it classifies. What every item shares
//! — the support ledger, the fields no path names, nameability — is
//! computed again whole.
//!
//! A definition's record keeps the plan's bytes in the canonical contract
//! too, with their digest and what the passes over every plan changed of
//! it ([`Fragment`]). A later classification that takes the record, and
//! whose passes change the same of it, writes those bytes into its
//! contract rather than encoding the plan again, and a plan reads what the
//! item gives it by their digest (`resolved`). An export's record keeps
//! its outcome once, and its ledgers in a set every path to its target
//! shares (`sets`, D1145.2): its bytes are encoded again when it is taken.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use serde::ser::SerializeStruct as _;
use serde::{Deserialize, Serialize};

use super::premise::{Digest, Key};
use super::sets::{self, Sets, Shared};
use super::{
    Context, DefinitionPlan, Error, ImplementationRecord, OpaqueBound, OutcomeEvidence,
    OutcomeRecord,
};
use rawr_import_vocabulary::classify::representability;

/// What classifications found for each item, and what each read: for an
/// item classified under other reads, a record of each, newest first.
/// Written with the implementation sets its export records name, each
/// once, after them (`sets`).
#[derive(Default)]
pub struct Items {
    /// Every key an item read, with its digest in the classified graph.
    pub(super) keys: Box<[(Key, Digested)]>,
    pub(super) definitions:
        BTreeMap<rawr_import_vocabulary::api::identity::Definition, Vec<Definition>>,
    pub(super) exports: BTreeMap<rawr_import_vocabulary::api::identity::Export, Vec<Export>>,
    /// How many definitions and exports the classification that gave
    /// these classified anew, rather than taking an earlier record.
    fresh: Fresh,
}

impl Serialize for Items {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut sets = BTreeMap::<Digested, &[ImplementationRecord]>::new();
        for record in self.exports.values().flatten() {
            if let Some(shared) = &record.implementations {
                let set = shared
                    .set
                    .as_deref()
                    .ok_or_else(|| serde::ser::Error::custom("an export's set was not read"))?;
                sets.insert(Digested(shared.digest), &set.records);
            }
        }
        let mut state = serializer.serialize_struct("Items", 4)?;
        state.serialize_field("keys", &self.keys)?;
        state.serialize_field("definitions", &Entries(&self.definitions))?;
        state.serialize_field("exports", &Entries(&self.exports))?;
        state.serialize_field("implementations", &Entries(&sets))?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for Items {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// [`Items`] as their layer writes them.
        #[derive(Deserialize)]
        struct Stored {
            keys: Box<[(Key, Digested)]>,
            #[serde(deserialize_with = "from_entries")]
            definitions:
                BTreeMap<rawr_import_vocabulary::api::identity::Definition, Vec<Definition>>,
            #[serde(deserialize_with = "from_entries")]
            exports: BTreeMap<rawr_import_vocabulary::api::identity::Export, Vec<Export>>,
            #[serde(default, deserialize_with = "from_entries")]
            implementations: BTreeMap<Digested, Box<[ImplementationRecord]>>,
        }
        let stored = Stored::deserialize(deserializer)?;
        let mut items = Self {
            keys: stored.keys,
            definitions: stored.definitions,
            exports: stored.exports,
            fresh: Fresh::default(),
        };
        items.resolve(stored.implementations);
        Ok(items)
    }
}

/// A key's digest, as a record writes it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(super) struct Digested(#[serde(with = "rawr_import_vocabulary::hex")] pub(super) Digest);

/// How many items a classification classified anew, and how many plans
/// and outcomes it encoded into its contract rather than taking their
/// bytes from a record.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Fresh {
    pub definitions: usize,
    pub exports: usize,
    pub encoded: Encoded,
}

/// How many plans and outcomes a classification encoded.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Encoded {
    pub definitions: usize,
    pub exports: usize,
}

/// An item's bytes in the canonical contract and their digest, once the
/// passes over every item changed what `changed` says of the record's
/// value: the positions of a plan's fields they dropped, or the places of
/// an outcome's parts they rejected as unnameable.
#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Fragment {
    pub(super) bytes: Arc<serde_json::value::RawValue>,
    #[serde(with = "rawr_import_vocabulary::hex")]
    pub(super) digest: Digest,
    #[serde(default, skip_serializing_if = "<[u32]>::is_empty")]
    pub(super) changed: Box<[u32]>,
}

impl Fragment {
    /// The canonical bytes of `value`, a record's value once the passes
    /// changed what `changed` says.
    pub(super) fn of<T: Serialize + ?Sized>(value: &T, changed: Vec<u32>) -> Result<Self, Error> {
        // The text serde_json just wrote is JSON: it is kept as written,
        // never parsed again.
        let bytes = serde_json::value::to_raw_value(value).map_err(|_| Error::Encoding)?;
        let digest = <sha2::Sha256 as sha2::Digest>::digest(bytes.get().as_bytes()).into();
        Ok(Self {
            bytes: bytes.into(),
            digest,
            changed: changed.into_boxed_slice(),
        })
    }
}

/// One definition's classification.
#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Definition {
    /// The digest of the definition itself.
    #[serde(with = "rawr_import_vocabulary::hex")]
    own: Digest,
    pub(super) representability: representability::Representability,
    /// For a function that gives an opaque type, what its classification
    /// recorded of the types it gives (`Shared::left_out`, `Shared::bound`).
    pub(super) opaque: Option<Opaque>,
    pub(super) charged: Charged,
    premises: Box<[u32]>,
    /// The plan's canonical bytes, once the passes over every plan changed
    /// what the fragment says of `representability`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) fragment: Option<Fragment>,
    /// Whether the classification that gave the record classified the item.
    #[serde(skip)]
    pub(super) fresh: bool,
}

/// What a function's classification recorded of the opaque types it gives.
#[derive(Clone, Default, Deserialize, Serialize)]
pub(super) struct Opaque {
    #[serde(serialize_with = "entries", deserialize_with = "from_entries")]
    pub(super) excluded: BTreeMap<rawr_import_vocabulary::api::identity::Definition, Box<[u32]>>,
    #[serde(serialize_with = "entries", deserialize_with = "from_entries")]
    pub(super) bound: BTreeMap<rawr_import_vocabulary::api::identity::Definition, OpaqueBound>,
}

/// One export's classification.
#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Export {
    /// The digest of the export's path itself.
    #[serde(with = "rawr_import_vocabulary::hex")]
    own: Digest,
    /// The outcome, with no ledgers when `implementations` holds them.
    pub(super) outcome: OutcomeRecord,
    /// The outcome's ledgers, as the set every path to its target shares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) implementations: Option<Shared>,
    pub(super) charged: Charged,
    premises: Box<[u32]>,
    /// Whether the classification that gave the record classified the item.
    #[serde(skip)]
    pub(super) fresh: bool,
}

/// A record classified anew, borrowed from its items
/// (`Items::fresh_owners`): what [`Items::part`] makes an owner's part of.
pub struct Anew<'a>(Record<'a>);

/// The record an [`Anew`] borrows.
enum Record<'a> {
    Definition(
        &'a rawr_import_vocabulary::api::identity::Definition,
        &'a Definition,
    ),
    Export(
        &'a rawr_import_vocabulary::api::identity::Export,
        &'a Export,
    ),
}

/// What one item's classification retained, and the scratch it peaked at.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Charged {
    pub(super) items: usize,
    pub(super) bytes: usize,
    pub(super) scratch: usize,
}

impl Items {
    /// The identity of each definition the items read, in order.
    pub fn definitions(
        &self,
    ) -> impl Iterator<Item = &rawr_import_vocabulary::api::identity::Definition> {
        self.definitions.keys()
    }

    /// The key of each export the items read, in order.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn exports(&self) -> impl Iterator<Item = &rawr_import_vocabulary::api::identity::Export> {
        self.exports.keys()
    }

    /// How many items the classification that gave these classified anew.
    pub const fn fresh(&self) -> Fresh {
        self.fresh
    }

    /// The records the classification that gave these classified anew, by
    /// the owner `definition` gives each definition and `export` each
    /// export: what a later one has not yet kept of each owner's. Each is
    /// borrowed, so an owner's part is made only when it is published
    /// ([`Self::part`]) and no copy of every record is held at once.
    /// `export` is given each export with the definition its path names,
    /// for an imported path.
    pub fn fresh_owners<O: Ord>(
        &self,
        mut definition: impl FnMut(&rawr_import_vocabulary::api::identity::Definition) -> O,
        mut export: impl FnMut(
            &rawr_import_vocabulary::api::identity::Export,
            Option<&rawr_identity::Definition>,
        ) -> O,
    ) -> BTreeMap<O, Vec<Anew<'_>>> {
        let mut owners = BTreeMap::<O, Vec<Anew<'_>>>::new();
        for (id, records) in &self.definitions {
            for record in records.iter().filter(|record| record.fresh) {
                owners
                    .entry(definition(id))
                    .or_default()
                    .push(Anew(Record::Definition(id, record)));
            }
        }
        for (key, records) in &self.exports {
            for record in records.iter().filter(|record| record.fresh) {
                owners
                    .entry(export(key, record.target()))
                    .or_default()
                    .push(Anew(Record::Export(key, record)));
            }
        }
        owners
    }

    /// The part of these items that holds `fresh`, records of one owner
    /// ([`Self::fresh_owners`]), with the keys they read.
    pub fn part(&self, fresh: &[Anew<'_>]) -> Self {
        let mut gathered = Gathered::default();
        for Anew(record) in fresh {
            match record {
                Record::Definition(id, record) => gathered.carry_definition(id, self, record),
                Record::Export(key, record) => gathered.carry_export(key, self, record),
            }
        }
        gathered.carried()
    }

    /// These items with those of `later` first: what a record of a crate's
    /// items holds once another classification of them is done. An item's
    /// record of other reads stays beside the later one, as another graph
    /// may read the same as it did, up to [`CANDIDATES`] of them.
    /// Each record is moved in, never copied: a crate's entry joins its
    /// layers as they are read (#2698).
    pub fn with(self, later: Self) -> Self {
        let mut gathered = Gathered::default();
        for items in [later, self] {
            let Self {
                keys,
                definitions,
                exports,
                ..
            } = items;
            for (id, records) in definitions {
                for record in records {
                    gathered.carry_owned_definition(&id, &keys, record);
                }
            }
            for (export, records) in exports {
                for record in records {
                    gathered.carry_owned_export(&export, &keys, record);
                }
            }
        }
        gathered.carried()
    }

    /// Give each export record the set its layer holds of the digest it
    /// names, from `sets`, and drop a record whose set is not there.
    pub(super) fn resolve(&mut self, sets: BTreeMap<Digested, Box<[ImplementationRecord]>>) {
        let sets = sets
            .into_iter()
            .map(|(digest, records)| {
                let set = Arc::new(sets::Held {
                    digest: digest.0,
                    records,
                });
                (digest, set)
            })
            .collect::<BTreeMap<_, _>>();
        self.exports.retain(|_, records| {
            records.retain_mut(|record| match &mut record.implementations {
                Some(shared) => {
                    shared.set = sets.get(&Digested(shared.digest)).cloned();
                    shared.set.is_some()
                }
                None => true,
            });
            !records.is_empty()
        });
    }

    /// The digests of the sets these items' export records name.
    pub(super) fn named_sets(&self) -> std::collections::BTreeSet<Digested> {
        self.exports
            .values()
            .flatten()
            .filter_map(|record| record.implementations.as_ref())
            .map(|shared| Digested(shared.digest))
            .collect()
    }
}

/// Whether each key of earlier items still reads the same, asked once.
pub(super) struct Check<'items> {
    sources: Vec<(&'items Items, Box<[OnceLock<bool>]>)>,
}

impl<'items> Check<'items> {
    /// A check of each of `sources`, taken in order: the first record of an
    /// item that holds is the one carried.
    pub(super) fn new(sources: &[&'items Items]) -> Self {
        Self {
            sources: sources
                .iter()
                .map(|items| (*items, items.keys.iter().map(|_| OnceLock::new()).collect()))
                .collect(),
        }
    }

    /// An earlier record of the definition `id`, whose own digest is `own`,
    /// whose every key reads the same in `context`.
    pub(super) fn definition(
        &self,
        id: &rawr_import_vocabulary::api::identity::Definition,
        own: Digest,
        context: &Context<'_>,
    ) -> Option<Carried<'items, Definition>> {
        self.sources
            .iter()
            .enumerate()
            .find_map(|(source, (items, holds))| {
                let record = items.definitions.get(id)?.iter().find(|record| {
                    record.own == own && hold(items, holds, &record.premises, context)
                })?;
                Some(Carried { source, record })
            })
    }

    /// An earlier record of the export `export`, whose own digest is `own`,
    /// whose every key reads the same in `context`.
    pub(super) fn export(
        &self,
        export: &rawr_import_vocabulary::api::identity::Export,
        own: Digest,
        context: &Context<'_>,
    ) -> Option<Carried<'items, Export>> {
        self.sources
            .iter()
            .enumerate()
            .find_map(|(source, (items, holds))| {
                let record = items.exports.get(export)?.iter().find(|record| {
                    record.own == own && hold(items, holds, &record.premises, context)
                })?;
                Some(Carried { source, record })
            })
    }

    /// The items a carried record came from.
    fn source(&self, source: usize) -> &'items Items {
        self.sources[source].0
    }
}

/// Whether every one of `premises`, keys of `items`, reads the same in
/// `context`, each asked once (`holds`).
fn hold(items: &Items, holds: &[OnceLock<bool>], premises: &[u32], context: &Context<'_>) -> bool {
    premises.iter().all(|index| {
        let index = *index as usize;
        *holds[index].get_or_init(|| {
            let (key, Digested(digest)) = &items.keys[index];
            context.digest(key) == *digest
        })
    })
}

/// An earlier record of an item, and which of the checked items it is of.
pub(super) struct Carried<'items, T> {
    source: usize,
    pub(super) record: &'items T,
}

/// What one item's classification gave and read, or the earlier record it
/// took.
pub(super) enum Found<'items, T> {
    Fresh { record: T, keys: Vec<Key> },
    Carried(Carried<'items, T>),
}

/// The items of one classification, gathered as they are found.
#[derive(Default)]
pub(super) struct Gathered {
    /// Each key's index in `keys`, by its digest, so a key read again is
    /// found by reference.
    indices: BTreeMap<Key, Vec<(Option<Digest>, u32)>>,
    /// Each key with its digest, by its index; none yet for a fresh item's
    /// key, whose digest is read once every item is found.
    keys: Vec<(Key, Option<Digest>)>,
    definitions: BTreeMap<rawr_import_vocabulary::api::identity::Definition, Vec<Definition>>,
    exports: BTreeMap<rawr_import_vocabulary::api::identity::Export, Vec<Export>>,
    /// The implementation sets the export records share, each held once.
    sets: Sets,
    fresh: Fresh,
}

/// The most records an entry keeps of one item, each of other reads.
const CANDIDATES: usize = 4;

/// Add `record` to an item's `records` unless one of the same item and
/// reads is there, or they hold [`CANDIDATES`] already.
fn candidate<T>(records: &mut Vec<T>, record: T, same: impl Fn(&T, &T) -> bool) {
    if records.len() < CANDIDATES && !records.iter().any(|kept| same(kept, &record)) {
        records.push(record);
    }
}

impl Gathered {
    fn index(&mut self, key: &Key, digest: Option<Digest>) -> u32 {
        if let Some(index) = self.indices.get(key).and_then(|digests| {
            digests
                .iter()
                .find(|(read, _)| *read == digest)
                .map(|(_, index)| *index)
        }) {
            return index;
        }
        let index = self.keys.len() as u32;
        self.keys.push((key.clone(), digest));
        self.indices
            .entry(key.clone())
            .or_default()
            .push((digest, index));
        index
    }

    /// The premises of a fresh item's `keys`.
    fn premises(&mut self, keys: &[Key]) -> Box<[u32]> {
        keys.iter().map(|key| self.index(key, None)).collect()
    }

    /// The premises of a carried item's `premises` in `earlier`.
    fn carried_premises(&mut self, keys: &[(Key, Digested)], premises: &[u32]) -> Box<[u32]> {
        premises
            .iter()
            .map(|index| {
                let (key, Digested(digest)) = &keys[*index as usize];
                self.index(key, Some(*digest))
            })
            .collect()
    }

    fn carry_definition(
        &mut self,
        id: &rawr_import_vocabulary::api::identity::Definition,
        earlier: &Items,
        record: &Definition,
    ) {
        self.carry_owned_definition(id, &earlier.keys, record.clone());
    }

    fn carry_owned_definition(
        &mut self,
        id: &rawr_import_vocabulary::api::identity::Definition,
        keys: &[(Key, Digested)],
        mut record: Definition,
    ) {
        record.premises = self.carried_premises(keys, &record.premises);
        // A carried record was classified by an earlier classification.
        record.fresh = false;
        candidate(
            self.definitions.entry(id.clone()).or_default(),
            record,
            |kept, record| kept.own == record.own && kept.premises == record.premises,
        );
    }

    fn carry_export(
        &mut self,
        export: &rawr_import_vocabulary::api::identity::Export,
        earlier: &Items,
        record: &Export,
    ) {
        self.carry_owned_export(export, &earlier.keys, record.clone());
    }

    fn carry_owned_export(
        &mut self,
        export: &rawr_import_vocabulary::api::identity::Export,
        keys: &[(Key, Digested)],
        mut record: Export,
    ) {
        record.premises = self.carried_premises(keys, &record.premises);
        record.fresh = false;
        if let Some(Shared {
            digest,
            set: Some(set),
        }) = &mut record.implementations
        {
            *set = self.sets.intern(*digest, || Arc::clone(set));
        }
        candidate(
            self.exports.entry(export.clone()).or_default(),
            record,
            |kept, record| kept.own == record.own && kept.premises == record.premises,
        );
    }

    /// Gather the definition `id`, whose own digest is `own`: the carried
    /// record's canonical bytes, if it kept them.
    pub(super) fn definition(
        &mut self,
        id: &rawr_import_vocabulary::api::identity::Definition,
        own: Digest,
        found: Found<'_, Definition>,
        check: Option<&Check<'_>>,
    ) -> Option<Fragment> {
        match found {
            Found::Fresh { mut record, keys } => {
                self.fresh.definitions += 1;
                record.own = own;
                record.fresh = true;
                record.premises = self.premises(&keys);
                self.definitions.insert(id.clone(), vec![record]);
                None
            }
            Found::Carried(Carried { source, record }) => {
                let earlier = check
                    .expect("a carried record is one of the checked items")
                    .source(source);
                self.carry_definition(id, earlier, record);
                record.fragment.clone()
            }
        }
    }

    /// The implementation sets these items' export records share, for a
    /// fresh record to take its set from ([`Export::new`]).
    pub(super) const fn sets(&self) -> &Sets {
        &self.sets
    }

    /// Gather the export `export`, whose own digest is `own`.
    pub(super) fn export(
        &mut self,
        export: &rawr_import_vocabulary::api::identity::Export,
        own: Digest,
        found: Found<'_, Export>,
        check: Option<&Check<'_>>,
    ) {
        match found {
            Found::Fresh { mut record, keys } => {
                self.fresh.exports += 1;
                record.own = own;
                record.fresh = true;
                record.premises = self.premises(&keys);
                self.exports.insert(export.clone(), vec![record]);
            }
            Found::Carried(Carried { source, record }) => {
                let earlier = check
                    .expect("a carried record is one of the checked items")
                    .source(source);
                self.carry_export(export, earlier, record);
            }
        }
    }

    /// Keep `fragment`, the canonical bytes of the plan of `id` as this
    /// classification's record of it holds it.
    pub(super) fn definition_fragment(
        &mut self,
        id: &rawr_import_vocabulary::api::identity::Definition,
        fragment: Fragment,
    ) {
        if let Some(record) = self
            .definitions
            .get_mut(id)
            .and_then(|records| records.first_mut())
        {
            record.fragment = Some(fragment);
        }
    }

    /// Count the plans and outcomes this classification encoded.
    pub(super) fn encoded(&mut self, encoded: Encoded) {
        self.fresh.encoded = encoded;
    }

    /// The items, each fresh key's digest read in `context`, the graph and
    /// shared answers every item was classified against.
    pub(super) fn finish(self, context: &Context<'_>) -> Items {
        Items {
            keys: self
                .keys
                .into_iter()
                .map(|(key, digest)| {
                    let digest = digest.unwrap_or_else(|| context.digest(&key));
                    (key, Digested(digest))
                })
                .collect(),
            definitions: self.definitions,
            exports: self.exports,
            fresh: self.fresh,
        }
    }

    /// The items, every record carried with its digests.
    fn carried(self) -> Items {
        Items {
            keys: self
                .keys
                .into_iter()
                .map(|(key, digest)| {
                    let digest = digest.expect("a carried record's keys have their digests");
                    (key, Digested(digest))
                })
                .collect(),
            definitions: self.definitions,
            exports: self.exports,
            fresh: self.fresh,
        }
    }
}

impl Definition {
    /// A fresh record, its own digest and premises given when gathered.
    pub(super) fn new(
        representability: representability::Representability,
        opaque: Option<Opaque>,
        charged: Charged,
    ) -> Self {
        Self {
            own: [0; 32],
            representability,
            opaque,
            charged,
            premises: Box::default(),
            fragment: None,
            fresh: false,
        }
    }
}

impl Export {
    /// A fresh record of `outcome`, its own digest and premises given when
    /// gathered: the outcome without its ledgers and the set it names, when
    /// it reads its target's set (`sets`), so every path to the target
    /// shares the set rather than holding its own (#2698, D1162).
    pub(super) fn new(outcome: &OutcomeRecord, charged: Charged) -> Self {
        let (record, implementations) = match &outcome.shared {
            Some(shared) => (
                sets::bare(outcome),
                Some(Shared {
                    digest: *shared.digest(),
                    set: Some(Arc::clone(&shared.set)),
                }),
            ),
            None => (outcome.clone(), None),
        };
        Self {
            own: [0; 32],
            outcome: record,
            implementations,
            charged,
            premises: Box::default(),
            fresh: false,
        }
    }

    /// The outcome again, each plan it names found in `plans`, the plans of
    /// the graph it is carried into, and the set it reads held once in
    /// `sets`, its plans found there too.
    pub(super) fn outcome_in(
        &self,
        plans: &[DefinitionPlan],
        sets: &Sets,
    ) -> Result<OutcomeRecord, Error> {
        let mut outcome = self.outcome.clone();
        if let Some(shared) = &self.implementations {
            let set = shared.set.as_ref().ok_or(Error::Canonical)?;
            let set = match sets.get(&shared.digest) {
                Some(held) => held,
                None => {
                    let seated = seated(&set.records, plans)?;
                    sets.intern(shared.digest, || match seated {
                        Some(records) => Arc::new(sets::Held {
                            digest: shared.digest,
                            records,
                        }),
                        None => Arc::clone(set),
                    })
                }
            };
            outcome.shared = Some(sets::Placed::whole(set));
        }
        reseat(&mut outcome, plans)?;
        Ok(outcome)
    }

    /// The indices of the keys the record read, in its items' keys.
    #[cfg(test)]
    pub(super) fn premises(&self) -> &[u32] {
        &self.premises
    }

    /// The definition the export's path names, for an imported path.
    fn target(&self) -> Option<&rawr_identity::Definition> {
        match &self.outcome.evidence {
            OutcomeEvidence::Plan { definition, .. } => Some(definition),
            OutcomeEvidence::Inline(_) => None,
        }
    }
}

/// `set` with each plan it names at its index in `plans`, when one is
/// elsewhere there: the set of a record carried into another graph.
fn seated(
    set: &[ImplementationRecord],
    plans: &[DefinitionPlan],
) -> Result<Option<Box<[ImplementationRecord]>>, Error> {
    fn moves(outcome: &OutcomeRecord, plans: &[DefinitionPlan]) -> Result<bool, Error> {
        if let OutcomeEvidence::Plan { definition, index } = &outcome.evidence {
            let found = plans
                .binary_search_by_key(definition, DefinitionPlan::definition)
                .map_err(|_| Error::Cardinality)?;
            if found != *index as usize {
                return Ok(true);
            }
        }
        for implementation in &outcome.implementations {
            for associated in &implementation.associated {
                if moves(associated, plans)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
    let mut moved = false;
    for implementation in set {
        for associated in &implementation.associated {
            moved |= moves(associated, plans)?;
        }
    }
    if !moved {
        return Ok(None);
    }
    let mut set = set.to_vec().into_boxed_slice();
    for implementation in &mut set {
        for associated in &mut implementation.associated {
            reseat(associated, plans)?;
        }
    }
    Ok(Some(set))
}

/// Point each plan `outcome` names at its index in `plans`.
fn reseat(outcome: &mut OutcomeRecord, plans: &[DefinitionPlan]) -> Result<(), Error> {
    if let OutcomeEvidence::Plan { definition, index } = &mut outcome.evidence {
        let found = plans
            .binary_search_by_key(definition, DefinitionPlan::definition)
            .map_err(|_| Error::Cardinality)?;
        *index = u32::try_from(found).map_err(|_| Error::Cardinality)?;
    }
    for implementation in &mut outcome.implementations {
        for associated in &mut implementation.associated {
            reseat(associated, plans)?;
        }
    }
    Ok(())
}

/// A map written as a sequence of its entries, as JSON keys are strings.
fn entries<K: Serialize, V: Serialize, S: serde::Serializer>(
    map: &BTreeMap<K, V>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(map.iter())
}

/// A map as [`entries`] writes it.
struct Entries<'a, K, V>(&'a BTreeMap<K, V>);

impl<K: Serialize, V: Serialize> Serialize for Entries<'_, K, V> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        entries(self.0, serializer)
    }
}

/// A map read from the sequence of entries [`entries`] writes.
fn from_entries<'de, K, V, D>(deserializer: D) -> Result<BTreeMap<K, V>, D::Error>
where
    K: Deserialize<'de> + Ord,
    V: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Vec::<(K, V)>::deserialize(deserializer)?
        .into_iter()
        .collect())
}

#[cfg(test)]
mod tests {
    use super::super::{Authority, Policy};
    use crate::api;

    fn fixtures() -> [api::Graph; 4] {
        [
            crate::test_fixture::iced_profile(),
            crate::test_fixture::graph(),
            crate::test_fixture::native_shapes(),
            crate::test_fixture::opaque_left_out_functions(),
        ]
    }

    /// The paths whose ledgers are the same at no path name one set of
    /// them, held once, and no record keeps them itself (D1145.2).
    #[test]
    fn the_paths_to_a_target_share_one_set_of_its_ledgers() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let authority = Authority::production(&limits);
        let mut shared = 0;
        for graph in fixtures() {
            let (_, _, items) = graph
                .classify_items_on(&Policy::standard(), authority, 8, &[])
                .expect("the fixture classifies");
            let mut sets = std::collections::BTreeMap::new();
            for record in items.exports.values().flatten() {
                let Some(set) = &record.implementations else {
                    continue;
                };
                assert!(record.outcome.implementations.is_empty());
                let arc = set.set.as_ref().expect("a fresh record holds its set");
                let paths = sets.entry(set.digest).or_insert((arc, 0));
                assert!(std::sync::Arc::ptr_eq(paths.0, arc), "a set is held once");
                paths.1 += 1;
            }
            shared += sets.values().filter(|(_, paths)| *paths > 1).count();
            let text = serde_json::to_string(&items).expect("the items write");
            let read: super::Items = serde_json::from_str(&text).expect("the items read back");
            assert_eq!(read.named_sets(), items.named_sets());
            assert_eq!(
                serde_json::to_string(&read).expect("the items write again"),
                text
            );
        }
        assert!(
            shared > 0,
            "a fixture reaches a target with impls by two paths"
        );
    }

    /// A classification that takes every item's record from one of the
    /// same graph classifies nothing again, and gives the same bytes.
    #[test]
    fn a_classification_of_the_same_graph_carries_every_item() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let authority = Authority::production(&limits);
        for graph in fixtures() {
            let (first, first_scratch, items) = graph
                .classify_items_on(&Policy::standard(), authority, 8, &[])
                .expect("the fixture classifies");
            assert_eq!(items.fresh().definitions, graph.definitions().len());
            let (again, again_scratch, carried) = graph
                .classify_items_on(&Policy::standard(), authority, 8, &[&items])
                .expect("the fixture classifies from its records");
            assert_eq!(first.canonical, again.canonical);
            assert_eq!(
                (first.allocation.items, first.allocation.bytes),
                (again.allocation.items, again.allocation.bytes),
            );
            assert_eq!(first_scratch, again_scratch);
            let fresh = carried.fresh();
            assert_eq!(
                (fresh.definitions, fresh.exports, fresh.encoded.definitions),
                (0, 0, 0)
            );
        }
    }

    /// A graph that names more paths than an earlier one, as a later
    /// demand round's does, classifies from the earlier one's records to
    /// the same bytes as a classification of it alone, and classifies
    /// again only the items whose reads changed.
    #[test]
    fn a_grown_graph_classifies_from_an_earlier_ones_records_to_the_same_bytes() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let authority = Authority::production(&limits);
        for fixture in fixtures() {
            let exports = fixture.exports().len();
            let full = crate::test_fixture::with_exports(&fixture, |_| true);
            let (alone, alone_scratch, _) = full
                .classify_items_on(&Policy::standard(), authority, 8, &[])
                .expect("the grown graph classifies");
            for dropped in 0..exports {
                let earlier = crate::test_fixture::with_exports(&fixture, |index| index != dropped);
                let (_, _, items) = earlier
                    .classify_items_on(&Policy::standard(), authority, 8, &[])
                    .expect("the earlier graph classifies");
                let (grown, grown_scratch, carried) = full
                    .classify_items_on(&Policy::standard(), authority, 8, &[&items])
                    .expect("the grown graph classifies from the earlier records");
                assert_eq!(alone.canonical, grown.canonical, "export {dropped} dropped");
                assert_eq!(
                    (alone.allocation.items, alone.allocation.bytes),
                    (grown.allocation.items, grown.allocation.bytes),
                );
                assert_eq!(alone_scratch, grown_scratch);
                assert!(
                    carried.fresh().exports >= 1,
                    "the path the earlier graph lacked is classified"
                );
                assert!(
                    carried.fresh().exports < exports || exports == 1,
                    "the paths both graphs name are carried"
                );
            }
        }
    }

    /// A later demand round's graph, one that names a path more than an
    /// earlier one, classified from the earlier one's records, encodes into
    /// its contract only the plans and outcomes it classifies anew: every
    /// other item's bytes are its record's, and its contract is the one
    /// each item encoded whole gives. Its plan reads each outcome's digest
    /// from the classification and generates only the new paths (#2221).
    #[test]
    fn a_later_round_encodes_and_digests_only_the_items_it_classifies_anew() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let authority = Authority::production(&limits);
        let policy = Policy::standard();
        let mut rounds = 0;
        for fixture in fixtures() {
            let full = crate::test_fixture::with_exports(&fixture, |_| true);
            let (alone, _, _) = full
                .classify_items_on(&policy, authority, 8, &[])
                .expect("the grown graph classifies");
            assert_eq!(
                **alone.encoded.as_ref().expect("a fresh encoding"),
                *super::super::encoded_whole(&full, &alone, &policy),
                "a contract spliced from fragments is the contract encoded whole"
            );
            for dropped in 0..fixture.exports().len() {
                let earlier = crate::test_fixture::with_exports(&fixture, |index| index != dropped);
                let (earlier_parts, _, items) = earlier
                    .classify_items_on(&policy, authority, 8, &[])
                    .expect("the earlier graph classifies");
                let (_, contributions) =
                    crate::surface::facade::Plan::encode_parts_from(&earlier, &earlier_parts, &[])
                        .expect("the earlier plan encodes");
                let (grown, _, carried) = full
                    .classify_items_on(&policy, authority, 8, &[&items])
                    .expect("the grown graph classifies from the earlier records");
                assert_eq!(alone.canonical, grown.canonical, "export {dropped} dropped");
                let fresh = carried.fresh();
                // A carried item is encoded again only when the passes over
                // every item change it otherwise than they did, as when the
                // new path makes a type nameable: its bytes are new.
                fn recast<K: Ord, R>(
                    now: &std::collections::BTreeMap<K, Vec<R>>,
                    then: &std::collections::BTreeMap<K, Vec<R>>,
                    fresh: fn(&R) -> bool,
                    fragment: fn(&R) -> Option<&super::Fragment>,
                ) -> usize {
                    let mut recast = 0;
                    for (key, records) in now {
                        let record = &records[0];
                        let was = then
                            .get(key)
                            .and_then(|records| fragment(&records[0]))
                            .map(|kept| kept.bytes.get());
                        let is = fragment(record).map(|kept| kept.bytes.get());
                        recast += usize::from(!fresh(record) && was != is);
                    }
                    recast
                }
                let definitions = recast(
                    &carried.definitions,
                    &items.definitions,
                    |record: &super::Definition| record.fresh,
                    |record: &super::Definition| record.fragment.as_ref(),
                );
                // An export's record keeps its outcome, not its bytes, so
                // each outcome is encoded (D1145.2).
                assert_eq!(
                    (fresh.encoded.definitions, fresh.encoded.exports),
                    (fresh.definitions + definitions, full.exports().len()),
                    "only the plans classified anew or changed are encoded: export {dropped} dropped"
                );
                assert!(
                    fresh.exports < full.exports().len() || full.exports().len() == 1,
                    "the paths both graphs name are carried"
                );
                assert!(
                    grown.resolved.is_some(),
                    "the plan's digests come with the parts"
                );
                let (plan, generated) = crate::surface::facade::Plan::encode_parts_from(
                    &full,
                    &grown,
                    &[&contributions],
                )
                .expect("the grown plan encodes from the earlier contributions");
                assert_eq!(
                    plan,
                    crate::surface::facade::Plan::encode_parts(&full, &alone)
                        .expect("the grown plan encodes"),
                    "export {dropped} dropped"
                );
                // An outcome's digest is new only when its bytes or a plan
                // it names are.
                assert!(
                    generated.fresh() <= fresh.encoded.exports + fresh.encoded.definitions,
                    "the plan generates only outcomes encoded anew: {} of {:?}",
                    generated.fresh(),
                    fresh.encoded
                );
                rounds += 1;
            }
        }
        assert!(rounds > 4, "the fixtures grow by a path {rounds} times");
    }

    /// `graph` sealed again without the definition at `dropped` and the
    /// paths to it, when the rest still seals and classifies: the API of a
    /// demand round before a later one reached that definition.
    fn without_definition(graph: &api::Graph, dropped: usize) -> Option<api::Graph> {
        let id = graph.definition_at(dropped)?.id().clone();
        let names = |path: &rawr_import_vocabulary::api::ledger::Path| match path {
            rawr_import_vocabulary::api::ledger::Path::Imported(export) => *export.target() == id,
            _ => false,
        };
        let mut allocation = api::Account::new();
        api::Graph::seal(
            &api::Context::fixture(),
            Vec::new(),
            graph
                .definitions()
                .filter(|definition| *definition.id() != id)
                .cloned()
                .collect(),
            graph
                .exports()
                .filter(|path| !names(path))
                .cloned()
                .collect(),
            graph.implementations().cloned().collect(),
            graph.scalar_predicate_proofs().cloned().collect(),
            graph.support().cloned().collect(),
            graph.anonymous_imports().cloned().collect(),
            &mut allocation,
        )
        .ok()
    }

    /// A graph with a definition an earlier one lacked classifies that
    /// definition, and each item that read its absence, again, to the same
    /// bytes as a classification of it alone.
    #[test]
    fn a_definition_a_later_graph_adds_is_classified_with_what_read_its_absence() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let authority = Authority::production(&limits);
        let mut grown = 0;
        for fixture in fixtures() {
            let full = crate::test_fixture::with_exports(&fixture, |_| true);
            let (alone, alone_scratch, _) = full
                .classify_items_on(&Policy::standard(), authority, 8, &[])
                .expect("the grown graph classifies");
            for dropped in 0..full.definitions().len() {
                let Some(earlier) = without_definition(&full, dropped) else {
                    continue;
                };
                let Ok((_, _, items)) =
                    earlier.classify_items_on(&Policy::standard(), authority, 8, &[])
                else {
                    continue;
                };
                let (again, again_scratch, carried) = full
                    .classify_items_on(&Policy::standard(), authority, 8, &[&items])
                    .expect("the grown graph classifies from the earlier records");
                assert_eq!(
                    alone.canonical, again.canonical,
                    "definition {dropped} added"
                );
                assert_eq!(
                    (alone.allocation.items, alone.allocation.bytes),
                    (again.allocation.items, again.allocation.bytes),
                );
                assert_eq!(alone_scratch, again_scratch);
                assert!(
                    carried.fresh().definitions >= 1,
                    "the added definition is classified"
                );
                grown += 1;
            }
        }
        assert!(grown > 4, "the fixtures grow by a definition {grown} times");
    }
}
