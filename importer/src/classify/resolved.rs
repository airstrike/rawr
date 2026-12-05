//! What a facade reads of an outcome, by digest (#1618, #2221). An outcome
//! with each plan it names in place is all a facade generates from, so a
//! generation of the same digest is the one kept.
//!
//! The digest is of the outcome's canonical bytes and of each plan it
//! names, at any depth, in the order the outcome names them. A
//! classification has both as each item's fragment, kept with its record
//! (`items`), so it reads the digest of an outcome it took whole from what
//! it took, encoding nothing again.
//!
//! An outcome that reads a set of ledgers names the set by its digest in
//! its bytes, and the plans the set names by one digest of them, read
//! once for each set ([`Sets`]).

use sha2::{Digest as _, Sha256};

use super::items::Fragment;
use super::premise::Digest;
use super::{layout, DefinitionPlan, Error, OutcomeEvidence, OutcomeRecord};

const DOMAIN: &[u8] = b"rawr.classified.resolved/v2\0";

/// The digest of the plans each set names, by the set's digest, read once
/// for each set.
#[derive(Default)]
pub(super) struct Sets(std::collections::HashMap<Digest, Digest>);

/// The digest of `outcome`, whose canonical bytes are `fragment`, with the
/// digest `plan` gives of each plan it names, by its index.
pub(super) fn digest(
    outcome: &OutcomeRecord,
    fragment: &Fragment,
    plan: impl Fn(u32) -> Option<Digest>,
    sets: &mut Sets,
) -> Digest {
    let mut digest = Sha256::new();
    digest.update(DOMAIN);
    digest.update(fragment.digest);
    named(std::slice::from_ref(outcome), &mut |index| {
        if let Some(plan) = plan(index) {
            digest.update(plan);
        }
    });
    if let Some(shared) = &outcome.shared {
        let plans = sets.0.entry(*shared.digest()).or_insert_with(|| {
            let mut plans = Sha256::new();
            for implementation in shared.records() {
                named(&implementation.associated, &mut |index| {
                    if let Some(plan) = plan(index) {
                        plans.update(plan);
                    }
                });
            }
            plans.finalize().into()
        });
        digest.update(*plans);
    }
    digest.finalize().into()
}

/// The digest of each of `outcomes`, `graph`'s classified with `plans`,
/// when the items' fragments aren't at hand: each outcome, and each plan
/// one names, encoded once.
pub(super) fn digests<P: crate::api::Phase>(
    graph: &crate::api::Graph<P>,
    outcomes: &[OutcomeRecord],
    plans: &[DefinitionPlan],
) -> Result<std::sync::Arc<[Digest]>, Error> {
    let implementations = layout::Implementations::of(graph)?;
    let mut fragments = vec![None; plans.len()];
    let mut named_plans = Vec::new();
    named(outcomes, &mut |index| named_plans.push(index as usize));
    let mut held = std::collections::BTreeSet::new();
    for shared in outcomes
        .iter()
        .filter_map(|outcome| outcome.shared.as_ref())
    {
        if held.insert(*shared.digest()) {
            for implementation in shared.records() {
                named(&implementation.associated, &mut |index| {
                    named_plans.push(index as usize);
                });
            }
        }
    }
    for index in named_plans {
        if let (Some(slot @ None), Some(plan)) = (fragments.get_mut(index), plans.get(index)) {
            *slot = Some(Fragment::of(plan, Vec::new())?.digest);
        }
    }
    let mut sets = Sets::default();
    outcomes
        .iter()
        .map(|outcome| {
            let fragment = Fragment::of(
                &super::Laid {
                    records: outcome,
                    implementations: &implementations,
                },
                Vec::new(),
            )?;
            Ok(digest(
                outcome,
                &fragment,
                |index| fragments.get(index as usize).copied().flatten(),
                &mut sets,
            ))
        })
        .collect()
}

/// Give `plan` the index of each plan `outcomes` name, each outcome's own
/// first, then its own associated outcomes' in order: a set's are read
/// apart, once.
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
