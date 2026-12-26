//! What a facade reads of an outcome, by digest (#1618, #2221). An outcome
//! with each plan it names in place, read at its path, is all a facade
//! generates from, so a generation of the same digest is the one kept.
//!
//! An item's digest is of its canonical bytes and of each plan it names,
//! at any depth, in the order it names them. A classification has both as
//! each item's fragment, kept with its record (`items`), so it reads the
//! digest of an item it took whole from what it took, encoding nothing
//! again. An outcome's digest is its item's at the path that reads it
//! ([`placed`]).

use sha2::{Digest as _, Sha256};

use super::items::Fragment;
use super::premise::Digest;
use super::{layout, place, DefinitionPlan, Error, ItemKey, OutcomeEvidence, OutcomeRecord};

const DOMAIN: &[u8] = b"rawr.classified.resolved/v3\0";
const PLACED: &[u8] = b"rawr.classified.placed/v1\0";

/// The digest of `outcome`, an item whose canonical bytes are `fragment`,
/// with the digest `plan` gives of each plan it names, by its index.
pub(super) fn digest(
    outcome: &OutcomeRecord,
    fragment: &Fragment,
    plan: impl Fn(u32) -> Option<Digest>,
) -> Digest {
    let mut digest = Sha256::new();
    digest.update(DOMAIN);
    digest.update(fragment.digest);
    named(std::slice::from_ref(outcome), &mut |index| {
        if let Some(plan) = plan(index) {
            digest.update(plan);
        }
    });
    digest.finalize().into()
}

/// The digest of each of `outcomes`, `graph`'s items keyed by `keys`,
/// classified with `plans`, when the items' fragments aren't at hand: each
/// item, and each plan one names, encoded once.
pub(super) fn digests(
    graph: &crate::api::Graph,
    outcomes: &[OutcomeRecord],
    keys: &[ItemKey],
    plans: &[DefinitionPlan],
) -> Result<std::sync::Arc<[Digest]>, Error> {
    let implementations = layout::Implementations::of(graph)?;
    let mut fragments = vec![None; plans.len()];
    let mut named_plans = Vec::new();
    named(outcomes, &mut |index| named_plans.push(index as usize));
    for index in named_plans {
        if let (Some(slot @ None), Some(plan)) = (fragments.get_mut(index), plans.get(index)) {
            *slot = Some(Fragment::of(plan, Vec::new())?.digest);
        }
    }
    outcomes
        .iter()
        .zip(keys)
        .map(|(outcome, key)| {
            let fragment = Fragment::of(
                &super::LaidItem {
                    key,
                    laid: super::Laid {
                        records: outcome,
                        implementations: &implementations,
                    },
                },
                Vec::new(),
            )?;
            Ok(digest(outcome, &fragment, |index| {
                fragments.get(index as usize).copied().flatten()
            }))
        })
        .collect()
}

/// The digest of each outcome at each of `places`, in path order: its
/// item's of `items`, with the path, the position of the binding that
/// reaches it and the items of it the path rejects.
pub(super) fn placed(items: &[Digest], places: &place::Places) -> std::sync::Arc<[Digest]> {
    places
        .places
        .iter()
        .map(|place| {
            let mut digest = Sha256::new();
            digest.update(PLACED);
            digest.update(items.get(place.item as usize).copied().unwrap_or_default());
            digest.update(serde_json::to_vec(&(&place.export, &place.source)).unwrap_or_default());
            digest.update(u8::from(place.rejected.is_empty()).to_le_bytes());
            digest.finalize().into()
        })
        .collect()
}

/// Give `plan` the index of each plan `outcomes` name, each outcome's own
/// first, then its own associated outcomes' in order.
fn named(outcomes: &[OutcomeRecord], plan: &mut impl FnMut(u32)) {
    for outcome in outcomes {
        if let OutcomeEvidence::Plan { index, .. } = &outcome.evidence {
            plan(*index);
        }
        for implementation in &outcome.implementations {
            named(&implementation.associated, plan);
        }
    }
}
