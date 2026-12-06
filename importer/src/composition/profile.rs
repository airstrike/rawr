//! Retained audited demand and generation up to the runner consumer boundary.

use crate::node;

pub(crate) mod pair;
use crate::node::staging::{Outcome, Owned, Recipe};
use crate::profile::demand::cached::{self, GeneratedProduct, Product};
pub use pair::Pair;
use rawr_import_model::profile::{Demand, Proof};

#[cfg(test)]
mod tests;

/// Reuse or compose the audited profile outputs, making them current before
/// the caller enters runner request construction and its actual consumers.
pub fn evaluate<T: rawr_import_model::profile::trusted::Operations>(
    adapter: &rawr_import_model::profile::trusted::Adapter<T>,
    contract: &node::Evaluated<rawr_import_model::profile::Contract>,
    checked: &crate::checked::Cached,
) -> crate::Result<(node::Evaluated<Demand>, node::Evaluated<Proof>)> {
    let parent = checked.node_chain();
    evaluate_parts(
        adapter,
        contract,
        parent.context(),
        parent
            .retention()
            .expect("a checked program's node retains its ancestry"),
        node::staging::Input::current(parent.current_parent()),
        checked.checked_fingerprint(),
        checked.checked_payload(),
    )
}

/// Continue from authenticated historical checked output under its original account.
pub fn evaluate_retained<T: rawr_import_model::profile::trusted::Operations>(
    adapter: &rawr_import_model::profile::trusted::Adapter<T>,
    contract: &node::Evaluated<rawr_import_model::profile::Contract>,
    checked: &crate::checked::Retained,
) -> crate::Result<(node::Evaluated<Demand>, node::Evaluated<Proof>)> {
    evaluate_parts(
        adapter,
        contract,
        &checked.context,
        &checked.retention,
        checked.product.input(),
        checked.checked_fingerprint(),
        checked.checked_payload(),
    )
}

/// Retain generated outputs until the trusted runner consumes its harness.
pub fn prepare_retained<T: rawr_import_model::profile::trusted::Operations>(
    adapter: &rawr_import_model::profile::trusted::Adapter<T>,
    contract: &node::Evaluated<rawr_import_model::profile::Contract>,
    checked: &crate::checked::Retained,
) -> crate::Result<Pair> {
    evaluate_parts(
        adapter,
        contract,
        &checked.context,
        &checked.retention,
        checked.product.input(),
        checked.checked_fingerprint(),
        checked.checked_payload(),
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "exact historical checked data and original ancestry travel together"
)]
fn evaluate_parts<T: rawr_import_model::profile::trusted::Operations, O: pair::Output>(
    adapter: &rawr_import_model::profile::trusted::Adapter<T>,
    evaluated: &node::Evaluated<rawr_import_model::profile::Contract>,
    context: &crate::context::Context,
    initial: &node::read_set::Retention,
    input: node::staging::Input<'_>,
    fingerprint: [u8; 32],
    payload: &[u8],
) -> crate::Result<O> {
    let contract = evaluated.value();
    assert!(
        adapter.identity() == contract.identity() && adapter.version() == contract.version(),
        "the profile demanding hooks is not the one that classified the contract"
    );
    let profile_parent = evaluated.chain();
    initial
        .covers_parents(std::slice::from_ref(profile_parent.current_parent()))
        .map_err(node_error)?;

    let store = context.open_store().map_err(node_error)?;
    let evaluator = node::Evaluator::new(&store, &crate::metrics::Current);
    let lifecycle = adapter.owns_product_lifecycle();
    let recipe = Recipe::<Product>::from_inputs(
        context,
        &[input],
        &cached::demand_authority(
            adapter.identity(),
            adapter.version(),
            contract.rules_digest(),
            &fingerprint,
            payload,
            (!adapter.uses_semantic_api()).then_some(&contract.graph_fingerprint()),
        )?,
    )
    .map_err(node_error)?;
    let demand = recipe.lookup_owned(&evaluator).map_err(node_error)?;
    let generated = match &demand {
        Outcome::Hit(demand) => {
            let parts = demand
                .value()
                .owned(contract, fingerprint, payload)
                .map_err(rawr_import_model::profile::Error::fresh)?;
            let recipe = generated_recipe(context, adapter, demand, parts.value())?;
            let generated = recipe.lookup_owned(&evaluator).map_err(node_error)?;
            Some((recipe, generated, parts))
        }
        Outcome::Miss(_) => None,
    };
    match (demand, generated) {
        (
            Outcome::Hit(Owned::Current(demand)),
            Some((_, Outcome::Hit(Owned::Current(generated)), parts)),
        ) => {
            let proof = generated
                .value()
                .owned(parts.value(), lifecycle)
                .map_err(rawr_import_model::profile::Error::fresh)?;
            let retained_demand = initial.extend_current(&demand).map_err(node_error)?;
            let retained_generated = retained_demand
                .extend_current(&generated)
                .map_err(node_error)?;
            O::complete(
                Pair {
                    context: context.clone(),
                    demand: Owned::Current(demand),
                    generated: Owned::Current(generated),
                    parts,
                    proof,
                    demand_retention: retained_demand,
                    retention: retained_generated,
                },
                &store,
            )
        }
        (demand, generated) => store
            .with_staged_batch(initial, &crate::metrics::Current, |batch| {
                let demand = match demand {
                    Outcome::Hit(value) => batch.carry_owned(value)?,
                    Outcome::Miss(miss) => Owned::Staged(recipe.resume(batch, miss, || {
                        let value = adapter
                            .demand_owned(contract, fingerprint, payload)
                            .map_err(failure)?;
                        Product::capture(&value).map_err(failure)
                    })?),
                };
                let retained_demand = batch.retention().try_clone()?;
                let (generated_recipe, generated, parts) = match generated {
                    Some(prepared) => prepared,
                    None => {
                        let parts = demand
                            .value()
                            .owned(contract, fingerprint, payload)
                            .map_err(|error| failure(error.fresh()))?;
                        let recipe = generated_recipe(context, adapter, &demand, parts.value())
                            .map_err(failure)?;
                        let outcome = recipe.lookup_owned(&evaluator)?;
                        (recipe, outcome, parts)
                    }
                };
                let generated = match generated {
                    Outcome::Hit(value) => batch.carry_owned(value)?,
                    Outcome::Miss(miss) => {
                        Owned::Staged(generated_recipe.resume(batch, miss, || {
                            let proof = adapter.generate_owned(parts.value()).map_err(failure)?;
                            GeneratedProduct::capture(&proof).map_err(failure)
                        })?)
                    }
                };
                let proof = generated
                    .value()
                    .owned(parts.value(), lifecycle)
                    .map_err(|error| failure(error.fresh()))?;
                let retained_generated = batch.retention().try_clone()?;
                O::complete(
                    Pair {
                        context: context.clone(),
                        demand,
                        generated,
                        parts,
                        proof,
                        demand_retention: retained_demand,
                        retention: retained_generated,
                    },
                    &store,
                )
                .map_err(failure)
            })
            .map_err(node_error),
    }
}

fn generated_recipe<T: rawr_import_model::profile::trusted::Operations>(
    context: &crate::context::Context,
    adapter: &rawr_import_model::profile::trusted::Adapter<T>,
    parent: &Owned<Product>,
    demand: &Demand,
) -> crate::Result<Recipe<GeneratedProduct>> {
    Recipe::from_inputs(
        context,
        &[parent.input()],
        &cached::generated_authority(
            adapter.identity(),
            adapter.version(),
            demand.rules_digest(),
            demand.checked_fingerprint(),
            demand.digest(),
            adapter.owns_product_lifecycle(),
        )?,
    )
    .map_err(node_error)
}

fn finish(
    context: &crate::context::Context,
    demand: node::Validated<Product>,
    generated: node::Validated<GeneratedProduct>,
    parts: rawr_import_model::profile::demand::Parts,
    proof: rawr_import_model::profile::Parts,
    retained_demand: node::read_set::Retention,
    retained_generated: node::read_set::Retention,
) -> crate::Result<(node::Evaluated<Demand>, node::Evaluated<Proof>)> {
    let demand = node::Evaluated::validated_retained(
        context.clone(),
        &demand,
        retained_demand,
        parts.into_demand(),
    )
    .map_err(node_error)?;
    let proof = node::Evaluated::validated_retained(
        context.clone(),
        &generated,
        retained_generated,
        proof.into_proof(),
    )
    .map_err(node_error)?;
    Ok((demand, proof))
}

fn failure(error: impl std::fmt::Display) -> node::Error {
    node::Error::Transform(error.to_string().into_boxed_str())
}
fn node_error(source: node::Error) -> crate::Error {
    crate::Error::Node {
        operation: "profile demand and generation",
        source: Box::new(source),
    }
}
