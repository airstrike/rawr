//! Content-addressed normalized runner-source generation.

use sha2::{Digest as _, Sha256};

use crate::node;
use crate::runner::manifest;

// v3: the generated source never reads the Rawr snapshot, so a Rawr-only edit
// reuses the overlay instead of regenerating identical source.
// v4: nor the native build, but for the harness's manifest and lock and the
// path packages, so a native edit that leaves them reuses it too (#1821).
const DOMAIN: &[u8] = b"rawr.generated.overlay/v4";
// 2: the product keeps each file's digest, so a hit hashes no file again
// (#1831).
// 3: the product keeps every file the generator rendered, its build script
// included, so a hit runs no generator code (D1180).
const MAGIC: &[u8; 8] = b"RAWROVL3";
/// The magic, the aggregate, the rows' digest, the file count, the source
/// map's and the digests' lengths, and eight reserved zero bytes.
const HEADER_BYTES: usize = 104;

#[cfg(all(test, feature = "test-fixtures"))]
#[path = "cached/tests.rs"]
mod retained_tests;

pub(crate) fn materialize<B: crate::surface::Runner>(
    key: super::super::GenerationRequestKey<B>,
    generator: super::super::Generator<B>,
) -> Result<crate::runner::Manifest<crate::runner::Generated, B>, super::request::Error> {
    let chain = key.profile.node_chain().cloned().ok_or_else(|| {
        super::request::Error::Node(Box::new(node::Error::State(
            "cached overlay lost its generated-profile parent",
        )))
    })?;
    let authority = authority(&key)?;
    let rows = super::table(&key, generator)?;
    let retained = key.request.runner.is_some() && chain.retention().is_some();
    let (product, overlay) = if retained {
        evaluate_retained(&chain, &authority, || render(&key, generator, &rows))
            .map_err(|error| super::request::Error::Node(Box::new(error)))?
    } else {
        let product = evaluate(&chain, &authority, || render(&key, generator, &rows))?;
        let overlay = if let Some(initial) = chain.retention() {
            let retention = initial
                .extend_current(&product)
                .map_err(|error| super::request::Error::Node(Box::new(error)))?;
            node::Chain::validated_retained(chain.context().clone(), &product, retention)
                .map_err(|error| super::request::Error::Node(Box::new(error)))?
        } else {
            chain.child(&product)
        };
        let overlay = crate::runner::overlay::Overlay::from_current(overlay)
            .map_err(|error| super::request::Error::Node(Box::new(error)))?;
        (node::staging::Owned::Current(product), overlay)
    };
    let mut manifest = super::assemble(key, product.value(), rows, Some(chain))?;
    manifest.overlay = Some(overlay);
    Ok(manifest)
}

/// Carry owned profile generation to the fresh harness-render consumer.
pub(crate) fn materialize_historical<B: crate::surface::Runner>(
    key: super::super::GenerationRequestKey<B>,
    generator: super::super::Generator<B>,
) -> Result<crate::runner::Manifest<crate::runner::Generated, B>, super::request::Error> {
    use node::staging::{Outcome, Owned, Recipe};
    let super::super::profile::Profile::Historical(pair) = &key.profile else {
        return materialize(key, generator);
    };
    let context = pair.context.clone();
    let initial = pair.retention.try_clone().map_err(node_error)?;
    let recipe =
        Recipe::<Product>::from_inputs(&context, &[pair.generated.input()], &authority(&key)?)
            .map_err(node_error)?;
    let rows = super::table(&key, generator)?;
    let store = context.open_store().map_err(node_error)?;
    let evaluator = node::Evaluator::new(&store, &crate::metrics::Current);
    let outcome = recipe.lookup_owned(&evaluator).map_err(node_error)?;
    let (product, overlay, key, chain) = store
        .with_staged_batch(&initial, &crate::metrics::Current, |batch| {
            let mut pending = Some(key);
            let mut consumed = None;
            let product = match outcome {
                Outcome::Hit(value) => batch.carry_owned(value)?,
                Outcome::Miss(miss) => Owned::Staged(recipe.resume(batch, miss, || {
                    let key = pending
                        .take()
                        .ok_or(node::Error::State("historical profile request disappeared"))?
                        .promote_profile(true, &store)?;
                    // Promotion is after ownership/winner waits, immediately before
                    // the harness read. It replaces the separate parent refresh.
                    let rendered = render(&key, generator, &rows);
                    consumed = Some(key);
                    rendered
                })?),
            };
            let key = match consumed {
                Some(key) => key,
                None => pending
                    .take()
                    .ok_or(node::Error::State("historical profile winner disappeared"))?
                    .promote_profile(false, &store)?,
            };
            let chain = key
                .profile
                .node_chain()
                .cloned()
                .ok_or(node::Error::State("promoted profile has no current chain"))?;
            let overlay = crate::runner::overlay::Overlay::retain(&chain, &product)?;
            Ok((product, overlay, key, chain))
        })
        .map_err(node_error)?;
    let mut manifest = super::assemble(key, product.value(), rows, Some(chain))?;
    manifest.overlay = Some(overlay);
    Ok(manifest)
}

fn node_error(error: node::Error) -> super::request::Error {
    super::request::Error::Node(Box::new(error))
}

/// The product of `generator`'s rendering of `key` with `rows`, for the
/// overlay node a miss runs.
fn render<B: crate::surface::Runner>(
    key: &super::super::GenerationRequestKey<B>,
    generator: super::super::Generator<B>,
    rows: &[manifest::Entry],
) -> Result<Product, node::Error> {
    // Under `RAWR_VERBOSE`, that no kept overlay had these sources
    // (#2698).
    if crate::progress::verbose() {
        crate::process::say("rawr-import: no kept overlay; rendering the runner's sources");
    }
    super::rendered(key, generator, rows)
        .map_err(|error| node::Error::Transform(error.to_string().into_boxed_str()))
}

/// The overlay's own inputs, under its profile parent: the request's
/// generator and what rendering its sources reads
/// ([`super::super::GenerationRequestKey::rendering_key`]), not the build
/// request, which carries the native build. The product holds nothing else
/// of the request: its assembly adds the build request key. So a native
/// edit that leaves what rendering reads as it was, as a private field's
/// does, finds the overlay its last rendering kept and renders and stores
/// nothing (#1821).
fn authority<B: crate::surface::Runner>(
    key: &super::super::GenerationRequestKey<B>,
) -> Result<Box<[u8]>, super::request::Error> {
    let rendering = key.rendering_key();
    let mut authority = Vec::new();
    authority
        .try_reserve_exact(DOMAIN.len().saturating_add(4 + rendering.len()))
        .map_err(|_| super::request::Error::Allocation)?;
    authority.extend_from_slice(DOMAIN);
    authority.extend_from_slice(&key.generator().get().to_le_bytes());
    authority.extend_from_slice(&rendering);
    Ok(authority.into_boxed_slice())
}

fn evaluate(
    chain: &node::Chain,
    authority: &[u8],
    execute: impl FnOnce() -> Result<Product, node::Error>,
) -> Result<node::Validated<Product>, super::request::Error> {
    chain
        .direct::<Product>(authority, execute)
        .map_err(|error| super::request::Error::Node(Box::new(error)))
}

fn evaluate_retained(
    chain: &node::Chain,
    authority: &[u8],
    execute: impl FnOnce() -> Result<Product, node::Error>,
) -> Result<
    (
        node::staging::Owned<Product>,
        crate::runner::overlay::Overlay,
    ),
    node::Error,
> {
    let initial = chain.retention().ok_or(node::Error::State(
        "retained overlay requires exact parent ownership",
    ))?;
    let recipe = node::staging::Recipe::<Product>::from_chain(chain, authority)?;
    let store = chain.context().open_store()?;
    let evaluator = node::Evaluator::new(&store, &crate::metrics::Current);
    match recipe.lookup(&evaluator)? {
        node::Lookup::Hit(product) => {
            let product = node::staging::Owned::Current(product);
            let overlay = crate::runner::overlay::Overlay::retain(chain, &product)?;
            Ok((product, overlay))
        }
        node::Lookup::Miss(miss) => {
            store.with_staged_batch(initial, &crate::metrics::Current, |batch| {
                let product = recipe.resume(batch, miss, || {
                    // Run after action/project acquisition and winner recheck.
                    // Rendering still reads the harness; retention is not its
                    // current input authority.
                    chain.current_parent().read_set().revalidate(&store)?;
                    execute()
                })?;
                // The exact bytes may travel as historical evidence. The runner
                // evaluation union must complete current validation before use.
                let product = node::staging::Owned::Staged(product);
                let overlay = crate::runner::overlay::Overlay::retain(chain, &product)?;
                Ok((product, overlay))
            })
        }
    }
}

/// A kept file: its path in the runner's workspace and its bytes.
type File = (Box<str>, Box<[u8]>);

/// The overlay node's value: the runner files one generator rendered for a
/// request, in path order, its source map, the digests the pipeline took of
/// them, and what they measure with the request's table rows.
pub(crate) struct Product {
    aggregate: [u8; 32],
    entries: [u8; 32],
    files: Box<[File]>,
    source_map: Box<[u8]>,
    /// Each file's digest and then the source map's.
    digests: Box<[u8]>,
}

/// What a product's files, source map and rows measure: their aggregate
/// and the rows' digest.
struct Measure {
    aggregate: [u8; 32],
    entries: [u8; 32],
}

impl Product {
    /// The product of `rendered`, one generator's rendering for a request
    /// whose table rows are `rows`: its paths are checked against the
    /// runner's workspace and each file is hashed once.
    pub(crate) fn seal(
        rendered: crate::bridge::Rendered,
        rows: &[manifest::Entry],
    ) -> Result<Self, super::request::Error> {
        let (files, source_map) = rendered.into_parts();
        check_paths(files.iter().map(|(path, _)| &**path))?;
        let mut digests = Vec::new();
        digests
            .try_reserve_exact(files.len().saturating_add(1).saturating_mul(32))
            .map_err(|_| super::request::Error::Allocation)?;
        for (_, bytes) in &files {
            digests.extend_from_slice(&Sha256::digest(bytes));
        }
        digests.extend_from_slice(&Sha256::digest(&source_map));
        let files = files
            .into_iter()
            .map(|(path, bytes)| (path, bytes.into_boxed_slice()))
            .collect::<Box<[_]>>();
        let source_map = source_map.into_boxed_slice();
        let digests = digests.into_boxed_slice();
        let Measure { aggregate, entries } = measure(&files, &source_map, &digests, rows)?;
        Ok(Self {
            aggregate,
            entries,
            files,
            source_map,
            digests,
        })
    }

    /// The generated manifest of this product's runner for the request
    /// `build` keys, with its table `rows` and `coverage`, as `generator`
    /// wrote it, and the manifest's files. The digests it kept, which the
    /// store checked as it read them, are its files': nothing is hashed or
    /// rendered again, and each file is copied once, into the manifest.
    pub(crate) fn manifest(
        &self,
        build: crate::bridge::BuildRequestKey,
        rows: Box<[manifest::Entry]>,
        coverage: manifest::coverage::Inventory,
        generator: crate::generator::Version,
    ) -> Result<(manifest::GeneratedManifest, Box<[manifest::File]>), super::request::Error> {
        check_paths(self.files.iter().map(|(path, _)| &**path))?;
        let measured = measure(&self.files, &self.source_map, &self.digests, &rows)?;
        if measured.aggregate != self.aggregate || measured.entries != self.entries {
            return Err(super::request::drift("cached normalized generated product"));
        }
        let (digests, _) = self.digests.as_chunks::<32>();
        let mut files = Vec::new();
        let mut records = Vec::new();
        files
            .try_reserve_exact(self.files.len())
            .map_err(|_| super::request::Error::Allocation)?;
        records
            .try_reserve_exact(self.files.len())
            .map_err(|_| super::request::Error::Allocation)?;
        for ((path, bytes), digest) in self.files.iter().zip(digests) {
            files.push(manifest::File::new(path.clone(), bytes.clone(), *digest));
            records.push(manifest::FileRecord {
                path: path.clone(),
                bytes: bytes.len(),
                digest: *digest,
            });
        }
        let source_map = digests
            .get(self.files.len())
            .ok_or_else(|| super::request::drift("cached generated file digests"))?;
        let files = files.into_boxed_slice();
        let generated = manifest::GeneratedManifest::with_coverage(
            build,
            records.into_boxed_slice(),
            rows,
            coverage,
            self.source_map.clone(),
            *source_map,
            generator,
        );
        generated.validate(&files).unwrap_or_else(|error| {
            panic!("rawr's generated runner manifest matches its files: {error}")
        });
        Ok((generated, files))
    }

    fn encoded_len(&self) -> usize {
        self.files
            .iter()
            .fold(HEADER_BYTES, |total, (path, bytes)| {
                total
                    .saturating_add(16)
                    .saturating_add(path.len())
                    .saturating_add(bytes.len())
            })
            .saturating_add(self.source_map.len())
            .saturating_add(self.digests.len())
    }
}

/// Require `paths` to ascend and each to be where the generator may write
/// a file in the runner's workspace, with the runner's lock, manifest,
/// build script and crate root among them.
fn check_paths<'a>(paths: impl Iterator<Item = &'a str>) -> Result<(), super::request::Error> {
    use crate::runner::workspace::{BUILD_PATH, LOCK_PATH, MANIFEST_PATH, SOURCE_PATH};
    let mut previous: Option<&str> = None;
    let mut required =
        [LOCK_PATH, MANIFEST_PATH, BUILD_PATH, SOURCE_PATH].map(|path| (path, false));
    for path in paths {
        let root = required.iter_mut().find(|(required, _)| *required == path);
        if previous.is_some_and(|previous| previous >= path)
            || (root.is_none() && !super::generated_source_path(path))
        {
            return Err(super::request::drift("generated file paths"));
        }
        if let Some((_, found)) = root {
            *found = true;
        }
        previous = Some(path);
    }
    if required.iter().any(|(_, found)| !found) {
        return Err(super::request::drift("generated file paths"));
    }
    Ok(())
}

/// What `files`, each kept with its length and the digest in `digests`,
/// `source_map`, whose digest ends `digests`, and the table `rows`
/// measure.
fn measure(
    files: &[File],
    source_map: &[u8],
    digests: &[u8],
    rows: &[manifest::Entry],
) -> Result<Measure, super::request::Error> {
    if digests.len() != files.len().saturating_add(1).saturating_mul(32) {
        return Err(super::request::drift("cached generated file digests"));
    }
    let (digests, _) = digests.as_chunks::<32>();
    let mut entry_hasher = Sha256::new();
    entry_hasher.update(b"rawr.import.generated-entries/v2");
    for row in rows {
        entry_hasher.update(row.identity());
        entry_hasher.update(row.signature());
        entry_hasher.update(row.arguments().to_le_bytes());
    }
    let entries: [u8; 32] = entry_hasher.finalize().into();
    let mut aggregate = Sha256::new();
    aggregate.update(b"rawr.import.generated-product/v3");
    for ((path, bytes), digest) in files.iter().zip(digests) {
        aggregate.update(u64::try_from(path.len()).unwrap_or(u64::MAX).to_le_bytes());
        aggregate.update(path.as_bytes());
        aggregate.update(digest);
        aggregate.update(u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_le_bytes());
    }
    aggregate.update(digests[files.len()]);
    aggregate.update(
        u64::try_from(source_map.len())
            .unwrap_or(u64::MAX)
            .to_le_bytes(),
    );
    aggregate.update(entries);
    Ok(Measure {
        aggregate: aggregate.finalize().into(),
        entries,
    })
}

impl node::Value for Product {
    const KIND: node::Kind = node::Kind::Overlay;
    const SCHEMA: u32 = crate::runner::overlay::SCHEMA;
    const PARTS: bool = true;

    fn encode(&self) -> Result<Box<[u8]>, node::Error> {
        let length = self.encoded_len();
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(length)
            .map_err(|_| node::Error::Allocation)?;
        let word = |value: usize| u64::try_from(value).unwrap_or(u64::MAX).to_le_bytes();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&self.aggregate);
        bytes.extend_from_slice(&self.entries);
        bytes.extend_from_slice(&word(self.files.len()));
        bytes.extend_from_slice(&word(self.source_map.len()));
        bytes.extend_from_slice(&word(self.digests.len()));
        bytes.extend_from_slice(&[0; 8]);
        for (path, file) in &self.files {
            bytes.extend_from_slice(&word(path.len()));
            bytes.extend_from_slice(path.as_bytes());
            bytes.extend_from_slice(&word(file.len()));
            bytes.extend_from_slice(file);
        }
        bytes.extend_from_slice(&self.source_map);
        bytes.extend_from_slice(&self.digests);
        if bytes.len() != length {
            return Err(node::Error::State("overlay encoder length drifted"));
        }
        Ok(bytes.into_boxed_slice())
    }

    fn decode(bytes: &[u8]) -> Result<Self, node::Error> {
        if bytes.len() < HEADER_BYTES {
            return Err(node::Error::Codec("cached overlay is truncated"));
        }
        if bytes.get(..8) != Some(MAGIC) || bytes[96..104] != [0; 8] {
            return Err(node::Error::Codec("cached overlay header changed"));
        }
        let aggregate = array_at(bytes, 8, "cached overlay aggregate is truncated")?;
        let entries = array_at(bytes, 40, "cached overlay entries are truncated")?;
        let count = usize_at(bytes, 72, "cached overlay file count is truncated")?;
        let source_map_length =
            usize_at(bytes, 80, "cached overlay source-map length is truncated")?;
        let digests_length = usize_at(bytes, 88, "cached overlay digests length is truncated")?;
        // Each file takes at least its two lengths, so no count past what
        // the bytes can hold reserves anything.
        if count > (bytes.len() - HEADER_BYTES) / 16
            || digests_length != count.saturating_add(1).saturating_mul(32)
        {
            return Err(node::Error::Codec("cached overlay framing changed"));
        }
        let mut offset = HEADER_BYTES;
        let mut files = Vec::new();
        files
            .try_reserve_exact(count)
            .map_err(|_| node::Error::Allocation)?;
        for _ in 0..count {
            let length = usize_at(bytes, offset, "cached overlay path length is truncated")?;
            offset = offset.saturating_add(8);
            let path = take_part(bytes, &mut offset, length)?;
            let path = String::from_utf8(path.into_vec())
                .map_err(|_| node::Error::Codec("cached overlay path is not UTF-8"))?;
            let length = usize_at(bytes, offset, "cached overlay file length is truncated")?;
            offset = offset.saturating_add(8);
            let file = take_part(bytes, &mut offset, length)?;
            files.push((path.into_boxed_str(), file));
        }
        let source_map = take_part(bytes, &mut offset, source_map_length)?;
        let digests = take_part(bytes, &mut offset, digests_length)?;
        if offset != bytes.len() {
            return Err(node::Error::Codec("cached overlay framing changed"));
        }
        Ok(Self {
            aggregate,
            entries,
            files: files.into_boxed_slice(),
            source_map,
            digests,
        })
    }
}

fn take_part(bytes: &[u8], offset: &mut usize, length: usize) -> Result<Box<[u8]>, node::Error> {
    let end = offset
        .checked_add(length)
        .ok_or(node::Error::Codec("cached overlay part is not addressable"))?;
    let part = bytes
        .get(*offset..end)
        .ok_or(node::Error::Codec("cached overlay part is truncated"))?;
    let mut retained = Vec::new();
    retained
        .try_reserve_exact(part.len())
        .map_err(|_| node::Error::Allocation)?;
    retained.extend_from_slice(part);
    *offset = end;
    Ok(retained.into_boxed_slice())
}

fn array_at(bytes: &[u8], offset: usize, reason: &'static str) -> Result<[u8; 32], node::Error> {
    bytes
        .get(offset..offset.saturating_add(32))
        .ok_or(node::Error::Codec(reason))?
        .try_into()
        .map_err(|_| node::Error::Codec(reason))
}

fn usize_at(bytes: &[u8], offset: usize, reason: &'static str) -> Result<usize, node::Error> {
    let encoded: [u8; 8] = bytes
        .get(offset..offset.saturating_add(8))
        .ok_or(node::Error::Codec(reason))?
        .try_into()
        .map_err(|_| node::Error::Codec(reason))?;
    usize::try_from(u64::from_le_bytes(encoded)).map_err(|_| node::Error::Codec(reason))
}

#[cfg(all(test, feature = "test-fixtures"))]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Instant;

    use crate::node::Value as _;

    use super::Product;

    #[derive(Default)]
    struct Counts {
        overlay_hits: AtomicUsize,
        overlay_misses: AtomicUsize,
        runner_hits: AtomicUsize,
        runner_misses: AtomicUsize,
        cargo_runner: AtomicUsize,
    }

    impl crate::metrics::Sink for Counts {
        fn node(&self, kind: crate::metrics::NodeKind, event: crate::metrics::NodeEvent) {
            match (kind, event) {
                (crate::metrics::NodeKind::Overlay, crate::metrics::NodeEvent::ValidatedHit) => {
                    &self.overlay_hits
                }
                (crate::metrics::NodeKind::Overlay, crate::metrics::NodeEvent::ExecutedMiss) => {
                    &self.overlay_misses
                }
                (crate::metrics::NodeKind::Runner, crate::metrics::NodeEvent::ValidatedHit) => {
                    &self.runner_hits
                }
                (crate::metrics::NodeKind::Runner, crate::metrics::NodeEvent::ExecutedMiss) => {
                    &self.runner_misses
                }
                _ => return,
            }
            .fetch_add(1, Ordering::Relaxed);
        }

        fn process(&self, kind: crate::metrics::ProcessKind) {
            if kind == crate::metrics::ProcessKind::CargoRunner {
                self.cargo_runner.fetch_add(1, Ordering::Relaxed);
            }
        }

        fn milestone(&self, _milestone: crate::metrics::Milestone, _observed_ns: Option<u64>) {}

        fn runner_owned(&self, _owned: &crate::metrics::runner::Owned) {}

        fn scope_opened(&self) {}

        fn scope_joined(&self) {}
    }

    fn product() -> Product {
        Product {
            aggregate: [1; 32],
            entries: [2; 32],
            files: Box::from([("src/main.rs".into(), Box::from(&b"source"[..]))]),
            source_map: Box::from(&b"map"[..]),
            digests: Box::from(&[3; 64][..]),
        }
    }

    fn request(
        chain: crate::node::Chain,
        revision: crate::supervisor::Revision,
        limits: &crate::cargo::Limits,
    ) -> crate::bridge::GenerationRequestKey<()> {
        crate::bridge::GenerationRequestKey {
            request: crate::surface::Request::fixture((), limits),
            native: crate::input::proof::Proof::fixture(),
            profile: crate::node::Evaluated::fixture(crate::profile::Proof::neutral(), chain)
                .into(),
            revision,
            build: crate::bridge::BuildRequestKey::fixture([0x4f; 32]),
            semantic: [0x5e; 32],
            generator: super::super::VERSION,
        }
    }

    fn runner_product() -> Product {
        const LOCK: &[u8] = b"# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = \"rawr-generated-runner\"\nversion = \"0.0.0\"\n";
        const MANIFEST: &[u8] = b"[package]\nname = \"rawr-generated-runner\"\nversion = \"0.0.0\"\nedition = \"2024\"\nbuild = \"build.rs\"\n\n[workspace]\n";
        const SOURCE: &[u8] = b"fn main() {}\n";
        let rendered = crate::bridge::Rendered::new(
            vec![
                ("Cargo.lock".into(), LOCK.to_vec()),
                ("Cargo.toml".into(), MANIFEST.to_vec()),
                ("build.rs".into(), super::super::BUILD_SCRIPT.to_vec()),
                ("src/main.rs".into(), SOURCE.to_vec()),
            ],
            Vec::new(),
        );
        Product::seal(rendered, &[]).expect("the overlay runner product seals")
    }

    fn materialize_fixture(
        chain: &crate::node::Chain,
        key: crate::bridge::GenerationRequestKey<()>,
        executions: &AtomicUsize,
    ) -> crate::runner::Manifest<crate::runner::Generated, ()> {
        let authority = super::authority(&key).expect("the overlay authority seals");
        let product = super::evaluate(chain, &authority, || {
            executions.fetch_add(1, Ordering::Relaxed);
            Ok(runner_product())
        })
        .expect("the overlay node evaluates");
        let child = chain.child(&product);
        let mut manifest =
            super::super::assemble(key, product.value(), Box::default(), Some(chain.clone()))
                .expect("the cached overlay materializes");
        manifest.overlay = Some(crate::runner::overlay::Overlay::from_current(child).unwrap());
        manifest
    }

    #[test]
    fn overlay_product_roundtrips_and_rejects_framing_drift() {
        let product = product();
        let bytes = product.encode().expect("the overlay product encodes");
        let decoded = Product::decode(&bytes).expect("the overlay product decodes");
        assert_eq!(decoded.aggregate, [1; 32]);
        assert_eq!(decoded.files[0].1.as_ref(), b"source");
        assert!(Product::decode(&bytes[..bytes.len() - 1]).is_err());
        let mut reserved = bytes.into_vec();
        reserved[96] = 1;
        assert!(Product::decode(&reserved).is_err());
    }

    #[test]
    fn identical_overlay_validates_without_a_second_generation() {
        let project = crate::store::TestProject::new("rawr-overlay-dag");
        let root = project.path();
        let cargo_home = root.join("cargo-home");
        fs::create_dir(&cargo_home).expect("the overlay DAG Cargo home creates");
        let limits = crate::cargo::Limits::standard();
        let context = crate::context::Context::capture(
            root,
            crate::cargo::config::Environment::from_pairs([(
                "CARGO_HOME",
                cargo_home
                    .to_str()
                    .expect("the overlay DAG Cargo home is Unicode"),
            )])
            .expect("the overlay DAG environment seals"),
            "aarch64-apple-darwin",
            &limits,
        )
        .expect("the overlay DAG context seals");
        let chain =
            crate::node::Chain::fixture(context).expect("the overlay DAG fixture parent validates");
        let executions = AtomicUsize::new(0);
        let cold = super::evaluate(&chain, b"overlay-fixture", || {
            executions.fetch_add(1, Ordering::Relaxed);
            Ok(product())
        })
        .expect("the cold overlay publishes");
        let warm = super::evaluate(&chain, b"overlay-fixture", || {
            executions.fetch_add(1, Ordering::Relaxed);
            Ok(product())
        })
        .expect("the warm overlay validates");
        assert_eq!(executions.load(Ordering::Relaxed), 1);
        assert_eq!(cold.value().files, warm.value().files);
    }

    #[test]
    fn identical_overlay_and_runner_reuse_zero_transform_and_cargo_children() {
        let project = crate::store::TestProject::new("rawr-overlay-runner-dag");
        let root = project.path();
        let cargo_home = root.join("cargo-home");
        fs::create_dir(&cargo_home).expect("the overlay-runner Cargo home creates");
        let limits = crate::cargo::Limits::standard();
        let context = crate::context::Context::capture(
            root,
            crate::cargo::config::Environment::capture()
                .and_then(|environment| {
                    environment.setting(
                        "CARGO_HOME",
                        cargo_home
                            .to_str()
                            .expect("the overlay-runner Cargo home is Unicode"),
                    )
                })
                .expect("the overlay-runner environment seals"),
            "aarch64-apple-darwin",
            &limits,
        )
        .expect("the overlay-runner context seals");
        let chain = crate::node::Chain::fixture(context)
            .expect("the overlay-runner fixture parent validates");
        let cache = crate::cache::Writer::new(root).expect("the runner cache binds");
        let mut supervisor = crate::supervisor::Owner::new();
        let executions = AtomicUsize::new(0);

        let cold_counts = Arc::new(Counts::default());
        let cold_scope = crate::metrics::Scope::transform_at(
            Arc::clone(&cold_counts) as Arc<dyn crate::metrics::Sink>,
            1,
        )
        .expect("the cold overlay-runner scope opens");
        let cold_started = Instant::now();
        let cold_request = request(
            chain.clone(),
            supervisor.revision().expect("the cold revision seals"),
            &limits,
        );
        let key = cold_request.build_request_key();
        let cold = materialize_fixture(&chain, cold_request, &executions);
        let cold = cold
            .build(&mut crate::store::test_lane(), &cache)
            .expect("the cold overlay-runner artifact seals");
        cold.artifact()
            .revalidate()
            .expect("the cold overlay-runner artifact revalidates");
        let cold_elapsed = cold_started.elapsed();
        drop(cold);
        drop(cold_scope);
        assert_eq!(executions.load(Ordering::Relaxed), 1);
        assert_eq!(cold_counts.overlay_misses.load(Ordering::Relaxed), 1);
        assert_eq!(cold_counts.overlay_hits.load(Ordering::Relaxed), 0);
        assert_eq!(cold_counts.runner_misses.load(Ordering::Relaxed), 1);
        assert_eq!(cold_counts.runner_hits.load(Ordering::Relaxed), 0);
        assert_eq!(cold_counts.cargo_runner.load(Ordering::Relaxed), 1);

        let warm_counts = Arc::new(Counts::default());
        let warm_scope = crate::metrics::Scope::transform_at(
            Arc::clone(&warm_counts) as Arc<dyn crate::metrics::Sink>,
            1,
        )
        .expect("the warm overlay-runner scope opens");
        let warm_started = Instant::now();
        let warm_request = request(
            chain.clone(),
            supervisor.revision().expect("the warm revision seals"),
            &limits,
        );
        assert_eq!(warm_request.build_request_key(), key);
        let warm = materialize_fixture(&chain, warm_request, &executions);
        let warm = warm
            .build(&mut crate::store::test_lane(), &cache)
            .expect("the warm runner restores from the shared DAG");
        warm.artifact()
            .revalidate()
            .expect("the warm overlay-runner artifact revalidates");
        let warm_elapsed = warm_started.elapsed();
        drop(warm);
        drop(warm_scope);
        assert_eq!(executions.load(Ordering::Relaxed), 1);
        assert_eq!(warm_counts.overlay_hits.load(Ordering::Relaxed), 1);
        assert_eq!(warm_counts.overlay_misses.load(Ordering::Relaxed), 0);
        assert_eq!(warm_counts.runner_hits.load(Ordering::Relaxed), 1);
        assert_eq!(warm_counts.runner_misses.load(Ordering::Relaxed), 0);
        assert_eq!(warm_counts.cargo_runner.load(Ordering::Relaxed), 0);
        eprintln!(
            "OVERLAY_RUNNER_DAG cold_ms={} warm_ms={} saved_ms={} cold_generate=1 warm_generate=0 cold_cargo=1 warm_cargo=0",
            cold_elapsed.as_millis(),
            warm_elapsed.as_millis(),
            cold_elapsed.saturating_sub(warm_elapsed).as_millis(),
        );
    }
}
