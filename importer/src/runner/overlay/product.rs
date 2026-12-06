//! The overlay node's value: the runner files one generator rendered for a
//! request, kept whole with the digests the pipeline took of them, and its
//! evaluation under a profile node.

use sha2::{Digest as _, Sha256};

use crate::node;
use rawr_import_model::runner::manifest;

// 2: the product keeps each file's digest, so a hit hashes no file again
// (#1831).
// 3: the product keeps every file the generator rendered, its build script
// included, so a hit runs no generator code (D1180).
const MAGIC: &[u8; 8] = b"RAWROVL3";
/// The magic, the aggregate, the rows' digest, the file count, the source
/// map's and the digests' lengths, and eight reserved zero bytes.
const HEADER_BYTES: usize = 104;

/// The overlay's store schema: its codec with the format versions its
/// action key carries through the rendering key (request schema, contract
/// schema and classifier), so an overlay an older rawr wrote in another
/// format has another schema and the store evicts it (#630). The generator's
/// version is no format: the overlay's authority and the rendering key hold
/// it, so another generator's overlay is never found, and the settle, bind,
/// idle and size rules retire it (D1179).
pub(crate) const SCHEMA: u32 = {
    let contract = rawr_import_model::classify::contract_versions();
    // 4: the product keeps every rendered file whole (D1180).
    node::reader_schema(
        4,
        &[crate::bridge::request_schema(), contract[0], contract[1]],
    )
};

#[cfg(all(test, feature = "test-fixtures"))]
#[path = "product/tests.rs"]
mod retained_tests;

pub(crate) fn evaluate(
    chain: &node::Chain,
    authority: &[u8],
    execute: impl FnOnce() -> Result<Product, node::Error>,
) -> Result<node::Validated<Product>, crate::bridge::request::Error> {
    chain
        .direct::<Product>(authority, execute)
        .map_err(|error| crate::bridge::request::Error::Node(Box::new(error)))
}

pub(crate) fn evaluate_retained(
    chain: &node::Chain,
    authority: &[u8],
    execute: impl FnOnce() -> Result<Product, node::Error>,
) -> Result<(node::staging::Owned<Product>, super::Overlay), node::Error> {
    let initial = chain.retention().ok_or(node::Error::State(
        "retained overlay requires exact parent ownership",
    ))?;
    let recipe = node::staging::Recipe::<Product>::from_chain(chain, authority)?;
    let store = chain.context().open_store()?;
    let evaluator = node::Evaluator::new(&store, &crate::metrics::Current);
    match recipe.lookup(&evaluator)? {
        node::Lookup::Hit(product) => {
            let product = node::staging::Owned::Current(product);
            let overlay = super::Overlay::retain(chain, &product)?;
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
                let overlay = super::Overlay::retain(chain, &product)?;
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
    ) -> Result<Self, crate::bridge::request::Error> {
        let (files, source_map) = rendered.into_parts();
        check_paths(files.iter().map(|(path, _)| &**path))?;
        let mut digests = Vec::new();
        digests
            .try_reserve_exact(files.len().saturating_add(1).saturating_mul(32))
            .map_err(|_| crate::bridge::request::Error::Allocation)?;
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
        build: rawr_import_model::bridge::BuildRequestKey,
        rows: Box<[manifest::Entry]>,
        coverage: manifest::coverage::Inventory,
        generator: rawr_import_model::generator::Version,
    ) -> Result<(manifest::GeneratedManifest, Box<[manifest::File]>), crate::bridge::request::Error>
    {
        check_paths(self.files.iter().map(|(path, _)| &**path))?;
        let measured = measure(&self.files, &self.source_map, &self.digests, &rows)?;
        if measured.aggregate != self.aggregate || measured.entries != self.entries {
            return Err(crate::bridge::request::drift(
                "cached normalized generated product",
            ));
        }
        let (digests, _) = self.digests.as_chunks::<32>();
        let mut files = Vec::new();
        let mut records = Vec::new();
        files
            .try_reserve_exact(self.files.len())
            .map_err(|_| crate::bridge::request::Error::Allocation)?;
        records
            .try_reserve_exact(self.files.len())
            .map_err(|_| crate::bridge::request::Error::Allocation)?;
        for ((path, bytes), digest) in self.files.iter().zip(digests) {
            files.push(manifest::File::new(path.clone(), bytes.clone(), *digest));
            records.push(manifest::FileRecord::new(
                path.clone(),
                bytes.len(),
                *digest,
            ));
        }
        let source_map = digests
            .get(self.files.len())
            .ok_or_else(|| crate::bridge::request::drift("cached generated file digests"))?;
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
fn check_paths<'a>(
    paths: impl Iterator<Item = &'a str>,
) -> Result<(), crate::bridge::request::Error> {
    use crate::runner::workspace::{BUILD_PATH, LOCK_PATH, MANIFEST_PATH, SOURCE_PATH};
    let mut previous: Option<&str> = None;
    let mut required =
        [LOCK_PATH, MANIFEST_PATH, BUILD_PATH, SOURCE_PATH].map(|path| (path, false));
    for path in paths {
        let root = required.iter_mut().find(|(required, _)| *required == path);
        if previous.is_some_and(|previous| previous >= path)
            || (root.is_none() && !crate::runner::workspace::is_generated_source(path))
        {
            return Err(crate::bridge::request::drift("generated file paths"));
        }
        if let Some((_, found)) = root {
            *found = true;
        }
        previous = Some(path);
    }
    if required.iter().any(|(_, found)| !found) {
        return Err(crate::bridge::request::drift("generated file paths"));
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
) -> Result<Measure, crate::bridge::request::Error> {
    if digests.len() != files.len().saturating_add(1).saturating_mul(32) {
        return Err(crate::bridge::request::drift(
            "cached generated file digests",
        ));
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
    const SCHEMA: u32 = SCHEMA;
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

    use crate::node::Value as _;

    use super::Product;

    fn product() -> Product {
        Product {
            aggregate: [1; 32],
            entries: [2; 32],
            files: Box::from([("src/main.rs".into(), Box::from(&b"source"[..]))]),
            source_map: Box::from(&b"map"[..]),
            digests: Box::from(&[3; 64][..]),
        }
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
}
