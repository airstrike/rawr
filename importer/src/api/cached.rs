//! Capability-free stored API graph replay.

// The API's store lives behind the driver: a build without it reads no
// API entries.
#![cfg(feature = "rustc-driver")]

use std::path::{Path, PathBuf};

use crate::cargo::resolution::BuildProduct;
use crate::node::{self, Parent};
use crate::{context::Context, metrics};

use super::retained::Basis;
use rawr_import_model::api::{Graph, StoredGraph, CANONICALIZER_VERSION};

/// One canonical captured API graph without a current input-proof capability.
///
/// The store keeps it as content-defined parts (`store::parts`); the graph
/// bytes are read back from the parts only when a consumer replays them.
pub(crate) struct Product {
    form: Form,
}

enum Form {
    /// Captured by this run, or decoded from its bytes.
    Captured { stored: StoredGraph },
    /// Read from the store: the manifest of the parts and where they are kept.
    Manifest { manifest: Box<[u8]>, parts: PathBuf },
    /// The parts a manifest names, read back for replay.
    Resolved {
        stored: StoredGraph,
        manifest: Box<[u8]>,
    },
}

/// Look up or capture the API under its Cargo build product and request
/// authority. The build product's parents carry the unit graph it built.
pub(crate) fn evaluate(
    context: &Context,
    request: &[u8; 32],
    policy: &[u8; 32],
    build: &node::Validated<BuildProduct>,
    sink: &dyn metrics::Sink,
    materialize: impl FnOnce(Basis<'_>) -> crate::Result<Graph>,
) -> Result<(node::Validated<Product>, Graph), node::Error> {
    let parents = [Parent::validated(build)];
    evaluate_with_parents(context, request, policy, &parents, sink, materialize)
}

/// Look up the API before materializing extraction, under the complete current
/// resolution owner rather than separately restored legacy Cargo products.
pub(crate) fn evaluate_owner(
    context: &Context,
    request: &[u8; 32],
    policy: &[u8; 32],
    owner: &node::Validated<crate::cargo::resolution::owner::Product>,
    retention: &node::read_set::Retention,
    sink: &dyn metrics::Sink,
    materialize: impl FnOnce(Basis<'_>) -> crate::Result<Graph>,
) -> Result<(node::Validated<Product>, Graph), node::Error> {
    let recipe = recipe(context, request, policy, &[Parent::validated(owner)])?;
    let mut materialize = Some(materialize);
    let mut current = None;
    let product = node::Evaluator::new(&context.open_store()?, sink).staged_direct(
        &recipe,
        retention,
        || capture(&mut materialize, &mut current),
    )?;
    let graph = current_graph(&mut materialize, current, product.value())?;
    Ok((product, graph))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn retain_owner<O>(
    context: &Context,
    request: &[u8; 32],
    policy: &[u8; 32],
    owner: node::Validated<crate::cargo::resolution::owner::Product>,
    retention: &node::read_set::Retention,
    memo: impl FnOnce() -> Option<[u8; 32]>,
    materialize: impl FnOnce(Basis<'_>) -> crate::Result<Graph> + Send + 'static,
    finish: impl FnOnce(
        node::Validated<crate::cargo::resolution::owner::Product>,
        node::staging::Owned<Product>,
        node::read_set::Retention,
        super::retained::Lazy,
    ) -> Result<O, node::Error>,
) -> Result<O, node::Error> {
    let parent = Parent::validated(&owner);
    retain_under(
        context,
        request,
        policy,
        parent,
        retention,
        memo,
        materialize,
        |product, retained, graph| finish(owner, product, retained, graph),
    )
}

/// Retain the API under one validated `parent`, as `retain_owner` does under
/// a resolution owner; shared bindings retain it under the toolchain's
/// attestation (`crate::bindings`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn retain_under<O>(
    context: &Context,
    request: &[u8; 32],
    policy: &[u8; 32],
    parent: Parent,
    retention: &node::read_set::Retention,
    memo: impl FnOnce() -> Option<[u8; 32]>,
    materialize: impl FnOnce(Basis<'_>) -> crate::Result<Graph> + Send + 'static,
    finish: impl FnOnce(
        node::staging::Owned<Product>,
        node::read_set::Retention,
        super::retained::Lazy,
    ) -> Result<O, node::Error>,
) -> Result<O, node::Error> {
    use node::staging::{Outcome, Owned, Recipe};
    let direct = recipe(context, request, policy, &[parent])?;
    let store = context.open_store()?;
    let evaluator = node::Evaluator::new(&store, &metrics::Current);
    let recipe = Recipe::from_current_direct(direct);
    let mut materialize = Some(materialize);
    let mut current = None;
    match recipe.lookup_owned(&evaluator)? {
        Outcome::Hit(Owned::Current(product)) => {
            // A current hit defers its graph rebuild to the consumer that needs it.
            let retained = retention.extend_current(&product)?;
            let materialize = materialize
                .take()
                .ok_or(node::Error::Codec("API capture was already consumed"))?;
            let graph = super::retained::Lazy::Pending(Box::new(materialize));
            finish(Owned::Current(product), retained, graph)
        }
        outcome => {
            // Only an API that is not current reads what its memo is keyed by.
            let memo = match &outcome {
                Outcome::Miss(_) => memo(),
                Outcome::Hit(_) => None,
            };
            store.with_staged_batch(retention, &metrics::Current, |batch| {
                // Inputs whose content is remembered stage that content;
                // its graph is rebuilt only for a consumer that needs it.
                let remembered = memo.and_then(|key| super::memo::load(context, &key));
                let product = match (outcome, remembered) {
                    (Outcome::Hit(value), _) => batch.carry_owned(value)?,
                    (Outcome::Miss(miss), Some(remembered)) => {
                        let staged = recipe.resume(batch, miss, || Ok(remembered))?;
                        let materialize = materialize
                            .take()
                            .ok_or(node::Error::Codec("API capture was already consumed"))?;
                        let graph = super::retained::Lazy::Pending(Box::new(materialize));
                        return finish(
                            Owned::Staged(staged),
                            batch.retention().try_clone()?,
                            graph,
                        );
                    }
                    (Outcome::Miss(miss), None) => {
                        let staged = recipe
                            .resume(batch, miss, || capture(&mut materialize, &mut current))?;
                        if let Some(key) = memo {
                            super::memo::remember(context, &key, staged.content().digest());
                        }
                        Owned::Staged(staged)
                    }
                };
                let graph = current_graph(&mut materialize, current, product.value())?;
                let graph = super::retained::Lazy::Ready(graph);
                finish(product, batch.retention().try_clone()?, graph)
            })
        }
    }
}

fn evaluate_with_parents(
    context: &Context,
    request: &[u8; 32],
    policy: &[u8; 32],
    parents: &[Parent],
    sink: &dyn metrics::Sink,
    materialize: impl FnOnce(Basis<'_>) -> crate::Result<Graph>,
) -> Result<(node::Validated<Product>, Graph), node::Error> {
    let recipe = recipe(context, request, policy, parents)?;
    let mut materialize = Some(materialize);
    let mut current = None;
    let product = node::Evaluator::new(&context.open_store()?, sink)
        .direct(&recipe, || capture(&mut materialize, &mut current))?;
    let graph = current_graph(&mut materialize, current, product.value())?;
    Ok((product, graph))
}

// Consume the already authenticated capture once, on either path. A miss keeps
// its exact graph while moving only the semantic storage into the node value.
fn capture<F>(
    materialize: &mut Option<F>,
    current: &mut Option<Graph>,
) -> Result<Product, node::Error>
where
    F: FnOnce(Basis<'_>) -> crate::Result<Graph>,
{
    let materialize = materialize
        .take()
        .ok_or(node::Error::Codec("API capture was already consumed"))?;
    let mut graph = materialize(Basis::Sidecars)?;
    let stored = graph.take_stored()?;
    *current = Some(graph);
    Ok(Product {
        form: Form::Captured { stored },
    })
}

fn current_graph<F>(
    materialize: &mut Option<F>,
    current: Option<Graph>,
    product: &Product,
) -> Result<Graph, node::Error>
where
    F: FnOnce(Basis<'_>) -> crate::Result<Graph>,
{
    match current {
        Some(graph) => Ok(graph),
        None => {
            let resolved = product.resolve()?;
            let mut graph = materialize
                .take()
                .ok_or(node::Error::Codec("API capture was already consumed"))?(
                Basis::Stored(resolved.as_ref().unwrap_or(product)),
            )?;
            // The parts read back are the graph's alone from here, and
            // their selected ledger is decoded.
            drop(resolved);
            graph.release_stored_rest();
            Ok(graph)
        }
    }
}

fn recipe(
    context: &Context,
    request: &[u8; 32],
    policy: &[u8; 32],
    parents: &[Parent],
) -> Result<node::Direct<Product>, node::Error> {
    let mut authority = Vec::new();
    authority
        .try_reserve_exact(32 + request.len() + policy.len() + 8)
        .map_err(|_| node::Error::Allocation)?;
    authority.extend_from_slice(b"rawr.api.captured/v5");
    authority.extend_from_slice(&CANONICALIZER_VERSION.to_le_bytes());
    authority.extend_from_slice(&crate::extract::protocol::SCHEMA.to_le_bytes());
    authority.extend_from_slice(request);
    authority.extend_from_slice(policy);
    context.direct_with_parents::<Product>(&authority, parents)
}

impl Product {
    #[cfg(test)]
    pub(crate) fn capture(mut graph: Graph) -> crate::Result<Self> {
        Ok(Self {
            form: Form::Captured {
                stored: graph.take_stored()?,
            },
        })
    }

    /// A product read from the store, with its graph bytes read back from its
    /// parts; `None` when this product already holds them.
    pub(crate) fn resolve(&self) -> Result<Option<Self>, node::Error> {
        let Form::Manifest { manifest, parts } = &self.form else {
            return Ok(None);
        };
        let bytes = crate::store::parts::read(parts, manifest)?;
        Ok(Some(Self {
            form: Form::Resolved {
                stored: graph_bytes(bytes)?,
                manifest: manifest.clone(),
            },
        }))
    }

    fn stored(&self) -> Result<&StoredGraph, node::Error> {
        match &self.form {
            Form::Captured { stored } | Form::Resolved { stored, .. } => Ok(stored),
            Form::Manifest { .. } => Err(node::Error::Codec("API parts were not read back")),
        }
    }

    pub(crate) fn replay(
        &self,
        context: &rawr_import_model::api::Context,
        invocations: Vec<rawr_import_model::api::Invocation>,
        _limits: &rawr_import_vocabulary::limits::Limits,
        allocation: &mut crate::extract::Allocation,
    ) -> crate::Result<Graph> {
        let stored = self.stored().map_err(|source| crate::Error::Node {
            operation: "replay stored API",
            source: Box::new(source),
        })?;
        allocation.admit_decode()?;
        let home = crate::store::api_home();
        allocation.lend(|account| {
            Graph::replay(
                stored,
                context,
                invocations,
                &home,
                account,
                super::stored::read,
            )
        })
    }
}

impl node::Value for Product {
    const KIND: node::Kind = node::Kind::Api;
    const SCHEMA: u32 = super::schema::SCHEMA;
    const PARTS: bool = true;

    /// The graph's bytes: the header, the semantic canonical, the selected
    /// ledger.
    fn encode(&self) -> Result<Box<[u8]>, node::Error> {
        match &self.form {
            Form::Captured { stored } | Form::Resolved { stored, .. } => Ok(stored
                .encode()
                .map_err(|_| node::Error::Allocation)?
                .into_owned()
                .into_boxed_slice()),
            Form::Manifest { .. } => Err(node::Error::Codec("API parts were not read back")),
        }
    }

    /// A captured graph laid out contiguously hands its buffer over.
    fn into_encoded(self) -> Result<Box<[u8]>, node::Error> {
        let Form::Captured { stored } = self.form else {
            return self.encode();
        };
        stored.into_encoded().map_err(|_| node::Error::Allocation)
    }

    /// A value read from the store is published again as its manifest.
    fn into_payload(self) -> Result<crate::store::Payload, node::Error> {
        match self.form {
            Form::Manifest { manifest, .. } | Form::Resolved { manifest, .. } => {
                Ok(crate::store::Payload::Manifest(manifest))
            }
            Form::Captured { .. } => self.payload(),
        }
    }

    fn payload(&self) -> Result<crate::store::Payload, node::Error> {
        match &self.form {
            Form::Manifest { manifest, .. } | Form::Resolved { manifest, .. } => {
                Ok(crate::store::Payload::Manifest(manifest.clone()))
            }
            // The buffer the capture wrote is the one the store cuts into
            // parts: the captured graph shares it, so handing it over
            // would copy it.
            Form::Captured { stored } => match stored.shared() {
                Some(buffer) => Ok(crate::store::Payload::Shared(buffer)),
                None => self.encode().map(crate::store::Payload::Parts),
            },
        }
    }

    fn decode(bytes: &[u8]) -> Result<Self, node::Error> {
        Self::decode_owned(bytes.into())
    }

    fn decode_owned(bytes: Box<[u8]>) -> Result<Self, node::Error> {
        crate::progress::loaded();
        Ok(Self {
            form: Form::Captured {
                stored: graph_bytes(bytes)?,
            },
        })
    }

    /// The manifest is checked here; its parts are read on replay.
    fn decode_parts(manifest: Box<[u8]>, parts: &Path) -> Result<Self, node::Error> {
        crate::store::parts::check(&manifest)?;
        crate::progress::loaded();
        Ok(Self {
            form: Form::Manifest {
                manifest,
                parts: parts.to_path_buf(),
            },
        })
    }
}

/// The stored graph `bytes` hold, its parts views of them.
fn graph_bytes(bytes: Box<[u8]>) -> Result<StoredGraph, node::Error> {
    StoredGraph::decode(bytes).map_err(|error| node::Error::Codec(error.reason()))
}

#[cfg(test)]
mod tests {
    use crate::node::Value as _;

    use super::{Form, Product};
    use crate::extract::Allocation;
    use rawr_import_model::api::{Context, Graph};
    use rawr_import_vocabulary::limits::Limits;

    fn graph(context: &Context, account: &mut rawr_import_model::api::Account) -> Graph {
        Graph::seal(
            context,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            account,
        )
        .expect("the fixture graph seals")
    }

    fn parts() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("rawr-api-cached-{}", std::process::id()))
    }

    fn capture(graph: Graph) -> Product {
        Product::capture(graph).expect("the fixture product captures")
    }

    fn product() -> Product {
        let graph = graph(
            &Context::fixture(),
            &mut rawr_import_model::api::Account::new(),
        );
        capture(graph)
    }

    /// Keep `bytes` as the store does, decode its manifest and read its
    /// parts back.
    fn read(bytes: &[u8]) -> Product {
        let manifest = crate::store::parts::write(&parts(), bytes).expect("the parts are kept");
        Product::decode_parts(manifest, &parts())
            .expect("the manifest decodes")
            .resolve()
            .expect("the parts read back")
            .expect("a decoded product reads its parts")
    }

    fn replay(product: &Product, limits: &Limits) -> crate::Result<Graph> {
        product.replay(
            &Context::fixture(),
            Vec::new(),
            limits,
            &mut Allocation::new(limits),
        )
    }

    /// A stored graph that fails to read charges nothing.
    #[test]
    fn a_malformed_stored_graph_charges_nothing() {
        let limits = Limits::standard();
        for selected in [
            &br#"[[],["ab","\"#[..],
            &br#"["abc","\"#[..],
            &br#"[[],[]"#[..],
        ] {
            let product = Product {
                form: Form::Captured {
                    stored: rawr_import_model::api::StoredGraph::fixture(
                        Vec::new(),
                        selected.to_vec(),
                        rawr_import_vocabulary::api::Usage { items: 0, bytes: 0 },
                    ),
                },
            };
            let mut allocation = Allocation::new(&limits);
            product
                .replay(&Context::fixture(), Vec::new(), &limits, &mut allocation)
                .err()
                .expect("malformed input fails");
            assert_eq!(allocation.usage(), (0, 0));
            assert!(!allocation.is_refused());
        }
    }

    #[test]
    fn captured_storage_is_published_as_parts_and_read_back_as_their_manifest() {
        let product = product();
        let expected = product.encode().expect("the product encodes");
        let crate::store::Payload::Shared(payload) = product.payload().expect("it has a payload")
        else {
            panic!("a captured API is kept as parts of the buffer it was written into");
        };
        assert_eq!(**payload, *expected);
        drop(payload);
        let encoded = product.into_encoded().expect("the product hands over");
        assert_eq!(encoded, expected);
        let manifest = crate::store::parts::write(&parts(), &encoded).expect("the parts are kept");
        let decoded = Product::decode_parts(manifest.clone(), &parts()).expect("it decodes");
        assert!(matches!(decoded.form, Form::Manifest { .. }));
        let crate::store::Payload::Manifest(again) = decoded.into_payload().expect("a payload")
        else {
            panic!("a stored API is published again as its manifest");
        };
        assert_eq!(again, manifest);
    }

    /// A stored API writes each definition once, in its canonical body, and
    /// each compiler unit once, in the body's table. A replay reads the
    /// definitions back sharing one unit, and the retained graph is charged
    /// for it once.
    #[test]
    fn a_stored_api_writes_each_definition_and_each_unit_once() {
        use rawr_import_vocabulary::api::{identity, model};

        let limits = Limits::standard();
        let fixture = rawr_import_model::test_fixture::captured_support_outcomes();
        let unit = fixture
            .definitions()
            .next()
            .unwrap()
            .id()
            .shared_unit()
            .clone();
        let module = |hash: &str, name: &str, at: u32| {
            model::Definition::new(
                identity::Definition::new(unit.clone(), hash.into(), identity::Namespace::Type),
                Box::from([Box::<str>::from(name)]),
                model::Owner::Free,
                model::Visibility::Public,
                model::Kind::Module,
                model::Span::new("src/lib.rs".into(), at, at + 1, 1, at, 1, at + 1),
                model::Origin::Source,
            )
        };
        // Identity order is hash order: the later item in the file first.
        let definitions = vec![
            module("00000000000000000000000000000001", "later_in_source", 20),
            module("00000000000000000000000000000002", "earlier_in_source", 10),
        ];
        let graph = Graph::seal(
            &Context::fixture(),
            Vec::new(),
            definitions.clone(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            &mut rawr_import_model::api::Account::new(),
        )
        .unwrap();
        let product = capture(graph);
        let bytes = product.encode().unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert_eq!(
            text.matches("earlier_in_source").count(),
            1,
            "the selected ledger names the body's definition by its place"
        );
        assert_eq!(
            text.matches("\"cargo_id\"").count(),
            1,
            "both definitions name their unit by key"
        );
        let replayed = replay(&read(&bytes), &limits).unwrap();
        let read: Vec<_> = replayed.definitions().cloned().collect();
        assert_eq!(read, definitions);
        assert!(std::sync::Arc::ptr_eq(
            read[0].id().shared_unit(),
            read[1].id().shared_unit()
        ));
    }

    /// Two exports through one `pub use` write its re-export hop once, in
    /// the body's table; a replay reads both back sharing the hop, and the
    /// retained graph is charged for it once.
    #[test]
    fn a_stored_api_writes_each_reexport_hop_once() {
        use rawr_import_vocabulary::api::{identity, ledger, model};

        let limits = Limits::standard();
        let fixture = rawr_import_model::test_fixture::captured_support_outcomes();
        let unit = fixture
            .definitions()
            .next()
            .unwrap()
            .id()
            .shared_unit()
            .clone();
        let span = |at: u32| model::Span::new("src/lib.rs".into(), at, at + 1, 1, at, 1, at + 1);
        let module = |hash: &str, name: &str| {
            model::Definition::new(
                identity::Definition::new(unit.clone(), hash.into(), identity::Namespace::Type),
                Box::from([Box::<str>::from(name)]),
                model::Owner::Free,
                model::Visibility::Public,
                model::Kind::Module,
                span(1),
                model::Origin::Source,
            )
        };
        let definitions = vec![
            module("00000000000000000000000000000001", "first"),
            module("00000000000000000000000000000002", "second"),
        ];
        let export = |definition: &model::Definition, name: &str| {
            ledger::Path::Imported(ledger::Export::new(
                identity::Export::new(
                    "dependency".into(),
                    Box::from([Box::<str>::from(name)]),
                    identity::Namespace::Type,
                ),
                definition.id().clone(),
                Box::default(),
                // Each export holds its own allocation of the one hop.
                Box::from([ledger::Reexport::identified(
                    ledger::ReexportKind::Glob,
                    identity::Reexport::new(
                        unit.clone(),
                        "00000000000000000000000000000003".into(),
                    ),
                    model::Span::new("src/glob_hop.rs".into(), 5, 6, 1, 5, 1, 6),
                )]),
                span(2),
            ))
        };
        let exports = vec![
            export(&definitions[0], "first"),
            export(&definitions[1], "second"),
        ];
        let graph = Graph::seal(
            &Context::fixture(),
            Vec::new(),
            definitions,
            exports.clone(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            &mut rawr_import_model::api::Account::new(),
        )
        .unwrap();
        let product = capture(graph);
        let bytes = product.encode().unwrap();
        assert_eq!(
            String::from_utf8_lossy(&bytes).matches("glob_hop").count(),
            1,
            "both exports name the hop by key"
        );
        let replayed = replay(&read(&bytes), &limits).unwrap();
        let read: Vec<_> = replayed.exports().cloned().collect();
        assert_eq!(read, exports);
        let hop = |path: &ledger::Path| match path {
            ledger::Path::Imported(export) => match export.reexports().next() {
                Some(ledger::Reexport::Identified(hop)) => hop.clone(),
                _ => panic!("the export keeps its hop"),
            },
            _ => panic!("the path is imported"),
        };
        assert!(std::sync::Arc::ptr_eq(&hop(&read[0]), &hop(&read[1])));
    }

    #[test]
    fn stored_graph_roundtrips_and_replays_the_same_semantic_graph() {
        let limits = Limits::standard();
        let product = product();
        let expected = replay(&product, &limits).expect("the source product replays");
        let bytes = product.encode().expect("the product encodes");
        let decoded = read(&bytes);
        let actual = replay(&decoded, &limits).expect("the stored graph replays");

        assert_eq!(actual.fingerprint(), expected.fingerprint());
        assert_eq!(actual.canonical_bytes(), expected.canonical_bytes());
        assert_eq!(actual.transaction(), expected.transaction());
        assert_eq!(actual.allocation(), expected.allocation());
    }

    /// A replayed graph that alone holds the buffer its parts were read
    /// into gives back the selected ledger that follows its body there,
    /// and is the graph it was.
    #[test]
    fn a_replayed_graph_gives_back_the_selected_ledger_once_it_alone_holds_the_buffer() {
        let limits = Limits::standard();
        let product = capture(rawr_import_model::test_fixture::captured_support_outcomes());
        let bytes = product.encode().expect("the product encodes");
        let selected = rawr_import_model::api::StoredGraph::decode(bytes.clone())
            .expect("the stored form")
            .selected()
            .len();
        let resolved = read(&bytes);
        let mut graph = replay(&resolved, &limits).expect("the stored graph replays");
        let canonical = graph.canonical_bytes().into_owned();
        let fingerprint = graph.fingerprint();
        // The product read back still holds the buffer.
        assert_eq!(graph.release_stored_rest(), 0);
        drop(resolved);
        assert!(selected != 0);
        assert_eq!(graph.release_stored_rest(), selected);
        assert_eq!(graph.release_stored_rest(), 0);
        assert_eq!(graph.canonical_bytes(), canonical);
        assert_eq!(graph.fingerprint(), fingerprint);
    }

    /// A graph replayed from the store holds this build's head before the
    /// stored body, never an encoding of its own, and is the graph an
    /// encoding of the whole gives: its bytes, both fingerprints and what
    /// another build frames of it.
    #[test]
    fn a_replayed_graph_shares_the_stored_body_and_frames_as_a_captured_one() {
        let limits = Limits::standard();
        let captured = rawr_import_model::test_fixture::captured_support_outcomes();
        let product = capture(rawr_import_model::test_fixture::captured_support_outcomes());
        let replayed = replay(
            &read(&product.encode().expect("the product encodes")),
            &limits,
        )
        .expect("the stored graph replays");
        assert!(
            matches!(replayed.canonical_bytes(), std::borrow::Cow::Owned(_)),
            "the replay holds a head before the stored body"
        );
        assert_eq!(replayed.canonical_bytes(), captured.canonical_bytes());
        assert_eq!(replayed.fingerprint(), captured.fingerprint());
        assert_eq!(
            replayed.semantic_fingerprint(),
            captured.semantic_fingerprint()
        );
        let framed = |graph: &Graph| {
            graph
                .framed(
                    &Context::fixture(),
                    Vec::new(),
                    &rawr_import_model::api::semantic::Home::none(),
                    &mut rawr_import_model::api::Account::new(),
                )
                .expect("framing fits")
                .expect("the same API frames")
        };
        let (shared, copied) = (framed(&replayed), framed(&captured));
        assert!(matches!(
            shared.canonical_bytes(),
            std::borrow::Cow::Owned(_)
        ));
        assert_eq!(shared.canonical_bytes(), copied.canonical_bytes());
        assert_eq!(shared.fingerprint(), copied.fingerprint());
        assert_eq!(shared.semantic_fingerprint(), copied.semantic_fingerprint());
    }

    /// A read-back API is viewed in place, not copied, and re-encodes
    /// to the same manifest.
    #[test]
    fn read_parts_are_viewed_without_copying() {
        let bytes = product().encode().expect("the product encodes");
        let decoded = read(&bytes);
        let stored = decoded.stored().expect("the parts were read");
        assert!(matches!(
            stored.encode().expect("the parts lay out"),
            std::borrow::Cow::Borrowed(_)
        ));
        assert_eq!(decoded.encode().expect("the product re-encodes"), bytes);
    }

    #[test]
    fn stored_graph_rejects_framing_and_canonical_tamper() {
        let limits = Limits::standard();
        let product = product();
        let bytes = product
            .stored()
            .unwrap()
            .encode()
            .expect("the graph lays out")
            .into_owned();

        let mut magic = bytes.clone();
        magic[0] ^= 1;
        assert!(rawr_import_model::api::StoredGraph::decode(magic.into()).is_err());

        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(rawr_import_model::api::StoredGraph::decode(trailing.into()).is_err());

        let mut canonical = bytes;
        let last = canonical.last_mut().expect("canonical bytes are present");
        *last = b' ';
        let decoded = Product {
            form: Form::Captured {
                stored: rawr_import_model::api::StoredGraph::decode(canonical.into())
                    .expect("the frame remains structurally complete"),
            },
        };
        assert!(replay(&decoded, &limits).is_err());

        let encoded = product.encode().expect("the product encodes");
        let mut tampered = encoded.to_vec();
        tampered[0] ^= 1;
        assert!(Product::decode(&tampered).is_err());
        let mut trailing = encoded.to_vec();
        trailing.push(0);
        assert!(Product::decode(&trailing).is_err());
    }

    #[test]
    fn raw_pre_policy_canonical_roundtrips_with_selected_replay_state() {
        let limits = Limits::standard();
        let universe = [7; 32];
        let context = Context::fixture_with_universe(Some(universe));
        let mut allocation = rawr_import_model::api::Account::new();
        let mut source = graph(&context, &mut allocation);
        let stored = source.take_stored().expect("semantic source is present");
        // Retain a pre-policy rejection absent from the selected typed graph.
        let add_rejected = |bytes: &[u8]| {
            String::from_utf8(bytes.to_vec())
                .expect("canonical JSON is UTF-8")
                .replacen(
                    "\"exports\":",
                    "\"rejected\":[\"pre-policy rejection\"],\"exports\":",
                    1,
                )
                .into_bytes()
        };
        let raw = add_rejected(&source.canonical_bytes());
        let semantic = add_rejected(stored.canonical());
        allocation.items(2).expect("raw buffers fit");
        allocation
            .bytes(raw.len() + semantic.len())
            .expect("raw bytes fit");
        let graph = Graph::seal_with_raw(
            rawr_import_model::api::Raw::of(Vec::new(), raw.clone(), semantic, Some(universe)),
            rawr_import_model::api::Ledgers::default(),
            &crate::store::api_home(),
            &mut allocation,
        )
        .expect("the pre-policy raw graph seals");
        let expected_fingerprint = graph.fingerprint();
        let product = capture(graph);
        let bytes = product.encode().expect("the raw graph product encodes");
        let decoded = read(&bytes);
        let replayed = decoded
            .replay(&context, Vec::new(), &limits, &mut Allocation::new(&limits))
            .expect("selected state replays");

        assert_eq!(replayed.canonical_bytes(), raw);
        assert_eq!(replayed.fingerprint(), expected_fingerprint);
        assert_eq!(replayed.resolution_universe(), Some(&universe));
        assert_eq!(replayed.invocation_count(), 0);
        assert_eq!(replayed.definitions().count(), 0);
    }
    #[test]
    fn physical_context_rebinds_exact_bytes_with_identical_stored_content() {
        let limits = Limits::standard();
        let first_context = Context::fixture_with_universe(Some([7; 32]));
        let current_context = Context::fixture_with_universe(Some([7; 32]))
            .with_physical([21; 32], [22; 32], [23; 32]);
        let first = graph(&first_context, &mut rawr_import_model::api::Account::new());
        let mut current = graph(
            &current_context,
            &mut rawr_import_model::api::Account::new(),
        );
        assert_ne!(first.fingerprint(), current.fingerprint());
        let expected_exact = current.canonical_bytes().to_vec();
        let expected_fingerprint = current.fingerprint();
        let first = capture(first);
        let current = Product {
            form: Form::Captured {
                stored: current.take_stored().expect("current captures"),
            },
        };
        assert_eq!(
            first.encode().expect("first encodes"),
            current.encode().expect("current encodes")
        );
        let mut allocation = Allocation::new(&limits);
        allocation.items(17).expect("current history fits");
        allocation.bytes(19).expect("current history fits");
        let restored = first
            .replay(&current_context, Vec::new(), &limits, &mut allocation)
            .expect("semantic graph rebinds to the current exact context");
        assert_eq!(restored.canonical_bytes(), expected_exact);
        assert_eq!(restored.fingerprint(), expected_fingerprint);
        let transaction = restored.transaction();
        assert_eq!((transaction.items, transaction.bytes), allocation.usage());
        let plain = first
            .replay(
                &current_context,
                Vec::new(),
                &limits,
                &mut Allocation::new(&limits),
            )
            .expect("same content with a different transaction history replays");
        assert_eq!(restored.transaction().items, plain.transaction().items + 17);
        assert_eq!(restored.transaction().bytes, plain.transaction().bytes + 19);
        let current_context = current_context.with_final_lock(Some([8; 32]));
        assert!(first
            .replay(
                &current_context,
                Vec::new(),
                &limits,
                &mut Allocation::new(&limits)
            )
            .is_err());
    }

    #[test]
    fn replay_refuses_understated_ownership_and_an_ill_typed_ledger() {
        let limits = Limits::standard();
        let mut product = capture(rawr_import_model::test_fixture::captured_support_outcomes());
        let understated = product.stored().unwrap();
        let understated = rawr_import_model::api::StoredGraph::fixture(
            understated.canonical().to_vec(),
            understated.selected().to_vec(),
            rawr_import_vocabulary::api::Usage { items: 0, bytes: 0 },
        );
        product = Product {
            form: Form::Captured {
                stored: understated,
            },
        };
        let mut admitted = Allocation::new(&limits);
        let error = product
            .replay(&Context::fixture(), Vec::new(), &limits, &mut admitted)
            .err()
            .unwrap();
        assert!(matches!(
            error,
            crate::Error::Api(rawr_import_model::api::Error::Extraction {
                code: "stored-api-ownership",
                ..
            })
        ));
        let Form::Captured { stored, .. } = product.form else {
            panic!("the fixture product is captured")
        };
        // A syntactically valid but ill-typed ledger is refused as it is
        // read, irrespective of its zero ownership header.
        let malformed = Product {
            form: Form::Captured {
                stored: rawr_import_model::api::StoredGraph::fixture(
                    stored.canonical().to_vec(),
                    br#"{"universe":null,"definitions":[false],"exports":[],"implementations":[],"scalar_predicate_proofs":[],"support":[],"anonymous":[]}"#.to_vec(),
                    rawr_import_vocabulary::api::Usage { items: 0, bytes: 0 },
                ),
            },
        };
        let mut allocation = Allocation::new(&limits);
        let error = malformed
            .replay(&Context::fixture(), Vec::new(), &limits, &mut allocation)
            .err()
            .unwrap();
        assert!(matches!(
            error,
            crate::Error::Extraction {
                code: "stored-selected-schema",
                ..
            }
        ));
    }

    #[test]
    fn a_stored_graph_replays_nested_boxes_and_concrete_array_storage() {
        use rawr_import_vocabulary::api::model;

        let limits = Limits::standard();
        let fixture = rawr_import_model::test_fixture::captured_support_outcomes();
        let first = fixture.definitions().next().unwrap();
        let nested = model::Type::FunctionPointer(Box::new(model::Signature::new(
            model::Safety::Safe,
            false,
            false,
            "\"Rust\"".into(),
            false,
            Box::default(),
            model::Receiver::None,
            Box::from([model::Type::Slice(Box::new(model::Type::Primitive(
                "i64".into(),
            )))]),
            model::Type::Reference {
                lifetime: model::Lifetime::Erased,
                mutability: model::Mutability::Shared,
                ty: Box::new(model::Type::Tuple(Box::from([
                    model::Type::Primitive("bool".into()),
                    model::Type::Primitive("char".into()),
                ]))),
            },
        )));
        let definition = model::Definition::new(
            first.id().clone(),
            Box::from([Box::<str>::from("nested")]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::TypeAlias {
                ty: nested,
                generics: model::Generics::new(Box::default(), Box::default()),
            },
            first.span().clone(),
            model::Origin::Source,
        );
        let graph = Graph::seal(
            &Context::fixture(),
            Vec::new(),
            vec![definition],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            &mut rawr_import_model::api::Account::new(),
        )
        .unwrap();
        let product = capture(graph);
        replay(&product, &limits).unwrap();
    }
}
