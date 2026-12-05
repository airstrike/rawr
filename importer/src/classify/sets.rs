//! A path's implementation ledgers, written once for every path to their
//! target (D1145.2).
//!
//! An export's outcome holds the ledger of each impl of its target, and
//! each associated item there names the path: its export, its identity's
//! export digest (and so its semantic digest) and its origin's source. A
//! type's ledgers can run to megabytes, as `Clone`'s hold every impl of it
//! the graph has, and a crate that re-exports all of `core` reaches each
//! of its types by a dozen paths. A record keeps the ledgers moved to
//! [`Export::NOWHERE`], a set every path to the target shares, and moves
//! them back to its own path when it is carried ([`place`]).
//!
//! An item of a ledger that names another path stays as it is, as an
//! associated type's own outcome does. A path whose ledgers don't move
//! back to themselves keeps them in its outcome.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest as _, Sha256};

use super::premise::Digest;
use super::{api, representability, Error, ImplementationRecord, OutcomeRecord};
use crate::api::model::Span;
use crate::surface::identity::Export;

/// An implementation set: an outcome's ledgers at no path.
pub(super) type Set = Arc<[ImplementationRecord]>;

/// A record's reference to its set: the set's digest, as a record writes
/// it, and the set once its layer's sets are read.
#[derive(Clone)]
pub(super) struct Shared {
    pub(super) digest: Digest,
    pub(super) set: Option<Set>,
}

impl Serialize for Shared {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        crate::hex::serialize(&self.digest, serializer)
    }
}

impl<'de> Deserialize<'de> for Shared {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self {
            digest: crate::hex::deserialize(deserializer)?,
            set: None,
        })
    }
}

/// The sets a classification's records share, each held once, and the
/// set each target's paths share, by the target's identity at no path:
/// the first path to a target moves, checks and digests its ledgers, and
/// every other path to it that holds the same ledgers takes that set, with
/// no copy and no encoding of its own (#2698).
#[derive(Default)]
pub(super) struct Sets {
    sets: Mutex<HashMap<Digest, Set>>,
    targets: Mutex<BTreeMap<crate::surface::identity::Identity, Shared>>,
}

impl Sets {
    /// The set of `digest`, `set` unless one is held already.
    pub(super) fn intern(&self, digest: Digest, set: impl FnOnce() -> Set) -> Set {
        let mut sets = self.sets.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(sets.entry(digest).or_insert_with(set))
    }

    /// `outcome`'s ledgers as a set, and the outcome without them; `None`
    /// when it has none, or they don't move back to it.
    pub(super) fn share(&self, outcome: &OutcomeRecord) -> Result<Option<Shared>, Error> {
        if outcome.implementations.is_empty() {
            return Ok(None);
        }
        let here = Place::of(outcome);
        let target = outcome.identity.at_export(Export::NOWHERE);
        let known = self
            .targets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&target)
            .cloned();
        // Another path to the target took a set: these ledgers are it,
        // placed here, when each item moved here from no path is this
        // path's own, compared one at a time.
        if let Some(shared) = known
            && let Some(set) = &shared.set
            && placed_here(set, &here, &outcome.implementations)
        {
            return Ok(Some(shared));
        }
        let set = moved(&outcome.implementations, &here, &Place::nowhere());
        if *moved(&set, &Place::nowhere(), &here) != *outcome.implementations {
            return Ok(None);
        }
        let bytes = serde_json::to_vec(&set).map_err(|_| Error::Encoding)?;
        let digest: Digest = Sha256::digest(&bytes).into();
        let set = self.intern(digest, || set.into());
        let shared = Shared {
            digest,
            set: Some(set),
        };
        self.targets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(target)
            .or_insert_with(|| shared.clone());
        Ok(Some(shared))
    }
}

/// Whether `set`, ledgers at no path, placed at `here` is `implementations`,
/// read item by item, so no placed copy of the whole set is made.
fn placed_here(
    set: &[ImplementationRecord],
    here: &Place,
    implementations: &[ImplementationRecord],
) -> bool {
    set.len() == implementations.len()
        && set.iter().zip(implementations).all(|(shared, own)| {
            shared.identity == own.identity
                && shared.span == own.span
                && shared.associated.len() == own.associated.len()
                && shared
                    .associated
                    .iter()
                    .zip(own.associated.iter())
                    .all(|(item, own)| moved_item(item, &Place::nowhere(), here) == *own)
        })
}

/// `set`'s ledgers at the path of `outcome`.
pub(super) fn place(
    set: &[ImplementationRecord],
    outcome: &OutcomeRecord,
) -> Box<[ImplementationRecord]> {
    moved(set, &Place::nowhere(), &Place::of(outcome))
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
        variant: outcome.variant.clone(),
        member: outcome.member,
        trait_of: outcome.trait_of,
        outputs: outcome.outputs.clone(),
    }
}

/// Where an outcome's ledgers name its path.
struct Place {
    export: api::identity::Export,
    identity: Export,
    source: Option<Span>,
}

impl Place {
    fn of(outcome: &OutcomeRecord) -> Self {
        Self {
            export: outcome.export.clone(),
            identity: outcome.identity.export(),
            source: outcome
                .origin
                .as_ref()
                .map(|origin| origin.source().clone()),
        }
    }

    /// No path: an export no root alias spells, and a source in no file.
    fn nowhere() -> Self {
        Self {
            export: api::identity::Export::new(
                Box::default(),
                Box::default(),
                api::identity::Namespace::Type,
            ),
            identity: Export::NOWHERE,
            source: Some(Span::new(Box::default(), 0, 0, 0, 0, 0, 0)),
        }
    }
}

/// `implementations` with each associated item that names `from` naming
/// `to` instead.
fn moved(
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
    let mut item = item.clone();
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
