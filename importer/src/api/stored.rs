//! A stored API's selected ledger read back: the scan that bounds the
//! decoding, and the decoding, which a replay hands the model
//! ([`rawr_import_model::api::Graph::replay`]).
//!
//! The selected ledger names the definitions and implementations it keeps
//! as runs of their places in the canonical body (`selected`). Its values
//! reach any depth rustc's types do, so they are read with the sidecar
//! reader.

// The API's store lives behind the driver: a build without it reads no
// API entries.
#![cfg(feature = "rustc-driver")]

use std::ops::Range;

use serde::Deserialize;
use serde_json::value::RawValue;

use crate::extract::{protocol, sidecar};
use rawr_import_model::api::{semantic, Ledgers, StoredGraph};
use rawr_import_vocabulary::api::{keyed, ledger, model};

/// The stored selected ledger, its ledgers read only once its unit table is.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored<'bytes> {
    #[serde(with = "rawr_import_vocabulary::hex::option")]
    universe: Option<[u8; 32]>,
    definitions: Box<[Range<u32>]>,
    implementations: Box<[Range<u32>]>,
    #[serde(borrow)]
    scalar_predicate_proofs: &'bytes RawValue,
    #[serde(borrow)]
    support: &'bytes RawValue,
    #[serde(borrow)]
    index: &'bytes RawValue,
    #[serde(borrow)]
    bindings: &'bytes RawValue,
    #[serde(borrow)]
    roots: &'bytes RawValue,
    #[serde(borrow)]
    rejections: &'bytes RawValue,
    #[serde(borrow)]
    reexports: &'bytes RawValue,
    #[serde(borrow)]
    units: &'bytes RawValue,
}

/// The most decoding the selected ledgers of `stored` allocate, from a scan
/// of both documents they are read from: the selected ledger and the
/// canonical body whose entries it keeps.
pub(crate) fn preflight(
    stored: &StoredGraph,
    limits: &rawr_import_vocabulary::limits::Limits,
) -> crate::Result<protocol::Preflight> {
    let selected = protocol::selected_preflight_accounted(stored.selected(), limits)?;
    let body = protocol::selected_preflight_accounted(stored.canonical(), limits)?;
    Ok(protocol::Preflight {
        items: selected.items.saturating_add(body.items),
        bytes: selected.bytes.saturating_add(body.bytes),
    })
}

/// Read the stored selected ledger `selected` with the canonical `body` it
/// names places in: the universe it names and its ledgers, in the identity
/// order a graph keeps.
pub(crate) fn read(
    body: &semantic::Sections<'_>,
    selected: &[u8],
) -> crate::Result<(Option<[u8; 32]>, Ledgers)> {
    let schema = |error: serde_json::Error| crate::Error::Extraction {
        code: "stored-selected-schema",
        reason: error.to_string().into_boxed_str(),
    };
    let stored: Stored<'_> = sidecar::read_borrowed(selected).map_err(schema)?;
    let tables = keyed::Tables::of(
        [
            (body.reexports(), body.units()),
            (Some(stored.reexports), Some(stored.units)),
        ],
        decode_one,
        decode_one,
    )
    .map_err(schema)?
    .ok_or_else(|| crate::Error::Extraction {
        code: "stored-selected-schema",
        reason: "the selected ledger's tables take keys its body's hold".into(),
    })?;
    tables.read(|| {
        let mut definitions = kept(
            decode::<model::Definition>(body.definitions()).map_err(schema)?,
            &stored.definitions,
        )?;
        let mut implementations = kept(
            decode::<model::Implementation>(body.implementations()).map_err(schema)?,
            &stored.implementations,
        )?;
        let mut support = decode::<ledger::Support>(stored.support).map_err(schema)?;
        restore(&mut definitions, &mut implementations, &mut support);
        Ok((
            stored.universe,
            Ledgers {
                definitions: definitions.into(),
                implementations: implementations.into(),
                scalar_predicate_proofs: decode(stored.scalar_predicate_proofs)
                    .map_err(schema)?
                    .into(),
                support: support.into(),
                index: decode(stored.index).map_err(schema)?.into(),
                bindings: decode(stored.bindings).map_err(schema)?.into(),
                roots: decode(stored.roots).map_err(schema)?.into(),
                rejections: decode(stored.rejections).map_err(schema)?.into(),
                // The configuration's exclusions are no stored record's
                // (D1208.2).
                exclusions: std::sync::Arc::default(),
            },
        ))
    })
}

fn decode<T: serde::de::DeserializeOwned>(value: &RawValue) -> serde_json::Result<Vec<T>> {
    decode_one(value)
}

fn decode_one<T: serde::de::DeserializeOwned>(value: &RawValue) -> serde_json::Result<T> {
    sidecar::read(value.get().as_bytes())
}

/// Put a stored API's ledgers back in the identity order a graph keeps:
/// the store writes them in source order (`layout`).
fn restore(
    definitions: &mut [model::Definition],
    implementations: &mut [model::Implementation],
    support: &mut [ledger::Support],
) {
    definitions.sort_unstable_by(|left, right| left.id().cmp(right.id()));
    implementations.sort_unstable_by(|left, right| left.id().cmp(right.id()));
    support.sort_unstable_by(|left, right| {
        (left.id(), left.provenance(), left.role()).cmp(&(
            right.id(),
            right.provenance(),
            right.role(),
        ))
    });
}

/// The values of `body` at the places `runs` name, in order.
fn kept<T>(body: Vec<T>, runs: &[Range<u32>]) -> crate::Result<Vec<T>> {
    let mut places = runs.iter().flat_map(Clone::clone).peekable();
    let mut kept = Vec::new();
    for (place, value) in (0_u32..).zip(body) {
        if places.next_if_eq(&place).is_some() {
            kept.push(value);
        }
    }
    if places.next().is_some() {
        return Err(missing("a kept place is past the body's ledger"));
    }
    Ok(kept)
}

fn missing(reason: &'static str) -> crate::Error {
    crate::Error::Extraction {
        code: "stored-api-places",
        reason: reason.into(),
    }
}
