//! Content-addressed facade-plan selection.

use crate::node;
use rawr_import_model::surface::facade::Plan;

const DOMAIN: &[u8] = b"rawr.surface.facade/v1";

/// Exact facade bytes plus the current validated facade DAG link.
pub struct Cached {
    product: node::Validated<Product>,
    chain: node::Chain,
}

pub(crate) fn authority(fingerprint: &[u8; 32]) -> Result<Vec<u8>, node::Error> {
    let mut authority = Vec::new();
    authority
        .try_reserve_exact(DOMAIN.len().saturating_add(4).saturating_add(32))
        .map_err(|_| node::Error::Allocation)?;
    authority.extend_from_slice(DOMAIN);
    authority.extend_from_slice(&rawr_import_model::surface::facade::SCHEMA.to_le_bytes());
    authority.extend_from_slice(fingerprint);
    Ok(authority)
}

impl Cached {
    /// Reuse the exact facade selected from a current content-addressed
    /// API graph.
    pub fn encode(
        evaluated: &node::Evaluated<rawr_import_model::Contract<rawr_import_model::Classified>>,
    ) -> crate::Result<Self> {
        let contract = evaluated.value();
        let parent = evaluated.chain();
        let authority =
            authority(contract.fingerprint().as_bytes()).map_err(|source| crate::Error::Node {
                operation: "capture bindings node authority",
                source: Box::new(source),
            })?;
        let product = parent
            .direct::<Product>(&authority, || {
                let bytes = Plan::encode(contract)
                    .map_err(|error| node::Error::Transform(error.to_string().into_boxed_str()))?;
                Product::capture(bytes)
            })
            .map_err(|source| crate::Error::Node {
                operation: "bindings selection",
                source: Box::new(source),
            })?;
        Ok(Self::from_validated(parent.context().clone(), product))
    }

    pub(crate) fn entry(&self) -> crate::node::read_set::Entry {
        crate::node::read_set::Entry {
            kind: node::Kind::Facade,
            schema: <Product as node::Value>::SCHEMA,
            action: self.product.receipt().action(),
            recipe: self.product.receipt().recipe_digest(),
            content: self.product.receipt().content_digest(),
            bundled: false,
        }
    }

    /// The same check from the contract identity and its generic node alone.
    pub(crate) fn require_contract_parts(
        &self,
        contract: rawr_import_model::contract::fingerprint::Fingerprint,
        parent: &node::Chain,
    ) -> Result<(), rawr_import_model::surface::Error> {
        if parent.context().identity() != self.chain.context().identity()
            || !parent
                .context()
                .graph_budget()
                .shares_with(self.chain.context().graph_budget())
        {
            return Err(rawr_import_model::surface::Error::ForeignRunner);
        }
        let mut authority = [0; DOMAIN.len() + 4 + 32];
        authority[..DOMAIN.len()].copy_from_slice(DOMAIN);
        authority[DOMAIN.len()..DOMAIN.len() + 4]
            .copy_from_slice(&rawr_import_model::surface::facade::SCHEMA.to_le_bytes());
        authority[DOMAIN.len() + 4..].copy_from_slice(contract.as_bytes());
        let action = node::ActionKey::derive(
            node::Kind::Facade,
            <Product as node::Value>::SCHEMA,
            node::keyed_context::<Product>(parent.context().identity()),
            &authority,
            std::slice::from_ref(parent.current_parent()),
        );
        if action != self.product.receipt().action() {
            return Err(rawr_import_model::surface::Error::ForeignRunner);
        }
        Ok(())
    }

    pub(crate) fn from_validated(
        context: crate::context::Context,
        product: node::Validated<Product>,
    ) -> Self {
        let chain = node::Chain::validated(context, &product);
        Self { product, chain }
    }

    /// Borrow the byte-identical canonical facade plan.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.product.value().bytes
    }

    /// The canonical facade plan in the node's own buffer, shared: a
    /// check that holds the plan copies none of it.
    #[must_use]
    pub fn shared(&self) -> std::sync::Arc<Box<[u8]>> {
        std::sync::Arc::clone(&self.product.value().bytes)
    }

    /// Borrow the current facade node for downstream checked-demand joins.
    #[doc(hidden)]
    #[must_use]
    pub const fn node_chain(&self) -> &node::Chain {
        &self.chain
    }
}

/// Owned facade encoding, without a current facade chain. Its one buffer
/// is what the store keeps as parts (`payload`), so publishing copies none
/// of it.
pub(crate) struct Product {
    bytes: std::sync::Arc<Box<[u8]>>,
}

impl Product {
    pub(crate) fn capture_parts(
        graph: &rawr_import_model::api::Graph,
        parts: &rawr_import_model::classify::ClassifiedParts,
    ) -> Result<Self, node::Error> {
        let bytes = Plan::encode_parts(graph, parts)
            .map_err(|error| node::Error::Transform(error.to_string().into_boxed_str()))?;
        Self::capture(bytes)
    }

    /// [`capture_parts`](Self::capture_parts), taking each outcome's
    /// contribution from `earlier` where one of the same outcome is kept,
    /// and giving each one the plan applied.
    pub(crate) fn capture_parts_from(
        graph: &rawr_import_model::api::Graph,
        parts: &rawr_import_model::classify::ClassifiedParts,
        earlier: &[&rawr_import_model::surface::facade::contribution::Contributions],
    ) -> Result<
        (
            Self,
            rawr_import_model::surface::facade::contribution::Contributions,
        ),
        node::Error,
    > {
        let (bytes, contributions) = Plan::encode_parts_from(graph, parts, earlier)
            .map_err(|error| node::Error::Transform(error.to_string().into_boxed_str()))?;
        Ok((Self::capture(bytes)?, contributions))
    }

    /// The plan's bytes, as `Plan::encode` gave them or the store kept
    /// them under their digest: they are never decoded and encoded again to
    /// prove them canonical. A consumer that reads the plan decodes it
    /// (`Plan::decode`), which checks it.
    fn capture(bytes: Box<[u8]>) -> Result<Self, node::Error> {
        if bytes.is_empty() {
            return Err(node::Error::Codec("cached bindings plan is empty"));
        }
        Ok(Self {
            bytes: std::sync::Arc::new(bytes),
        })
    }
}

impl node::Value for Product {
    const KIND: node::Kind = node::Kind::Facade;
    // The codec with the versions the action key carries (the facade plan
    // schema, and the contract schema and classifier through the contract
    // fingerprint), so bindings an older rawr selected have another schema
    // and the store evicts them (#630).
    const SCHEMA: u32 = {
        let contract = rawr_import_model::classify::contract_versions();
        node::reader_schema(
            1,
            &[
                rawr_import_model::surface::facade::SCHEMA,
                contract[0],
                contract[1],
            ],
        )
    };
    // The plan is the classified contract's alone (#1766).
    const CONTEXTUAL: bool = false;
    const PARTS: bool = true;

    fn encode(&self) -> Result<Box<[u8]>, node::Error> {
        Ok(self.bytes.as_ref().clone())
    }

    fn into_encoded(self) -> Result<Box<[u8]>, node::Error> {
        Ok(std::sync::Arc::unwrap_or_clone(self.bytes))
    }

    fn payload(&self) -> Result<crate::store::Payload, node::Error> {
        Ok(crate::store::Payload::Shared(std::sync::Arc::clone(
            &self.bytes,
        )))
    }

    fn decode(bytes: &[u8]) -> Result<Self, node::Error> {
        Self::capture(bytes.into())
    }

    fn decode_owned(bytes: Box<[u8]>) -> Result<Self, node::Error> {
        Self::capture(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::{Plan, Product};
    use crate::node::Value as _;

    #[test]
    fn facade_product_roundtrips_its_bytes() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let contract = rawr_import_model::test_fixture::graph()
            .classify(&rawr_import_model::classify::Policy::standard(), &limits)
            .expect("the fixture graph classifies");
        let bytes = Plan::encode(&contract).expect("the facade encodes");
        let product = Product::capture(bytes.clone()).expect("the facade product captures");
        let encoded = product.encode().expect("the facade product encodes");
        assert_eq!(encoded, bytes);
        let decoded = Product::decode(&encoded).expect("the facade product decodes");
        assert_eq!(
            decoded.encode().expect("the decoded product encodes"),
            bytes
        );
        assert!(Plan::decode(&decoded.bytes).is_ok());
    }
}
