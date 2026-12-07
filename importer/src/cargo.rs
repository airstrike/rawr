//! Final-form Cargo resolution under one sealed project/config authority.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::Digest as _;
use sha2::Sha256;
use toml_edit::{value, Array, DocumentMut, InlineTable, Item, Table, Value};

use crate::process::{self, Native, ProductionReplay, Program, ToolPaths};
use crate::{Error, Result};
pub use rawr_import_vocabulary::limits::Limits;
use rawr_import_vocabulary::limits::JSON_BYTES;
#[cfg(all(test, feature = "rustc-driver"))]
use rawr_import_vocabulary::limits::{
    CANONICAL_BYTES, CANONICAL_ITEMS, CLASSIFIED_CONTRACT_BYTES, CLASSIFIED_CONTRACT_ITEMS,
    INPUT_PROOF_BYTES, ITEMS, RETAINED_GRAPH_BYTES, RETAINED_GRAPH_ITEMS,
};

pub mod config;
pub(crate) mod execution;
pub(crate) mod internal;
mod lease;
pub(crate) mod messages;
pub mod resolution;
#[cfg(feature = "rustc-driver")]
pub use resolution::owner::Expander;
pub mod toolchain;
pub mod unit;
pub mod universe;
#[cfg(test)]
mod workspace_tests;

const HARNESS_DIRECTORY: &str = "resolution";
const PROVISIONAL_DIRECTORY: &str = "provisional";
const CANDIDATE_DIRECTORY: &str = "candidates";
const UNIVERSE_RECEIPT: &str = "resolution-universe.json";
/// Every workspace manifest a persisted resolution read, and its digest of
/// them (`input::workspace::Image::record`).
const WORKSPACE_RECORD: &str = "resolution-workspace.json";
const HARNESS_MANIFEST: &str = "Cargo.toml";
const HARNESS_SOURCE: &str = "#![forbid(unsafe_code)]\n\
    /// Keeps the final-form resolution package a normal library target.\n\
    pub fn rawr_resolution_harness() {}\n";
const HARNESS_PACKAGE: &str = "rawr-resolution-harness";
const HARNESS_VERSION: &str = "0.0.0";
const HARNESS_EDITION: &str = "2024";
/// The harness table that holds Rawr's own crate, which the generated
/// runner moves to its `[dependencies]`.
pub const BUILD_DEPENDENCIES: &str = "build-dependencies";
const PROFILE_DEFAULT: &str = "dev";
/// Physical bound on the directory entries swept when retiring stale
/// temporaries from a Rawr-owned resolution harness. Fixed at the 4,096 figure
/// (the standard package envelope) this sweep has always refused at; it is a
/// finite-work ceiling over a directory Rawr owns, not an input measure, so it
/// never follows the `packages` figure.
const HARNESS_ENTRIES: usize = 4_096;
const _: () = assert!(JSON_BYTES <= rawr_import_vocabulary::limits::process::CAPTURE_BYTES);
const LEASE_FILE: &str = ".resolution.lock";
const AUTHORITATIVE_TARGET_DIRECTORY: &str = "authoritative-target";
// 2: the build runs in the shared build directory and relocates what it reads.
const FINAL_COMMAND_SCHEMA: u32 = 2;

fn versioned_target_directory(harness_root: &Path) -> PathBuf {
    harness_root.join(AUTHORITATIVE_TARGET_DIRECTORY)
}

static TEMPORARY_ID: AtomicU64 = AtomicU64::new(1);

/// The native Cargo lane: the right to run one heavyweight Cargo operation.
///
/// A run owner makes one lane and lends it `&mut` to each resolution,
/// publication and runner build, so the borrow checker keeps a second
/// operation of that owner from starting while one runs (#1824). Work of
/// two owners, in two processes or on two threads, meets at the store's and
/// the project's file leases instead. The lane keeps what that work asked of
/// the project's compiler, for as long as the owner holds it.
#[derive(Default)]
pub struct Lane {
    compilers: crate::runner::runtime::Compilers,
}

#[cfg(test)]
std::thread_local! {
    static OWNED_AUTHORITIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A SHA-256 content identity retained without exposing mutable bytes.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub struct Digest([u8; 32]);

impl Lane {
    /// The lane of a new run owner.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            compilers: crate::runner::runtime::Compilers::new(),
        }
    }

    /// What the owner's work asked of the project's compiler.
    pub(crate) fn compilers(&mut self) -> &mut crate::runner::runtime::Compilers {
        &mut self.compilers
    }
}

/// A program's library closure for intrinsic inventories ([`Request::closure`]).
#[cfg(feature = "rustc-driver")]
#[derive(Default)]
pub struct Closure {
    /// Every library crate, declared by its crate name, and by name and
    /// version where two versions of one crate share the name.
    pub dependencies: Vec<config::Dependency>,
    /// Each alias the program declares, with the crate name it names.
    pub aliases: Vec<(Box<str>, Box<str>)>,
    /// Each crate's name, compiler unit and native input witness.
    pub units: Vec<(Box<str>, Box<str>, [u8; 32])>,
    /// Each compiler unit's machine-wide key, for a crate whose whole
    /// closure comes from registries and git commits (`extract::shared`).
    pub shared: BTreeMap<Box<str>, Box<str>>,
    /// The packages that run a build script in a shared unit's closure,
    /// for a unit with any: its entry is shared only where the project's
    /// build gives the outputs the nightly's did (#403).
    pub scripts: BTreeMap<Box<str>, Box<[Box<str>]>>,
    /// Where machine-wide entries live, under rawr's home.
    pub home: PathBuf,
}

/// The name each library of a closure is declared by, keyed by its package
/// id, from each library's crate name, package id and version. A crate name
/// no other library shares is its own name. Libraries that share one, as
/// rustc-hash 1 and 2 under iced do, are named by name and version, and
/// numbered after that where one version comes from two sources. No two
/// libraries get one name.
#[cfg(feature = "rustc-driver")]
fn closure_aliases<'a>(
    libraries: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
) -> BTreeMap<&'a str, String> {
    let mut by_name = BTreeMap::<&str, Vec<(&str, &str)>>::new();
    for (name, package_id, version) in libraries {
        by_name.entry(name).or_default().push((package_id, version));
    }
    let mut taken = by_name
        .iter()
        .filter(|(_, packages)| packages.len() == 1)
        .map(|(name, _)| (*name).to_owned())
        .collect::<BTreeSet<_>>();
    let mut names = BTreeMap::new();
    for (name, mut packages) in by_name {
        if let [(package_id, _)] = packages.as_slice() {
            names.insert(*package_id, name.to_owned());
            continue;
        }
        packages.sort_unstable();
        for (package_id, version) in packages {
            let base = format!("{name}_{}", version.replace(['.', '-', '+'], "_"));
            let mut candidate = base.clone();
            let mut count = 1;
            while !taken.insert(candidate.clone()) {
                count += 1;
                candidate = format!("{base}_{count}");
            }
            names.insert(package_id, candidate);
        }
    }
    names
}

#[cfg(all(test, feature = "rustc-driver"))]
mod closure_alias_tests {
    use super::closure_aliases;

    /// iced's closure has two versions of rustc-hash, and a version can
    /// come from two sources; each library still gets its own name, and
    /// a name no other library shares stays the crate name.
    #[test]
    fn libraries_sharing_a_crate_name_get_distinct_names() {
        let names = closure_aliases([
            ("rustc_hash", "registry#rustc-hash@1.1.0", "1.1.0"),
            ("rustc_hash", "registry#rustc-hash@2.1.3", "2.1.3"),
            ("iced_core", "git#iced_core@0.14.0", "0.14.0"),
            ("lyon", "registry#lyon@1.0.1", "1.0.1"),
            ("lyon", "git#lyon@1.0.1", "1.0.1"),
            ("lyon_1_0_1", "registry#lyon_1_0_1@0.1.0", "0.1.0"),
        ]);
        assert_eq!(names["registry#rustc-hash@1.1.0"], "rustc_hash_1_1_0");
        assert_eq!(names["registry#rustc-hash@2.1.3"], "rustc_hash_2_1_3");
        assert_eq!(names["git#iced_core@0.14.0"], "iced_core");
        assert_eq!(names["git#lyon@1.0.1"], "lyon_1_0_1_2");
        assert_eq!(names["registry#lyon@1.0.1"], "lyon_1_0_1_3");
        assert_eq!(names["registry#lyon_1_0_1@0.1.0"], "lyon_1_0_1");
        let mut distinct = names.values().collect::<Vec<_>>();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), names.len());
    }
}

/// Staged inputs that can only become a `Request` after canonical sealing.
pub struct Builder {
    inventory: bool,
    limits: Limits,
    project_root: PathBuf,
    cache_root: PathBuf,
    environment: Option<config::Environment>,
    cargo_authority: Option<PathBuf>,
    target: Option<Box<str>>,
    profile: Box<str>,
    dependencies: Vec<config::Dependency>,
    policy: Option<crate::extract::Policy>,
    universe: Option<universe::Catalog>,
    demand: std::collections::BTreeMap<Box<[Box<str>]>, rawr_import_model::crate_demand::Level>,
    recorded: Vec<PathBuf>,
    called: Vec<PathBuf>,
    /// Packages the request's `[patch]` names a path for.
    patches: Vec<Patch>,
}

/// A package a request's `[patch]` replaces by the one at a path
/// ([`Builder::patch`]).
struct Patch {
    /// `crates-io`, or a git URL.
    source: Box<str>,
    name: Box<str>,
    directory: PathBuf,
}

/// One Rust path Rawr names, root alias first, and how much of what it
/// names the probe reads (D1127.1).
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Serialize)]
pub(crate) struct DemandPath {
    pub(crate) path: Box<[Box<str>]>,
    pub(crate) level: rawr_import_model::crate_demand::Level,
}

/// A canonical root/config/dependency/target/toolchain request proof.
pub struct Request {
    inventory: bool,
    #[cfg(feature = "rustc-driver")]
    inputs_only: bool,
    project_root: PathBuf,
    cache_root: PathBuf,
    authority: Authority,
    /// The env's installed set, which a resolution with no lock of the
    /// project's starts from (D1153.2). Empty for a project with a lock or a
    /// local env.
    installed: rawr_location::env::Installed,
    inputs: Box<[Input]>,
    config: config::Provenance,
    toolchain: toolchain::Requirement,
    target: Box<str>,
    profile: Box<str>,
    dependencies: Box<[config::Selected]>,
    policy: crate::extract::Policy,
    universe: Option<universe::Catalog>,
    parallelism: process::parallelism::Proof,
    internal: internal::Seed,
    /// The Rust paths Rawr names; a dependency they name is
    /// extracted from them instead of from every public path.
    demand: Box<[DemandPath]>,
    /// The generated crates whose check records the native instances of
    /// marked generics, by their manifest directories (D866).
    recorded: Box<[PathBuf]>,
    /// The crates whose check records each call of their generic bodies
    /// beside their artifacts, by their manifest directories: every linked
    /// copy, whenever a start has linked crates (D1131.1, D1135.1).
    called: Box<[PathBuf]>,
    /// The record the generated crates' table was written from, when a
    /// new one is to stop the build before its probe (D869). It is no
    /// input of the product: a build that records the same one goes on.
    #[cfg(feature = "rustc-driver")]
    kept: Option<rawr_import_model::record::Record>,
    /// The bodies the generated crates' trampolines were written with,
    /// when a check that has them written again is to stop the build
    /// before its probe (#1807). It is no input of the product either.
    #[cfg(feature = "rustc-driver")]
    bodies: Option<rawr_import_model::uses::Bodies>,
    /// Whether a crate `called` names had no cell when the program was
    /// loaded, so the build stops after its check, before the probe, and
    /// the prepared set is computed from the rows it wrote (D1132.1). It
    /// is no input of the product either.
    #[cfg(feature = "rustc-driver")]
    calls_missing: bool,
    /// The shared tables' replays the owner of this request kept from its
    /// last round (#1845). They are no input of the product: a replay is
    /// taken only for the same table and demand.
    #[cfg(feature = "rustc-driver")]
    tables: crate::extract::plan::replayed::Tables,
}

/// A currently validated semantic resolution owner ready for API publication.
#[cfg(feature = "rustc-driver")]
pub struct Prepared {
    owner: resolution::owner::Resolved,
}

#[cfg(feature = "rustc-driver")]
impl Prepared {
    /// The shared tables this preparation used or extracted, to settle
    /// once the runner builds (`crate::bindings`).
    pub fn settlement(&mut self) -> crate::bindings::Settlement {
        match &mut self.owner {
            resolution::owner::Resolved::Owner(owner) => owner.settlement(),
            resolution::owner::Resolved::Shared(shared) => shared.settlement(),
            resolution::owner::Resolved::Recorded(_) => crate::bindings::Settlement::default(),
        }
    }

    /// What a derive's expansion runs against in this resolution's build
    /// (#593): its target, its dependencies' directories and the selected
    /// crates' artifacts. `None` when shared bindings answered it, so no
    /// nightly build ran, or it selected no crate.
    pub fn expansion_basis(&self) -> Option<rawr_import_vocabulary::expand::Basis> {
        match &self.owner {
            resolution::owner::Resolved::Owner(owner) => {
                Some(crate::expand::launch::basis(owner.expansion()))
                    .filter(|basis| !basis.externs.is_empty())
            }
            resolution::owner::Resolved::Shared(_) | resolution::owner::Resolved::Recorded(_) => {
                None
            }
        }
    }

    /// What a crate macro's expansion runs against when shared bindings
    /// answered this resolution: its harness, built again once an
    /// expansion needs it. `None` for one that kept its own build.
    pub fn expander(&self) -> Option<Expander> {
        match &self.owner {
            resolution::owner::Resolved::Shared(shared) => Some(shared.expander()),
            resolution::owner::Resolved::Owner(_) | resolution::owner::Resolved::Recorded(_) => {
                None
            }
        }
    }

    /// The instances native code calls marked generics at, as this run's
    /// check recorded them beside each selected crate's artifact (D866):
    /// only a generated crate's check records any. `None` when shared
    /// bindings replayed and no check ran. A build whose check recorded
    /// other instances than the request kept stopped before its probe
    /// ([`Request::kept_instances`]), and has its record and no API.
    ///
    /// # Errors
    ///
    /// A record can't be read.
    pub fn recorded_instances(&self) -> std::io::Result<Option<rawr_import_model::record::Record>> {
        let owner = match &self.owner {
            resolution::owner::Resolved::Owner(owner) => owner,
            resolution::owner::Resolved::Shared(_) => return Ok(None),
            resolution::owner::Resolved::Recorded(stopped) => {
                return Ok(Some(stopped.instances.clone()));
            }
        };
        let basis = crate::expand::launch::basis(owner.expansion());
        let mut instances = Vec::new();
        for (_, artifact, _) in basis.externs.iter() {
            if let Some(record) = rawr_import_model::record::Record::read(Path::new(&**artifact))? {
                instances.extend_from_slice(record.instances());
            }
        }
        Ok(Some(rawr_import_model::record::Record::new(instances)))
    }

    /// The rows of each call of the generic bodies of the crates whose
    /// cells were missing, by each unit's package id, as the build that
    /// stopped for them wrote them beside each unit's artifact (D1132.2).
    /// A fresh unit keeps the rows its last check wrote. `None` when the
    /// build didn't stop for them.
    pub fn recorded_calls(&self) -> Option<&[(Box<str>, String)]> {
        match &self.owner {
            resolution::owner::Resolved::Recorded(stopped) => stopped.calls.as_deref(),
            resolution::owner::Resolved::Owner(_) | resolution::owner::Resolved::Shared(_) => None,
        }
    }

    /// What native code uses of the marked modules, as this run's check
    /// recorded it beside the generated crates' artifacts (D935.3), a
    /// build that stopped before its probe's too. `None` when shared
    /// bindings replayed and no check ran, or no generated crate has a
    /// record.
    ///
    /// # Errors
    ///
    /// A record can't be read.
    pub fn recorded_uses(&self) -> std::io::Result<Option<rawr_import_model::uses::Uses>> {
        match &self.owner {
            resolution::owner::Resolved::Owner(owner) => {
                let basis = crate::expand::launch::basis(owner.expansion());
                rawr_import_model::uses::Uses::recorded(basis.artifacts())
            }
            resolution::owner::Resolved::Shared(_) => Ok(None),
            resolution::owner::Resolved::Recorded(stopped) => Ok(stopped.uses.clone()),
        }
    }

    /// Keep in `kept` the shared tables' replays this preparation read,
    /// for its next round (#1845).
    pub fn keep_tables(&mut self, kept: &mut crate::api::retained::Kept) {
        if let resolution::owner::Resolved::Shared(shared) = &mut self.owner
            && let Some(tables) = shared.take_tables()
        {
            kept.set_tables(tables);
        }
    }

    /// Whether every selected crate replayed shared bindings, so no nightly
    /// build or probe ran.
    pub fn is_shared(&self) -> bool {
        matches!(self.owner, resolution::owner::Resolved::Shared(_))
    }

    /// Publish this currently validated owner through the extraction API node.
    pub fn publish(self, limits: &Limits) -> Result<crate::api::fresh::Fresh> {
        match self.owner {
            resolution::owner::Resolved::Owner(owner) => owner.publish(limits),
            resolution::owner::Resolved::Shared(_) => {
                unreachable!("shared bindings publish through the retained API, never `publish`")
            }
            resolution::owner::Resolved::Recorded(_) => Err(stopped()),
        }
    }

    /// Retain API data for audited classification before its current consumer union.
    pub fn retain_api(self, limits: &Limits) -> Result<crate::api::retained::Continuation> {
        match self.owner {
            resolution::owner::Resolved::Owner(owner) => owner.retain_api(limits),
            resolution::owner::Resolved::Shared(shared) => (*shared).retain_api(limits),
            resolution::owner::Resolved::Recorded(_) => Err(stopped()),
        }
    }
}

/// The API of a build that stopped for its new record of instances: there
/// is none, as its crates are written and checked again first.
#[cfg(feature = "rustc-driver")]
fn stopped() -> Error {
    Error::Request {
        reason: "the generated crates recorded new instances and are checked again first".into(),
    }
}

/// The immutable final-form manifest, lock, config, metadata, and unit proof.
pub struct Resolution {
    context: std::rc::Rc<crate::context::Context>,
    project_root: PathBuf,
    cache_root: PathBuf,
    retained_inputs: Box<[Input]>,
    retained_config: config::Provenance,
    harness_root: PathBuf,
    manifest: Digest,
    source: Digest,
    lock: Digest,
    authority: Digest,
    config: Digest,
    metadata: unit::Metadata,
    cargo_allocation: unit::Allocation,
    selected: Box<[Selection]>,
    build_unit: unit::BuildGraph,
    toolchain: toolchain::Proof,
    target: Box<str>,
    profile: Box<str>,
    policy: crate::extract::Policy,
    input: crate::input::Baseline,
    internal: internal::Recipe,
    #[cfg(test)]
    observations: Option<Retained>,
    universe: Option<universe::Proof>,
    #[cfg(feature = "rustc-driver")]
    dag: Option<DagResolution>,
    #[cfg(feature = "rustc-driver")]
    capture: Option<crate::extract::plan::Capture>,
    /// Each library unit's machine-wide key, for a closure probe: set only
    /// for a unit whose whole closure is immutable (`extract::shared`), with
    /// the packages in it that run a build script.
    #[cfg(feature = "rustc-driver")]
    closure_keys: BTreeMap<Box<str>, ClosureKey>,
    /// The nightly build's build-script outputs by package, for a capture
    /// of intrinsic facts: an entry whose closure runs a build script is
    /// shared only where the project's build gives the same (#403).
    #[cfg(feature = "rustc-driver")]
    nightly_scripts: crate::applicability::store::Scripts,
}

/// A unit's machine-wide key and the packages in its closure that run a
/// build script.
#[cfg(feature = "rustc-driver")]
type ClosureKey = (Box<str>, Box<[Box<str>]>);

/// Completed observations without consuming the request that must validate reuse.
struct CompletedHarness {
    context: std::rc::Rc<crate::context::Context>,
    harness_root: PathBuf,
    manifest: Digest,
    source: Digest,
    lock: Digest,
    metadata: unit::Metadata,
    cargo_allocation: unit::Allocation,
    selected: Box<[Selection]>,
    build_unit: unit::BuildGraph,
    toolchain: toolchain::Proof,
    input: crate::input::Baseline,
    internal: internal::Recipe,
    observations: Option<Retained>,
    universe: Option<universe::Proof>,
    /// The evidence `universe` completed, with the receipt it wrote: what
    /// a replay of the sealed bundle completes again (#1836).
    #[cfg(feature = "rustc-driver")]
    replayed: Option<universe::Pending>,
    #[cfg(feature = "rustc-driver")]
    capture: Option<crate::extract::plan::Capture>,
    /// The shared tables this extraction leaves to publish.
    #[cfg(feature = "rustc-driver")]
    settlement: Vec<crate::bindings::Settled>,
    #[cfg(feature = "rustc-driver")]
    closure_units: Option<Box<[u8]>>,
    #[cfg(feature = "rustc-driver")]
    nightly_scripts: crate::applicability::store::Scripts,
}

impl CompletedHarness {
    fn into_resolution(self, request: Request) -> Resolution {
        #[cfg(feature = "rustc-driver")]
        let closure_keys = match &self.closure_units {
            Some(units) => {
                let selected = self
                    .build_unit
                    .artifacts()
                    .iter()
                    .filter_map(|output| {
                        Some(crate::extract::shared::Selected {
                            unit_key: output.semantic_key(),
                            package_id: output.package_id(),
                            target: output.target().to_str()?,
                            mode: output.mode(),
                            features: output.features(),
                        })
                    })
                    .collect::<Vec<_>>();
                crate::extract::shared::keys(
                    units,
                    &self.metadata,
                    &selected,
                    self.toolchain.rustc_commit(),
                    self.toolchain.host(),
                    &request.target,
                    &request.config.rustflags(
                        &request.project_root,
                        self.toolchain.native_paths().1,
                        &request.target,
                    ),
                )
                .into_iter()
                // A closure that runs a build script may give the nightly
                // other outputs than the project's own build: its entry is
                // shared only where they agree (#399, #403).
                .map(|(unit, shared)| (unit, (shared.key, shared.scripts)))
                .collect()
            }
            _ => BTreeMap::new(),
        };
        Resolution {
            context: self.context,
            project_root: request.project_root,
            cache_root: request.cache_root,
            retained_inputs: request.inputs,
            authority: request.authority.digest,
            config: request.config.digest(),
            retained_config: request.config,
            harness_root: self.harness_root,
            manifest: self.manifest,
            source: self.source,
            lock: self.lock,
            selected: self.selected,
            metadata: self.metadata,
            cargo_allocation: self.cargo_allocation,
            build_unit: self.build_unit,
            toolchain: self.toolchain,
            target: request.target,
            profile: request.profile,
            policy: request.policy,
            input: self.input,
            internal: self.internal,
            #[cfg(test)]
            observations: self.observations,
            universe: self.universe,
            #[cfg(feature = "rustc-driver")]
            dag: None,
            #[cfg(feature = "rustc-driver")]
            capture: self.capture,
            #[cfg(feature = "rustc-driver")]
            closure_keys,
            #[cfg(feature = "rustc-driver")]
            nightly_scripts: self.nightly_scripts,
        }
    }
}

struct Harness {
    context: std::rc::Rc<crate::context::Context>,
    harness_root: PathBuf,
    manifest: Digest,
    source: Digest,
    lock: Digest,
    metadata: unit::Metadata,
    workspace: crate::input::workspace::Image,
    cargo_allocation: unit::Allocation,
    selected: Box<[Selection]>,
    toolchain: toolchain::Proof,
    internal: internal::Recipe,
    documents: Option<Documents>,
    universe: Option<universe::Pending>,
    initial: unit::BuildGraph,
    command_target: PathBuf,
    #[cfg(feature = "rustc-driver")]
    dag: Option<DagHarness>,
    #[cfg(feature = "rustc-driver")]
    extraction_plan: crate::extract::plan::Plan,
    /// A closure probe's unit graph, for its crates' machine-wide keys.
    #[cfg(feature = "rustc-driver")]
    closure_units: Option<Box<[u8]>>,
}

/// A prepared harness whose ordinary Build succeeded.
#[cfg(feature = "rustc-driver")]
struct Built {
    harness: Harness,
    build: crate::input::build::Build,
}

#[cfg(feature = "rustc-driver")]
impl Built {
    /// The instances this build's check recorded beside each selected
    /// crate's artifact (D866), as [`Prepared::recorded_instances`] reads
    /// them after the probe, and what native code uses of the marked
    /// modules (D935.3), as [`Prepared::recorded_uses`] reads it. `None`
    /// when an artifact or record can't be read: the probe and its
    /// completion find out why.
    fn recorded(
        &self,
        limits: &Limits,
    ) -> Option<(
        rawr_import_model::record::Record,
        Option<rawr_import_model::uses::Uses>,
    )> {
        let mut allocation = crate::extract::Allocation::new(limits);
        let selected = self
            .build
            .selected_artifacts(&self.harness.initial, &mut allocation)
            .ok()?;
        let mut instances = Vec::new();
        for artifact in &selected {
            if let Some(record) = rawr_import_model::record::Record::read(&artifact.rmeta).ok()? {
                instances.extend_from_slice(record.instances());
            }
        }
        let uses = rawr_import_model::uses::Uses::recorded(
            selected.iter().map(|artifact| artifact.rmeta.as_path()),
        )
        .ok()?;
        Some((rawr_import_model::record::Record::new(instances), uses))
    }
}

#[cfg(feature = "rustc-driver")]
impl Built {
    /// The rows each unit's check wrote beside its artifact (D1132.2), by
    /// its package id: every unit of the build, so a crate the program
    /// reaches only through another has its rows too.
    fn recorded_calls(&self) -> std::io::Result<Vec<(Box<str>, String)>> {
        self.build.recorded_calls()
    }
}

struct Documents {
    metadata: unit::Transport,
    units: unit::Transport,
}

/// A borrowed pair from one cold observation bundle or one framed historical record.
struct DocumentBytes<'bytes> {
    metadata: &'bytes [u8],
    units: &'bytes [u8],
}

impl<'bytes> DocumentBytes<'bytes> {
    fn from_record(record: &'bytes crate::input::stored::Record<'_>) -> Self {
        Self {
            metadata: record.metadata(),
            units: record.units(),
        }
    }
}

impl Documents {
    fn new(metadata: unit::Transport, units: unit::Transport) -> Self {
        Self { metadata, units }
    }
}

/// One complete cold observation bundle; none of its fields is a current receipt.
struct Retained {
    documents: Documents,
    build: crate::input::build::Retained,
}

struct CachedToolchain {
    context: crate::context::Context,
    attestation: std::sync::Arc<crate::node::Validated<toolchain::Attestation>>,
}

#[cfg(feature = "rustc-driver")]
struct DagHarness {
    context: crate::context::Context,
    request: Digest,
    unit: crate::node::Validated<crate::cargo::resolution::UnitGraph>,
}

#[cfg(feature = "rustc-driver")]
pub(crate) struct DagResolution {
    pub(crate) context: crate::context::Context,
    pub(crate) request: Digest,
    pub(crate) build: crate::node::Validated<crate::cargo::resolution::BuildProduct>,
}

struct Placement {
    root: PathBuf,
    request: Digest,
    state: PlacementState,
    exclusive: bool,
}

// Persisted is the usual state; boxing it would allocate per placement to shrink a local.
#[allow(clippy::large_enum_variant)]
enum PlacementState {
    Fresh,
    Persisted {
        lock: universe::Candidate,
        receipt: universe::Receipt,
    },
}

/// The three observations required while materializing a fresh versioned harness.
enum MetadataPhase {
    Provisional,
    Candidate,
}

struct Materialized {
    bytes: Box<[u8]>,
    internal: internal::Recipe,
    lock: universe::Candidate,
}

/// One exact alias-to-package identity and its canonical final-runner roles.
#[derive(Clone, Eq, PartialEq)]
pub struct Selection {
    alias: Box<str>,
    package_id: Box<str>,
    roles: config::Roles,
}

#[derive(Debug)]
struct Authority {
    resolver: Box<str>,
    retained: BTreeMap<Box<str>, Item>,
    digest: Digest,
    inputs: Box<[Input]>,
    /// The project's own `Cargo.lock`, which starts the harness resolution
    /// so Rawr's units are the ones `cargo build` already compiled.
    lock: Option<Box<[u8]>>,
}

#[derive(Debug)]
pub(crate) struct Input {
    path: PathBuf,
    digest: Option<Digest>,
    role: Role,
    /// Whether this is the manifest of Rawr's own crate, whose path is the
    /// host directory of the Rawr build that resolves it.
    rawr: bool,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Role {
    Manifest,
    Lock,
}

impl Role {
    /// The read bound for an input of this role: a manifest is the 1 MiB
    /// manifest class, and a lock is the lock class a large graph needs.
    const fn bytes(self) -> usize {
        match self {
            Self::Manifest => rawr_import_vocabulary::limits::process::TAIL_BYTES,
            Self::Lock => rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
        }
    }
}

impl Input {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn digest(&self) -> Option<&[u8; 32]> {
        self.digest.as_ref().map(Digest::as_bytes)
    }

    pub(crate) fn manifest(&self) -> Option<&Path> {
        (self.role == Role::Manifest).then_some(self.path())
    }
}

impl Digest {
    pub(crate) const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Borrow the exact 32-byte content identity.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for Request {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        struct Aliases<'request>(&'request [config::Selected]);
        impl fmt::Debug for Aliases<'_> {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter
                    .debug_list()
                    .entries(self.0.iter().map(config::Selected::alias))
                    .finish()
            }
        }
        formatter
            .debug_struct("Request")
            .field("project_root", &self.project_root)
            .field("cache_root", &self.cache_root)
            .field("authority", &self.authority.digest)
            .field("config", &self.config.digest())
            .field("target", &self.target)
            .field("profile", &self.profile)
            .field("dependency_aliases", &Aliases(&self.dependencies))
            .finish()
    }
}

impl fmt::Debug for Resolution {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Resolution")
            .field("harness_root", &self.harness_root)
            .field("manifest", &self.manifest)
            .field("source", &self.source)
            .field("lock", &self.lock)
            .field("authority", &self.authority)
            .field("config", &self.config)
            .field("metadata", &self.metadata.digest())
            .field("selected_count", &self.selected.len())
            .field("build_unit", &self.build_unit.digest())
            .field("toolchain", &self.toolchain)
            .field("target", &self.target)
            .field("profile", &self.profile)
            .finish()
    }
}

impl fmt::Debug for Digest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

impl fmt::Display for Digest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// Format into a string reserved at its exact length; a failed reservation
/// is an allocation failure.
pub(crate) fn formatted(arguments: fmt::Arguments<'_>) -> Result<String> {
    struct Counter(usize);
    impl fmt::Write for Counter {
        fn write_str(&mut self, value: &str) -> fmt::Result {
            self.0 = self.0.checked_add(value.len()).ok_or(fmt::Error)?;
            Ok(())
        }
    }
    let mut counter = Counter(0);
    fmt::write(&mut counter, arguments).map_err(|_| Error::Node {
        operation: "request formatted length",
        source: Box::new(crate::node::Error::Allocation),
    })?;
    let mut value = String::new();
    value
        .try_reserve_exact(counter.0)
        .map_err(|source| Error::Allocation {
            operation: "request formatted string",
            source,
        })?;
    fmt::write(&mut value, arguments).expect("formatting into a `String` never fails");
    Ok(value)
}

impl Request {
    /// Begin a request whose loose fields must still be promoted by `build`.
    pub fn builder(
        project_root: &Path,
        project_cache_root: &Path,
        limits: &Limits,
    ) -> Result<Builder> {
        Ok(Builder {
            inventory: false,
            limits: *limits,
            project_root: project_root.to_path_buf(),
            cache_root: project_cache_root.to_path_buf(),
            environment: None,
            cargo_authority: None,
            target: None,
            profile: PROFILE_DEFAULT.into(),
            dependencies: Vec::new(),
            policy: None,
            universe: None,
            demand: std::collections::BTreeMap::new(),
            recorded: Vec::new(),
            called: Vec::new(),
            patches: Vec::new(),
        })
    }

    /// Consume the sealed request into one exact Cargo resolution proof.
    pub fn resolve(self, lane: &mut Lane, native: &Native, limits: &Limits) -> Result<Resolution> {
        self.resolve_with(lane, native, limits, None)
    }

    /// Capture only normal-build input authority for a consuming application.
    /// No metadata probe is scheduled and this result cannot publish an API.
    #[cfg(feature = "rustc-driver")]
    pub(crate) fn native_inputs(
        mut self,
        lane: &mut Lane,
        native: &Native,
        limits: &Limits,
    ) -> Result<Resolution> {
        assert!(
            !self.inventory && self.demand.is_empty(),
            "native input capture never also captures API facts"
        );
        self.inputs_only = true;
        self.resolve(lane, native, limits)
    }

    /// Every library crate this request's build reaches, as an exact
    /// dependency at its resolved source, version and features, declared by
    /// its crate name; the alias each declared dependency had; and each
    /// crate's native input witness. An intrinsic inventory declares the
    /// whole closure, so each crate that can implement a trait has its own
    /// complete partition (D650.5), and a crate's witness keys its shared
    /// entry before any nightly build (D609.3). This runs the normal
    /// resolution only: no metadata probe.
    #[cfg(feature = "rustc-driver")]
    pub fn closure(mut self, lane: &mut Lane, native: &Native, limits: &Limits) -> Result<Closure> {
        self.inventory = false;
        self.demand = Box::default();
        self.inputs_only = true;
        let resolution = self.resolve(lane, native, limits)?;
        let metadata = &resolution.metadata;
        let declared = metadata.declared_packages();
        let root = metadata.root_package_id();
        let mut seen = BTreeSet::new();
        let mut closure = Closure::default();
        // Each library built for the program's target. A library only a
        // build script or proc macro links is built for the host, and
        // declaring it would build it a second time with the same key.
        let libraries = resolution.build_unit.artifacts().iter().filter(|output| {
            let kinds = output.target_kinds();
            output.platform().is_some()
                && kinds
                    .iter()
                    .any(|kind| matches!(kind.as_ref(), "lib" | "rlib"))
                && !kinds.iter().any(|kind| kind.as_ref() == "proc-macro")
                && Some(output.package_id()) != root
        });
        let mut units = Vec::new();
        for output in libraries {
            let package_id = output.package_id();
            if !seen.insert(package_id) {
                continue;
            }
            let package = metadata
                .package(package_id)
                .expect("each unit Cargo builds belongs to a package of its metadata");
            units.push((output, package));
        }
        let aliases = closure_aliases(units.iter().map(|(output, package)| {
            (output.crate_name(), output.package_id(), package.version())
        }));
        for (output, package) in units {
            let package_id = output.package_id();
            let name = output.crate_name();
            let alias = aliases[package_id].as_str();
            let dependency = match package.source() {
                unit::PackageSource::Path { .. } => {
                    config::Dependency::path(alias, package.root())?
                }
                unit::PackageSource::Registry { cargo_id, .. }
                    if cargo_id
                        .starts_with("registry+https://github.com/rust-lang/crates.io-index")
                        || cargo_id.starts_with("sparse+https://index.crates.io/") =>
                {
                    // Without its build metadata (`0.1.13+1.0.8`), which a
                    // requirement ignores and cargo warns about (#1891).
                    let version = package.version();
                    let (version, _) = version.split_once('+').unwrap_or((version, ""));
                    config::Dependency::registry(alias, &format!("={version}"))?
                }
                unit::PackageSource::Git { cargo_id, .. } => {
                    // The same source id as the project's, so the project's
                    // `Cargo.lock` pins the same commit.
                    let (url, reference) = config::GitReference::parse_source(cargo_id)
                        .expect("Cargo names each git source `git+<url>`");
                    config::Dependency::git(alias, url, reference)?
                }
                unit::PackageSource::Registry { cargo_id, .. } => {
                    return Err(Error::Request {
                        reason: format!(
                            "the crate `{} v{}` comes from the registry `{cargo_id}`, and rawr \
                             reads crates from crates.io, git and paths only",
                            package.name(),
                            package.version(),
                        )
                        .into_boxed_str(),
                    });
                }
            }
            .package(package.name())?
            .features(output.features().iter().map(AsRef::as_ref), false)?;
            closure.dependencies.push(dependency);
            for (alias, declared) in &declared {
                if *declared == package_id {
                    closure.aliases.push(((*alias).into(), name.into()));
                }
            }
            let witness = resolution
                .input
                .partition(output.semantic_key())
                .expect("an input-only resolution witnesses each library it builds");
            closure
                .units
                .push((name.into(), output.semantic_key().into(), witness));
        }
        closure.aliases.sort_unstable();
        closure.units.sort_unstable();
        for (unit, (key, scripts)) in &resolution.closure_keys {
            if !closure
                .units
                .iter()
                .any(|(_, candidate, _)| candidate == unit)
            {
                continue;
            }
            closure.shared.insert(unit.clone(), key.clone());
            if !scripts.is_empty() {
                closure.scripts.insert(unit.clone(), scripts.clone());
            }
        }
        closure.home = crate::bindings::format::inventories(&rawr_location::env::home_in(
            resolution.context.cargo_home(),
        ));
        Ok(closure)
    }

    /// This request, whose recorded crates' table holds `kept` (D869): a
    /// cold build whose check records other instances stops before its
    /// probe, as the crates are written and checked again with them first
    /// ([`Prepared::recorded_instances`]). The record is no input of the
    /// resolution: a build that records the same instances goes on.
    #[cfg(feature = "rustc-driver")]
    #[must_use]
    pub fn kept_instances(mut self, kept: rawr_import_model::record::Record) -> Self {
        self.kept = Some(kept);
        self
    }

    /// This request, whose recorded crates' trampolines have `bodies`
    /// (#1807): a cold build whose check records uses that have them
    /// written again stops before its probe, as a new instance does
    /// ([`Prepared::recorded_uses`]).
    #[cfg(feature = "rustc-driver")]
    #[must_use]
    pub fn kept_bodies(mut self, bodies: rawr_import_model::uses::Bodies) -> Self {
        self.bodies = Some(bodies);
        self
    }

    /// This request, a crate of whose `called` had no cell when the
    /// program was loaded (D1132.1): its authoritative build runs, though
    /// shared bindings or a kept product would answer it, and stops after
    /// its check, before its probe, with the rows it wrote
    /// ([`Prepared::recorded_calls`]).
    #[cfg(feature = "rustc-driver")]
    #[must_use]
    pub fn calls_missing(mut self) -> Self {
        self.calls_missing = true;
        self
    }

    /// Whether this request's build stops for the rows of crates whose
    /// cells were missing.
    #[cfg(feature = "rustc-driver")]
    pub(crate) const fn stops_for_calls(&self) -> bool {
        self.calls_missing && !self.called.is_empty()
    }

    /// This request, replaying the shared tables `kept` holds replays of
    /// for the same demand from them, not from the tables (#1845).
    #[cfg(feature = "rustc-driver")]
    #[must_use]
    pub fn kept_tables(mut self, kept: &crate::api::retained::Kept) -> Self {
        self.tables = kept.tables().clone();
        self
    }

    /// The shared tables' replays this request's owner kept.
    #[cfg(feature = "rustc-driver")]
    pub(crate) const fn tables(&self) -> &crate::extract::plan::replayed::Tables {
        &self.tables
    }

    /// Prepare the complete semantic owner before extraction, reusing an
    /// attested bundle when all current inputs still agree.
    #[cfg(feature = "rustc-driver")]
    pub fn prepare_cached(self, lane: &mut Lane, limits: &Limits) -> Result<Prepared> {
        self.prepare_cached_in(
            limits,
            &crate::supervisor::snapshot::attempt::Scope::begin(),
            lane,
            &mut resolution::Memos::default(),
        )
    }

    /// Prepare or fall back within the original reload attempt's cumulative
    /// validation budget, including all prior resident snapshot checks, on
    /// the owner's Cargo `lane`. What the owner's earlier preparations left
    /// in `memos` answers what they answered, and this one leaves its own
    /// there for the next.
    #[cfg(feature = "rustc-driver")]
    pub fn prepare_cached_in(
        self,
        limits: &Limits,
        scope: &crate::supervisor::snapshot::attempt::Scope,
        lane: &mut Lane,
        memos: &mut resolution::Memos,
    ) -> Result<Prepared> {
        assert!(
            !self.inventory,
            "an intrinsic acquisition resolves uncached; demand replay is not complete"
        );
        resolution::owner::prepare_cached_in(
            self,
            limits,
            scope,
            &crate::metrics::Current,
            lane,
            memos,
        )
        .map(|owner| Prepared { owner })
        .map_err(|source| Error::Node {
            operation: "complete resolution owner",
            source: Box::new(source),
        })
    }

    /// Resolve through the shared toolchain node before any tool discovery or
    /// version child is launched. Evidence-only callers retain [`Self::resolve`].
    pub fn resolve_cached(self, lane: &mut Lane, limits: &Limits) -> Result<Resolution> {
        assert!(
            !self.inventory,
            "an intrinsic acquisition resolves uncached; demand replay is not complete"
        );
        if self.universe.is_some() {
            let provisional_manifest = render_manifest(&self, None)?;
            if let Some(catalog) = self.universe.as_ref() {
                let _placement = select_placement(&self, catalog, &provisional_manifest)?;
            }
        }
        let context = crate::context::Context::capture_config(
            &self.project_root,
            &self.config,
            &self.target,
            limits,
        )
        .map_err(|error| Error::Request {
            reason: error.to_string().into_boxed_str(),
        })?;
        let attestation =
            toolchain::cached(&context, &crate::metrics::Current).map_err(|source| {
                Error::Node {
                    operation: "pinned toolchain",
                    source: Box::new(source),
                }
            })?;
        let native = Native::from_attestation(attestation.as_ref());
        let cached = CachedToolchain {
            context,
            attestation,
        };
        self.resolve_with(lane, &native, limits, Some(&cached))
    }

    /// The pinned native toolchain this request's project uses, through the
    /// shared toolchain node: no discovery when its attestation is current.
    #[cfg(feature = "rustc-driver")]
    pub fn pinned_native(&self, limits: &Limits) -> Result<Native> {
        let context = crate::context::Context::capture_config(
            &self.project_root,
            &self.config,
            &self.target,
            limits,
        )
        .map_err(|error| Error::Request {
            reason: error.to_string().into_boxed_str(),
        })?;
        let attestation =
            toolchain::cached(&context, &crate::metrics::Current).map_err(|source| {
                Error::Node {
                    operation: "pinned toolchain",
                    source: Box::new(source),
                }
            })?;
        Ok(Native::from_attestation(attestation.as_ref()))
    }

    fn resolve_with(
        self,
        lane: &mut Lane,
        native: &Native,
        limits: &Limits,
        cached: Option<&CachedToolchain>,
    ) -> Result<Resolution> {
        crate::progress::resolved();
        let native = native.production();
        let _lease_owner = acquire_lease(&self, "acquire resolution cache lease")?;
        let harness = self
            .prepare_harness(&native, limits, limits, cached)
            .map_err(|error| self.settle(limits, None, error))?;
        self.resolve_under_epoch(lane, &native, harness, limits)
    }

    /// Enter the private nonpublishing lane while retaining production authority.
    #[cfg(feature = "rustc-driver")]
    pub(crate) fn resolve_evidence(
        self,
        lane: &mut Lane,
        native: &Native,
        limits: &Limits,
        evidence: &rawr_import_model::classify::instrumentation::EvidenceSession,
    ) -> Result<Resolution> {
        let native = native.evidence(evidence);
        let _lease_owner = acquire_lease(&self, "acquire resolution cache lease")?;
        let harness = self
            .prepare_harness(&native, limits, limits, None)
            .map_err(|error| self.settle(limits, None, error))?;
        self.resolve_under_epoch(lane, &native, harness, limits)
    }

    fn prepare_harness<N: ToolPaths>(
        &self,
        native: &N,
        limits: &Limits,
        cargo_limits: &Limits,
        cached: Option<&CachedToolchain>,
    ) -> Result<Harness> {
        let mut cargo_allocation = unit::Allocation::begin(cargo_limits);
        let node_context = std::rc::Rc::new(match cached {
            Some(cached) => cached.context.clone(),
            None => crate::context::Context::capture_config(
                &self.project_root,
                &self.config,
                &self.target,
                limits,
            )
            .map_err(|error| Error::Request {
                reason: error.to_string().into_boxed_str(),
            })?,
        });
        let versioned = self
            .universe
            .clone()
            .map(|catalog| {
                let provisional_manifest = render_manifest(self, None)?;
                let placement = select_placement(self, &catalog, &provisional_manifest)?;
                Ok::<_, Error>((catalog, placement))
            })
            .transpose()?;
        let toolchain = match cached {
            Some(cached) => cached.attestation.value().proof().clone(),
            None => {
                let environment = self.config.command_environment(
                    &self.cache_root.join(HARNESS_DIRECTORY).join("target"),
                    native,
                )?;
                execution::Scope::bind(
                    &node_context,
                    execution::Operation::Toolchain,
                    self.config.digest().0,
                )
                .run(|| {
                    self.toolchain.verify(
                        native,
                        &self.project_root,
                        environment,
                        limits.process,
                        &self.target,
                    )
                })?
            }
        };
        self.revalidate(limits, "toolchain verification")?;

        if let Some((catalog, placement)) = versioned {
            let definition = catalog.current().clone();
            let context = definition.validate_context(
                &self.target,
                &self.profile,
                toolchain.rustc_commit(),
                toolchain.cargo_commit(),
                self.config.projection_schema(),
                self.toolchain.schemas().graph(),
                self.toolchain.schemas().unit(),
                final_command_cohort(
                    self.toolchain.schemas().graph(),
                    &self.target,
                    &self.profile,
                    self.parallelism,
                    self.config.explicit_configs(),
                )?,
                self.config.universe_context(),
                self.config.digest(),
            )?;
            return self.prepare_versioned_harness(
                native,
                limits,
                cargo_limits,
                cargo_allocation,
                toolchain,
                catalog,
                context,
                placement,
                node_context,
                cached.map(|cached| cached.attestation.as_ref()),
            );
        }

        execution::Scope::bind(
            &node_context,
            execution::Operation::Harness,
            digest(render_manifest(self, None)?.as_bytes()).0,
        )
        .run(|| {
            let harness_root = prepare_harness(self)?;
            let target_dir = harness_root.join("target");

            let manifest_path = harness_root.join(HARNESS_MANIFEST);
            let workspace = self.workspace_before_metadata(limits)?;
            let metadata_bytes =
                cargo_metadata(native, self, &manifest_path, &target_dir, false, limits)?;
            self.revalidate(limits, "initial metadata")?;
            let provisional_metadata = unit::Metadata::parse(
                &metadata_bytes,
                &self.dependencies,
                cargo_limits,
                self.toolchain.schemas().graph(),
                &target_dir,
                &mut cargo_allocation,
            )?;
            let provisional_selected =
                provisional_metadata.selections(&self.dependencies, &mut cargo_allocation)?;
            let internal = self
                .internal
                .seal(&provisional_metadata, &provisional_selected)?;
            finalize_harness(self, &harness_root, &internal)?;
            drop(provisional_selected);
            drop(provisional_metadata);
            // The final metadata and the unit graph name the Build's target
            // directory, where its artifacts land.
            #[cfg(feature = "rustc-driver")]
            let initial_target = harness_root.join(AUTHORITATIVE_TARGET_DIRECTORY);
            #[cfg(not(feature = "rustc-driver"))]
            let initial_target = target_dir.clone();
            let metadata_bytes =
                cargo_metadata(native, self, &manifest_path, &initial_target, false, limits)?;
            self.revalidate(limits, "final metadata")?;
            let metadata = unit::Metadata::parse(
                &metadata_bytes,
                &self.dependencies,
                cargo_limits,
                self.toolchain.schemas().graph(),
                &initial_target,
                &mut cargo_allocation,
            )?;
            let lock_path = harness_root.join("Cargo.lock");
            let lock_bytes = read_bounded(
                "harness lock",
                &lock_path,
                rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
            )?;
            let metadata = metadata.bind_lock(&lock_bytes, cargo_limits, &mut cargo_allocation)?;
            let selected = metadata.selections(&self.dependencies, &mut cargo_allocation)?;
            internal.revalidate(&metadata, &selected)?;
            let lock = digest(&lock_bytes);
            // File reads are I/O retention bounded by a physical
            // constant. Manifest-class reads
            // (Cargo.toml, Rawr manifests, Cargo config, harness sources) bind
            // to the diagnostic tail figure `TAIL_BYTES`, which preserves the
            // retention the 1 MiB manifest target used to impose; lock- and
            // JSON-class reads (locks, receipts, sidecars, plan files,
            // compiler artifacts, IPC frames) bind to `CAPTURE_BYTES`.
            let manifest_bytes = read_bounded(
                "harness manifest",
                &manifest_path,
                rawr_import_vocabulary::limits::process::TAIL_BYTES,
            )?;
            let manifest = digest(&manifest_bytes);
            let source_path = harness_root.join("src/lib.rs");
            let source = digest(&read_bounded(
                "harness source",
                &source_path,
                rawr_import_vocabulary::limits::process::TAIL_BYTES,
            )?);

            let workspace = self.capture_workspace(workspace, &metadata, limits)?;

            let initial_bytes = cargo_units(native, self, &manifest_path, &initial_target, limits)?;
            let initial = unit::BuildGraph::parse(
                &initial_bytes,
                &metadata,
                cargo_limits,
                self.toolchain.schemas().unit(),
                self.config.no_build_std(),
                &self.profile,
                &self.target,
                &mut cargo_allocation,
            )?;
            #[cfg(feature = "rustc-driver")]
            let mut extraction_plan = crate::extract::plan::Plan::prepare(
                &harness_root,
                &initial,
                &toolchain,
                &self.target,
                limits,
            )?
            .demand(&self.demand)?
            .inventory(self.inventory);
            #[cfg(feature = "rustc-driver")]
            let command_target = extraction_plan.command_target()?;
            #[cfg(not(feature = "rustc-driver"))]
            let command_target = target_dir.clone();
            Ok(Harness {
                context: std::rc::Rc::clone(&node_context),
                harness_root,
                manifest,
                source,
                lock,
                selected,
                metadata,
                workspace,
                cargo_allocation,
                toolchain,
                internal,
                documents: None,
                universe: None,
                initial,
                command_target,
                #[cfg(feature = "rustc-driver")]
                dag: None,
                #[cfg(feature = "rustc-driver")]
                extraction_plan,
                #[cfg(feature = "rustc-driver")]
                closure_units: self
                    .inputs_only
                    .then(|| initial_bytes.to_vec().into_boxed_slice()),
            })
        })
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the versioned harness transforms one request, toolchain, allocation epoch, and universe together"
    )]
    fn prepare_versioned_harness<N: ToolPaths>(
        &self,
        native: &N,
        limits: &Limits,
        cargo_limits: &Limits,
        mut cargo_allocation: unit::Allocation,
        toolchain: toolchain::Proof,
        catalog: universe::Catalog,
        context: universe::ContextProof,
        placement: Placement,
        node_context: std::rc::Rc<crate::context::Context>,
        toolchain_parent: Option<&crate::node::Validated<toolchain::Attestation>>,
    ) -> Result<Harness> {
        let Placement {
            root: harness_root,
            request,
            state,
            exclusive,
        } = placement;
        let definition = catalog.current().clone();
        let manifest_path = harness_root.join(HARNESS_MANIFEST);
        let source_path = harness_root.join("src/lib.rs");
        let lock_path = harness_root.join("Cargo.lock");
        let workspace = self.workspace_before_metadata(limits)?;
        let (
            metadata,
            selected,
            internal,
            candidate_lock,
            receipt,
            metadata_observation,
            metadata_parent,
        ) = match state {
            PlacementState::Persisted { lock, receipt } => {
                let target_dir = versioned_target_directory(&harness_root);
                let authority =
                    locked_metadata_node_authority(request, &toolchain, self, &manifest_path)?;
                let metadata_parent = match toolchain_parent {
                    Some(parent) => crate::cargo::resolution::cached_locked_with_toolchain(
                        &node_context,
                        parent,
                        &authority,
                        &manifest_path,
                        &lock_path,
                        &target_dir,
                        &crate::metrics::Current,
                        || cargo_metadata(native, self, &manifest_path, &target_dir, true, limits),
                    ),
                    None => crate::cargo::resolution::cached_locked(
                        &node_context,
                        &authority,
                        &manifest_path,
                        &lock_path,
                        &target_dir,
                        &crate::metrics::Current,
                        || cargo_metadata(native, self, &manifest_path, &target_dir, true, limits),
                    ),
                }
                .map_err(|source| Error::Node {
                    operation: "Cargo resolution metadata",
                    source: Box::new(source),
                })?;
                let metadata_bytes = metadata_parent.value().raw().to_vec().into_boxed_slice();
                self.revalidate(limits, "locked persisted metadata")?;
                let (metadata, metadata_observation) = unit::Metadata::parse_versioned(
                    &metadata_bytes,
                    &self.dependencies,
                    cargo_limits,
                    self.toolchain.schemas().graph(),
                    &target_dir,
                    &mut cargo_allocation,
                    &definition,
                )?;
                let metadata =
                    metadata.bind_lock(lock.bytes(), cargo_limits, &mut cargo_allocation)?;
                let selected = metadata.selections(&self.dependencies, &mut cargo_allocation)?;
                let internal = self.internal.seal(&metadata, &selected)?;
                let manifest = render_manifest(self, Some(&internal))?;
                require_exact_file(
                    "persisted final-form harness manifest",
                    &manifest_path,
                    manifest.as_bytes(),
                    rawr_import_vocabulary::limits::process::TAIL_BYTES,
                )?;
                require_exact_file(
                    "persisted generated harness source",
                    &source_path,
                    HARNESS_SOURCE.as_bytes(),
                    rawr_import_vocabulary::limits::process::TAIL_BYTES,
                )?;
                (
                    metadata,
                    selected,
                    internal,
                    lock,
                    Some(receipt),
                    metadata_observation,
                    metadata_parent,
                )
            }
            PlacementState::Fresh => {
                let target_dir = versioned_target_directory(&harness_root);
                let authority =
                    locked_metadata_node_authority(request, &toolchain, self, &manifest_path)?;
                let mut materialized = None;
                let execute = || {
                    let provisional_root = prepare_versioned_roots(self, &harness_root, exclusive)?;
                    let provisional_path = provisional_root.join(HARNESS_MANIFEST);
                    let provisional_target = provisional_root.join("target");
                    let fresh = self.materialize_fresh(
                        limits,
                        &mut cargo_allocation,
                        &definition,
                        (&manifest_path, &source_path, &lock_path),
                        None,
                        |phase| match phase {
                            MetadataPhase::Provisional => cargo_metadata(
                                native,
                                self,
                                &provisional_path,
                                &provisional_target,
                                false,
                                limits,
                            ),
                            MetadataPhase::Candidate => cargo_metadata(
                                native,
                                self,
                                &manifest_path,
                                &target_dir,
                                false,
                                limits,
                            ),
                        },
                        |bytes, allocation| {
                            unit::Metadata::parse(
                                bytes,
                                &self.dependencies,
                                cargo_limits,
                                self.toolchain.schemas().graph(),
                                &provisional_target,
                                allocation,
                            )
                        },
                    )?;
                    materialized = Some((fresh.internal, fresh.lock));
                    Ok(fresh.bytes)
                };
                let metadata_parent = match toolchain_parent {
                    Some(parent) => crate::cargo::resolution::cached_locked_with_toolchain(
                        &node_context,
                        parent,
                        &authority,
                        &manifest_path,
                        &lock_path,
                        &target_dir,
                        &crate::metrics::Current,
                        execute,
                    ),
                    None => crate::cargo::resolution::cached_locked(
                        &node_context,
                        &authority,
                        &manifest_path,
                        &lock_path,
                        &target_dir,
                        &crate::metrics::Current,
                        execute,
                    ),
                }
                .map_err(|source| Error::Node {
                    operation: "publish fresh Cargo resolution metadata",
                    source: Box::new(source),
                })?;
                let (metadata, metadata_observation) = unit::Metadata::parse_versioned(
                    metadata_parent.value().raw(),
                    &self.dependencies,
                    cargo_limits,
                    self.toolchain.schemas().graph(),
                    &target_dir,
                    &mut cargo_allocation,
                    &definition,
                )?;
                let (internal, lock) = match materialized {
                    Some((internal, lock)) => (Some(internal), lock),
                    None => (
                        None,
                        definition.candidate(
                            read_bounded(
                                "reused candidate resolution lock",
                                &lock_path,
                                rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
                            )?
                            .into_boxed_slice(),
                        )?,
                    ),
                };
                let (metadata, selected, internal) = self.bind_fresh_metadata(
                    metadata,
                    internal,
                    &lock,
                    (&manifest_path, &source_path),
                    cargo_limits,
                    &mut cargo_allocation,
                )?;
                (
                    metadata,
                    selected,
                    internal,
                    lock,
                    None,
                    metadata_observation,
                    metadata_parent,
                )
            }
        };

        let manifest_bytes = read_bounded(
            "final-form harness manifest",
            &manifest_path,
            rawr_import_vocabulary::limits::process::TAIL_BYTES,
        )?;
        let manifest = digest(&manifest_bytes);
        let source = digest(&read_bounded(
            "generated harness source",
            &source_path,
            rawr_import_vocabulary::limits::process::TAIL_BYTES,
        )?);
        let lock = candidate_lock.digest();

        let workspace = self.capture_workspace(workspace, &metadata, limits)?;

        #[cfg(feature = "rustc-driver")]
        let initial_target = harness_root.join(AUTHORITATIVE_TARGET_DIRECTORY);
        #[cfg(not(feature = "rustc-driver"))]
        let initial_target = harness_root.join("target");
        let authority = unit_graph_node_authority(request, &toolchain, self, &manifest_path)?;
        let unit_parent = crate::cargo::resolution::cached_unit_graph(
            &node_context,
            &metadata_parent,
            &authority,
            &crate::metrics::Current,
            || cargo_units(native, self, &manifest_path, &initial_target, limits),
        )
        .map_err(|source| Error::Node {
            operation: "Cargo resolution unit graph",
            source: Box::new(source),
        })?;
        let initial_bytes = unit_parent.value().raw().to_vec().into_boxed_slice();
        let (initial, universe) = self.bind_versioned_units(
            &initial_bytes,
            &metadata,
            cargo_limits,
            &mut cargo_allocation,
            &definition,
            metadata_observation,
            candidate_lock,
            request,
            context,
            receipt,
        )?;
        let universe = Some(universe);
        #[cfg(feature = "rustc-driver")]
        let mut extraction_plan = crate::extract::plan::Plan::prepare(
            &harness_root,
            &initial,
            &toolchain,
            &self.target,
            limits,
        )?
        .demand(&self.demand)?
        .inventory(self.inventory);
        #[cfg(feature = "rustc-driver")]
        let command_target = extraction_plan.command_target()?;
        #[cfg(not(feature = "rustc-driver"))]
        let command_target = harness_root.join("target");
        Ok(Harness {
            context: std::rc::Rc::clone(&node_context),
            harness_root,
            manifest,
            source,
            lock,
            metadata,
            workspace,
            cargo_allocation,
            selected,
            toolchain,
            internal,
            documents: None,
            universe,
            initial,
            command_target,
            #[cfg(feature = "rustc-driver")]
            dag: Some(DagHarness {
                context: node_context.as_ref().clone(),
                request,
                unit: unit_parent,
            }),
            #[cfg(feature = "rustc-driver")]
            extraction_plan,
            #[cfg(feature = "rustc-driver")]
            closure_units: self.inputs_only.then(|| initial_bytes.clone()),
        })
    }

    /// The lock a fresh resolution starts from: the project's own
    /// `Cargo.lock` when it has one, so every package it already locks keeps
    /// its version and Rawr's runner reuses what `cargo build` compiled, and
    /// otherwise the universe's seed with the env's installed set's packages
    /// for every name and range the seed lacks (D1153.2). Admission still
    /// fixes only iced (D402).
    pub(crate) fn starting_lock<'a>(
        &'a self,
        definition: &'a universe::Definition,
    ) -> std::borrow::Cow<'a, [u8]> {
        use std::borrow::Cow;
        if let Some(lock) = self.authority.lock.as_deref() {
            return Cow::Borrowed(lock);
        }
        let seed = definition.seed();
        std::str::from_utf8(seed)
            .ok()
            .and_then(|seed| self.installed.merged(seed, None))
            .map_or(Cow::Borrowed(seed), |merged| {
                Cow::Owned(merged.into_bytes())
            })
    }

    /// Materialize the candidate resolution. The provisional metadata is
    /// observed only to seal the internal recipe, so a `recalled` recipe, the
    /// one an identical request sealed, observes none (#1837).
    #[allow(
        clippy::too_many_arguments,
        reason = "one materialization binds the request's paths, observations and accounts"
    )]
    fn materialize_fresh(
        &self,
        limits: &Limits,
        cargo_allocation: &mut unit::Allocation,
        definition: &universe::Definition,
        paths: (&Path, &Path, &Path),
        recalled: Option<internal::Recipe>,
        mut observe: impl FnMut(MetadataPhase) -> Result<Box<[u8]>>,
        parse: impl FnOnce(&[u8], &mut unit::Allocation) -> Result<unit::Metadata>,
    ) -> Result<Materialized> {
        let internal = match recalled {
            Some(internal) => internal,
            None => self.seal_provisional(limits, cargo_allocation, &mut observe, parse)?,
        };
        let (manifest_path, source_path, lock_path) = paths;
        let manifest = render_manifest(self, Some(&internal))?;
        write_atomic(manifest_path, manifest.as_bytes())?;
        write_atomic(source_path, HARNESS_SOURCE.as_bytes())?;
        write_atomic(lock_path, &self.starting_lock(definition))?;
        // The candidate's metadata is the final metadata: Cargo wrote the lock
        // it resolved, and the `--locked` unit graph that follows refuses a
        // lock it would change. Cargo's bytes can differ when it reads that
        // lock back (it may list a dependency kind once instead of twice), so
        // nothing compares them; canonicalization makes both forms hash alike.
        let bytes = observe(MetadataPhase::Candidate)?;
        self.revalidate(limits, "resolution candidate materialization")?;
        let lock_bytes = read_bounded(
            "candidate resolution lock",
            lock_path,
            rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
        )?;
        let lock = definition.candidate(lock_bytes.into_boxed_slice())?;
        Ok(Materialized {
            bytes,
            internal,
            lock,
        })
    }

    /// Seal the internal recipe from the provisional metadata, which is
    /// released once it is sealed.
    fn seal_provisional(
        &self,
        limits: &Limits,
        cargo_allocation: &mut unit::Allocation,
        observe: &mut impl FnMut(MetadataPhase) -> Result<Box<[u8]>>,
        parse: impl FnOnce(&[u8], &mut unit::Allocation) -> Result<unit::Metadata>,
    ) -> Result<internal::Recipe> {
        let mut provisional_scope = cargo_allocation.begin_provisional()?;
        let provisional = (|| {
            let bytes = observe(MetadataPhase::Provisional)?;
            self.revalidate(limits, "provisional metadata")?;
            let metadata = parse(&bytes, cargo_allocation)?;
            let selected = metadata.selections(&self.dependencies, cargo_allocation)?;
            let internal = self.internal.seal(&metadata, &selected)?;
            Ok::<_, Error>((internal, selected, metadata))
        })();
        match provisional {
            Ok((internal, selected, metadata)) => {
                drop(selected);
                drop(metadata);
                cargo_allocation.release_provisional(&mut provisional_scope)?;
                Ok(internal)
            }
            Err(error) => {
                cargo_allocation.release_provisional(&mut provisional_scope)?;
                Err(error)
            }
        }
    }

    #[allow(
        clippy::type_complexity,
        reason = "the shared transformation binds final metadata, selections and the internal recipe"
    )]
    fn bind_fresh_metadata(
        &self,
        metadata: unit::Metadata,
        internal: Option<internal::Recipe>,
        lock: &universe::Candidate,
        paths: (&Path, &Path),
        cargo_limits: &Limits,
        allocation: &mut unit::Allocation,
    ) -> Result<(unit::Metadata, Box<[Selection]>, internal::Recipe)> {
        let metadata = metadata.bind_lock(lock.bytes(), cargo_limits, allocation)?;
        let selected = metadata.selections(&self.dependencies, allocation)?;
        let internal = match internal {
            Some(internal) => internal,
            None => {
                let internal = self.internal.seal(&metadata, &selected)?;
                require_exact_file(
                    "reused final-form harness manifest",
                    paths.0,
                    render_manifest(self, Some(&internal))?.as_bytes(),
                    rawr_import_vocabulary::limits::process::TAIL_BYTES,
                )?;
                require_exact_file(
                    "reused generated harness source",
                    paths.1,
                    HARNESS_SOURCE.as_bytes(),
                    rawr_import_vocabulary::limits::process::TAIL_BYTES,
                )?;
                internal
            }
        };
        internal.revalidate(&metadata, &selected)?;
        Ok((metadata, selected, internal))
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "initial units complete the existing versioned metadata and lock proof chain"
    )]
    fn bind_versioned_units(
        &self,
        bytes: &[u8],
        metadata: &unit::Metadata,
        cargo_limits: &Limits,
        allocation: &mut unit::Allocation,
        definition: &universe::Definition,
        observation: universe::MetadataObservation,
        lock: universe::Candidate,
        request: Digest,
        context: universe::ContextProof,
        receipt: Option<universe::Receipt>,
    ) -> Result<(unit::BuildGraph, universe::Pending)> {
        let (initial, metadata_proof, unit_proof) = unit::BuildGraph::parse_versioned(
            bytes,
            metadata,
            cargo_limits,
            self.toolchain.schemas().unit(),
            self.config.no_build_std(),
            &self.profile,
            &self.target,
            allocation,
            definition,
            observation,
        )?;
        let final_lock = lock.admit(&metadata_proof)?;
        Ok((
            initial,
            universe::Pending::transform(
                request,
                final_lock,
                context,
                metadata_proof,
                unit_proof,
                receipt,
            ),
        ))
    }

    fn revalidate(&self, limits: &Limits, command: &'static str) -> Result<()> {
        self.config.revalidate(limits, command)?;
        for input in &self.inputs {
            if authority_input_digest(&input.path, input.role.bytes())? != input.digest {
                return Err(Error::Changed {
                    path: input.path.clone(),
                });
            }
        }
        Ok(())
    }

    /// `error`, or the file whose edit explains it when Cargo's answer
    /// drifted from what this request read ([`Request::changed`]).
    pub(crate) fn settle(
        &self,
        limits: &Limits,
        workspace: Option<&crate::input::workspace::Image>,
        error: Error,
    ) -> Error {
        if error.drifted() {
            self.changed(limits, workspace, &error)
        } else {
            error
        }
    }

    /// The file whose edit explains `drift`, Cargo's answer differing from
    /// what this request and `workspace` read: each is read again, and the
    /// first that changed starts the build again (D1043.2).
    ///
    /// # Panics
    ///
    /// When none changed: no edit explains the drift, so it is a rawr bug
    /// (D1043.4).
    pub(crate) fn changed(
        &self,
        limits: &Limits,
        workspace: Option<&crate::input::workspace::Image>,
        drift: &dyn std::fmt::Display,
    ) -> Error {
        if let Err(error) = self.revalidate(limits, "drift settlement") {
            return error;
        }
        if let Some(workspace) = workspace
            && let Err(error) =
                workspace.require(&mut crate::input::workspace::Account::bounded(limits))
        {
            return error;
        }
        panic!("{drift}");
    }
}

impl Request {
    /// The workspace image of this request's own manifests, taken before
    /// Cargo's metadata reads them.
    fn workspace_before_metadata(&self, limits: &Limits) -> Result<crate::input::workspace::Image> {
        let mut account = crate::input::workspace::Account::bounded(limits);
        crate::input::workspace::before_metadata(&self.inputs, &mut account)
    }

    fn capture_workspace(
        &self,
        before: crate::input::workspace::Image,
        metadata: &unit::Metadata,
        limits: &Limits,
    ) -> Result<crate::input::workspace::Image> {
        let mut account = crate::input::workspace::Account::bounded(limits);
        before.extend(&self.inputs, metadata, &mut account)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one Build transformation retains the original harness and Cargo allocation lineage"
    )]
    fn check_build(
        &self,
        bytes: &[u8],
        environment: Box<[(OsString, OsString)]>,
        mut initial: unit::BuildGraph,
        cargo_allocation: &unit::Allocation,
        toolchain: &toolchain::Proof,
        files: [(&Path, Digest); 3],
        limits: &Limits,
        cargo_limits: &Limits,
        workspace: &crate::input::workspace::Image,
    ) -> Result<(crate::input::build::Build, unit::BuildGraph)> {
        let build = crate::input::build::Build::parse(
            bytes,
            environment,
            toolchain.cargo_commit(),
            limits,
        )?;
        let revalidate = || {
            revalidate_harness(
                self, files[0].0, files[0].1, files[1].0, files[1].1, files[2].0, files[2].1,
                limits, "build",
            )?;
            workspace.require(&mut crate::input::workspace::Account::bounded(limits))
        };
        revalidate()?;
        initial.bind_reachability(cargo_allocation, cargo_limits)?;
        revalidate()?;
        Ok((build, initial))
    }

    fn resolve_under_epoch<N: ProductionReplay>(
        self,
        lane: &mut Lane,
        native: &N,
        harness: Harness,
        limits: &Limits,
    ) -> Result<Resolution> {
        let Harness {
            context: node_context,
            harness_root,
            manifest,
            source,
            lock,
            metadata,
            workspace,
            cargo_allocation,
            selected,
            toolchain,
            internal,
            documents,
            universe,
            initial,
            command_target,
            #[cfg(feature = "rustc-driver")]
            dag,
            #[cfg(feature = "rustc-driver")]
            extraction_plan,
            #[cfg(feature = "rustc-driver")]
            closure_units,
        } = harness;
        workspace.require(&mut crate::input::workspace::Account::bounded(limits))?;
        let manifest_path = harness_root.join(HARNESS_MANIFEST);
        let source_path = harness_root.join("src/lib.rs");
        let lock_path = harness_root.join("Cargo.lock");
        let mut execution_identity = Sha256::new();
        for authority in [
            manifest,
            source,
            lock,
            self.authority.digest,
            self.config.digest(),
        ] {
            execution_identity.update(authority.0);
        }
        execution_identity.update(toolchain.node_digest());
        execution_identity.update(self.profile.as_bytes());
        let execution_authority: [u8; 32] = execution_identity.finalize().into();
        let uncached =
            |operation| execution::Scope::bind(&node_context, operation, execution_authority);
        #[cfg(feature = "rustc-driver")]
        let environment = cargo_authoritative_environment(native, &self, &extraction_plan)?;
        #[cfg(feature = "rustc-driver")]
        let (bytes, dag_build) = if let Some(dag) = dag {
            let DagHarness {
                context,
                request,
                unit,
            } = dag;
            let authority =
                authoritative_build_node_authority(request, &toolchain, &self, &manifest_path)?;
            let authority = workspace_node_authority(&authority, &workspace)?;
            let execution_environment = environment.clone();
            let build = crate::cargo::resolution::cached_build(
                &context,
                &unit,
                &authority,
                extraction_plan.target_directory(),
                extraction_plan.protocol_directory(),
                &crate::metrics::Current,
                || {
                    workspace.require(&mut crate::input::workspace::Account::bounded(limits))?;
                    let bytes = cargo_execute_authoritative_build(
                        native,
                        &self,
                        &manifest_path,
                        extraction_plan.target_directory(),
                        execution_environment,
                        limits,
                    )?;
                    workspace.require(&mut crate::input::workspace::Account::bounded(limits))?;
                    Ok(bytes)
                },
            )
            .map_err(|source| Error::Node {
                operation: "authoritative Cargo build product",
                source: Box::new(source),
            })?;
            let bytes = build.value().raw().to_vec().into_boxed_slice();
            (bytes, Some((context, request, build)))
        } else {
            (
                uncached(execution::Operation::Build).run(|| {
                    cargo_execute_authoritative_build(
                        native,
                        &self,
                        &manifest_path,
                        extraction_plan.target_directory(),
                        environment.clone(),
                        limits,
                    )
                })?,
                None,
            )
        };
        #[cfg(not(feature = "rustc-driver"))]
        let (bytes, environment) = uncached(execution::Operation::Build)
            .run(|| cargo_execute_build(native, &self, &manifest_path, &command_target, limits))?;
        let (build, build_unit) = self.check_build(
            &bytes,
            environment,
            initial,
            &cargo_allocation,
            &toolchain,
            [
                (&manifest_path, manifest),
                (&source_path, source),
                (&lock_path, lock),
            ],
            limits,
            limits,
            &workspace,
        )?;
        #[cfg(feature = "rustc-driver")]
        let probe_scope = uncached(execution::Operation::Probe);
        let receipt_path = harness_root.join(UNIVERSE_RECEIPT);
        let record_path = harness_root.join(WORKSPACE_RECORD);
        let record = workspace.record()?;
        let harness = Harness {
            context: node_context,
            harness_root,
            manifest,
            source,
            lock,
            metadata,
            workspace,
            cargo_allocation,
            selected,
            toolchain,
            internal,
            documents,
            universe,
            initial: build_unit,
            command_target,
            #[cfg(feature = "rustc-driver")]
            dag: None,
            #[cfg(feature = "rustc-driver")]
            extraction_plan,
            #[cfg(feature = "rustc-driver")]
            closure_units,
        };
        let completed = self
            .complete_harness_parts(
                lane,
                native,
                harness,
                build,
                limits,
                [manifest_path, source_path, lock_path],
                &receipt_path,
                #[cfg(feature = "rustc-driver")]
                Some(&probe_scope),
                #[cfg(feature = "rustc-driver")]
                None,
            )
            .map_err(|error| self.settle(limits, None, error))?;
        // After the receipt: a candidate whose attempt stops between the two
        // has no record, and is a miss ([`select_placement`]).
        write_atomic(&record_path, &record)?;
        #[allow(unused_mut)]
        let mut resolution = completed.into_resolution(self);
        #[cfg(feature = "rustc-driver")]
        {
            resolution.dag = dag_build.map(|(context, request, build)| DagResolution {
                context,
                request,
                build,
            });
        }
        Ok(resolution)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "completion preserves the request and all original execution and allocation accounts"
    )]
    fn complete_harness_parts(
        &self,
        #[cfg_attr(
            not(feature = "rustc-driver"),
            expect(
                unused_variables,
                reason = "only the binding capture asks the compiler from completion"
            )
        )]
        lane: &mut Lane,
        #[cfg_attr(
            not(feature = "rustc-driver"),
            expect(
                unused_variables,
                reason = "only the extraction plan launches from completion"
            )
        )]
        native: &impl ProductionReplay,
        harness: Harness,
        mut build: crate::input::build::Build,
        limits: &Limits,
        files: [PathBuf; 3],
        receipt_path: &Path,
        #[cfg(feature = "rustc-driver")] probe_scope: Option<&execution::Scope>,
        #[cfg(feature = "rustc-driver")] reserved_layout: Option<&resolution::layout::Layout>,
    ) -> Result<CompletedHarness> {
        let Harness {
            context: node_context,
            harness_root,
            manifest,
            source,
            lock,
            metadata,
            workspace,
            cargo_allocation,
            selected,
            toolchain,
            internal,
            documents,
            universe,
            initial: build_unit,
            command_target,
            #[cfg(feature = "rustc-driver")]
                dag: _,
            #[cfg(feature = "rustc-driver")]
            extraction_plan,
            #[cfg(feature = "rustc-driver")]
            closure_units,
        } = harness;
        let fallback_packages = build.fallback_packages(toolchain.cargo_commit(), limits)?;
        for (package_id, package_manifest) in fallback_packages {
            let package = metadata.package(&package_id).ok_or_else(|| Error::Input {
                code: "missing-fallback-package-authority",
                reason: package_id.clone(),
            })?;
            let files = fallback_files(
                self,
                package,
                &package_manifest,
                toolchain.cargo_commit(),
                build.usage(),
                limits,
            )?;
            build.bind_package_files(&package_id, files, limits)?;
        }
        #[cfg(feature = "rustc-driver")]
        let mut capture = if self.inputs_only {
            None
        } else {
            build.bind_closure(&build_unit);
            // The reserved layout's graph owns a plan prepared in it.
            let budget = reserved_layout.map(resolution::layout::Layout::budget);
            let seal =
                || extraction_plan.seal(native, &build, &build_unit, &metadata, limits, budget);
            Some(match probe_scope {
                Some(scope) => scope.run(seal)?,
                None => seal()?,
            })
        };
        #[cfg(feature = "rustc-driver")]
        let mut settlement = capture
            .as_mut()
            .map_or_else(Vec::new, |capture| capture.settlement(&build));
        #[cfg(feature = "rustc-driver")]
        let staged = capture.as_ref().and_then(|capture| {
            let keys = capture
                .shared_keys()
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>();
            Some((capture.staged()?.to_path_buf(), keys))
        });
        #[cfg(feature = "rustc-driver")]
        let probe_artifacts = capture
            .as_mut()
            .map(|capture| capture.artifact_inputs())
            .transpose()?
            .unwrap_or_default();
        #[cfg(not(feature = "rustc-driver"))]
        let probe_artifacts = Vec::new();
        #[cfg(feature = "rustc-driver")]
        let command_build = reserved_layout.map_or(command_target.as_path(), |layout| {
            layout.final_form().build()
        });
        #[cfg(not(feature = "rustc-driver"))]
        let command_build = command_target.as_path();
        let complete = build.correlate(
            &build_unit,
            limits,
            node_context.graph_budget(),
            command_build,
            &self.target,
        )?;
        #[cfg(feature = "rustc-driver")]
        let partitioned = self.inventory || self.inputs_only;
        let capturing = std::time::Instant::now();
        let (input, retained_build) = crate::input::Baseline::capture_retaining(
            complete,
            &self.inputs,
            workspace,
            &probe_artifacts,
            self.config.input_config()?,
            files,
            &toolchain,
            &internal,
            universe.as_ref().map(universe::Pending::metadata),
            &self.target,
            &self.profile,
            &node_context,
            &build_unit,
            command_build,
            #[cfg(feature = "rustc-driver")]
            partitioned,
            limits,
        )?;
        crate::progress::timed("the build's inputs were captured", capturing.elapsed());
        // The nightly's outputs compare by what its compiles read.
        #[cfg(feature = "rustc-driver")]
        let reads = crate::input::bindings::Reads::of(&input, retained_build.build());
        #[cfg(feature = "rustc-driver")]
        for settled in &mut settlement {
            if let crate::bindings::Settled::Extracted {
                nightly: Some(nightly),
                ..
            } = settled
            {
                reads.restrict(nightly);
            }
        }
        #[cfg(feature = "rustc-driver")]
        if let Some(current) = crate::input::bindings::Current::capture(
            lane.compilers(),
            &self.project_root,
            &self.config,
            limits,
        ) {
            // One index of the build's inputs serves every table, so a
            // file many closures reach is observed once (#1846).
            let mut capture =
                crate::input::bindings::Capture::new(&input, retained_build.build(), &current);
            for settled in &mut settlement {
                if let crate::bindings::Settled::Extracted {
                    inputs_packages,
                    publish,
                    unshared,
                    ..
                } = settled
                {
                    match capture.inputs(inputs_packages) {
                        Ok(inputs) => publish.meta.inputs = Some(inputs),
                        Err(reason) => *unshared = Some(reason),
                    }
                }
            }
            // The next demand of this resolution replays these tables
            // instead of building and probing again.
            if let Some((staged, keys)) = &staged {
                let entries = settlement
                    .iter()
                    .filter_map(|settled| {
                        let crate::bindings::Settled::Extracted {
                            inputs_packages,
                            publish,
                            ..
                        } = settled
                        else {
                            return None;
                        };
                        let inputs = publish
                            .meta
                            .inputs
                            .clone()
                            .or_else(|| capture.staged(inputs_packages))?;
                        Some((settled, inputs))
                    })
                    .collect::<Vec<_>>();
                let keys = keys.iter().map(String::as_str).collect::<Vec<_>>();
                crate::bindings::stage(staged, &keys, &entries);
            }
        }
        let (universe, replayed) = match universe {
            Some(pending) => {
                let completion = pending.complete(
                    manifest,
                    source,
                    metadata.digest(),
                    build_unit.digest(),
                    &input,
                    limits,
                )?;
                let proof = completion.proof();
                let replayed = match completion.receipt() {
                    Some(receipt) => {
                        write_atomic(receipt_path, &receipt.encode()?)?;
                        pending.with_receipt(receipt)
                    }
                    None => pending,
                };
                (Some(proof), Some(replayed))
            }
            None => (None, None),
        };
        // Only an owner replays the bundle it seals.
        #[cfg(not(feature = "rustc-driver"))]
        drop(replayed);
        // A capture of intrinsic facts keeps what the nightly's build
        // scripts gave, for its entries to be compared with the project's.
        #[cfg(feature = "rustc-driver")]
        let nightly_scripts = if self.inventory && !self.inputs_only {
            let mut scripts =
                crate::applicability::store::Scripts::observed(retained_build.build());
            scripts.read(&reads);
            scripts
        } else {
            crate::applicability::store::Scripts::default()
        };
        let observations = documents.map(|documents| Retained {
            documents,
            build: retained_build,
        });
        Ok(CompletedHarness {
            context: node_context,
            harness_root,
            manifest,
            source,
            lock,
            selected,
            metadata,
            cargo_allocation,
            build_unit,
            toolchain,
            input,
            internal,
            observations,
            universe,
            #[cfg(feature = "rustc-driver")]
            replayed,
            #[cfg(feature = "rustc-driver")]
            capture,
            #[cfg(feature = "rustc-driver")]
            settlement,
            #[cfg(feature = "rustc-driver")]
            closure_units,
            #[cfg(feature = "rustc-driver")]
            nightly_scripts,
        })
    }
}

impl Builder {
    /// Acquire complete intrinsic facts without consumer method demand.
    /// This separate acquisition is not served by legacy demand tables.
    pub fn inventory(mut self) -> Self {
        self.inventory = true;
        self
    }
    /// Seal the exact environment replayed for Cargo and toolchain commands.
    pub fn environment(mut self, environment: config::Environment) -> Self {
        self.environment = Some(environment);
        self
    }

    /// Select the one explicit Cargo manifest authority.
    pub fn cargo_authority(mut self, manifest: &Path) -> Self {
        self.cargo_authority = Some(manifest.to_path_buf());
        self
    }

    /// Select a supported target triple instead of the pinned host.
    pub fn target(mut self, target: &str) -> Self {
        self.target = Some(target.into());
        self
    }

    /// Select one Cargo profile from the authority copied into the harness.
    pub fn profile(mut self, profile: &str) -> Self {
        let valid = profile.bytes().enumerate().all(|(index, byte)| {
            byte.is_ascii_alphanumeric() || byte == b'_' || index > 0 && byte == b'-'
        });
        assert!(
            !profile.is_empty() && valid,
            "`{profile}` is not a Cargo profile name"
        );
        self.profile = profile.into();
        self
    }

    /// Add one dependency with a final graph role.
    pub fn dependency(mut self, dependency: config::Dependency) -> Self {
        self.dependencies.push(dependency);
        self
    }

    /// Bind one preselected framework resolution universe to this request.
    pub fn resolution_universe(mut self, universe: universe::Catalog) -> Self {
        assert!(
            self.universe.is_none(),
            "a request selects one resolution universe"
        );
        self.universe = Some(universe);
        self
    }

    /// Demand one Rust path Rawr names, root alias first. A request
    /// that demands nothing extracts each dependency whole; one that
    /// demands anything extracts each from its own demanded paths alone,
    /// and of a dependency it names nothing of only the names (the crate
    /// is still built, as Cargo builds it). Each item a path names
    /// brings its closure (signatures, public fields, inherent and trait impl
    /// tables), by the same probe against the existing metadata. Paths
    /// through wholesale crate re-exports (`pub use other_crate;`) resolve
    /// the same way. Order and duplicates do not matter.
    /// A path demanded at more than one level is read at the highest.
    pub fn demand<'a>(
        mut self,
        path: impl IntoIterator<Item = &'a str>,
        level: rawr_import_model::crate_demand::Level,
    ) -> Self {
        let mut segments = Vec::new();
        for segment in path {
            assert!(
                !segment.is_empty(),
                "a demanded Rust path has no empty segment"
            );
            segments.push(Box::<str>::from(segment));
        }
        assert!(
            segments.len() >= 2,
            "a demanded Rust path names an item below a crate"
        );
        let held = self
            .demand
            .entry(segments.into_boxed_slice())
            .or_insert(level);
        *held = (*held).max(level);
        self
    }

    /// Record the native instances of marked generics when the generated
    /// crate at `manifest_directory`, a path dependency, is checked
    /// (D866): rawr's own driver is the check's rustc wrapper, and writes
    /// the record beside the crate's artifact (`rawr_import_model::record`).
    pub fn record(mut self, manifest_directory: &Path) -> Self {
        self.recorded.push(manifest_directory.to_path_buf());
        self
    }

    /// Record each call of the generic bodies of the crate at
    /// `manifest_directory` when the authoritative build checks it, a
    /// crate whose cell is missing (D1132.2): rawr's own driver is the
    /// build's rustc wrapper, and writes the rows beside the crate's
    /// artifact.
    pub fn call(mut self, manifest_directory: &Path) -> Self {
        self.called.push(manifest_directory.to_path_buf());
        self
    }

    /// Patch the package `name` of `source` (`crates-io`, or a git URL)
    /// with the one at `directory`, as the workspace root's `[patch]`
    /// would, unless the project patches it itself.
    pub fn patch(mut self, source: &str, name: &str, directory: &Path) -> Self {
        self.patches.push(Patch {
            source: source.into(),
            name: name.into(),
            directory: directory.to_path_buf(),
        });
        self
    }

    /// Bind the exact Rawr-manifest exclusion policy to this request.
    pub fn policy(mut self, policy: crate::extract::Policy) -> Self {
        self.policy = Some(policy);
        self
    }

    /// Promote loose request fields into canonical path/config/authority proof.
    pub fn build(self) -> Result<Request> {
        assert!(
            !self.inventory || self.demand.is_empty(),
            "an intrinsic acquisition carries no program demand"
        );
        let limits = &self.limits;
        // Cargo follows a symlinked project; rawr works in the directory it
        // names. The cache may be spelled through either path.
        let project_root = resolved_directory("project root", &self.project_root)?;
        let expected_cache = project_root.join("target/rawr/cache");
        let requested_cache = lexical_absolute(&self.cache_root)?;
        let spelled_cache = lexical_absolute(&self.project_root)?.join("target/rawr/cache");
        if requested_cache != expected_cache && requested_cache != spelled_cache {
            return Err(Error::Path {
                field: "project cache root",
                path: self.cache_root,
                reason: format!("must be `{}`", expected_cache.display()).into_boxed_str(),
            });
        }
        reject_existing_symlink(&project_root, &expected_cache)?;
        let environment = self
            .environment
            .expect("each request is built with its Cargo environment");
        let policy = self
            .policy
            .expect("each request is built with its exclusion policy");
        // The harness reads Rawr's crate as Cargo does, from the host's
        // Cargo view, so a Rawr of other sources but the same manifests
        // resolves the same harness (#1696).
        let internal = internal::Seed::transform(&crate::host::cargo_root()?)?;
        let mut dependencies = Vec::with_capacity(self.dependencies.len().saturating_add(1));
        for dependency in self.dependencies {
            dependencies.push(dependency.seal(&project_root)?);
        }
        // The package's dependencies, its own library among them when it
        // has Rust modules. A package with neither builds a runner of rawr
        // and std alone: the internal dependency below brings the runtime
        // and compiler roles.
        let internal_dependency = internal.dependency()?;
        dependencies.push(internal_dependency.seal(&project_root)?);
        dependencies.sort_unstable_by(|left, right| left.alias().cmp(right.alias()));
        // A dependency may share the name of the package's own library, as
        // Cargo allows; both are crates of the one program rawr builds.
        if let Some(pair) = dependencies
            .windows(2)
            .find(|pair| pair[0].alias() == pair[1].alias())
        {
            let manifest = self
                .cargo_authority
                .as_deref()
                .unwrap_or_else(|| Path::new("Cargo.toml"));
            return Err(Error::Request {
                reason: format!(
                    "two crates of this package are named `{}`; give the dependency \
                     another name in `{}`",
                    pair[0].alias(),
                    manifest.display(),
                )
                .into_boxed_str(),
            });
        }

        let toolchain = toolchain::Requirement::pinned();
        let parallelism = process::parallelism::Proof::discover()?;

        let selected_authority = self
            .cargo_authority
            .as_deref()
            .map(canonical_authority)
            .transpose()?;
        // Cargo reads `[patch]`, `[replace]`, `[profile]`, the resolver and
        // the lock from the workspace root, so a member's authority is the
        // root manifest of the workspace it belongs to.
        let workspace_authority = selected_authority
            .as_deref()
            .and_then(Path::parent)
            .map(|package| rawr_location::workspace_root(package).join("Cargo.toml"))
            .map(|manifest| canonical_authority(&manifest))
            .transpose()?;
        let mut authority = Authority::load(workspace_authority.as_deref())?;
        if let (Some(universe), Some(patch)) = (self.universe.as_ref(), internal.patch()) {
            authority.inherit_patches(patch, |name| universe.names_package(name))?;
        }
        for patch in &self.patches {
            let mut entry = InlineTable::new();
            entry.insert("path", patch.directory.display().to_string().into());
            let mut registry = Table::new();
            registry.insert(&patch.name, Item::Value(Value::InlineTable(entry)));
            let mut table = Table::new();
            table.insert(&patch.source, Item::Table(registry));
            authority.inherit_patches(&Item::Table(table), |_| true)?;
        }
        let config = config::Provenance::discover(
            &project_root,
            selected_authority.as_deref(),
            environment,
            self.target.as_deref(),
            &self.profile,
            parallelism,
            limits,
        )?;
        let target: Box<str> = config.target().into();
        let inputs = authority_inputs(&authority, &dependencies)?;
        if let Some(path) = self.demand.keys().find(|path| {
            !dependencies
                .iter()
                .any(|dependency| dependency.alias() == path[0].as_ref())
        }) {
            // Reached by a remembered path whose crate the package no longer
            // declares; the caller forgets the memory and asks again.
            return Err(Error::Request {
                reason: format!(
                    "failed to resolve: use of unresolved module or unlinked crate `{}`",
                    path[0]
                )
                .into_boxed_str(),
            });
        }
        let universe = self.universe.map(|universe| universe.for_target(&target));
        let installed = if authority.lock.is_some() {
            rawr_location::env::Installed::default()
        } else {
            installed(&project_root, &config)?
        };
        Ok(Request {
            inventory: self.inventory,
            #[cfg(feature = "rustc-driver")]
            inputs_only: false,
            project_root,
            cache_root: expected_cache,
            authority,
            installed,
            inputs,
            config,
            toolchain,
            target,
            profile: self.profile,
            dependencies: dependencies.into_boxed_slice(),
            policy,
            universe,
            parallelism,
            internal,
            demand: self
                .demand
                .into_iter()
                .map(|(path, level)| DemandPath { path, level })
                .collect(),
            recorded: self.recorded.into_boxed_slice(),
            called: self.called.into_boxed_slice(),
            #[cfg(feature = "rustc-driver")]
            kept: None,
            #[cfg(feature = "rustc-driver")]
            bodies: None,
            #[cfg(feature = "rustc-driver")]
            calls_missing: false,
            #[cfg(feature = "rustc-driver")]
            tables: crate::extract::plan::replayed::Tables::default(),
        })
    }
}

impl Resolution {
    /// What a derive's expansion needs of this resolution's build (#593).
    #[cfg(feature = "rustc-driver")]
    pub(crate) fn expansion(&self) -> Option<&crate::extract::plan::Expansion> {
        self.capture
            .as_ref()
            .map(crate::extract::plan::Capture::expansion)
    }

    /// What the nightly's build scripts gave a capture of intrinsic facts.
    #[cfg(feature = "rustc-driver")]
    pub(crate) fn take_nightly_scripts(&mut self) -> crate::applicability::store::Scripts {
        std::mem::take(&mut self.nightly_scripts)
    }

    #[cfg(feature = "rustc-driver")]
    pub(crate) fn into_native_inputs(
        self,
        limits: &Limits,
    ) -> Result<crate::applicability::native::Inputs> {
        assert!(
            self.capture.is_none(),
            "native inputs come from an input-only resolution, never an API capture"
        );
        let (proof, partitions) = self.input.prove_partitioned(limits)?;
        Ok(crate::applicability::native::Inputs::from_capture(
            proof, partitions,
        ))
    }
    /// The one fixed Rawr-owned resolution harness directory.
    pub fn harness_root(&self) -> &Path {
        &self.harness_root
    }

    /// The exact final-form harness manifest identity.
    pub const fn manifest_digest(&self) -> Digest {
        self.manifest
    }

    /// The exact generated source identity; later phases may replace only this layer.
    pub const fn source_digest(&self) -> Digest {
        self.source
    }

    /// The Rawr-owned final lock authority identity.
    pub const fn lock_digest(&self) -> Digest {
        self.lock
    }

    /// The selected upstream Cargo authority policy identity.
    pub const fn authority_digest(&self) -> Digest {
        self.authority
    }

    /// The hierarchical config-candidate path, state, and content identity.
    pub const fn config_digest(&self) -> Digest {
        self.config
    }

    /// The complete canonical Cargo metadata identity.
    pub fn metadata_digest(&self) -> Digest {
        self.metadata.digest()
    }

    /// Exact selected package identities in canonical alias order.
    pub fn selections(&self) -> impl ExactSizeIterator<Item = &Selection> {
        self.selected.iter()
    }

    /// The exact command-specific selected unit identity.
    pub fn build_unit_digest(&self) -> Digest {
        self.build_unit.digest()
    }

    /// The installed compiler/toolchain proof.
    pub const fn toolchain(&self) -> &toolchain::Proof {
        &self.toolchain
    }

    /// The exact selected target triple.
    pub fn target(&self) -> &str {
        &self.target
    }

    /// The exact selected Cargo profile.
    pub fn profile(&self) -> &str {
        &self.profile
    }

    #[cfg(feature = "rustc-driver")]
    pub(crate) fn into_extraction(self, limits: &Limits) -> Result<crate::extract::Publication> {
        self.into_extraction_mode(limits, true)
    }

    #[cfg(feature = "rustc-driver")]
    pub(crate) fn into_extraction_uncached(
        self,
        limits: &Limits,
    ) -> Result<crate::extract::Publication> {
        self.into_extraction_mode(limits, false)
    }

    #[cfg(feature = "rustc-driver")]
    fn into_extraction_mode(
        self,
        limits: &Limits,
        cached: bool,
    ) -> Result<crate::extract::Publication> {
        let Self {
            metadata,
            selected,
            build_unit,
            toolchain,
            target,
            profile,
            input,
            capture,
            policy,
            universe,
            dag,
            ..
        } = self;
        let publication = crate::extract::Publication::from_resolution_parts(
            &metadata,
            &build_unit,
            &selected,
            &toolchain,
            &target,
            &profile,
            universe,
            capture.expect("an input-only resolution never publishes an API"),
            input,
            policy,
            limits,
        )?;
        if cached && let Some(dag) = dag {
            return publication.cache(dag, limits);
        }
        Ok(publication)
    }

    #[cfg(feature = "rustc-driver")]
    pub(crate) fn publication<T>(
        mut self,
        _lane: &mut Lane,
        native: &Native,
        limits: &Limits,
        publish: impl FnOnce(Self) -> Result<T>,
    ) -> Result<T> {
        let _lease_owner = lease::Lease::hold(
            open_lease_at(&self.project_root, &self.cache_root)?,
            &self.cache_root.join(LEASE_FILE),
            &self.project_root,
            "acquire publication cache lease",
        )?;
        let native = native.production();
        execution::Scope::bind(
            &self.context,
            execution::Operation::Publication,
            self.input.fingerprint().as_bytes().to_owned(),
        )
        .run(|| self.revalidate_publication(&native, limits))?;
        publish(self)
    }

    #[cfg(feature = "rustc-driver")]
    fn revalidate_publication(
        &mut self,
        native: &process::ProductionNative<'_>,
        limits: &Limits,
    ) -> Result<()> {
        self.retained_config
            .revalidate(limits, "publication validation")?;
        for input in &self.retained_inputs {
            if authority_input_digest(&input.path, input.role.bytes())? != input.digest {
                return Err(Error::Changed {
                    path: input.path.clone(),
                });
            }
        }
        // The harness is rawr's own, and Cargo runs on it only `--locked`,
        // so nothing rewrites it once read. File reads are I/O retention
        // bounded by the physical capture constant.
        for (field, path, expected, limit) in [
            (
                "final-form harness manifest",
                self.harness_root.join(HARNESS_MANIFEST),
                self.manifest,
                rawr_import_vocabulary::limits::process::TAIL_BYTES,
            ),
            (
                "generated harness source",
                self.harness_root.join("src/lib.rs"),
                self.source,
                rawr_import_vocabulary::limits::process::TAIL_BYTES,
            ),
            (
                "Rawr-owned lock authority",
                self.harness_root.join("Cargo.lock"),
                self.lock,
                rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
            ),
        ] {
            let bytes = read_bounded(field, &path, limit)?;
            if digest(&bytes) != expected {
                return Err(Error::Invariant {
                    command: "publication validation",
                    field,
                });
            }
        }
        let environment = self
            .retained_config
            .command_environment(&self.harness_root.join("target"), native)?;
        let current_toolchain = toolchain::Requirement::pinned().verify(
            native,
            &self.project_root,
            environment,
            limits.process,
            &self.target,
        )?;
        if current_toolchain != self.toolchain {
            return Err(Error::Changed {
                path: current_toolchain.changed_from(&self.toolchain),
            });
        }
        self.internal.revalidate(&self.metadata, &self.selected)?;
        self.build_unit
            .bind_reachability(&self.cargo_allocation, limits)?;
        if let Some(capture) = &mut self.capture {
            capture.revalidate(limits)?;
        }
        Ok(())
    }
}

impl Selection {
    /// The Rawr-side dependency alias used by generated Rust paths.
    pub fn alias(&self) -> &str {
        &self.alias
    }

    /// Cargo's exact source/version-qualified package ID.
    pub fn package_id(&self) -> &str {
        &self.package_id
    }

    /// The dependency's canonical nonempty final-runner roles.
    pub const fn roles(&self) -> config::Roles {
        self.roles
    }
}

impl Authority {
    /// Cargo applies `[patch]` only from the workspace root, and the
    /// harness is that root. Rawr's own patches for packages its facade
    /// closure reaches (the cosmic-text revision the supported iced needs)
    /// are added under each registry unless the project patches that package
    /// itself; the project's patch wins, as Cargo's would.
    fn inherit_patches(&mut self, rawr: &Item, needed: impl Fn(&str) -> bool) -> Result<()> {
        let Some(registries) = rawr.as_table_like() else {
            return Ok(());
        };
        for (registry, entries) in registries.iter() {
            let Some(entries) = entries.as_table_like() else {
                continue;
            };
            for (name, specification) in entries.iter() {
                if !needed(name) {
                    continue;
                }
                let patch = self.retained.entry("patch".into()).or_insert_with(|| {
                    let mut table = Table::new();
                    table.set_implicit(true);
                    Item::Table(table)
                });
                let invalid = || Error::Schema {
                    document: "Cargo authority manifest",
                    reason: "`patch` is not a table of registry tables".into(),
                };
                let registry_table = patch
                    .as_table_like_mut()
                    .ok_or_else(invalid)?
                    .entry(registry)
                    .or_insert(Item::Table(Table::new()))
                    .as_table_like_mut()
                    .ok_or_else(invalid)?;
                if registry_table.contains_key(name) {
                    continue;
                }
                registry_table.insert(name, specification.clone());
            }
        }
        Ok(())
    }

    fn load(manifest: Option<&Path>) -> Result<Self> {
        let Some(manifest) = manifest else {
            let digest = digest(b"generated Cargo authority\0resolver=3");
            return Ok(Self {
                resolver: "3".into(),
                retained: BTreeMap::new(),
                digest,
                inputs: Box::default(),
                lock: None,
            });
        };
        let bytes = read_bounded(
            "Cargo authority manifest",
            manifest,
            rawr_import_vocabulary::limits::process::TAIL_BYTES,
        )?;
        let document = std::str::from_utf8(&bytes)
            .map_err(|error| Error::Schema {
                document: "Cargo authority manifest",
                reason: error.to_string().into_boxed_str(),
            })?
            .parse::<DocumentMut>()
            .map_err(|error| Error::Schema {
                document: "Cargo authority manifest",
                reason: error.to_string().into_boxed_str(),
            })?;
        let resolver_value = authority_resolver(&document)?;
        let resolver = resolver_value.into();
        let mut retained = BTreeMap::new();
        for key in ["cargo-features", "patch", "replace", "profile"] {
            if let Some(item) = document.get(key) {
                let rendered = formatted(format_args!("{item}"))?;
                drop(rendered);
                let mut item = item.clone();
                if matches!(key, "patch" | "replace") {
                    let root = manifest.parent().ok_or_else(|| Error::Path {
                        field: "Cargo authority manifest",
                        path: manifest.to_path_buf(),
                        reason: "has no containing directory".into(),
                    })?;
                    absolutize_policy_paths(&mut item, root)?;
                }
                retained.insert(key.into(), item);
            }
        }
        let mut lock_evidence = None;
        let mut lock_input = None;
        if let Some(root) = manifest.parent() {
            let lock = root.join("Cargo.lock");
            let present = match fs::symlink_metadata(&lock) {
                Ok(_) => true,
                Err(source) if source.kind() == std::io::ErrorKind::NotFound => false,
                Err(source) => {
                    return Err(Error::Io {
                        operation: "inspect Cargo authority lock",
                        path: lock,
                        source,
                    })
                }
            };
            // Cargo follows a symlinked lock; rawr reads and records the
            // file it names, as it does the manifest.
            let lock = if present {
                resolved_file("Cargo authority lock", &lock)?
            } else {
                lock
            };
            lock_input = Some(Input {
                path: lock.clone(),
                digest: None,
                role: Role::Lock,
                rawr: false,
            });
            if present {
                let bytes = read_bounded("Cargo authority lock", &lock, Role::Lock.bytes())?;
                if let Some(input) = lock_input.as_mut() {
                    input.digest = Some(digest(&bytes));
                }
                lock_evidence = Some((lock, bytes));
            }
        }
        let evidence_bytes = 8_usize
            .saturating_add(manifest.as_os_str().len())
            .saturating_add(8)
            .saturating_add(bytes.len())
            .saturating_add(lock_evidence.as_ref().map_or(0, |(lock, bytes)| {
                8_usize
                    .saturating_add(lock.as_os_str().len())
                    .saturating_add(8)
                    .saturating_add(bytes.len())
            }));
        let mut evidence = Vec::with_capacity(evidence_bytes);
        append_framed(&mut evidence, manifest.as_os_str().as_encoded_bytes());
        append_framed(&mut evidence, &bytes);
        if let Some((lock, bytes)) = &lock_evidence {
            append_framed(&mut evidence, lock.as_os_str().as_encoded_bytes());
            append_framed(&mut evidence, bytes);
        }
        let mut inputs = Vec::new();
        inputs
            .try_reserve_exact(2)
            .map_err(|source| Error::Allocation {
                operation: "interpreted Cargo authority inputs",
                source,
            })?;
        inputs.push(Input {
            path: manifest.to_path_buf(),
            digest: Some(digest(&bytes)),
            role: Role::Manifest,
            rawr: false,
        });
        if let Some(input) = lock_input {
            inputs.push(input);
        }
        #[cfg(test)]
        OWNED_AUTHORITIES.with(|owned| owned.set(owned.get().saturating_add(1)));
        Ok(Self {
            resolver,
            retained,
            digest: digest(&evidence),
            inputs: inputs.into_boxed_slice(),
            lock: lock_evidence.map(|(_, bytes)| bytes.into_boxed_slice()),
        })
    }
}

/// Hold `request`'s resolution lease, waiting for another holder first.
fn acquire_lease(request: &Request, operation: &'static str) -> Result<lease::Lease> {
    lease::Lease::hold(
        open_lease_at(&request.project_root, &request.cache_root)?,
        &request.cache_root.join(LEASE_FILE),
        &request.project_root,
        operation,
    )
}

fn open_lease_at(project_root: &Path, requested_cache: &Path) -> Result<File> {
    reject_existing_symlink(project_root, requested_cache)?;
    fs::create_dir_all(requested_cache).map_err(|source| Error::Io {
        operation: "create project cache root",
        path: requested_cache.to_path_buf(),
        source,
    })?;
    let cache_root = canonical_directory("project cache root", requested_cache)?;
    if cache_root != requested_cache || !cache_root.starts_with(project_root) {
        return Err(Error::Path {
            field: "project cache root",
            path: cache_root,
            reason: "is outside the project directory".into(),
        });
    }
    let lease_path = cache_root.join(LEASE_FILE);
    if fs::symlink_metadata(&lease_path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(Error::Path {
            field: "resolution cache lease",
            path: lease_path,
            reason: "must not be a symlink".into(),
        });
    }
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lease_path)
        .map_err(|source| Error::Io {
            operation: "open resolution cache lease",
            path: lease_path.clone(),
            source,
        })?;
    let canonical_lease = canonical_file("resolution cache lease", &lease_path)?;
    if canonical_lease != lease_path {
        return Err(Error::Path {
            field: "resolution cache lease",
            path: lease_path,
            reason: "is reached through a symlink".into(),
        });
    }
    Ok(file)
}

/// The fixed namespace's placement when a completed receipt for this request
/// is there, and `None` when it is another request's, another version's, or
/// an attempt's that stopped before its lock. An error is a namespace that
/// can't be read.
fn fixed_placement(
    fixed: &Path,
    request_identity: Digest,
    definition: &universe::Definition,
) -> Result<Option<Placement>> {
    let fixed_lock_path = fixed.join("Cargo.lock");
    if !fixed_lock_path.exists() {
        return Ok(None);
    }
    let fixed_lock_bytes = read_bounded(
        "persisted final resolution lock",
        &fixed_lock_path,
        rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
    )?;
    let fixed_source = read_bounded(
        "persisted generated harness source",
        &fixed.join("src/lib.rs"),
        rawr_import_vocabulary::limits::process::TAIL_BYTES,
    )?;
    if fixed_source != HARNESS_SOURCE.as_bytes() {
        return Ok(None);
    }
    let fixed_manifest = read_bounded(
        "persisted final-form harness manifest",
        &fixed.join(HARNESS_MANIFEST),
        rawr_import_vocabulary::limits::process::TAIL_BYTES,
    )?;
    let receipt_path = fixed.join(UNIVERSE_RECEIPT);
    if receipt_path.exists() {
        // Receipt and lock reads are I/O retention bounded by the
        // physical capture constant.
        let bytes = read_bounded(
            "resolution universe receipt",
            &receipt_path,
            rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
        )?;
        let selected_identity = universe::Receipt::universe(&bytes)?;
        if selected_identity != *definition.identity() {
            return Ok(None);
        }
        let fixed_lock = definition.candidate(fixed_lock_bytes.into_boxed_slice())?;
        let receipt = universe::Receipt::parse(&bytes, definition)?;
        receipt.preflight_files(
            digest(&fixed_manifest),
            digest(&fixed_source),
            fixed_lock.digest(),
        )?;
        if receipt.matches_request(request_identity) && workspace_holds(fixed) {
            return Ok(Some(Placement {
                root: fixed.to_path_buf(),
                request: request_identity,
                state: PlacementState::Persisted {
                    lock: fixed_lock,
                    receipt,
                },
                exclusive: false,
            }));
        }
    }
    Ok(None)
}

fn select_placement(
    request: &Request,
    catalog: &universe::Catalog,
    provisional_manifest: &str,
) -> Result<Placement> {
    let definition = catalog.current();
    let request_identity = versioned_request_identity(request, definition, provisional_manifest);
    let fixed = request.cache_root.join(HARNESS_DIRECTORY);
    match fs::symlink_metadata(&fixed) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Placement {
                root: fixed,
                request: request_identity,
                state: PlacementState::Fresh,
                exclusive: true,
            });
        }
        Err(source) => {
            return Err(Error::Io {
                operation: "inspect final resolution namespace",
                path: fixed,
                source,
            });
        }
        Ok(metadata) if !metadata.is_dir() || metadata.file_type().is_symlink() => {
            return Err(Error::Path {
                field: "final resolution namespace",
                path: fixed,
                reason: "is not a directory".into(),
            });
        }
        Ok(_) => {}
    }

    // A namespace another version wrote, or one whose receipt is absent or
    // for another request, is a clean miss: a side-by-side candidate is built.
    match fixed_placement(&fixed, request_identity, definition) {
        Ok(Some(placement)) => return Ok(placement),
        Err(error @ Error::Io { .. }) => return Err(error),
        Ok(None) | Err(_) => {}
    }
    let candidate = fixed
        .join(CANDIDATE_DIRECTORY)
        .join(format!("{request_identity}"));
    match fs::symlink_metadata(&candidate) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Placement {
            root: candidate,
            request: request_identity,
            state: PlacementState::Fresh,
            exclusive: true,
        }),
        Err(source) => Err(Error::Io {
            operation: "inspect side-by-side resolution candidate",
            path: candidate,
            source,
        }),
        Ok(metadata) if !metadata.is_dir() || metadata.file_type().is_symlink() => {
            Err(Error::Path {
                field: "side-by-side resolution candidate",
                path: candidate,
                reason: "is not a directory".into(),
            })
        }
        // A candidate without its receipt is an attempt that stopped, and
        // one whose workspace manifests changed since was resolved from
        // other files: either is built again in its place, never read.
        Ok(_) if !candidate.join(UNIVERSE_RECEIPT).exists() || !workspace_holds(&candidate) => {
            Ok(Placement {
                root: candidate,
                request: request_identity,
                state: PlacementState::Fresh,
                exclusive: true,
            })
        }
        Ok(_) => {
            let lock_bytes = read_bounded(
                "persisted final resolution lock",
                &candidate.join("Cargo.lock"),
                rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
            )?;
            let lock = definition.candidate(lock_bytes.into_boxed_slice())?;
            let manifest = read_bounded(
                "candidate final-form harness manifest",
                &candidate.join(HARNESS_MANIFEST),
                rawr_import_vocabulary::limits::process::TAIL_BYTES,
            )?;
            let source = read_bounded(
                "candidate generated harness source",
                &candidate.join("src/lib.rs"),
                rawr_import_vocabulary::limits::process::TAIL_BYTES,
            )?;
            let receipt_bytes = read_bounded(
                "candidate resolution universe receipt",
                &candidate.join(UNIVERSE_RECEIPT),
                rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
            )?;
            let selected_identity = universe::Receipt::universe(&receipt_bytes)?;
            // The candidate's directory is named by the request identity,
            // which hashes the universe's.
            if selected_identity != *definition.identity() {
                return Err(Error::Invariant {
                    command: "side-by-side candidate preflight",
                    field: "current universe identity",
                });
            }
            let receipt = universe::Receipt::parse(&receipt_bytes, definition)?;
            if !receipt.matches_request(request_identity) {
                return Err(Error::Invariant {
                    command: "side-by-side candidate preflight",
                    field: "request identity",
                });
            }
            receipt.preflight_files(digest(&manifest), digest(&source), lock.digest())?;
            Ok(Placement {
                root: candidate,
                request: request_identity,
                state: PlacementState::Persisted { lock, receipt },
                exclusive: false,
            })
        }
    }
}

/// Whether every workspace manifest the persisted resolution at `root`
/// read is as it read it. The request identity names only the request's own
/// manifests, so an edit below its path dependencies is seen here.
fn workspace_holds(root: &Path) -> bool {
    fs::read(root.join(WORKSPACE_RECORD))
        .is_ok_and(|record| crate::input::workspace::holds(&record, &Limits::standard()))
}

fn versioned_request_identity(
    request: &Request,
    definition: &universe::Definition,
    provisional_manifest: &str,
) -> Digest {
    Digest(
        versioned_view(
            request,
            definition.identity(),
            provisional_manifest,
            Rendered::Harness,
        )
        .finalize()
        .into(),
    )
}

fn versioned_view(
    request: &Request,
    universe: &[u8; 32],
    provisional_manifest: &str,
    rendered: Rendered,
) -> Sha256 {
    let mut identity = cargo_view(request, universe, provisional_manifest, rendered);
    // Demand changes what the probe extracts. An empty demand keeps
    // every existing identity; v2 is demand-seeded extraction.
    if !request.demand.is_empty() {
        identity.update(b"demand/v3");
        identity.update((request.demand.len() as u64).to_le_bytes());
        for demanded in &request.demand {
            let path = &demanded.path;
            identity.update([demanded.level as u8]);
            identity.update((path.len() as u64).to_le_bytes());
            for segment in path {
                identity.update((segment.len() as u64).to_le_bytes());
                identity.update(segment.as_bytes());
            }
        }
    }
    identity
}

/// The request as Cargo sees it: every input but the demand, which only
/// the probe reads. Cargo's outputs are a function of it, so a new demand
/// reuses them (`resolution::remembered`).
fn cargo_identity(
    request: &Request,
    definition: &universe::Definition,
    provisional_manifest: &str,
) -> Digest {
    Digest(
        cargo_view(
            request,
            definition.identity(),
            provisional_manifest,
            Rendered::Harness,
        )
        .finalize()
        .into(),
    )
}

/// The request as the API's semantics name it: [`versioned_request_identity`]
/// with the universe as it resolves, and Rawr's own crate named by its alias
/// alone, in the manifest and among the inputs. Its path is the host
/// directory of the Rawr build that resolves it, which moves with every
/// build while no extracted crate's API changes; the lockfile the API's
/// context names pins its version.
fn semantic_request_identity(
    request: &Request,
    definition: &universe::Definition,
) -> Result<Digest> {
    let manifest = render(request, None, Rendered::Semantic)?;
    let mut identity = Sha256::new();
    identity.update(b"rawr.import.cargo.semantic-request/v1");
    identity.update(
        versioned_view(
            request,
            definition.semantic_identity(),
            &manifest,
            Rendered::Semantic,
        )
        .finalize(),
    );
    Ok(Digest(identity.finalize().into()))
}

fn cargo_view(
    request: &Request,
    universe: &[u8; 32],
    provisional_manifest: &str,
    rendered: Rendered,
) -> Sha256 {
    let mut identity = Sha256::new();
    identity.update(b"rawr.import.cargo.resolution-request/v2");
    if request.inventory {
        identity.update(b"intrinsic-inventory/v1");
    }
    #[cfg(feature = "rustc-driver")]
    if request.inputs_only {
        identity.update(b"application-native-inputs/v1");
    }
    identity.update(universe);
    identity.update((provisional_manifest.len() as u64).to_le_bytes());
    identity.update(provisional_manifest.as_bytes());
    identity.update(HARNESS_SOURCE.as_bytes());
    identity.update(request.authority.digest.as_bytes());
    identity.update(request.config.digest().as_bytes());
    identity.update((request.target.len() as u64).to_le_bytes());
    identity.update(request.target.as_bytes());
    // The semantic view names Rawr's own manifest by its alias, after the
    // other inputs: in path order it would move with the host directory.
    let semantic = rendered == Rendered::Semantic;
    let (rawr, others) = request
        .inputs
        .iter()
        .partition::<Vec<_>, _>(|input| semantic && input.rawr);
    for input in others.into_iter().chain(rawr) {
        let path = if semantic && input.rawr {
            config::INTERNAL_ALIAS.as_bytes()
        } else {
            input.path.as_os_str().as_encoded_bytes()
        };
        identity.update((path.len() as u64).to_le_bytes());
        identity.update(path);
        match &input.digest {
            Some(digest) => {
                identity.update([1]);
                identity.update(digest.as_bytes());
            }
            None => identity.update([0]),
        }
    }
    identity
}

fn prepare_versioned_roots(
    request: &Request,
    harness_root: &Path,
    exclusive: bool,
) -> Result<PathBuf> {
    reject_existing_symlink(&request.project_root, &request.cache_root)?;
    let parent = harness_root.parent().ok_or_else(|| Error::Path {
        field: "final resolution harness",
        path: harness_root.to_path_buf(),
        reason: "has no parent directory".into(),
    })?;
    fs::create_dir_all(parent).map_err(|source| Error::Io {
        operation: "create resolution namespace parent",
        path: parent.to_path_buf(),
        source,
    })?;
    if exclusive {
        // A root already there is an attempt that stopped before its
        // receipt ([`select_placement`]). The resolution lease is held, so
        // no other build writes it.
        match fs::remove_dir_all(harness_root) {
            Ok(()) => {}
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(Error::Io {
                    operation: "retire a stopped resolution attempt",
                    path: harness_root.to_path_buf(),
                    source,
                })
            }
        }
        fs::create_dir(harness_root).map_err(|source| Error::Io {
            operation: "exclusively create final resolution harness",
            path: harness_root.to_path_buf(),
            source,
        })?;
    }
    reject_existing_symlink(&request.project_root, harness_root)?;
    let provisional_root = harness_root.join(PROVISIONAL_DIRECTORY);
    for path in [
        harness_root.join("src"),
        harness_root.join("target"),
        provisional_root.clone(),
        provisional_root.join("src"),
        provisional_root.join("target"),
    ] {
        reject_existing_symlink(&request.project_root, &path)?;
    }
    fs::create_dir(harness_root.join("src")).map_err(|source| Error::Io {
        operation: "create final resolution source namespace",
        path: harness_root.join("src"),
        source,
    })?;
    fs::create_dir(&provisional_root).map_err(|source| Error::Io {
        operation: "create provisional resolution harness",
        path: provisional_root.clone(),
        source,
    })?;
    fs::create_dir(provisional_root.join("src")).map_err(|source| Error::Io {
        operation: "create provisional resolution source namespace",
        path: provisional_root.join("src"),
        source,
    })?;
    let harness_root = canonical_directory("final resolution harness", harness_root)?;
    let provisional_root = canonical_directory(
        "provisional resolution harness",
        &harness_root.join(PROVISIONAL_DIRECTORY),
    )?;
    retire_stale_temporaries(&harness_root)?;
    let manifest = render_manifest(request, None)?;
    write_atomic(
        &provisional_root.join(HARNESS_MANIFEST),
        manifest.as_bytes(),
    )?;
    write_atomic(
        &provisional_root.join("src/lib.rs"),
        HARNESS_SOURCE.as_bytes(),
    )?;
    Ok(provisional_root)
}

/// Require that rawr's own harness file at `path` holds `expected`: rawr
/// writes it, and Cargo runs on it only `--locked`.
fn require_exact_file(
    field: &'static str,
    path: &Path,
    expected: &[u8],
    limit: usize,
) -> Result<()> {
    let actual = read_bounded(field, path, limit)?;
    if actual == expected {
        Ok(())
    } else {
        Err(Error::Invariant {
            command: "persisted universe selection",
            field,
        })
    }
}

fn prepare_harness(request: &Request) -> Result<PathBuf> {
    reject_existing_symlink(&request.project_root, &request.cache_root)?;
    fs::create_dir_all(&request.cache_root).map_err(|source| Error::Io {
        operation: "create project cache root",
        path: request.cache_root.clone(),
        source,
    })?;
    let cache_root = canonical_directory("project cache root", &request.cache_root)?;
    if !cache_root.starts_with(&request.project_root) {
        return Err(Error::Path {
            field: "project cache root",
            path: cache_root,
            reason: "is outside the project directory".into(),
        });
    }
    let harness_root = cache_root.join(HARNESS_DIRECTORY);
    reject_existing_symlink(&request.project_root, &harness_root)?;
    reject_existing_symlink(&request.project_root, &harness_root.join("src"))?;
    reject_existing_symlink(&request.project_root, &harness_root.join("target"))?;
    fs::create_dir_all(harness_root.join("src")).map_err(|source| Error::Io {
        operation: "create resolution harness",
        path: harness_root.clone(),
        source,
    })?;
    let harness_root = canonical_directory("resolution harness", &harness_root)?;
    retire_stale_temporaries(&harness_root)?;
    let manifest = render_manifest(request, None)?;
    let manifest_path = harness_root.join(HARNESS_MANIFEST);
    write_atomic(&manifest_path, manifest.as_bytes())?;
    write_atomic(&harness_root.join("src/lib.rs"), HARNESS_SOURCE.as_bytes())?;
    seed_harness_lock(request, &harness_root.join("Cargo.lock"))?;
    Ok(harness_root)
}

/// Start a harness resolution from the project's own `Cargo.lock`, as the
/// versioned harness does (`Request::starting_lock`). Cargo then keeps every
/// version that lock pins and adds only the packages the harness brings, so
/// rawr compiles what `cargo build` compiles (#1635). The harness resolves
/// the project's dependencies, so a project without a lock starts from its
/// env's installed set, whose versions Cargo prefers wherever they meet the
/// requirements (D1153.2). One whose env has none, as a local env, starts
/// from none, and a lock an earlier resolution left is retired.
fn seed_harness_lock(request: &Request, lock: &Path) -> Result<()> {
    if let Some(seed) = request.authority.lock.as_deref() {
        return write_atomic(lock, seed);
    }
    if !request.installed.is_empty() {
        return write_atomic(lock, request.installed.seed(None).as_bytes());
    }
    match fs::symlink_metadata(lock) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(Error::Io {
            operation: "inspect Rawr-owned harness lock",
            path: lock.to_path_buf(),
            source,
        }),
        Ok(metadata) if metadata.file_type().is_symlink() => Err(Error::Path {
            field: "Rawr-owned lock authority",
            path: lock.to_path_buf(),
            reason: "must not be a symlink".into(),
        }),
        Ok(_) => fs::remove_file(lock).map_err(|source| Error::Io {
            operation: "retire stale Rawr-owned harness lock",
            path: lock.to_path_buf(),
            source,
        }),
    }
}

/// Sweep stale generated temporaries from a Rawr-owned harness directory. The
/// entry count is bounded by the physical `HARNESS_ENTRIES` sweep ceiling,
/// not by an input figure.
fn retire_stale_temporaries(root: &Path) -> Result<()> {
    let entries = fs::read_dir(root).map_err(|source| Error::Io {
        operation: "inspect resolution harness",
        path: root.to_path_buf(),
        source,
    })?;
    for (index, entry) in entries.enumerate() {
        if index >= HARNESS_ENTRIES {
            return Err(Error::Limit {
                resource: "resolution harness entries",
                limit: HARNESS_ENTRIES,
                actual: index.saturating_add(1),
            });
        }
        let entry = entry.map_err(|source| Error::Io {
            operation: "inspect resolution harness entry",
            path: root.to_path_buf(),
            source,
        })?;
        let name = entry.file_name();
        if name.as_encoded_bytes().starts_with(b".rawr-write-") {
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path).map_err(|source| Error::Io {
                operation: "inspect stale generated temporary",
                path: path.clone(),
                source,
            })?;
            if !metadata.is_file() || metadata.file_type().is_symlink() {
                return Err(Error::Path {
                    field: "generated temporary file",
                    path,
                    reason: "must be a regular file".into(),
                });
            }
            fs::remove_file(&path).map_err(|source| Error::Io {
                operation: "retire stale generated temporary",
                path,
                source,
            })?;
        }
    }
    Ok(())
}

/// Render one harness manifest.
fn render_manifest(request: &Request, internal: Option<&internal::Recipe>) -> Result<String> {
    render(request, internal, Rendered::Harness)
}

/// What a rendered harness manifest is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rendered {
    /// The manifest Cargo reads.
    Harness,
    /// The manifest as the API's semantics name it, with Rawr's own crate
    /// at no host directory (`semantic_request_identity`).
    Semantic,
}

fn render(
    request: &Request,
    internal: Option<&internal::Recipe>,
    rendered: Rendered,
) -> Result<String> {
    let mut document = DocumentMut::new();
    if let Some(item) = request.authority.retained.get("cargo-features") {
        document["cargo-features"] = item.clone();
    }
    let mut workspace = Table::new();
    workspace.insert("resolver", value(request.authority.resolver.as_ref()));
    document
        .as_table_mut()
        .insert("workspace", Item::Table(workspace));
    let mut package = Table::new();
    package.insert("name", value(HARNESS_PACKAGE));
    package.insert("version", value(HARNESS_VERSION));
    package.insert("edition", value(HARNESS_EDITION));
    package.insert("publish", value(false));
    document
        .as_table_mut()
        .insert("package", Item::Table(package));
    let mut library = Table::new();
    library.insert("path", value("src/lib.rs"));
    document.as_table_mut().insert("lib", Item::Table(library));
    for (key, item) in &request.authority.retained {
        if key.as_ref() != "cargo-features" {
            document[key.as_ref()] = item.clone();
        }
    }

    let mut dependencies = Table::new();
    let mut build_dependencies = Table::new();
    for (index, dependency) in request.dependencies.iter().enumerate() {
        if request.dependencies[..index]
            .iter()
            .any(|existing| existing.shares_cargo_unit(dependency))
        {
            continue;
        }
        let mut specification = specification(dependency)?;
        if rendered == Rendered::Semantic && dependency.alias() == config::INTERNAL_ALIAS {
            specification.insert("path", Value::from(config::INTERNAL_ALIAS));
        }
        // Rawr's own crate is a build dependency of the harness, which has
        // no build script: Cargo resolves, locks and fetches it but builds
        // no unit of it. Only the runner, which the project's Cargo builds,
        // links it (D609.2).
        let table = if dependency.alias() == config::INTERNAL_ALIAS {
            &mut build_dependencies
        } else {
            &mut dependencies
        };
        table.insert(
            dependency.alias(),
            Item::Value(Value::InlineTable(specification)),
        );
    }
    document["dependencies"] = Item::Table(dependencies);
    if !build_dependencies.is_empty() {
        document[BUILD_DEPENDENCIES] = Item::Table(build_dependencies);
    }
    // The dependencies build at the runner's profile, so their build
    // scripts give the nightly what they give the runner (D1148.4, D609.4).
    crate::runner::workspace::member::resident_optimized(&mut document);
    if let Some(internal) = internal {
        internal.apply_profile(&mut document, &request.profile)?;
    }
    formatted(format_args!("{document}"))
}

/// How a harness manifest names `dependency`.
fn specification(dependency: &config::Selected) -> Result<InlineTable> {
    let mut specification = InlineTable::new();
    if let Some(package) = dependency.package() {
        specification.insert("package", Value::from(package));
    }
    match dependency.source() {
        config::Source::Path(path) => {
            let path = path_string("dependency", path)?;
            specification.insert("path", Value::from(path));
        }
        config::Source::Registry { manifest, .. } => {
            specification.insert("version", Value::from(manifest.as_ref()));
        }
        config::Source::Git {
            url,
            reference,
            version,
        } => {
            specification.insert("git", Value::from(url.as_ref()));
            if let Some((key, name)) = reference.key_value() {
                specification.insert(key, Value::from(name));
            }
            if let Some(version) = version {
                specification.insert("version", Value::from(version.as_ref()));
            }
        }
    }
    specification.insert(
        "default-features",
        Value::from(dependency.default_features()),
    );
    if !dependency.features().is_empty() {
        let mut features = Array::new();
        for feature in dependency.features() {
            features.push(feature.as_ref());
        }
        specification.insert("features", Value::Array(features));
    }
    Ok(specification)
}

/// A manifest whose only dependency is rawr's own crate, written as a
/// harness writes it, so a runtime warmed without a project has the key a
/// project's runner gives it (#1388).
pub(crate) fn internal_manifest() -> Result<String> {
    let root = crate::host::root()?;
    // The dependency's path is absolute, so the root it seals against is
    // never read.
    let dependency = internal::Seed::transform(&root)?
        .dependency()?
        .seal(&root)?;
    let mut dependencies = Table::new();
    dependencies.insert(
        dependency.alias(),
        Item::Value(Value::InlineTable(specification(&dependency)?)),
    );
    let mut document = DocumentMut::new();
    document["dependencies"] = Item::Table(dependencies);
    Ok(document.to_string())
}

fn finalize_harness(
    request: &Request,
    harness_root: &Path,
    internal: &internal::Recipe,
) -> Result<()> {
    let manifest = render_manifest(request, Some(internal))?;
    write_atomic(&harness_root.join(HARNESS_MANIFEST), manifest.as_bytes())?;
    seed_harness_lock(request, &harness_root.join("Cargo.lock"))
}

fn cargo_metadata(
    native: &impl ToolPaths,
    request: &Request,
    manifest: &Path,
    target_dir: &Path,
    locked: bool,
    limits: &Limits,
) -> Result<Box<[u8]>> {
    let prefix = config_arguments(request.config.explicit_configs());
    let command = cargo_metadata_command(native, request, manifest, target_dir, prefix, locked)?;
    run_cargo(native, &command, limits)
}

fn cargo_metadata_command(
    native: &impl ToolPaths,
    request: &Request,
    manifest: &Path,
    target_dir: &Path,
    prefix: Vec<OsString>,
    locked: bool,
) -> Result<process::Command> {
    let tail = cargo_metadata_arguments(
        request.toolchain.schemas().graph(),
        manifest,
        &request.target,
        locked,
    );
    process::Command::cargo(
        prefix,
        process::CargoAction::Metadata,
        tail,
        request.project_root.clone(),
        request.config.command_environment(target_dir, native)?,
    )
}

fn cargo_units(
    native: &impl ToolPaths,
    request: &Request,
    manifest: &Path,
    target_dir: &Path,
    limits: &Limits,
) -> Result<Box<[u8]>> {
    let prefix = config_arguments(request.config.explicit_configs());
    let command = cargo_unit_command(native, request, manifest, target_dir, prefix)?;
    run_cargo(native, &command, limits)
}

fn cargo_unit_command(
    native: &impl ToolPaths,
    request: &Request,
    manifest: &Path,
    target_dir: &Path,
    mut prefix: Vec<OsString>,
) -> Result<process::Command> {
    prefix.extend(["-Z".into(), "unstable-options".into()]);
    let tail = cargo_unit_arguments(manifest, &request.target, &request.profile);
    process::Command::cargo(
        prefix,
        process::CargoAction::UnitBuild(request.parallelism),
        tail,
        request.project_root.clone(),
        request.config.command_environment(target_dir, native)?,
    )
}

#[cfg(not(feature = "rustc-driver"))]
#[allow(
    clippy::type_complexity,
    reason = "the closed result pairs exact Cargo JSON with its sealed environment"
)]
fn cargo_execute_build(
    native: &impl ToolPaths,
    request: &Request,
    manifest: &Path,
    target_dir: &Path,
    limits: &Limits,
) -> Result<(Box<[u8]>, Box<[(OsString, OsString)]>)> {
    let prefix = config_arguments(request.config.explicit_configs());
    let tail = cargo_build_arguments(manifest, &request.target, &request.profile);
    let environment = request.config.command_environment(target_dir, native)?;
    let command = cargo_build_command(request, prefix, tail, environment)?;
    let bytes = native
        .run(&command, limits.process)?
        .checked(Program::Cargo)?;
    Ok((bytes, command.into_environment()))
}

/// What a build script that declares no `rerun-if` input watches: its whole
/// package. A registry package is proved by its extraction marker; a path or
/// Git package by its source tree, which replay walks again with no process.
fn fallback_files(
    request: &Request,
    package: &unit::Package,
    manifest: &Path,
    cargo_commit: &str,
    usage: crate::input::Usage,
    limits: &Limits,
) -> Result<crate::input::package::Set> {
    if package.manifest() != manifest {
        return Err(Error::Input {
            code: "fallback-manifest-mismatch",
            reason: package.id().into(),
        });
    }
    match package.source() {
        unit::PackageSource::Registry { .. } => {
            let cargo_home = request.config.cargo_home()?.ok_or_else(|| Error::Input {
                code: "missing-cargo-home-authority",
                reason: package.id().into(),
            })?;
            crate::input::package::Set::capture_registry(
                cargo_commit,
                package,
                &cargo_home,
                usage,
                limits,
            )
        }
        unit::PackageSource::Path { .. } | unit::PackageSource::Git { .. } => {
            crate::input::package::Set::capture_tree(cargo_commit, package, manifest, usage, limits)
        }
    }
}

#[cfg(feature = "rustc-driver")]
/// The extraction plan's build, in the pinned nightly's shared build
/// directory as a resolution's is: its target directory starts empty each
/// time, and only the copies of what this build reads fill it, so a crate
/// any earlier build compiled is not compiled again.
fn cargo_execute_authoritative_build(
    native: &impl ToolPaths,
    request: &Request,
    manifest: &Path,
    target: &Path,
    environment: Box<[(OsString, OsString)]>,
    limits: &Limits,
) -> Result<Box<[u8]>> {
    let prefix = config_arguments(request.config.explicit_configs());
    resolution::cold::shared_build(
        native,
        request,
        prefix,
        manifest,
        environment,
        (target, target),
        crate::deps::nightly::Build::Extraction,
        limits,
    )
    .map(|(bytes, _)| bytes)
}

/// `cargo clean -p <package>` for the build `prefix` and `manifest` give, so
/// the next build there runs the package's build script again (D742).
/// Cargo cleans every version of a package by its name.
fn cargo_clean_command(
    request: &Request,
    prefix: Vec<OsString>,
    manifest: &Path,
    package: &str,
    environment: Box<[(OsString, OsString)]>,
) -> Result<process::Command> {
    process::Command::cargo(
        prefix,
        process::CargoAction::Clean,
        Vec::from([
            "--manifest-path".into(),
            manifest.as_os_str().to_owned(),
            "--target".into(),
            request.target.as_ref().into(),
            "--profile".into(),
            request.profile.as_ref().into(),
            "--locked".into(),
            "--package".into(),
            package.into(),
        ]),
        request.project_root.clone(),
        environment,
    )
}

fn cargo_build_command(
    request: &Request,
    prefix: Vec<OsString>,
    tail: Vec<OsString>,
    environment: Box<[(OsString, OsString)]>,
) -> Result<process::Command> {
    process::Command::cargo(
        prefix,
        process::CargoAction::AuthoritativeBuild(request.parallelism),
        tail,
        request.project_root.clone(),
        environment,
    )
}

#[cfg(feature = "rustc-driver")]
fn cargo_authoritative_environment(
    native: &impl ToolPaths,
    request: &Request,
    plan: &crate::extract::plan::Plan,
) -> Result<Box<[(OsString, OsString)]>> {
    let rawr = crate::location::rawr_directory(&request.project_root, request.config.environment());
    let nightly = crate::deps::nightly_directory(&resolution::cold::home(request)?);
    request.config.recording_environment(
        plan.target_directory(),
        native,
        &request.recorded,
        &request.called,
        &crate::bindings::replays(&rawr, &nightly, &plan.script_packages()),
    )
}

/// Run one Cargo command within the physical capture bounds.
///
/// The only refusal here is physical: `limits.process` truncates and refuses a
/// stream past `rawr_import_vocabulary::limits::process::CAPTURE_BYTES`. The Cargo JSON epoch that parses the
/// captured bytes (`unit::preflight_from`) charges them.
fn run_cargo(
    native: &impl ToolPaths,
    command: &process::Command,
    limits: &Limits,
) -> Result<Box<[u8]>> {
    native.run(command, limits.process)?.checked(Program::Cargo)
}

/// `cargo metadata` for the packages a build for `target` builds. A build
/// script and its dependencies build for the host, and Cargo's filter for
/// `target` alone drops a build dependency's host-only dependencies, so the
/// metadata filters for the host too when it is another platform (#1454).
fn cargo_metadata_arguments(
    schema: u32,
    manifest: &Path,
    target: &str,
    locked: bool,
) -> Vec<OsString> {
    let mut arguments = Vec::from([
        "--format-version".into(),
        schema.to_string().into(),
        "--manifest-path".into(),
        manifest.as_os_str().to_owned(),
        "--filter-platform".into(),
        target.into(),
    ]);
    if target != toolchain::HOST {
        arguments.extend(["--filter-platform".into(), toolchain::HOST.into()]);
    }
    if locked {
        arguments.push("--locked".into());
    }
    arguments
}

fn locked_metadata_node_authority(
    request: Digest,
    toolchain: &toolchain::Proof,
    resolution: &Request,
    manifest: &Path,
) -> Result<Box<[u8]>> {
    let arguments = process::Command::cargo_arguments(
        config_arguments(resolution.config.explicit_configs()),
        process::CargoAction::Metadata,
        cargo_metadata_arguments(
            resolution.toolchain.schemas().graph(),
            manifest,
            &resolution.target,
            true,
        ),
    )?;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"rawr.import.locked-metadata-node-authority/v1");
    bytes.extend_from_slice(request.as_bytes());
    bytes.extend_from_slice(&toolchain.node_digest());
    bytes.extend_from_slice(&(arguments.len() as u64).to_le_bytes());
    for argument in arguments {
        let argument = argument.as_os_str().as_encoded_bytes();
        bytes.extend_from_slice(&(argument.len() as u64).to_le_bytes());
        bytes.extend_from_slice(argument);
    }
    Ok(bytes.into_boxed_slice())
}

fn unit_graph_node_authority(
    request: Digest,
    toolchain: &toolchain::Proof,
    resolution: &Request,
    manifest: &Path,
) -> Result<Box<[u8]>> {
    let arguments = process::Command::cargo_arguments(
        config_arguments(resolution.config.explicit_configs()),
        process::CargoAction::UnitBuild(resolution.parallelism),
        cargo_unit_arguments(manifest, &resolution.target, &resolution.profile),
    )?;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"rawr.import.unit-graph-node-authority/v1");
    bytes.extend_from_slice(request.as_bytes());
    bytes.extend_from_slice(&toolchain.node_digest());
    bytes.extend_from_slice(&(arguments.len() as u64).to_le_bytes());
    for argument in arguments {
        let argument = argument.as_os_str().as_encoded_bytes();
        bytes.extend_from_slice(&(argument.len() as u64).to_le_bytes());
        bytes.extend_from_slice(argument);
    }
    Ok(bytes.into_boxed_slice())
}

#[cfg(feature = "rustc-driver")]
fn authoritative_build_node_authority(
    request: Digest,
    toolchain: &toolchain::Proof,
    resolution: &Request,
    manifest: &Path,
) -> Result<Box<[u8]>> {
    let arguments = process::Command::cargo_arguments(
        config_arguments(resolution.config.explicit_configs()),
        process::CargoAction::AuthoritativeBuild(resolution.parallelism),
        cargo_build_arguments(manifest, &resolution.target, &resolution.profile),
    )?;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"rawr.import.authoritative-build-node-authority/v1");
    bytes.extend_from_slice(request.as_bytes());
    bytes.extend_from_slice(&toolchain.node_digest());
    bytes.extend_from_slice(&(arguments.len() as u64).to_le_bytes());
    for argument in arguments {
        let argument = argument.as_os_str().as_encoded_bytes();
        bytes.extend_from_slice(&(argument.len() as u64).to_le_bytes());
        bytes.extend_from_slice(argument);
    }
    Ok(bytes.into_boxed_slice())
}

fn final_command_cohort(
    graph_schema: u32,
    target: &str,
    profile: &str,
    parallelism: process::parallelism::Proof,
    explicit_configs: &[PathBuf],
) -> Result<Digest> {
    command_cohort(
        graph_schema,
        target,
        profile,
        parallelism,
        || Ok(config_arguments(explicit_configs)),
        None,
    )
}

fn command_cohort(
    graph_schema: u32,
    target: &str,
    profile: &str,
    parallelism: process::parallelism::Proof,
    mut prefix: impl FnMut() -> Result<Vec<OsString>>,
    reserved_config: Option<&[u8]>,
) -> Result<Digest> {
    let manifest = Path::new("$RAWR_FINAL_MANIFEST");
    let operations = [
        (
            "metadata",
            process::CargoAction::Metadata,
            prefix()?,
            cargo_metadata_arguments(graph_schema, manifest, target, true),
        ),
        (
            "unit",
            process::CargoAction::UnitBuild(parallelism),
            {
                let mut prefix = prefix()?;
                prefix.extend([OsString::from("-Z"), OsString::from("unstable-options")]);
                prefix
            },
            cargo_unit_arguments(manifest, target, profile),
        ),
        (
            "build",
            process::CargoAction::AuthoritativeBuild(parallelism),
            prefix()?,
            cargo_build_arguments(manifest, target, profile),
        ),
        (
            "replay-metadata",
            process::CargoAction::Metadata,
            prefix()?,
            cargo_metadata_arguments(graph_schema, manifest, target, true),
        ),
        (
            "replay-unit",
            process::CargoAction::UnitBuild(parallelism),
            {
                let mut prefix = prefix()?;
                prefix.extend([OsString::from("-Z"), OsString::from("unstable-options")]);
                prefix
            },
            cargo_unit_arguments(manifest, target, profile),
        ),
        (
            "replay-build",
            process::CargoAction::AuthoritativeBuild(parallelism),
            prefix()?,
            cargo_build_arguments(manifest, target, profile),
        ),
    ];
    let mut digest = Sha256::new();
    digest.update(b"rawr.import.cargo.final-command-cohort/v1");
    digest.update(FINAL_COMMAND_SCHEMA.to_le_bytes());
    if let Some(bytes) = reserved_config {
        digest.update(b"rawr.import.cargo.reserved-build-config/v1");
        digest.update(1_u32.to_le_bytes());
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(bytes);
    }
    for (name, action, prefix, tail) in operations {
        let arguments = process::Command::cargo_arguments(prefix, action, tail)?;
        digest.update((name.len() as u64).to_le_bytes());
        digest.update(name.as_bytes());
        digest.update((arguments.len() as u64).to_le_bytes());
        for argument in arguments {
            let argument = argument.as_os_str().as_encoded_bytes();
            digest.update((argument.len() as u64).to_le_bytes());
            digest.update(argument);
        }
    }
    Ok(Digest(digest.finalize().into()))
}

fn cargo_unit_arguments(manifest: &Path, target: &str, profile: &str) -> Vec<OsString> {
    Vec::from([
        "--unit-graph".into(),
        "--manifest-path".into(),
        manifest.as_os_str().to_owned(),
        "--target".into(),
        target.into(),
        "--profile".into(),
        profile.into(),
        "--locked".into(),
    ])
}

/// The authoritative build's arguments. It keeps going past a crate that
/// fails, so one start reports each crate that doesn't build, not only the
/// first Cargo met.
fn cargo_build_arguments(manifest: &Path, target: &str, profile: &str) -> Vec<OsString> {
    Vec::from([
        "--message-format".into(),
        "json-render-diagnostics".into(),
        "--manifest-path".into(),
        manifest.as_os_str().to_owned(),
        "--target".into(),
        target.into(),
        "--profile".into(),
        profile.into(),
        "--keep-going".into(),
        "--locked".into(),
    ])
}

fn config_arguments(configs: &[PathBuf]) -> Vec<OsString> {
    let mut arguments = Vec::with_capacity(configs.len() * 2);
    for config in configs {
        arguments.push("--config".into());
        arguments.push(config.as_os_str().to_owned());
    }
    arguments
}

#[allow(
    clippy::too_many_arguments,
    reason = "revalidation compares every retained harness authority in one proof step"
)]
fn revalidate_harness(
    request: &Request,
    manifest_path: &Path,
    manifest: Digest,
    source_path: &Path,
    source: Digest,
    lock_path: &Path,
    lock: Digest,
    limits: &Limits,
    command: &'static str,
) -> Result<()> {
    request.revalidate(limits, command)?;
    for (field, path, expected, limit) in [
        (
            "final-form harness manifest",
            manifest_path,
            manifest,
            rawr_import_vocabulary::limits::process::TAIL_BYTES,
        ),
        (
            "generated harness source",
            source_path,
            source,
            rawr_import_vocabulary::limits::process::TAIL_BYTES,
        ),
        (
            "Rawr-owned lock authority",
            lock_path,
            lock,
            rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
        ),
    ] {
        let bytes = read_bounded(field, path, limit)?;
        // The harness is rawr's own, and Cargo runs on it only `--locked`.
        if digest(&bytes) != expected {
            return Err(Error::Invariant { command, field });
        }
    }
    Ok(())
}

/// The installed set of the env of the project at `project_root`, global or
/// a `.renv`'s, without the packages its toolchain can't build. Empty for a
/// local env that Cargo's settings place.
fn installed(
    project_root: &Path,
    config: &config::Provenance,
) -> Result<rawr_location::env::Installed> {
    let cargo_home = config.cargo_home()?;
    let home = cargo_home
        .as_deref()
        .map_or_else(rawr_location::env::home, rawr_location::env::home_in);
    let env = rawr_location::env::Env::new(
        project_root,
        |key| config.environment().value_of(key),
        cargo_home.as_deref(),
        &home,
    );
    let mut installed = env.installed().map_err(|error| Error::Request {
        reason: error.to_string().into_boxed_str(),
    })?;
    if !installed.is_empty() {
        installed.retain_buildable(rawr_location::env::RustVersion::of(project_root));
    }
    Ok(installed)
}

fn canonical_authority(path: &Path) -> Result<PathBuf> {
    let manifest = if path.is_dir() {
        path.join("Cargo.toml")
    } else {
        path.to_path_buf()
    };
    resolved_file("Cargo authority manifest", &manifest)
}

fn authority_inputs(
    authority: &Authority,
    dependencies: &[config::Selected],
) -> Result<Box<[Input]>> {
    let mut paths = BTreeSet::new();
    let mut rawr = None;
    for input in &authority.inputs {
        paths.insert((input.path.clone(), input.role));
    }
    for dependency in dependencies {
        if let config::Source::Path(path) = dependency.source() {
            let candidate = path.join("Cargo.toml");
            let manifest = resolved_file("dependency manifest", &candidate)?;
            if dependency.alias() == config::INTERNAL_ALIAS {
                rawr = Some(manifest.clone());
            }
            paths.insert((manifest, Role::Manifest));
        }
    }
    let mut inputs = Vec::with_capacity(paths.len());
    for (path, role) in paths {
        let is_rawr = role == Role::Manifest && rawr.as_ref() == Some(&path);
        if let Some(original) = authority
            .inputs
            .iter()
            .find(|input| input.path == path && input.role == role)
        {
            inputs.push(Input {
                path,
                digest: original.digest,
                role,
                rawr: is_rawr,
            });
            continue;
        }
        let bytes = read_bounded("Cargo authority input", &path, role.bytes())?;
        inputs.push(Input {
            path,
            digest: Some(digest(&bytes)),
            role,
            rawr: is_rawr,
        });
    }
    Ok(inputs.into_boxed_slice())
}

fn authority_input_digest(path: &Path, limit: usize) -> Result<Option<Digest>> {
    match read_bounded("Cargo authority input", path, limit) {
        Ok(bytes) => Ok(Some(digest(&bytes))),
        Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Old Build records never gain a new workspace certificate merely because
/// their output bytes happen to agree. Every miss is also checked on both
/// sides of its actual command before that native result can be published.
fn workspace_node_authority(
    authority: &[u8],
    workspace: &crate::input::workspace::Image,
) -> Result<Box<[u8]>> {
    const DOMAIN: &[u8] = b"rawr.cargo.workspace-consumption/v1";
    let length = DOMAIN
        .len()
        .checked_add(8)
        .and_then(|n| n.checked_add(authority.len()))
        .and_then(|n| n.checked_add(32))
        .ok_or_else(|| Error::Node {
            operation: "workspace command authority",
            source: Box::new(crate::node::Error::Allocation),
        })?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|source| Error::Allocation {
            operation: "workspace command authority",
            source,
        })?;
    bytes.extend_from_slice(DOMAIN);
    bytes.extend_from_slice(&(authority.len() as u64).to_le_bytes());
    bytes.extend_from_slice(authority);
    bytes.extend_from_slice(workspace.digest()?);
    Ok(bytes.into_boxed_slice())
}

/// The resolver Cargo uses for the workspace whose root manifest is
/// `document`: `[workspace] resolver` or the root package's own `resolver`,
/// else the root package's edition default, else "1" for a virtual root.
/// An edition the root inherits (`edition.workspace = true`) is
/// `[workspace.package] edition`, as Cargo reads it.
fn authority_resolver(document: &DocumentMut) -> Result<&str> {
    let workspace = document.get("workspace").and_then(Item::as_table_like);
    let package = document.get("package").and_then(Item::as_table_like);
    let declared = workspace
        .and_then(|workspace| workspace.get("resolver"))
        .or_else(|| package.and_then(|package| package.get("resolver")))
        .and_then(Item::as_str);
    if let Some(resolver) = declared {
        return if matches!(resolver, "1" | "2" | "3") {
            Ok(resolver)
        } else {
            Err(Error::Schema {
                document: "Cargo authority manifest",
                reason: format!("unsupported resolver `{resolver}`").into_boxed_str(),
            })
        };
    }
    let edition = package
        .and_then(|package| package.get("edition"))
        .and_then(|edition| {
            let inherited = edition
                .as_table_like()
                .and_then(|edition| edition.get("workspace"))
                .and_then(Item::as_bool)
                == Some(true);
            if inherited {
                workspace
                    .and_then(|workspace| workspace.get("package"))
                    .and_then(Item::as_table_like)
                    .and_then(|shared| shared.get("edition"))
            } else {
                Some(edition)
            }
        })
        .and_then(Item::as_str);
    let resolver = match edition {
        Some("2024") => "3",
        Some("2021") => "2",
        _ => "1",
    };
    Ok(resolver)
}

fn absolutize_policy_paths(item: &mut Item, authority_root: &Path) -> Result<()> {
    match item {
        Item::Table(table) => {
            for (key, item) in table.iter_mut() {
                if key == "path" {
                    absolutize_path_item(item, authority_root)?;
                } else {
                    absolutize_policy_paths(item, authority_root)?;
                }
            }
        }
        Item::ArrayOfTables(tables) => {
            for table in tables.iter_mut() {
                for (key, item) in table.iter_mut() {
                    if key == "path" {
                        absolutize_path_item(item, authority_root)?;
                    } else {
                        absolutize_policy_paths(item, authority_root)?;
                    }
                }
            }
        }
        Item::Value(Value::InlineTable(table)) => {
            if let Some(path) = table.get("path").and_then(Value::as_str) {
                let candidate = authority_root.join(path);
                let canonical = resolved_directory("Cargo authority patch path", &candidate)?;
                table.insert(
                    "path",
                    Value::from(path_string("Cargo authority patch path", &canonical)?),
                );
            }
        }
        Item::Value(_) | Item::None => {}
    }
    Ok(())
}

fn absolutize_path_item(item: &mut Item, authority_root: &Path) -> Result<()> {
    let path = item.as_str().ok_or_else(|| Error::Schema {
        document: "Cargo authority policy",
        reason: "`path` must be a string".into(),
    })?;
    let candidate = authority_root.join(path);
    let canonical = resolved_directory("Cargo authority patch path", &candidate)?;
    let canonical = path_string("Cargo authority patch path", &canonical)?;
    *item = value(canonical);
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if path.exists()
        && fs::symlink_metadata(path)
            .map_err(|source| Error::Io {
                operation: "inspect generated file",
                path: path.to_path_buf(),
                source,
            })?
            .file_type()
            .is_symlink()
    {
        return Err(Error::Path {
            field: "generated file",
            path: path.to_path_buf(),
            reason: "must not be a symlink".into(),
        });
    }
    if fs::read(path).is_ok_and(|current| current == bytes) {
        return Ok(());
    }
    let parent = path.parent().ok_or_else(|| Error::Path {
        field: "generated file",
        path: path.to_path_buf(),
        reason: "has no parent directory".into(),
    })?;
    let temporary = parent.join(format!(
        ".rawr-write-{}-{}",
        std::process::id(),
        TEMPORARY_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|source| Error::Io {
            operation: "create generated temporary file",
            path: temporary.clone(),
            source,
        })?;
    // A generated file is rewritten whenever it differs from what is
    // generated, so a crash that tears it costs a rewrite, not a sync (#1844).
    let result = file.write_all(bytes);
    if let Err(source) = result {
        let _ = fs::remove_file(&temporary);
        return Err(Error::Io {
            operation: "write generated temporary file",
            path: temporary,
            source,
        });
    }
    if let Err(source) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(Error::Io {
            operation: "publish generated file",
            path: path.to_path_buf(),
            source,
        });
    }
    Ok(())
}

/// Read a whole input file, whatever its size: a large valid project's
/// manifest, lock or receipt is never refused (#1231).
fn read_whole(resource: &'static str, path: &Path) -> Result<Vec<u8>> {
    read_bounded(resource, path, usize::MAX)
}

fn read_bounded(resource: &'static str, path: &Path, limit: usize) -> Result<Vec<u8>> {
    let canonical = canonical_file(resource, path)?;
    if canonical != path {
        return Err(Error::Path {
            field: resource,
            path: path.to_path_buf(),
            reason: "is reached through a symlink".into(),
        });
    }
    let mut file = File::open(path).map_err(|source| Error::Io {
        operation: "open bounded input",
        path: path.to_path_buf(),
        source,
    })?;
    let metadata = file.metadata().map_err(|source| Error::Io {
        operation: "inspect bounded input handle",
        path: path.to_path_buf(),
        source,
    })?;
    let length = usize::try_from(metadata.len()).unwrap_or(usize::MAX);
    if length > limit {
        return Err(Error::Limit {
            resource,
            limit,
            actual: length,
        });
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|source| Error::Allocation {
            operation: "bounded Cargo input",
            source,
        })?;
    bytes.resize(length, 0);
    if let Err(source) = file.read_exact(&mut bytes) {
        if source.kind() == std::io::ErrorKind::UnexpectedEof {
            return Err(Error::Changed {
                path: path.to_path_buf(),
            });
        }
        return Err(Error::Io {
            operation: "read bounded input",
            path: path.to_path_buf(),
            source,
        });
    }
    let mut extra = [0_u8; 1];
    let extra = file.read(&mut extra).map_err(|source| Error::Io {
        operation: "probe bounded input growth",
        path: path.to_path_buf(),
        source,
    })?;
    if extra != 0 {
        return Err(Error::Changed {
            path: path.to_path_buf(),
        });
    }
    Ok(bytes)
}

/// The directory at `path` when no symlink leads to it: for the directories
/// rawr itself creates, which a symlink must never redirect.
pub(crate) fn canonical_directory(field: &'static str, path: &Path) -> Result<PathBuf> {
    let normalized = normalized_absolute(field, path)?;
    let canonical = fs::canonicalize(path).map_err(|source| Error::Io {
        operation: "canonicalize directory",
        path: path.to_path_buf(),
        source,
    })?;
    if !canonical.is_dir() {
        return Err(Error::Path {
            field,
            path: canonical,
            reason: "is not a directory".into(),
        });
    }
    if canonical != normalized {
        return Err(Error::Path {
            field,
            path: path.to_path_buf(),
            reason: "is reached through a symlink".into(),
        });
    }
    Ok(canonical)
}

/// The directory a user-given or Cargo-given path names, its symlinks
/// resolved as Cargo follows them. Rawr then works only in canonical paths
/// below it.
pub(crate) fn resolved_directory(field: &'static str, path: &Path) -> Result<PathBuf> {
    let canonical = fs::canonicalize(path).map_err(|source| Error::Io {
        operation: "canonicalize directory",
        path: path.to_path_buf(),
        source,
    })?;
    if !canonical.is_dir() {
        return Err(Error::Path {
            field,
            path: canonical,
            reason: "expected a directory".into(),
        });
    }
    Ok(canonical)
}

/// The file a user-given or Cargo-given path names, its symlinks resolved as
/// Cargo follows them.
pub(crate) fn resolved_file(field: &'static str, path: &Path) -> Result<PathBuf> {
    let canonical = fs::canonicalize(path).map_err(|source| Error::Io {
        operation: "canonicalize file",
        path: path.to_path_buf(),
        source,
    })?;
    if !canonical.is_file() {
        return Err(Error::Path {
            field,
            path: canonical,
            reason: "is not a file".into(),
        });
    }
    Ok(canonical)
}

/// The file at `path` when no symlink leads to it: for the files rawr itself
/// writes, which a symlink must never redirect.
pub(crate) fn canonical_file(field: &'static str, path: &Path) -> Result<PathBuf> {
    let metadata = fs::symlink_metadata(path).map_err(|source| Error::Io {
        operation: "inspect file",
        path: path.to_path_buf(),
        source,
    })?;
    if metadata.file_type().is_symlink() {
        return Err(Error::Path {
            field,
            path: path.to_path_buf(),
            reason: "must not be a symlink".into(),
        });
    }
    let normalized = normalized_absolute(field, path)?;
    let canonical = fs::canonicalize(path).map_err(|source| Error::Io {
        operation: "canonicalize file",
        path: path.to_path_buf(),
        source,
    })?;
    if !canonical.is_file() {
        return Err(Error::Path {
            field,
            path: canonical,
            reason: "is not a file".into(),
        });
    }
    if canonical != normalized {
        return Err(Error::Path {
            field,
            path: path.to_path_buf(),
            reason: "is reached through a symlink".into(),
        });
    }
    Ok(canonical)
}

fn lexical_absolute(path: &Path) -> Result<PathBuf> {
    normalized_absolute("project cache root", path)
}

pub(crate) fn normalized_absolute(field: &'static str, path: &Path) -> Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|source| Error::Io {
                operation: "read current directory",
                path: path.to_path_buf(),
                source,
            })?
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    return Err(Error::Path {
                        field,
                        path: path.to_path_buf(),
                        reason: "is outside the filesystem root".into(),
                    });
                }
            }
            Component::Normal(component) => normalized.push(component),
        }
    }
    Ok(normalized)
}

fn reject_existing_symlink(root: &Path, target: &Path) -> Result<()> {
    let relative = target.strip_prefix(root).map_err(|_| Error::Path {
        field: "Rawr-owned cache path",
        path: target.to_path_buf(),
        reason: "is outside the project directory".into(),
    })?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        current.push(component.as_os_str());
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(Error::Path {
                    field: "Rawr-owned cache path",
                    path: current,
                    reason: "is reached through a symlink".into(),
                });
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(source) => {
                return Err(Error::Io {
                    operation: "inspect Rawr-owned cache path",
                    path: current,
                    source,
                });
            }
        }
    }
    Ok(())
}

fn path_string<'a>(field: &'static str, path: &'a Path) -> Result<&'a str> {
    path.to_str().ok_or_else(|| Error::Path {
        field,
        path: path.to_path_buf(),
        reason: "is not valid UTF-8, which Cargo.toml requires".into(),
    })
}

pub(crate) fn digest(bytes: &[u8]) -> Digest {
    let mut hasher = <Sha256 as sha2::Digest>::new();
    sha2::Digest::update(&mut hasher, bytes);
    let output = sha2::Digest::finalize(hasher);
    let mut digest = [0_u8; 32];
    digest.copy_from_slice(&output);
    Digest(digest)
}

fn append_framed(output: &mut Vec<u8>, bytes: &[u8]) {
    output.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    output.extend_from_slice(bytes);
}

#[cfg(test)]
mod universe_placement_tests {
    use super::*;

    const SEED: &str = "version = 4\n\n[[package]]\nname = \"rawr-iced\"\nversion = \"1.0.0\"\ndependencies = [\"shared\"]\n\n[[package]]\nname = \"shared\"\nversion = \"1.2.3\"\nsource = \"registry+exact\"\nchecksum = \"aa\"\n";
    const UNKNOWN_SEED: &str =
        "version = 4\n\n[[package]]\nname = \"other\"\nversion = \"1.0.0\"\n";
    const MIXED_SEED: &str = "version = 4\n\n[[package]]\nname = \"rawr-iced\"\nversion = \"1.0.0\"\ndependencies = [\"shared\", \"skew\"]\n\n[[package]]\nname = \"shared\"\nversion = \"1.2.3\"\nsource = \"registry+exact\"\nchecksum = \"aa\"\n\n[[package]]\nname = \"skew\"\nversion = \"9.9.9\"\nsource = \"registry+skew\"\nchecksum = \"ff\"\n";

    #[test]
    fn versioned_metadata_and_build_share_one_target_authority() {
        let root = Path::new("/fixture/resolution");
        assert_eq!(
            versioned_target_directory(root),
            root.join(AUTHORITATIVE_TARGET_DIRECTORY)
        );
        assert_ne!(versioned_target_directory(root), root.join("target"));
    }

    /// Cargo builds a project reached through a symlink; rawr works in the
    /// directory the symlink names, its cache spelled through either path.
    #[cfg(unix)]
    #[test]
    fn symlinked_project_root_resolves_to_the_directory_it_names() {
        rawr_location::env::isolate_for_tests();
        let project = Project::new("symlinked");
        let link = project.0.with_extension("link");
        std::os::unix::fs::symlink(&project.0, &link).expect("project symlink exists");
        let limits = Limits::standard();
        let dependency = fs::canonicalize(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalog-api"),
        )
        .expect("catalog fixture canonicalizes");
        let build = |cache: PathBuf| {
            Request::builder(&link, &cache, &limits)
                .expect("request builder seals")
                .environment(config::Environment::capture().expect("environment captures"))
                .policy(crate::extract::Policy::manifest().seal())
                .dependency(
                    config::Dependency::path("catalog", &dependency)
                        .and_then(|dependency| dependency.package("catalog-api"))
                        .expect("catalog dependency seals"),
                )
                .build()
        };
        for cache in [link.join("target/rawr/cache"), project.cache()] {
            let request = build(cache).expect("a symlinked project seals");
            assert_eq!(request.project_root, project.0);
            assert_eq!(request.cache_root, project.cache());
        }
        drop(fs::remove_file(&link));
    }

    /// Cargo builds a path dependency, and a `[patch]` path, whose sibling
    /// directory is a symlink; rawr resolves each to the directory it names.
    #[cfg(unix)]
    #[test]
    fn symlinked_path_dependency_resolves_to_the_directory_it_names() {
        rawr_location::env::isolate_for_tests();
        let project = Project::new("symlinked-dependency");
        let dependency = fs::canonicalize(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalog-api"),
        )
        .expect("catalog fixture canonicalizes");
        let link = project.0.with_extension("catalog");
        std::os::unix::fs::symlink(&dependency, &link).expect("dependency symlink exists");
        let sibling = format!(
            "../{}",
            link.file_name()
                .and_then(|name| name.to_str())
                .expect("the symlink's name is UTF-8")
        );
        let manifest = project.0.join("Cargo.toml");
        fs::write(
            &manifest,
            format!(
                "[package]\nname = \"symlinked\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
                 [dependencies]\ncatalog = {{ package = \"catalog-api\", path = \"{sibling}\" }}\n\n\
                 [patch.crates-io]\ncatalog-api = {{ path = \"{sibling}\" }}\n\n[workspace]\n"
            ),
        )
        .expect("project manifest is written");
        let limits = Limits::standard();
        let request = Request::builder(&project.0, &project.cache(), &limits)
            .expect("request builder seals")
            .environment(config::Environment::capture().expect("environment captures"))
            .policy(crate::extract::Policy::manifest().seal())
            .cargo_authority(&manifest)
            .dependency(
                config::Dependency::path("catalog", &project.0.join(&sibling))
                    .and_then(|dependency| dependency.package("catalog-api"))
                    .expect("catalog dependency seals"),
            )
            .build()
            .expect("a symlinked path dependency seals");
        let catalog = request
            .dependencies
            .iter()
            .find(|selected| selected.alias() == "catalog")
            .expect("the catalog dependency is selected");
        assert!(
            matches!(catalog.source(), config::Source::Path(path) if *path == dependency),
            "the dependency is the directory its symlink names"
        );
        let patched = request
            .authority
            .retained
            .get("patch")
            .and_then(|patch| patch.get("crates-io"))
            .and_then(|registry| registry.get("catalog-api"))
            .and_then(|entry| entry.get("path"))
            .and_then(Item::as_str);
        assert_eq!(patched, dependency.to_str());
        drop(fs::remove_file(&link));
    }

    #[derive(serde::Serialize)]
    struct FixtureReceipt {
        schema: u32,
        request: [u8; 32],
        universe: [u8; 32],
        manifest: [u8; 32],
        source: [u8; 32],
        lock: [u8; 32],
        metadata: [u8; 32],
        unit: [u8; 32],
        build: [u8; 32],
        input: [u8; 32],
        complete: [u8; 32],
    }

    struct Project(PathBuf);

    impl Project {
        fn new(label: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "rawr-universe-{label}-{}-{}",
                std::process::id(),
                TEMPORARY_ID.fetch_add(1, Ordering::Relaxed),
            ));
            fs::create_dir(&root).expect("universe fixture root creates exclusively");
            Self(fs::canonicalize(root).expect("universe fixture root canonicalizes"))
        }

        fn cache(&self) -> PathBuf {
            self.0.join("target/rawr/cache")
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    fn definition() -> universe::Definition {
        universe::Definition::new(
            "rawr-iced",
            Some("iced"),
            "fixture",
            1,
            1,
            [7; 32],
            SEED.as_bytes(),
            "aarch64-apple-darwin",
            "dev",
            "rustc",
            "cargo",
        )
        .expect("fixture universe seals")
    }

    fn request(project: &Project, changed: bool, limits: &Limits) -> Request {
        rawr_location::env::isolate_for_tests();
        let dependency = fs::canonicalize(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalog-api"),
        )
        .expect("catalog fixture canonicalizes");
        let mut dependency = config::Dependency::path("catalog", &dependency)
            .and_then(|dependency| dependency.package("catalog-api"))
            .expect("catalog dependency seals");
        if changed {
            dependency = dependency
                .features(["migration-selection"], true)
                .expect("changed feature seals");
        }
        Request::builder(&project.0, &project.cache(), limits)
            .expect("request builder seals")
            .environment(config::Environment::capture().expect("environment captures"))
            .policy(crate::extract::Policy::manifest().seal())
            .dependency(dependency)
            .build()
            .expect("request seals")
    }

    fn install_legacy(root: &Path, provisional: &str, lock: &str) {
        fs::create_dir_all(root.join("src")).expect("legacy namespace creates");
        fs::write(root.join("Cargo.lock"), lock).expect("legacy lock writes");
        fs::write(root.join("src/lib.rs"), HARNESS_SOURCE).expect("legacy source writes");
        let manifest = format!(
            "{provisional}\n[profile.dev.package.\"path+file:///fixture#rawr@1.25.1\"]\ndebug = 0\n"
        );
        fs::write(root.join(HARNESS_MANIFEST), manifest).expect("legacy manifest writes");
    }

    fn install_current_receipt(
        root: &Path,
        request: &Request,
        definition: &universe::Definition,
        provisional: &str,
    ) {
        let lock = definition
            .candidate(SEED.as_bytes().into())
            .expect("fixture current lock authenticates");
        write_fixture_receipt(
            root,
            request,
            definition,
            provisional,
            *definition.identity(),
            *lock.digest().as_bytes(),
        );
        install_record(root, &request.inputs);
    }

    /// The workspace record of a persisted resolution whose workspace is
    /// the manifests `inputs` names.
    fn install_record(root: &Path, inputs: &[Input]) {
        let limits = Limits::standard();
        let image = crate::input::workspace::before_metadata(
            inputs,
            &mut crate::input::workspace::Account::bounded(&limits),
        )
        .expect("the fixture workspace is observed");
        fs::write(
            root.join(WORKSPACE_RECORD),
            image.record().expect("the record encodes"),
        )
        .expect("the record writes");
    }

    fn write_fixture_receipt(
        root: &Path,
        request: &Request,
        definition: &universe::Definition,
        provisional: &str,
        universe: [u8; 32],
        lock: [u8; 32],
    ) {
        let manifest = fs::read(root.join(HARNESS_MANIFEST)).expect("fixture manifest reads");
        let source = fs::read(root.join("src/lib.rs")).expect("fixture source reads");
        let receipt = FixtureReceipt {
            schema: 2,
            request: *versioned_request_identity(request, definition, provisional).as_bytes(),
            universe,
            manifest: *digest(&manifest).as_bytes(),
            source: *digest(&source).as_bytes(),
            lock,
            metadata: [0; 32],
            unit: [0; 32],
            build: [0; 32],
            input: [0; 32],
            complete: [0; 32],
        };
        fs::write(
            root.join(UNIVERSE_RECEIPT),
            serde_json::to_vec(&receipt).expect("fixture receipt encodes canonically"),
        )
        .expect("fixture receipt writes");
    }

    /// Every entry below `root` but the tool digest table. The first import
    /// context of a process opens that table in the project's
    /// `target/rawr`, or under `CARGO_TARGET_DIR` when it is set, so its
    /// presence depends on the environment, not on the work under test.
    fn filesystem_entries(root: &Path) -> usize {
        fs::read_dir(root)
            .expect("fixture tree reads")
            .map(|entry| entry.expect("fixture entry reads").path())
            .filter(|path| !path.ends_with("target/rawr/digests"))
            .map(|path| {
                if path.is_dir() {
                    1 + filesystem_entries(&path)
                } else {
                    1
                }
            })
            .sum()
    }

    fn select_before_command(
        request: &Request,
        catalog: &universe::Catalog,
        manifest: &str,
    ) -> (Result<Placement>, usize) {
        let commands = std::cell::Cell::new(0_usize);
        let selected = select_placement(request, catalog, manifest).inspect(|_| {
            commands.set(commands.get().saturating_add(1));
        });
        (selected, commands.get())
    }

    #[test]
    fn user_profile_flows_into_runner_manifest_and_key() {
        let limits = Limits::standard();
        let project = Project::new("user-profile");
        let render = |profile: &str| {
            let authority = project.0.join("Cargo.toml");
            fs::write(
                &authority,
                format!("[workspace]\nresolver = \"3\"\n{profile}"),
            )
            .expect("authority manifest writes");
            let catalog = fs::canonicalize(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalog-api"),
            )
            .expect("catalog fixture canonicalizes");
            let request = Request::builder(&project.0, &project.cache(), &limits)
                .expect("request builder seals")
                .environment(config::Environment::capture().expect("environment captures"))
                .policy(crate::extract::Policy::manifest().seal())
                .dependency(
                    config::Dependency::path("catalog", &catalog)
                        .and_then(|dependency| dependency.package("catalog-api"))
                        .expect("the catalog dependency seals"),
                )
                .cargo_authority(&authority)
                .build()
                .expect("request seals");
            let provisional = render_manifest(&request, None).expect("provisional");
            let key = versioned_request_identity(&request, &definition(), &provisional);
            let manifest = render_manifest(&request, Some(&internal::Recipe::fixture()))
                .expect("manifest renders");
            (
                manifest.parse::<DocumentMut>().expect("manifest parses"),
                key,
            )
        };
        let (plain, plain_key) = render("");
        // Rawr's own crate is a build dependency, which the harness never
        // builds (D609.2); the project's crates are its dependencies.
        let table = |name: &str| plain.get(name).and_then(Item::as_table);
        assert!(table(BUILD_DEPENDENCIES)
            .is_some_and(|table| table.contains_key(config::INTERNAL_ALIAS)));
        assert!(table("dependencies").is_some_and(|table| {
            table.contains_key("catalog") && !table.contains_key(config::INTERNAL_ALIAS)
        }));
        let packages = plain["profile"]["dev"]["package"]
            .as_table()
            .expect("rawr override table");
        assert_eq!(
            packages.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            ["*", "path+file:///exact/rawr#rawr@1.23.6"]
        );
        // The dependencies build at the runner's profile, so a build script
        // that reads its opt-level gives the nightly what it gives the
        // runner (D1148.4, D609.4); a project's own setting stays.
        assert_eq!(packages["*"]["opt-level"].as_integer(), Some(3));
        let (tuned, tuned_key) = render("[profile.dev.package.\"*\"]\nopt-level = 2\n");
        assert_eq!(
            tuned["profile"]["dev"]["package"]["*"]["opt-level"].as_integer(),
            Some(2)
        );
        assert_ne!(plain_key, tuned_key);
        assert_eq!(render("").1, plain_key);
    }

    /// The request the API's semantics name is the same in every Rawr
    /// build: neither the build's universe identity nor the host directory
    /// its own crate is resolved from is part of it, while each still keys
    /// a resolution of its own.
    #[test]
    fn the_semantic_request_names_no_rawr_build() {
        let limits = Limits::standard();
        let project = Project::new("semantic-request");
        let current = request(&project, false, &limits);
        let rebuilt = definition().hosted_by(&[9; 32]);
        let provisional = render_manifest(&current, None).expect("manifest renders");
        assert_ne!(
            versioned_request_identity(&current, &definition(), &provisional),
            versioned_request_identity(&current, &rebuilt, &provisional)
        );
        let semantic = semantic_request_identity(&current, &definition()).expect("identity");
        assert_eq!(
            semantic,
            semantic_request_identity(&current, &rebuilt).expect("identity")
        );
        let named = render(&current, None, Rendered::Semantic)
            .expect("semantic manifest renders")
            .parse::<DocumentMut>()
            .expect("semantic manifest parses");
        assert_eq!(
            named[BUILD_DEPENDENCIES][config::INTERNAL_ALIAS]["path"].as_str(),
            Some(config::INTERNAL_ALIAS)
        );
        let changed = request(&project, true, &limits);
        assert_ne!(
            semantic,
            semantic_request_identity(&changed, &definition()).expect("identity")
        );
        // Another build's host directory, which sorts before every other
        // input, names Rawr's manifest at another path with the same bytes.
        let mut moved = request(&project, false, &limits);
        let mut inputs = std::mem::take(&mut moved.inputs).into_vec();
        let manifest = inputs
            .iter_mut()
            .find(|input| input.rawr)
            .expect("the request reads Rawr's own manifest");
        manifest.path = PathBuf::from("/0/hosts/another-build/Cargo.toml");
        inputs.sort_by(|left, right| left.path.cmp(&right.path));
        moved.inputs = inputs.into_boxed_slice();
        assert_ne!(
            versioned_request_identity(&current, &definition(), &provisional),
            versioned_request_identity(&moved, &definition(), &provisional),
            "each host directory keys a resolution of its own"
        );
        assert_eq!(
            semantic,
            semantic_request_identity(&moved, &definition()).expect("identity"),
            "the API's request names no host directory"
        );
    }

    #[test]
    fn fresh_authenticated_current_and_changed_request_choose_distinct_states() {
        let limits = Limits::standard();
        let project = Project::new("placement");
        let current = request(&project, false, &limits);
        let universe = universe::Catalog::new(definition());
        let manifest = render_manifest(&current, None).expect("manifest renders");
        let fresh =
            select_placement(&current, &universe, &manifest).expect("fresh placement selects");
        assert!(matches!(fresh.state, PlacementState::Fresh));
        assert!(fresh.exclusive);
        assert_eq!(fresh.root, project.cache().join(HARNESS_DIRECTORY));

        install_legacy(&fresh.root, &manifest, SEED);
        install_current_receipt(&fresh.root, &current, universe.current(), &manifest);
        let persisted = select_placement(&current, &universe, &manifest)
            .expect("authenticated persisted placement selects");
        assert!(matches!(persisted.state, PlacementState::Persisted { .. }));
        assert!(!persisted.exclusive);

        let changed = request(&project, true, &limits);
        let changed_manifest = render_manifest(&changed, None).expect("changed manifest renders");
        let before = filesystem_entries(&project.0);
        let (migration, commands) = select_before_command(&changed, &universe, &changed_manifest);
        let migration = migration.expect("changed request selects side-by-side candidate");
        assert_eq!(
            commands, 1,
            "authenticated current state reaches the next stage"
        );
        assert_eq!(filesystem_entries(&project.0), before);
        assert!(matches!(migration.state, PlacementState::Fresh));
        assert!(migration.exclusive);
        assert_eq!(
            migration.root.parent().and_then(Path::file_name),
            Some(std::ffi::OsStr::new(CANDIDATE_DIRECTORY))
        );
        assert_eq!(
            fs::read(fresh.root.join("Cargo.lock")).expect("last-good lock remains"),
            SEED.as_bytes()
        );
        assert!(!migration.root.exists());
    }

    /// The temporaries sweep over a Rawr-owned harness directory is bounded by
    /// the fixed `HARNESS_ENTRIES` ceiling (the 4,096 figure it always had),
    /// never by the configurable `packages` target: exactly the ceiling sweeps,
    /// one entry more refuses physically.
    #[test]
    fn stale_temporaries_sweep_is_bounded_by_the_fixed_harness_entry_ceiling() {
        assert_eq!(HARNESS_ENTRIES, 4_096);
        assert_eq!(HARNESS_ENTRIES, Limits::standard().packages);
        let project = Project::new("harness-entries");
        let root = project.cache().join("sweep");
        fs::create_dir_all(&root).expect("sweep root");
        for index in 0..HARNESS_ENTRIES {
            fs::write(root.join(format!("entry-{index}")), b"").expect("entry");
        }
        retire_stale_temporaries(&root).expect("exactly the ceiling sweeps");
        fs::write(root.join("one-more"), b"").expect("entry over the ceiling");
        assert!(matches!(
            retire_stale_temporaries(&root),
            Err(Error::Limit {
                resource: "resolution harness entries",
                limit: HARNESS_ENTRIES,
                actual,
            }) if actual == HARNESS_ENTRIES + 1
        ));
    }

    /// The side-by-side candidate a clean miss selects: fresh, exclusive,
    /// not yet created, and the stale namespace left as it was.
    fn assert_clean_miss(selected: Result<Placement>, fixed: &Path, lock: &str) {
        let selected = selected.expect("a stale namespace is a clean miss");
        assert!(matches!(selected.state, PlacementState::Fresh));
        assert!(selected.exclusive);
        assert_eq!(
            selected.root.parent().and_then(Path::file_name),
            Some(std::ffi::OsStr::new(CANDIDATE_DIRECTORY))
        );
        assert!(!selected.root.exists());
        assert_eq!(
            fs::read(fixed.join("Cargo.lock")).expect("the stale lock remains"),
            lock.as_bytes()
        );
    }

    #[test]
    fn a_namespace_another_version_wrote_is_a_clean_miss() {
        let limits = Limits::standard();
        for (label, lock, skew_source) in [
            ("skew", SEED, true),
            ("unknown", UNKNOWN_SEED, false),
            ("mixed", MIXED_SEED, false),
            ("receipt-absent", SEED, false),
        ] {
            let project = Project::new(label);
            let request = request(&project, false, &limits);
            let catalog = universe::Catalog::new(definition());
            let manifest = render_manifest(&request, None).expect("manifest renders");
            let fixed = project.cache().join(HARNESS_DIRECTORY);
            install_legacy(&fixed, &manifest, lock);
            if skew_source {
                fs::write(fixed.join("src/lib.rs"), b"skew").expect("source skews");
            }
            let before = filesystem_entries(&project.0);
            let (selected, commands) = select_before_command(&request, &catalog, &manifest);
            assert_eq!(commands, 1, "{label}");
            assert_eq!(filesystem_entries(&project.0), before, "{label}");
            assert_clean_miss(selected, &fixed, lock);
        }
    }

    /// #521: Cargo accepts `version` beside `git` and checks it against the
    /// Git package, so the rendered manifest carries it as written.
    #[test]
    fn a_git_dependency_renders_its_version_for_cargo_to_check() {
        let limits = Limits::standard();
        let project = Project::new("git-version");
        let dependency = config::Dependency::git(
            "catalog",
            "https://example.invalid/catalog",
            config::GitReference::Tag("v1.2.0".into()),
        )
        .map(|dependency| dependency.git_version("1.2"))
        .and_then(|dependency| dependency.package("catalog-api"))
        .expect("Cargo accepts `version` beside `git`");
        let request = Request::builder(&project.0, &project.cache(), &limits)
            .expect("request builder seals")
            .environment(config::Environment::capture().expect("environment captures"))
            .policy(crate::extract::Policy::manifest().seal())
            .dependency(dependency)
            .build()
            .expect("request seals");
        let manifest = render_manifest(&request, None).expect("manifest renders");
        let document = manifest
            .parse::<toml_edit::DocumentMut>()
            .expect("manifest parses");
        let catalog = document["dependencies"]["catalog"]
            .as_inline_table()
            .expect("the dependency is an inline table");
        assert_eq!(
            catalog.get("git").and_then(|value| value.as_str()),
            Some("https://example.invalid/catalog")
        );
        assert_eq!(
            catalog.get("tag").and_then(|value| value.as_str()),
            Some("v1.2.0")
        );
        assert_eq!(
            catalog.get("version").and_then(|value| value.as_str()),
            Some("1.2")
        );
    }

    /// A side-by-side candidate whose attempt stopped before its receipt,
    /// as one a file edited during the build stops, is built again in its
    /// place, never read: the preparation that starts again under the same
    /// request neither fails on it nor reuses it (D1043.5).
    #[test]
    fn a_candidate_whose_attempt_stopped_is_built_again() {
        let limits = Limits::standard();
        let project = Project::new("stopped-candidate");
        let current = request(&project, false, &limits);
        let catalog = universe::Catalog::new(definition());
        let manifest = render_manifest(&current, None).expect("manifest renders");
        let fixed = project.cache().join(HARNESS_DIRECTORY);
        install_legacy(&fixed, &manifest, SEED);
        install_current_receipt(&fixed, &current, catalog.current(), &manifest);
        let changed = request(&project, true, &limits);
        let changed_manifest = render_manifest(&changed, None).expect("changed manifest renders");
        let first = select_placement(&changed, &catalog, &changed_manifest)
            .expect("the changed request selects a candidate");
        fs::create_dir_all(&first.root).expect("the stopped attempt's root creates");
        fs::write(first.root.join("Cargo.lock"), SEED).expect("the stopped attempt's lock writes");
        let again = select_placement(&changed, &catalog, &changed_manifest)
            .expect("a stopped attempt's candidate is selected again");
        assert!(matches!(again.state, PlacementState::Fresh));
        assert!(again.exclusive);
        assert_eq!(again.root, first.root);
        prepare_versioned_roots(&changed, &again.root, again.exclusive)
            .expect("the stopped attempt is retired under the lease");
        assert!(!again.root.join("Cargo.lock").exists());
    }

    /// A manifest below the request's path dependencies, which the request
    /// identity doesn't name, edited between two runs: the second run's
    /// persisted resolution was read from other files, so it builds a fresh
    /// candidate instead of finding Cargo's answer drifted (#657).
    #[test]
    fn a_manifest_below_the_path_dependencies_edited_between_runs_is_a_clean_miss() {
        let limits = Limits::standard();
        let project = Project::new("transitive-manifest");
        let request = request(&project, false, &limits);
        let catalog = universe::Catalog::new(definition());
        let manifest = render_manifest(&request, None).expect("manifest renders");
        let fixed = project.cache().join(HARNESS_DIRECTORY);
        install_legacy(&fixed, &manifest, SEED);
        install_current_receipt(&fixed, &request, catalog.current(), &manifest);
        let transitive = project.0.join("transitive/Cargo.toml");
        fs::create_dir_all(transitive.parent().expect("the manifest has a directory"))
            .expect("the transitive package's directory creates");
        fs::write(
            &transitive,
            "[package]\nname = \"transitive\"\nversion = \"0.1.0\"\n",
        )
        .expect("the transitive manifest writes");
        let image = crate::input::workspace::capture(
            Box::new([transitive.clone()]),
            &mut crate::input::workspace::Account::bounded(&limits),
        )
        .expect("the transitive workspace is observed");
        fs::write(
            fixed.join(WORKSPACE_RECORD),
            image.record().expect("the record encodes"),
        )
        .expect("the record writes");
        let first = select_placement(&request, &catalog, &manifest).expect("the first run selects");
        assert!(matches!(first.state, PlacementState::Persisted { .. }));

        fs::write(
            &transitive,
            "[package]\nname = \"transitive\"\nversion = \"0.2.0\"\n",
        )
        .expect("the transitive manifest is edited");
        let (second, _) = select_before_command(&request, &catalog, &manifest);
        assert_clean_miss(second, &fixed, SEED);
    }

    #[test]
    fn current_receipt_lock_and_universe_skew_are_clean_misses() {
        let limits = Limits::standard();
        let project = Project::new("receipt-skew");
        let request = request(&project, false, &limits);
        let catalog = universe::Catalog::new(definition());
        let manifest = render_manifest(&request, None).expect("manifest renders");
        let fixed = project.cache().join(HARNESS_DIRECTORY);
        install_legacy(&fixed, &manifest, SEED);
        for universe in [[0x91; 32], *catalog.current().identity()] {
            write_fixture_receipt(
                &fixed,
                &request,
                catalog.current(),
                &manifest,
                universe,
                [0x92; 32],
            );
            let (selected, _) = select_before_command(&request, &catalog, &manifest);
            assert_clean_miss(selected, &fixed, SEED);
        }
    }

    #[test]
    fn every_final_cargo_operation_has_locked_authority() {
        let manifest = Path::new("/fixture/Cargo.toml");
        let candidate = cargo_metadata_arguments(1, manifest, "target", false);
        let final_metadata = cargo_metadata_arguments(1, manifest, "target", true);
        let unit = cargo_unit_arguments(manifest, "target", "dev");
        let build = cargo_build_arguments(manifest, "target", "dev");

        assert!(!candidate.iter().any(|argument| argument == "--locked"));
        for arguments in [final_metadata, unit, build] {
            assert_eq!(arguments.last(), Some(&OsString::from("--locked")));
        }
    }

    #[test]
    fn final_command_identity_binds_sealed_subcommands_jobs_and_injected_arguments() {
        let one = process::parallelism::Proof::fixture(
            std::num::NonZeroUsize::new(1).expect("fixture jobs are nonzero"),
        )
        .expect("one job seals");
        let many = process::parallelism::Proof::fixture(
            std::num::NonZeroUsize::new(12).expect("fixture jobs are nonzero"),
        )
        .expect("twelve jobs seal");
        let baseline = final_command_cohort(1, "aarch64-apple-darwin", "dev", many, &[])
            .expect("baseline command seals");
        let job_drift = final_command_cohort(1, "aarch64-apple-darwin", "dev", one, &[])
            .expect("job drift command seals");
        let config_drift = final_command_cohort(
            1,
            "aarch64-apple-darwin",
            "dev",
            many,
            &[PathBuf::from("/fixture/config.toml")],
        )
        .expect("config argument drift command seals");
        assert_ne!(baseline, job_drift);
        assert_ne!(baseline, config_drift);
    }
}

#[cfg(all(test, feature = "rustc-driver"))]
mod authority_boundary_tests {
    use std::fs;

    #[test]
    fn standard_request_authority_is_exact() {
        let standard = super::Limits::standard();
        assert_eq!(standard.items, super::ITEMS);
        assert_eq!(standard.items, 2_500_000);
        assert_eq!(standard.canonical_items, super::CANONICAL_ITEMS);
        assert_eq!(standard.canonical_items, 19_000_000);
        assert_eq!(standard.canonical_bytes, super::CANONICAL_BYTES);
        assert_eq!(standard.canonical_bytes, 1_207_959_552);
        assert_eq!(standard.input_proof_bytes, super::INPUT_PROOF_BYTES);
        assert_eq!(standard.input_proof_bytes, 536_870_912);
        assert_eq!(standard.retained_graph_items, super::RETAINED_GRAPH_ITEMS);
        assert_eq!(standard.retained_graph_items, 6_500_000);
        assert_eq!(standard.retained_graph_bytes, super::RETAINED_GRAPH_BYTES);
        assert_eq!(standard.retained_graph_bytes, 536_870_912);
        assert_eq!(
            standard.classified_contract_items,
            super::CLASSIFIED_CONTRACT_ITEMS
        );
        assert_eq!(standard.classified_contract_items, 6_500_000);
        assert_eq!(
            standard.classified_contract_bytes,
            super::CLASSIFIED_CONTRACT_BYTES
        );
        assert_eq!(standard.classified_contract_bytes, 671_088_640);
        // The JSON figure and the physical capture bounds are separate
        // numbers from separate modules.
        assert_eq!(standard.json_bytes, super::JSON_BYTES);
        assert_eq!(standard.json_bytes, 33_554_432);
        assert_eq!(
            standard.process,
            rawr_import_vocabulary::limits::process::Limits::capture()
        );
        assert_eq!(
            standard.process.stdout(),
            rawr_import_vocabulary::limits::process::CAPTURE_BYTES
        );
        assert_eq!(standard.process.stdout(), 268_435_456);
        assert_eq!(
            standard.process.stderr(),
            rawr_import_vocabulary::limits::process::TAIL_BYTES
        );
        assert_eq!(standard.process.stderr(), 1_048_576);
        assert_eq!(standard.containers, 1_500_000);
    }

    /// Rawr's own patch for a package its facade closure reaches is
    /// added to the harness root; an unrelated Rawr patch is not, and the
    /// project's own patch of the same package wins.
    #[test]
    fn rawr_patches_for_the_facade_closure_reach_the_harness_root() {
        let rawr = "[patch.crates-io]\ncosmic-text = { git = \"https://example.invalid/cosmic-text\", rev = \"aa\" }\nrustyline = { git = \"https://example.invalid/rustyline\", branch = \"b\" }\n"
            .parse::<toml_edit::DocumentMut>()
            .expect("Rawr patch fixture parses");
        let rawr = rawr.get("patch").expect("Rawr patch table");
        let needed = |name: &str| name == "cosmic-text";

        let mut bare = super::Authority::load(None).expect("generated authority");
        bare.inherit_patches(rawr, needed).expect("patches merge");
        let patch = bare.retained.get("patch").expect("patch table is added");
        let crates = patch["crates-io"].as_table_like().expect("registry table");
        assert_eq!(
            crates.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            ["cosmic-text"]
        );
        assert_eq!(
            crates
                .get("cosmic-text")
                .and_then(|item| item.get("rev"))
                .and_then(|item| item.as_str()),
            Some("aa")
        );

        let mut own = super::Authority::load(None).expect("generated authority");
        own.retained.insert(
            "patch".into(),
            "[patch.crates-io]\ncosmic-text = { path = \"/own\" }\n"
                .parse::<toml_edit::DocumentMut>()
                .expect("project patch parses")["patch"]
                .clone(),
        );
        own.inherit_patches(rawr, needed).expect("patches merge");
        let own = own.retained["patch"]["crates-io"]["cosmic-text"]
            .get("path")
            .and_then(|item| item.as_str());
        assert_eq!(own, Some("/own"));
    }

    #[test]
    fn maximal_authority_evidence_is_owned_once() {
        let root = std::env::temp_dir().join(format!(
            "rawr-authority-ledger-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).expect("authority fixture root is created");
        let vendor = root.join("vendor/example");
        fs::create_dir_all(&vendor).expect("authority patch directory is created");
        let manifest = root.join("Cargo.toml");
        fs::write(
            &manifest,
            "[workspace]\nresolver = \"3\"\n[profile.dev]\nopt-level = 1\n[patch.crates-io]\nexample = { path = \"vendor/example\" }\n",
        )
        .expect("authority manifest is written");
        fs::write(root.join("Cargo.lock"), b"version = 4\n").expect("authority lock is written");
        let manifest = fs::canonicalize(manifest).expect("authority manifest canonicalizes");
        super::OWNED_AUTHORITIES.with(|owned| owned.set(0));
        super::Authority::load(Some(&manifest)).expect("the authority loads");
        assert_eq!(super::OWNED_AUTHORITIES.with(std::cell::Cell::get), 1);
        fs::remove_dir_all(root).expect("authority fixture is removed");
    }

    #[test]
    fn a_lock_past_the_manifest_bound_loads_and_revalidates() {
        let root = std::env::temp_dir().join(format!(
            "rawr-authority-large-lock-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).expect("authority fixture root is created");
        let manifest = root.join("Cargo.toml");
        fs::write(&manifest, "[workspace]\nresolver = \"3\"\n")
            .expect("authority manifest is written");
        let mut lock = b"version = 4\n".to_vec();
        lock.resize(
            rawr_import_vocabulary::limits::process::TAIL_BYTES + 1,
            b'\n',
        );
        fs::write(root.join("Cargo.lock"), &lock).expect("authority lock is written");
        let manifest = fs::canonicalize(manifest).expect("authority manifest canonicalizes");
        let authority = super::Authority::load(Some(&manifest)).expect("the authority loads");
        assert_eq!(authority.lock.as_deref().map(<[u8]>::len), Some(lock.len()));
        for input in &authority.inputs {
            let current = super::authority_input_digest(&input.path, input.role.bytes())
                .expect("the input revalidates");
            assert_eq!(current, input.digest);
        }
        fs::remove_dir_all(root).expect("authority fixture is removed");
    }
}

#[cfg(all(test, feature = "rustc-driver"))]
mod epoch_tests {
    use super::*;
    use std::io::{BufRead as _, BufReader};
    use std::process::{Command, Stdio};

    const ROOT_ENV: &str = "RAWR_IMPORT_EPOCH_TEST_ROOT";

    fn fixture(name: &str) -> crate::store::TestProject {
        crate::store::TestProject::new(&format!("rawr-epoch-{name}"))
    }

    /// The test binary running only the ignored entry point `name`, on the
    /// project at `root`, with its standard streams piped.
    fn helper(name: &str, root: &Path) -> std::process::Child {
        Command::new(std::env::current_exe().expect("test executable is available"))
            .args(["--exact", name, "--ignored", "--nocapture"])
            .env(ROOT_ENV, root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("competing process can spawn")
    }

    /// Hold the resolution lease of the project at `root`.
    fn hold(root: &Path) -> lease::Lease {
        let cache = root.join("cache");
        lease::Lease::hold(
            open_lease_at(root, &cache).expect("the cache lease opens"),
            &cache.join(LEASE_FILE),
            root,
            "test lease",
        )
        .expect("the lease is taken once its holder lets go")
    }

    /// Read `lines` up to and including the first one that `wanted` accepts.
    fn read_to(lines: &mut impl Iterator<Item = std::io::Result<String>>, wanted: &str) -> String {
        lines
            .map(|line| line.expect("the helper's output reads"))
            .find(|line| line.contains(wanted))
            .unwrap_or_else(|| panic!("the helper said `{wanted}`"))
    }

    const WAITING: &str = "Blocking waiting for file lock on the resolution cache of";

    /// Hold the lease, say so on stdout, and keep it while stdin is open.
    /// The test kills it there.
    #[test]
    #[ignore = "subprocess entry point"]
    fn production_lease_holder_process_helper() {
        let Some(root) = std::env::var_os(ROOT_ENV).map(PathBuf::from) else {
            return;
        };
        let _held = hold(&root);
        println!("held");
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
    }

    /// Take the lease, waiting for its holder, and say so on stdout.
    #[test]
    #[ignore = "subprocess entry point"]
    fn production_lease_contender_process_helper() {
        let Some(root) = std::env::var_os(ROOT_ENV).map(PathBuf::from) else {
            return;
        };
        drop(hold(&root));
        println!("held");
    }

    /// A second process on one project finds the lease held, says once that
    /// it waits, naming this process and the project, and holds the lease
    /// once this lets go, as a second Cargo does on its build directory.
    #[test]
    fn a_second_process_waits_for_the_lease_and_says_so_once() {
        let project = fixture("production-wait");
        let root = project.path();
        let held = hold(root);
        let mut contender = helper(
            "cargo::epoch_tests::production_lease_contender_process_helper",
            root,
        );
        let mut said = BufReader::new(contender.stderr.take().expect("stderr is piped")).lines();
        let waiting = read_to(&mut said, WAITING);
        assert!(
            waiting.ends_with(&format!(
                "held by process {} building {}",
                std::process::id(),
                root.display()
            )),
            "the wait names its holder: {waiting}"
        );
        drop(held);
        let mut output = String::new();
        contender
            .stdout
            .take()
            .expect("stdout is piped")
            .read_to_string(&mut output)
            .expect("the contender's stdout reads");
        assert!(contender.wait().expect("the contender is reaped").success());
        assert!(output.lines().any(|line| line == "held"), "{output}");
        let rest = said.collect::<std::io::Result<Vec<_>>>().unwrap();
        assert!(
            !rest.iter().any(|line| line.contains(WAITING)),
            "the wait is said once: {rest:?}"
        );
    }

    /// A holder that dies leaves no lock behind: the OS lets go of it, and
    /// the process waiting for it goes on.
    #[test]
    fn a_waiter_goes_on_when_the_holder_dies() {
        let project = fixture("production-dead-holder");
        let root = project.path();
        let mut holder = helper(
            "cargo::epoch_tests::production_lease_holder_process_helper",
            root,
        );
        let mut heard = BufReader::new(holder.stdout.take().expect("stdout is piped")).lines();
        read_to(&mut heard, "held");
        let mut contender = helper(
            "cargo::epoch_tests::production_lease_contender_process_helper",
            root,
        );
        let mut said = BufReader::new(contender.stderr.take().expect("stderr is piped")).lines();
        let waiting = read_to(&mut said, WAITING);
        assert!(
            waiting.contains(&format!("held by process {}", holder.id())),
            "the wait names the holder: {waiting}"
        );
        holder.kill().expect("the holder can be killed");
        holder.wait().expect("the holder is reaped");
        assert!(contender.wait().expect("the contender is reaped").success());
    }

    /// The thread that holds the lease would wait on itself if it took it
    /// again, so that is a rawr bug and panics at once.
    #[test]
    fn a_nested_hold_on_one_thread_panics_instead_of_waiting_on_itself() {
        let project = fixture("production-nested");
        let root = project.path();
        let _held = hold(root);
        let nested = std::panic::catch_unwind(|| drop(hold(root)));
        assert!(nested.is_err());
    }
}

/// The physical child capture bound refuses at the `run_cargo` boundary.
#[cfg(test)]
mod capture_tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::process;
    use crate::process::test_launch::{Expected, FileLimits, Reply, Script, Step};

    struct Root(PathBuf);

    impl Root {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!(
                "rawr-cargo-capture-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            Self(fs::canonicalize(root).unwrap())
        }

        fn script(&self, limits: &super::Limits, reply: Reply) -> Script {
            let process = limits.process_limits();
            let step = Step::new(
                move |_| Expected::new("/fixture/cargo".into(), command(), process),
                |_| reply,
            );
            Script::new(
                self.0.clone(),
                FileLimits {
                    count: 1,
                    bytes: 16,
                },
                vec![step],
            )
            .unwrap()
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn command() -> process::Command {
        process::Command::cargo(
            Vec::new(),
            process::CargoAction::Metadata,
            vec!["--offline".into(), "--format-version=1".into()],
            PathBuf::from("/fixture/project"),
            vec![("CARGO_HOME".into(), "/fixture/cargo-home".into())].into_boxed_slice(),
        )
        .unwrap()
    }

    #[test]
    fn standard_limits_separate_the_json_target_from_the_physical_capture() {
        let standard = super::Limits::standard();
        assert_eq!(standard.json_bytes, 33_554_432);
        assert_eq!(standard.process_limits().stdout(), 268_435_456);
        assert_eq!(standard.process_limits().stderr(), 1_048_576);
        assert!(standard.json_bytes <= standard.process_limits().stdout());
        // The process slot is filled by the physical constructor alone.
        assert_eq!(
            standard.process_limits(),
            rawr_import_vocabulary::limits::process::Limits::capture()
        );
        assert_eq!(
            rawr_import_vocabulary::limits::process::Limits::discovery().stdout(),
            rawr_import_vocabulary::limits::process::Limits::capture().stderr()
        );
    }

    /// A child emitting one byte past the physical capture bound is refused as
    /// `Error::Limit` at the capture itself, whatever the JSON target says.
    #[test]
    fn capture_plus_one_is_physically_refused() {
        let root = Root::new();
        let limits = super::Limits {
            json_bytes: rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
            ..super::Limits::standard()
        };
        let native = process::Native::fixture();
        let error = root
            .script(
                &limits,
                Reply::stdout(vec![
                    b'0';
                    rawr_import_vocabulary::limits::process::CAPTURE_BYTES
                        + 1
                ]),
            )
            .run(|| super::run_cargo(&native.production(), &command(), &limits))
            .unwrap()
            .expect_err("the physical capture bound refuses");
        assert!(matches!(
            error,
            crate::Error::Limit {
                resource: "child stdout",
                limit: rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
                actual,
            } if actual == rawr_import_vocabulary::limits::process::CAPTURE_BYTES + 1
        ));
        // Exactly the bound is captured whole.
        let bytes = root
            .script(
                &limits,
                Reply::stdout(vec![
                    b'0';
                    rawr_import_vocabulary::limits::process::CAPTURE_BYTES
                ]),
            )
            .run(|| super::run_cargo(&native.production(), &command(), &limits))
            .unwrap()
            .unwrap();
        assert_eq!(
            bytes.len(),
            rawr_import_vocabulary::limits::process::CAPTURE_BYTES
        );
    }
}

#[cfg(test)]
mod project_lock_tests {
    use super::*;

    /// The project's lock pins smallvec 2.0.0-alpha.12, which its member's
    /// `^2.0.0-alpha.12` accepts, as 2.0.0-beta.4 does too.
    const PROJECT_LOCK: &str = "version = 4\n\n[[package]]\nname = \"pinned\"\nversion = \"0.1.0\"\ndependencies = [\n \"smallvec\",\n]\n\n[[package]]\nname = \"smallvec\"\nversion = \"2.0.0-alpha.12\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"ef784004ca8777809dcdad6ac37629f0a97caee4c685fcea805278d81dd8b857\"\n";

    fn locked_versions(lock: &str, name: &str) -> Vec<String> {
        let document = lock
            .parse::<DocumentMut>()
            .expect("Cargo writes a TOML lock");
        document["package"]
            .as_array_of_tables()
            .expect("the lock lists packages")
            .iter()
            .filter(|package| package["name"].as_str() == Some(name))
            .filter_map(|package| package["version"].as_str().map(str::to_owned))
            .collect()
    }

    /// A version floor of rawr's own crates above what the project pins
    /// would raise the pinned package in the harness: the bindings would
    /// then name the raised package, and the runner, settled from the
    /// project's lock, would build the pinned one (#1912). The harness
    /// names rawr's crate without its dependencies (#1914), so it keeps an
    /// older libc and memchr, and a `toml_datetime` below the 1.1.2 floor of
    /// rawr's TOML crate, and the runner agrees.
    #[test]
    fn rawr_s_own_crates_keep_the_packages_a_project_pins() {
        const PINNED_LOCK: &str = "version = 4\n\n\
            [[package]]\nname = \"libc\"\nversion = \"0.2.183\"\n\
            source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
            checksum = \"b5b646652bf6661599e1da8901b3b9522896f01e736bad5f723fe7a3a27f899d\"\n\n\
            [[package]]\nname = \"memchr\"\nversion = \"2.8.0\"\n\
            source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
            checksum = \"f8ca58f447f06ed17d5fc4043ce1b10dd205e060fb3ce5b979b8ed8e59ff3f79\"\n\n\
            [[package]]\nname = \"pinned\"\nversion = \"0.1.0\"\n\
            dependencies = [\n \"libc\",\n \"memchr\",\n \"toml_datetime\",\n]\n\n\
            [[package]]\nname = \"toml_datetime\"\nversion = \"1.1.1+spec-1.1.0\"\n\
            source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
            checksum = \"3165f65f62e28e0115a00b2ebdd37eb6f3b641855f9d636d3cd4103767159ad7\"\n";
        rawr_location::env::isolate_for_tests();
        let project = crate::store::TestProject::new("rawr-project-floors");
        let root = project.path();
        let member = root.join("pinned");
        fs::create_dir_all(member.join("src")).expect("member creates");
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"pinned\"]\n",
        )
        .expect("workspace manifest writes");
        fs::write(
            member.join("Cargo.toml"),
            "[package]\nname = \"pinned\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [dependencies]\nlibc = \"0.2\"\nmemchr = \"2\"\n\
             toml_datetime = { version = \"1\", default-features = false }\n",
        )
        .expect("member manifest writes");
        fs::write(member.join("src/lib.rs"), "").expect("member source writes");
        fs::write(root.join("Cargo.lock"), PINNED_LOCK).expect("project lock writes");
        let limits = Limits::standard();
        let request = Request::builder(root, &root.join("target/rawr/cache"), &limits)
            .expect("request builder seals")
            .environment(config::Environment::capture().expect("environment captures"))
            .cargo_authority(&member.join("Cargo.toml"))
            .policy(crate::extract::Policy::manifest().seal())
            .dependency(config::Dependency::path("pinned", &member).expect("member seals"))
            .build()
            .expect("request seals");

        let harness = prepare_harness(&request).expect("the harness prepares");
        let output = std::process::Command::new("cargo")
            .args([
                "metadata",
                "--offline",
                "--format-version=1",
                "--manifest-path",
            ])
            .arg(harness.join(HARNESS_MANIFEST))
            .env("CARGO_TARGET_DIR", harness.join("target"))
            .output()
            .expect("cargo runs");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let resolved =
            fs::read_to_string(harness.join("Cargo.lock")).expect("Cargo writes the harness lock");
        assert_eq!(locked_versions(&resolved, "libc"), ["0.2.183"]);
        let mut memchr = locked_versions(&resolved, "memchr");
        memchr.retain(|version| version.starts_with("2."));
        assert_eq!(memchr, ["2.8.0"]);
        assert_eq!(
            locked_versions(&resolved, "toml_datetime"),
            ["1.1.1+spec-1.1.0"]
        );
        // rawr's crate is locked by its identity alone.
        assert_eq!(locked_versions(&resolved, "rawr").len(), 1);
        assert!(locked_versions(&resolved, "rawr-import").is_empty());
        // The runner keeps every version the project's lock pins.
        assert_eq!(
            crate::runner::runtime::disagreement(resolved.as_bytes(), PINNED_LOCK),
            None
        );
    }

    /// A harness resolves from the project's `Cargo.lock`, so Cargo keeps
    /// the older compatible version that lock pins instead of the newest one
    /// the registry offers (#1635).
    #[test]
    fn a_harness_resolution_keeps_the_version_the_project_lock_pins() {
        rawr_location::env::isolate_for_tests();
        let project = crate::store::TestProject::new("rawr-project-lock");
        let root = project.path();
        let member = root.join("pinned");
        fs::create_dir_all(member.join("src")).expect("member creates");
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"pinned\"]\n",
        )
        .expect("workspace manifest writes");
        fs::write(
            member.join("Cargo.toml"),
            "[package]\nname = \"pinned\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [dependencies]\nsmallvec = \"2.0.0-alpha.12\"\n",
        )
        .expect("member manifest writes");
        fs::write(member.join("src/lib.rs"), "").expect("member source writes");
        fs::write(root.join("Cargo.lock"), PROJECT_LOCK).expect("project lock writes");
        let limits = Limits::standard();
        let request = Request::builder(root, &root.join("target/rawr/cache"), &limits)
            .expect("request builder seals")
            .environment(config::Environment::capture().expect("environment captures"))
            .cargo_authority(&member.join("Cargo.toml"))
            .policy(crate::extract::Policy::manifest().seal())
            .dependency(config::Dependency::path("pinned", &member).expect("member seals"))
            .build()
            .expect("request seals");

        let harness = prepare_harness(&request).expect("the harness prepares");
        let lock = harness.join("Cargo.lock");
        assert_eq!(
            fs::read_to_string(&lock).expect("the harness lock is seeded"),
            PROJECT_LOCK
        );
        let output = std::process::Command::new("cargo")
            .args([
                "metadata",
                "--offline",
                "--format-version=1",
                "--manifest-path",
            ])
            .arg(harness.join(HARNESS_MANIFEST))
            .env("CARGO_TARGET_DIR", harness.join("target"))
            .output()
            .expect("cargo runs");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let resolved = fs::read_to_string(&lock).expect("Cargo writes the harness lock");
        // rawr's own crates bring a smallvec 1 of their own.
        let mut smallvec = locked_versions(&resolved, "smallvec");
        smallvec.retain(|version| version.starts_with("2."));
        assert_eq!(smallvec, ["2.0.0-alpha.12"]);
        assert_eq!(
            locked_versions(&resolved, HARNESS_PACKAGE),
            [HARNESS_VERSION]
        );

        // The final form starts from the project's lock again, never from
        // the provisional resolution's.
        seed_harness_lock(&request, &lock).expect("the final form seeds");
        assert_eq!(
            fs::read_to_string(&lock).expect("the harness lock is reseeded"),
            PROJECT_LOCK
        );
    }

    /// A project without a lock starts its harness from the env's installed
    /// set, as `settle_lock` and the versioned harness start theirs, and one
    /// whose env holds none starts from none (D1153.2).
    #[test]
    fn a_lockless_harness_starts_from_the_installed_set() {
        rawr_location::env::isolate_for_tests();
        let project = crate::store::TestProject::new("rawr-installed-harness");
        let root = project.path();
        fs::create_dir_all(root.join("src")).expect("source directory creates");
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"lockless\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [dependencies]\nlibc = \"0.2\"\n",
        )
        .expect("manifest writes");
        fs::write(root.join("src/lib.rs"), "").expect("source writes");
        let limits = Limits::standard();
        let mut request = Request::builder(root, &root.join("target/rawr/cache"), &limits)
            .expect("request builder seals")
            .environment(config::Environment::capture().expect("environment captures"))
            .cargo_authority(&root.join("Cargo.toml"))
            .policy(crate::extract::Policy::manifest().seal())
            .dependency(config::Dependency::path("lockless", root).expect("package seals"))
            .build()
            .expect("request seals");
        assert!(request.authority.lock.is_none());
        let registry = "registry+https://github.com/rust-lang/crates.io-index";
        request.installed = rawr_location::env::Installed::parse(&format!(
            "version = 4\n\n\
             [[package]]\nname = \"libc\"\nversion = \"0.2.170\"\nsource = \"{registry}\"\n\n\
             [[package]]\nname = \"memchr\"\nversion = \"2.7.0\"\nsource = \"{registry}\"\n"
        ));
        let harness = prepare_harness(&request).expect("the harness prepares");
        let lock = harness.join("Cargo.lock");
        let seeded = fs::read_to_string(&lock).expect("the harness lock is seeded");
        assert_eq!(locked_versions(&seeded, "libc"), ["0.2.170"]);
        assert_eq!(locked_versions(&seeded, "memchr"), ["2.7.0"]);
        request.installed = rawr_location::env::Installed::default();
        seed_harness_lock(&request, &lock).expect("an empty set seeds nothing");
        assert!(!lock.exists());
    }
}

#[cfg(test)]
mod resolver_tests {
    use super::*;

    fn resolver(manifest: &str) -> String {
        let document = manifest
            .parse::<DocumentMut>()
            .expect("the fixture manifest is TOML");
        authority_resolver(&document)
            .expect("the fixture names a supported resolver")
            .to_owned()
    }

    /// A root package that inherits its edition takes the workspace's
    /// `[workspace.package] edition` default, as Cargo does.
    #[test]
    fn inherited_edition_picks_the_workspace_editions_resolver() {
        let dotted = "[workspace]\nmembers = [\"core\"]\n\n[workspace.package]\nedition = \"2024\"\n\n[package]\nname = \"root\"\nedition.workspace = true\n";
        let inline = "[workspace.package]\nedition = \"2021\"\n\n[workspace]\n\n[package]\nname = \"root\"\nedition = { workspace = true }\n";
        assert_eq!(resolver(dotted), "3");
        assert_eq!(resolver(inline), "2");
    }

    /// A declared resolver wins over the edition, from `[workspace]` or the
    /// root package; a virtual root without one is resolver 1.
    #[test]
    fn declared_resolver_wins_over_the_edition_default() {
        let workspace =
            "[workspace]\nresolver = \"2\"\n\n[package]\nname = \"root\"\nedition = \"2024\"\n";
        let package = "[package]\nname = \"root\"\nedition = \"2024\"\nresolver = \"1\"\n";
        let virtual_root =
            "[workspace]\nmembers = [\"core\"]\n\n[workspace.package]\nedition = \"2024\"\n";
        assert_eq!(resolver(workspace), "2");
        assert_eq!(resolver(package), "1");
        assert_eq!(resolver(virtual_root), "1");
    }
}
