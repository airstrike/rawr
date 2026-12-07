//! Connected authenticated-hit reuse and retained checked-source consumption.

use crate::node::staging::{Outcome, Owned, Recipe};
use crate::{checked, node};

pub mod profile;
#[cfg(feature = "rustc-driver")]
mod resolved;
mod source;

/// The schema of a sealed resolved demand. Every build of rawr keeps it as
/// current, with or without the warm launch that writes it, so a process
/// that never resolves one never evicts one another process wrote.
pub(crate) const RESOLVED_SCHEMA: u32 = resolved_schema(rawr_import_model::surface::SURFACE_SCHEMA);

/// The resolved value's schema. The plans it holds are decoded in the
/// surface's format, so the surface schema is folded in: the schema is part
/// of the key, a surface change gives every resolved entry a new one, and
/// the store evicts the entries an older format wrote (D1042, D1045).
pub(crate) const fn resolved_schema(surface: u32) -> u32 {
    node::reader_schema(3, &[surface])
}
#[cfg(feature = "rustc-driver")]
pub use resolved::{record as record_resolved, resolve_api_semantic, Warm};

#[cfg(test)]
mod tests;

type Profile = crate::profile::cached::Product;
type Generic = crate::classify::cached::Product;
type Facade = crate::surface::facade::cached::Product;
/// The contract, profile and facade a composition makes current, each
/// beside its evidence.
type Prefix = (
    crate::api::fresh::Fresh<
        node::Evaluated<rawr_import_model::Contract<rawr_import_model::Classified>>,
    >,
    node::Evaluated<rawr_import_model::profile::Contract>,
    crate::surface::facade::cached::Cached,
);

/// Current contract, profile and facade with the selected checked-output authority.
pub struct Completed<C = checked::Cached> {
    /// Generic Rust contract used by the checked program, under its API's
    /// evidence.
    pub contract: crate::api::fresh::Fresh<
        node::Evaluated<rawr_import_model::Contract<rawr_import_model::Classified>>,
    >,
    /// Framework profile selected for this graph, beside its node.
    pub profile: node::Evaluated<rawr_import_model::profile::Contract>,
    /// Canonical compiler facade.
    pub facade: crate::surface::facade::cached::Cached,
    /// Checked program and symbolic demand, current or historical as typed by `C`.
    pub checked: C,
}

/// Reuse exact authenticated prefix hits, or carry missing pure work to the
/// genuine checked-source consumer under one retained ownership lifetime.
pub fn evaluate<B, C, E, T>(
    graph: crate::api::fresh::Fresh,
    adapter: &rawr_import_model::profile::trusted::Adapter<T>,
    policy: &rawr_import_model::classify::Policy,
    snapshot: rawr_import_model::surface::Snapshot,
    limits: &crate::cargo::Limits,
    execute: impl FnOnce(
        &rawr_import_model::Contract<rawr_import_model::Classified>,
        &rawr_import_model::profile::Contract,
        &crate::surface::facade::cached::Cached,
    ) -> Result<(rawr_import_model::Demand<rawr_import_model::Sealed, B>, C), E>,
) -> Result<Completed, checked::Evaluation<E>>
where
    C: rawr_import_model::profile::Checked,
    T: rawr_import_model::profile::trusted::Operations,
{
    evaluate_with::<B, C, E, T, checked::Cached, _>(
        source::Current::capture(graph).map_err(cache)?,
        adapter,
        policy,
        snapshot,
        limits,
        false,
        None,
        execute,
    )
}

/// Carry checked output into audited profile generation without promoting it.
pub fn evaluate_retained<B, C, E, T>(
    graph: crate::api::fresh::Fresh,
    adapter: &rawr_import_model::profile::trusted::Adapter<T>,
    policy: &rawr_import_model::classify::Policy,
    snapshot: rawr_import_model::surface::Snapshot,
    limits: &crate::cargo::Limits,
    execute: impl FnOnce(
        &rawr_import_model::Contract<rawr_import_model::Classified>,
        &rawr_import_model::profile::Contract,
        &crate::surface::facade::cached::Cached,
    ) -> Result<(rawr_import_model::Demand<rawr_import_model::Sealed, B>, C), E>,
) -> Result<Completed<checked::Retained>, checked::Evaluation<E>>
where
    C: rawr_import_model::profile::Checked,
    T: rawr_import_model::profile::trusted::Operations,
{
    evaluate_with::<B, C, E, T, checked::Retained, _>(
        source::Current::capture(graph).map_err(cache)?,
        adapter,
        policy,
        snapshot,
        limits,
        false,
        None,
        execute,
    )
}

/// Continue owned API capture through the actual source-consumer union.
#[cfg(feature = "rustc-driver")]
pub fn evaluate_api<B, C, E, T>(
    graph: crate::api::retained::Continuation,
    adapter: &rawr_import_model::profile::trusted::Adapter<T>,
    policy: &rawr_import_model::classify::Policy,
    snapshot: rawr_import_model::surface::Snapshot,
    limits: &crate::cargo::Limits,
    execute: impl FnOnce(
        &rawr_import_model::Contract<rawr_import_model::Classified>,
        &rawr_import_model::profile::Contract,
        &crate::surface::facade::cached::Cached,
    ) -> Result<(rawr_import_model::Demand<rawr_import_model::Sealed, B>, C), E>,
) -> Result<Completed<checked::Retained>, checked::Evaluation<E>>
where
    C: rawr_import_model::profile::Checked,
    T: rawr_import_model::profile::trusted::Operations,
{
    evaluate_with::<B, C, E, T, checked::Retained, _>(
        graph.materialize().map_err(cache)?,
        adapter,
        policy,
        snapshot,
        limits,
        false,
        None,
        execute,
    )
}

/// Select an audited source callback whose output is independent of exact API
/// placement, raw evidence and accounting observations. The current contracts
/// are still supplied unchanged. Profile classification requires its separate
/// `Adapter::semantic_api` selection; this does not opt arbitrary callbacks in.
pub fn evaluate_semantic<B, C, E, T>(
    graph: crate::api::fresh::Fresh,
    adapter: &rawr_import_model::profile::trusted::Adapter<T>,
    policy: &rawr_import_model::classify::Policy,
    snapshot: rawr_import_model::surface::Snapshot,
    limits: &crate::cargo::Limits,
    execute: impl FnOnce(
        &rawr_import_model::Contract<rawr_import_model::Classified>,
        &rawr_import_model::profile::Contract,
        &crate::surface::facade::cached::Cached,
    ) -> Result<(rawr_import_model::Demand<rawr_import_model::Sealed, B>, C), E>,
) -> Result<Completed, checked::Evaluation<E>>
where
    C: rawr_import_model::profile::Checked,
    T: rawr_import_model::profile::trusted::Operations,
{
    evaluate_with::<B, C, E, T, checked::Cached, _>(
        source::Current::capture(graph).map_err(cache)?,
        adapter,
        policy,
        snapshot,
        limits,
        true,
        None,
        execute,
    )
}

/// Select an audited source callback whose output is independent of exact API
/// placement, raw evidence and accounting observations. The current contracts
/// are still supplied unchanged. Profile classification requires its separate
/// `Adapter::semantic_api` selection; this does not opt arbitrary callbacks in.
pub fn evaluate_retained_semantic<B, C, E, T>(
    graph: crate::api::fresh::Fresh,
    adapter: &rawr_import_model::profile::trusted::Adapter<T>,
    policy: &rawr_import_model::classify::Policy,
    snapshot: rawr_import_model::surface::Snapshot,
    limits: &crate::cargo::Limits,
    execute: impl FnOnce(
        &rawr_import_model::Contract<rawr_import_model::Classified>,
        &rawr_import_model::profile::Contract,
        &crate::surface::facade::cached::Cached,
    ) -> Result<(rawr_import_model::Demand<rawr_import_model::Sealed, B>, C), E>,
) -> Result<Completed<checked::Retained>, checked::Evaluation<E>>
where
    C: rawr_import_model::profile::Checked,
    T: rawr_import_model::profile::trusted::Operations,
{
    evaluate_with::<B, C, E, T, checked::Retained, _>(
        source::Current::capture(graph).map_err(cache)?,
        adapter,
        policy,
        snapshot,
        limits,
        true,
        None,
        execute,
    )
}

/// Select an audited source callback whose output is independent of exact API
/// placement, raw evidence and accounting observations. The current contracts
/// are still supplied unchanged. Profile classification requires its separate
/// `Adapter::semantic_api` selection; this does not opt arbitrary callbacks in.
/// `classification` is what an owner or a preparation keeps of the last
/// classification, which a classification of this API takes each item from
/// where it reads the same (#1618).
#[cfg(feature = "rustc-driver")]
pub fn evaluate_api_semantic<B, C, E, T>(
    graph: crate::api::retained::Continuation,
    classification: Option<&mut crate::classify::kept::Kept>,
    adapter: &rawr_import_model::profile::trusted::Adapter<T>,
    policy: &rawr_import_model::classify::Policy,
    snapshot: rawr_import_model::surface::Snapshot,
    limits: &crate::cargo::Limits,
    execute: impl FnOnce(
        &rawr_import_model::Contract<rawr_import_model::Classified>,
        &rawr_import_model::profile::Contract,
        &crate::surface::facade::cached::Cached,
    ) -> Result<(rawr_import_model::Demand<rawr_import_model::Sealed, B>, C), E>,
) -> Result<Completed<checked::Retained>, checked::Evaluation<E>>
where
    C: rawr_import_model::profile::Checked,
    T: rawr_import_model::profile::trusted::Operations,
{
    evaluate_with::<B, C, E, T, checked::Retained, _>(
        graph.materialize().map_err(cache)?,
        adapter,
        policy,
        snapshot,
        limits,
        true,
        classification,
        execute,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "one evaluation joins the API, the profile and classification policy, the source and what an owner keeps"
)]
fn evaluate_with<B, C, E, T, O: checked::retained::Output, S: source::Source>(
    graph: S,
    adapter: &rawr_import_model::profile::trusted::Adapter<T>,
    policy: &rawr_import_model::classify::Policy,
    snapshot: rawr_import_model::surface::Snapshot,
    limits: &crate::cargo::Limits,
    semantic_source: bool,
    mut classification: Option<&mut crate::classify::kept::Kept>,
    execute: impl FnOnce(
        &rawr_import_model::Contract<rawr_import_model::Classified>,
        &rawr_import_model::profile::Contract,
        &crate::surface::facade::cached::Cached,
    ) -> Result<(rawr_import_model::Demand<rawr_import_model::Sealed, B>, C), E>,
) -> Result<Completed<O>, checked::Evaluation<E>>
where
    C: rawr_import_model::profile::Checked,
    T: rawr_import_model::profile::trusted::Operations,
{
    let owned_context = graph.context().clone();
    let context = &owned_context;
    let initial = graph
        .retention()
        .map_err(cache)?
        .try_clone()
        .map_err(cache)?;
    let retention = &initial;
    let store = context.open_store().map_err(cache)?;
    let evaluator = node::Evaluator::new(&store, &crate::metrics::Current);
    let observations = graph.callback_observations();
    let profile_exact = (!adapter.uses_semantic_api()).then_some(&observations);
    let source_exact = (!semantic_source).then_some(&observations);
    let profile_recipe = Recipe::<Profile>::from_inputs(
        context,
        &[graph.input()],
        &crate::profile::cached::authority(adapter.identity(), adapter.version(), profile_exact)
            .map_err(|error| cache(failure(error)))?,
    )
    .map_err(cache)?;
    let generic_recipe = Recipe::<Generic>::from_inputs(
        context,
        &[graph.input()],
        &crate::classify::cached::key(policy, graph.graph().semantic_fingerprint())
            .map_err(|error| cache(failure(error)))?,
    )
    .map_err(cache)?;
    let profile = profile_recipe.lookup_owned(&evaluator).map_err(cache)?;
    let generic = generic_recipe.lookup_owned(&evaluator).map_err(cache)?;
    // A stored classification made against another input than its key names
    // is a miss: it is classified afresh and written over (D1167).
    let (generic, parts) = match generic {
        Outcome::Hit(hit) => {
            let replayed = replay(classification.as_deref_mut(), &hit, graph.graph(), policy);
            match replayed {
                Ok(parts) => (Outcome::Hit(hit), Some(parts)),
                Err(rawr_import_model::classify::Error::Stale(input)) => {
                    let earlier = classification
                        .as_deref_mut()
                        .map(|kept| kept.earlier(graph.graph()))
                        .unwrap_or_default();
                    let fresh = Generic::stale(input, graph.graph(), policy, limits, &earlier)
                        .map_err(|error| cache(failure(error)))?;
                    let parts = fresh
                        .replay(graph.graph(), policy)
                        .map_err(|error| cache(failure(error)))?;
                    // A staged recipe's entry stays as it is while its API
                    // is staged; this round uses the fresh parts all the same.
                    let hit = match hit {
                        Owned::Current(_) => Owned::Current(
                            generic_recipe.overwrite(&evaluator, fresh).map_err(cache)?,
                        ),
                        staged @ Owned::Staged(_) => staged,
                    };
                    (Outcome::Hit(hit), Some(parts))
                }
                Err(error) => return Err(cache(failure(error))),
            }
        }
        miss @ Outcome::Miss(_) => (miss, None),
    };
    // Only the generic parent selects the facade. A missing profile must not
    // fabricate a sibling dependency or prevent an already usable facade hit.
    let facade = match (&generic, parts) {
        (Outcome::Hit(generic), Some(parts)) => {
            let recipe = Recipe::<Facade>::from_inputs(
                context,
                &[generic.input()],
                &crate::surface::facade::cached::authority(parts.fingerprint().as_bytes())
                    .map_err(cache)?,
            )
            .map_err(cache)?;
            let outcome = recipe.lookup_owned(&evaluator).map_err(cache)?;
            Some((recipe, outcome, parts))
        }
        _ => None,
    };
    let prepared_checked = match (&profile, &facade) {
        (Outcome::Hit(profile), Some((_, Outcome::Hit(facade), parts))) => {
            let profile_parts = profile
                .value()
                .owned(adapter.identity(), adapter.version(), graph.graph())
                .map_err(|error| cache(failure(error.fresh())))?;
            let authority = checked::authority(
                parts.fingerprint(),
                graph.graph().fingerprint(),
                profile_parts.identity(),
                profile_parts.version(),
                profile_parts.rules_digest(),
                profile_parts.graph_fingerprint(),
                snapshot,
                source_exact,
            )
            .map_err(|error| cache(failure(error)))?;
            let recipe = Recipe::<checked::Product>::from_inputs(
                context,
                &[facade.input(), profile.input()],
                &authority,
            )
            .map_err(cache)?;
            let outcome = recipe.lookup_owned(&evaluator).map_err(cache)?;
            Some((recipe, outcome, profile_parts))
        }
        _ => None,
    };
    match (profile, generic, facade, prepared_checked) {
        (
            Outcome::Hit(Owned::Current(profile)),
            Outcome::Hit(Owned::Current(generic)),
            Some((_, Outcome::Hit(Owned::Current(facade)), parts)),
            Some((_, Outcome::Hit(Owned::Current(checked)), profile_parts)),
        ) => {
            // All four usable receipts keep the established hit path. Carry
            // original lineage and bundle commitments without a seal or pin.
            let retained = retention
                .extend_current(&profile)
                .map_err(cache)?
                .extend_current(&generic)
                .map_err(cache)?
                .extend_current(&facade)
                .map_err(cache)?
                .extend_current(&checked)
                .map_err(cache)?;
            let (contract, profile, facade) = current(
                graph.current().map_err(cache)?,
                profile_parts,
                parts,
                context,
                profile,
                generic,
                facade,
            )
            .map_err(cache)?;
            let checked = O::complete(context.clone(), Owned::Current(checked), retained, &store)
                .map_err(checked::Evaluation::Cache)?;
            Ok(Completed {
                contract,
                profile,
                facade,
                checked,
            })
        }
        (profile, generic, facade, prepared_checked) => {
            let mut transform = checked::Transform::new();
            let result = store.with_staged_batch(retention, &crate::metrics::Current, |batch| {
                let profile = acquire(profile, &profile_recipe, batch, || {
                    crate::progress::phase("classifying");
                    let parts = adapter.classify_parts(graph.graph()).map_err(failure)?;
                    Profile::capture_parts(&parts).map_err(failure)
                })?;
                let generic = acquire(generic, &generic_recipe, batch, || {
                    crate::progress::phase("classifying");
                    let earlier = classification
                        .as_deref_mut()
                        .map(|kept| kept.earlier(graph.graph()))
                        .unwrap_or_default();
                    Generic::capture_from(graph.graph(), policy, limits, &earlier).map_err(failure)
                })?;
                let (facade_recipe, facade_outcome, parts) = match facade {
                    Some(prepared) => prepared,
                    None => {
                        crate::progress::phase("replaying the classification");
                        let parts = match replay(
                            classification.as_deref_mut(),
                            &generic,
                            graph.graph(),
                            policy,
                        ) {
                            Err(rawr_import_model::classify::Error::Stale(_)) => {
                                crate::classify::cached::replay_fresh(
                                    generic.value(),
                                    graph.graph(),
                                    policy,
                                    limits,
                                )
                            }
                            replayed => replayed,
                        }
                        .map_err(failure)?;
                        let recipe = Recipe::<Facade>::from_inputs(
                            context,
                            &[generic.input()],
                            &crate::surface::facade::cached::authority(
                                parts.fingerprint().as_bytes(),
                            )?,
                        )?;
                        let outcome = recipe.lookup_owned(&evaluator)?;
                        (recipe, outcome, parts)
                    }
                };
                let mut generated = None;
                let facade = acquire(facade_outcome, &facade_recipe, batch, || {
                    crate::progress::phase("generating");
                    let earlier = classification
                        .as_deref_mut()
                        .map(|kept| kept.earlier_contributions(graph.graph()))
                        .unwrap_or_default();
                    let (facade, contributions) =
                        Facade::capture_parts_from(graph.graph(), &parts, &earlier)?;
                    generated = Some(contributions);
                    Ok(facade)
                })?;
                if let (Some(kept), Some(generated)) = (classification, generated) {
                    kept.keep_contributions(generated, graph.graph());
                }
                let (checked_recipe, checked_outcome, profile_parts) = match prepared_checked {
                    Some(prepared) => prepared,
                    None => {
                        crate::progress::phase("looking up the program's check");
                        let profile_parts = profile
                            .value()
                            .owned(adapter.identity(), adapter.version(), graph.graph())
                            .map_err(|error| failure(error.fresh()))?;
                        let authority = checked::authority(
                            parts.fingerprint(),
                            graph.graph().fingerprint(),
                            profile_parts.identity(),
                            profile_parts.version(),
                            profile_parts.rules_digest(),
                            profile_parts.graph_fingerprint(),
                            snapshot,
                            source_exact,
                        )
                        .map_err(failure)?;
                        let recipe = Recipe::<checked::Product>::from_inputs(
                            context,
                            &[facade.input(), profile.input()],
                            &authority,
                        )?;
                        let outcome = recipe.lookup_owned(&evaluator)?;
                        (recipe, outcome, profile_parts)
                    }
                };
                match checked_outcome {
                    Outcome::Hit(checked) => {
                        let checked = batch.carry_owned(checked)?;
                        let (graph, profile, generic, facade, checked) =
                            graph.promote_checked(profile, generic, facade, checked, &store)?;
                        let retained = batch.retention().try_clone()?;
                        let (contract, profile, facade) = current(
                            graph,
                            profile_parts,
                            parts,
                            context,
                            profile,
                            generic,
                            facade,
                        )?;
                        let checked =
                            O::complete(context.clone(), Owned::Current(checked), retained, &store)
                                .map_err(output_failure)?;
                        Ok(Completed {
                            contract,
                            profile,
                            facade,
                            checked,
                        })
                    }
                    Outcome::Miss(miss) => {
                        let mut pending =
                            Some((profile, generic, facade, profile_parts, parts, graph));
                        let mut consumed = None;
                        let checked = checked_recipe.resume(batch, miss, || {
                            let (profile, generic, facade, profile_parts, parts, graph) = pending
                                .take()
                                .ok_or(node::Error::State("checked parent inputs disappeared"))?;
                            // The resume callback runs after action ownership and
                            // authoritative winner lookup. Validate immediately
                            // before the real source consumer, never before a wait.
                            let (graph, profile, generic, facade) =
                                graph.promote(profile, generic, facade, &store)?;
                            let (contract, profile, facade) = current(
                                graph,
                                profile_parts,
                                parts,
                                context,
                                profile,
                                generic,
                                facade,
                            )?;
                            crate::progress::phase("checking");
                            let checking = std::time::Instant::now();
                            let product = transform.capture(
                                contract.value().value().fingerprint(),
                                snapshot,
                                || execute(contract.value().value(), profile.value(), &facade),
                            );
                            crate::progress::timed("the program was checked", checking.elapsed());
                            consumed = Some((contract, profile, facade));
                            product
                        })?;
                        let (contract, profile, facade, checked) = match consumed {
                            Some((contract, profile, facade)) => {
                                (contract, profile, facade, Owned::Staged(checked))
                            }
                            None => {
                                // Another owner published while this continuation
                                // waited. No source callback ran; promote the exact
                                // retained branch with that winner only once.
                                let (profile, generic, facade, profile_parts, parts, graph) =
                                    pending.take().ok_or(node::Error::State(
                                        "checked winner inputs disappeared",
                                    ))?;
                                let (graph, profile, generic, facade, checked) = graph
                                    .promote_checked(
                                        profile,
                                        generic,
                                        facade,
                                        Owned::Staged(checked),
                                        &store,
                                    )?;
                                let (contract, profile, facade) = current(
                                    graph,
                                    profile_parts,
                                    parts,
                                    context,
                                    profile,
                                    generic,
                                    facade,
                                )?;
                                (contract, profile, facade, Owned::Current(checked))
                            }
                        };
                        let retained = batch.retention().try_clone()?;
                        let checked = O::complete(context.clone(), checked, retained, &store)
                            .map_err(output_failure)?;
                        Ok(Completed {
                            contract,
                            profile,
                            facade,
                            checked,
                        })
                    }
                }
            });
            transform.resolve(result)
        }
    }
}

fn acquire<K: node::Value>(
    outcome: Outcome<K>,
    recipe: &Recipe<K>,
    batch: &mut crate::store::Batch<'_>,
    execute: impl FnOnce() -> Result<K, node::Error>,
) -> Result<Owned<K>, node::Error> {
    match outcome {
        Outcome::Hit(value) => batch.carry_owned(value),
        Outcome::Miss(miss) => recipe.resume(batch, miss, execute).map(Owned::Staged),
    }
}

/// The parts of the stored classification `generic` for `graph`: those
/// an owner kept for the same classification and API, when it keeps them.
fn replay(
    kept: Option<&mut crate::classify::kept::Kept>,
    generic: &Owned<Generic>,
    graph: &rawr_import_model::api::Graph,
    policy: &rawr_import_model::classify::Policy,
) -> Result<rawr_import_model::classify::ClassifiedParts, rawr_import_model::classify::Error> {
    match kept {
        Some(kept) => kept.replay(generic.value(), generic.identity().1, graph, policy),
        None => {
            crate::progress::replayed_classification();
            generic.value().replay(graph, policy)
        }
    }
}

fn current(
    graph: crate::api::fresh::Fresh,
    profile_parts: rawr_import_model::profile::contract::Parts,
    generic_parts: rawr_import_model::classify::ClassifiedParts,
    context: &crate::context::Context,
    profile: node::Validated<Profile>,
    generic: node::Validated<Generic>,
    facade: node::Validated<Facade>,
) -> Result<Prefix, node::Error> {
    let profile =
        node::Evaluated::validated(context.clone(), &profile, profile_parts.into_contract());
    let contract = graph.transform(|graph, _| {
        Ok::<_, node::Error>(node::Evaluated::validated(
            context.clone(),
            &generic,
            generic_parts.into_contract(graph),
        ))
    })?;
    let facade = crate::surface::facade::cached::Cached::from_validated(context.clone(), facade);
    Ok((contract, profile, facade))
}

fn failure(error: impl std::fmt::Display) -> node::Error {
    node::Error::Transform(error.to_string().into_boxed_str())
}

fn cache<E>(error: node::Error) -> checked::Evaluation<E> {
    checked::Evaluation::Cache(checked::Error::Node(Box::new(error)))
}

fn output_failure(error: checked::Error) -> node::Error {
    match error {
        checked::Error::Node(error) => *error,
        error => failure(error),
    }
}
