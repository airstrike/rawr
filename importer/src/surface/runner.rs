//! The runner a sealed demand's generation request renders from: its
//! brand's callbacks, or inputs an audited compiled integration owns.

use super::facade;
use crate::bridge::request;
use crate::node;
use rawr_import_model::surface::{Demand, Error, Request, Sealed};

/// A sealed demand with the runner it selects. Owned runner inputs come
/// with the facade node they were taken from, which the generated profile
/// of the demand's generation request must descend from.
pub struct Selection<B> {
    demand: Demand<Sealed, B>,
    provenance: Option<Provenance>,
}

impl<B> Selection<B> {
    /// `demand` with its runner's callbacks.
    pub const fn callbacks(demand: Demand<Sealed, B>) -> Self {
        Self {
            demand,
            provenance: None,
        }
    }

    /// `demand` with immutable runner inputs for an audited compiled
    /// integration.
    ///
    /// This is an explicit semantic trust assertion, not a purity audit.
    /// These values replace the runner's callbacks for identity and
    /// rendering. Ordinary demands keep their callbacks; calling them once
    /// never grants this route. The facade must belong to the demand's
    /// exact authenticated contract and graph account. Its additional owned
    /// copy is precharged to the demand.
    ///
    /// # Errors
    ///
    /// The facade or the contract isn't the demand's, or its copy doesn't
    /// fit the demand's account.
    pub fn trusted(
        demand: Demand<Sealed, B>,
        compile_snapshot: bool,
        facade: &facade::cached::Cached,
        contract: &node::Evaluated<rawr_import_model::Contract<rawr_import_model::Classified>>,
    ) -> Result<Self, Error> {
        Self::trusted_parts(
            demand,
            compile_snapshot,
            facade,
            contract.value().fingerprint(),
            contract.chain(),
        )
    }

    /// [`trusted`](Self::trusted) from the contract identity and its
    /// generic node alone. The demand names its contract by identity, and
    /// the facade must be the one selected under that contract's node.
    pub(crate) fn trusted_parts(
        demand: Demand<Sealed, B>,
        compile_snapshot: bool,
        facade: &facade::cached::Cached,
        contract: rawr_import_model::contract::fingerprint::Fingerprint,
        supplied: &node::Chain,
    ) -> Result<Self, Error> {
        if demand.contract_fingerprint() != contract {
            return Err(Error::ForeignRunner);
        }
        facade.require_contract_parts(contract, supplied)?;
        let demand = demand.own_runner(compile_snapshot, facade.bytes())?;
        let chain = facade.node_chain();
        Ok(Self {
            demand,
            provenance: Some(Provenance {
                context: chain.context().identity(),
                graph: chain.context().graph_budget().clone(),
                entry: facade.entry(),
            }),
        })
    }

    /// The sealed demand.
    #[must_use]
    pub const fn demand(&self) -> &Demand<Sealed, B> {
        &self.demand
    }

    /// The demand's request, once the generated-profile node `profile`
    /// descends from the facade its owned runner inputs were taken from.
    /// A demand with its runner's callbacks needs no profile node.
    pub(crate) fn into_request(
        self,
        profile: Option<&node::Chain>,
    ) -> Result<Request<B>, request::Error> {
        let request = self.demand.into_request();
        match self.provenance {
            None if !request.owns_runner() => Ok(request),
            None => Err(ancestry()),
            Some(provenance) => {
                let chain = profile.ok_or_else(ancestry)?;
                if provenance.shares(chain.context())
                    && chain
                        .current_parent()
                        .read_set()
                        .contains_entry(&provenance.entry)
                {
                    Ok(request)
                } else {
                    Err(ancestry())
                }
            }
        }
    }

    /// The demand's request, continuing historical generated profile data:
    /// its runner inputs must be owned, and `pair`'s generated profile must
    /// descend from the facade they were taken from.
    pub(crate) fn into_retained_request(
        self,
        pair: &crate::composition::profile::Pair,
    ) -> Result<Request<B>, request::Error> {
        let provenance = self.provenance.ok_or_else(ancestry)?;
        pair.retention
            .covers_parents(std::slice::from_ref(&pair.generated))
            .map_err(|error| request::Error::Node(Box::new(error)))?;
        if provenance.shares(&pair.context)
            && pair.generated_fragment().contains_entry(&provenance.entry)
        {
            Ok(self.demand.into_request())
        } else {
            Err(ancestry())
        }
    }
}

impl<B> From<Demand<Sealed, B>> for Selection<B> {
    fn from(demand: Demand<Sealed, B>) -> Self {
        Self::callbacks(demand)
    }
}

/// The facade node owned runner inputs were taken from, as comparison
/// evidence only: the shared account is an `Arc` clone, with no copied
/// context strings, ancestor arrays, validators, or new current authority.
struct Provenance {
    context: [u8; 32],
    graph: node::GraphBudget,
    entry: node::read_set::Entry,
}

impl Provenance {
    /// Whether `context` is the facade's context, on its graph's account.
    fn shares(&self, context: &crate::context::Context) -> bool {
        self.context == context.identity() && self.graph.shares_with(context.graph_budget())
    }
}

/// The failure of a generated profile that doesn't descend from the
/// facade the runner's owned inputs were taken from.
fn ancestry() -> request::Error {
    request::drift("owned runner bindings ancestry")
}
