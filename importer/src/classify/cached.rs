//! Content-addressed generic Rust contract classification.

use crate::node;

use rawr_import_model::api;
use rawr_import_model::classify::{Authority, ClassifiedParts, Differing, Error, Policy};
use rawr_import_model::contract::{Classified, Contract};

const DOMAIN: &[u8] = b"rawr.generic.classification/v2";

/// A contract under its API's evidence, beside its classification node, with
/// the facade selected from it.
type Selection = (
    crate::api::fresh::Fresh<node::Evaluated<Contract<Classified>>>,
    crate::surface::facade::cached::Cached,
);

impl crate::api::fresh::Fresh {
    /// Classify the graph outside the node store: the contract under the
    /// graph's evidence.
    pub fn classify(
        self,
        policy: &Policy,
        limits: &rawr_import_vocabulary::limits::Limits,
    ) -> Result<crate::api::fresh::Fresh<Contract<Classified>>, Error> {
        self.transform(|graph, _| graph.classify(policy, limits))
    }

    /// Classify the graph under its API node: the contract beside its
    /// classification node, under the graph's evidence.
    pub fn classify_evaluated(
        self,
        policy: &Policy,
        limits: &rawr_import_vocabulary::limits::Limits,
    ) -> crate::Result<crate::api::fresh::Fresh<node::Evaluated<Contract<Classified>>>> {
        self.transform(|graph, api| {
            let parent = api.ok_or(Error::Canonical)?;
            classify(graph, parent, policy, limits)
        })
    }

    /// Classify the graph under its API node and select the facade as one
    /// pure batch before publishing their current receipts.
    pub fn classify_with_facade(
        self,
        policy: &Policy,
        limits: &rawr_import_vocabulary::limits::Limits,
    ) -> crate::Result<Selection> {
        let mut facade = None;
        let contract = self.transform(|graph, api| {
            let parent = api.ok_or(Error::Canonical)?;
            let (contract, cached) = classify_facade(graph, parent, policy, limits)?;
            facade = Some(cached);
            Ok::<_, crate::Error>(contract)
        })?;
        let facade = facade.expect("a classification that succeeded selected its facade");
        Ok((contract, facade))
    }
}

/// Keep owned generic/facade results private until their complete union passes.
fn classify_facade(
    graph: api::Graph,
    parent: &node::Chain,
    policy: &Policy,
    limits: &rawr_import_vocabulary::limits::Limits,
) -> crate::Result<(
    node::Evaluated<Contract<Classified>>,
    crate::surface::facade::cached::Cached,
)> {
    let Some(retention) = parent.retention() else {
        // Existing callers without carried historical bundle commitments keep
        // their current-validation path; no staged retention is inferred.
        let contract = classify(graph, parent, policy, limits)?;
        let facade = crate::surface::facade::cached::Cached::encode(&contract)?;
        return Ok((contract, facade));
    };
    let context = parent.context();
    let store = context.open_store().map_err(failure)?;
    let recipe = node::staging::Recipe::<Product>::from_chain(
        parent,
        &key(policy, graph.semantic_fingerprint())?,
    )
    .map_err(failure)?;
    store
        .with_staged_batch(retention, &crate::metrics::Current, |batch| {
            let generic = recipe.evaluate(batch, || {
                Product::capture(&graph, policy, limits)
                    .map_err(|error| node::Error::Transform(error.to_string().into_boxed_str()))
            })?;
            let parts = replay_fresh(generic.value(), &graph, policy, limits)
                .map_err(|error| node::Error::Transform(error.to_string().into_boxed_str()))?;
            let authority =
                crate::surface::facade::cached::authority(parts.fingerprint().as_bytes())?;
            let facade_recipe =
                node::staging::Recipe::<crate::surface::facade::cached::Product>::child(
                    context, &generic, &authority,
                )?;
            let facade = facade_recipe.evaluate(batch, || {
                crate::surface::facade::cached::Product::capture_parts(&graph, &parts)
            })?;
            let (generic, facade) = node::staging::promote_pair(generic, facade, &store)?;
            let contract =
                node::Evaluated::validated(context.clone(), &generic, parts.into_contract(graph));
            let facade =
                crate::surface::facade::cached::Cached::from_validated(context.clone(), facade);
            Ok((contract, facade))
        })
        .map_err(failure)
}

fn classify(
    graph: api::Graph,
    parent: &node::Chain,
    policy: &Policy,
    limits: &rawr_import_vocabulary::limits::Limits,
) -> crate::Result<node::Evaluated<Contract<Classified>>> {
    let key = key(policy, graph.semantic_fingerprint())?;
    let product = parent
        .direct_artifact::<Product>(&key, || {
            Product::capture(&graph, policy, limits)
                .map_err(|error| node::Error::Transform(error.to_string().into_boxed_str()))
        })
        .map_err(failure)?;
    let (product, parts) = match product.value().replay(&graph, policy) {
        Ok(parts) => (product, parts),
        Err(Error::Stale(input)) => {
            let fresh = Product::stale(input, &graph, policy, limits, &[])?;
            let parts = fresh.replay(&graph, policy)?;
            let product = parent.overwrite_artifact(&key, fresh).map_err(failure)?;
            (product, parts)
        }
        Err(error) => return Err(error.into()),
    };
    Ok(node::Evaluated::child(
        parent,
        &product,
        parts.into_contract(graph),
    ))
}

/// The parts of the stored classification `generic` for `graph`, or of a
/// fresh classification of `graph` when `generic` was made against another
/// input ([`Product::stale`]). The fresh one is used, not kept: a caller that
/// can write it over the stale entry does so itself.
pub(crate) fn replay_fresh(
    generic: &Product,
    graph: &api::Graph,
    policy: &Policy,
    limits: &rawr_import_vocabulary::limits::Limits,
) -> Result<ClassifiedParts, Error> {
    match generic.replay(graph, policy) {
        Err(Error::Stale(input)) => {
            Product::stale(input, graph, policy, limits, &[])?.replay(graph, policy)
        }
        replayed => replayed,
    }
}

/// A node failure of generic classification, in the pipeline's error.
fn failure(source: node::Error) -> crate::Error {
    crate::Error::Node {
        operation: "generic classification",
        source: Box::new(source),
    }
}

/// A classification's inputs beside its API parent: its policy and what
/// the API it classifies means. The API node's content alone doesn't name
/// that meaning: the graph a consumer classifies is built from the product
/// and the home it is read under, so a classification made of one API's
/// meaning is never looked up for another's (D1167).
pub(crate) fn key(policy: &Policy, semantic: api::Fingerprint) -> Result<Vec<u8>, Error> {
    let mut key = authority(policy)?;
    key.try_reserve_exact(32).map_err(|_| Error::Allocation)?;
    key.extend_from_slice(semantic.as_bytes());
    Ok(key)
}

/// The policy's part of a classification's key ([`key`]).
pub(crate) fn authority(policy: &Policy) -> Result<Vec<u8>, Error> {
    let mut authority = Vec::new();
    authority
        .try_reserve_exact(DOMAIN.len().saturating_add(12))
        .map_err(|_| Error::Allocation)?;
    authority.extend_from_slice(DOMAIN);
    authority.extend_from_slice(&policy.schema().to_le_bytes());
    authority.extend_from_slice(&policy.classifier().to_le_bytes());
    authority.extend_from_slice(&policy.compiler_abi().to_le_bytes());
    Ok(authority)
}

/// Owned canonical classification, without a current contract or node chain.
pub(crate) struct Product {
    /// The canonical bytes, while the store hasn't kept them. A product
    /// this process classified hands them to the store when it is published
    /// and replays from its parts after, so the contract's bytes are not
    /// held while its facade is generated (#2698). A product decoded from
    /// whole bytes keeps them, as it replays from them.
    canonical: std::sync::Mutex<Option<std::sync::Arc<Box<[u8]>>>>,
    /// Where the store keeps the bytes of a product read back from it. Each
    /// replay reads them from there and drops them once decoded, so a large
    /// workspace's classification, gigabytes of JSON, is never held beside
    /// the parts it decodes to (#2904), nor whole while it is decoded.
    stored: Option<Stored>,
    /// The parts a capture classified, for the API it classified: a replay
    /// of the same API shares them instead of decoding the bytes again.
    captured: Option<Captured>,
}

/// A stored product's manifest, and the directory its parts are kept in
/// (`store::parts`).
struct Stored {
    manifest: Box<[u8]>,
    parts: std::path::PathBuf,
}

impl Stored {
    /// The bytes the manifest names, read back from their parts.
    fn read(&self) -> Result<Box<[u8]>, node::Error> {
        crate::store::parts::read(&self.parts, &self.manifest)
    }

    /// The same bytes, given a run of parts at a time and never held whole.
    fn reader(&self) -> Result<crate::store::parts::Reader<'_>, node::Error> {
        crate::store::parts::Reader::open(&self.parts, &self.manifest)
    }
}

struct Captured {
    semantic: api::Fingerprint,
    seed: rawr_import_vocabulary::api::Usage,
    parts: ClassifiedParts,
    /// Each item's classification, for a later classification of a grown
    /// API to take where the item reads the same (#1618).
    items: std::sync::Arc<rawr_import_model::classify::Items>,
}

impl Product {
    pub(crate) fn capture(
        graph: &api::Graph,
        policy: &Policy,
        limits: &rawr_import_vocabulary::limits::Limits,
    ) -> Result<Self, Error> {
        Self::capture_from(graph, policy, limits, &[])
    }

    /// [`capture`](Self::capture), taking each item's classification from
    /// `earlier` where the item reads the same in `graph`.
    pub(crate) fn capture_from(
        graph: &api::Graph,
        policy: &Policy,
        limits: &rawr_import_vocabulary::limits::Limits,
        earlier: &[&rawr_import_model::classify::Items],
    ) -> Result<Self, Error> {
        let (parts, _, items) = graph.classify_items_on(
            policy,
            Authority::production(limits),
            rawr_import_model::parallel::workers(),
            earlier,
        )?;
        let seed = graph.allocation();
        let mut parts = parts;
        let canonical = parts.take_encoded().ok_or(Error::Canonical)?;
        Ok(Self {
            canonical: std::sync::Mutex::new(Some(std::sync::Arc::new(canonical))),
            stored: None,
            captured: Some(Captured {
                semantic: graph.semantic_fingerprint(),
                seed,
                parts,
                items: std::sync::Arc::new(items),
            }),
        })
    }

    /// A fresh classification of `graph`, in place of a stored one made
    /// against `input`, which `graph` or `policy` differs in: a kept result
    /// that no longer matches its inputs is a miss, never a failure, and
    /// says which input differed under `RAWR_VERBOSE` (D1167.1).
    pub(crate) fn stale(
        input: Differing,
        graph: &api::Graph,
        policy: &Policy,
        limits: &rawr_import_vocabulary::limits::Limits,
        earlier: &[&rawr_import_model::classify::Items],
    ) -> Result<Self, Error> {
        if crate::progress::verbose() {
            crate::progress::say(&format!(
                "rawr-import: the stored classification missed: it was made against another \
                 {input}; classifying afresh"
            ));
        }
        Self::capture_from(graph, policy, limits, earlier)
    }

    /// Each item's classification, for a product this process classified.
    pub(crate) fn items(&self) -> Option<&std::sync::Arc<rawr_import_model::classify::Items>> {
        self.captured.as_ref().map(|captured| &captured.items)
    }

    pub(crate) fn replay(
        &self,
        graph: &api::Graph,
        policy: &Policy,
    ) -> Result<ClassifiedParts, Error> {
        match &self.captured {
            Some(captured) if captured.semantic == graph.semantic_fingerprint() => {
                captured.parts.share(captured.seed, graph.allocation())
            }
            _ => {
                let held = self
                    .canonical
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                match (held, &self.stored) {
                    (Some(bytes), _) => ClassifiedParts::decode(&bytes, graph, policy),
                    // The store's parts are decoded as they are read, a
                    // run at a time. A part that is gone or altered makes
                    // the entry one to classify afresh, as Cargo rebuilds
                    // what was deleted from its target.
                    (None, Some(stored)) => {
                        let reader = stored
                            .reader()
                            .map_err(|_| Error::Stale(Differing::Encoding))?;
                        ClassifiedParts::decode_from(reader, graph, policy)
                    }
                    (None, None) => Err(Error::Canonical),
                }
            }
        }
    }

    /// The canonical bytes: those the product holds, or those the store
    /// keeps for it, read back for this caller alone. `None` once a
    /// captured product handed its bytes to the store.
    fn bytes(&self) -> Result<Option<std::sync::Arc<Box<[u8]>>>, node::Error> {
        let held = self
            .canonical
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        match (held, &self.stored) {
            (Some(held), _) => Ok(Some(held)),
            (None, Some(stored)) => Ok(Some(std::sync::Arc::new(stored.read()?))),
            (None, None) => Ok(None),
        }
    }
}

impl node::Value for Product {
    const KIND: node::Kind = node::Kind::Generic;
    // The codec with the policy the action key carries, so an entry an older
    // classifier wrote has another schema and the store evicts it (#630).
    const SCHEMA: u32 = {
        let contract = rawr_import_model::classify::contract_versions();
        node::reader_schema(
            4,
            &[
                contract[0],
                contract[1],
                rawr_import_model::classify::COMPILER_ABI,
            ],
        )
    };
    // The classification is its API's and its policy's alone (#1766).
    const CONTEXTUAL: bool = false;
    const PARTS: bool = true;

    fn encode(&self) -> Result<Box<[u8]>, node::Error> {
        let bytes = self.bytes()?.ok_or(node::Error::Codec(
            "a published generic contract keeps no bytes",
        ))?;
        if bytes.is_empty() {
            return Err(node::Error::Codec("cached generic contract is empty"));
        }
        Ok(bytes.as_ref().clone())
    }

    fn into_encoded(self) -> Result<Box<[u8]>, node::Error> {
        self.encode()
    }

    // The store cuts the product's own encoding into parts, so the
    // classification of a large graph is never held twice (#2698).
    fn into_payload(self) -> Result<crate::store::Payload, node::Error> {
        self.payload()
    }

    // A captured product's bytes go to the store, which drops them once
    // its parts are kept; its parts replay it after.
    fn payload(&self) -> Result<crate::store::Payload, node::Error> {
        // A product read from the store is published again as its manifest.
        if let Some(stored) = &self.stored {
            return Ok(crate::store::Payload::Manifest(stored.manifest.clone()));
        }
        let mut canonical = self
            .canonical
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let bytes = match &*canonical {
            Some(bytes) if self.captured.is_none() => std::sync::Arc::clone(bytes),
            Some(_) => canonical.take().ok_or(node::Error::Codec(
                "a published generic contract keeps no bytes",
            ))?,
            None => {
                return Err(node::Error::Codec(
                    "a published generic contract keeps no bytes",
                ));
            }
        };
        if bytes.is_empty() {
            return Err(node::Error::Codec("cached generic contract is empty"));
        }
        Ok(crate::store::Payload::Shared(bytes))
    }

    fn decode(bytes: &[u8]) -> Result<Self, node::Error> {
        Self::decode_owned(bytes.into())
    }

    // The store's bytes are the buffer the product keeps, never copied.
    fn decode_owned(bytes: Box<[u8]>) -> Result<Self, node::Error> {
        if bytes.is_empty() {
            return Err(node::Error::Codec("cached generic contract is empty"));
        }
        Ok(Self {
            canonical: std::sync::Mutex::new(Some(std::sync::Arc::new(bytes))),
            stored: None,
            captured: None,
        })
    }

    /// The manifest is checked here; its parts are read at each replay.
    fn decode_parts(manifest: Box<[u8]>, parts: &std::path::Path) -> Result<Self, node::Error> {
        if crate::store::parts::check(&manifest)? == 0 {
            return Err(node::Error::Codec("cached generic contract is empty"));
        }
        Ok(Self {
            canonical: std::sync::Mutex::new(None),
            stored: Some(Stored {
                manifest,
                parts: parts.to_path_buf(),
            }),
            captured: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use crate::node::Value as _;
    use sha2::Digest as _;

    use super::{Authority, ClassifiedParts, Policy, Product};

    static TEST_ID: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn generic_facade_batch_reuses_owned_outputs_and_returns_current_receipts() {
        let root = std::env::temp_dir().join(format!(
            "rawr-generic-facade-batch-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let project = root.join("project");
        let cargo_home = root.join("cargo-home");
        fs::create_dir(&project).unwrap();
        fs::create_dir(&cargo_home).unwrap();
        let cargo_home = fs::canonicalize(cargo_home).unwrap();
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let policy = Policy::standard();
        let context = crate::context::Context::capture(
            &project,
            crate::cargo::config::Environment::from_pairs([(
                "CARGO_HOME",
                cargo_home.to_str().unwrap(),
            )])
            .unwrap(),
            "generic-facade-test-target",
            &limits,
        )
        .unwrap();
        let store = context.open_store().unwrap();
        let seed_recipe = context.direct::<Product>(b"owned-api-fixture").unwrap();
        let seed = crate::node::Evaluator::new(&store, &crate::metrics::Current)
            .direct(&seed_recipe, || {
                Product::capture(
                    &rawr_import_model::test_fixture::support_outcomes(),
                    &policy,
                    &limits,
                )
                .map_err(|error| crate::node::Error::Transform(error.to_string().into_boxed_str()))
            })
            .unwrap();
        let retained = crate::node::read_set::Retention::from_validated(&seed, None).unwrap();
        let chain = crate::node::Chain::validated_retained(context, &seed, retained).unwrap();
        let counts = Arc::new(Counts::default());
        let scope = crate::metrics::Scope::transform_at(
            Arc::clone(&counts) as Arc<dyn crate::metrics::Sink>,
            1,
        )
        .unwrap();
        let (cold, cold_facade) = crate::api::fresh::Fresh::fixture(
            rawr_import_model::test_fixture::support_outcomes(),
            Some(chain.clone()),
        )
        .classify_with_facade(&policy, &limits)
        .unwrap();
        let (warm, warm_facade) = crate::api::fresh::Fresh::fixture(
            rawr_import_model::test_fixture::support_outcomes(),
            Some(chain),
        )
        .classify_with_facade(&policy, &limits)
        .unwrap();
        assert_eq!(
            cold.value().value().fingerprint(),
            warm.value().value().fingerprint()
        );
        assert_eq!(cold_facade.bytes(), warm_facade.bytes());
        assert!(
            warm_facade.node_chain().parent().read_set().len()
                > warm.value().chain().parent().read_set().len()
        );
        drop(scope);
        assert_eq!(counts.misses.load(Ordering::Relaxed), 1);
        assert_eq!(counts.hits.load(Ordering::Relaxed), 1);
        fs::remove_dir_all(root).unwrap();
    }

    /// An API rebuilt from a newer generation of the entries it was read
    /// from means something else under the same API node: its
    /// classification is another key's, and a stale entry under its own key
    /// is classified afresh and written over, never an error (D1167).
    #[test]
    fn a_rebuilt_api_misses_the_older_classification_and_a_stale_entry_is_classified_afresh() {
        let root = std::env::temp_dir().join(format!(
            "rawr-generic-stale-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let project = root.join("project");
        let cargo_home = root.join("cargo-home");
        fs::create_dir(&project).unwrap();
        fs::create_dir(&cargo_home).unwrap();
        let cargo_home = fs::canonicalize(cargo_home).unwrap();
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let policy = Policy::standard();
        let context = crate::context::Context::capture(
            &project,
            crate::cargo::config::Environment::from_pairs([(
                "CARGO_HOME",
                cargo_home.to_str().unwrap(),
            )])
            .unwrap(),
            "generic-stale-test-target",
            &limits,
        )
        .unwrap();
        let store = context.open_store().unwrap();
        let api_recipe = context.direct::<Product>(b"one-api-node").unwrap();
        let api = crate::node::Evaluator::new(&store, &crate::metrics::Current)
            .direct(&api_recipe, || {
                Product::capture(
                    &rawr_import_model::test_fixture::support_outcomes(),
                    &policy,
                    &limits,
                )
                .map_err(|error| crate::node::Error::Transform(error.to_string().into_boxed_str()))
            })
            .unwrap();
        let chain = crate::node::Chain::validated(context, &api);
        let older = rawr_import_model::test_fixture::support_outcomes;
        let newer = rawr_import_model::test_fixture::graph;
        assert_ne!(
            older().semantic_fingerprint(),
            newer().semantic_fingerprint()
        );
        let classify = |graph: rawr_import_model::api::Graph| {
            crate::api::fresh::Fresh::fixture(graph, Some(chain.clone()))
                .classify_evaluated(&policy, &limits)
                .unwrap()
                .value()
                .value()
                .fingerprint()
        };
        let expected = |graph: rawr_import_model::api::Graph| {
            graph.classify(&policy, &limits).unwrap().fingerprint()
        };
        let counts = Arc::new(Counts::default());
        let scope = crate::metrics::Scope::transform_at(
            Arc::clone(&counts) as Arc<dyn crate::metrics::Sink>,
            1,
        )
        .unwrap();

        assert_eq!(classify(older()), expected(older()));
        assert_eq!(classify(newer()), expected(newer()));
        assert_eq!(classify(older()), expected(older()));
        assert_eq!(counts.misses.load(Ordering::Relaxed), 2);
        assert_eq!(counts.hits.load(Ordering::Relaxed), 1);

        // The older API's classification, under the newer one's key.
        chain
            .overwrite_artifact(
                &super::key(&policy, newer().semantic_fingerprint()).unwrap(),
                Product::capture(&older(), &policy, &limits).unwrap(),
            )
            .unwrap();
        assert_eq!(classify(newer()), expected(newer()));
        // The fresh classification was written over the stale entry.
        let kept = chain
            .direct_artifact::<Product>(
                &super::key(&policy, newer().semantic_fingerprint()).unwrap(),
                || panic!("the fresh classification is kept"),
            )
            .unwrap();
        assert!(kept.value().replay(&newer(), &policy).is_ok());
        drop(scope);
        assert_eq!(counts.misses.load(Ordering::Relaxed), 2);
        assert_eq!(counts.hits.load(Ordering::Relaxed), 3);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn captured_graph_roundtrips_owned_classification_without_current_publication() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let policy = Policy::standard();
        let captured = rawr_import_model::test_fixture::captured_support_outcomes();
        let extracted = rawr_import_model::test_fixture::support_outcomes();
        let captured_product = Product::capture(&captured, &policy, &limits).unwrap();
        let current_product = Product::capture(&extracted, &policy, &limits).unwrap();
        assert_eq!(
            captured_product.encode().unwrap(),
            current_product.encode().unwrap()
        );
        let parts = captured_product.replay(&captured, &policy).unwrap();
        let owned_facade =
            rawr_import_model::surface::facade::Plan::encode_parts(&captured, &parts).unwrap();
        let current = extracted.classify(&policy, &limits).unwrap();
        assert_eq!(parts.fingerprint(), current.fingerprint());
        assert_eq!(
            owned_facade,
            rawr_import_model::surface::facade::Plan::encode(&current).unwrap()
        );
        // The captured branch only returns ClassifiedParts and facade bytes;
        // no input proof is supplied and no current contract/Chain is created.
    }

    #[test]
    #[should_panic(expected = "the pipeline pairs them with that graph alone")]
    fn classified_parts_seal_no_contract_with_another_graph() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let policy = Policy::standard();
        let graph = rawr_import_model::test_fixture::support_outcomes();
        let product = Product::capture(&graph, &policy, &limits).expect("classify owned graph");
        let parts = product
            .replay(&graph, &policy)
            .expect("replay owned classification");
        let _ = parts.into_contract(rawr_import_model::test_fixture::graph());
    }

    #[test]
    fn owned_classification_parts_generate_the_same_facade_before_contract_publication() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let policy = Policy::standard();
        let graph = rawr_import_model::test_fixture::support_outcomes();
        let product = Product::capture(&graph, &policy, &limits).expect("classify owned graph");
        let parts = product
            .replay(&graph, &policy)
            .expect("replay owned classification");
        let staged_bytes = rawr_import_model::surface::facade::Plan::encode_parts(&graph, &parts)
            .expect("generate facade without a current contract");
        let contract = parts.into_contract(graph);
        let current_bytes = rawr_import_model::surface::facade::Plan::encode(&contract)
            .expect("generate facade from the public contract");
        assert_eq!(staged_bytes, current_bytes);
    }

    #[derive(Default)]
    struct Counts {
        hits: AtomicUsize,
        misses: AtomicUsize,
        published: AtomicUsize,
    }

    impl crate::metrics::Sink for Counts {
        fn node(&self, kind: crate::metrics::NodeKind, event: crate::metrics::NodeEvent) {
            if kind != crate::metrics::NodeKind::Generic {
                return;
            }
            match event {
                crate::metrics::NodeEvent::ValidatedHit => &self.hits,
                crate::metrics::NodeEvent::ExecutedMiss => &self.misses,
                crate::metrics::NodeEvent::Published => &self.published,
                crate::metrics::NodeEvent::RejectedHit => return,
            }
            .fetch_add(1, Ordering::Relaxed);
        }

        fn process(&self, _kind: crate::metrics::ProcessKind) {}
        fn milestone(&self, _milestone: crate::metrics::Milestone, _observed_ns: Option<u64>) {}
        fn runner_owned(&self, _owned: &crate::metrics::runner::Owned) {}
        fn scope_opened(&self) {}
        fn scope_joined(&self) {}
    }

    #[test]
    fn generic_product_replays_the_exact_contract_and_rejects_truncated_bytes() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let policy = Policy::standard();
        let graph = rawr_import_model::test_fixture::support_outcomes();
        let (parts, _) = graph
            .classify_parts(&policy, Authority::production(&limits))
            .expect("the source classification completes");
        let expected = Box::<[u8]>::from(parts.encoded().expect("a fresh encoding"));
        let product = Product {
            canonical: std::sync::Mutex::new(Some(std::sync::Arc::new(expected.clone()))),
            stored: None,
            captured: None,
        };
        let bytes = product.encode().expect("the generic product encodes");
        let decoded = Product::decode(&bytes).expect("the generic product decodes");
        let replayed = ClassifiedParts::decode(&decoded.encode().unwrap(), &graph, &policy)
            .expect("the generic product replays");
        let contract = replayed.into_contract(graph);
        let expected_fingerprint: [u8; 32] = sha2::Sha256::digest(expected).into();
        assert_eq!(contract.fingerprint().as_bytes(), &expected_fingerprint);

        let graph = rawr_import_model::test_fixture::support_outcomes();
        let truncated = std::sync::Arc::<[u8]>::from(&bytes[..bytes.len() - 1]);
        assert!(ClassifiedParts::decode(&truncated, &graph, &policy).is_err());
    }

    /// A replay of the API a capture classified shares the captured parts,
    /// which are the ones the stored bytes decode to.
    #[test]
    fn a_captured_product_replays_its_own_parts() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let policy = Policy::standard();
        let graph = rawr_import_model::test_fixture::support_outcomes();
        let product = Product::capture(&graph, &policy, &limits).expect("classify the graph");
        let shared = product.replay(&graph, &policy).expect("replay the capture");
        let decoded = Product::decode(&product.encode().expect("encode the product"))
            .expect("decode the product")
            .replay(&graph, &policy)
            .expect("replay the stored bytes");
        // The parts keep no encoding beside them: the product holds the
        // one it stores.
        assert!(shared.encoded().is_none() && decoded.encoded().is_none());
        assert!(product
            .captured
            .as_ref()
            .expect("captured")
            .parts
            .encoded()
            .is_none());
        assert_eq!(shared.canonical_len(), product.encode().unwrap().len());
        assert_eq!(shared.canonical_len(), decoded.canonical_len());
        assert_eq!(shared.fingerprint(), decoded.fingerprint());
        assert_eq!(shared.allocation(), decoded.allocation());
    }

    /// A product read back from the store holds its manifest, never the
    /// bytes its parts make: each replay reads them and drops them, and the
    /// product is published again as its manifest.
    #[test]
    fn a_stored_product_replays_from_its_parts_and_holds_no_bytes() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let policy = Policy::standard();
        let graph = rawr_import_model::test_fixture::support_outcomes();
        let captured = Product::capture(&graph, &policy, &limits).expect("classify the graph");
        let bytes = captured.encode().expect("encode the product");
        let parts = std::env::temp_dir().join(format!(
            "rawr-generic-stored-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let manifest = crate::store::parts::write(&parts, &bytes).expect("the parts are kept");
        let stored = Product::decode_parts(manifest.clone(), &parts).expect("the manifest decodes");
        let held = |product: &Product| product.canonical.lock().expect("unpoisoned").is_some();
        assert!(!held(&stored));
        let first = stored.replay(&graph, &policy).expect("replay the parts");
        let second = stored.replay(&graph, &policy).expect("replay them again");
        assert!(!held(&stored));
        let whole = Product::decode(&bytes)
            .expect("decode the product")
            .replay(&graph, &policy)
            .expect("replay the whole bytes");
        assert_eq!(first.fingerprint(), whole.fingerprint());
        assert_eq!(second.fingerprint(), whole.fingerprint());
        assert_eq!(stored.encode().expect("the parts read back"), bytes);
        let crate::store::Payload::Manifest(again) = stored.payload().expect("a payload") else {
            panic!("a stored product is published as its manifest");
        };
        assert_eq!(again, manifest);
        // A part gone since the lookup is a stale entry, classified afresh.
        fs::remove_dir_all(&parts).expect("the parts retire");
        assert!(matches!(
            stored.replay(&graph, &policy),
            Err(rawr_import_model::classify::Error::Stale(_))
        ));
    }

    /// A stored product decoded as its parts are read is the one its whole
    /// bytes decode to, in runs of any length, and bytes that are altered,
    /// cut short, grown, followed by more, or gone are a stale entry.
    #[test]
    fn a_stored_product_decoded_as_it_is_read_is_the_one_its_whole_bytes_decode_to() {
        use std::os::unix::fs::PermissionsExt as _;
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let policy = Policy::standard();
        let graph = rawr_import_model::test_fixture::support_outcomes();
        let captured = Product::capture(&graph, &policy, &limits).expect("classify the graph");
        let bytes = captured.encode().expect("encode the product");
        let whole = ClassifiedParts::decode(&bytes, &graph, &policy).expect("decode the bytes");
        let parts = std::env::temp_dir().join(format!(
            "rawr-generic-read-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let stored = |bytes: &[u8]| {
            let manifest = crate::store::parts::write(&parts, bytes).expect("the parts are kept");
            Product::decode_parts(manifest, &parts).expect("the manifest decodes")
        };
        let product = stored(&bytes);
        let same = |read: &ClassifiedParts| {
            read.fingerprint() == whole.fingerprint()
                && read.canonical_len() == whole.canonical_len()
                && read.allocation() == whole.allocation()
        };
        assert!(same(&product.replay(&graph, &policy).expect("replay")));
        // One part to a run, so the decoding crosses each part's end.
        let reader = product.stored.as_ref().expect("stored").reader().unwrap();
        let read = ClassifiedParts::decode_from(reader.in_runs_of(1), &graph, &policy);
        assert!(same(&read.expect("decode a part at a time")));

        let stale = |product: &Product| {
            matches!(
                product.replay(&graph, &policy),
                Err(rawr_import_model::classify::Error::Stale(
                    super::Differing::Encoding
                ))
            )
        };
        assert!(stale(&stored(&bytes[..bytes.len() - 1])));
        assert!(stale(&stored(&[&bytes[..], b"{}"].concat())));
        let victim = fs::read_dir(&parts)
            .expect("list the parts")
            .map(|entry| entry.expect("an entry").path())
            .filter_map(|path| Some((fs::read(&path).ok()?, path)))
            // The bytes cut short begin with a part of their own when the
            // whole is one part.
            .filter(|(part, _)| bytes.starts_with(part))
            .max_by_key(|(part, _)| part.len())
            .map(|(_, path)| path)
            .expect("the first part");
        let original = fs::read(&victim).expect("read the part");
        fs::set_permissions(&victim, fs::Permissions::from_mode(0o644)).expect("unfreeze");
        let mut flipped = original.clone();
        flipped[0] ^= 1;
        let grown = [&original[..], b" "].concat();
        for altered in [&flipped[..], &original[..original.len() - 1], &grown[..]] {
            fs::write(&victim, altered).expect("alter the part");
            assert!(stale(&product));
        }
        fs::write(&victim, &original).expect("restore the part");
        assert!(same(&product.replay(&graph, &policy).expect("replay")));
        fs::remove_file(&victim).expect("retire the part");
        assert!(stale(&product));
        let _ = fs::remove_dir_all(&parts);
    }

    /// The store writes support edges by the span of the item that required
    /// them, so the edges of one provenance sit together, as the edges a
    /// round adds sit beside their neighbours in the file, and a read puts
    /// them back in the graph's order.
    #[test]
    fn a_stored_classification_writes_support_in_source_order_and_reads_it_in_graph_order() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let policy = Policy::standard();
        let graph = rawr_import_model::test_fixture::interleaved_support_outcomes();
        let product = Product::capture(&graph, &policy, &limits).expect("classify the graph");
        let stored: serde_json::Value =
            serde_json::from_slice(&product.encode().unwrap()).expect("the stored bytes are JSON");
        let provenances = stored["support"]
            .as_array()
            .expect("support is a sequence")
            .iter()
            .map(|edge| {
                let (_, edge) = edge
                    .as_object()
                    .and_then(|edge| edge.iter().next())
                    .expect("an edge is its outcome");
                edge["provenance"].clone()
            })
            .collect::<Vec<_>>();
        assert_eq!(provenances.len(), 3);
        assert_eq!(
            provenances
                .windows(2)
                .filter(|pair| pair[0] != pair[1])
                .count(),
            1,
            "each provenance's edges are adjacent"
        );
        let captured = &product.captured.as_ref().expect("captured").parts;
        let decoded = ClassifiedParts::decode(&product.encode().unwrap(), &graph, &policy)
            .expect("the stored bytes replay");
        assert_eq!(decoded.support_ledger(), captured.support_ledger());
        assert_eq!(decoded.definition_plans(), captured.definition_plans());
        assert_eq!(decoded.outcome_records(), captured.outcome_records());
    }

    #[test]
    fn identical_generic_contract_validates_from_the_shared_node_without_reclassification() {
        let root = std::env::temp_dir().join(format!(
            "rawr-generic-node-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("the generic fixture root creates");
        let project = root.join("project");
        let cargo_home = root.join("cargo-home");
        fs::create_dir(&project).expect("the generic fixture project creates");
        fs::create_dir(&cargo_home).expect("the generic fixture Cargo home creates");
        let cargo_home =
            fs::canonicalize(cargo_home).expect("the generic fixture Cargo home canonicalizes");
        let environment = crate::cargo::config::Environment::from_pairs([(
            "CARGO_HOME",
            cargo_home
                .to_str()
                .expect("the generic fixture Cargo home is Unicode"),
        )])
        .expect("the generic fixture environment seals");
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let context =
            crate::context::Context::capture(&project, environment, "generic-test-target", &limits)
                .expect("the generic fixture context seals");
        let parent =
            crate::node::Chain::fixture(context).expect("the generic fixture parent validates");
        let counts = Arc::new(Counts::default());
        let scope = crate::metrics::Scope::transform_at(
            Arc::clone(&counts) as Arc<dyn crate::metrics::Sink>,
            1,
        )
        .expect("the generic fixture metric scope opens");

        let first = crate::api::fresh::Fresh::fixture(
            rawr_import_model::test_fixture::support_outcomes(),
            Some(parent.clone()),
        )
        .classify_evaluated(&Policy::standard(), &limits)
        .expect("the first generic node publishes");
        let expected = first.value().value().fingerprint();
        drop(first);
        let second = crate::api::fresh::Fresh::fixture(
            rawr_import_model::test_fixture::support_outcomes(),
            Some(parent),
        )
        .classify_evaluated(&Policy::standard(), &limits)
        .expect("the second generic node replays");
        assert_eq!(second.value().value().fingerprint(), expected);
        drop(second);
        drop(scope);

        assert_eq!(counts.misses.load(Ordering::Relaxed), 1);
        assert_eq!(counts.published.load(Ordering::Relaxed), 1);
        assert_eq!(counts.hits.load(Ordering::Relaxed), 1);
        fs::remove_dir_all(root).expect("the generic fixture retires");
    }

    #[test]
    fn canonical_edge_order_may_revisit_a_support_provenance() {
        let root = std::env::temp_dir().join(format!(
            "rawr-generic-interleaved-node-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("the interleaved fixture root creates");
        let project = root.join("project");
        let cargo_home = root.join("cargo-home");
        fs::create_dir(&project).expect("the interleaved fixture project creates");
        fs::create_dir(&cargo_home).expect("the interleaved fixture Cargo home creates");
        let cargo_home =
            fs::canonicalize(cargo_home).expect("the interleaved fixture Cargo home canonicalizes");
        let environment = crate::cargo::config::Environment::from_pairs([(
            "CARGO_HOME",
            cargo_home
                .to_str()
                .expect("the interleaved fixture Cargo home is Unicode"),
        )])
        .expect("the interleaved fixture environment seals");
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let context = crate::context::Context::capture(
            &project,
            environment,
            "interleaved-generic-test-target",
            &limits,
        )
        .expect("the interleaved fixture context seals");
        let parent =
            crate::node::Chain::fixture(context).expect("the interleaved parent validates");
        let graph = rawr_import_model::test_fixture::interleaved_support_outcomes();
        let provenances = graph
            .support()
            .map(|outcome| outcome.provenance().clone())
            .collect::<Vec<_>>();
        assert_eq!(provenances.len(), 3);
        assert_eq!(provenances[0], provenances[2]);
        assert_ne!(provenances[0], provenances[1]);

        crate::api::fresh::Fresh::fixture(graph, Some(parent))
            .classify_evaluated(&Policy::standard(), &limits)
            .expect("canonical interleaved support replays through the generic node");
        fs::remove_dir_all(root).expect("the interleaved fixture retires");
    }
}
