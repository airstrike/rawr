//! Exact Rawr-snapshot-bound symbolic bridge demand.

use std::io::{self, Write};

use serde::ser::SerializeSeq as _;
use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest as _, Sha256};

use rawr_import_vocabulary::surface::{application, identity, instance};

use crate::contract::{Classified, Contract};

pub mod adapter;
pub mod builder;
pub mod facade;
pub mod headers;
pub(crate) mod joined;
#[cfg(not(target_arch = "wasm32"))]
mod kept;
mod resolution;
mod stand_in;

pub use resolution::Resolution;

pub const SURFACE_SCHEMA: u32 = 8;

fn has_unresolved_structural_parameters(
    representability: &rawr_import_vocabulary::classify::representability::Representability,
) -> bool {
    use rawr_import_vocabulary::classify::representability::Representability;

    match representability {
        // A struct whose every parameter has a default is reached at that
        // instance, as palette's `Rgb` is `Rgb<Srgb, f32>`.
        Representability::Struct(plan) => plan.declaration_only(),
        Representability::Enum(plan) => !plan.parameters().is_empty(),
        _ => false,
    }
}

/// Each trait's members through its `Self` (`surface::member`) among the
/// outcomes of `contract`, which have their types only from an instance:
/// with none, rustc can't name the call or its output (E0282).
fn self_members(
    contract: &Contract<Classified>,
) -> std::collections::BTreeSet<identity::Implementation> {
    contract
        .outcomes()
        .filter_map(|outcome| outcome.identity().definition())
        .map(|definition| identity::Implementation::self_members(&definition))
        .collect()
}

/// Uninhabited marker proving canonical demand sealing completed.
///
/// ```compile_fail
/// let _ = rawr_import::Sealed {};
/// ```
pub enum Sealed {}

mod phase {
    pub trait Sealed {}
}

/// A closed phase accepted by [`Demand`].
pub trait Phase: phase::Sealed {}

impl phase::Sealed for Sealed {}
impl Phase for Sealed {}

/// Runner behavior carried by the compiler-owned demand brand.
pub trait Runner {
    /// Return whether the generated process must compile and evaluate snapshots.
    fn compile_snapshot(&self) -> bool;

    /// Borrow the exact compiler facade plan embedded into generated source.
    fn facade_plan(&self) -> Option<&[u8]> {
        None
    }
}

impl Runner for () {
    fn compile_snapshot(&self) -> bool {
        false
    }
}

/// SHA-256 identity of exact canonical Rawr source and manifest bytes.
///
/// ```compile_fail
/// let _ = rawr_import::surface::Snapshot([0; 32]);
/// ```
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Snapshot([u8; 32], SnapshotUsage);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
struct SnapshotUsage {
    items: usize,
    bytes: usize,
}

impl Serialize for Snapshot {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        rawr_import_vocabulary::hex::serialize(&self.0, serializer)
    }
}

/// Prospective bounded hasher for one canonically ordered Rawr snapshot.
pub struct SnapshotBuilder {
    digest: Sha256,
    entry: bool,
    /// Whether the entry package's features are framed, which they are
    /// before the first file.
    features: bool,
    /// Whether the named files are framed, which they are after the
    /// features and before the first file.
    named: bool,
    /// Whether the carried files are framed, which they are after the
    /// named files and before the first file.
    carried: bool,
    files: usize,
    previous: Option<Box<str>>,
    items: usize,
    bytes: usize,
    item_limit: usize,
    byte_limit: usize,
}

/// A snapshot file named by its path, its length and its contents' SHA-256,
/// which its readers read from disk and check: a crate module file the
/// program mounts, whose text the snapshot doesn't carry.
#[derive(Clone, Copy, Debug)]
pub struct Named<'a> {
    pub path: &'a str,
    pub length: usize,
    pub digest: &'a [u8; 32],
}

#[cfg(not(target_arch = "wasm32"))]
pub use kept::Kept;

/// SHA-256 identity of sorted symbolic bridge entries.
///
/// ```compile_fail
/// let _ = rawr_import::surface::Fingerprint([0; 32]);
/// ```
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Fingerprint([u8; 32]);

/// One positioned symbolic use selected by checked Rawr source.
///
/// ```compile_fail
/// let _ = rawr_import::surface::Entry {};
/// ```
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Entry {
    identity: identity::Identity,
    origin: Origin,
}

/// Exact Rawr use-site evidence retained in a sealed demand.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Origin {
    source: Box<str>,
    byte_start: u32,
    byte_end: u32,
}

/// One proof-backed local application and the use site that required it.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(crate) struct Applied {
    invocation: application::Invocation,
    origin: Origin,
}

/// The distinct applications a runner is built from, without use sites.
fn unique_applications(applied: &[Applied]) -> Vec<&application::Invocation> {
    let mut unique = applied
        .iter()
        .map(|applied| &applied.invocation)
        .collect::<Vec<_>>();
    unique.sort_unstable();
    unique.dedup();
    unique
}

/// A phase-indexed immutable symbolic bridge demand.
///
/// Sealed demands are inspection evidence only. They deliberately expose no
/// executable authority:
///
/// ```compile_fail
/// # fn cannot_execute<B>(demand: &rawr_import::Demand<rawr_import::Sealed, B>) {
/// let _authority = demand.authority();
/// # }
/// ```
///
/// ```compile_fail
/// # fn clone_demand<B>(demand: &rawr_import::Demand<rawr_import::Sealed, B>) {
/// let _: rawr_import::Demand<rawr_import::Sealed, B> = demand.clone();
/// # }
/// ```
///
/// ```compile_fail
/// # fn erase_brand<B>(demand: rawr_import::Demand<rawr_import::Sealed, B>)
/// #     -> rawr_import::Demand<rawr_import::Sealed, ()> {
/// demand
/// # }
/// ```
pub struct Demand<P: Phase, B> {
    _brand: B,
    runner: Option<Inputs>,
    contract: crate::contract::fingerprint::Fingerprint,
    /// What the API the contract classified means (`api::semantic::Home`).
    api: crate::api::Fingerprint,
    snapshot: Snapshot,
    entries: Box<[Entry]>,
    plans: Box<[adapter::Plan]>,
    canonical: Box<[u8]>,
    fingerprint: Fingerprint,
    _allocation: crate::contract::Allocation,
    phase: std::marker::PhantomData<fn() -> P>,
}

/// A sealed demand's parts, consumed into one generation request: the
/// generator reads its plans, uses and surface identity through the plain
/// readers below and holds nothing else of it.
pub struct Request<B> {
    pub(crate) _brand: B,
    pub(crate) runner: Option<Inputs>,
    pub(crate) contract: crate::contract::fingerprint::Fingerprint,
    /// What the classified API means: a runner built for it serves any
    /// request over the same meaning and program (`bridge::Meaning`).
    pub(crate) api: crate::api::Fingerprint,
    pub(crate) snapshot: Snapshot,
    pub(crate) entries: Box<[Entry]>,
    pub(crate) plans: Box<[adapter::Plan]>,
    pub(crate) canonical: Box<[u8]>,
    pub(crate) fingerprint: Fingerprint,
    pub(crate) allocation: crate::contract::Allocation,
}

impl<B> Request<B> {
    /// The adapters' plans, in the order the runner's table holds them.
    #[must_use]
    pub fn plans(&self) -> &[adapter::Plan] {
        &self.plans
    }

    /// The sorted, deduplicated symbolic uses the plans serve.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The bridge-surface identity, independent of Rawr body bytes.
    #[must_use]
    pub const fn fingerprint(&self) -> Fingerprint {
        self.fingerprint
    }

    /// The fingerprint of the classified contract the request was sealed
    /// under.
    #[must_use]
    pub const fn contract(&self) -> crate::contract::fingerprint::Fingerprint {
        self.contract
    }

    /// What the classified API means (`bridge::Meaning`).
    #[must_use]
    pub const fn api(&self) -> crate::api::Fingerprint {
        self.api
    }

    /// The Rawr snapshot the request is bound to.
    #[must_use]
    pub const fn snapshot(&self) -> Snapshot {
        self.snapshot
    }

    /// The request's canonical encoding.
    #[must_use]
    pub fn canonical(&self) -> &[u8] {
        &self.canonical
    }

    /// The contract allocation the request retains.
    #[must_use]
    pub const fn allocation(&self) -> &crate::contract::Allocation {
        &self.allocation
    }

    /// Whether the request owns its runner's inputs (`Demand::own_runner`)
    /// instead of reading its runner's callbacks.
    #[must_use]
    pub const fn owns_runner(&self) -> bool {
        self.runner.is_some()
    }

    /// Bind the request to the Rawr source `snapshot` captured, which a new
    /// process of the same executable starts from (D553.6). The demand
    /// stays the one the runner was built for.
    pub fn rebind_snapshot(&mut self, snapshot: &crate::supervisor::snapshot::Bytes) {
        self.snapshot = snapshot.snapshot();
    }
}

impl<B: Runner> Request<B> {
    /// Whether the runner compiles the program's snapshot: the owned
    /// inputs' choice, or else the runner's callback.
    pub fn compile_snapshot(&self) -> bool {
        match &self.runner {
            Some(inputs) => inputs.compile_snapshot,
            None => self._brand.compile_snapshot(),
        }
    }

    /// The facade's bindings plan the runner renders: the owned inputs'
    /// copy, or else the runner's callback's.
    pub fn facade_plan(&self) -> Option<&[u8]> {
        match &self.runner {
            Some(inputs) => Some(&inputs.facade),
            None => self._brand.facade_plan(),
        }
    }
}

/// The runner inputs a sealed demand owns in place of its runner's
/// callbacks: whether the runner compiles the program's snapshot, and its
/// own copy of the facade's bindings plan.
pub(crate) struct Inputs {
    compile_snapshot: bool,
    facade: Box<[u8]>,
}

#[cfg(feature = "test-fixtures")]
impl<B> Request<B> {
    pub fn fixture(brand: B, limits: &rawr_import_vocabulary::limits::Limits) -> Self {
        let contract = crate::contract::fingerprint::Fingerprint([0x43; 32]);
        Self {
            _brand: brand,
            runner: None,
            contract,
            api: crate::api::Fingerprint::from_bytes([0x41; 32]),
            snapshot: Snapshot::from_rawr_digest([0x53; 32]),
            entries: Box::default(),
            plans: Box::default(),
            canonical: Box::default(),
            fingerprint: Fingerprint([0x46; 32]),
            allocation: crate::contract::Allocation::fixture(contract, limits),
        }
    }

    /// This fixture bound to the Rawr snapshot `snapshot`.
    #[must_use]
    pub fn with_snapshot(mut self, snapshot: Snapshot) -> Self {
        self.snapshot = snapshot;
        self
    }
}

/// Contract-bound capability used by the Rawr Engine to seal one demand.
pub struct Compiler<'contract, B> {
    brand: B,
    contract: &'contract Contract<Classified>,
    snapshot: Snapshot,
    entries: Vec<Entry>,
    builders: Vec<builder::Plan>,
    applications: Vec<Applied>,
    allocation: crate::contract::Allocation,
    event_projection: Option<crate::profile::contract::EventProjectionRules>,
    item_limit: usize,
    byte_limit: usize,
    /// The contract's [`self_members`], found once, at the first identity
    /// the compiler asks about.
    self_members: std::cell::OnceCell<std::collections::BTreeSet<identity::Implementation>>,
    /// The instances the floor holds at a trait's stand-in beside the
    /// program's own (D1156.3), which [`Compiler::seal`] adds to its
    /// entries. They stay apart before that, so [`Compiler::last_identity`]
    /// names the program's use.
    anticipated: Vec<Entry>,
    /// The contract's traits with a stand-in, found once, at the first
    /// instance a stand-in could fill.
    stand_ins: std::cell::OnceCell<stand_in::Traits>,
    /// The program's impls of crates' traits its build carries for its
    /// mirrors ([`Compiler::carry`]), which prove a bound at an instance
    /// of its types (D1159).
    carried: Vec<joined::Goal>,
}

/// A classified outcome of a contract and a selector it takes, as only
/// [`Contract::accept`] makes: the one way an imported item enters a
/// demand. Every identity a [`Compiler`] holds is made from one, so each
/// names an outcome of the compiler's own contract.
#[derive(Clone, Debug)]
pub struct Accepted<'contract> {
    outcome: crate::classify::Outcome<'contract>,
    selector: rawr_identity::Selector,
}

impl<'contract> Accepted<'contract> {
    /// The classified outcome.
    #[must_use]
    pub const fn outcome(&self) -> crate::classify::Outcome<'contract> {
        self.outcome
    }

    /// The selector the outcome takes.
    #[must_use]
    pub const fn selector(&self) -> &rawr_identity::Selector {
        &self.selector
    }

    pub(crate) fn into_parts(
        self,
    ) -> (crate::classify::Outcome<'contract>, rawr_identity::Selector) {
        (self.outcome, self.selector)
    }

    /// The accepted selector as a compile-time-only function item operand
    /// at the formal `position`: the outcome's function itself, or, given
    /// an `instance`, a generic function at the types it gives its
    /// parameters, as iced's `window::close::<Message>` passed as
    /// `and_then(window::close)`.
    #[must_use]
    pub fn into_function_item(
        self,
        position: u32,
        instance: Option<instance::Arguments>,
    ) -> instance::FunctionItem {
        let identity = match instance {
            None => self.outcome.identity().selected(self.selector),
            Some(instance) => self
                .outcome
                .identity()
                .instantiated(self.selector, instance),
        };
        instance::FunctionItem::new(position, identity)
    }
}

#[derive(Serialize)]
struct Canonical<'a> {
    schema: u32,
    #[serde(with = "rawr_import_vocabulary::hex")]
    contract: &'a [u8; 32],
    snapshot: Snapshot,
    entries: &'a [Entry],
    builders: &'a [builder::Plan],
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    applications: &'a [Applied],
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredCanonical {
    schema: u32,
    #[serde(with = "rawr_import_vocabulary::hex")]
    contract: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    snapshot: [u8; 32],
    entries: Box<[Entry]>,
    builders: Box<[builder::Plan]>,
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    applications: Box<[Applied]>,
}

#[derive(Serialize)]
struct SurfaceCanonical<'a> {
    schema: u32,
    #[serde(with = "rawr_import_vocabulary::hex")]
    contract: &'a [u8; 32],
    entries: UniqueIdentities<'a>,
    builders: &'a [builder::Plan],
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    applications: Vec<&'a application::Invocation>,
}

/// A demand's native items, each once, without the use sites that named
/// them: what a runner is built from.
#[derive(Clone, Copy)]
pub struct UniqueIdentities<'a>(pub &'a [Entry]);

/// Counts canonical bytes; `overflow` marks a checked-arithmetic failure only.
/// The byte target is compared afterwards and recorded, never refused.
struct Measured {
    bytes: usize,
    overflow: bool,
}

struct Hashed {
    digest: Sha256,
    bytes: usize,
    overflow: bool,
}

impl Snapshot {
    /// Promote an exact Rawr-owned source digest into importer snapshot evidence.
    ///
    /// The Rawr Engine is responsible for deriving these bytes from its opaque
    /// revalidatable snapshot. Admission separately checks the exact files
    /// named by bound snapshot transport for freshness.
    #[must_use]
    pub const fn from_rawr_digest(digest: [u8; 32]) -> Self {
        Self(digest, SnapshotUsage { items: 0, bytes: 0 })
    }

    /// Start exact, length-framed hashing of canonically ordered Rawr inputs.
    #[must_use]
    pub fn builder(limits: &rawr_import_vocabulary::limits::Limits) -> SnapshotBuilder {
        SnapshotBuilder {
            digest: Sha256::new(),
            entry: false,
            features: false,
            named: false,
            carried: false,
            files: 0,
            previous: None,
            items: 0,
            bytes: 0,
            item_limit: limits.items,
            byte_limit: limits.json_bytes,
        }
    }

    /// Borrow the exact digest bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Independently inspect retained snapshot entry and file ownership.
    #[must_use]
    pub const fn driver_retained_usage(&self) -> (usize, usize) {
        (self.1.items, self.1.bytes)
    }
}

impl SnapshotBuilder {
    /// Bind the exact application entry target before retaining input files.
    ///
    /// The path, item and byte targets are accounting; crossing one is
    /// recorded on the surface account and the entry is still retained.
    /// Checked-arithmetic overflow stays terminal.
    pub fn entry(&mut self, path: &str) -> Result<(), Error> {
        if self.entry || self.items != 0 {
            return Err(Error::SnapshotOrder);
        }
        let path_length = u64::try_from(path.len()).map_err(|_| Error::SnapshotOrder)?;
        let items = self.items.checked_add(1).ok_or(Error::Limit {
            resource: "snapshot retained items",
            limit: self.item_limit,
            actual: usize::MAX,
        })?;
        let mut digest = self.digest.clone();
        digest.update(b"rawr.snapshot.entry/v4");
        digest.update(path_length.to_le_bytes());
        digest.update(path.as_bytes());
        self.digest = digest;
        self.entry = true;
        self.items = items;
        self.bytes = path.len();
        Ok(())
    }

    /// Bind the entry package's configuration, after the entry and before
    /// any file: the features Cargo enabled and the options rustc sets, as
    /// `rustc --print cfg` lines. A snapshot that binds none has none.
    pub fn features<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) -> Result<(), Error> {
        if !self.entry {
            return Err(Error::MissingEntry);
        }
        if self.features || self.named || self.files != 0 {
            return Err(Error::SnapshotOrder);
        }
        let names = names.into_iter().collect::<Vec<_>>();
        let bytes = names
            .iter()
            .try_fold(self.bytes, |bytes, name| bytes.checked_add(name.len()))
            .ok_or(Error::Limit {
                resource: "snapshot retained bytes",
                limit: self.byte_limit,
                actual: usize::MAX,
            })?;
        let count = u64::try_from(names.len()).map_err(|_| Error::SnapshotOrder)?;
        let mut digest = self.digest.clone();
        digest.update(count.to_le_bytes());
        for name in names {
            let length = u64::try_from(name.len()).map_err(|_| Error::SnapshotOrder)?;
            digest.update(length.to_le_bytes());
            digest.update(name.as_bytes());
        }
        self.digest = digest;
        self.features = true;
        self.bytes = bytes;
        Ok(())
    }

    /// Bind the files named by their contents' digest, after the features
    /// and before any file: their count, then each one's path, length and
    /// digest, in canonical path order. A snapshot that binds none has none.
    pub fn named<'a>(&mut self, files: impl IntoIterator<Item = Named<'a>>) -> Result<(), Error> {
        if !self.entry {
            return Err(Error::MissingEntry);
        }
        if !self.features {
            self.features([])?;
        }
        if self.named || self.carried || self.files != 0 {
            return Err(Error::SnapshotOrder);
        }
        let files = files.into_iter().collect::<Vec<_>>();
        if files.windows(2).any(|pair| pair[0].path >= pair[1].path) {
            return Err(Error::SnapshotOrder);
        }
        let overflow = Error::Limit {
            resource: "snapshot retained bytes",
            limit: self.byte_limit,
            actual: usize::MAX,
        };
        let bytes = files
            .iter()
            .try_fold(self.bytes, |bytes, file| {
                bytes.checked_add(file.path.len())?.checked_add(40)
            })
            .ok_or(overflow)?;
        let items = self.items.checked_add(files.len()).ok_or(Error::Limit {
            resource: "snapshot retained items",
            limit: self.item_limit,
            actual: usize::MAX,
        })?;
        let count = u64::try_from(files.len()).map_err(|_| Error::SnapshotOrder)?;
        let mut digest = self.digest.clone();
        digest.update(count.to_le_bytes());
        for file in files {
            let path_length = u64::try_from(file.path.len()).map_err(|_| Error::SnapshotOrder)?;
            let length = u64::try_from(file.length).map_err(|_| Error::SnapshotOrder)?;
            digest.update(path_length.to_le_bytes());
            digest.update(file.path.as_bytes());
            digest.update(length.to_le_bytes());
            digest.update(file.digest);
        }
        self.digest = digest;
        self.named = true;
        self.items = items;
        self.bytes = bytes;
        Ok(())
    }

    /// Bind the files carried as inputs no save changes, after the named
    /// files and before any file: their count, then each one's path and
    /// contents, in canonical path order. Their bound contents are the
    /// input, whatever the file holds later. A snapshot that binds none
    /// has none.
    pub fn carried<'a>(
        &mut self,
        files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    ) -> Result<(), Error> {
        if !self.entry {
            return Err(Error::MissingEntry);
        }
        if !self.named {
            self.named([])?;
        }
        if self.carried || self.files != 0 {
            return Err(Error::SnapshotOrder);
        }
        let files = files.into_iter().collect::<Vec<_>>();
        if files.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
            return Err(Error::SnapshotOrder);
        }
        let overflow = Error::Limit {
            resource: "snapshot retained bytes",
            limit: self.byte_limit,
            actual: usize::MAX,
        };
        let bytes = files
            .iter()
            .try_fold(self.bytes, |bytes, (path, contents)| {
                bytes.checked_add(path.len())?.checked_add(contents.len())
            })
            .ok_or(overflow)?;
        let items = self.items.checked_add(files.len()).ok_or(Error::Limit {
            resource: "snapshot retained items",
            limit: self.item_limit,
            actual: usize::MAX,
        })?;
        let count = u64::try_from(files.len()).map_err(|_| Error::SnapshotOrder)?;
        let mut digest = self.digest.clone();
        digest.update(count.to_le_bytes());
        for (path, contents) in files {
            let path_length = u64::try_from(path.len()).map_err(|_| Error::SnapshotOrder)?;
            let length = u64::try_from(contents.len()).map_err(|_| Error::SnapshotOrder)?;
            digest.update(path_length.to_le_bytes());
            digest.update(path.as_bytes());
            digest.update(length.to_le_bytes());
            digest.update(contents);
        }
        self.digest = digest;
        self.carried = true;
        self.items = items;
        self.bytes = bytes;
        Ok(())
    }

    /// Retain one exact canonical path and its already-captured bytes.
    pub fn file(&mut self, path: &str, contents: &[u8]) -> Result<(), Error> {
        if !self.entry {
            return Err(Error::MissingEntry);
        }
        if !self.carried {
            self.carried([])?;
        }
        if self
            .previous
            .as_deref()
            .is_some_and(|previous| previous >= path)
        {
            return Err(Error::SnapshotOrder);
        }
        let items = self.items.checked_add(1).ok_or(Error::Limit {
            resource: "snapshot retained items",
            limit: self.item_limit,
            actual: usize::MAX,
        })?;
        let files = self.files.checked_add(1).ok_or(Error::Limit {
            resource: "snapshot source inputs",
            limit: self.item_limit,
            actual: usize::MAX,
        })?;
        let bytes = self
            .bytes
            .checked_add(path.len())
            .and_then(|bytes| bytes.checked_add(contents.len()))
            .ok_or(Error::Limit {
                resource: "snapshot retained bytes",
                limit: self.byte_limit,
                actual: usize::MAX,
            })?;
        let path_length = u64::try_from(path.len()).map_err(|_| Error::SnapshotOrder)?;
        let content_length = u64::try_from(contents.len()).map_err(|_| Error::SnapshotOrder)?;
        let mut retained = String::new();
        retained
            .try_reserve_exact(path.len())
            .map_err(|_| Error::Allocation)?;
        retained.push_str(path);
        let mut digest = self.digest.clone();
        digest.update(path_length.to_le_bytes());
        digest.update(path.as_bytes());
        digest.update(content_length.to_le_bytes());
        digest.update(contents);
        self.digest = digest;
        self.previous = Some(retained.into_boxed_str());
        self.items = items;
        self.files = files;
        self.bytes = bytes;
        Ok(())
    }

    /// Seal the exact snapshot digest after at least one source input.
    pub fn seal(self) -> Result<Snapshot, Error> {
        if !self.entry {
            return Err(Error::MissingEntry);
        }
        if self.files == 0 {
            return Err(Error::EmptySnapshot);
        }
        Ok(Snapshot(
            self.digest.finalize().into(),
            SnapshotUsage {
                items: self.items,
                bytes: self.bytes,
            },
        ))
    }
}

impl Origin {
    /// The origin of an entry the configuration makes, which no use site
    /// names (`stand_in::configured`).
    fn configured() -> Self {
        Self {
            source: Box::default(),
            byte_start: 0,
            byte_end: 0,
        }
    }

    /// Promote one checked Rawr use-site range into bounded demand evidence.
    pub fn checked(source: &str, byte_start: u32, byte_end: u32) -> Result<Self, Error> {
        Self::validate(byte_start, byte_end)?;
        Self::retain(source, byte_start, byte_end)
    }

    /// Prove the half-open range.
    fn validate(byte_start: u32, byte_end: u32) -> Result<(), Error> {
        if byte_start > byte_end {
            return Err(Error::InvalidOrigin);
        }
        Ok(())
    }

    fn retain(source: &str, byte_start: u32, byte_end: u32) -> Result<Self, Error> {
        let mut retained = String::new();
        retained
            .try_reserve_exact(source.len())
            .map_err(|_| Error::Allocation)?;
        retained.push_str(source);
        Ok(Self {
            source: retained.into_boxed_str(),
            byte_start,
            byte_end,
        })
    }

    /// Return the canonical Rawr source identity.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Return the half-open byte range in the checked Rawr source.
    #[must_use]
    pub const fn byte_range(&self) -> std::ops::Range<u32> {
        self.byte_start..self.byte_end
    }
}

fn entry_retained_bytes(identity: Option<usize>, source_bytes: usize) -> Option<usize> {
    let identity_dynamic = identity?.checked_sub(std::mem::size_of::<identity::Identity>())?;
    std::mem::size_of::<Entry>()
        .checked_add(identity_dynamic)?
        .checked_add(source_bytes)
}

impl Contract<Classified> {
    /// The outcome `base` names, when it takes `selector`.
    #[must_use]
    pub fn accept(
        &self,
        base: &identity::Identity,
        selector: &rawr_identity::Selector,
    ) -> Option<Accepted<'_>> {
        let outcome = self.outcome(base)?;
        outcome
            .representability()
            .contains_selector(outcome.identity().selector(), selector)
            .then(|| Accepted {
                outcome,
                selector: selector.clone(),
            })
    }

    /// The outcome an identity a [`Compiler`] admitted names. Each was made
    /// from one of this contract's outcomes ([`Accepted`],
    /// [`Compiler::require`]), or replayed from a demand whose identities
    /// were each found here first ([`Demand::replay_cached`]).
    pub(crate) fn admitted(&self, identity: &identity::Identity) -> crate::classify::Outcome<'_> {
        self.outcome(identity)
            .expect("an admitted identity names an outcome of its own contract")
    }

    /// Bind symbolic demand collection to this contract and one exact snapshot.
    pub fn compiler<B>(
        &self,
        brand: B,
        snapshot: Snapshot,
        limits: &rawr_import_vocabulary::limits::Limits,
    ) -> Result<Compiler<'_, B>, Error> {
        let allocation = self.allocation(limits)?;
        self.compiler_with_allocation(brand, snapshot, limits, allocation)
    }

    /// Continue demand compilation from Rawr's exact facade allocation proof.
    pub fn compiler_with_allocation<B>(
        &self,
        brand: B,
        snapshot: Snapshot,
        limits: &rawr_import_vocabulary::limits::Limits,
        mut allocation: crate::contract::Allocation,
    ) -> Result<Compiler<'_, B>, Error> {
        if !allocation.matches(self.fingerprint()) {
            return Err(Error::ForeignAllocation);
        }
        allocation.retain(snapshot.1.items, snapshot.1.bytes)?;
        Ok(Compiler {
            brand,
            contract: self,
            snapshot,
            entries: Vec::new(),
            builders: Vec::new(),
            applications: Vec::new(),
            allocation,
            event_projection: None,
            item_limit: limits.items,
            byte_limit: limits.json_bytes,
            self_members: std::cell::OnceCell::new(),
            anticipated: Vec::new(),
            stand_ins: std::cell::OnceCell::new(),
            carried: Vec::new(),
        })
    }
}

impl<'contract, B> Compiler<'contract, B> {
    /// Whether `identity` is a trait's member through its `Self`
    /// ([`self_members`]).
    fn needs_instance(&self, implementation: Option<identity::Implementation>) -> bool {
        implementation.is_some_and(|implementation| {
            self.self_members
                .get_or_init(|| self_members(self.contract))
                .contains(&implementation)
        })
    }

    /// Bind the exact selected profile projection rule used only to prove a
    /// mapper-bearing invocation. This does not install a facade projection.
    pub fn with_event_projection_rules(
        mut self,
        rules: crate::profile::contract::EventProjectionRules,
    ) -> Result<Self, Error> {
        if self.event_projection.replace(rules).is_some() {
            return Err(Error::InstanceMismatch);
        }
        Ok(self)
    }

    /// Retain one checked symbolic consuming-builder replay. No native receiver
    /// or runner-local handle enters durable Rawr state.
    pub fn require_builder(&mut self, plan: builder::Plan) -> Result<(), Error> {
        for step in plan.steps() {
            let identity = step.entry().identity();
            if !self
                .contract
                .accept(identity, identity.selector())
                .is_some_and(|accepted| accepted.outcome.representability().is_demandable())
            {
                return Err(Error::NotDemandable);
            }
        }
        self.allocation
            .retain_checked(Some(1), plan.retained_bytes())?;
        self.builders
            .try_reserve(1)
            .map_err(|_| Error::Allocation)?;
        self.builders.push(plan);
        Ok(())
    }

    /// Retain one compiler-checked symbolic entry: `outcome` itself.
    pub fn require(
        &mut self,
        outcome: crate::classify::Outcome<'contract>,
        origin: Origin,
    ) -> Result<(), Error> {
        let identity = outcome.identity().to_identity();
        if !outcome
            .representability()
            .contains_selector(identity.selector(), identity.selector())
        {
            return Err(Error::NotDemandable);
        }
        if has_unresolved_structural_parameters(outcome.representability())
            || self.needs_instance(identity.implementation())
        {
            return Err(Error::UnconstrainedGeneric);
        }
        if !outcome.representability().is_demandable() {
            return Err(Error::NotDemandable);
        }
        let bytes = entry_retained_bytes(identity.checked_retained_bytes(), origin.source.len());
        self.allocation.retain_checked(Some(1), bytes)?;
        self.entries.try_reserve(1).map_err(|_| Error::Allocation)?;
        self.entries.push(Entry { identity, origin });
        Ok(())
    }

    /// Retain one proof-backed local application at its Rawr use site. It
    /// is not a classified selector: its plan comes from the application.
    pub fn require_application(
        &mut self,
        application: &application::Application,
        source: &str,
        byte_start: u32,
        byte_end: u32,
    ) -> Result<(), Error> {
        Origin::validate(byte_start, byte_end)?;
        let invocation = application.invocation().clone();
        let bytes = serde_json::to_vec(&invocation)
            .map_err(|_| Error::Encoding)?
            .len()
            .checked_add(source.len());
        self.allocation.retain_checked(Some(1), bytes)?;
        self.applications
            .try_reserve(1)
            .map_err(|_| Error::Allocation)?;
        let origin = Origin::retain(source, byte_start, byte_end)?;
        self.applications.push(Applied { invocation, origin });
        Ok(())
    }

    /// Validate, charge, then own one selector and Rawr origin exactly once.
    pub fn require_selected(
        &mut self,
        accepted: Accepted<'contract>,
        source: &str,
        byte_start: u32,
        byte_end: u32,
    ) -> Result<(), Error> {
        let (outcome, selector) = accepted.into_parts();
        let base = outcome.identity();
        if has_unresolved_structural_parameters(outcome.representability())
            || self.needs_instance(base.implementation())
        {
            return Err(Error::UnconstrainedGeneric);
        }
        Origin::validate(byte_start, byte_end)?;
        let bytes = entry_retained_bytes(base.checked_retained_bytes_with(&selector), source.len());
        self.allocation.retain_checked(Some(1), bytes)?;
        self.entries.try_reserve(1).map_err(|_| Error::Allocation)?;
        let identity = base.selected(selector);
        let origin = Origin::retain(source, byte_start, byte_end)?;
        self.entries.push(Entry { identity, origin });
        Ok(())
    }

    /// Retain one compiler-checked concrete generic or callable instance.
    pub fn require_instance(
        &mut self,
        accepted: Accepted<'contract>,
        mut instance: instance::Arguments,
        source: &str,
        byte_start: u32,
        byte_end: u32,
    ) -> Result<(), Error> {
        let (outcome, selector) = accepted.into_parts();
        let base = outcome.identity();
        // A generic struct's constructor at the types its use infers, and
        // a generic enum's variant at the types of the value it matches.
        let structure = matches!(
            (outcome.representability(), &selector),
            (
                rawr_import_vocabulary::classify::representability::Representability::Struct(_),
                rawr_identity::Selector::StructConstructor(_)
                    | rawr_identity::Selector::StructField(_)
            ) | (
                rawr_import_vocabulary::classify::representability::Representability::Enum(_),
                rawr_identity::Selector::EnumVariant { .. }
            )
        );
        if (!structure || instance.types().is_empty())
            && has_unresolved_structural_parameters(outcome.representability())
        {
            return Err(Error::UnconstrainedGeneric);
        }
        instance.matches(outcome.representability())?;
        if !structure {
            validate_function_items(
                self.contract,
                outcome,
                &mut instance,
                self.event_projection.as_ref(),
            )?;
        }
        let predicates = predicate_proofs(self.contract, outcome, &instance)?;
        instance.seal_predicates(predicates);
        Origin::validate(byte_start, byte_end)?;
        let standing = if structure {
            Vec::new()
        } else {
            self.standing_in(outcome, &instance)
        };
        let retained = base
            .checked_retained_bytes_with_instance(&selector, &instance)
            .and_then(|bytes| bytes.checked_add(source.len()))
            .ok_or(Error::Limit {
                resource: "surface instance retained bytes",
                limit: self.byte_limit,
                actual: usize::MAX,
            })?;
        self.allocation.retain_checked(Some(1), Some(retained))?;
        self.entries.try_reserve(1).map_err(|_| Error::Allocation)?;
        let origin = Origin::retain(source, byte_start, byte_end)?;
        for instance in standing {
            self.anticipate(outcome, &selector, instance, &origin);
        }
        let identity = base.instantiated(selector, instance);
        self.entries.push(Entry { identity, origin });
        Ok(())
    }

    /// The instances of `outcome` at a trait's stand-in that `instance`,
    /// a use the program makes, anticipates ([`stand_in::Traits`]).
    fn standing_in(
        &self,
        outcome: crate::classify::Outcome<'contract>,
        instance: &instance::Arguments,
    ) -> Vec<instance::Arguments> {
        let Some(item) = instance.form(outcome.representability()) else {
            return Vec::new();
        };
        self.stand_ins
            .get_or_init(|| stand_in::Traits::of(self.contract))
            .positions(item.signature(), instance.types())
            .into_iter()
            .filter_map(|(position, stand_in)| instance.standing_in(position, stand_in))
            .collect()
    }

    /// Hold `instance` of `outcome` at a trait's stand-in beside the use at
    /// `origin` that anticipates it, once its bounds are proven as a use's
    /// are. One the contract can't prove, or the demand's limits can't
    /// hold, is left out: the use it would serve misses the runner, as it
    /// did before anything anticipated it.
    fn anticipate(
        &mut self,
        outcome: crate::classify::Outcome<'contract>,
        selector: &rawr_identity::Selector,
        mut instance: instance::Arguments,
        origin: &Origin,
    ) {
        if instance.matches(outcome.representability()).is_err() {
            return;
        }
        let Ok(predicates) = predicate_proofs(self.contract, outcome, &instance) else {
            return;
        };
        instance.seal_predicates(predicates);
        let base = outcome.identity();
        let Some(retained) = base
            .checked_retained_bytes_with_instance(selector, &instance)
            .and_then(|bytes| bytes.checked_add(origin.source().len()))
        else {
            return;
        };
        if self
            .allocation
            .retain_checked(Some(1), Some(retained))
            .is_err()
            || self.anticipated.try_reserve(1).is_err()
        {
            return;
        }
        self.anticipated.push(Entry {
            identity: base.instantiated(selector.clone(), instance),
            origin: origin.clone(),
        });
    }

    /// Take the program's impl of the crate trait `trait_identity`, at
    /// `arguments`, for `owner`, which its build carries: rawr's copy of a
    /// native root's crate holds a mirror's impls as Rust (#1249). A bound
    /// at an instance of the program's types is proven by it (D1159).
    pub fn carry(
        &mut self,
        owner: rawr_import_vocabulary::classify::representability::convert::Type,
        trait_identity: [u8; 32],
        arguments: Box<[rawr_import_vocabulary::classify::representability::convert::Type]>,
    ) {
        self.carried.push(joined::Goal::new(
            owner,
            rawr_identity::Definition::authenticated(trait_identity),
            arguments,
        ));
    }

    /// The identity of the item or instance required last, which a
    /// check asks the last runner about (D1120.2).
    #[must_use]
    pub fn last_identity(&self) -> Option<&identity::Identity> {
        self.entries.last().map(|entry| &entry.identity)
    }

    /// Canonically sort, deduplicate, encode, and seal this symbolic demand.
    pub fn seal(mut self) -> Result<Demand<Sealed, B>, Error> {
        let mut impls = joined::Impls::new(self.contract);
        for goal in std::mem::take(&mut self.carried) {
            impls.carry(goal);
        }
        // Each trait impl member of a nameable generic type at the class,
        // which no use names before a save's program value fills it, once
        // its impl's bounds hold there (D1156.3, D1159).
        let origin = Origin::configured();
        for (outcome, types) in stand_in::configured(self.contract) {
            if !joined::proven_member(outcome, &types, &impls) {
                continue;
            }
            let selector = outcome.identity().selector().clone();
            self.anticipate(
                outcome,
                &selector,
                instance::Arguments::configured(types),
                &origin,
            );
        }
        // Each trait impl member whose header's types the program's own
        // entries hold at an instance of its types, the program's
        // adapters' (D1159).
        let held = joined::Held::of(self.contract, &self.entries);
        if !held.is_empty() {
            let before = self.anticipated.len();
            for (outcome, types) in joined::members(self.contract, &held, &impls) {
                let selector = outcome.identity().selector().clone();
                let crossing = held.crossing(&types);
                self.anticipate(
                    outcome,
                    &selector,
                    instance::Arguments::configured(types).with_impls(crossing),
                    &origin,
                );
            }
            let used = self
                .entries
                .iter()
                .map(|entry| &entry.identity)
                .collect::<std::collections::BTreeSet<_>>();
            let added = self.anticipated[before..]
                .iter()
                .filter(|entry| !used.contains(&entry.identity))
                .map(|entry| &entry.identity)
                .collect::<std::collections::BTreeSet<_>>()
                .len();
            crate::progress::hook::joined(added);
        }
        self.entries.append(&mut self.anticipated);
        self.entries.sort_unstable();
        self.entries.dedup();
        self.builders.sort_unstable();
        self.builders.dedup();
        self.applications.sort_unstable();
        self.applications.dedup();
        let contract = self.contract.fingerprint();
        let canonical_value = Canonical {
            schema: SURFACE_SCHEMA,
            contract: contract.as_bytes(),
            snapshot: self.snapshot,
            entries: &self.entries,
            builders: &self.builders,
            applications: &self.applications,
        };
        let mut measured = Measured {
            bytes: 0,
            overflow: false,
        };
        let result = serde_json::to_writer(&mut measured, &canonical_value);
        if measured.overflow {
            return Err(Error::Limit {
                resource: "canonical demand bytes",
                limit: self.byte_limit,
                actual: usize::MAX,
            });
        }
        result.map_err(|_| Error::Encoding)?;
        let mut canonical = Vec::new();
        self.allocation.retain(1, measured.bytes)?;
        canonical
            .try_reserve_exact(measured.bytes)
            .map_err(|_| Error::Allocation)?;
        serde_json::to_writer(&mut canonical, &canonical_value).map_err(|_| Error::Encoding)?;
        if canonical.len() != measured.bytes {
            return Err(Error::Encoding);
        }
        let unique = unique_identity_count(&self.entries)
            .checked_add(self.builders.len())
            .and_then(|count| count.checked_add(unique_applications(&self.applications).len()))
            .ok_or(Error::Limit {
                resource: "adapter plan count",
                limit: self.item_limit,
                actual: usize::MAX,
            })?;
        let plan_bytes =
            unique_identities(&self.entries).try_fold(0_usize, |bytes, identity| {
                let outcome = self.contract.admitted(identity);
                let retained = adapter::Plan::retained_bytes(self.contract, outcome, identity)?
                    .ok_or(Error::Limit {
                        resource: "adapter plan retained bytes",
                        limit: self.byte_limit,
                        actual: usize::MAX,
                    })?;
                bytes.checked_add(retained).ok_or(Error::Limit {
                    resource: "adapter plan retained bytes",
                    limit: self.byte_limit,
                    actual: usize::MAX,
                })
            })?;
        let plan_bytes = self
            .builders
            .iter()
            .try_fold(plan_bytes, |bytes, builder| {
                let retained = adapter::Plan::retained_builder_bytes(self.contract, builder)?
                    .ok_or(Error::Limit {
                        resource: "builder adapter retained bytes",
                        limit: self.byte_limit,
                        actual: usize::MAX,
                    })?;
                bytes.checked_add(retained).ok_or(Error::Limit {
                    resource: "adapter plan retained bytes",
                    limit: self.byte_limit,
                    actual: usize::MAX,
                })
            })?;
        self.allocation.retain(unique, plan_bytes)?;
        let mut plans = Vec::new();
        plans
            .try_reserve_exact(unique)
            .map_err(|_| Error::Allocation)?;
        for identity in unique_identities(&self.entries) {
            let outcome = self.contract.admitted(identity);
            plans.push(adapter::Plan::try_new(self.contract, outcome, identity)?);
        }
        for builder in &self.builders {
            plans.push(adapter::Plan::try_builder(self.contract, builder)?);
        }
        for invocation in unique_applications(&self.applications) {
            plans.push(adapter::Plan::application(invocation));
        }
        plans.sort_unstable_by_key(adapter::Plan::identity);
        if plans
            .windows(2)
            .any(|pair| pair[0].identity() == pair[1].identity())
        {
            return Err(Error::BuilderShape);
        }
        let mut surface = Hashed {
            digest: Sha256::new(),
            bytes: 0,
            overflow: false,
        };
        let result = serde_json::to_writer(
            &mut surface,
            &SurfaceCanonical {
                schema: SURFACE_SCHEMA,
                contract: contract.as_bytes(),
                entries: UniqueIdentities(&self.entries),
                builders: &self.builders,
                applications: unique_applications(&self.applications),
            },
        );
        if surface.overflow {
            return Err(Error::Limit {
                resource: "canonical surface bytes",
                limit: self.byte_limit,
                actual: usize::MAX,
            });
        }
        result.map_err(|_| Error::Encoding)?;
        let fingerprint = Fingerprint(surface.digest.finalize().into());
        Ok(Demand {
            _brand: self.brand,
            runner: None,
            contract,
            api: self.contract.raw_graph().semantic_fingerprint(),
            snapshot: self.snapshot,
            entries: self.entries.into_boxed_slice(),
            plans: plans.into_boxed_slice(),
            canonical: canonical.into_boxed_slice(),
            fingerprint,
            _allocation: self.allocation,
            phase: std::marker::PhantomData,
        })
    }
}

/// The signature of the form of the plan `instance` takes
/// (`instance::Arguments::form`).
fn demanded_signature<'plan>(
    representability: &'plan rawr_import_vocabulary::classify::representability::Representability,
    instance: &instance::Arguments,
) -> Option<&'plan rawr_import_vocabulary::classify::representability::signature::Signature> {
    use rawr_import_vocabulary::classify::representability::Representability;
    if let Some(item) = instance.form(representability) {
        return Some(item.signature());
    }
    match representability {
        Representability::Function(plan) => Some(plan.signature()),
        Representability::Method(plan) => Some(plan.signature()),
        _ => None,
    }
}

fn validate_function_items(
    contract: &Contract<Classified>,
    outcome: crate::classify::Outcome<'_>,
    instance: &mut instance::Arguments,
    event_rules: Option<&crate::profile::contract::EventProjectionRules>,
) -> Result<(), Error> {
    use rawr_import_vocabulary::classify::representability::{convert, Representability};
    let signature =
        demanded_signature(outcome.representability(), instance).ok_or(Error::InstanceMismatch)?;
    let expected = signature
        .inputs()
        .iter()
        .enumerate()
        .filter_map(|(position, ty)| {
            matches!(ty, convert::Type::FunctionItem { .. }).then_some((position, ty))
        })
        .collect::<Vec<_>>();
    // A crate function may fill the callable parameter a script closure
    // would, as `.style(container::rounded_box)` does: the adapter passes
    // the Rust function itself, and rustc checks it against the bound.
    let call = instance
        .form(outcome.representability())
        .and_then(|item| item.call());
    let callable_at = |position: u32| {
        call.zip(usize::try_from(position).ok())
            .and_then(|(call, position)| Some((call, signature.inputs().get(position)?)))
            .is_some_and(|(call, ty)| *ty == convert::Type::Parameter(call.parameter()))
    };
    for selected in instance.function_items() {
        if !callable_at(selected.position()) {
            continue;
        }
        let call = call.ok_or(Error::InstanceMismatch)?;
        let selected_outcome = contract.admitted(selected.identity());
        // A generic function is selected at its instance's types, one per
        // type parameter, as `window::close::<Message>` is. Its bounds, as
        // `Task::done`'s `T: MaybeSend + 'static`, hold or fail where rustc
        // checks the adapter's call.
        // So is one that takes a future, as `Task::future` is where a
        // script future fills the callable's input: the adapter polls the
        // input's script future for it (#551).
        let selectable = |signature: &rawr_import_vocabulary::classify::representability::signature::Signature| {
            signature.parameters().iter().all(|parameter| {
                matches!(
                    parameter.kind(),
                    rawr_import_vocabulary::classify::representability::signature::Kind::Type
                        | rawr_import_vocabulary::classify::representability::signature::Kind::Future
                )
            })
        };
        let selected_signature = match selected_outcome.representability() {
            Representability::Function(plan) => plan.signature(),
            Representability::FunctionItem(plan)
                if plan.receiver().is_none()
                    && plan.call().is_none()
                    && plan.crossings().is_empty()
                    && selectable(plan.signature()) =>
            {
                plan.signature()
            }
            // An associated function of a generic impl, as `Task::done` of
            // `impl<T> Task<T>` is, at the impl's types and its own.
            Representability::Invocation(plan)
                if plan.receiver().is_none()
                    && plan.call().is_none()
                    && plan.crossings().is_empty()
                    && selectable(plan.signature()) =>
            {
                plan.signature()
            }
            _ => return Err(Error::InstanceMismatch),
        };
        // A future parameter takes no type: the instance writes it `_`.
        let typed = selected_signature
            .parameters()
            .iter()
            .filter(|parameter| {
                parameter.kind()
                    != rawr_import_vocabulary::classify::representability::signature::Kind::Future
            })
            .count();
        if typed != selected.identity().types().len()
            || selected_signature.inputs().len() != call.inputs().len()
        {
            return Err(Error::InstanceMismatch);
        }
    }
    let statics = instance
        .function_items()
        .iter()
        .filter(|selected| !callable_at(selected.position()));
    if expected.len()
        != statics
            .clone()
            .count()
            .checked_add(instance.event_mappers().len())
            .ok_or(Error::InstanceMismatch)?
    {
        return Err(Error::InstanceMismatch);
    }
    let mut functions = statics.peekable();
    let mut mappers = instance.event_mappers().iter().peekable();
    let mut projections = Vec::new();
    projections
        .try_reserve_exact(instance.event_mappers().len())
        .map_err(|_| Error::Allocation)?;
    for (position, expected) in expected {
        let function_here = functions
            .peek()
            .is_some_and(|selected| usize::try_from(selected.position()).ok() == Some(position));
        let mapper_here = mappers
            .peek()
            .is_some_and(|selected| usize::try_from(selected.position()).ok() == Some(position));
        if function_here == mapper_here {
            return Err(Error::InstanceMismatch);
        }
        let convert::Type::FunctionItem { input, output } = expected else {
            unreachable!("filter retains only static function-item formals")
        };
        if mapper_here {
            let mapper = mappers.next().ok_or(Error::InstanceMismatch)?;
            let Representability::Invocation(plan) = outcome.representability() else {
                return Err(Error::InstanceMismatch);
            };
            let convert::Type::Parameter(parameter) = output.as_ref() else {
                return Err(Error::InstanceMismatch);
            };
            let type_position = plan
                .signature()
                .parameters()
                .iter()
                .filter(|formal| {
                    formal.kind()
                        == rawr_import_vocabulary::classify::representability::signature::Kind::Type
                })
                .position(|formal| formal.index() == *parameter)
                .ok_or(Error::InstanceMismatch)?;
            let Some(convert::Type::ProfileMessage {
                mapper: seal,
                payload,
            }) = instance.types().get(type_position)
            else {
                return Err(Error::InstanceMismatch);
            };
            if mapper.seal() != seal || payload.as_ref() != input.as_ref() {
                return Err(Error::InstanceMismatch);
            }
            let rules = event_rules.ok_or(Error::InstanceMismatch)?;
            projections.push(event_projection(
                contract,
                outcome,
                plan,
                mapper,
                rules,
                *parameter,
                concrete_message(instance, type_position)?,
            )?);
            continue;
        }
        let selected = functions.next().ok_or(Error::InstanceMismatch)?;
        let selected_outcome = contract.admitted(selected.identity());
        let selected_signature = match selected_outcome.representability() {
            Representability::Function(plan) => plan.signature(),
            Representability::FunctionItem(plan)
                if plan.signature().parameters().is_empty()
                    && plan.receiver().is_none()
                    && plan.predicates().is_empty() =>
            {
                plan.signature()
            }
            _ => return Err(Error::InstanceMismatch),
        };
        if !selected_signature.parameters().is_empty()
            || selected_signature.inputs() != std::slice::from_ref(input.as_ref())
            || selected_signature.output() != output.as_ref()
        {
            return Err(Error::InstanceMismatch);
        }
    }
    if functions.next().is_some() || mappers.next().is_some() {
        return Err(Error::InstanceMismatch);
    }
    for (mapper, projection) in instance.event_mappers_mut().iter_mut().zip(projections) {
        mapper.seal_projection(projection)?;
    }
    Ok(())
}

fn concrete_message(
    instance: &instance::Arguments,
    position: usize,
) -> Result<&rawr_import_vocabulary::classify::representability::convert::Type, Error> {
    instance
        .types()
        .get(position)
        .ok_or(Error::InstanceMismatch)
}

#[allow(
    clippy::too_many_arguments,
    reason = "the private projection witness joins every exact compiler/profile proof"
)]
fn event_projection(
    contract: &Contract<Classified>,
    outcome: crate::classify::Outcome<'_>,
    plan: &rawr_import_vocabulary::classify::representability::callable::Invocation,
    mapper: &instance::EventMapper,
    rules: &crate::profile::contract::EventProjectionRules,
    message_parameter: u32,
    message: &rawr_import_vocabulary::classify::representability::convert::Type,
) -> Result<instance::EventProjection, Error> {
    use rawr_import_vocabulary::api::model;
    use rawr_import_vocabulary::classify::representability::convert::Type;

    let Type::ProfileMessage { mapper: seal, .. } = message else {
        return Err(Error::InstanceMismatch);
    };
    if seal != mapper.seal() {
        return Err(Error::InstanceMismatch);
    }
    let Type::Nominal {
        definition: source,
        arguments,
    } = plan.signature().output()
    else {
        return Err(Error::InstanceMismatch);
    };
    if outcome.identity().definition() != Some(*source) {
        return Err(Error::InstanceMismatch);
    }
    let mut message_arguments = arguments
        .iter()
        .enumerate()
        .filter_map(|(position, argument)| {
            matches!(argument, Type::Parameter(parameter) if *parameter == message_parameter)
                .then_some(position)
        });
    let source_message_position = message_arguments.next().ok_or(Error::InstanceMismatch)?;
    if message_arguments.next().is_some() {
        return Err(Error::InstanceMismatch);
    }

    let graph = contract.raw_graph();
    let source_definition = exact_model_definition(graph, source)?;
    let target_identity = rawr_identity::Definition::authenticated(*rules.target());
    exact_model_definition(graph, &target_identity)?;
    let widget_trait_identity = rawr_identity::Definition::authenticated(*rules.widget_trait());
    let widget_trait = exact_model_definition(graph, &widget_trait_identity)?;
    let source_message = type_parameter(source_definition, source_message_position)?;
    let widget_message = first_type_parameter(widget_trait)?;

    // The Widget implementation is the whole projection proof; the
    // generated runner boxes it through the trait's own `_boxed`.

    let mut widget = None;
    for implementation in graph.implementations() {
        if implementation.polarity() != model::Polarity::Positive {
            continue;
        }
        let model::Trait::Trait {
            id: trait_id,
            arguments: trait_arguments,
        } = implementation.trait_ref()
        else {
            continue;
        };
        let trait_identity = identity::of(trait_id);
        if trait_identity == widget_trait_identity
            && definition_type(implementation.self_type(), source_definition)
            && trait_arguments
                .first()
                .is_some_and(|argument| matches!(argument, model::Argument::Type(ty) if ty == implementation.self_type()))
        {
            let self_message = definition_argument(
                implementation.self_type(),
                source_definition,
                source_message,
            );
            let trait_message = trait_argument(trait_arguments, widget_trait, widget_message);
            if self_message.is_some() && self_message == trait_message {
                let proof = identity::Implementation::of(implementation);
                if widget.replace(proof).is_some() {
                    return Err(Error::InstanceMismatch);
                }
            }
        }
    }
    let widget = widget.ok_or(Error::InstanceMismatch)?;
    let message = identity::converted_type_fingerprint(message);
    let invocation = outcome.identity().selector().fingerprint();
    let mut digest = Sha256::new();
    digest.update(b"rawr.import.surface.event-projection/v3");
    digest.update(rules.profile());
    digest.update(rules.version().to_le_bytes());
    digest.update(rules.rules());
    digest.update(rules.source());
    digest.update(rules.projection());
    digest.update(source.as_bytes());
    digest.update(target_identity.as_bytes());
    digest.update(widget.as_bytes());
    digest.update(message);
    digest.update(invocation);
    digest.update(mapper.position().to_le_bytes());
    digest.update(mapper.seal());
    let selector = digest.finalize().into();
    Ok(instance::EventProjection::sealed(
        *rules.profile(),
        rules.version(),
        *rules.rules(),
        *rules.source(),
        *rules.projection(),
        *source,
        target_identity,
        widget,
        message,
        invocation,
        selector,
    ))
}

fn exact_model_definition<'graph>(
    graph: &'graph crate::api::Graph,
    identity: &rawr_identity::Definition,
) -> Result<&'graph rawr_import_vocabulary::api::model::Definition, Error> {
    let mut candidates = graph
        .definitions()
        .filter(|definition| identity::of(definition.id()) == *identity);
    let definition = candidates.next().ok_or(Error::InstanceMismatch)?;
    if candidates.next().is_some() {
        return Err(Error::InstanceMismatch);
    }
    Ok(definition)
}

fn definition_type(
    ty: &rawr_import_vocabulary::api::model::Type,
    definition: &rawr_import_vocabulary::api::model::Definition,
) -> bool {
    matches!(ty, rawr_import_vocabulary::api::model::Type::Definition { id, .. } if id == definition.id())
}

fn definition_generics(
    definition: &rawr_import_vocabulary::api::model::Definition,
) -> Option<&rawr_import_vocabulary::api::model::Generics> {
    use rawr_import_vocabulary::api::model::Kind;
    match definition.kind() {
        Kind::Struct { generics, .. }
        | Kind::Union { generics, .. }
        | Kind::Enum { generics, .. }
        | Kind::TypeAlias { generics, .. }
        | Kind::Function { generics, .. }
        | Kind::Trait { generics, .. }
        | Kind::AssociatedType { generics, .. } => Some(generics),
        Kind::Rejected { .. }
        | Kind::Module
        | Kind::Const { .. }
        | Kind::TypeConst { .. }
        | Kind::Static { .. }
        | Kind::Sysroot { .. }
        | Kind::MacroRules { .. } => None,
    }
}

fn type_parameter(
    definition: &rawr_import_vocabulary::api::model::Definition,
    position: usize,
) -> Result<&rawr_import_vocabulary::api::model::Parameter, Error> {
    definition_generics(definition)
        .into_iter()
        .flat_map(rawr_import_vocabulary::api::model::Generics::parameters)
        .filter(|parameter| {
            matches!(
                parameter.kind(),
                rawr_import_vocabulary::api::model::ParameterKind::Type { .. }
            )
        })
        .nth(position)
        .ok_or(Error::InstanceMismatch)
}

fn first_type_parameter(
    definition: &rawr_import_vocabulary::api::model::Definition,
) -> Result<&rawr_import_vocabulary::api::model::Parameter, Error> {
    type_parameter(definition, 0)
}

fn definition_argument<'value>(
    ty: &'value rawr_import_vocabulary::api::model::Type,
    definition: &rawr_import_vocabulary::api::model::Definition,
    parameter: &rawr_import_vocabulary::api::model::Parameter,
) -> Option<&'value rawr_import_vocabulary::api::model::Type> {
    let rawr_import_vocabulary::api::model::Type::Definition { id, arguments } = ty else {
        return None;
    };
    if id != definition.id() {
        return None;
    }
    definition_generics(definition)?
        .parameters()
        .zip(arguments)
        .find_map(|(candidate, argument)| {
            (candidate.owner() == parameter.owner() && candidate.index() == parameter.index())
                .then_some(argument)
        })
        .and_then(|argument| match argument {
            rawr_import_vocabulary::api::model::Argument::Type(ty) => Some(ty),
            rawr_import_vocabulary::api::model::Argument::Lifetime(_)
            | rawr_import_vocabulary::api::model::Argument::Const(_) => None,
        })
}

fn trait_argument<'value>(
    arguments: &'value [rawr_import_vocabulary::api::model::Argument],
    definition: &rawr_import_vocabulary::api::model::Definition,
    parameter: &rawr_import_vocabulary::api::model::Parameter,
) -> Option<&'value rawr_import_vocabulary::api::model::Type> {
    definition_generics(definition)?
        .parameters()
        .zip(arguments.iter().skip(1))
        .find_map(|(candidate, argument)| {
            (candidate.owner() == parameter.owner() && candidate.index() == parameter.index())
                .then_some(argument)
        })
        .and_then(|argument| match argument {
            rawr_import_vocabulary::api::model::Argument::Type(ty) => Some(ty),
            rawr_import_vocabulary::api::model::Argument::Lifetime(_)
            | rawr_import_vocabulary::api::model::Argument::Const(_) => None,
        })
}

fn predicate_proofs(
    contract: &Contract<Classified>,
    outcome: crate::classify::Outcome<'_>,
    instance: &instance::Arguments,
) -> Result<Box<[identity::Implementation]>, Error> {
    let predicates = instance
        .form(outcome.representability())
        .map_or(&[][..], |item| item.predicates());
    if predicates.is_empty() {
        return Ok(Box::default());
    }
    let signature =
        demanded_signature(outcome.representability(), instance).ok_or(Error::InstanceMismatch)?;
    let mut proofs = Vec::new();
    proofs
        .try_reserve_exact(predicates.len())
        .map_err(|_| Error::Allocation)?;
    for predicate in predicates {
        let position = signature
            .parameters()
            .iter()
            .filter(|parameter| {
                parameter.kind()
                    == rawr_import_vocabulary::classify::representability::signature::Kind::Type
            })
            .position(|parameter| parameter.index() == predicate.parameter())
            .ok_or(Error::InstanceMismatch)?;
        let concrete = instance
            .types()
            .get(position)
            .ok_or(Error::InstanceMismatch)?;
        let owner = outcome
            .identity()
            .definition()
            .ok_or(Error::InstanceMismatch)?;
        // A bound the importer cannot prove for this type is left to
        // rustc, which checks it where the bridge calls the item.
        let Some(scalar) = scalar_predicate_type(concrete) else {
            continue;
        };
        let mut completed = None;
        for proof in contract.raw_graph().scalar_predicate_proofs() {
            if identity::of(proof.owner()) != owner
                || proof.parameter() != predicate.parameter()
                || identity::of(proof.trait_id()) != predicate.trait_definition()
                || proof.scalar() != scalar
            {
                continue;
            }
            if completed.replace(proof).is_some() {
                return Err(Error::InstanceMismatch);
            }
        }
        let Some(completed) = completed else {
            continue;
        };
        let rawr_import_vocabulary::api::model::ScalarPredicateOutcome::Positive {
            implementation: proven,
        } = completed.outcome()
        else {
            continue;
        };
        let mut selected = None;
        for implementation in contract.raw_graph().implementations() {
            if implementation.id() != proven {
                continue;
            }
            if implementation.polarity() != rawr_import_vocabulary::api::model::Polarity::Positive
                || implementation.generics().parameters().len() != 0
                || implementation.generics().predicates().len() != 0
                || !implementation
                    .relevance()
                    .any(|definition| identity::of(definition) == owner)
            {
                continue;
            }
            let rawr_import_vocabulary::api::model::Trait::Trait { id, .. } =
                implementation.trait_ref()
            else {
                continue;
            };
            if identity::of(id) != predicate.trait_definition()
                || !model_type_matches(implementation.self_type(), concrete)
            {
                continue;
            }
            let proof = identity::Implementation::of(implementation);
            if selected.replace(proof).is_some() {
                return Err(Error::InstanceMismatch);
            }
        }
        if let Some(selected) = selected {
            proofs.push(selected);
        }
    }
    Ok(proofs.into_boxed_slice())
}

fn scalar_predicate_type(
    ty: &rawr_import_vocabulary::classify::representability::convert::Type,
) -> Option<rawr_import_vocabulary::api::model::Scalar> {
    use rawr_import_vocabulary::api::model::Scalar;
    use rawr_import_vocabulary::classify::representability::convert::{Builtin, Type};
    match ty {
        Type::Unit => Some(Scalar::Unit),
        Type::Builtin(Builtin::Bool) => Some(Scalar::Bool),
        Type::Builtin(Builtin::Char) => Some(Scalar::Char),
        Type::Builtin(Builtin::F64) => Some(Scalar::F64),
        Type::Builtin(Builtin::I64) => Some(Scalar::I64),
        _ => None,
    }
}

fn model_type_matches(
    model: &rawr_import_vocabulary::api::model::Type,
    converted: &rawr_import_vocabulary::classify::representability::convert::Type,
) -> bool {
    use rawr_import_vocabulary::api::model::{Argument, Type as Model};
    use rawr_import_vocabulary::classify::representability::convert::{Builtin, Type};
    match (model, converted) {
        (Model::Tuple(members), Type::Unit) => members.is_empty(),
        (Model::Primitive(name), Type::Builtin(expected)) => {
            Builtin::primitive(name) == Some(*expected)
        }
        (
            Model::Definition { id, arguments },
            Type::Nominal {
                definition,
                arguments: converted,
            },
        ) => {
            identity::of(id) == *definition
                && arguments.len() == converted.len()
                && arguments.iter().zip(converted).all(|(argument, converted)| {
                    matches!(argument, Argument::Type(model) if model_type_matches(model, converted))
                })
        }
        _ => false,
    }
}

impl<B> Demand<Sealed, B> {
    /// The intrinsic fact unions this demand's proof-backed applications
    /// were proved from. A replay is current only while they are.
    #[must_use]
    pub fn application_catalogs(&self) -> Vec<[u8; 32]> {
        let mut catalogs = self
            .plans
            .iter()
            .filter_map(|plan| {
                plan.application_invocation()
                    .map(|invocation| *invocation.catalog())
            })
            .collect::<Vec<_>>();
        catalogs.sort_unstable();
        catalogs.dedup();
        catalogs
    }

    /// Reconstruct one current sealed demand from its exact canonical checked-node output.
    pub fn replay_cached(
        bytes: &[u8],
        retained: (usize, usize),
        brand: B,
        contract: &Contract<Classified>,
        snapshot: Snapshot,
        limits: &rawr_import_vocabulary::limits::Limits,
    ) -> Result<Self, Error> {
        Self::replay_with(
            bytes,
            retained,
            brand,
            contract.fingerprint(),
            contract.raw_graph().semantic_fingerprint(),
            contract.allocation(limits)?,
            snapshot,
            limits,
            |stored, plans| {
                // A stored demand whose identities aren't each this
                // contract's is not this contract's demand.
                let steps = stored.builders.iter().flat_map(builder::Plan::steps);
                if !stored
                    .entries
                    .iter()
                    .chain(steps.map(builder::Step::entry))
                    .all(|entry| names_its_outcomes(contract, entry.identity()))
                {
                    return Err(Error::Canonical);
                }
                for identity in unique_identities(&stored.entries) {
                    let outcome = contract.admitted(identity);
                    plans.push(adapter::Plan::try_new(contract, outcome, identity)?);
                }
                for builder in &stored.builders {
                    plans.push(adapter::Plan::try_builder(contract, builder)?);
                }
                for invocation in unique_applications(&stored.applications) {
                    plans.push(adapter::Plan::application(invocation));
                }
                Ok(())
            },
        )
    }

    /// Reconstruct the same sealed demand from the plans `resolution`
    /// records, with no contract replay. The record proves nothing alone:
    /// the replay checks that `bytes` are the demand it was written for, by
    /// their digest, that they name its contract and this snapshot, and that
    /// its plans are one for each identity the demand names; it starts the
    /// demand's allocation from the contract's usage the record holds.
    ///
    /// # Errors
    ///
    /// [`Error::Canonical`] when a check fails, or the allocation's refusal.
    pub fn replay_resolved(
        bytes: &[u8],
        retained: (usize, usize),
        brand: B,
        resolution: &Resolution,
        snapshot: Snapshot,
        limits: &rawr_import_vocabulary::limits::Limits,
    ) -> Result<Self, Error> {
        if <[u8; 32]>::from(Sha256::digest(bytes)) != *resolution.demand() {
            return Err(Error::Canonical);
        }
        let allocation =
            crate::contract::Allocation::new(resolution.contract(), resolution.usage(), limits)?;
        let resolved = resolution.plans()?;
        Self::replay_with(
            bytes,
            retained,
            brand,
            resolution.contract(),
            resolution.semantic(),
            allocation,
            snapshot,
            limits,
            |stored, plans| {
                let named = stored
                    .entries
                    .iter()
                    .map(|entry| *entry.identity.as_bytes())
                    .chain(stored.builders.iter().map(|builder| *builder.as_bytes()))
                    .chain(
                        stored
                            .applications
                            .iter()
                            .map(|applied| *applied.invocation.identity()),
                    )
                    .collect::<std::collections::BTreeSet<_>>();
                if !resolved
                    .iter()
                    .all(|plan| named.contains(plan.identity().as_bytes()))
                {
                    return Err(Error::Canonical);
                }
                plans.extend(resolved);
                Ok(())
            },
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one replay shared by the contract and resolved-plan sources"
    )]
    fn replay_with(
        bytes: &[u8],
        retained: (usize, usize),
        brand: B,
        fingerprint: crate::contract::fingerprint::Fingerprint,
        api: crate::api::Fingerprint,
        mut allocation: crate::contract::Allocation,
        snapshot: Snapshot,
        limits: &rawr_import_vocabulary::limits::Limits,
        resolve: impl FnOnce(&StoredCanonical, &mut Vec<adapter::Plan>) -> Result<(), Error>,
    ) -> Result<Self, Error> {
        let stored: StoredCanonical =
            serde_json::from_slice(bytes).map_err(|_| Error::Canonical)?;
        let exact = serde_json::to_vec(&stored).map_err(|_| Error::Encoding)?;
        if exact.as_slice() != bytes
            || stored.schema != SURFACE_SCHEMA
            || stored.contract != *fingerprint.as_bytes()
            || stored.snapshot != *snapshot.as_bytes()
            || stored.entries.windows(2).any(|pair| pair[0] >= pair[1])
            || stored.builders.windows(2).any(|pair| pair[0] >= pair[1])
            || stored
                .applications
                .windows(2)
                .any(|pair| pair[0] >= pair[1])
        {
            return Err(Error::Canonical);
        }
        let prior = allocation.retained_usage();
        let additional_items = retained.0.checked_sub(prior.0).ok_or(Error::Canonical)?;
        let additional_bytes = retained.1.checked_sub(prior.1).ok_or(Error::Canonical)?;
        allocation.retain(additional_items, additional_bytes)?;

        for entry in &stored.entries {
            Origin::validate(entry.origin.byte_start, entry.origin.byte_end)?;
        }
        for applied in stored.applications.iter() {
            Origin::validate(applied.origin.byte_start, applied.origin.byte_end)?;
        }
        let unique = unique_identity_count(&stored.entries)
            .checked_add(stored.builders.len())
            .and_then(|count| count.checked_add(unique_applications(&stored.applications).len()))
            .ok_or(Error::Canonical)?;
        let mut plans = Vec::new();
        plans
            .try_reserve_exact(unique)
            .map_err(|_| Error::Allocation)?;
        resolve(&stored, &mut plans)?;
        plans.sort_unstable_by_key(adapter::Plan::identity);
        if plans.len() != unique
            || plans
                .windows(2)
                .any(|pair| pair[0].identity() == pair[1].identity())
        {
            return Err(Error::BuilderShape);
        }
        let mut surface = Hashed {
            digest: Sha256::new(),
            bytes: 0,
            overflow: false,
        };
        let result = serde_json::to_writer(
            &mut surface,
            &SurfaceCanonical {
                schema: SURFACE_SCHEMA,
                contract: fingerprint.as_bytes(),
                entries: UniqueIdentities(&stored.entries),
                builders: &stored.builders,
                applications: unique_applications(&stored.applications),
            },
        );
        if surface.overflow {
            return Err(Error::Limit {
                resource: "cached canonical surface bytes",
                limit: limits.json_bytes,
                actual: usize::MAX,
            });
        }
        result.map_err(|_| Error::Encoding)?;
        Ok(Self {
            _brand: brand,
            runner: None,
            contract: fingerprint,
            api,
            snapshot,
            entries: stored.entries,
            plans: plans.into_boxed_slice(),
            canonical: exact.into_boxed_slice(),
            fingerprint: Fingerprint(surface.digest.finalize().into()),
            _allocation: allocation,
            phase: std::marker::PhantomData,
        })
    }

    /// Return the exact cumulative allocation carried by the cached checked product.
    #[must_use]
    pub const fn cached_retained_usage(&self) -> (usize, usize) {
        self._allocation.retained_usage()
    }

    /// Return the classified contract identity consumed by compilation.
    #[must_use]
    pub const fn contract_fingerprint(&self) -> crate::contract::fingerprint::Fingerprint {
        self.contract
    }

    /// Return exact Rawr snapshot evidence consumed by compilation.
    #[must_use]
    pub const fn snapshot(&self) -> Snapshot {
        self.snapshot
    }

    /// Iterate over sorted, deduplicated symbolic uses.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &Entry> {
        self.entries.iter()
    }

    /// Borrow the exact private adapter plans consumed by Phase 3 generation.
    /// The adapters' plans this demand holds.
    #[must_use]
    pub fn adapter_plans(&self) -> &[adapter::Plan] {
        &self.plans
    }

    /// This demand owning its runner's inputs, which replace the runner's
    /// callbacks for identity and rendering: `compile_snapshot` and a copy
    /// of `facade`, precharged to this demand's account. The inputs are
    /// not checked against the facade they name; a generation request
    /// takes them only with the facade node they came from.
    pub fn own_runner(mut self, compile_snapshot: bool, facade: &[u8]) -> Result<Self, Error> {
        if self.runner.is_some() {
            return Err(Error::ForeignRunner);
        }
        self._allocation.retain(1, facade.len())?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(facade.len())
            .map_err(|_| Error::Allocation)?;
        bytes.extend_from_slice(facade);
        self.runner = Some(Inputs {
            compile_snapshot,
            facade: bytes.into_boxed_slice(),
        });
        Ok(self)
    }

    pub fn into_request(self) -> Request<B> {
        Request {
            _brand: self._brand,
            runner: self.runner,
            contract: self.contract,
            api: self.api,
            snapshot: self.snapshot,
            entries: self.entries,
            plans: self.plans,
            canonical: self.canonical,
            fingerprint: self.fingerprint,
            allocation: self._allocation,
        }
    }

    /// Return the bridge-surface identity, independent of Rawr body bytes.
    #[must_use]
    pub const fn fingerprint(&self) -> Fingerprint {
        self.fingerprint
    }

    /// Borrow the exact canonical demand encoding.
    #[must_use]
    pub fn canonical_bytes(&self) -> &[u8] {
        &self.canonical
    }

    /// Inspect the cumulative sealed lineage at the driver audit boundary.
    #[must_use]
    pub const fn driver_retained_usage(&self) -> (usize, usize) {
        self._allocation.driver_usage()
    }
}

impl Fingerprint {
    /// Borrow exact digest bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl Entry {
    /// Borrow the semantic imported surface identity.
    #[must_use]
    pub const fn identity(&self) -> &identity::Identity {
        &self.identity
    }

    /// Borrow the checked Rawr use-site.
    #[must_use]
    pub const fn origin(&self) -> &Origin {
        &self.origin
    }
}

/// Whether `identity`, and each function item it passes, names an outcome
/// of `contract`.
fn names_its_outcomes(contract: &Contract<Classified>, identity: &identity::Identity) -> bool {
    contract.outcome(identity).is_some()
        && identity
            .function_items()
            .iter()
            .all(|function| names_its_outcomes(contract, function.identity()))
}

/// Demand sealing failure that cannot mint a partial proof.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("owned runner inputs do not match the exact authenticated demand ancestry")]
    ForeignRunner,
    #[error("symbolic allocation proof belongs to a different contract")]
    ForeignAllocation,
    #[error("classified item is excluded, rejected, or declaration-only")]
    NotDemandable,
    #[error("surface instance leaves a generic argument unconstrained")]
    UnconstrainedGeneric,
    #[error("surface instance arguments do not match the selected declaration")]
    InstanceMismatch,
    #[error("consuming builder replay is not one constructor followed by owned methods")]
    BuilderShape,
    #[error("consuming builder arguments must be contiguous and used exactly once")]
    BuilderArgument,
    #[error("Rawr demand origin is not a valid half-open range")]
    InvalidOrigin,
    #[error("cannot derive exact adapter plan: {reason}")]
    AdapterPlan { reason: &'static str },
    #[error("Rawr snapshot inputs are duplicated or not in canonical order")]
    SnapshotOrder,
    #[error("Rawr snapshot has no application entry target")]
    MissingEntry,
    #[error("Rawr snapshot contains a non-UTF-8 canonical path")]
    NonUtf8Path,
    #[error("Rawr snapshot contains no source inputs")]
    EmptySnapshot,
    #[error("{resource} exceeded limit {limit} with observed size {actual}")]
    Limit {
        resource: &'static str,
        limit: usize,
        actual: usize,
    },
    #[error("cannot allocate canonical symbolic demand")]
    Allocation,
    #[error("canonical demand index exceeds the versioned u32 schema")]
    IndexOverflow,
    #[error("cannot encode canonical symbolic demand")]
    Encoding,
    #[error("a stored demand or plan is not canonical")]
    Canonical,
}

impl From<rawr_identity::Allocation> for Error {
    fn from(_: rawr_identity::Allocation) -> Self {
        Self::Allocation
    }
}

impl From<rawr_import_vocabulary::Error> for Error {
    fn from(error: rawr_import_vocabulary::Error) -> Self {
        use rawr_import_vocabulary::Error as Vocabulary;
        match error {
            Vocabulary::Allocation => Self::Allocation,
            Vocabulary::IndexOverflow => Self::IndexOverflow,
            Vocabulary::InstanceMismatch => Self::InstanceMismatch,
            Vocabulary::UnconstrainedGeneric => Self::UnconstrainedGeneric,
            Vocabulary::Limit {
                resource,
                limit,
                actual,
            } => Self::Limit {
                resource,
                limit,
                actual,
            },
            Vocabulary::Encoding => Self::Encoding,
        }
    }
}

impl Serialize for UniqueIdentities<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut sequence = serializer.serialize_seq(Some(unique_identity_count(self.0)))?;
        for identity in unique_identities(self.0) {
            sequence.serialize_element(identity)?;
        }
        sequence.end()
    }
}

fn unique_identity_count(entries: &[Entry]) -> usize {
    unique_identities(entries).count()
}

fn unique_identities(entries: &[Entry]) -> impl Iterator<Item = &identity::Identity> {
    entries.iter().enumerate().filter_map(|(index, entry)| {
        (index == 0 || entries[index - 1].identity != entry.identity).then_some(&entry.identity)
    })
}

impl Write for Measured {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let Some(actual) = self.bytes.checked_add(buffer.len()) else {
            self.overflow = true;
            return Err(io::Error::other("canonical demand byte count overflowed"));
        };
        self.bytes = actual;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Write for Hashed {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let Some(actual) = self.bytes.checked_add(buffer.len()) else {
            self.overflow = true;
            return Err(io::Error::other("canonical surface byte count overflowed"));
        };
        self.bytes = actual;
        self.digest.update(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::adapter::{Declaration, Operation};
    use super::{Error, Origin, Snapshot};
    use crate::classify::Policy;
    use rawr_import_vocabulary::surface::identity;

    fn contract() -> crate::Contract<crate::Classified> {
        crate::test_fixture::graph()
            .classify(
                &Policy::standard(),
                &rawr_import_vocabulary::limits::Limits::standard(),
            )
            .expect("fixture graph classifies")
    }

    fn snapshot(contents: &[u8], limits: &rawr_import_vocabulary::limits::Limits) -> Snapshot {
        let mut builder = Snapshot::builder(limits);
        builder
            .entry("/fixture/Cargo.toml")
            .expect("snapshot entry is bounded");
        builder
            .file("/fixture/main.rs", contents)
            .expect("snapshot input is bounded");
        builder.seal().expect("snapshot has one exact input")
    }

    fn p2_limits(
        retained_bytes: usize,
        retained_items: usize,
        string_bytes: usize,
    ) -> rawr_import_vocabulary::limits::Limits {
        let mut limits = rawr_import_vocabulary::limits::Limits::fixture(
            retained_bytes,
            retained_items,
            string_bytes,
        );
        limits.classified_contract_items = retained_items;
        limits.classified_contract_bytes = retained_bytes;
        limits
    }

    #[test]
    fn body_change_rebinds_demand_without_changing_its_surface() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let contract = contract();
        let identity = contract
            .outcomes()
            .next()
            .expect("fixture has a struct")
            .identity()
            .to_identity();
        let origin = Origin::checked("/fixture/main.rs", 0, 4).expect("origin is bounded");
        let mut first = contract
            .compiler((), snapshot(b"Pair", &limits), &limits)
            .expect("compiler binds first snapshot");
        first
            .require(contract.outcome(&identity).unwrap(), origin.clone())
            .expect("struct demand is admitted");
        let first = first.seal().expect("first demand seals");
        let mut changed = contract
            .compiler((), snapshot(b"Pair // body", &limits), &limits)
            .expect("compiler binds changed snapshot");
        changed
            .require(contract.outcome(&identity).unwrap(), origin)
            .expect("same surface demand is admitted");
        let changed = changed.seal().expect("changed demand seals");

        assert_ne!(first.snapshot(), changed.snapshot());
        assert_ne!(first.canonical_bytes(), changed.canonical_bytes());
        assert_eq!(first.fingerprint(), changed.fingerprint());
    }

    #[test]
    fn cached_demand_replays_exact_entries_plans_fingerprint_and_allocation() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let contract = contract();
        let identity = contract
            .outcomes()
            .find(|outcome| outcome.representability().is_demandable())
            .expect("the fixture has one demandable outcome")
            .identity()
            .to_identity();
        let source = snapshot(b"Pair", &limits);
        let origin = Origin::checked("/fixture/main.rs", 0, 4).expect("origin is bounded");
        let mut compiler = contract
            .compiler((), source, &limits)
            .expect("the fixture compiler starts");
        compiler
            .require(contract.outcome(&identity).unwrap(), origin)
            .expect("the fixture demand is retained");
        let demand = compiler.seal().expect("the fixture demand seals");
        let canonical = demand.canonical_bytes().to_vec();
        let fingerprint = demand.fingerprint();
        let retained = demand.cached_retained_usage();
        let replayed =
            super::Demand::replay_cached(&canonical, retained, (), &contract, source, &limits)
                .expect("the cached fixture demand replays");
        assert_eq!(replayed.canonical_bytes(), canonical.as_slice());
        assert_eq!(replayed.fingerprint(), fingerprint);
        assert_eq!(replayed.cached_retained_usage(), retained);

        let mut trailing = canonical;
        trailing.push(b' ');
        assert!(
            super::Demand::replay_cached(&trailing, retained, (), &contract, source, &limits,)
                .is_err()
        );
    }

    #[test]
    fn sealed_demand_retains_one_exact_plan_per_unique_operation() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let contract = contract();
        let outcomes = contract.outcomes().collect::<Vec<_>>();
        let structure = outcomes[0];
        let enumeration = outcomes[1];
        let constant = outcomes[2];
        let function = outcomes[3];
        let rawr_import_vocabulary::classify::representability::Representability::Struct(
            structure_plan,
        ) = structure.representability()
        else {
            panic!("fixture structure is representable")
        };
        let rawr_import_vocabulary::classify::representability::Representability::Enum(
            enumeration_plan,
        ) = enumeration.representability()
        else {
            panic!("fixture enum is representable")
        };
        let constructor = structure_plan
            .constructor()
            .expect("fixture structure has an exact constructor")
            .try_clone()
            .expect("constructor selector clones fallibly");
        let field = structure_plan.fields()[0]
            .selector()
            .try_clone()
            .expect("field selector clones fallibly");
        let variant = enumeration_plan.variants()[1]
            .selector()
            .try_clone()
            .expect("variant selector clones fallibly");
        let mut compiler = contract
            .compiler((), snapshot(b"adapter plans", &limits), &limits)
            .expect("adapter-plan compiler starts");
        compiler
            .require(
                structure,
                Origin::checked("/fixture/main.rs", 0, 1).unwrap(),
            )
            .unwrap();
        compiler
            .require_selected(
                contract
                    .accept(&structure.identity().to_identity(), &constructor)
                    .unwrap(),
                "/fixture/main.rs",
                2,
                3,
            )
            .unwrap();
        compiler
            .require_selected(
                contract
                    .accept(&structure.identity().to_identity(), &field)
                    .unwrap(),
                "/fixture/main.rs",
                4,
                5,
            )
            .unwrap();
        compiler
            .require_selected(
                contract
                    .accept(&enumeration.identity().to_identity(), &variant)
                    .unwrap(),
                "/fixture/main.rs",
                6,
                7,
            )
            .unwrap();
        for (index, outcome) in [constant, function].into_iter().enumerate() {
            compiler
                .require(
                    outcome,
                    Origin::checked("/fixture/main.rs", 8 + index as u32, 9 + index as u32)
                        .unwrap(),
                )
                .unwrap();
        }
        compiler
            .require(
                function,
                Origin::checked("/fixture/main.rs", 20, 21).unwrap(),
            )
            .unwrap();
        let demand = compiler.seal().expect("adapter plans seal");

        assert_eq!(demand.entries().len(), 7);
        assert_eq!(demand.adapter_plans().len(), 6);
        assert!(demand.adapter_plans().iter().any(|plan| {
            plan.export().root_alias() == "fixture"
                && plan.export().path().eq(["item_0"])
                && plan.name() == "Pair"
                && matches!(
                    plan.operation(),
                    Operation::Declaration {
                        kind: Declaration::Struct,
                        parameters,
                    } if parameters.is_empty()
                )
        }));
        assert!(demand.adapter_plans().iter().any(|plan| matches!(
            plan.operation(),
            Operation::StructConstructor {
                parameters,
                form: rawr_import_vocabulary::api::model::FieldForm::Record,
                fields,
                ..
            } if parameters.is_empty() && fields.len() == 2
                && fields[0].name() == "left"
                && fields[0].index() == 0
        )));
        assert!(demand.adapter_plans().iter().any(|plan| matches!(
            plan.operation(),
            Operation::StructField { parameters, field, .. }
                if parameters.is_empty()
                    && field.name() == "left"
                    && field.span().byte_range() == (10..14)
                    && matches!(
                        field.ty(),
                        rawr_import_vocabulary::classify::representability::convert::Type::Builtin(
                            rawr_import_vocabulary::classify::representability::convert::Builtin::I64
                        )
                    )
        )));
        assert!(demand.adapter_plans().iter().any(|plan| matches!(
            plan.operation(),
            Operation::EnumVariant {
                parameters,
                name,
                form: rawr_import_vocabulary::api::model::FieldForm::Tuple,
                fields,
                ..
            } if parameters.is_empty() && name.as_ref() == "Count" && fields.len() == 1
        )));
        assert!(demand.adapter_plans().iter().any(|plan| matches!(
            plan.operation(),
            Operation::Constant { ty, value, .. }
                if matches!(
                    ty,
                    rawr_import_vocabulary::classify::representability::convert::Type::Builtin(
                        rawr_import_vocabulary::classify::representability::convert::Builtin::I64
                    )
                ) && value
                    .as_ref()
                    .is_some_and(|value| value.ty() == "i64" && value.value() == "42")
        )));
        assert!(demand.adapter_plans().iter().any(|plan| {
            matches!(plan.operation(), Operation::Function { signature, .. } if signature.inputs().len() == 1)
                && plan.origin().source().byte_range() == (103..104)
                && plan.origin().declaration().byte_range() == (60..78)
                && plan.identity().as_bytes() != &[0; 32]
        }));
    }

    #[test]
    fn unresolved_generic_structure_is_rejected_before_demand_or_adapter() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        // A struct whose every parameter has a default is reached at that
        // instance, as iced's `Rectangle<T = f32>` is `Rectangle<f32>`.
        let contract = crate::test_fixture::iced_profile()
            .classify(&Policy::standard(), &limits)
            .expect("iced-profile fixture classifies");
        let rectangle = contract
            .outcomes()
            .find(|outcome| outcome.name() == "Rectangle")
            .expect("fixture has one generic Rectangle");
        let mut compiler = contract
            .compiler((), snapshot(b"Rectangle", &limits), &limits)
            .expect("defaulted-structure compiler starts");
        compiler
            .require(
                rectangle,
                Origin::checked("/fixture/main.rs", 0, 1).unwrap(),
            )
            .expect("a defaulted generic struct is demandable");

        // One with a parameter without a default is not.
        let contract = crate::test_fixture::native_shapes()
            .classify(&Policy::standard(), &limits)
            .expect("native-shapes fixture classifies");
        let outcome = contract
            .outcomes()
            .find(|outcome| outcome.name() == "Pair")
            .expect("fixture has one generic Pair");
        let rawr_import_vocabulary::classify::representability::Representability::Struct(plan) =
            outcome.representability()
        else {
            panic!("Pair is a structural outcome")
        };
        let field = plan
            .fields()
            .first()
            .expect("Pair has a field selector")
            .selector();
        let mut compiler = contract
            .compiler((), snapshot(b"Pair", &limits), &limits)
            .expect("generic-structure compiler starts");

        assert!(matches!(
            compiler.require(outcome, Origin::checked("/fixture/main.rs", 0, 1).unwrap()),
            Err(Error::UnconstrainedGeneric)
        ));
        assert!(matches!(
            compiler.require_selected(
                contract
                    .accept(
                        &outcome.identity().to_identity(),
                        &field.try_clone().unwrap()
                    )
                    .unwrap(),
                "/fixture/main.rs",
                2,
                3
            ),
            Err(Error::UnconstrainedGeneric)
        ));
        let empty = rawr_import_vocabulary::surface::instance::Arguments::new(
            Box::default(),
            Box::default(),
            Box::default(),
            None,
            &limits,
        )
        .expect("empty arguments are bounded");
        assert!(matches!(
            compiler.require_instance(
                contract
                    .accept(
                        &outcome.identity().to_identity(),
                        &field.try_clone().unwrap()
                    )
                    .unwrap(),
                empty,
                "/fixture/main.rs",
                4,
                5
            ),
            Err(Error::UnconstrainedGeneric)
        ));
        assert!(matches!(
            super::adapter::Plan::try_new(&contract, outcome, &outcome.identity().to_identity()),
            Err(Error::AdapterPlan {
                reason: "generic structural adapter requires concrete substitution proof",
            })
        ));
    }

    #[test]
    fn exact_receiver_plan_and_surface_fingerprint_remain_stable() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let contract = crate::test_fixture::representability_families()
            .classify(&Policy::standard(), &limits)
            .expect("receiver fixture classifies");
        let method = contract.outcomes().nth(1).expect("fixture method exists");
        let compile = |range: std::ops::Range<u32>| {
            let mut compiler = contract
                .compiler((), snapshot(b"receiver", &limits), &limits)
                .expect("receiver compiler starts");
            compiler
                .require(
                    method,
                    Origin::checked("/fixture/main.rs", range.start, range.end).unwrap(),
                )
                .unwrap();
            compiler.seal().expect("receiver demand seals")
        };
        let first = compile(0..1);
        let second = compile(2..3);

        assert_eq!(first.fingerprint(), second.fingerprint());
        assert_ne!(first.canonical_bytes(), second.canonical_bytes());
        assert!(matches!(
            first.adapter_plans()[0].operation(),
            Operation::Method {
                receiver: rawr_identity::ownership::Receiver::Shared,
                signature,
                ..
            } if signature.inputs().is_empty()
        ));
    }

    #[test]
    fn adapter_plan_allocation_accepts_its_exact_usage() {
        let standard = rawr_import_vocabulary::limits::Limits::standard();
        let contract = contract();
        let identity = contract
            .outcomes()
            .nth(3)
            .expect("fixture function exists")
            .identity()
            .to_identity();
        let seal = |limits: &rawr_import_vocabulary::limits::Limits| {
            let mut compiler = contract
                .compiler((), snapshot(b"plan allocation", limits), limits)
                .expect("allocation compiler starts");
            compiler
                .require(
                    contract.outcome(&identity).unwrap(),
                    Origin::checked("/fixture/main.rs", 0, 1).unwrap(),
                )
                .expect("one function use is retained");
            compiler.seal()
        };
        let demand = seal(&standard).expect("standard adapter plan seals");
        let exact_usage = demand._allocation.usage();
        let exact = p2_limits(exact_usage.1, exact_usage.0, standard.string_bytes);
        seal(&exact).expect("exact adapter-plan allocation seals");
    }

    #[test]
    fn demand_is_sorted_and_deduplicated() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let contract = contract();
        let identities = contract
            .outcomes()
            .take(2)
            .map(|outcome| outcome.identity().to_identity())
            .collect::<Vec<_>>();
        let late = Origin::checked("/fixture/main.rs", 8, 12).unwrap();
        let early = Origin::checked("/fixture/main.rs", 0, 4).unwrap();
        let mut compiler = contract
            .compiler((), snapshot(b"Pair Choice", &limits), &limits)
            .unwrap();
        compiler
            .require(contract.outcome(&identities[1]).unwrap(), late)
            .unwrap();
        compiler
            .require(contract.outcome(&identities[0]).unwrap(), early.clone())
            .unwrap();
        compiler
            .require(contract.outcome(&identities[0]).unwrap(), early)
            .unwrap();
        let demand = compiler.seal().unwrap();
        assert_eq!(demand.entries().len(), 2);
        assert!(demand.entries().is_sorted());
    }

    #[test]
    fn snapshot_and_origin_reject_noncanonical_evidence() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let mut order = Snapshot::builder(&limits);
        order.entry("e").unwrap();
        order.file("b", b"").unwrap();
        assert!(matches!(order.file("a", b""), Err(Error::SnapshotOrder)));
        assert!(matches!(
            Origin::checked("source", 5, 4),
            Err(Error::InvalidOrigin)
        ));

        let mut empty = Snapshot::builder(&limits);
        empty.entry("e").unwrap();
        assert!(matches!(empty.seal(), Err(Error::EmptySnapshot)));
    }

    #[test]
    fn export_position_is_not_semantic_identity() {
        let graph = crate::test_fixture::graph();
        let rawr_import_vocabulary::api::ledger::Path::Imported(original) =
            graph.exports().next().expect("fixture export")
        else {
            panic!("fixture starts with imported export");
        };
        let relocated = rawr_import_vocabulary::api::ledger::Export::new(
            original.key().clone(),
            original.target().clone(),
            original.aliases().cloned().collect(),
            original.reexports().cloned().collect(),
            rawr_import_vocabulary::api::model::Span::new(
                "elsewhere.rs".into(),
                80,
                90,
                8,
                0,
                8,
                10,
            ),
        );
        assert_eq!(
            identity::Export::imported(original),
            identity::Export::imported(&relocated)
        );
    }

    #[test]
    fn closed_selectors_produce_distinct_operation_identities() {
        let contract = crate::test_fixture::graph()
            .classify(
                &Policy::standard(),
                &rawr_import_vocabulary::limits::Limits::standard(),
            )
            .expect("fixture classifies");
        let base = contract
            .outcomes()
            .next()
            .expect("fixture outcome")
            .identity();
        let item = base
            .definition()
            .expect("imported identity has a definition");
        let selectors = [
            rawr_identity::Selector::Declaration,
            rawr_identity::Selector::StructConstructor(rawr_identity::Form::Unit),
            rawr_identity::Selector::StructField(rawr_identity::Field::new(0, "field".into())),
            rawr_identity::Selector::EnumVariant {
                index: 0,
                name: "Variant".into(),
                form: rawr_identity::Form::Tuple { arity: 1 },
            },
            rawr_identity::Selector::Function { item },
            rawr_identity::Selector::Constant { item },
            rawr_identity::Selector::Method {
                item,
                receiver: rawr_identity::ownership::Receiver::Owned,
            },
            rawr_identity::Selector::Method {
                item,
                receiver: rawr_identity::ownership::Receiver::Shared,
            },
            rawr_identity::Selector::Method {
                item,
                receiver: rawr_identity::ownership::Receiver::Mutable,
            },
            rawr_identity::Selector::AssociatedFunction { item },
            rawr_identity::Selector::AssociatedConstant { item },
            rawr_identity::Selector::Unavailable,
        ];
        let identities = selectors
            .into_iter()
            .map(|selector| base.selected(selector))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(identities.len(), 12);
    }
}
