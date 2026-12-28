//! Canonical normal-build Rust API evidence.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use rawr_import_vocabulary::api::{identity, ledger, model, Retained, RetainedCategory, Usage};

mod account;
mod canonical;
pub mod context;
pub mod decode;
mod error;
pub mod exclusion;
#[cfg(any(test, feature = "test-fixtures"))]
mod fixture;
pub(crate) mod frame;
pub mod layout;
pub mod opaque;
pub(crate) mod reads;
pub(crate) mod recorded;
#[cfg(not(target_arch = "wasm32"))]
pub mod selected;
#[cfg(not(target_arch = "wasm32"))]
pub mod semantic;
pub mod spelling;

pub use account::Account;
pub use error::{Error, Malformed};
#[cfg(not(target_arch = "wasm32"))]
pub use selected::Places;
#[cfg(not(target_arch = "wasm32"))]
pub use semantic::{Home, Sections};

/// What the API graph's own transformations give.
pub type Result<T> = std::result::Result<T, Error>;

/// The canonicalizer's version: what the canonical encoding of a graph
/// writes, and the selected ledgers beside it. A stored API's schema folds
/// it in (`schema`). 28: the selected ledgers hold each public binding by
/// its module's identity and the roots, where they held module paths
/// (D1207.2). 29: the body holds the bindings and the roots, so both
/// fingerprints do; a binding keeps a walk's passages and the definitions
/// of crates with no authority; and the selected ledgers hold each binding
/// target the import can't complete, by its definition. 30: no path is
/// held: the body and the selected ledgers hold no exports and no
/// anonymous imports, an anonymous import is a binding, and a reader spells
/// the paths from the bindings; the configuration's exclusions resolve to
/// bindings in an overlay no stored record holds (D1207.4, D1208.2).
pub const CANONICALIZER_VERSION: u32 = 30;

/// A SHA-256 identity of canonical semantic API evidence.
///
/// ```compile_fail
/// let _ = rawr_import::api::Fingerprint([0; 32]);
/// ```
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Fingerprint([u8; 32]);

/// An immutable API graph. It promises what its own transformations
/// establish: ledgers that hold together, fingerprints that hash its bytes,
/// and its own stored form. Where its ledgers came from, and whether the
/// inputs they were extracted from are current, is the pipeline's
/// publication (`api::fresh::Fresh`).
///
/// ```compile_fail
/// let _ = rawr_import::api::Graph {};
/// ```
///
/// ```compile_fail
/// # fn clone_graph(graph: &rawr_import::api::Graph) {
/// let _: rawr_import::api::Graph = graph.clone();
/// # }
/// ```
pub struct Graph {
    // The ledgers are shared, never copied: an owner that keeps a graph
    // between saves hands each save the same ledgers (#1822).
    invocations: Arc<[Invocation]>,
    definitions: Arc<[model::Definition]>,
    implementations: Arc<[model::Implementation]>,
    scalar_predicate_proofs: Arc<[model::ScalarPredicateProof]>,
    support: Arc<[ledger::Support]>,
    /// Each demanded dependency's name index, outside the fingerprint.
    index: Arc<[ledger::Index]>,
    /// Each public binding by its module's identity, and each root a walk
    /// started from (D1207.2). A path is spelled from them where a reader
    /// asks ([`Graph::exports`]), never held.
    bindings: Arc<[ledger::Binding]>,
    roots: Arc<[ledger::Root]>,
    /// Each binding target the import can't complete, by its definition.
    rejections: Arc<[ledger::Rejection]>,
    /// The configuration's exclusions, each resolved to the bindings its
    /// path reaches (D1208.2): no stored record holds them.
    exclusions: Arc<exclusion::Exclusions>,
    canonical: canonical::Canonical,
    fingerprint: Fingerprint,
    semantic_fingerprint: Fingerprint,
    /// Where `canonical`'s body begins after its context and invocations,
    /// when known: a graph with one can be framed by another build's.
    head: Option<frame::Head>,
    stored: Option<StoredGraph>,
    universe: Option<[u8; 32]>,
    transaction: Usage,
    retained: Usage,
    /// What the graph's ledgers give at the first ask, shared with the
    /// graph's copies.
    lookup: Arc<Memo>,
}

/// What a graph reads from its ledgers once, at the first ask.
#[derive(Default)]
struct Memo {
    /// Definitions and implementations by their identity's hash.
    lookup: std::sync::OnceLock<Lookup>,
    /// Each definition's semantic identity, by its index.
    surface: std::sync::OnceLock<Box<[rawr_identity::Definition]>>,
    /// Each implementation's semantic identity, by its index.
    implementations:
        std::sync::OnceLock<Box<[rawr_import_vocabulary::surface::identity::Implementation]>>,
    /// Each entry's digest, for what a recorded read gave (`reads`).
    digests: reads::Digests,
    /// The outcome of each path the bindings spell (`spelling::exports`).
    exports: std::sync::OnceLock<Box<[ledger::Path]>>,
    /// The table that holds each crate, by its stable crate id
    /// (`Graph::homes`).
    homes: std::sync::OnceLock<std::collections::HashMap<Box<str>, Option<Box<str>>>>,
    /// The stable crate id of the crate that defines each definition, by
    /// its semantic identity (`Graph::defining_crates`).
    defining: std::sync::OnceLock<std::collections::HashMap<[u8; 32], Box<str>>>,
}

/// Indexes of a graph's definitions and implementations keyed by rustc's
/// definition-path hash, so a lookup compares one hash instead of whole
/// unit identities.
#[derive(Default)]
struct Lookup {
    definitions: std::collections::HashMap<Box<str>, u32>,
    implementations: std::collections::HashMap<Box<str>, u32>,
    /// Each trait's implementations, by the trait's hash: one group, in
    /// graph order, for each trait identity of that hash, so a lookup
    /// compares the whole identity once, not once for each implementation.
    by_trait: Groups,
    /// Each nominal type's implementations, by the hash of the self type's
    /// definition, grouped as `by_trait` is.
    by_self: Groups,
    /// Each definition's relevant implementations, by its hash, in graph
    /// order.
    relevant: std::collections::HashMap<Box<str>, Box<[u32]>>,
    /// The implementations whose self type is one of their own parameters,
    /// in graph order.
    blankets: Box<[u32]>,
}

/// Implementation indices by an identity's hash, one group for each
/// identity of that hash.
type Groups = std::collections::HashMap<Box<str>, Box<[Box<[u32]>]>>;

/// Fixed scalar decomposition of exact recursively retained Graph ownership.
#[cfg(any(test, feature = "test-fixtures"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetainedEvidence {
    pub context: Usage,
    pub invocation: Usage,
    pub definition: Usage,
    pub kind: Usage,
    pub ty: Usage,
    pub predicate: Usage,
    pub generic: Usage,
    pub instantiation: Usage,
    pub export: Usage,
    pub implementation: Usage,
    pub support: Usage,
    pub canonical: Usage,
    pub total: Usage,
}

#[cfg(any(test, feature = "test-fixtures"))]
impl RetainedEvidence {
    /// What `retained` charged each category, when the categories add up
    /// to its whole charge.
    fn of(retained: &Retained) -> Option<Self> {
        let total = retained.usage();
        if retained.categories_sum()? != total {
            return None;
        }
        let category = |category: RetainedCategory| retained.charged(category);
        Some(Self {
            context: category(RetainedCategory::Context),
            invocation: category(RetainedCategory::Invocation),
            definition: category(RetainedCategory::Definition),
            kind: category(RetainedCategory::Kind),
            ty: category(RetainedCategory::Type),
            predicate: category(RetainedCategory::Predicate),
            generic: category(RetainedCategory::Generic),
            instantiation: category(RetainedCategory::Instantiation),
            export: category(RetainedCategory::Export),
            implementation: category(RetainedCategory::Implementation),
            support: category(RetainedCategory::Support),
            canonical: category(RetainedCategory::Canonical),
            total,
        })
    }

    pub(crate) fn category_sum(self) -> Option<Usage> {
        [
            self.context,
            self.invocation,
            self.definition,
            self.kind,
            self.ty,
            self.predicate,
            self.generic,
            self.instantiation,
            self.export,
            self.implementation,
            self.support,
            self.canonical,
        ]
        .into_iter()
        .try_fold(Usage { items: 0, bytes: 0 }, |sum, category| {
            Some(Usage {
                items: sum.items.checked_add(category.items)?,
                bytes: sum.bytes.checked_add(category.bytes)?,
            })
        })
    }
}

/// A captured graph's pre-policy evidence: its body under the raw and the
/// semantic head of its build's context and invocations ([`Raw::encode`]).
/// It holds the two heads and lends the body, which is written once, into
/// the graph's stored form: a large workspace's is hundreds of megabytes.
#[cfg(not(target_arch = "wasm32"))]
pub struct Raw<'a> {
    invocations: Vec<Invocation>,
    /// The raw encoding up to `fields`.
    canonical: Vec<u8>,
    /// The semantic encoding up to `fields`.
    semantic: Vec<u8>,
    /// The body after its opening brace, which ends both encodings.
    fields: &'a [u8],
    universe: Option<[u8; 32]>,
    head: Option<frame::Head>,
    /// Where the selected ledgers sit in the body.
    places: Arc<selected::Places>,
}

/// A graph's selected ledgers, shared, never copied: as extraction selected
/// them, or as a stored graph's selected ledger reads back. They prove
/// nothing; sealing checks how they hold together.
#[derive(Default)]
pub struct Ledgers {
    /// The definitions, in identity order.
    pub definitions: Arc<[model::Definition]>,
    /// The implementations, in identity order.
    pub implementations: Arc<[model::Implementation]>,
    /// The completed closed-scalar predicate queries.
    pub scalar_predicate_proofs: Arc<[model::ScalarPredicateProof]>,
    /// The transitive-support outcomes.
    pub support: Arc<[ledger::Support]>,
    /// Each demanded dependency's name index, outside the fingerprint.
    pub index: Arc<[ledger::Index]>,
    /// Each public binding by its module's identity (D1207.2).
    pub bindings: Arc<[ledger::Binding]>,
    /// Each root a walk started from.
    pub roots: Arc<[ledger::Root]>,
    /// Each binding target the import can't complete, by its definition.
    pub rejections: Arc<[ledger::Rejection]>,
    /// The configuration's exclusions, which no stored ledger holds.
    pub exclusions: Arc<exclusion::Exclusions>,
}

/// Capability-free graph bytes retained by the content store.
pub struct StoredGraph {
    canonical: Shared,
    selected: Shared,
    selected_usage: Usage,
}

const MAGIC: &[u8; 8] = b"RAWRAPI3";
const HEADER_BYTES: usize = 40;

/// Lay out captured semantic storage as its node payload: the header, the
/// semantic canonical bytes, which `canonical` gives in order, then the
/// selected ledger `write` appends.
fn stored(
    canonical: [&[u8]; 2],
    selected: usize,
    usage: Usage,
    write: impl FnOnce(&mut Vec<u8>) -> Result<()>,
) -> Result<StoredGraph> {
    let length = canonical[0].len() + canonical[1].len();
    let canonical_end = HEADER_BYTES + length;
    let mut encoded = Vec::new();
    encoded
        .try_reserve_exact(canonical_end.saturating_add(selected))
        .map_err(|source| Error::Allocation {
            operation: "stored API graph",
            source,
        })?;
    encoded.extend_from_slice(&header(usage, length, selected));
    encoded.extend_from_slice(canonical[0]);
    encoded.extend_from_slice(canonical[1]);
    write(&mut encoded)?;
    let end = encoded.len();
    let [canonical, selected] = Shared::split(
        encoded.into_boxed_slice(),
        [HEADER_BYTES..canonical_end, canonical_end..end],
    );
    Ok(StoredGraph {
        canonical,
        selected,
        selected_usage: usage,
    })
}

/// A reference to each of `values`, for a ledger the store writes in an
/// order of its own (`layout`).
fn references<T>(values: &[T]) -> Result<Vec<&T>> {
    let mut references = Vec::new();
    references
        .try_reserve_exact(values.len())
        .map_err(|source| Error::Allocation {
            operation: "stored API layout",
            source,
        })?;
    references.extend(values);
    Ok(references)
}

/// The stored form's header field at `start`, a count.
fn stored_scalar(
    bytes: &[u8],
    start: usize,
    field: &'static str,
) -> std::result::Result<usize, Malformed> {
    bytes
        .get(start..start.saturating_add(8))
        .and_then(|bytes| bytes.try_into().ok())
        .map(u64::from_le_bytes)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or(Malformed::new(field))
}

fn header(usage: Usage, canonical: usize, selected: usize) -> [u8; HEADER_BYTES] {
    let mut header = [0; HEADER_BYTES];
    header[..8].copy_from_slice(MAGIC);
    for (index, value) in [usage.items, usage.bytes, canonical, selected]
        .into_iter()
        .enumerate()
    {
        header[8 + 8 * index..16 + 8 * index].copy_from_slice(&(value as u64).to_le_bytes());
    }
    header
}

/// A range of one shared buffer, so a decoded store payload is viewed in
/// place rather than copied into fresh boxes.
pub(crate) struct Shared {
    buffer: std::sync::Arc<Box<[u8]>>,
    range: std::ops::Range<usize>,
}

impl StoredGraph {
    fn duplicate(&self) -> Self {
        Self {
            canonical: self.canonical.duplicate(),
            selected: self.selected.duplicate(),
            selected_usage: self.selected_usage,
        }
    }

    /// The stored form: the header, the semantic canonical body, then the
    /// selected ledger. A graph laid out in one buffer, as one captured or
    /// decoded is, lends it; another is copied into one.
    ///
    /// # Errors
    ///
    /// [`Error::Allocation`] when the copy can't be allocated.
    pub fn encode(&self) -> Result<std::borrow::Cow<'_, [u8]>> {
        if self.contiguous() {
            return Ok(std::borrow::Cow::Borrowed(&self.selected.buffer[..]));
        }
        let length = HEADER_BYTES
            .checked_add(self.canonical.len())
            .and_then(|length| length.checked_add(self.selected.len()))
            .unwrap_or(usize::MAX);
        let mut encoded = Vec::new();
        encoded
            .try_reserve_exact(length)
            .map_err(|source| Error::Allocation {
                operation: "stored API graph",
                source,
            })?;
        encoded.extend_from_slice(&header(
            self.selected_usage,
            self.canonical.len(),
            self.selected.len(),
        ));
        encoded.extend_from_slice(&self.canonical);
        encoded.extend_from_slice(&self.selected);
        Ok(std::borrow::Cow::Owned(encoded))
    }

    /// The buffer the stored form is laid out in, when it is laid out in
    /// one, as a captured or decoded graph's is: shared, so the store keeps
    /// its parts from the buffer the capture wrote, which the captured
    /// graph's canonical encoding ends in, and copies none of it.
    #[must_use]
    pub fn shared(&self) -> Option<Arc<Box<[u8]>>> {
        self.contiguous().then(|| Arc::clone(&self.selected.buffer))
    }

    /// The stored form ([`encode`](Self::encode)), owned: a graph laid out
    /// in one buffer hands it over.
    ///
    /// # Errors
    ///
    /// [`Error::Allocation`] when a copy can't be allocated.
    pub fn into_encoded(self) -> Result<Box<[u8]>> {
        if !self.contiguous() {
            return Ok(self.encode()?.into_owned().into_boxed_slice());
        }
        let Self {
            canonical,
            selected,
            ..
        } = self;
        drop(canonical);
        match Arc::try_unwrap(selected.buffer) {
            Ok(buffer) => Ok(buffer),
            Err(buffer) => Ok((**buffer).into()),
        }
    }

    /// The graph `bytes` hold in its stored form ([`encode`](Self::encode)),
    /// whose body and selected ledger stay views of `bytes`. It checks the
    /// form, not what the parts say: replay checks those.
    ///
    /// # Errors
    ///
    /// [`Malformed`] when `bytes` don't hold the stored form exactly.
    pub fn decode(bytes: Box<[u8]>) -> std::result::Result<Self, Malformed> {
        if bytes.get(..MAGIC.len()) != Some(MAGIC) {
            return Err(Malformed::new("cached API graph magic changed"));
        }
        let items = stored_scalar(&bytes, 8, "API selected ownership item count")?;
        let selected_bytes = stored_scalar(&bytes, 16, "API selected ownership byte count")?;
        let canonical_length = stored_scalar(&bytes, 24, "API canonical length")?;
        let selected_length = stored_scalar(&bytes, 32, "API selected length")?;
        let canonical_end = HEADER_BYTES
            .checked_add(canonical_length)
            .ok_or(Malformed::new("API canonical length is invalid"))?;
        let payload_end = canonical_end
            .checked_add(selected_length)
            .ok_or(Malformed::new("API selected length is invalid"))?;
        if payload_end != bytes.len() {
            return Err(Malformed::new("cached API graph payload is truncated"));
        }
        if canonical_length == 0 || selected_length == 0 {
            return Err(Malformed::new("cached API graph payload is empty"));
        }
        let [canonical, selected] = Shared::split(
            bytes,
            [HEADER_BYTES..canonical_end, canonical_end..payload_end],
        );
        Ok(Self {
            canonical,
            selected,
            selected_usage: Usage {
                items,
                bytes: selected_bytes,
            },
        })
    }

    /// A stored graph of `canonical` and `selected` recording `usage`,
    /// unchecked, for tests of what replay refuses.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[must_use]
    pub fn fixture(canonical: Vec<u8>, selected: Vec<u8>, usage: Usage) -> Self {
        Self {
            canonical: canonical.into(),
            selected: selected.into(),
            selected_usage: usage,
        }
    }

    /// Whether the body and the selected ledger are laid out after the
    /// header in one buffer, as the stored form writes them.
    fn contiguous(&self) -> bool {
        Arc::ptr_eq(&self.canonical.buffer, &self.selected.buffer)
            && self.canonical.range.start == HEADER_BYTES
            && self.canonical.range.end == self.selected.range.start
            && self.selected.range.end == self.selected.buffer.len()
    }

    /// The ownership the selected ledger records, which replay checks its
    /// recount against.
    #[must_use]
    pub const fn usage(&self) -> Usage {
        self.selected_usage
    }

    /// The semantic canonical body: the graph's encoding under its
    /// semantic head.
    #[must_use]
    pub fn canonical(&self) -> &[u8] {
        &self.canonical
    }

    /// The selected ledger, which names places in the body.
    #[must_use]
    pub fn selected(&self) -> &[u8] {
        &self.selected
    }
}

impl Shared {
    fn duplicate(&self) -> Self {
        Self {
            buffer: std::sync::Arc::clone(&self.buffer),
            range: self.range.clone(),
        }
    }

    pub(crate) fn split<const N: usize>(
        buffer: Box<[u8]>,
        ranges: [std::ops::Range<usize>; N],
    ) -> [Self; N] {
        let buffer = std::sync::Arc::new(buffer);
        ranges.map(|range| Self {
            buffer: std::sync::Arc::clone(&buffer),
            range,
        })
    }
}

impl From<Vec<u8>> for Shared {
    fn from(bytes: Vec<u8>) -> Self {
        let range = 0..bytes.len();
        let [shared] = Self::split(bytes.into_boxed_slice(), [range]);
        shared
    }
}

impl std::ops::Deref for Shared {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.buffer[self.range.clone()]
    }
}

impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

#[cfg(not(target_arch = "wasm32"))]
enum Semantic<'a> {
    /// The semantic encoding, `semantic` then `fields`, and where the
    /// selected ledgers sit in its body. `fields` end the canonical
    /// encoding too, after the bytes the graph is made with.
    Captured {
        semantic: Vec<u8>,
        fields: &'a [u8],
        places: Arc<selected::Places>,
    },
    Replayed(Fingerprint),
}

/// Canonical semantic evidence for one Cargo artifact and metadata-probe correlation.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Invocation {
    package_id: Box<str>,
    root_aliases: Box<[Box<str>]>,
    target: Box<str>,
    target_kind: Box<str>,
    crate_types: Box<[Box<str>]>,
    crate_name: Box<str>,
    edition: Box<str>,
    compilation: Box<str>,
    host: Box<str>,
    selected_target: Box<str>,
    features: Box<[Box<str>]>,
    artifact: Artifact,
    compiler_commit: Box<str>,
    unit_correlation: Box<str>,
    unit_key: Box<str>,
    dependencies: Box<[Box<str>]>,
    sysroot: Box<[identity::Sysroot]>,
}

/// One invocation's artifact as the graph records it. Whether Cargo reused
/// it (its `fresh`) is not here: that is the build directory's state, not
/// the build's, and the graph a cold build gives is the graph a warm one
/// gives, byte for byte.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Artifact {
    /// The artifact's length in bytes.
    pub length: u64,
    /// The SHA-256 of its bytes, in hex.
    pub digest: Box<str>,
    /// The profile it was built in.
    pub profile: Box<str>,
    /// The crate's SVH.
    pub crate_hash: Box<str>,
    /// The crate's stable crate id.
    pub stable_crate_id: Box<str>,
}

/// Exact Cargo/toolchain inputs that contextualize one extracted graph.
#[derive(Deserialize, Serialize)]
pub struct Context {
    graph_schema: u32,
    probe_schema: u32,
    canonicalizer: u32,
    #[serde(with = "rawr_import_vocabulary::hex")]
    metadata: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    build_unit: [u8; 32],
    toolchain_channel: Box<str>,
    compiler_commit: Box<str>,
    cargo_commit: Box<str>,
    host: Box<str>,
    target: Box<str>,
    profile: Box<str>,
    #[serde(with = "rawr_import_vocabulary::hex")]
    resolution_universe: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    resolution_proof: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex::option")]
    final_lock: Option<[u8; 32]>,
    selections: Box<[Selection]>,
}

/// What a selection's roles name a library by: the selections whose
/// package ids an API's meaning keeps whole (`semantic`).
pub const LIBRARY: &str = "library";

#[derive(Deserialize, Serialize)]
struct Selection {
    alias: Box<str>,
    package_id: Box<str>,
    roles: Box<[Box<str>]>,
}

#[cfg(any(test, feature = "test-fixtures"))]
#[derive(Serialize)]
struct Canonical<'a, C: Serialize, I: Serialize> {
    context: C,
    invocations: I,
    definitions: &'a [model::Definition],
    implementations: &'a [model::Implementation],
    scalar_predicate_proofs: &'a [model::ScalarPredicateProof],
    support: &'a [ledger::Support],
    bindings: &'a [ledger::Binding],
    roots: &'a [ledger::Root],
}

struct ExactCanonical<'expected> {
    expected: &'expected [u8],
    offset: usize,
    matches: bool,
}

impl std::io::Write for ExactCanonical<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let end = self.offset.saturating_add(bytes.len());
        if self.expected.get(self.offset..end) != Some(bytes) {
            self.matches = false;
        }
        self.offset = end;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Charge a full intrinsic fact copy through the model's existing recursive
/// retention authority before cloning the ordinary candidate's facts.
pub fn intrinsic_usage<'a>(
    definitions: impl ExactSizeIterator<Item = &'a model::Definition>,
    implementations: &[model::Implementation],
) -> Option<(usize, usize)> {
    let mut retained = Retained::new();
    retained.bytes(
        definitions
            .len()
            .checked_mul(std::mem::size_of::<model::Definition>())?,
    )?;
    for definition in definitions {
        definition.retain(&mut retained)?;
    }
    retained.slice(implementations)?;
    for implementation in implementations {
        implementation.retain(&mut retained)?;
    }
    let usage = retained.usage();
    Some((usage.items, usage.bytes))
}

impl Graph {
    /// Borrow the preselected Rawr-owned resolution universe identity, when present.
    #[must_use]
    pub const fn resolution_universe(&self) -> Option<&[u8; 32]> {
        self.universe.as_ref()
    }

    /// The number of exactly correlated normal-build compiler invocations.
    pub fn invocation_count(&self) -> usize {
        self.invocations.len()
    }

    /// Canonical definitions, each present exactly once.
    pub fn definitions(&self) -> impl ExactSizeIterator<Item = &model::Definition> {
        reads::ledger(reads::Ledger::Definitions);
        self.definitions.iter()
    }

    /// The definition at `index`, in graph order.
    pub fn definition_at(&self, index: usize) -> Option<&model::Definition> {
        let definition = self.definitions.get(index)?;
        reads::definition(index);
        Some(definition)
    }

    /// How many definitions the graph has: what a table of one entry per
    /// definition sizes itself by, not a read of any.
    pub fn definition_count(&self) -> usize {
        self.definitions.len()
    }

    /// The outcome of each path the bindings spell from the roots, in key
    /// order: spelled once for the graph and its copies, for the readers
    /// that still read paths (`spelling::exports`).
    pub fn exports(&self) -> impl ExactSizeIterator<Item = &ledger::Path> {
        reads::ledger(reads::Ledger::Bindings);
        reads::ledger(reads::Ledger::Definitions);
        self.spelled().iter()
    }

    fn spelled(&self) -> &[ledger::Path] {
        self.lookup.exports.get_or_init(|| {
            let ledgers = spelling::Ledgers {
                roots: &self.roots,
                bindings: &self.bindings,
                rejections: &self.rejections,
                exclusions: &self.exclusions,
            };
            spelling::exports(&ledgers, |target| {
                let found = self
                    .definitions
                    .binary_search_by(|definition| definition.id().cmp(target))
                    .ok()?;
                Some(
                    self.definitions[found]
                        .display_path()
                        .map(Box::from)
                        .collect(),
                )
            })
            .into_boxed_slice()
        })
    }

    /// The configuration's exclusion of the binding at `binding`, in
    /// [`Self::bindings`]' order (D1208.2).
    #[must_use]
    pub fn exclusion(&self, binding: usize) -> Option<&exclusion::Exclusion> {
        self.exclusions.get(binding)
    }

    /// Canonically ordered relevant implementation edges.
    pub fn implementations(&self) -> impl ExactSizeIterator<Item = &model::Implementation> {
        reads::ledger(reads::Ledger::Implementations);
        self.implementations.iter()
    }

    /// The implementation at `index`, in graph order.
    pub fn implementation_at(&self, index: usize) -> Option<&model::Implementation> {
        let implementation = self.implementations.get(index)?;
        reads::implementation(index);
        Some(implementation)
    }

    /// Canonically ordered completed closed-scalar predicate queries.
    pub fn scalar_predicate_proofs(
        &self,
    ) -> impl ExactSizeIterator<Item = &model::ScalarPredicateProof> {
        reads::ledger(reads::Ledger::ScalarProofs);
        self.scalar_predicate_proofs.iter()
    }

    /// Canonically ordered transitive-support outcomes.
    pub fn support(&self) -> impl ExactSizeIterator<Item = &ledger::Support> {
        reads::ledger(reads::Ledger::Support);
        self.support.iter()
    }

    /// The name index of each dependency extracted from demand.
    pub fn name_index(&self) -> impl ExactSizeIterator<Item = &ledger::Index> {
        reads::ledger(reads::Ledger::Index);
        self.index.iter()
    }

    /// Each public binding, by its module's identity (D1207.2).
    pub fn bindings(&self) -> impl ExactSizeIterator<Item = &ledger::Binding> {
        reads::ledger(reads::Ledger::Bindings);
        self.bindings.iter()
    }

    /// Each root a walk started from, by root alias and order.
    pub fn roots(&self) -> impl ExactSizeIterator<Item = &ledger::Root> {
        reads::ledger(reads::Ledger::Bindings);
        self.roots.iter()
    }

    /// Each binding target the import can't complete, by its definition.
    pub fn rejections(&self) -> impl ExactSizeIterator<Item = &ledger::Rejection> {
        reads::ledger(reads::Ledger::Bindings);
        self.rejections.iter()
    }

    /// Where the bindings are spelled from the roots, each path its root
    /// alias first (`spelling::spelled`).
    pub fn spelling(&self) -> spelling::Spelled {
        reads::ledger(reads::Ledger::Bindings);
        spelling::spelled(&self.roots, &self.bindings)
    }

    /// The API table that holds each crate, by its stable crate id
    /// (D1211.1-2): the root alias that opens it, else the segment its unit
    /// names (`Unit::crate_segment`), for every crate a definition or an
    /// impl of the graph is of, whatever the order of the roots
    /// (`spelling::tables`). A crate of the sysroot is held by the first
    /// root that reaches it, as no table of its own holds it, and by none
    /// when no root reaches it (`None`, D1211.6).
    pub fn homes(&self) -> &std::collections::HashMap<Box<str>, Option<Box<str>>> {
        self.lookup.homes.get_or_init(|| {
            reads::ledger(reads::Ledger::Bindings);
            let mut homes = std::collections::HashMap::<Box<str>, Option<Box<str>>>::new();
            for (table, module) in spelling::tables(&self.roots) {
                homes
                    .entry(module.unit().stable_crate_id().into())
                    .or_insert_with(|| Some(table.into()));
            }
            for root in self.roots.iter().filter(|root| root.path().len() != 0) {
                homes
                    .entry(root.module().unit().stable_crate_id().into())
                    .or_insert_with(|| Some(root.root_alias().into()));
            }
            let units = self
                .definitions
                .iter()
                .map(model::Definition::id)
                .chain(self.implementations.iter().map(model::Implementation::id))
                .map(identity::Definition::unit);
            for unit in units {
                // A crate of the sysroot no root reaches has no table.
                homes
                    .entry(unit.stable_crate_id().into())
                    .or_insert_with(|| {
                        unit.authority()
                            .sysroot()
                            .is_none()
                            .then(|| unit.crate_segment().into())
                    });
            }
            homes
        })
    }

    /// The stable crate id of the crate that defines each of the graph's
    /// definitions, by its semantic identity: the crate whose table holds
    /// a type, whatever key or path gave the outcome that declares it
    /// (D1207.1, D1211.2).
    pub fn defining_crates(&self) -> &std::collections::HashMap<[u8; 32], Box<str>> {
        self.lookup.defining.get_or_init(|| {
            self.definitions
                .iter()
                .zip(self.surface_identities())
                .map(|(definition, identity)| {
                    (
                        *identity.as_bytes(),
                        definition.id().unit().stable_crate_id().into(),
                    )
                })
                .collect()
        })
    }

    /// Each other path that a module is reached at, beside the path it is
    /// spelled at, under the same root alias or another, as the bindings
    /// spell them from the roots (`spelling`), sorted.
    pub fn module_aliases(&self) -> Vec<spelling::Alias> {
        reads::ledger(reads::Ledger::Bindings);
        spelling::module_aliases(&self.roots, &self.bindings)
    }

    /// The fingerprint of the exact current canonical graph.
    pub const fn fingerprint(&self) -> Fingerprint {
        self.fingerprint
    }

    pub const fn semantic_fingerprint(&self) -> Fingerprint {
        self.semantic_fingerprint
    }

    /// Existing callback-visible exact evidence and accounting, without changing
    /// when a callback runs or certifying its treatment of external inputs:
    /// `input` is the content identity of the build inputs the graph was
    /// extracted from.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn callback_observations(&self, input: &[u8; 32]) -> [u8; 96] {
        let mut bytes = [0; 96];
        bytes[..32].copy_from_slice(self.fingerprint.as_bytes());
        bytes[32..64].copy_from_slice(input);
        for (slot, value) in bytes[64..].as_chunks_mut::<8>().0.iter_mut().zip([
            self.retained.items,
            self.retained.bytes,
            self.transaction.items,
            self.transaction.bytes,
        ]) {
            slot.copy_from_slice(&u64::try_from(value).unwrap_or(u64::MAX).to_le_bytes());
        }
        bytes
    }

    /// The exact current canonical encoding: lent by a graph that holds
    /// it whole, and joined for one that holds its head before a stored
    /// body.
    #[must_use]
    pub fn canonical_bytes(&self) -> std::borrow::Cow<'_, [u8]> {
        self.canonical.bytes()
    }

    pub const fn allocation(&self) -> Usage {
        self.retained
    }

    /// What the transaction that sealed the graph charged its account.
    #[must_use]
    pub const fn transaction(&self) -> Usage {
        self.transaction
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) fn retained_evidence(&self) -> Option<RetainedEvidence> {
        RetainedEvidence::of(&self.recount_retained()?)
    }

    fn recount_retained(&self) -> Option<Retained> {
        let mut retained = Retained::new();
        retained.node()?;
        retained.category(RetainedCategory::Invocation, |retained| {
            retained.slice(&self.invocations)?;
            for invocation in self.invocations.iter() {
                invocation.retain(retained)?;
            }
            Some(())
        })?;
        retained.category(RetainedCategory::Definition, |retained| {
            retained.slice(&self.definitions)?;
            for definition in self.definitions.iter() {
                definition.retain(retained)?;
            }
            Some(())
        })?;
        retained.category(RetainedCategory::Export, |retained| {
            retained.slice(&self.index)?;
            for index in self.index.iter() {
                index.retain(retained)?;
            }
            retained.slice(&self.bindings)?;
            for binding in self.bindings.iter() {
                binding.retain(retained)?;
            }
            retained.slice(&self.roots)?;
            for root in self.roots.iter() {
                root.retain(retained)?;
            }
            retained.slice(&self.rejections)?;
            for rejection in self.rejections.iter() {
                rejection.retain(retained)?;
            }
            Some(())
        })?;
        retained.category(RetainedCategory::Implementation, |retained| {
            retained.slice(&self.implementations)?;
            for implementation in self.implementations.iter() {
                implementation.retain(retained)?;
            }
            Some(())
        })?;
        retained.category(RetainedCategory::Predicate, |retained| {
            retained.slice(&self.scalar_predicate_proofs)?;
            for proof in self.scalar_predicate_proofs.iter() {
                proof.retain(retained)?;
            }
            Some(())
        })?;
        retained.category(RetainedCategory::Support, |retained| {
            retained.slice(&self.support)?;
            for support in self.support.iter() {
                support.retain(retained)?;
            }
            Some(())
        })?;
        retained.category(RetainedCategory::Canonical, |retained| {
            retained.node()?;
            retained.bytes(self.canonical.len())?;
            if let Some(stored) = &self.stored {
                retained.node()?;
                retained.bytes(stored.canonical.len())?;
                retained.node()?;
                retained.bytes(stored.selected.len())?;
            }
            Some(())
        })?;
        if retained.categories_sum()? != retained.usage() {
            return None;
        }
        Some(retained)
    }

    fn selected_usage(&self) -> Result<Usage> {
        let retained = self.recount_retained().ok_or_else(|| Error::Extraction {
            code: "api-ownership-overflow",
            reason: "recursive API ownership overflowed".into(),
        })?;
        let total = retained.usage();
        let invocations = retained.charged(RetainedCategory::Invocation);
        let canonical = retained.charged(RetainedCategory::Canonical);
        Ok(Usage {
            items: total.items - invocations.items - canonical.items,
            bytes: total.bytes - invocations.bytes - canonical.bytes,
        })
    }

    #[cfg(test)]
    pub(crate) fn with_transaction_activity_for_test(mut self, items: usize, bytes: usize) -> Self {
        self.transaction = Usage { items, bytes };
        self
    }
}

impl Fingerprint {
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Borrow the exact SHA-256 bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl Graph {
    /// This graph again, sharing its ledgers, its stored bytes and its
    /// lookup: a long-running owner hands each save the graph it kept
    /// without copying it (`retained::Kept`, #1822), and classification's
    /// workers share it while the read set stays on the owner's thread.
    #[must_use]
    pub fn share(&self) -> Self {
        Self {
            invocations: Arc::clone(&self.invocations),
            definitions: Arc::clone(&self.definitions),
            implementations: Arc::clone(&self.implementations),
            scalar_predicate_proofs: Arc::clone(&self.scalar_predicate_proofs),
            support: Arc::clone(&self.support),
            index: Arc::clone(&self.index),
            bindings: Arc::clone(&self.bindings),
            roots: Arc::clone(&self.roots),
            rejections: Arc::clone(&self.rejections),
            exclusions: Arc::clone(&self.exclusions),
            canonical: self.canonical.share(),
            fingerprint: self.fingerprint,
            semantic_fingerprint: self.semantic_fingerprint,
            head: self.head,
            stored: self.stored.as_ref().map(StoredGraph::duplicate),
            universe: self.universe,
            transaction: self.transaction,
            retained: self.retained,
            lookup: Arc::clone(&self.lookup),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Graph {
    /// The graph's stored form, taken once: the content store keeps it,
    /// and the graph is charged without it from then on.
    ///
    /// # Errors
    ///
    /// When it was taken already, or the recount overflows.
    pub fn take_stored(&mut self) -> Result<StoredGraph> {
        let stored = self.stored.take().ok_or_else(|| Error::Extraction {
            code: "semantic-api-storage",
            reason: "captured semantic API storage was already consumed".into(),
        })?;
        self.retained = self
            .recount_retained()
            .ok_or_else(|| Error::Extraction {
                code: "semantic-api-retained",
                reason: "retained API accounting overflowed".into(),
            })?
            .usage();
        Ok(stored)
    }

    /// Give back the bytes that follow this graph's canonical encoding in
    /// the stored buffer it ends in, when the graph alone holds that
    /// buffer, and say how many they were. A replayed graph's body is a
    /// range of the stored form it was read from, whose selected ledger
    /// follows the body and is decoded by then: some hundreds of megabytes
    /// in a large workspace, held for as long as the graph. While the
    /// stored product still holds the buffer nothing is given back.
    pub fn release_stored_rest(&mut self) -> usize {
        self.canonical.release_rest()
    }

    /// The graph `stored` holds, replayed under `context` and
    /// `invocations`, charged to `account`.
    ///
    /// `decode` reads the selected ledger back from the stored body's
    /// sections and the selected bytes, with the universe it names. The
    /// stored ledgers were encoded canonically when the graph was captured
    /// and are decoded once, never encoded again to prove it: replay
    /// checks that they are of this universe, that the stored head names
    /// this context and these invocations, the ledgers' cardinality, and
    /// that their recount is the usage the stored graph records.
    ///
    /// # Errors
    ///
    /// What `decode` gives, or [`Error::Extraction`] when a check fails.
    pub fn replay<E: From<Error>>(
        stored: &StoredGraph,
        context: &Context,
        invocations: Vec<Invocation>,
        home: &semantic::Home,
        account: &mut Account,
        decode: impl FnOnce(
            &semantic::Sections<'_>,
            &[u8],
        ) -> std::result::Result<(Option<[u8; 32]>, Ledgers), E>,
    ) -> std::result::Result<Self, E> {
        let sections = semantic::Sections::of(&stored.canonical)?;
        let (universe, ledgers) = decode(&sections, &stored.selected)?;
        if universe != context.resolution_universe() {
            return Err(Error::Extraction {
                code: "stored-api-universe",
                reason: "current API universe differs".into(),
            }
            .into());
        }
        let (canonical, head) =
            frame::replayed(&stored.canonical, &sections, context, &invocations, account)?;
        let graph = Self::seal_canonical(
            invocations,
            ledgers,
            canonical,
            Semantic::Replayed(home.fingerprint([&stored.canonical[..]])),
            universe,
            head,
            home,
            account,
        )?;
        if graph.selected_usage()? != stored.selected_usage {
            return Err(Error::Extraction {
                code: "stored-api-ownership",
                reason: "semantic API ownership audit differs".into(),
            }
            .into());
        }
        Ok(graph)
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    #[allow(
        clippy::too_many_arguments,
        reason = "sealing transforms all canonical ledgers and their allocation proof together"
    )]
    pub fn seal(
        context: &Context,
        invocations: Vec<Invocation>,
        definitions: Vec<model::Definition>,
        exports: Vec<ledger::Path>,
        implementations: Vec<model::Implementation>,
        scalar_predicate_proofs: Vec<model::ScalarPredicateProof>,
        support: Vec<ledger::Support>,
        account: &mut Account,
    ) -> Result<Self> {
        let fixture::Bound {
            roots,
            bindings,
            rejections,
            exclusions,
        } = fixture::bound(&exports);
        let encoding = |error: serde_json::Error| Error::Extraction {
            code: "canonical-encoding",
            reason: error.to_string().into_boxed_str(),
        };
        // The semantic encoding names the canonical's hops and units by the
        // same keys: it is the canonical under another head.
        let (canonical, tables) =
            rawr_import_vocabulary::api::keyed::Tables::default().write(|| {
                semantic::encode_once(&Canonical {
                    context,
                    invocations: &invocations,
                    definitions: &definitions,
                    implementations: &implementations,
                    scalar_predicate_proofs: &scalar_predicate_proofs,
                    support: &support,
                    bindings: &bindings,
                    roots: &roots,
                })
            });
        let mut canonical = canonical?;
        tables
            .close(
                &rawr_import_vocabulary::api::keyed::Tables::default(),
                &mut canonical,
            )
            .map_err(encoding)?;
        semantic::admit(canonical.len(), account)?;
        let head = frame::Head::of(&canonical, None, context, &invocations);
        let (semantic, _) = tables.write(|| {
            semantic::encode_once(&Canonical {
                context: semantic::Context(context),
                invocations: semantic::Invocations(&invocations),
                definitions: &definitions,
                implementations: &implementations,
                scalar_predicate_proofs: &scalar_predicate_proofs,
                support: &support,
                bindings: &bindings,
                roots: &roots,
            })
        });
        let mut semantic = semantic?;
        tables
            .close(
                &rawr_import_vocabulary::api::keyed::Tables::default(),
                &mut semantic,
            )
            .map_err(encoding)?;
        semantic::admit(semantic.len(), account)?;
        let places = Arc::new(selected::Places::whole(
            tables,
            definitions.len(),
            implementations.len(),
        )?);
        Self::seal_canonical(
            invocations,
            Ledgers {
                definitions: definitions.into(),
                implementations: implementations.into(),
                scalar_predicate_proofs: scalar_predicate_proofs.into(),
                support: support.into(),
                index: Arc::default(),
                bindings: bindings.into(),
                roots: roots.into(),
                rejections: rejections.into(),
                exclusions: Arc::new(exclusions),
            },
            canonical,
            Semantic::Captured {
                semantic,
                fields: &[],
                places,
            },
            context.resolution_universe(),
            head,
            &semantic::Home::none(),
            account,
        )
    }

    /// The graph of `ledgers`, which extraction selected from `raw`'s body,
    /// shared, never copied: a kept settlement hands each save the same
    /// ones. Sealing derives the graph's head, both fingerprints, its
    /// universe and usage from `raw`, which [`Raw::encode`] made, checks the
    /// ledgers' cardinality and writes the stored form, the one place the
    /// body is written: the graph's canonical encoding is its own head
    /// before the stored body, as a replay's is. What it cannot
    /// check, that `ledgers` are extraction's selection of the body, is
    /// extraction's claim.
    ///
    /// # Errors
    ///
    /// [`Error::Extraction`] when the ledgers don't hold together, or what
    /// `account` refuses.
    pub fn seal_with_raw(
        raw: Raw<'_>,
        ledgers: Ledgers,
        home: &semantic::Home,
        account: &mut Account,
    ) -> Result<Self> {
        let Raw {
            invocations,
            canonical,
            semantic,
            fields,
            universe,
            head,
            places,
        } = raw;
        Self::seal_canonical(
            invocations,
            ledgers,
            canonical,
            Semantic::Captured {
                semantic,
                fields,
                places,
            },
            universe,
            head,
            home,
            account,
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "sealing derives a graph from its ledgers, its encodings and its account together"
    )]
    fn seal_canonical(
        invocations: Vec<Invocation>,
        ledgers: Ledgers,
        canonical: impl Into<canonical::Canonical>,
        semantic: Semantic<'_>,
        universe: Option<[u8; 32]>,
        head: Option<frame::Head>,
        home: &semantic::Home,
        account: &mut Account,
    ) -> Result<Self> {
        let canonical = canonical.into();
        // A capture's body follows the bytes it is made with, and joins
        // them below, in the stored form.
        let (fingerprint, semantic_fingerprint) = match &semantic {
            Semantic::Captured {
                semantic: bytes,
                fields,
                ..
            } => (
                canonical.fingerprint_before(fields),
                home.fingerprint([bytes.as_slice(), fields]),
            ),
            Semantic::Replayed(fingerprint) => (canonical.fingerprint(), *fingerprint),
        };
        let Ledgers {
            definitions,
            implementations,
            scalar_predicate_proofs,
            support,
            index,
            bindings,
            roots,
            rejections,
            exclusions,
        } = ledgers;
        let mut graph = Self {
            invocations: invocations.into(),
            definitions,
            implementations,
            scalar_predicate_proofs,
            support,
            index,
            bindings,
            roots,
            rejections,
            exclusions,
            canonical,
            fingerprint,
            semantic_fingerprint,
            head,
            stored: None,
            universe,
            transaction: Usage { items: 0, bytes: 0 },
            retained: Usage { items: 0, bytes: 0 },
            lookup: Arc::default(),
        };
        graph.validate_cardinality(account)?;
        if let Semantic::Captured {
            semantic,
            fields,
            places,
        } = semantic
        {
            // The selected ledger is stored as node content; its size is
            // recorded on `account`, never refused.
            let selected = places.encode(&graph)?;
            semantic::admit(selected.len(), account)?;
            let selected_usage = graph.selected_usage()?;
            let stored = stored(
                [&semantic, fields],
                selected.len(),
                selected_usage,
                |output| {
                    output.extend_from_slice(&selected);
                    Ok(())
                },
            )?;
            // The body is held once: the canonical encoding ends with the
            // stored buffer's copy of it.
            if !fields.is_empty() {
                graph.canonical = graph
                    .canonical
                    .before(stored.canonical.after(semantic.len()));
            }
            graph.stored = Some(stored);
        }
        let (items, bytes) = account.usage();
        graph.transaction = Usage { items, bytes };
        graph.retained = graph
            .recount_retained()
            .ok_or(Error::Limit {
                resource: "retained graph usage",
                limit: usize::MAX,
                actual: usize::MAX,
            })?
            .usage();
        account.admit()?;
        Ok(graph)
    }

    fn validate_cardinality(&self, account: &mut Account) -> Result<()> {
        let mut invocations = Vec::new();
        account.temporary_conversions(self.invocations.len());
        account.reserve(&mut invocations, self.invocations.len())?;
        for invocation in self.invocations.iter() {
            invocations.push(invocation.unit_key.as_ref());
        }
        account.sort_keys(invocations.len());
        invocations.sort_unstable();
        if invocations.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(Error::Extraction {
                code: "invocation-ledger-cardinality",
                reason: "a canonical compiler unit occurs more than once".into(),
            });
        }
        if self
            .definitions
            .windows(2)
            .any(|pair| pair[0].id() >= pair[1].id())
        {
            return Err(Error::Extraction {
                code: "definition-ledger-cardinality",
                reason: "canonical definitions are duplicated or out of identity order".into(),
            });
        }
        if self.bindings.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(Error::Extraction {
                code: "binding-ledger-cardinality",
                reason: "public bindings are duplicated or out of canonical order".into(),
            });
        }
        if self
            .rejections
            .windows(2)
            .any(|pair| pair[0].target() >= pair[1].target())
        {
            return Err(Error::Extraction {
                code: "rejection-ledger-cardinality",
                reason: "a binding target is rejected more than once".into(),
            });
        }
        // Each definition a binding names is held or rejected, unless the
        // binding is a passage, binds no name, or the configuration
        // excludes it.
        for (index, binding) in self.bindings.iter().enumerate() {
            let ledger::Bound::Definition(target) = binding.target() else {
                continue;
            };
            if binding.passage() || binding.anonymous() || self.exclusions.get(index).is_some() {
                continue;
            }
            if self
                .definitions
                .binary_search_by(|definition| definition.id().cmp(target))
                .is_err()
                && self
                    .rejections
                    .binary_search_by(|rejection| rejection.target().cmp(target))
                    .is_err()
            {
                return Err(Error::Extraction {
                    code: "imported-definition-cardinality",
                    reason: target.def_path_hash().into(),
                });
            }
        }
        let mut support = Vec::new();
        account.temporary_conversions(self.support.len());
        account.reserve(&mut support, self.support.len())?;
        for outcome in self.support.iter() {
            support.push((outcome.id(), outcome.provenance(), outcome.role()));
        }
        account.sort_keys(support.len());
        support.sort_unstable();
        if support.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(Error::Extraction {
                code: "support-ledger-cardinality",
                reason: "a support edge/role has more than one outcome".into(),
            });
        }
        for outcome in self.support.iter() {
            if matches!(outcome, ledger::Support::Complete { .. })
                && self
                    .definitions
                    .binary_search_by(|definition| definition.id().cmp(outcome.id()))
                    .is_err()
            {
                return Err(Error::Extraction {
                    code: "complete-support-cardinality",
                    reason: outcome.id().def_path_hash().into(),
                });
            }
            if !retains_support_provenance(outcome, &self.definitions, &self.implementations) {
                return Err(Error::Extraction {
                    code: "support-provenance-cardinality",
                    reason: outcome.provenance().def_path_hash().into(),
                });
            }
        }
        if self
            .implementations
            .windows(2)
            .any(|pair| pair[0].id() >= pair[1].id())
        {
            return Err(Error::Extraction {
                code: "implementation-ledger-cardinality",
                reason: "canonical implementations are duplicated or out of identity order".into(),
            });
        }
        if self
            .scalar_predicate_proofs
            .windows(2)
            .any(|pair| pair[0] >= pair[1])
        {
            return Err(Error::Extraction {
                code: "scalar-predicate-proof-cardinality",
                reason: "scalar predicate proofs are duplicated or out of canonical order".into(),
            });
        }
        for proof in self.scalar_predicate_proofs.iter() {
            if self
                .definitions
                .binary_search_by(|definition| definition.id().cmp(proof.owner()))
                .is_err()
                || self
                    .definitions
                    .binary_search_by(|definition| definition.id().cmp(proof.trait_id()))
                    .is_err()
            {
                return Err(Error::Extraction {
                    code: "scalar-predicate-proof-owner",
                    reason: proof.owner().def_path_hash().into(),
                });
            }
            if let model::ScalarPredicateOutcome::Positive { implementation } = proof.outcome()
                && self
                    .implementations
                    .binary_search_by(|candidate| candidate.id().cmp(implementation))
                    .is_err()
            {
                return Err(Error::Extraction {
                    code: "scalar-predicate-proof-implementation",
                    reason: implementation.def_path_hash().into(),
                });
            }
        }
        for definition in self.definitions.iter() {
            if let model::Owner::Implementation(owner) = definition.owner() {
                let Ok(index) = self
                    .implementations
                    .binary_search_by(|implementation| implementation.id().cmp(owner))
                else {
                    // Name the member whose impl is missing, as a hash
                    // alone names nothing a reader can find.
                    let path = definition.display_path().collect::<Vec<_>>().join("::");
                    return Err(Error::Extraction {
                        code: "implementation-owner-cardinality",
                        reason: format!(
                            "{} (the impl of `{}` in crate `{}`)",
                            owner.def_path_hash(),
                            path,
                            owner.unit().crate_name()
                        )
                        .into(),
                    });
                };
                let implementation = &self.implementations[index];
                if implementation
                    .associated_slice()
                    .binary_search(definition.id())
                    .is_err()
                {
                    return Err(Error::Extraction {
                        code: "implementation-owner-associated",
                        reason: definition.id().def_path_hash().into(),
                    });
                }
            }
        }
        for implementation in self.implementations.iter() {
            for associated in implementation.associated() {
                let Ok(index) = self
                    .definitions
                    .binary_search_by(|definition| definition.id().cmp(associated))
                else {
                    return Err(Error::Extraction {
                        code: "implementation-associated-cardinality",
                        reason: associated.def_path_hash().into(),
                    });
                };
                let definition = &self.definitions[index];
                if !implementation.retains_associated_owner(definition) {
                    return Err(Error::Extraction {
                        code: "implementation-associated-owner",
                        reason: associated.def_path_hash().into(),
                    });
                }
            }
        }
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn retains_support_provenance(
    outcome: &ledger::Support,
    definitions: &[model::Definition],
    implementations: &[model::Implementation],
) -> bool {
    match outcome.role() {
        ledger::SupportRole::Definition => definitions
            .binary_search_by(|definition| definition.id().cmp(outcome.provenance()))
            .is_ok(),
        ledger::SupportRole::Implementation => implementations
            .binary_search_by(|implementation| implementation.id().cmp(outcome.provenance()))
            .is_ok(),
    }
}

impl Graph {
    /// A hash names one definition, so the sorted search runs only when two
    /// identities share one.
    pub(crate) fn definition_index(&self, id: &identity::Definition) -> Option<usize> {
        let index = self.find_definition(id);
        match index {
            Some(index) => reads::definition(index),
            None => reads::absent_definition(id),
        }
        index
    }

    fn find_definition(&self, id: &identity::Definition) -> Option<usize> {
        let index = *self.lookup().definitions.get(id.def_path_hash())? as usize;
        if self.definitions.get(index)?.id() == id {
            return Some(index);
        }
        self.definitions
            .binary_search_by(|definition| definition.id().cmp(id))
            .ok()
    }

    pub(crate) fn implementation_index(&self, id: &identity::Definition) -> Option<usize> {
        let index = self.find_implementation(id);
        match index {
            Some(index) => reads::implementation(index),
            None => reads::absent_implementation(id),
        }
        index
    }

    fn find_implementation(&self, id: &identity::Definition) -> Option<usize> {
        let index = *self.lookup().implementations.get(id.def_path_hash())? as usize;
        if self.implementations.get(index)?.id() == id {
            return Some(index);
        }
        self.implementations
            .binary_search_by(|implementation| implementation.id().cmp(id))
            .ok()
    }

    /// The implementations of the trait `id`, in graph order.
    pub(crate) fn implementations_of(
        &self,
        id: &identity::Definition,
    ) -> impl Iterator<Item = &model::Implementation> {
        reads::group(reads::Group::Trait, id);
        self.implementation_group(&self.lookup().by_trait, id, trait_of)
    }

    /// The implementations whose self type is the nominal type `id`, at
    /// any arguments, in graph order.
    pub(crate) fn implementations_for(
        &self,
        id: &identity::Definition,
    ) -> impl Iterator<Item = &model::Implementation> {
        reads::group(reads::Group::SelfType, id);
        self.implementation_group(&self.lookup().by_self, id, nominal_self_of)
    }

    /// The implementations of the group in `groups` whose first one
    /// `named` names `id` for.
    fn implementation_group<'graph>(
        &'graph self,
        groups: &'graph Groups,
        id: &identity::Definition,
        named: fn(&model::Implementation) -> Option<&identity::Definition>,
    ) -> impl Iterator<Item = &'graph model::Implementation> {
        groups
            .get(id.def_path_hash())
            .into_iter()
            .flat_map(|groups| groups.iter())
            .find(|group| {
                group
                    .first()
                    .is_some_and(|first| named(&self.implementations[*first as usize]) == Some(id))
            })
            .map_or(&[][..], AsRef::as_ref)
            .iter()
            .map(|index| &self.implementations[*index as usize])
    }

    /// The implementations whose self type is one of their own parameters,
    /// as `impl<T: Display> ToString for T`, in graph order.
    pub(crate) fn blanket_implementations(&self) -> impl Iterator<Item = &model::Implementation> {
        reads::ledger(reads::Ledger::Blankets);
        self.blanket_indices()
            .iter()
            .map(|index| &self.implementations[*index as usize])
    }

    pub(crate) fn blanket_indices(&self) -> &[u32] {
        &self.lookup().blankets
    }

    /// The implementations relevant to the definition `id`, in graph order.
    pub(crate) fn relevant_implementations(
        &self,
        id: &identity::Definition,
    ) -> impl Iterator<Item = &model::Implementation> {
        reads::group(reads::Group::Relevant, id);
        let indices = self
            .lookup()
            .relevant
            .get(id.def_path_hash())
            .map_or(&[][..], AsRef::as_ref);
        indices
            .iter()
            .map(|index| &self.implementations[*index as usize])
            .filter(move |implementation| implementation.relevance().any(|actual| actual == id))
    }

    /// Each selected root alias with the crate it selects: its crate name
    /// and stable crate id, as its invocation records them. Where work on
    /// the graph is kept, not a read of it.
    pub fn root_crates(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        self.invocations.iter().flat_map(|invocation| {
            invocation.root_aliases.iter().map(|alias| {
                (
                    alias.as_ref(),
                    invocation.crate_name.as_ref(),
                    invocation.artifact.stable_crate_id.as_ref(),
                )
            })
        })
    }

    /// The unit of each definition, once each. Where work on the graph is
    /// kept, not a read of it.
    pub fn definition_units(&self) -> Vec<&Arc<identity::Unit>> {
        let mut seen = std::collections::HashSet::<*const identity::Unit>::new();
        self.definitions
            .iter()
            .map(|definition| definition.id().shared_unit())
            .filter(|unit| seen.insert(Arc::as_ptr(unit)))
            .collect()
    }

    /// Each definition's identity. Where work on the graph is kept, not a
    /// read of it.
    pub fn definition_ids(&self) -> impl Iterator<Item = &identity::Definition> {
        self.definitions.iter().map(model::Definition::id)
    }

    /// Each export's path. Where work on the graph is kept, not a read of
    /// it.
    pub fn export_keys(&self) -> impl Iterator<Item = &identity::Export> {
        self.spelled().iter().map(ledger::Path::key)
    }

    /// Each export's path with the definition it reaches, none for a path
    /// policy excluded or the compiler rejected. Where work on the graph is
    /// kept, not a read of it.
    pub fn export_targets(
        &self,
    ) -> impl Iterator<Item = (&identity::Export, Option<&identity::Definition>)> {
        self.spelled().iter().map(|path| match path {
            ledger::Path::Imported(export) => (export.key(), Some(export.target())),
            ledger::Path::Excluded { key, .. } | ledger::Path::Rejected { key, .. } => (key, None),
        })
    }

    /// Each definition's semantic identity, by its index, digested once for
    /// the graph and its copies.
    pub(crate) fn surface_definitions(&self) -> &[rawr_identity::Definition] {
        reads::ledger(reads::Ledger::Definitions);
        self.surface_identities()
    }

    /// Each implementation's semantic identity, by its index, digested
    /// once for the graph and its copies.
    pub(crate) fn surface_implementations(
        &self,
    ) -> &[rawr_import_vocabulary::surface::identity::Implementation] {
        reads::ledger(reads::Ledger::Implementations);
        self.lookup.implementations.get_or_init(|| {
            self.implementations
                .iter()
                .map(rawr_import_vocabulary::surface::identity::Implementation::of)
                .collect()
        })
    }

    fn surface_identities(&self) -> &[rawr_identity::Definition] {
        self.lookup.surface.get_or_init(|| {
            self.definitions
                .iter()
                .map(|definition| rawr_import_vocabulary::surface::identity::of(definition.id()))
                .collect()
        })
    }

    /// The semantic identity of `id`: the one digested for the graph when
    /// the graph defines it.
    pub(crate) fn surface_definition(
        &self,
        id: &identity::Definition,
    ) -> rawr_identity::Definition {
        // The identity of `id` either way, digested once when the graph
        // defines it: no read of the graph.
        self.find_definition(id)
            .and_then(|index| self.surface_identities().get(index).copied())
            .unwrap_or_else(|| rawr_import_vocabulary::surface::identity::of(id))
    }

    fn lookup(&self) -> &Lookup {
        self.lookup.lookup.get_or_init(|| {
            let mut lookup = Lookup::default();
            for (index, definition) in self.definitions.iter().enumerate() {
                lookup
                    .definitions
                    .entry(definition.id().def_path_hash().into())
                    .or_insert(index as u32);
            }
            let mut by_trait = std::collections::HashMap::<&str, Vec<Group<'_>>>::new();
            let mut by_self = std::collections::HashMap::<&str, Vec<Group<'_>>>::new();
            let mut relevant = std::collections::HashMap::<&str, Vec<u32>>::new();
            for (index, implementation) in self.implementations.iter().enumerate() {
                lookup
                    .implementations
                    .entry(implementation.id().def_path_hash().into())
                    .or_insert(index as u32);
                if let Some(id) = trait_of(implementation) {
                    let groups = by_trait.entry(id.def_path_hash()).or_default();
                    Group::add(groups, id, index as u32);
                }
                if let Some(id) = nominal_self_of(implementation) {
                    let groups = by_self.entry(id.def_path_hash()).or_default();
                    Group::add(groups, id, index as u32);
                }
                for id in implementation.relevance() {
                    let indices = relevant.entry(id.def_path_hash()).or_default();
                    if indices.last() != Some(&(index as u32)) {
                        indices.push(index as u32);
                    }
                }
            }
            lookup.blankets = self
                .implementations
                .iter()
                .enumerate()
                .filter(|(_, implementation)| {
                    matches!(implementation.self_type(),
                        model::Type::Parameter { owner, .. } if owner == implementation.id())
                })
                .map(|(index, _)| index as u32)
                .collect();
            lookup.by_trait = Group::seal(by_trait);
            lookup.by_self = Group::seal(by_self);
            lookup.relevant = relevant
                .into_iter()
                .map(|(hash, indices)| (hash.into(), indices.into_boxed_slice()))
                .collect();
            lookup
        })
    }
}

/// The implementations of one exact identity among those that share its
/// hash, while a [`Lookup`] is built.
struct Group<'graph> {
    id: &'graph identity::Definition,
    indices: Vec<u32>,
}

impl<'graph> Group<'graph> {
    /// Add the implementation `index` to the group in `groups` for `id`,
    /// or to a new one.
    fn add(groups: &mut Vec<Self>, id: &'graph identity::Definition, index: u32) {
        match groups.iter_mut().find(|group| group.id == id) {
            Some(group) => group.indices.push(index),
            None => groups.push(Self {
                id,
                indices: vec![index],
            }),
        }
    }

    fn seal(groups: std::collections::HashMap<&str, Vec<Self>>) -> Groups {
        groups
            .into_iter()
            .map(|(hash, groups)| {
                let groups = groups
                    .into_iter()
                    .map(|group| group.indices.into_boxed_slice())
                    .collect();
                (hash.into(), groups)
            })
            .collect()
    }
}

/// The trait `implementation` implements, when it is a trait impl.
fn trait_of(implementation: &model::Implementation) -> Option<&identity::Definition> {
    match implementation.trait_ref() {
        model::Trait::Trait { id, .. } => Some(id),
        _ => None,
    }
}

/// The nominal type `implementation` is for, when its self type is one.
fn nominal_self_of(implementation: &model::Implementation) -> Option<&identity::Definition> {
    match implementation.self_type() {
        model::Type::Definition { id, .. } => Some(id),
        _ => None,
    }
}

impl Invocation {
    /// The invocation these plain values name, as the pipeline correlated
    /// them from Cargo's unit and the compiler's handshake. They prove
    /// nothing: sealing checks only that no unit occurs twice.
    #[allow(
        clippy::too_many_arguments,
        reason = "the proof-bundle constructor requires every correlated invocation authority"
    )]
    #[must_use]
    pub fn new(
        package_id: Box<str>,
        root_aliases: Box<[Box<str>]>,
        target: Box<str>,
        target_kind: Box<str>,
        crate_types: Box<[Box<str>]>,
        crate_name: Box<str>,
        edition: Box<str>,
        compilation: Box<str>,
        host: Box<str>,
        selected_target: Box<str>,
        features: Box<[Box<str>]>,
        artifact: Artifact,
        compiler_commit: Box<str>,
        unit_correlation: Box<str>,
        unit_key: Box<str>,
        dependencies: Box<[Box<str>]>,
        sysroot: Box<[identity::Sysroot]>,
    ) -> Self {
        Self {
            package_id,
            root_aliases,
            target,
            target_kind,
            crate_types,
            crate_name,
            edition,
            compilation,
            host,
            selected_target,
            features,
            artifact,
            compiler_commit,
            unit_correlation,
            unit_key,
            dependencies,
            sysroot,
        }
    }

    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        retained.string(&self.package_id)?;
        retained.slice(&self.root_aliases)?;
        for value in &self.root_aliases {
            retained.string(value)?;
        }
        retained.string(&self.target)?;
        retained.string(&self.target_kind)?;
        retained.slice(&self.crate_types)?;
        for value in &self.crate_types {
            retained.string(value)?;
        }
        retained.string(&self.crate_name)?;
        retained.string(&self.edition)?;
        retained.string(&self.compilation)?;
        retained.string(&self.host)?;
        retained.string(&self.selected_target)?;
        retained.slice(&self.features)?;
        for value in &self.features {
            retained.string(value)?;
        }
        self.artifact.retain(retained)?;
        retained.string(&self.compiler_commit)?;
        retained.string(&self.unit_correlation)?;
        retained.string(&self.unit_key)?;
        retained.slice(&self.dependencies)?;
        for value in &self.dependencies {
            retained.string(value)?;
        }
        retained.slice(&self.sysroot)?;
        for sysroot in &self.sysroot {
            sysroot.retain(retained)?;
        }
        Some(())
    }
}

impl Artifact {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        retained.string(&self.digest)?;
        retained.string(&self.profile)?;
        retained.string(&self.crate_hash)?;
        retained.string(&self.stable_crate_id)
    }
}

impl Context {
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn fixture() -> Self {
        Self::fixture_with_universe(None)
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn fixture_with_universe(universe: Option<[u8; 32]>) -> Self {
        Self::fixture_with_universe_proof(universe, universe)
    }

    /// This fixture with other physical evidence: its metadata, build unit
    /// and resolution proof digests.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[must_use]
    pub fn with_physical(
        mut self,
        metadata: [u8; 32],
        build_unit: [u8; 32],
        resolution_proof: [u8; 32],
    ) -> Self {
        self.metadata = metadata;
        self.build_unit = build_unit;
        self.resolution_proof = resolution_proof;
        self
    }

    /// This fixture with the final lock `final_lock`.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[must_use]
    pub fn with_final_lock(mut self, final_lock: Option<[u8; 32]>) -> Self {
        self.final_lock = final_lock;
        self
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    fn fixture_with_universe_proof(universe: Option<[u8; 32]>, proof: Option<[u8; 32]>) -> Self {
        Self {
            graph_schema: 1,
            probe_schema: crate::extract::PROTOCOL,
            canonicalizer: CANONICALIZER_VERSION,
            metadata: [6; 32],
            build_unit: [9; 32],
            toolchain_channel: "nightly-2026-11-26".into(),
            compiler_commit: "6c709eb428d472a3c3d93681c1ba37d44a1c27cf".into(),
            cargo_commit: "ae8f06eb41b8c4a534d0f280f1b9d287f45ead73".into(),
            host: "aarch64-apple-darwin".into(),
            target: "aarch64-apple-darwin".into(),
            profile: "dev".into(),
            resolution_universe: universe.unwrap_or([0; 32]),
            resolution_proof: proof.unwrap_or([0; 32]),
            final_lock: universe,
            selections: Box::default(),
        }
    }

    pub fn compiler_commit(&self) -> &str {
        &self.compiler_commit
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    pub const fn probe_schema(&self) -> u32 {
        self.probe_schema
    }

    pub fn selected_package(&self, alias: &str) -> Option<&str> {
        self.selections
            .iter()
            .find(|selection| selection.alias.as_ref() == alias)
            .map(|selection| selection.package_id.as_ref())
    }

    pub fn has_selections(&self) -> bool {
        !self.selections.is_empty()
    }

    pub(crate) fn resolution_universe(&self) -> Option<[u8; 32]> {
        (self.resolution_universe != [0; 32]).then_some(self.resolution_universe)
    }

    /// This context, pinned as a complete resolution pins its own: by the
    /// `universe` it resolved in, as it resolves, and the bytes of the
    /// lockfile it settled, the package versions and sources the unit graph
    /// was resolved from, without the paths Cargo's metadata names, which
    /// move with each Rawr build's host directory. So the API read from
    /// shared tables names what the extraction that made them named.
    pub fn locked(mut self, universe: &[u8; 32], lock: &[u8]) -> Self {
        self.resolution_universe = *universe;
        self.final_lock = Some(Sha256::digest(lock).into());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::Account;
    use super::Error;
    use super::{retains_support_provenance, Artifact, Context, Graph, Invocation};
    use rawr_import_vocabulary::api::identity::{
        Authority, Compilation, Definition, Namespace, Package, Unit,
    };
    use rawr_import_vocabulary::api::ledger::{Support, SupportRole};

    fn invocation(unit_key: &str) -> Invocation {
        Invocation::new(
            "root 0.1.0 (path+root)".into(),
            Box::from([Box::<str>::from("root")]),
            "/root/Cargo.toml:lib".into(),
            "lib".into(),
            Box::from([Box::<str>::from("rlib")]),
            "root".into(),
            "2024".into(),
            "target".into(),
            "aarch64-apple-darwin".into(),
            "aarch64-apple-darwin".into(),
            Box::default(),
            Artifact {
                length: 1,
                digest: "11".repeat(32).into_boxed_str(),
                profile: "dev".into(),
                crate_hash: "crate-hash".into(),
                stable_crate_id: "1111111111111111".into(),
            },
            "6c709eb428d472a3c3d93681c1ba37d44a1c27cf".into(),
            "22".repeat(32).into_boxed_str(),
            unit_key.into(),
            Box::default(),
            Box::default(),
        )
    }

    fn identity(hash: &str) -> Definition {
        Definition::new(
            Unit::new(
                Authority::Cargo(Package::new(
                    "path+file:///fixture#fixture@0.1.0".into(),
                    "fixture".into(),
                    "0.1.0".into(),
                    "path+file:///fixture".into(),
                )),
                "fixture".into(),
                "lib".into(),
                "fixture".into(),
                Compilation::Target,
                Box::default(),
                "0000000000000001".into(),
            ),
            hash.into(),
            Namespace::Type,
        )
    }

    fn seal_with_context(context: &Context, allocation: &mut Account) -> super::Result<Graph> {
        Graph::seal(
            context,
            vec![invocation("unit-a"), invocation("unit-b")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            allocation,
        )
    }

    fn seal(allocation: &mut Account) -> super::Result<Graph> {
        seal_with_context(&Context::fixture(), allocation)
    }

    /// A graph an owner keeps is shared with each save, never copied (#1822).
    #[test]
    fn a_shared_graph_copies_no_ledger() {
        let mut allocation = Account::new();
        let graph = seal(&mut allocation).expect("graph seals");
        let shared = graph.share();
        assert!(std::sync::Arc::ptr_eq(
            &graph.invocations,
            &shared.invocations
        ));
        assert!(std::ptr::eq(
            graph.canonical_bytes().as_ptr(),
            shared.canonical_bytes().as_ptr()
        ));
        assert!(std::sync::Arc::ptr_eq(&graph.lookup, &shared.lookup));
        assert_eq!(shared.fingerprint(), graph.fingerprint());
    }

    /// A new build of the same API, as after a private field, frames the
    /// kept graph: the graph that build seals, sharing the kept ledgers.
    /// A build whose API differs is not framed (#1786).
    #[test]
    fn a_kept_graph_framed_by_a_build_of_the_same_api_is_the_graph_it_seals() {
        let rebuilt = |unit_key: &str| {
            let mut invocation = invocation(unit_key);
            invocation.artifact.digest = "33".repeat(32).into_boxed_str();
            invocation.artifact.crate_hash = "another-crate-hash".into();
            invocation
        };
        let mut allocation = Account::new();
        let kept = seal(&mut allocation).expect("graph seals");
        let invocations = vec![rebuilt("unit-a"), rebuilt("unit-b")];
        let sealed = Graph::seal(
            &Context::fixture(),
            invocations.clone(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            &mut Account::new(),
        )
        .expect("the new build's graph seals");
        let framed = kept
            .framed(
                &Context::fixture(),
                invocations,
                &super::semantic::Home::none(),
                &mut allocation,
            )
            .expect("framing fits")
            .expect("the same API frames");
        assert_ne!(framed.fingerprint(), kept.fingerprint());
        assert_eq!(framed.fingerprint(), sealed.fingerprint());
        assert_eq!(framed.canonical_bytes(), sealed.canonical_bytes());
        assert_eq!(framed.semantic_fingerprint(), kept.semantic_fingerprint());
        assert!(std::sync::Arc::ptr_eq(
            &framed.definitions,
            &kept.definitions
        ));
        assert!(std::sync::Arc::ptr_eq(&framed.lookup, &kept.lookup));
        let other = vec![invocation("unit-a"), invocation("unit-c")];
        assert!(kept
            .framed(
                &Context::fixture(),
                other,
                &super::semantic::Home::none(),
                &mut allocation,
            )
            .expect("framing fits")
            .is_none());
    }

    #[test]
    fn cross_universe_context_changes_api_fingerprint() {
        let mut first_allocation = Account::new();
        let first = seal_with_context(
            &Context::fixture_with_universe_proof(Some([1; 32]), Some([3; 32])),
            &mut first_allocation,
        )
        .expect("first universe graph seals");
        let mut second_allocation = Account::new();
        let second = seal_with_context(
            &Context::fixture_with_universe_proof(Some([1; 32]), Some([4; 32])),
            &mut second_allocation,
        )
        .expect("changed completed proof graph seals");
        let mut third_allocation = Account::new();
        let third = seal_with_context(
            &Context::fixture_with_universe_proof(Some([2; 32]), Some([4; 32])),
            &mut third_allocation,
        )
        .expect("changed base universe graph seals");

        assert_ne!(first.fingerprint(), second.fingerprint());
        assert_ne!(first.canonical_bytes(), second.canonical_bytes());
        assert_ne!(second.fingerprint(), third.fingerprint());
        assert_ne!(second.canonical_bytes(), third.canonical_bytes());
    }

    /// A captured graph holds its body once, in its stored form: its
    /// canonical encoding is its own head before the stored body, as a
    /// replay's is, and both encodings are the bytes encoding each whole
    /// document gives.
    #[test]
    fn a_captured_graph_holds_its_body_once_in_its_stored_form() {
        use sha2::Digest as _;
        #[derive(serde::Serialize)]
        struct Whole<C, I> {
            schema: u32,
            context: C,
            invocations: I,
            definitions: [u8; 0],
        }
        let context = Context::fixture();
        let invocations = vec![invocation("unit-a"), invocation("unit-b")];
        let home = super::semantic::Home::none();
        let mut account = Account::new();
        let raw = super::Raw::encode(
            &context,
            invocations.clone(),
            br#"{"definitions":[]}"#,
            std::sync::Arc::default(),
            &mut account,
        )
        .expect("the heads encode");
        let mut graph = Graph::seal_with_raw(raw, super::Ledgers::default(), &home, &mut account)
            .expect("the graph is captured");
        let canonical = serde_json::to_vec(&Whole {
            schema: 3,
            context: &context,
            invocations: &invocations,
            definitions: [],
        })
        .unwrap();
        let semantic = serde_json::to_vec(&Whole {
            schema: 3,
            context: super::semantic::Context(&context),
            invocations: super::semantic::Invocations(&invocations),
            definitions: [],
        })
        .unwrap();
        assert_eq!(&*graph.canonical_bytes(), &canonical[..]);
        assert!(graph.fingerprint == super::Fingerprint(sha2::Sha256::digest(&canonical).into()));
        assert!(graph.semantic_fingerprint == home.fingerprint([&semantic[..]]));
        let stored = graph.take_stored().expect("the stored form");
        assert_eq!(stored.canonical(), &semantic[..]);
        let buffer = stored.shared().expect("the stored form is one buffer");
        assert_eq!(&buffer[..], &*stored.encode().expect("the stored form"));
        assert!(matches!(
            &graph.canonical,
            super::canonical::Canonical::Framed { body, .. } if std::sync::Arc::ptr_eq(&body.buffer, &buffer)
        ));
    }

    #[test]
    fn raw_canonical_sealing_preserves_the_context_universe_through_publication() {
        let expected = [7; 32];
        let canonical = b"{\"context\":{\"resolution_universe\":\"fixture\"}}".to_vec();
        let raw = super::Raw::of(
            vec![invocation("unit-a"), invocation("unit-b")],
            canonical.clone(),
            canonical,
            Some(expected),
        );
        let mut allocation = Account::new();
        let captured = Graph::seal_with_raw(
            raw,
            super::Ledgers::default(),
            &super::semantic::Home::none(),
            &mut allocation,
        )
        .expect("raw canonical graph seals with its context universe");

        assert_eq!(captured.resolution_universe(), Some(&expected));
    }

    #[test]
    fn retained_graph_usage_is_history_independent_and_recounted() {
        let mut first = Account::new();
        let first = seal(&mut first).expect("the first graph seals");

        let mut second = Account::new();
        second.items(17).expect("history item charge fits");
        second.bytes(19).expect("history byte charge fits");
        let second = seal(&mut second).expect("the second graph seals");

        assert_eq!(first.fingerprint(), second.fingerprint());
        assert_eq!(first.retained.items, second.retained.items);
        assert_eq!(first.retained.bytes, second.retained.bytes);
        assert_eq!(
            first.recount_retained().map(|retained| retained.usage()),
            Some(first.retained)
        );
        assert_eq!(
            second.recount_retained().map(|retained| retained.usage()),
            Some(second.retained)
        );
        assert_ne!(first.transaction.items, second.transaction.items);
        assert_ne!(first.transaction.bytes, second.transaction.bytes);
    }

    #[test]
    fn retained_graph_categories_are_scalar_exact_and_allocation_free() {
        let mut allocation = Account::new();
        let graph = seal(&mut allocation).expect("the retained graph is measured");
        let evidence = graph
            .retained_evidence()
            .expect("the scalar categories recount exactly");

        assert_eq!(evidence.category_sum(), Some(evidence.total));
        assert_eq!(evidence.total, graph.retained);
        assert!(evidence.context.items > 0);
        assert!(evidence.invocation.items > 0);
        assert!(evidence.canonical.items > 0);
        assert!(!std::mem::needs_drop::<super::RetainedEvidence>());
    }

    #[test]
    fn duplicate_invocation_cardinality_rejects_without_a_tree_allocation() {
        let mut allocation = Account::new();
        let result = Graph::seal(
            &Context::fixture(),
            vec![invocation("duplicate"), invocation("duplicate")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            &mut allocation,
        );
        assert!(matches!(
            result,
            Err(Error::Extraction {
                code: "invocation-ledger-cardinality",
                ..
            })
        ));
    }

    #[test]
    fn support_role_rejects_orphan_definition_and_implementation_provenance() {
        let target = identity("target");
        let provenance = identity("orphan");
        for role in [SupportRole::Definition, SupportRole::Implementation] {
            let outcome = Support::Complete {
                id: target.clone(),
                provenance: provenance.clone(),
                role,
            };
            assert!(!retains_support_provenance(&outcome, &[], &[]));
            let rejected = Support::Rejected {
                id: target.clone(),
                provenance: provenance.clone(),
                role,
                reason: rawr_import_vocabulary::api::ledger::Reason::UnresolvedDefinition(
                    target.clone(),
                ),
                span: rawr_import_vocabulary::api::model::Span::new(
                    "fixture.rs".into(),
                    0,
                    1,
                    1,
                    0,
                    1,
                    1,
                ),
            };
            assert!(!retains_support_provenance(&rejected, &[], &[]));
        }
    }

    #[test]
    fn support_ledger_does_not_promote_body_only_dependencies() {
        let body_only = identity("body-only-method");
        let surface = identity("surface-owner");
        let body_local_constant = identity("body-local-constant");
        let unrelated = identity("unrelated-provenance");
        let support = [
            Support::Complete {
                id: surface.clone(),
                provenance: body_only.clone(),
                role: SupportRole::Definition,
            },
            Support::Complete {
                id: identity("unrelated-target"),
                provenance: unrelated,
                role: SupportRole::Definition,
            },
        ];

        let mut body_edges = support
            .iter()
            .filter(|outcome| outcome.provenance() == &body_only);
        let edge = body_edges
            .next()
            .expect("the public method retains its shape owner");
        assert_eq!(edge.id(), &surface);
        assert!(body_edges.next().is_none());
        assert!(support
            .iter()
            .all(|outcome| outcome.id() != &body_local_constant));
    }
}
