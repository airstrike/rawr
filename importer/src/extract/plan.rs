//! Sealed metadata-probe plan and deterministic protocol capture.

mod candidate;
pub(crate) mod document;
pub(crate) mod namespace;
pub(crate) mod replayed;
mod reprobe;
mod search;

pub(crate) use reprobe::Reprobe;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Read as _, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::{engine, protocol, Allocation, ExternalBinding, Invocations};
use crate::cargo::{self, resolution, toolchain, unit};
use crate::process::{self, Program};
use crate::{Error, Result};

const PLAN_SCHEMA: u32 = 11;
const DIRECTORY: &str = "extraction";
pub(crate) const PLAN_FILE: &str = "plan.json";
const PROTOCOL_DIRECTORY: &str = "protocol";
const ATTEMPTS_FILE: &str = "attempts";
const TARGET_DIRECTORY: &str = "authoritative-target";
const ACTIVE_DIRECTORY: &str = "active";
const PROBE_SOURCE_FILE: &str = "probe.rs";
const PROBE_SOURCE: &[u8] = b"#![no_std]\npub struct RawrMetadataProbe;\n";
const CANONICAL_PATH_BYTES: usize = 1024;

/// The run directory [`Plan::prepare`] makes afresh under `harness_root`
/// for each run: its plan, probe source and the driver's protocol output.
pub(crate) fn active(harness_root: &Path) -> PathBuf {
    harness_root.join(DIRECTORY).join(ACTIVE_DIRECTORY)
}

/// One invocation plan proven by the initial normal Build unit graph.
pub(crate) struct Plan {
    inventory: bool,
    protocol_directory: PathBuf,
    target_directory: PathBuf,
    artifact_directory: PathBuf,
    plan_file: PathBuf,
    probe_source: PathBuf,
    compiler_commit: Box<str>,
    host: Box<str>,
    selected_target: Box<str>,
    entries: Box<[Entry<Prepared>]>,
    demand: Box<[cargo::DemandPath]>,
    reuse: Option<PathBuf>,
    sharing: Sharing,
    allocation: Allocation,
    /// The resolution graph owns this plan's directories. The plan carries
    /// only this flag, so a parallel fan-out can share it; the owner lends
    /// the graph's budget when it binds the probe.
    owned: bool,
    /// Whether [`Self::narrow`] left some of its crates out: the driver
    /// then retires no other crate's table from the reuse directory.
    narrowed: bool,
}

/// The sidecar document shared bindings gave, with what binds it.
pub(crate) struct SharedDocument {
    /// The document, written to its file.
    pub(crate) document: document::Written,
    pub(crate) external: Vec<crate::extract::ExternalBinding>,
    pub(crate) settled: Vec<crate::bindings::Settled>,
    pub(crate) generations: Vec<(String, String)>,
    pub(crate) witnesses: Vec<crate::input::proof::Proof>,
    /// What the replayed API is a function of: each crate's key, table
    /// and replayed body.
    pub(crate) identity: [u8; 32],
}

/// Why shared bindings gave no document for a plan's demand.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Unreplayed {
    /// The recorded inputs of these selected crates, by crate name, no
    /// longer hold, and no other crate's do: a probe of every crate
    /// extracts them.
    Changed(Box<[Box<str>]>),
    /// The recorded inputs of the `changed` crates, by crate name, no
    /// longer hold, as an edited workspace member's and each member's
    /// whose closure reaches it: a probe of the `narrowed` crates alone, by
    /// unit correlation, extracts them with those whose table is missing
    /// or lacks a unit, while every other crate replays (D1153.1, #1794).
    Edited {
        changed: Box<[Box<str>]>,
        narrowed: Box<[Box<str>]>,
    },
    /// The inputs hold, but no crate has an entry, or a table could not be
    /// read: a probe run again over the same artifacts may grow it.
    Unanswered,
    /// The inputs hold, and the tables of these crates, by unit
    /// correlation, lack a unit the demand reaches, or these crates have
    /// none: a probe run again over the same artifacts grows them, and a
    /// probe of them alone extracts them while every other crate replays.
    Lacking(Box<[Box<str>]>),
    /// Every crate with a table replays this demand, and these crates, by
    /// unit correlation, have none: a probe of them alone makes theirs
    /// (D1153.1).
    Missing(Box<[Box<str>]>),
}

impl Unreplayed {
    /// The crates, by unit correlation, that a probe of them alone
    /// answers while every other crate replays (D1153.1): those whose
    /// inputs changed, those with no table, and those whose table lacks a
    /// unit the demand reaches.
    pub(crate) fn narrowed(&self) -> Option<&[Box<str>]> {
        match self {
            Self::Missing(crates) | Self::Lacking(crates) => Some(crates),
            Self::Edited { narrowed, .. } => Some(narrowed),
            Self::Changed(_) | Self::Unanswered => None,
        }
    }

    /// Whether some selected crate's inputs changed since its table was
    /// made, as a source edited while a probe ran.
    pub(crate) fn edited(&self) -> bool {
        matches!(self, Self::Changed(_) | Self::Edited { .. })
    }
}

/// Why the tables gave no document, as a verbose run says it.
impl std::fmt::Display for Unreplayed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Changed(changed) | Self::Edited { changed, .. } => {
                write!(formatter, "the inputs of {} changed", changed.join(", "))
            }
            Self::Unanswered => {
                formatter.write_str("no crate has a table, or a table doesn't replay this demand")
            }
            Self::Lacking(lacking) => write!(
                formatter,
                "the tables of {} crates don't replay this demand",
                lacking.len()
            ),
            Self::Missing(missing) => write!(formatter, "{} crates have no table", missing.len()),
        }
    }
}

/// A selected crate's shared entry, checked against the current inputs.
enum Checked<'plan> {
    Held(Box<Held<'plan>>),
    /// An entry recorded inputs, and none of them hold.
    Changed,
    /// No entry recorded inputs, or the table of one whose inputs hold
    /// could not be read.
    Missing,
}

/// A selected crate whose shared entry's inputs hold, its table not read
/// yet. The entry stays leased until the document is built.
struct Held<'plan> {
    entry: &'plan Entry<Prepared>,
    shared: &'plan crate::extract::shared::Shared,
    bindings: &'plan PathBuf,
    opened: crate::bindings::Opened,
    /// Its table's stamp, as the inputs were checked.
    stamp: crate::bindings::Stamp,
    /// The identity of the inputs that hold.
    identity: [u8; 32],
    inputs: crate::input::bindings::Inputs,
    filesystem: crate::input::proof::Proof,
}

/// Whether a crate's replay read its table or took a kept one.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Fresh {
    Read,
    Kept,
}

/// One selected crate replayed from its shared table, before the crates
/// are bound together into a [`SharedDocument`].
struct SharedReplay {
    /// Its handshake, which goes around the body its table replays.
    handshake: Vec<u8>,
    /// Each external crate it names, by crate name and stable crate id,
    /// with its binding when its table records one.
    externals: Vec<((String, String), Option<ExternalBinding>)>,
    /// Its part of the document's identity: its key, inputs, build
    /// scripts, table and replayed body.
    identity: Vec<u8>,
    table: Arc<replayed::Table>,
}

/// The selected crates whose extraction tables are shared per machine, by
/// unit correlation, and where the home keeps them (`crate::bindings`).
#[derive(Default)]
pub(crate) struct Sharing {
    pub(crate) keys: BTreeMap<Box<str>, crate::extract::shared::Shared>,
    pub(crate) bindings: Option<PathBuf>,
    /// The project's own bindings, for crates whose closure reaches a path
    /// package (#398). They never enter rawr's home.
    pub(crate) local: Option<PathBuf>,
    /// The tables this project extracted that are not settled yet
    /// (`crate::bindings::stage`): a later demand of the same resolution
    /// replays them with no nightly build or probe.
    pub(crate) staged: Option<PathBuf>,
    /// The settled table of each key that `seed` named for the driver, by
    /// key: the driver reads that copy, and none is made.
    pub(crate) kept: BTreeMap<Box<str>, PathBuf>,
    /// Every crate the probe loaded, the selected crates' whole closure,
    /// bound to this graph's units: a table's later demand may name any of
    /// them, and replays only with each bound.
    pub(crate) loaded: Vec<crate::bindings::External>,
    /// The bound plan of the probe that grew these tables, which a later
    /// demand of the same build runs again (#1618).
    pub(crate) reprobe: Option<Reprobe>,
    /// Every registry and git package of the resolution whose closure
    /// reaches a path package (`shared::local_closures`): a crate of one
    /// keeps its records with the project, whatever names it (#2235).
    pub(crate) local_closures: Box<[Box<str>]>,
}

impl Sharing {
    /// Where `shared`'s table lives: the project's bindings for a path
    /// closure, rawr's home for an immutable one.
    fn directory(&self, shared: &crate::extract::shared::Shared) -> Option<&PathBuf> {
        if shared.local {
            self.local.as_ref()
        } else {
            self.bindings.as_ref()
        }
    }
}

/// One exact artifact-bound probe and its expected control bytes.
struct Probe {
    protocol_directory: PathBuf,
    artifact_directory: PathBuf,
    target_directory: PathBuf,
    plan_file: PathBuf,
    probe_source: PathBuf,
    compiler_commit: Box<str>,
    host: Box<str>,
    selected_target: Box<str>,
    entries: Vec<Entry<Sealed>>,
    artifacts: Vec<(PathBuf, u64, [u8; 32])>,
    plan_bytes: Vec<u8>,
    dependency_directories: Box<[PathBuf]>,
    namespace: Option<Namespace>,
    reuse: Option<PathBuf>,
    sharing: Sharing,
    allocation: Allocation,
    graph_budget: Option<crate::node::GraphBudget>,
}

enum Namespace {
    Cold(search::Search, namespace::Snapshot),
    Replay(search::Search, Arc<namespace::Retained>),
}

/// Complete sidecars retained only after the Build postconditions held.
pub(crate) struct Capture {
    search: Option<search::Search>,
    namespace: Option<Arc<namespace::Retained>>,
    document: protocol::Document,
    /// Sealed replay decoded only the handshakes; `into_parts` decodes the
    /// complete document from the digest-checked sidecars.
    deferred: bool,
    invocations: Invocations,
    sidecars: Box<[(PathBuf, [u8; 32])]>,
    controls: Box<[(PathBuf, [u8; 32])]>,
    artifacts: Box<[(PathBuf, u64, [u8; 32])]>,
    /// The resolution graph owns the artifacts, so they are hashed as
    /// streams under its retained directories. The capture carries only
    /// this flag, so a background API rebuild can take it.
    owned: bool,
    sharing: Sharing,
    reuse: Option<PathBuf>,
    expansion: Expansion,
}

/// What a macro's expansion needs of the probe's build (#593, #1125): the
/// target, where the selected crates' own dependencies are, and each
/// selected crate's artifact by the aliases the program names it by, a
/// direct proc-macro dependency's library among them. It is no part of the
/// API ledger.
#[derive(Clone, Debug, Default)]
pub(crate) struct Expansion {
    pub(crate) selected_target: Box<str>,
    pub(crate) dependency_directories: Box<[PathBuf]>,
    /// Each alias, the artifact it names and that artifact's digest.
    pub(crate) externs: Box<[rawr_import_vocabulary::expand::Extern]>,
}

impl Expansion {
    fn of(
        selected_target: &str,
        directories: &[PathBuf],
        entries: &[Entry<Sealed>],
        macros: Box<[rawr_import_vocabulary::expand::Extern]>,
    ) -> Self {
        let externs = entries
            .iter()
            .flat_map(|entry| {
                let Root::Selected { aliases } = &entry.root;
                aliases.iter().map(|alias| {
                    (
                        alias.clone(),
                        entry.state.artifact.path.clone(),
                        entry.state.artifact.digest.clone(),
                    )
                })
            })
            .chain(macros)
            .collect();
        Self {
            selected_target: selected_target.into(),
            dependency_directories: directories.into(),
            externs,
        }
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Prepared;

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Sealed {
    artifact: Artifact,
    /// The artifacts of every crate the unit reaches through its
    /// dependencies, the crates whose traits and impls its API names
    /// whatever else is selected (#672), each with its package's version.
    closure: Box<[crate::input::Reached]>,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry<State> {
    package: Package,
    root: Root,
    unit_key: Box<str>,
    dependencies: Box<[Box<str>]>,
    target: Box<str>,
    target_kind: Box<str>,
    target_kinds: Box<[Box<str>]>,
    crate_types: Box<[Box<str>]>,
    crate_name: Box<str>,
    edition: Box<str>,
    profile: Box<str>,
    features: Box<[Box<str>]>,
    invocation_nonce: Box<str>,
    unit_correlation: Box<str>,
    #[serde(flatten)]
    state: State,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    crate_name: Box<str>,
    path: Box<str>,
    length: u64,
    digest: Box<str>,
    profile: Box<str>,
    fresh: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Package {
    cargo_id: Box<str>,
    name: Box<str>,
    version: Box<str>,
    source: Box<str>,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Root {
    Selected { aliases: Box<[Box<str>]> },
}

#[derive(Serialize)]
#[serde(deny_unknown_fields)]
struct Document<'a> {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    inventory: bool,
    schema: u32,
    protocol_schema: u32,
    canonical_items: usize,
    canonical_bytes: usize,
    compiler_commit: &'a str,
    host: &'a str,
    selected_target: &'a str,
    entries: &'a [Entry<Sealed>],
    dependency_directories: &'a [Box<str>],
    /// Paths through wholesale crate re-exports to extract. Omitted
    /// when empty so every undemanded plan keeps its exact bytes.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    demand: &'a [cargo::DemandPath],
    /// Whether the plan is narrowed to some of its crates, whose probe
    /// retires no other crate's table. Omitted for a whole plan.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    narrowed: bool,
}

impl Plan {
    pub(crate) fn inventory(mut self, inventory: bool) -> Self {
        self.inventory = inventory;
        self
    }
    pub(crate) fn prepare(
        harness_root: &Path,
        graph: &unit::BuildGraph,
        proof: &toolchain::Proof,
        selected_target: &str,
        limits: &cargo::Limits,
    ) -> Result<Self> {
        let units = graph.extraction();
        let mut allocation = Allocation::new(limits);
        let run_nonce = run_nonce(
            graph.digest(),
            proof.rustc_commit(),
            selected_target,
            &mut allocation,
        )?;
        let extraction_root = join_path(harness_root, Path::new(DIRECTORY), &mut allocation)?;
        let root = join_path(
            &extraction_root,
            Path::new(ACTIVE_DIRECTORY),
            &mut allocation,
        )?;
        let protocol_directory = join_path(&root, Path::new(PROTOCOL_DIRECTORY), &mut allocation)?;
        let probe_source = join_path(&root, Path::new(PROBE_SOURCE_FILE), &mut allocation)?;
        let target_directory =
            join_path(harness_root, Path::new(TARGET_DIRECTORY), &mut allocation)?;
        fresh_directory(&root, "active extraction directory")?;
        create_directory(&protocol_directory, "extraction protocol directory")?;
        fresh_directory(&target_directory, "authoritative Build target directory")?;
        let root = canonical_under(
            harness_root,
            &root,
            "extraction run directory",
            &mut allocation,
        )?;
        let protocol_directory = canonical_under(
            &root,
            &protocol_directory,
            "extraction protocol directory",
            &mut allocation,
        )?;
        publish(&probe_source, PROBE_SOURCE, &mut allocation)?;
        let probe_source = canonical_under(
            &root,
            &probe_source,
            "metadata probe source",
            &mut allocation,
        )?;
        let target_directory = canonical_under(
            harness_root,
            &target_directory,
            "authoritative Build target directory",
            &mut allocation,
        )?;

        let entries = prepare_entries(units, &run_nonce, &mut allocation)?;
        let plan_file = join_path(&root, Path::new(PLAN_FILE), &mut allocation)?;
        let artifact_directory = allocation.clone_path(&target_directory)?;
        Ok(Self {
            inventory: false,
            protocol_directory,
            target_directory,
            artifact_directory,
            plan_file,
            probe_source,
            compiler_commit: allocation.owned(proof.rustc_commit())?,
            host: allocation.owned(proof.host())?,
            selected_target: allocation.owned(selected_target)?,
            entries: entries.into_boxed_slice(),
            demand: Box::default(),
            reuse: None,
            sharing: Sharing::default(),
            allocation,
            owned: false,
            narrowed: false,
        })
    }

    /// Prepare controls in the directories of an unsealed resolution attempt.
    pub(crate) fn prepare_in(
        layout: &resolution::layout::Layout,
        graph: &unit::BuildGraph,
        proof: &toolchain::Proof,
        selected_target: &str,
        limits: &cargo::Limits,
    ) -> Result<Self> {
        Self::from_layout(layout.paths(), graph, proof, selected_target, limits, true).map(
            |mut plan| {
                plan.owned = true;
                plan
            },
        )
    }

    /// Reconstruct the fixed expected plan and validate its existing controls and
    /// outputs without publishing files or launching the metadata Probe.
    #[allow(
        clippy::too_many_arguments,
        reason = "replay joins the existing fixed owner observations"
    )]
    #[cfg(test)]
    pub(crate) fn replay_in(
        layout: &resolution::layout::Paths,
        graph: &unit::BuildGraph,
        proof: &toolchain::Proof,
        selected_target: &str,
        build: &crate::input::build::Build,
        metadata: &unit::Metadata,
        limits: &cargo::Limits,
        graph_budget: &crate::node::GraphBudget,
    ) -> Result<Capture> {
        Self::replay_with_namespace(
            layout,
            graph,
            proof,
            selected_target,
            build,
            metadata,
            limits,
            graph_budget,
            None,
            None,
            &[],
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "replay binds original owner evidence"
    )]
    pub(crate) fn replay_with_namespace(
        layout: &resolution::layout::Paths,
        graph: &unit::BuildGraph,
        proof: &toolchain::Proof,
        selected_target: &str,
        build: &crate::input::build::Build,
        metadata: &unit::Metadata,
        limits: &cargo::Limits,
        graph_budget: &crate::node::GraphBudget,
        namespace: Option<Arc<namespace::Retained>>,
        inventory: Option<resolution::bundle::Inventory<'_>>,
        demand: &[cargo::DemandPath],
    ) -> Result<Capture> {
        let mut plan = Self::from_layout(layout, graph, proof, selected_target, limits, false)?
            .demand(demand)?;
        plan.owned = true;
        let mut probe = plan.bind(build, graph, limits, Some(graph_budget))?;
        if let Some(retained) = namespace {
            let (search, roots, explicit) = probe.namespace_inputs(proof.native_paths().1)?;
            if retained.roots != roots || retained.explicit != explicit {
                return Err(extraction(
                    "compiler-namespace",
                    "retained compiler search inputs differ",
                ));
            }
            // The shared decoded namespace is never rewritten here; a frozen
            // bundle root's permission transition is interpreted where the
            // inventory revalidates it, under that replay's own origin.
            probe.namespace = Some(Namespace::Replay(search, retained));
        }
        probe.validate_retained_with_inventory(
            build,
            graph,
            metadata,
            limits,
            inventory.map(|inventory| (layout.root(), inventory)),
        )
    }

    fn from_layout(
        layout: &resolution::layout::Paths,
        graph: &unit::BuildGraph,
        proof: &toolchain::Proof,
        selected_target: &str,
        limits: &cargo::Limits,
        publish_source: bool,
    ) -> Result<Self> {
        let units = graph.extraction();
        let mut allocation = Allocation::new(limits);
        let run_nonce = run_nonce(
            graph.digest(),
            proof.rustc_commit(),
            selected_target,
            &mut allocation,
        )?;
        let extraction = layout.extraction();
        let root = canonical_directory_under(
            layout.root(),
            extraction.root(),
            "extraction run directory",
            &mut allocation,
        )?;
        let protocol_directory = canonical_directory_under(
            &root,
            extraction.protocol(),
            "extraction protocol directory",
            &mut allocation,
        )?;
        let target_directory = canonical_directory_under(
            layout.root(),
            layout.final_form().target(),
            "authoritative Build target directory",
            &mut allocation,
        )?;
        // Pinned Cargo Layout keeps dependency artifacts below build_root even
        // when its command target directory names a separate final-output root.
        let artifact_directory = canonical_directory_under(
            layout.root(),
            layout.final_form().build(),
            "authoritative Build artifact directory",
            &mut allocation,
        )?;
        // Layout owns these fixed names. Validate its existing parent directories
        // before publishing, and leave every other output in the attempt intact.
        if publish_source {
            publish(extraction.source(), PROBE_SOURCE, &mut allocation)?;
        }
        let probe_source = canonical_under(
            &root,
            extraction.source(),
            "metadata probe source",
            &mut allocation,
        )?;
        if !publish_source && probe_source.as_os_str() != extraction.source().as_os_str() {
            return Err(Error::Path {
                field: "metadata probe source",
                path: probe_source,
                reason: "was moved or replaced during the build".into(),
            });
        }
        let entries = prepare_entries(units, &run_nonce, &mut allocation)?;
        let plan_file = allocation.clone_path(extraction.plan())?;
        Ok(Self {
            inventory: false,
            protocol_directory,
            target_directory,
            artifact_directory,
            plan_file,
            probe_source,
            compiler_commit: allocation.owned(proof.rustc_commit())?,
            host: allocation.owned(proof.host())?,
            selected_target: allocation.owned(selected_target)?,
            entries: entries.into_boxed_slice(),
            demand: Box::default(),
            reuse: None,
            sharing: Sharing::default(),
            allocation,
            owned: false,
            narrowed: false,
        })
    }

    /// Extract the items these paths name through wholesale crate
    /// re-exports of the planned units.
    pub(crate) fn demand(mut self, demand: &[cargo::DemandPath]) -> Result<Self> {
        let mut retained = Vec::new();
        self.allocation.reserve(&mut retained, demand.len())?;
        for demanded in demand {
            retained.push(cargo::DemandPath {
                path: clone_strings(&demanded.path, &mut self.allocation)?,
                level: demanded.level,
            });
        }
        self.demand = retained.into_boxed_slice();
        Ok(self)
    }

    /// This plan with only the selected crates `correlations` names, by unit
    /// correlation: the probe extracts them alone, and every crate keeps
    /// its shared key, so the tables of the others stay staged (D1153.1).
    pub(crate) fn narrow(&mut self, correlations: &[Box<str>]) {
        let mut entries = std::mem::take(&mut self.entries).into_vec();
        let all = entries.len();
        entries.retain(|entry| correlations.contains(&entry.unit_correlation));
        self.narrowed |= entries.len() < all;
        self.entries = entries.into_boxed_slice();
    }

    /// Let the driver keep and reuse unchanged crates' extraction
    /// bodies in `directory`, created here.
    pub(crate) fn reuse(mut self, directory: &Path) -> Result<Self> {
        fs::create_dir_all(directory).map_err(|source| Error::Io {
            operation: "create extraction reuse directory",
            path: directory.to_path_buf(),
            source,
        })?;
        self.reuse = Some(self.allocation.clone_path(directory)?);
        Ok(self)
    }

    /// Share these selected crates' tables per machine: their keys, by
    /// unit key, and the home's bindings directory. `local_closures` are
    /// the resolution's registry and git packages that reach a path one.
    pub(crate) fn share(
        mut self,
        keys: BTreeMap<Box<str>, crate::extract::shared::Shared>,
        local_closures: Box<[Box<str>]>,
        bindings: PathBuf,
        local: PathBuf,
        staged: PathBuf,
    ) -> Self {
        self.sharing.local_closures = local_closures;
        self.sharing.local = Some(local);
        self.sharing.staged = Some(staged);
        for entry in self.entries.iter() {
            if let Some(shared) = keys.get(&entry.unit_key) {
                self.sharing
                    .keys
                    .insert(entry.unit_correlation.clone(), shared.clone());
            }
        }
        self.sharing.bindings = Some(bindings);
        self
    }

    /// The sidecar document shared bindings give, as the probe would write
    /// it: each selected crate's handshake around the body its table
    /// replays for this plan's demand, and the external crates the tables
    /// name, bound through this project's unit `graph`. A table `tables`
    /// holds a replay of for the same demand is not read; each one read is
    /// kept there, even when another crate's is not. No document when a
    /// selected crate is not shared, its entry is not in the home, its
    /// inputs changed, or its table lacks a unit the demand needs: the
    /// probe extracts then. When some crate's inputs changed and another's
    /// hold, [`Unreplayed::Edited`] names the changed crates and every
    /// crate a narrowed probe extracts; when the only crates that don't
    /// replay are some that have no table, [`Unreplayed::Missing`] names
    /// them. Either way every other crate's replay is kept in `tables`.
    ///
    /// The document is written where `staged` says a fragment at a time,
    /// never held whole: a large workspace's is over a gigabyte. Its
    /// handshakes are written beside it. Once it is written,
    /// `tables` keeps the replays only for an owner that keeps them for its
    /// next round (`keeping`); else each replay's body goes once its
    /// fragment is written.
    pub(crate) fn shared_document(
        &self,
        graph: &unit::BuildGraph,
        metadata: &unit::Metadata,
        current: &crate::input::bindings::Current,
        tables: &mut replayed::Tables,
        staged: &document::Staged,
        keeping: replayed::Keeping,
    ) -> std::result::Result<SharedDocument, Unreplayed> {
        if self.entries.is_empty()
            || self.sharing.keys.len() != self.entries.len()
            || self.sharing.bindings.is_none()
        {
            return Err(Unreplayed::Unanswered);
        }
        // Every crate's inputs are checked before any table is read. A crate
        // whose inputs changed, as an edited workspace member and each member
        // whose closure reaches it, is probed with those that have no table,
        // while every other crate replays (#1794).
        let entries = self.entries.iter().collect::<Vec<_>>();
        // Each worker observes a file many crates' inputs share once.
        let (checked, _) = rawr_import_model::parallel::try_map_with_on(
            rawr_import_model::parallel::workers(),
            &entries,
            crate::input::bindings::Observed::default,
            |observed, entry| Ok::<_, ()>(self.check_shared(entry, current, observed, None)),
        );
        let checked = checked.map_err(|()| Unreplayed::Unanswered)?;
        let changed = checked
            .iter()
            .zip(&self.entries)
            .filter(|(checked, _)| matches!(checked, Checked::Changed))
            .map(|(_, entry)| entry.crate_name.clone())
            .collect::<Box<[_]>>();
        let mut held = Vec::with_capacity(checked.len());
        let mut missing = Vec::new();
        for (index, checked) in checked.into_iter().enumerate() {
            match checked {
                Checked::Held(checked) => held.push((index, checked)),
                Checked::Changed | Checked::Missing => {
                    missing.push(self.entries[index].unit_correlation.clone());
                }
            }
        }
        // A probe of every crate is the ordinary one.
        if held.is_empty() {
            return Err(if changed.is_empty() {
                Unreplayed::Unanswered
            } else {
                Unreplayed::Changed(changed)
            });
        }
        // Each crate's table replays on its own, across the cores; what binds
        // them together is folded in the entries' order below.
        let artifacts = graph
            .artifacts()
            .iter()
            .map(|output| (output.semantic_key(), output))
            .collect::<BTreeMap<_, _>>();
        let kept: &replayed::Tables = tables;
        let mut replayed = rawr_import_model::parallel::map(&held, |(index, held)| {
            Some(self.replay_shared(*index, held, &artifacts, metadata, kept))
        })
        .ok_or(Unreplayed::Unanswered)?;
        // A probe grows a table beside the settled one it read, and stages
        // the grown copy: the settled one keeps what it held until the
        // start settles. A crate whose settled table lacks a unit replays
        // from the staged one when its inputs hold too (#2776).
        let mut observed = crate::input::bindings::Observed::default();
        for ((index, held), replay) in held.iter_mut().zip(&mut replayed) {
            if replay.0.is_some() {
                continue;
            }
            let Checked::Held(staged) = self.check_shared(
                held.entry,
                current,
                &mut observed,
                Some(held.bindings.as_path()),
            ) else {
                continue;
            };
            let again = self.replay_shared(*index, &staged, &artifacts, metadata, kept);
            if again.0.is_some() {
                *held = staged;
                *replay = again;
            }
        }
        // A table replayed is kept even when another crate's is not: the
        // probe run again grows only the tables that lack a unit.
        for ((_, held), (replay, fresh)) in held.iter().zip(&replayed) {
            if let Some(replay) = replay
                && *fresh == Fresh::Read
            {
                tables.keep(&held.shared.key, Arc::clone(&replay.table));
            }
        }
        if replayed.iter().any(|(replay, _)| replay.is_none()) {
            if crate::progress::verbose() {
                let unanswered = held
                    .iter()
                    .zip(&replayed)
                    .filter(|(_, (replay, _))| replay.is_none())
                    .map(|((index, _), _)| &*self.entries[*index].crate_name)
                    .collect::<Vec<_>>();
                crate::progress::say(&format!(
                    "rawr-import: the tables of {} don't replay this demand",
                    unanswered.join(", ")
                ));
            }
            // Each crate whose table answers is kept in `tables`; only the
            // others are probed again, with any that have no table.
            missing.extend(
                held.iter()
                    .zip(&replayed)
                    .filter(|(_, (replay, _))| replay.is_none())
                    .map(|((index, _), _)| self.entries[*index].unit_correlation.clone()),
            );
            let narrowed = missing.into_boxed_slice();
            return Err(if changed.is_empty() {
                Unreplayed::Lacking(narrowed)
            } else {
                Unreplayed::Edited { changed, narrowed }
            });
        }
        tables.retain(&self.shared_keys());
        if !missing.is_empty() {
            let narrowed = missing.into_boxed_slice();
            return Err(if changed.is_empty() {
                Unreplayed::Missing(narrowed)
            } else {
                Unreplayed::Edited { changed, narrowed }
            });
        }
        // No round after this one reads the replays, unless an owner keeps
        // them: each body goes once its fragment is written.
        if keeping == replayed::Keeping::Round {
            tables.retain(&[]);
        }
        let unwritten = |_| {
            let _ = fs::remove_file(&staged.document);
            let _ = fs::remove_file(&staged.handshakes);
            Unreplayed::Unanswered
        };
        let mut writer = document::Writer::create(staged).map_err(|_| unwritten(()))?;
        let mut external = BTreeMap::new();
        let mut settled = Vec::new();
        let mut identity = Sha256::new();
        let mut generations = Vec::new();
        let mut witnesses = Vec::new();
        let mut leases = Vec::new();
        for ((_, held), (replayed, _)) in held.into_iter().zip(replayed) {
            let replayed = replayed.ok_or(()).map_err(unwritten)?;
            // The first crate that names an external crate binds it, as
            // each later one would through the same unit graph.
            for (crate_id, binding) in replayed.externals {
                if external.contains_key(&crate_id) {
                    continue;
                }
                external.insert(crate_id, binding.ok_or(()).map_err(unwritten)?);
            }
            identity.update(&replayed.identity);
            writer
                .fragment(&replayed.handshake, replayed.table.body())
                .map_err(|_| unwritten(()))?;
            let Held {
                shared,
                bindings,
                opened,
                inputs,
                filesystem,
                ..
            } = *held;
            settled.push(crate::bindings::Settled::Read {
                shared: (self.sharing.staged.as_ref() == Some(bindings))
                    .then(|| self.sharing.directory(shared).cloned())
                    .flatten(),
                directory: bindings.clone(),
                key: shared.key.to_string(),
                crate_name: opened.meta.crate_name.clone(),
                scripts: opened.meta.scripts.clone(),
                inputs,
            });
            witnesses.push(filesystem);
            generations.push((shared.key.to_string(), opened.generation().to_owned()));
            leases.push(opened);
        }
        let document = writer.finish().map_err(|_| unwritten(()))?;
        drop(leases);
        Ok(SharedDocument {
            document,
            external: external.into_values().collect(),
            settled,
            generations,
            witnesses,
            identity: identity.finalize().into(),
        })
    }

    /// The selected crate `entry`'s shared entry whose recorded inputs
    /// hold: the settled one, or one this project extracted and has not
    /// settled yet. Inputs are a path crate's files, as a git crate's
    /// declared ones (#398). A settled entry whose inputs don't hold leaves
    /// the staged one this project made under its own (#1754). Only the
    /// entries' metadata is read, and their tables' files looked at: one
    /// whose table is gone, or is not the copy it names, holds nothing.
    /// With `past`, only the entries after the one in that directory are
    /// looked at: the staged one, after a settled one whose table lacks a
    /// unit.
    fn check_shared<'plan>(
        &'plan self,
        entry: &'plan Entry<Prepared>,
        current: &crate::input::bindings::Current,
        observed: &mut crate::input::bindings::Observed,
        past: Option<&Path>,
    ) -> Checked<'plan> {
        let Some(shared) = self.sharing.keys.get(&entry.unit_correlation) else {
            return Checked::Missing;
        };
        let mut recorded = false;
        let mut unread = false;
        let locations = [self.sharing.directory(shared), self.sharing.staged.as_ref()];
        let mut locations = locations.into_iter().flatten();
        if let Some(past) = past {
            locations.find(|bindings| *bindings == past);
        }
        for bindings in locations {
            let Some(opened) = crate::bindings::open(bindings, &shared.key) else {
                continue;
            };
            let Some(inputs) = &opened.meta.inputs else {
                continue;
            };
            recorded = true;
            let Some(validated) = inputs.validate_observed(current, observed) else {
                continue;
            };
            let Some(identity) = validated.identity() else {
                continue;
            };
            let Some(stamp) = opened.stamp() else {
                unread = true;
                continue;
            };
            let inputs = validated.inputs().clone();
            let filesystem = validated.into_filesystem();
            return Checked::Held(Box::new(Held {
                entry,
                shared,
                bindings,
                opened,
                stamp,
                identity,
                inputs,
                filesystem,
            }));
        }
        if recorded && !unread {
            Checked::Changed
        } else {
            Checked::Missing
        }
    }

    /// The selected crate `held` checked, at `index`, replayed from its
    /// shared table for this plan's demand: its sidecar fragment, the
    /// external crates it names, and what the replayed API is a function
    /// of. Its table is read only when `kept` has no replay of the same
    /// table for the same demand. `None` when its table lacks a unit the
    /// demand needs, or could not be read.
    fn replay_shared<'plan>(
        &'plan self,
        index: usize,
        held: &Held<'plan>,
        artifacts: &BTreeMap<&str, &unit::Output>,
        metadata: &unit::Metadata,
        kept: &replayed::Tables,
    ) -> (Option<SharedReplay>, Fresh) {
        let entry = held.entry;
        let Root::Selected { aliases } = &entry.root;
        let aliases = aliases.iter().map(ToString::to_string).collect::<Vec<_>>();
        let demand = self
            .demand
            .iter()
            .filter(|demanded| {
                demanded
                    .path
                    .first()
                    .is_some_and(|first| aliases.iter().any(|alias| **alias == **first))
            })
            .map(|demanded| engine::Demanded {
                path: demanded.path.iter().map(ToString::to_string).collect(),
                level: match demanded.level {
                    rawr_import_model::crate_demand::Level::Headers => engine::Level::Headers,
                    rawr_import_model::crate_demand::Level::Selected => engine::Level::Selected,
                },
            })
            .collect::<Vec<_>>();
        let seed = engine::Seed::of(&self.demand, &demand);
        let question = replayed::Question::new(
            held.bindings,
            held.stamp.clone(),
            &entry.unit_key,
            &aliases,
            seed,
        );
        let (table, fresh) = match kept.answer(&held.shared.key, &question) {
            Some(table) => (Some(table), Fresh::Kept),
            None => (
                self.replay_table(held, question, aliases.clone(), seed)
                    .map(Arc::new),
                Fresh::Read,
            ),
        };
        let replay = table
            .and_then(|table| self.bind_shared(index, held, table, artifacts, metadata, aliases));
        (replay, fresh)
    }

    /// Read `held`'s table and replay it for `seed`, from the units of its
    /// crate's own unit, as the driver records them.
    fn replay_table(
        &self,
        held: &Held<'_>,
        question: replayed::Question,
        aliases: Vec<String>,
        seed: engine::Seed<'_>,
    ) -> Option<replayed::Table> {
        let (bytes, digest) = held.opened.table()?;
        let table = crate::extract::sidecar::read::<engine::Table>(&bytes).ok()?;
        if table.schema != engine::TABLE_SCHEMA {
            return None;
        }
        let root = table.root.clone();
        let memo = engine::Memo::from_table(table)?;
        let extracted = engine::Engine::new(
            &mut engine::Replay(&memo),
            root,
            aliases,
            engine::session_key([held.entry.unit_key.as_ref()]),
        )
        .run(seed)
        .ok()?;
        let body = extracted.body().ok()?;
        Some(replayed::Table::new(
            question,
            &bytes,
            digest,
            body,
            extracted.crates.into_iter().collect(),
        ))
    }

    /// `held`'s crate, at `index`, as its replayed `table` binds it into
    /// this plan's document: its handshake around the replayed body, and
    /// each external crate it names as this build's units bind it.
    fn bind_shared<'plan>(
        &'plan self,
        index: usize,
        held: &Held<'plan>,
        table: Arc<replayed::Table>,
        artifacts: &BTreeMap<&str, &unit::Output>,
        metadata: &unit::Metadata,
        aliases: Vec<String>,
    ) -> Option<SharedReplay> {
        let entry = held.entry;
        let shared = held.shared;
        let entry_root = held.bindings.join(shared.key.as_ref());
        let artifact = held.opened.path().to_str()?.to_owned();
        let profile = artifacts
            .get(entry.unit_key.as_ref())
            .and_then(|output| std::str::from_utf8(output.artifact_profile().as_bytes()).ok())?
            .to_owned();
        let meta = &held.opened.meta;
        let path_of = |crate_name: &str, stable_crate_id: &str| {
            if crate_name == meta.crate_name && stable_crate_id == meta.stable_crate_id {
                artifact.clone()
            } else {
                entry_root
                    .join(format!("{crate_name}-{stable_crate_id}.rmeta"))
                    .to_string_lossy()
                    .into_owned()
            }
        };
        let mut sysroot = Vec::new();
        let mut externals = Vec::new();
        for krate in table.crates() {
            if krate.sysroot {
                sysroot.push(serde_json::json!({
                    "compiler_commit": self.compiler_commit.as_ref(),
                    "selected_target": self.selected_target.as_ref(),
                    "crate_name": krate.crate_name,
                    "stable_crate_id": krate.stable_crate_id,
                }));
            } else {
                externals.push((krate.crate_name.clone(), krate.stable_crate_id.clone()));
            }
        }
        let mut loaded = externals.clone();
        if !loaded
            .iter()
            .any(|(name, id)| *name == meta.crate_name && *id == meta.stable_crate_id)
        {
            loaded.push((meta.crate_name.clone(), meta.stable_crate_id.clone()));
        }
        loaded.sort_unstable();
        let render = |crates: &[(String, String)]| {
            crates
                .iter()
                .map(|(name, id)| {
                    serde_json::json!({
                        "crate_name": name,
                        "stable_crate_id": id,
                        "artifacts": [path_of(name, id)],
                    })
                })
                .collect::<Vec<_>>()
        };
        // Each external crate as this crate binds it; one an earlier crate
        // binds already needs no record here.
        let bound = externals
            .iter()
            .map(|(name, id)| {
                let binding = meta
                    .externals
                    .iter()
                    .find(|recorded| {
                        recorded.crate_name == *name && recorded.stable_crate_id == *id
                    })
                    .and_then(|recorded| {
                        let authority = match &recorded.unit_key {
                            Some(unit_key) => {
                                let output = artifacts.get(unit_key.as_str())?;
                                Some(crate::input::ArtifactAuthority {
                                    semantic_key: output.semantic_key().into(),
                                    package_id: output.package_id().into(),
                                    target: output.target().to_path_buf(),
                                    target_kinds: output.target_kinds().into(),
                                    crate_types: output.crate_types().into(),
                                    crate_name: output.crate_name().into(),
                                    features: output.features().into(),
                                })
                            }
                            None => None,
                        };
                        let package = authority
                            .as_ref()
                            .and_then(|authority| metadata.package_identity(&authority.package_id))
                            .map(|(name, version, source)| {
                                (name.into(), version.into(), source.into())
                            });
                        Some(ExternalBinding {
                            crate_name: name.as_str().into(),
                            stable_crate_id: id.as_str().into(),
                            artifacts: Box::from([path_of(name, id).into_boxed_str()]),
                            authority,
                            package,
                        })
                    });
                ((name.clone(), id.clone()), binding)
            })
            .collect::<Vec<_>>();
        let handshake = serde_json::json!({
            "schema": protocol::SCHEMA,
            "package": {
                "cargo_id": entry.package.cargo_id.as_ref(),
                "name": entry.package.name.as_ref(),
                "version": entry.package.version.as_ref(),
                "source": entry.package.source.as_ref(),
            },
            "root": { "kind": "selected", "aliases": aliases },
            "target": entry.target.as_ref(),
            "target_kind": entry.target_kind.as_ref(),
            "target_kinds": entry.target_kinds,
            "crate_types": entry.crate_types,
            "crate_name": entry.crate_name.as_ref(),
            "edition": entry.edition.as_ref(),
            "profile": entry.profile.as_ref(),
            "compilation": "target",
            "host": self.host.as_ref(),
            "selected_target": self.selected_target.as_ref(),
            "features": entry.features,
            "probe_arguments_digest": engine::hex(&Sha256::digest(b"rawr.bindings.shared")),
            "compiler_commit": self.compiler_commit.as_ref(),
            "invocation_nonce": entry.invocation_nonce.as_ref(),
            "unit_correlation": entry.unit_correlation.as_ref(),
            "unit_key": entry.unit_key.as_ref(),
            "dependencies": entry.dependencies,
            "artifact": {
                "path": artifact,
                "length": table.length(),
                "digest": table.digest(),
                "profile": profile,
                "fresh": true,
                "crate_hash": meta.crate_hash,
                "stable_crate_id": meta.stable_crate_id,
                "probe_alias": format!("rawr_selected_{index}"),
            },
            "sysroot": sysroot,
            "loaded_crates": render(&loaded),
            "external_crates": render(&externals),
        });
        // The body is an object, whose opening brace the handshake's key
        // takes the place of in the document.
        if table.body().first() != Some(&b'{') {
            return None;
        }
        let handshake = serde_json::to_vec(&handshake).ok()?;
        let mut identity = shared.key.as_bytes().to_vec();
        identity.extend(held.identity);
        identity.extend(meta.scripts_identity()?);
        identity.extend(table.digest().as_bytes());
        identity.extend(table.body_digest());
        Some(SharedReplay {
            handshake,
            externals: bound,
            identity,
            table,
        })
    }

    pub(crate) fn target_directory(&self) -> &Path {
        &self.target_directory
    }

    pub(crate) fn protocol_directory(&self) -> &Path {
        &self.protocol_directory
    }

    /// What a crate macro's expansion runs against in `build`, this plan's
    /// own build: its selected crates' artifacts bound as the probe binds
    /// them, with no probe run.
    pub(crate) fn expansion(
        self,
        build: &crate::input::build::Build,
        graph: &unit::BuildGraph,
        metadata: &unit::Metadata,
        limits: &cargo::Limits,
        budget: &crate::node::GraphBudget,
    ) -> Result<Expansion> {
        let probe = self.bind(build, graph, limits, Some(budget))?;
        Ok(Expansion::of(
            &probe.selected_target,
            &probe.dependency_directories,
            &probe.entries,
            build.macro_libraries(&metadata.declared_packages()),
        ))
    }

    /// The packages whose build scripts the closures of the crates this
    /// plan extracts run, by package id: their outputs decide the tables.
    pub(crate) fn script_packages(&self) -> std::collections::BTreeSet<&str> {
        self.entries
            .iter()
            .filter_map(|entry| self.sharing.keys.get(&entry.unit_correlation))
            .flat_map(|shared| shared.scripts.iter().map(AsRef::as_ref))
            .collect()
    }

    pub(crate) fn command_target(&mut self) -> Result<PathBuf> {
        Ok(self.allocation.clone_path(&self.target_directory)?)
    }

    /// Run the probe and capture its outputs. `budget` is the budget of the
    /// graph that owns the plan's directories (`prepare_in`), lent by the
    /// owner that runs the probe.
    pub(crate) fn seal(
        mut self,
        native: &impl crate::process::ProductionReplay,
        build: &crate::input::build::Build,
        graph: &unit::BuildGraph,
        metadata: &unit::Metadata,
        limits: &cargo::Limits,
        budget: Option<&crate::node::GraphBudget>,
    ) -> Result<Capture> {
        if let Some(reuse) = &self.reuse {
            seed(reuse, &mut self.sharing, &build.binding_scripts());
        }
        let mut probe = self.bind(build, graph, limits, budget)?;
        if let Some(reuse) = &probe.reuse
            && !probe.sharing.keys.is_empty()
        {
            probe.sharing.reprobe = Some(Reprobe::of(&probe.plan_bytes, reuse));
        }
        probe.run(native, limits)?.validate_outputs(
            build,
            graph,
            metadata,
            limits,
            native.evidence_session(),
        )
    }

    /// This plan's selected crates and their sharing, as a demand of the
    /// same build replays them (#1618): its demand, the tables `seed`
    /// named and the crates the probe loaded are left out.
    pub(crate) fn carry(&self, limits: &cargo::Limits) -> Self {
        Self {
            inventory: self.inventory,
            protocol_directory: self.protocol_directory.clone(),
            target_directory: self.target_directory.clone(),
            artifact_directory: self.artifact_directory.clone(),
            plan_file: self.plan_file.clone(),
            probe_source: self.probe_source.clone(),
            compiler_commit: self.compiler_commit.clone(),
            host: self.host.clone(),
            selected_target: self.selected_target.clone(),
            entries: self.entries.clone(),
            demand: Box::default(),
            reuse: self.reuse.clone(),
            sharing: Sharing {
                keys: self.sharing.keys.clone(),
                bindings: self.sharing.bindings.clone(),
                local: self.sharing.local.clone(),
                staged: self.sharing.staged.clone(),
                local_closures: self.sharing.local_closures.clone(),
                ..Sharing::default()
            },
            allocation: Allocation::new(limits),
            owned: false,
            narrowed: false,
        }
    }

    /// The staged keys of this plan's shared crates.
    pub(crate) fn shared_keys(&self) -> Vec<&str> {
        self.sharing
            .keys
            .values()
            .map(|shared| shared.key.as_ref())
            .collect()
    }

    /// The registry and git packages whose closure reaches a path package
    /// (`Sharing::local_closures`).
    pub(crate) fn local_closures(&self) -> &[Box<str>] {
        &self.sharing.local_closures
    }

    /// The probe holds `budget` only when the graph owns this plan, and an
    /// owned plan needs one.
    fn bind(
        mut self,
        build: &crate::input::build::Build,
        graph: &unit::BuildGraph,
        limits: &cargo::Limits,
        budget: Option<&crate::node::GraphBudget>,
    ) -> Result<Probe> {
        let graph_budget = match (self.owned, budget) {
            (false, _) => None,
            (true, Some(budget)) => Some(budget.clone()),
            (true, None) => {
                return Err(extraction("resolution-inventory", "original graph absent"));
            }
        };
        let mut selected = build
            .selected_artifacts(graph, &mut self.allocation)?
            .into_vec();
        // A plan narrowed to the crates with no table probes those alone
        // (D1153.1): the build's other selected crates are not its units.
        selected.retain(|artifact| {
            self.entries
                .iter()
                .any(|entry| entry.unit_key.as_ref() == artifact.semantic_key.as_ref())
        });
        if selected.len() != self.entries.len() {
            return Err(extraction(
                "selected-artifact-cardinality",
                "Cargo artifacts do not cover every planned semantic unit",
            ));
        }
        let mut artifacts = Vec::new();
        let mut allocation = self.allocation;
        let prepared_entries = std::mem::take(&mut self.entries);
        let mut entries = Vec::new();
        allocation.reserve(&mut entries, prepared_entries.len())?;
        for entry in prepared_entries.into_vec() {
            let mut matches = selected
                .iter()
                .filter(|artifact| artifact.semantic_key.as_ref() == entry.unit_key.as_ref());
            let selected = matches
                .next()
                .ok_or_else(|| extraction("missing-selected-artifact", entry.unit_key.as_ref()))?;
            if matches.next().is_some() {
                return Err(extraction(
                    "ambiguous-selected-artifact",
                    entry.unit_key.as_ref(),
                ));
            }
            if selected.package_id != entry.package.cargo_id
                || selected.target != Path::new(entry.target.as_ref())
                || selected.target_kinds != entry.target_kinds
                || selected.crate_types != entry.crate_types
                || selected.crate_name != entry.crate_name
                || selected.features != entry.features
            {
                return Err(extraction(
                    "selected-artifact-unit-mismatch",
                    entry.unit_key.as_ref(),
                ));
            }
            let path = canonical_under(
                &self.artifact_directory,
                &selected.rmeta,
                "selected rmeta artifact",
                &mut allocation,
            )?;
            let profile = std::str::from_utf8(selected.profile.as_bytes())
                .map_err(|error| extraction("selected-artifact-profile", &error.to_string()))?;
            let digest = allocation.hex(selected.digest)?;
            let artifact = Artifact {
                crate_name: allocation.owned(&selected.crate_name)?,
                path: allocation.owned(path_string(&path, "selected rmeta artifact")?)?,
                length: selected.length,
                digest,
                profile: allocation.owned(profile)?,
                fresh: selected.fresh,
            };
            insert_artifact(
                &mut artifacts,
                path,
                selected.length,
                selected.digest,
                &mut allocation,
            )?;
            let closure = build.closure_artifacts(graph, &entry.unit_key, &mut allocation)?;
            entries.push(entry.seal(artifact, closure));
        }
        artifacts.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let probe_directories = build.probe_directories(graph, &mut allocation)?;
        let mut dependency_directories = Vec::new();
        allocation.reserve(&mut dependency_directories, probe_directories.len())?;
        for directory in &probe_directories {
            dependency_directories
                .push(allocation.owned(path_string(directory, "probe artifact directory")?)?);
        }
        dependency_directories.sort_unstable();
        dependency_directories.dedup();
        let document = Document {
            inventory: self.inventory,
            schema: PLAN_SCHEMA,
            protocol_schema: protocol::SCHEMA,
            canonical_items: limits.canonical_items,
            canonical_bytes: limits.canonical_bytes,
            compiler_commit: &self.compiler_commit,
            host: &self.host,
            selected_target: &self.selected_target,
            entries: &entries,
            dependency_directories: &dependency_directories,
            demand: &self.demand,
            narrowed: self.narrowed,
        };
        let mut measured = CountedBytes { bytes: 0 };
        serde_json::to_writer(&mut measured, &document).map_err(|error| Error::Extraction {
            code: "probe-plan-encoding",
            reason: error.to_string().into_boxed_str(),
        })?;
        allocation.items(1)?;
        allocation.bytes(measured.bytes)?;
        let mut plan_bytes = Vec::new();
        plan_bytes
            .try_reserve_exact(measured.bytes)
            .map_err(|error| Error::Allocation {
                operation: "probe plan allocation",
                source: error,
            })?;
        serde_json::to_writer(&mut plan_bytes, &document).map_err(|error| Error::Extraction {
            code: "probe-plan-encoding",
            reason: error.to_string().into_boxed_str(),
        })?;
        if plan_bytes.len() != measured.bytes {
            return Err(extraction(
                "probe-plan-measurement",
                "probe plan changed between measurement and encoding",
            ));
        }
        Ok(Probe {
            protocol_directory: self.protocol_directory,
            artifact_directory: self.artifact_directory,
            target_directory: self.target_directory,
            plan_file: self.plan_file,
            probe_source: self.probe_source,
            compiler_commit: self.compiler_commit,
            host: self.host,
            selected_target: self.selected_target,
            entries,
            artifacts,
            plan_bytes,
            dependency_directories: probe_directories,
            namespace: None,
            reuse: self.reuse,
            sharing: self.sharing,
            allocation,
            graph_budget,
        })
    }
}

impl Probe {
    fn namespace_inputs(
        &mut self,
        rustc: &Path,
    ) -> Result<(search::Search, Vec<PathBuf>, Vec<PathBuf>)> {
        let search = search::Search::observe(
            rustc,
            &self.compiler_commit,
            &self.host,
            &self.selected_target,
            &mut self.allocation,
        )?;
        let mut roots = Vec::new();
        self.allocation
            .reserve(&mut roots, self.dependency_directories.len() + 1)?;
        for path in self
            .dependency_directories
            .iter()
            .chain(std::iter::once(&search.library))
        {
            roots.push(self.allocation.clone_path(path)?);
        }
        let mut explicit = Vec::new();
        self.allocation.reserve(&mut explicit, self.entries.len())?;
        for entry in &self.entries {
            let path = Path::new(entry.state.artifact.path.as_ref());
            explicit.push(self.allocation.clone_path(path)?);
        }

        Ok((search, roots, explicit))
    }

    fn run(
        mut self,
        native: &impl crate::process::ProductionReplay,
        limits: &cargo::Limits,
    ) -> Result<Self> {
        if self.graph_budget.is_some() {
            let (search, roots, explicit) = self.namespace_inputs(native.rustc())?;
            let graph = self
                .graph_budget
                .as_ref()
                .ok_or_else(|| extraction("compiler-namespace", "original graph absent"))?;
            let snapshot =
                namespace::Snapshot::capture(&roots, &explicit, &mut self.allocation, graph)?;
            self.namespace = Some(Namespace::Cold(search, snapshot));
        }
        let allocation = &mut self.allocation;
        publish(&self.plan_file, &self.plan_bytes, allocation)?;
        let mut arguments = Vec::new();
        allocation.reserve(&mut arguments, 6)?;
        allocation.bytes(
            "--probe"
                .len()
                .saturating_add(native.rustc().as_os_str().len())
                .saturating_add(self.plan_file.as_os_str().len())
                .saturating_add(self.protocol_directory.as_os_str().len())
                .saturating_add(self.probe_source.as_os_str().len()),
        )?;
        arguments.push("--probe".into());
        arguments.push(native.rustc().as_os_str().to_owned());
        arguments.push(self.plan_file.as_os_str().to_owned());
        arguments.push(self.protocol_directory.as_os_str().to_owned());
        arguments.push(self.probe_source.as_os_str().to_owned());
        if let Some(reuse) = &self.reuse {
            allocation.bytes(reuse.as_os_str().len())?;
            arguments.push(reuse.as_os_str().to_owned());
        }
        let command_directory = self
            .plan_file
            .parent()
            .ok_or_else(|| extraction("probe-plan-parent", "plan has no parent"))?;
        let command_directory = allocation.clone_path(command_directory)?;
        let environment = process::driver_library(native.rustc(), &[])
            .into_iter()
            .collect();
        let command = process::Command::probe(arguments, command_directory, environment)?;
        crate::progress::probed();
        let _ = native
            .run(&command, limits.process_limits())?
            .checked(Program::Driver)?;
        Ok(self)
    }

    #[cfg(test)]
    fn validate_retained(
        self,
        build: &crate::input::build::Build,
        graph: &unit::BuildGraph,
        metadata: &unit::Metadata,
        limits: &cargo::Limits,
    ) -> Result<Capture> {
        self.validate_retained_with_inventory(build, graph, metadata, limits, None)
    }

    fn validate_retained_with_inventory(
        mut self,
        build: &crate::input::build::Build,
        graph: &unit::BuildGraph,
        metadata: &unit::Metadata,
        limits: &cargo::Limits,
        inventory: Option<(&Path, resolution::bundle::Inventory<'_>)>,
    ) -> Result<Capture> {
        for (path, expected) in [
            (&self.plan_file, self.plan_bytes.as_slice()),
            (&self.probe_source, PROBE_SOURCE),
        ] {
            let bytes = read_bounded_accounted(path, &mut self.allocation)?;
            if let Some((root, inventory)) = &inventory {
                inventory
                    .require_bytes(
                        root,
                        path,
                        &bytes,
                        self.graph_budget.as_ref().ok_or_else(|| {
                            extraction("resolution-inventory", "original graph absent")
                        })?,
                    )
                    .map_err(|source| Error::Node {
                        operation: "authenticate probe control",
                        source: Box::new(source),
                    })?;
            }
            if bytes.as_ref() != expected {
                return Err(extraction(
                    "metadata-probe-control-drift",
                    &path.display().to_string(),
                ));
            }
        }
        let budget = self.graph_budget.clone();
        let mut capture = self.validate_outputs_with_inventory(
            build,
            graph,
            metadata,
            limits,
            None,
            inventory
                .as_ref()
                .map(|(root, inventory)| (*root, inventory)),
        )?;
        let inventory = match inventory {
            Some((root, inventory)) => {
                let budget = budget
                    .as_ref()
                    .ok_or_else(|| extraction("resolution-inventory", "original graph absent"))?;
                Some((root, inventory, budget))
            }
            None => None,
        };
        capture.revalidate_with_inventory(limits, inventory)?;
        Ok(capture)
    }

    fn validate_outputs(
        self,
        build: &crate::input::build::Build,
        graph: &unit::BuildGraph,
        metadata: &unit::Metadata,
        limits: &cargo::Limits,
        evidence: Option<&rawr_import_model::classify::instrumentation::EvidenceSession>,
    ) -> Result<Capture> {
        self.validate_outputs_with_inventory(build, graph, metadata, limits, evidence, None)
    }

    fn validate_outputs_with_inventory(
        mut self,
        build: &crate::input::build::Build,
        graph: &unit::BuildGraph,
        metadata: &unit::Metadata,
        limits: &cargo::Limits,
        evidence: Option<&rawr_import_model::classify::instrumentation::EvidenceSession>,
        inventory: Option<(&Path, &resolution::bundle::Inventory<'_>)>,
    ) -> Result<Capture> {
        let expansion = Expansion::of(
            &self.selected_target,
            &self.dependency_directories,
            &self.entries,
            build.macro_libraries(&metadata.declared_packages()),
        );
        let mut allocation = self.allocation;
        let entries = self.entries;
        let mut artifacts = self.artifacts;
        let plan_bytes = self.plan_bytes;
        let mut names = BTreeSet::new();
        let directory = fs::read_dir(&self.protocol_directory).map_err(|source| Error::Io {
            operation: "inspect extraction protocol directory",
            path: self.protocol_directory.clone(),
            source,
        })?;
        for (index, item) in directory.enumerate() {
            limited(
                "extraction protocol files",
                entries.len().saturating_add(1),
                index.saturating_add(1),
            )?;
            let item = item.map_err(|source| Error::Io {
                operation: "inspect extraction protocol entry",
                path: self.protocol_directory.clone(),
                source,
            })?;
            let path = directory_entry_path(&item, &mut allocation)?;
            let metadata = fs::symlink_metadata(&path).map_err(|source| Error::Io {
                operation: "inspect extraction protocol file",
                path: path.clone(),
                source,
            })?;
            if !metadata.is_file() || metadata.file_type().is_symlink() {
                return Err(Error::Path {
                    field: "extraction protocol file",
                    path,
                    reason: "is not a file, or is a symlink".into(),
                });
            }
            let name = path
                .file_name()
                .and_then(|value| value.to_str())
                .ok_or_else(|| Error::Extraction {
                    code: "invalid-sidecar-name",
                    reason: "sidecar filename is not UTF-8".into(),
                })?;
            allocation.items(1)?;
            if !names.insert(allocation.owned(name)?) {
                return Err(extraction(
                    "duplicate-sidecar",
                    "duplicate protocol filename",
                ));
            }
        }
        let mut expected_names = BTreeSet::new();
        allocation.items(1)?;
        expected_names.insert(allocation.owned(ATTEMPTS_FILE)?);
        for entry in &entries {
            allocation.items(1)?;
            expected_names.insert(sidecar_name(&entry.unit_correlation, &mut allocation)?);
        }
        if names != expected_names {
            return Err(extraction(
                "missing-or-extra-sidecar",
                "the protocol directory does not exactly match the metadata-probe plan",
            ));
        }

        allocation.items(1)?;
        let mut document = Vec::new();
        let mut sidecars = Vec::new();
        append_document_prefix(&mut document, &mut allocation)?;
        for (index, entry) in entries.iter().enumerate() {
            if index != 0 {
                append(&mut document, b",", &mut allocation)?;
            }
            let name = sidecar_name(&entry.unit_correlation, &mut allocation)?;
            let path = join_path(
                &self.protocol_directory,
                Path::new(name.as_ref()),
                &mut allocation,
            )?;
            let bytes = read_bounded_accounted(&path, &mut allocation)?;
            if let Some((root, inventory)) = inventory {
                inventory
                    .require_bytes(
                        root,
                        &path,
                        &bytes,
                        self.graph_budget.as_ref().ok_or_else(|| {
                            extraction("resolution-inventory", "original graph absent")
                        })?,
                    )
                    .map_err(|source| Error::Node {
                        operation: "authenticate probe sidecar",
                        source: Box::new(source),
                    })?;
            }
            allocation.reserve(&mut sidecars, 1)?;
            sidecars.push((path, Sha256::digest(&bytes).into()));
            append(&mut document, &bytes, &mut allocation)?;
        }
        append(&mut document, b"]}", &mut allocation)?;
        // Bytes the sealed inventory authenticated were fully decoded when they
        // were sealed; every check below reads only their handshakes.
        let deferred = inventory.is_some() && evidence.is_none();
        let decoded = match evidence {
            Some(evidence) => evidence.observe_inline(
                rawr_import_model::classify::instrumentation::EvidenceInlineStage::Decode,
                || protocol::decode_accounted(&document, limits, &mut allocation),
            )?,
            None if deferred => protocol::decode_handshakes(&document)?,
            None => protocol::decode_accounted(&document, limits, &mut allocation)?,
        };
        validate_fragments(
            &decoded.fragments,
            &entries,
            &self.compiler_commit,
            &self.host,
            &self.selected_target,
            &mut allocation,
        )?;
        let attempts_path = join_path(
            &self.protocol_directory,
            Path::new(ATTEMPTS_FILE),
            &mut allocation,
        )?;
        let attempts_bytes = read_attempts(&attempts_path, &mut allocation)?;
        if let Some((root, inventory)) = inventory {
            inventory
                .require_bytes(
                    root,
                    &attempts_path,
                    &attempts_bytes,
                    self.graph_budget.as_ref().ok_or_else(|| {
                        extraction("resolution-inventory", "original graph absent")
                    })?,
                )
                .map_err(|source| Error::Node {
                    operation: "authenticate probe attempts",
                    source: Box::new(source),
                })?;
        }
        let completion = protocol::attempt::Completion::decode(&attempts_bytes)
            .map_err(|reason| extraction("compiler-attempt-completion", reason))?;
        // Each fragment's handshake names the probe it came from. A probe of
        // no crate writes no fragment, and its completion names no invocation.
        let arguments_digest = decoded
            .fragments
            .first()
            .map_or(completion.arguments_digest, |fragment| {
                fragment.handshake.probe_arguments_digest.as_str()
            });
        completion
            .require_invocation(
                arguments_digest,
                entries.iter().map(|entry| protocol::attempt::Invocation {
                    nonce: &entry.invocation_nonce,
                    correlation: &entry.unit_correlation,
                }),
            )
            .map_err(|reason| extraction("compiler-attempt-completion", reason))?;
        let (namespace, search) = match self.namespace {
            Some(Namespace::Cold(before, snapshot)) => {
                let graph = self
                    .graph_budget
                    .as_ref()
                    .ok_or_else(|| extraction("compiler-namespace", "original graph absent"))?;
                let after = search::Search::observe(
                    &before.rustc,
                    &self.compiler_commit,
                    &self.host,
                    &self.selected_target,
                    &mut allocation,
                )?;
                if before != after {
                    return Err(extraction(
                        "compiler-namespace",
                        "compiler search selector changed",
                    ));
                }
                let retained = snapshot.complete(&completion, &mut allocation, graph)?;
                // The shared holder's two counters are retained with the namespace.
                allocation.bytes(2 * std::mem::size_of::<usize>())?;
                (Some(Arc::new(retained)), Some(after))
            }
            Some(Namespace::Replay(before, retained)) => {
                let after = search::Search::observe(
                    &before.rustc,
                    &self.compiler_commit,
                    &self.host,
                    &self.selected_target,
                    &mut allocation,
                )?;
                if before != after {
                    return Err(extraction(
                        "compiler-namespace",
                        "compiler search selector changed",
                    ));
                }
                retained.require_selection(&completion, &mut allocation)?;
                // validate_retained immediately calls Capture::revalidate for
                // this replay's current membership/content check.
                (Some(retained), Some(after))
            }
            None => (None, None),
        };
        // The namespace observes supplied candidates; content-role union and
        // persisted replay must still qualify any later omission.
        allocation.reserve(&mut sidecars, 1)?;
        sidecars.push((attempts_path, Sha256::digest(&attempts_bytes).into()));
        allocation.items(entries.len())?;
        let mut selected_roots = BTreeSet::new();
        for entry in &entries {
            selected_roots.insert(entry.unit_key.as_ref());
        }
        let joins = build.joins(graph, &mut allocation)?;
        let loaded_reachable = graph.reachable(&selected_roots)?;
        let mut parents = None;
        // Every crate that loads an artifact names it, so each path joins
        // once: a later naming reads the join the first one made.
        let mut joined = Vec::<(PathBuf, crate::input::ArtifactAuthority)>::new();
        let mut join_of = BTreeMap::<&str, usize>::new();
        let mut loaded_digests = BTreeSet::new();
        for fragment in &decoded.fragments {
            for loaded in &fragment.handshake.loaded_crates {
                let mut authority = None::<usize>;
                for raw_path in &loaded.artifacts {
                    let index = match join_of.get(raw_path.as_str()) {
                        Some(index) => *index,
                        None => {
                            let parents = match &mut parents {
                                Some(parents) => parents,
                                None => parents.insert(Parents::of(
                                    &self.artifact_directory,
                                    &self.target_directory,
                                    &mut allocation,
                                )?),
                            };
                            let path = parents.canonical(
                                Path::new(raw_path),
                                "loaded compiler artifact",
                                &mut allocation,
                            )?;
                            let resolved = match joins.authority(&path, &mut allocation)? {
                                crate::input::ArtifactJoin::Available(authority) => authority,
                                crate::input::ArtifactJoin::Missing => {
                                    return Err(extraction(
                                        "missing-loaded-artifact-join",
                                        raw_path,
                                    ));
                                }
                                crate::input::ArtifactJoin::Ambiguous => {
                                    return Err(extraction(
                                        "ambiguous-loaded-artifact-join",
                                        raw_path,
                                    ));
                                }
                            };
                            allocation.items(1)?;
                            allocation.reserve(&mut joined, 1)?;
                            joined.push((path, resolved));
                            join_of.insert(raw_path, joined.len() - 1);
                            joined.len() - 1
                        }
                    };
                    let (path, resolved) = &joined[index];
                    if resolved.crate_name.as_ref() != loaded.crate_name
                        || !loaded_reachable.contains(resolved.semantic_key.as_ref())
                    {
                        return Err(extraction("unreachable-loaded-artifact", raw_path));
                    }
                    match authority {
                        Some(previous) if joined[previous].1 != *resolved => {
                            return Err(extraction("split-loaded-crate-authority", raw_path));
                        }
                        Some(_) => {}
                        None => authority = Some(index),
                    }
                    // It is read once, and checked against the selected
                    // artifact it is.
                    if !loaded_digests.contains(path) {
                        let (length, digest) =
                            artifact_digest(path, &mut allocation, self.graph_budget.is_some())?;
                        allocation.items(1)?;
                        loaded_digests.insert(allocation.clone_path(path)?);
                        let path = allocation.clone_path(path)?;
                        insert_artifact(&mut artifacts, path, length, digest, &mut allocation)?;
                    }
                }
                let record = crate::bindings::External {
                    crate_name: loaded.crate_name.clone(),
                    stable_crate_id: loaded.stable_crate_id.clone(),
                    unit_key: authority.map(|index| joined[index].1.semantic_key.to_string()),
                };
                if !self.sharing.loaded.contains(&record) {
                    self.sharing.loaded.push(record);
                }
            }
        }
        artifacts.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let mut external = Vec::new();
        for fragment in &decoded.fragments {
            for external_crate in &fragment.handshake.external_crates {
                let mut join = ExternalJoin::default();
                for artifact in &external_crate.artifacts {
                    join.observe(
                        joins.authority(Path::new(artifact), &mut allocation)?,
                        artifact,
                    )?;
                }
                let package_identity = match join
                    .authority
                    .as_ref()
                    .and_then(|authority| metadata.package_identity(&authority.package_id))
                {
                    Some((name, version, source)) => Some((
                        allocation.owned(name)?,
                        allocation.owned(version)?,
                        allocation.owned(source)?,
                    )),
                    None => None,
                };
                let mut external_artifacts = Vec::new();
                allocation.reserve(&mut external_artifacts, external_crate.artifacts.len())?;
                for artifact in &external_crate.artifacts {
                    external_artifacts.push(allocation.owned(artifact)?);
                }
                allocation.reserve(&mut external, 1)?;
                external.push(ExternalBinding {
                    crate_name: allocation.owned(&external_crate.crate_name)?,
                    stable_crate_id: allocation.owned(&external_crate.stable_crate_id)?,
                    artifacts: external_artifacts.into_boxed_slice(),
                    authority: join.authority,
                    package: package_identity,
                });
            }
        }
        let mut controls = Vec::new();
        allocation.reserve(&mut controls, 2)?;
        controls.push((self.plan_file, Sha256::digest(&plan_bytes).into()));
        controls.push((self.probe_source, Sha256::digest(PROBE_SOURCE).into()));
        let invocations = Invocations::seal_document_with_allocation(&decoded, allocation)?
            .bind_external(external)?;
        Ok(Capture {
            search,
            namespace,
            document: decoded,
            deferred,
            invocations,
            sidecars: sidecars.into_boxed_slice(),
            controls: controls.into_boxed_slice(),
            artifacts: artifacts.into_boxed_slice(),
            owned: self.graph_budget.is_some(),
            sharing: self.sharing,
            reuse: self.reuse,
            expansion,
        })
    }
}

/// Name each shared crate's key for the driver, and the settled table it
/// reads in place: the home's for a crate from registries and git commits,
/// the project's bindings for a path closure. The driver reads the table of
/// a crate from registries and git commits whichever nightly artifact it
/// came from (#672), so a table is read only under the build-script outputs
/// it was made under: this nightly's, which `<key>.scripts` records beside
/// a table the driver wrote. A table made under others is dropped, and a
/// settled one is named only when its entry was made under these, as
/// publication compares them (`bindings::made_under`). Nothing is copied.
/// Best effort: a table that is not there is extracted.
fn seed(
    reuse: &Path,
    sharing: &mut Sharing,
    nightly: &BTreeMap<String, Option<Vec<crate::bindings::Script>>>,
) {
    if sharing.keys.is_empty() {
        return;
    }
    let mut kept = BTreeMap::new();
    for shared in sharing.keys.values() {
        let outputs = shared
            .scripts
            .iter()
            .map(|package| {
                Some((
                    package.to_string(),
                    nightly.get(package.as_ref())?.as_ref()?.clone(),
                ))
            })
            .collect::<Option<BTreeMap<_, _>>>();
        // A path closure's table keeps its crate hash, which the driver
        // checks; its key never enters the home.
        if !shared.local {
            let record = reuse.join(format!("{}.scripts", shared.key));
            let recorded = fs::read(&record)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok());
            if outputs.is_none() || recorded != outputs {
                let _ = fs::remove_file(reuse.join(shared.key.as_ref()));
                let _ = fs::remove_file(reuse.join(format!("{}.served", shared.key)));
                let _ = fs::remove_file(&record);
            }
            if let Some(outputs) = &outputs
                && let Ok(bytes) = serde_json::to_vec(outputs)
            {
                let _ = fs::write(&record, bytes);
            }
        }
        let (Some(outputs), Some(bindings)) = (outputs, sharing.directory(shared)) else {
            continue;
        };
        if crate::bindings::meta(bindings, &shared.key)
            .is_some_and(|meta| crate::bindings::made_under(&meta.scripts, &outputs))
        {
            kept.insert(
                shared.key.clone(),
                crate::bindings::table(bindings, &shared.key),
            );
        }
    }
    let keys = sharing
        .keys
        .iter()
        .map(|(correlation, shared)| {
            (
                correlation.as_ref(),
                serde_json::json!({
                    "key": shared.key.as_ref(),
                    "local": shared.local,
                    "table": kept.get(&shared.key),
                }),
            )
        })
        .collect::<BTreeMap<_, _>>();
    if let Ok(bytes) = serde_json::to_vec(&keys) {
        let _ = fs::write(reuse.join("keys.json"), bytes);
    }
    sharing.kept = kept;
}

/// Counts encoded bytes; only checked-arithmetic overflow stops the writer.
struct CountedBytes {
    bytes: usize,
}

#[derive(Default)]
struct ExternalJoin {
    authority: Option<crate::input::ArtifactAuthority>,
    missing: bool,
}

impl ExternalJoin {
    fn observe(&mut self, join: crate::input::ArtifactJoin, artifact: &str) -> Result<()> {
        match join {
            crate::input::ArtifactJoin::Missing => {
                if self.authority.is_some() {
                    return Err(extraction("partial-external-crate-authority", artifact));
                }
                self.missing = true;
            }
            crate::input::ArtifactJoin::Ambiguous => {
                return Err(extraction("ambiguous-external-artifact-join", artifact));
            }
            crate::input::ArtifactJoin::Available(resolved) => {
                if self.missing {
                    return Err(extraction("partial-external-crate-authority", artifact));
                }
                match &self.authority {
                    Some(previous) if previous != &resolved => {
                        return Err(extraction("split-external-crate-authority", artifact));
                    }
                    Some(_) => {}
                    None => self.authority = Some(resolved),
                }
            }
        }
        Ok(())
    }
}

fn insert_artifact(
    artifacts: &mut Vec<(PathBuf, u64, [u8; 32])>,
    path: PathBuf,
    length: u64,
    digest: [u8; 32],
    allocation: &mut Allocation,
) -> Result<()> {
    if let Some((_, previous_length, previous_digest)) =
        artifacts.iter().find(|artifact| artifact.0 == path)
    {
        if *previous_length != length || *previous_digest != digest {
            return Err(extraction(
                "conflicting-loaded-artifact",
                &path.display().to_string(),
            ));
        }
        return Ok(());
    }
    allocation.reserve(artifacts, 1)?;
    artifacts.push((path, length, digest));
    Ok(())
}

fn sidecar_name(correlation: &str, allocation: &mut Allocation) -> Result<Box<str>> {
    let length = correlation.len().saturating_add(".json".len());
    allocation.items(1)?;
    allocation.bytes(length)?;
    let mut name = String::new();
    name.try_reserve_exact(length)
        .map_err(|error| Error::Allocation {
            operation: "sidecar name allocation",
            source: error,
        })?;
    name.push_str(correlation);
    name.push_str(".json");
    Ok(name.into_boxed_str())
}

impl Write for CountedBytes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let Some(next) = self.bytes.checked_add(bytes.len()) else {
            return Err(io::Error::other(
                "metadata probe plan byte count overflowed",
            ));
        };
        self.bytes = next;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Capture {
    /// What a derive's expansion needs of this build (#593).
    pub(crate) const fn expansion(&self) -> &Expansion {
        &self.expansion
    }

    pub(crate) fn namespace(&self) -> Option<&namespace::Retained> {
        self.namespace.as_deref()
    }

    pub(super) fn allocation_mut(&mut self) -> &mut Allocation {
        &mut self.invocations.allocation
    }

    /// The invocation each sidecar's handshake names, in canonical order:
    /// what a graph of this capture holds beside its API, read without
    /// decoding any sidecar's body (#1787).
    pub(super) fn invocations(&mut self) -> Result<Vec<rawr_import_model::api::Invocation>> {
        let allocation = &mut self.invocations.allocation;
        let mut invocations = Vec::new();
        allocation.reserve(&mut invocations, self.document.fragments.len())?;
        for fragment in &self.document.fragments {
            invocations.push(super::invocation(fragment, allocation)?);
        }
        allocation.sort_keys(invocations.len());
        invocations.sort_unstable();
        Ok(invocations)
    }

    /// Borrow the artifact inputs in the order used by baseline capture.
    pub(crate) fn input_artifacts(&self) -> impl ExactSizeIterator<Item = (&Path, &[u8; 32])> {
        self.artifacts
            .iter()
            .map(|(path, _, digest)| (path.as_path(), digest))
    }

    pub(crate) fn artifact_inputs(&mut self) -> Result<Vec<(PathBuf, [u8; 32])>> {
        let mut inputs = Vec::new();
        self.invocations
            .allocation
            .reserve(&mut inputs, self.artifacts.len())?;
        for (path, _, digest) in &self.artifacts {
            self.invocations.allocation.bytes(path.as_os_str().len())?;
            inputs.push((path.clone(), *digest));
        }
        Ok(inputs)
    }

    pub(crate) fn revalidate(&mut self, limits: &cargo::Limits) -> Result<()> {
        self.revalidate_with_inventory(limits, None)
    }

    /// Artifacts and namespace members are hashed as streams; the accounting
    /// limits play no part.
    /// The owner that holds the inventory lends its graph's budget beside
    /// it, and `complete` charges it there.
    fn revalidate_with_inventory(
        &mut self,
        _limits: &cargo::Limits,
        inventory: Option<(
            &Path,
            resolution::bundle::Inventory<'_>,
            &crate::node::GraphBudget,
        )>,
    ) -> Result<()> {
        if let Some(search) = &self.search {
            search.revalidate(&mut self.invocations.allocation)?;
        }
        if let Some((root, inventory, graph)) = inventory {
            inventory.complete(
                root,
                self.namespace.as_deref(),
                &mut self.invocations.allocation,
                graph,
            )?;
        } else if let Some(namespace) = &self.namespace {
            namespace.revalidate(&mut self.invocations.allocation)?;
        }
        for (path, expected) in &self.controls {
            let bytes = read_bounded_accounted(path, &mut self.invocations.allocation)?;
            let actual: [u8; 32] = Sha256::digest(bytes).into();
            if &actual != expected {
                return Err(extraction(
                    "metadata-probe-control-drift",
                    &path.display().to_string(),
                ));
            }
        }
        for (path, expected) in &self.sidecars {
            let bytes = if path.file_name() == Some(std::ffi::OsStr::new(ATTEMPTS_FILE)) {
                read_attempts(path, &mut self.invocations.allocation)?
            } else {
                read_bounded_accounted(path, &mut self.invocations.allocation)?
            };
            let actual: [u8; 32] = Sha256::digest(bytes).into();
            if &actual != expected {
                return Err(extraction(
                    "compiler-sidecar-drift",
                    &path.display().to_string(),
                ));
            }
        }
        for (path, expected_length, expected_digest) in &self.artifacts {
            let (length, digest) =
                artifact_digest(path, &mut self.invocations.allocation, self.owned)?;
            if length != *expected_length || digest != *expected_digest {
                return Err(extraction(
                    "selected-artifact-drift",
                    &path.display().to_string(),
                ));
            }
        }
        Ok(())
    }

    /// What this extraction leaves to publish once the project's build has
    /// run its build scripts (`crate::bindings`): each shared crate's
    /// table, the identity its sidecar gave it, the external crates the
    /// probe named, and the nightly's build-script results for its closure.
    pub(crate) fn settlement(
        &self,
        build: &crate::input::build::Build,
    ) -> Vec<crate::bindings::Settled> {
        let (Some(reuse), Some(_)) = (&self.reuse, &self.sharing.bindings) else {
            return Vec::new();
        };
        let handshakes = self.handshakes();
        let mut externals = self.invocations.external_records();
        for loaded in &self.sharing.loaded {
            if !externals.iter().any(|external| {
                external.crate_name == loaded.crate_name
                    && external.stable_crate_id == loaded.stable_crate_id
            }) {
                externals.push(loaded.clone());
            }
        }
        let nightly = build.binding_scripts();
        let mut settled = Vec::new();
        for (correlation, shared) in &self.sharing.keys {
            let Some(bindings) = self.sharing.directory(shared) else {
                continue;
            };
            let Some(handshake) = handshakes
                .iter()
                .find(|handshake| handshake.unit_correlation == correlation.as_ref())
            else {
                continue;
            };
            // The table the driver wrote, or the settled one it read.
            let extracted = reuse.join(shared.key.as_ref());
            let table = if extracted.is_file() {
                extracted
            } else {
                match self.sharing.kept.get(&shared.key) {
                    Some(kept) if kept.is_file() => kept.clone(),
                    _ => continue,
                }
            };
            settled.push(crate::bindings::Settled::Extracted {
                key: shared.key.to_string(),
                packages: shared.scripts.iter().map(ToString::to_string).collect(),
                inputs_packages: shared.packages.iter().map(ToString::to_string).collect(),
                nightly: shared
                    .scripts
                    .iter()
                    .map(|package| {
                        Some((
                            package.to_string(),
                            nightly.get(package.as_ref())?.as_ref()?.clone(),
                        ))
                    })
                    .collect(),
                publish: Box::new(crate::bindings::Publish {
                    bindings: bindings.clone(),
                    table,
                    meta: crate::bindings::Meta {
                        schema: crate::bindings::META_SCHEMA,
                        crate_name: handshake.crate_name.clone(),
                        stable_crate_id: handshake.artifact.stable_crate_id.clone(),
                        crate_hash: handshake.artifact.crate_hash.clone(),
                        scripts: BTreeMap::new(),
                        inputs: None,
                        externals: externals.clone(),
                    },
                }),
                unshared: None,
            });
        }
        settled
    }

    /// The probe that grew this capture's tables, to run again for a later
    /// demand of the same build (#1618).
    pub(crate) fn take_reprobe(&mut self) -> Option<Reprobe> {
        self.sharing.reprobe.take()
    }

    /// Where this project's unsettled tables wait (`Sharing::staged`).
    pub(crate) fn staged(&self) -> Option<&Path> {
        self.sharing.staged.as_deref()
    }

    /// The registry and git packages whose closure reaches a path package
    /// (`Sharing::local_closures`).
    pub(crate) fn local_closures(&self) -> &[Box<str>] {
        &self.sharing.local_closures
    }

    /// The key of every shared table this plan names.
    pub(crate) fn shared_keys(&self) -> Vec<&str> {
        self.sharing
            .keys
            .values()
            .map(|shared| shared.key.as_ref())
            .collect()
    }

    /// Each sidecar's handshake, read again; one that changed is left out.
    fn handshakes(&self) -> Vec<protocol::Handshake> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Shell {
            handshake: protocol::Handshake,
        }
        const BODY: &[u8] = b",\"ids\":";
        let mut handshakes = Vec::new();
        for (path, expected) in &self.sidecars {
            if path.file_name() == Some(std::ffi::OsStr::new(ATTEMPTS_FILE)) {
                continue;
            }
            let Ok(bytes) = fs::read(path) else {
                continue;
            };
            if <[u8; 32]>::from(Sha256::digest(&bytes)) != *expected {
                continue;
            }
            let Some(start) = bytes.windows(BODY.len()).position(|window| window == BODY) else {
                continue;
            };
            let mut shell = bytes[..start].to_vec();
            shell.push(b'}');
            if let Ok(shell) = serde_json::from_slice::<Shell>(&shell) {
                handshakes.push(shell.handshake);
            }
        }
        handshakes
    }

    pub(crate) fn into_parts(
        mut self,
        limits: &cargo::Limits,
    ) -> Result<(protocol::Document, Invocations)> {
        if self.deferred {
            self.document = self.decode_sidecars(limits)?;
        }
        self.invocations.allocation.moved_document();
        Ok((self.document, self.invocations))
    }

    /// The compiler sidecars this capture read, in plan order, with the
    /// digests they were captured with.
    pub(crate) fn sidecars(&self) -> Sidecars {
        Sidecars(
            self.sidecars
                .iter()
                .filter(|(path, _)| path.file_name() != Some(std::ffi::OsStr::new(ATTEMPTS_FILE)))
                .cloned()
                .collect(),
        )
    }

    /// Re-read the sidecars in plan order, require their captured digests and
    /// decode the complete document once a consumer needs it.
    fn decode_sidecars(&mut self, limits: &cargo::Limits) -> Result<protocol::Document> {
        let allocation = &mut self.invocations.allocation;
        let mut document = Vec::new();
        append_document_prefix(&mut document, allocation)?;
        let sidecars = self
            .sidecars
            .iter()
            .filter(|(path, _)| path.file_name() != Some(std::ffi::OsStr::new(ATTEMPTS_FILE)));
        for (index, (path, expected)) in sidecars.enumerate() {
            if index != 0 {
                append(&mut document, b",", allocation)?;
            }
            let bytes = read_bounded_accounted(path, allocation)?;
            if <[u8; 32]>::from(Sha256::digest(&bytes)) != *expected {
                return Err(extraction(
                    "compiler-sidecar-drift",
                    &path.display().to_string(),
                ));
            }
            append(&mut document, &bytes, allocation)?;
        }
        append(&mut document, b"]}", allocation)?;
        protocol::decode_accounted(&document, limits, allocation)
    }
}

/// The compiler sidecars of one capture, in plan order, each with the
/// digest it was captured with: what the API memo reads (`api::memo`).
pub(crate) struct Sidecars(Box<[(PathBuf, [u8; 32])]>);

impl Sidecars {
    /// Each sidecar as the semantic projection of its handshake and the
    /// SHA-256 of its body: what the API is a function of, without the
    /// run's nonce, argument digest, artifact paths, bytes or SVH. Each is
    /// read on a core of its own. `None` when a sidecar changed since
    /// capture or is not a handshake followed by a body.
    pub(crate) fn semantic(&self) -> Option<Vec<(Vec<u8>, [u8; 32])>> {
        self.semantic_on(rawr_import_model::parallel::workers())
    }

    /// [`semantic`](Self::semantic) on at most `workers` threads.
    fn semantic_on(&self, workers: usize) -> Option<Vec<(Vec<u8>, [u8; 32])>> {
        let (sidecars, _) = rawr_import_model::parallel::try_map_with_on(
            workers,
            &self.0,
            || (),
            |(), (path, expected)| semantic_sidecar(path, expected).ok_or(()),
        );
        sidecars.ok()
    }
}

/// One sidecar as [`Sidecars::semantic`] gives it.
fn semantic_sidecar(path: &Path, expected: &[u8; 32]) -> Option<(Vec<u8>, [u8; 32])> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Shell {
        handshake: protocol::Handshake,
    }
    const BODY: &[u8] = b",\"ids\":";
    let bytes = fs::read(path).ok()?;
    if <[u8; 32]>::from(Sha256::digest(&bytes)) != *expected {
        return None;
    }
    // A JSON string cannot hold an unescaped quote, so the first
    // `,"ids":` closes the handshake the driver writes first.
    let start = bytes
        .windows(BODY.len())
        .position(|window| window == BODY)?;
    let mut shell = bytes[..start].to_vec();
    shell.push(b'}');
    let handshake = serde_json::from_slice::<Shell>(&shell).ok()?.handshake;
    let projection = serde_json::to_vec(&semantic_handshake(&handshake)).ok()?;
    Some((projection, Sha256::digest(&bytes[start..]).into()))
}

fn prepare_entries(
    units: &[unit::Extraction],
    run_nonce: &str,
    allocation: &mut Allocation,
) -> Result<Vec<Entry<Prepared>>> {
    let mut entries = Vec::new();
    allocation.reserve(&mut entries, units.len())?;
    for unit in units {
        entries.push(entry(unit, run_nonce, allocation)?);
    }
    entries.sort_unstable();
    if entries.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(extraction(
            "ambiguous-package-unit-correlation",
            "the initial Build graph produced duplicate extraction plans",
        ));
    }
    let mut correlations = BTreeSet::new();
    let mut nonces = BTreeSet::new();
    for entry in &entries {
        allocation.items(2)?;
        if !correlations.insert(entry.unit_correlation.as_ref())
            || !nonces.insert(entry.invocation_nonce.as_ref())
        {
            return Err(extraction(
                "duplicate-unit-correlation",
                entry.unit_correlation.as_ref(),
            ));
        }
    }
    Ok(entries)
}

fn entry(
    unit: &unit::Extraction,
    run_nonce: &str,
    allocation: &mut Allocation,
) -> Result<Entry<Prepared>> {
    allocation.items(1)?;
    let mut semantic = Vec::new();
    for value in [
        unit.package_id(),
        unit.target(),
        unit.target_kinds().first().map_or("", AsRef::as_ref),
        unit.crate_name(),
        unit.edition(),
        unit.semantic_key(),
    ] {
        frame(&mut semantic, value.as_bytes(), allocation)?;
    }
    let correlation = allocation.hex(Sha256::digest(&semantic))?;
    allocation.items(1)?;
    let mut invocation = Vec::new();
    frame(&mut invocation, run_nonce.as_bytes(), allocation)?;
    frame(&mut invocation, correlation.as_bytes(), allocation)?;
    let invocation_nonce = allocation.hex(Sha256::digest(&invocation))?;
    let mut dependency_keys = Vec::new();
    allocation.reserve(&mut dependency_keys, unit.dependencies().len())?;
    for dependency in unit.dependencies() {
        dependency_keys.push(allocation.owned(dependency.semantic_key())?);
    }
    dependency_keys.sort_unstable();
    dependency_keys.dedup();
    let target_kind = unit
        .target_kinds()
        .first()
        .ok_or_else(|| extraction("missing-target-kind", unit.semantic_key()))?;
    let target_kind = allocation.owned(target_kind)?;
    Ok(Entry {
        package: Package {
            cargo_id: allocation.owned(unit.package_id())?,
            name: allocation.owned(unit.package_name())?,
            version: allocation.owned(unit.package_version())?,
            source: allocation.owned(unit.package_source())?,
        },
        root: Root::Selected {
            aliases: clone_strings(unit.aliases(), allocation)?,
        },
        unit_key: allocation.owned(unit.semantic_key())?,
        dependencies: dependency_keys.into_boxed_slice(),
        target: allocation.owned(unit.target())?,
        target_kind,
        target_kinds: clone_strings(unit.target_kinds(), allocation)?,
        crate_types: clone_strings(unit.crate_types(), allocation)?,
        crate_name: allocation.owned(unit.crate_name())?,
        edition: allocation.owned(unit.edition())?,
        profile: allocation.owned(unit.profile())?,
        features: clone_strings(unit.features(), allocation)?,
        invocation_nonce,
        unit_correlation: correlation,
        state: Prepared,
    })
}

fn clone_strings(values: &[Box<str>], allocation: &mut Allocation) -> Result<Box<[Box<str>]>> {
    let mut cloned = Vec::new();
    allocation.reserve(&mut cloned, values.len())?;
    for value in values {
        cloned.push(allocation.owned(value)?);
    }
    Ok(cloned.into_boxed_slice())
}

impl Entry<Prepared> {
    fn seal(self, artifact: Artifact, closure: Box<[crate::input::Reached]>) -> Entry<Sealed> {
        Entry {
            package: self.package,
            root: self.root,
            unit_key: self.unit_key,
            dependencies: self.dependencies,
            target: self.target,
            target_kind: self.target_kind,
            target_kinds: self.target_kinds,
            crate_types: self.crate_types,
            crate_name: self.crate_name,
            edition: self.edition,
            profile: self.profile,
            features: self.features,
            invocation_nonce: self.invocation_nonce,
            unit_correlation: self.unit_correlation,
            state: Sealed { artifact, closure },
        }
    }
}

fn validate_fragments(
    fragments: &[protocol::Fragment],
    entries: &[Entry<Sealed>],
    compiler_commit: &str,
    host: &str,
    selected_target: &str,
    allocation: &mut Allocation,
) -> Result<()> {
    if fragments.len() != entries.len() {
        return Err(extraction(
            "missing-unit-correlation",
            "the driver did not publish exactly one fragment per planned unit",
        ));
    }
    allocation.items(entries.len().saturating_add(fragments.len()))?;
    let mut expected = BTreeMap::new();
    for entry in entries {
        expected.insert(entry.unit_correlation.as_ref(), entry);
    }
    let mut observed = BTreeSet::new();
    let arguments_digest = fragments
        .first()
        .map(|fragment| fragment.handshake.probe_arguments_digest.as_str());
    for fragment in fragments {
        let handshake = &fragment.handshake;
        if Some(handshake.probe_arguments_digest.as_str()) != arguments_digest {
            return Err(extraction(
                "split-probe-invocation",
                "compiler fragments report different probe argument digests",
            ));
        }
        let Some(entry) = expected.get(handshake.unit_correlation.as_str()) else {
            return Err(extraction("extra-fragment", &handshake.unit_correlation));
        };
        let artifact = &entry.state.artifact;
        if !observed.insert(handshake.unit_correlation.as_str()) {
            return Err(extraction(
                "duplicate-unit-correlation",
                &handshake.unit_correlation,
            ));
        }
        let (Root::Selected { aliases: left }, protocol::Root::Selected { aliases: right }) =
            (&entry.root, &handshake.root);
        let root_matches = left
            .iter()
            .map(AsRef::as_ref)
            .eq(right.iter().map(String::as_str));
        if handshake.package.cargo_id != entry.package.cargo_id.as_ref()
            || handshake.package.name != entry.package.name.as_ref()
            || handshake.package.version != entry.package.version.as_ref()
            || handshake.package.source != entry.package.source.as_ref()
            || !root_matches
            || handshake.target != entry.target.as_ref()
            || handshake.target_kind != entry.target_kind.as_ref()
            || !handshake
                .target_kinds
                .iter()
                .map(String::as_str)
                .eq(entry.target_kinds.iter().map(AsRef::as_ref))
            || !handshake
                .crate_types
                .iter()
                .map(String::as_str)
                .eq(entry.crate_types.iter().map(AsRef::as_ref))
            || handshake.crate_name != entry.crate_name.as_ref()
            || handshake.edition != entry.edition.as_ref()
            || handshake.profile != entry.profile.as_ref()
            || !matches!(handshake.compilation, protocol::Compilation::Target)
            || !handshake
                .features
                .iter()
                .map(String::as_str)
                .eq(entry.features.iter().map(AsRef::as_ref))
            || handshake.invocation_nonce != entry.invocation_nonce.as_ref()
            || handshake.compiler_commit != compiler_commit
            || handshake.host != host
            || handshake.selected_target != selected_target
            || handshake.unit_key != entry.unit_key.as_ref()
            || handshake.artifact.path != artifact.path.as_ref()
            || handshake.artifact.length != artifact.length
            || handshake.artifact.digest != artifact.digest.as_ref()
            || handshake.artifact.profile != artifact.profile.as_ref()
            || handshake.artifact.fresh != artifact.fresh
            || handshake.artifact.probe_alias.is_empty()
            || handshake.artifact.crate_hash.is_empty()
            || !handshake
                .dependencies
                .iter()
                .map(String::as_str)
                .eq(entry.dependencies.iter().map(AsRef::as_ref))
        {
            return Err(extraction(
                "probe-plan-mismatch",
                &handshake.unit_correlation,
            ));
        }
        exact_hex(
            "probe argument digest",
            &handshake.probe_arguments_digest,
            64,
        )?;
        exact_hex(
            "selected StableCrateId",
            &handshake.artifact.stable_crate_id,
            16,
        )?;
    }
    Ok(())
}

fn run_nonce(
    graph: cargo::Digest,
    compiler_commit: &str,
    target: &str,
    allocation: &mut Allocation,
) -> Result<Box<str>> {
    allocation.items(1)?;
    let mut bytes = Vec::new();
    frame(&mut bytes, b"rawr.extract.run-nonce/v2", allocation)?;
    frame(&mut bytes, graph.as_bytes(), allocation)?;
    frame(&mut bytes, compiler_commit.as_bytes(), allocation)?;
    frame(&mut bytes, target.as_bytes(), allocation)?;
    Ok(allocation.hex(Sha256::digest(&bytes))?)
}

fn create_directory(path: &Path, field: &'static str) -> Result<()> {
    fs::create_dir_all(path).map_err(|source| Error::Io {
        operation: "create extraction directory",
        path: path.to_path_buf(),
        source,
    })?;
    let metadata = fs::symlink_metadata(path).map_err(|source| Error::Io {
        operation: "inspect extraction directory",
        path: path.to_path_buf(),
        source,
    })?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(Error::Path {
            field,
            path: path.to_path_buf(),
            reason: "is not a directory".into(),
        });
    }
    Ok(())
}

fn fresh_directory(path: &Path, field: &'static str) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
            fs::remove_dir_all(path).map_err(|source| Error::Io {
                operation: "clear authoritative Build target directory",
                path: path.to_path_buf(),
                source,
            })?;
        }
        Ok(_) => {
            return Err(Error::Path {
                field,
                path: path.to_path_buf(),
                reason: "is not a directory".into(),
            });
        }
        Err(source) if source.kind() == io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(Error::Io {
                operation: "inspect authoritative Build target directory",
                path: path.to_path_buf(),
                source,
            });
        }
    }
    create_directory(path, field)
}

fn join_path(parent: &Path, child: &Path, allocation: &mut Allocation) -> Result<PathBuf> {
    let maximum = parent
        .as_os_str()
        .len()
        .saturating_add(1)
        .saturating_add(child.as_os_str().len());
    allocation.path_capacity(maximum)?;
    let path = parent.join(child);
    allocation.validate_path(&path, maximum)?;
    Ok(path)
}

fn canonical_under(
    parent: &Path,
    path: &Path,
    field: &'static str,
    allocation: &mut Allocation,
) -> Result<PathBuf> {
    Parents::of(parent, parent, allocation)?.canonical(path, field, allocation)
}

/// The canonical directories an extraction path must lie under, resolved once
/// for every path checked against them.
struct Parents {
    parent: PathBuf,
    other: Option<PathBuf>,
}

impl Parents {
    fn of(parent: &Path, other_parent: &Path, allocation: &mut Allocation) -> Result<Self> {
        let same_parent = parent == other_parent;
        let parent = canonical_path(parent, "canonicalize extraction parent", allocation)?;
        let other = if same_parent {
            None
        } else {
            Some(canonical_path(
                other_parent,
                "canonicalize extraction parent",
                allocation,
            )?)
        };
        Ok(Self { parent, other })
    }

    fn canonical(
        &self,
        path: &Path,
        field: &'static str,
        allocation: &mut Allocation,
    ) -> Result<PathBuf> {
        let canonical = canonical_path(path, "canonicalize extraction path", allocation)?;
        if !canonical.starts_with(&self.parent)
            && !self
                .other
                .as_ref()
                .is_some_and(|root| canonical.starts_with(root))
        {
            return Err(Error::Path {
                field,
                path: canonical,
                reason: "is outside its directory".into(),
            });
        }
        Ok(canonical)
    }
}

fn canonical_path(
    path: &Path,
    operation: &'static str,
    allocation: &mut Allocation,
) -> Result<PathBuf> {
    allocation.path_capacity(CANONICAL_PATH_BYTES)?;
    let canonical = fs::canonicalize(path).map_err(|source| Error::Io {
        operation,
        path: path.to_path_buf(),
        source,
    })?;
    allocation.validate_path(&canonical, CANONICAL_PATH_BYTES)?;
    Ok(canonical)
}

fn canonical_directory_under(
    parent: &Path,
    path: &Path,
    field: &'static str,
    allocation: &mut Allocation,
) -> Result<PathBuf> {
    let canonical = canonical_under(parent, path, field, allocation)?;
    if canonical.as_os_str() != path.as_os_str() {
        return Err(Error::Path {
            field,
            path: canonical,
            reason: "was moved or replaced during the build".into(),
        });
    }
    let metadata = match fs::symlink_metadata(&canonical) {
        Ok(metadata) => metadata,
        Err(source) => {
            return Err(Error::Io {
                operation: "inspect reserved extraction directory",
                path: canonical,
                source,
            });
        }
    };
    if !metadata.is_dir() {
        return Err(Error::Path {
            field,
            path: canonical,
            reason: "is not a directory".into(),
        });
    }
    Ok(canonical)
}

fn path_string<'a>(path: &'a Path, field: &'static str) -> Result<&'a str> {
    path.to_str().ok_or_else(|| Error::Path {
        field,
        path: path.to_path_buf(),
        reason: "is not valid UTF-8".into(),
    })
}

fn directory_entry_path(item: &fs::DirEntry, allocation: &mut Allocation) -> Result<PathBuf> {
    allocation.path_capacity(CANONICAL_PATH_BYTES)?;
    let path = item.path();
    allocation.validate_path(&path, CANONICAL_PATH_BYTES)?;
    Ok(path)
}

fn temporary_path(path: &Path, allocation: &mut Allocation) -> Result<PathBuf> {
    let process = std::process::id();
    let digits = if process == 0 {
        1
    } else {
        process.ilog10() as usize + 1
    };
    let length = "tmp-".len().saturating_add(digits);
    allocation.items(1)?;
    allocation.bytes(length)?;
    let mut extension = String::new();
    extension
        .try_reserve_exact(length)
        .map_err(|error| Error::Allocation {
            operation: "temporary path allocation",
            source: error,
        })?;
    write!(&mut extension, "tmp-{process}")
        .map_err(|error| extraction("temporary-path-render", &error.to_string()))?;
    let maximum = path
        .as_os_str()
        .len()
        .saturating_add(1)
        .saturating_add(extension.len());
    allocation.path_capacity(maximum)?;
    let temporary = path.with_extension(extension);
    allocation.validate_path(&temporary, maximum)?;
    Ok(temporary)
}

fn publish(path: &Path, bytes: &[u8], allocation: &mut Allocation) -> Result<()> {
    let temporary = temporary_path(path, allocation)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|source| Error::Io {
            operation: "create metadata probe plan temporary",
            path: temporary.clone(),
            source,
        })?;
    file.write_all(bytes).map_err(|source| Error::Io {
        operation: "write metadata probe plan temporary",
        path: temporary.clone(),
        source,
    })?;
    file.sync_all().map_err(|source| Error::Io {
        operation: "sync metadata probe plan temporary",
        path: temporary.clone(),
        source,
    })?;
    fs::rename(&temporary, path).map_err(|source| Error::Io {
        operation: "publish metadata probe plan",
        path: path.to_path_buf(),
        source,
    })
}

/// Hash graph-owned artifacts as a stream, with no read limit. The legacy
/// extraction path retains its original allocation contract.
fn artifact_digest(
    path: &Path,
    allocation: &mut Allocation,
    owned: bool,
) -> Result<(u64, [u8; 32])> {
    if !owned {
        let bytes = read_bounded_accounted(path, allocation)?;
        return Ok((bytes.len() as u64, Sha256::digest(bytes).into()));
    }
    let metadata = fs::symlink_metadata(path).map_err(|source| Error::Io {
        operation: "inspect compiler artifact",
        path: path.to_path_buf(),
        source,
    })?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(extraction(
            "compiler-artifact-type",
            "expected a regular artifact",
        ));
    }
    let parent = path.parent().unwrap_or(path);
    if crate::runner::artifact::retained::directory(parent).map_err(artifact_graph_error)? != parent
    {
        return Err(artifact_graph_error(crate::node::Error::OutsideRoot(
            path.to_path_buf(),
        )));
    }
    let digest =
        crate::runner::artifact::retained::hash(path, &metadata).map_err(artifact_graph_error)?;
    Ok((metadata.len(), digest))
}

fn artifact_graph_error(source: crate::node::Error) -> Error {
    Error::Node {
        operation: "compiler artifact validation",
        source: Box::new(source),
    }
}

fn read_bounded_accounted(path: &Path, allocation: &mut Allocation) -> Result<Box<[u8]>> {
    read_bounded_with_graph(path, Some(&mut *allocation))
}

fn read_attempts(path: &Path, allocation: &mut Allocation) -> Result<Box<[u8]>> {
    read_bounded_accounted(path, allocation)
}

fn read_bounded_with_graph(path: &Path, allocation: Option<&mut Allocation>) -> Result<Box<[u8]>> {
    let metadata = fs::symlink_metadata(path).map_err(|source| Error::Io {
        operation: "inspect compiler sidecar",
        path: path.to_path_buf(),
        source,
    })?;
    let length = usize::try_from(metadata.len()).unwrap_or(usize::MAX);
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(Error::Path {
            field: "compiler sidecar",
            path: path.to_path_buf(),
            reason: "is not a file, or is a symlink".into(),
        });
    }
    if let Some(allocation) = allocation {
        allocation.items(1)?;
        allocation.bytes(length)?;
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|error| Error::Allocation {
            operation: "sidecar allocation",
            source: error,
        })?;
    let mut file = fs::File::open(path).map_err(|source| Error::Io {
        operation: "open compiler sidecar",
        path: path.to_path_buf(),
        source,
    })?;
    bytes.resize(length, 0);
    if let Err(source) = file.read_exact(&mut bytes) {
        if source.kind() == std::io::ErrorKind::UnexpectedEof {
            return Err(extraction(
                "compiler-sidecar-read-drift",
                &path.display().to_string(),
            ));
        }
        return Err(Error::Io {
            operation: "read compiler sidecar",
            path: path.to_path_buf(),
            source,
        });
    }
    let mut extra = [0_u8; 1];
    let extra = file.read(&mut extra).map_err(|source| Error::Io {
        operation: "probe compiler sidecar growth",
        path: path.to_path_buf(),
        source,
    })?;
    if extra != 0 {
        return Err(extraction(
            "compiler-sidecar-read-drift",
            &path.display().to_string(),
        ));
    }
    Ok(bytes.into_boxed_slice())
}

/// Join one fragment into the sidecar document, charging its bytes.
fn append(bytes: &mut Vec<u8>, value: &[u8], allocation: &mut Allocation) -> Result<()> {
    allocation.bytes(value.len())?;
    bytes
        .try_reserve_exact(value.len())
        .map_err(|error| Error::Allocation {
            operation: "sidecar allocation",
            source: error,
        })?;
    bytes.extend_from_slice(value);
    Ok(())
}

fn append_document_prefix(bytes: &mut Vec<u8>, allocation: &mut Allocation) -> Result<()> {
    append(bytes, b"{\"schema\":", allocation)?;
    let mut decimal = [0_u8; 10];
    let mut cursor = decimal.len();
    let mut schema = protocol::SCHEMA;
    loop {
        cursor = cursor.saturating_sub(1);
        let digit = u8::try_from(schema % 10)
            .map_err(|_| extraction("sidecar-schema-render", "decimal digit exceeded u8"))?;
        decimal[cursor] = b'0' + digit;
        schema /= 10;
        if schema == 0 {
            break;
        }
    }
    append(bytes, &decimal[cursor..], allocation)?;
    append(bytes, b",\"fragments\":[", allocation)
}

fn frame(bytes: &mut Vec<u8>, value: &[u8], allocation: &mut Allocation) -> Result<()> {
    let length = u64::try_from(value.len()).map_err(|_| Error::Extraction {
        code: "identity-frame",
        reason: "identity component exceeded u64".into(),
    })?;
    let additional = 8_usize.saturating_add(value.len());
    allocation.bytes(additional)?;
    bytes
        .try_reserve_exact(additional)
        .map_err(|error| Error::Allocation {
            operation: "identity frame allocation",
            source: error,
        })?;
    bytes.extend_from_slice(&length.to_le_bytes());
    bytes.extend_from_slice(value);
    Ok(())
}

fn exact_hex(field: &'static str, value: &str, length: usize) -> Result<()> {
    if value.len() == length && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(extraction("invalid-probe-handshake", field))
    }
}

fn limited(resource: &'static str, limit: usize, actual: usize) -> Result<()> {
    if actual <= limit {
        Ok(())
    } else {
        Err(Error::Limit {
            resource,
            limit,
            actual,
        })
    }
}

fn extraction(code: &'static str, reason: &str) -> Error {
    Error::Extraction {
        code,
        reason: reason.into(),
    }
}

#[cfg(test)]
mod preparation;

#[cfg(test)]
mod validation;

/// Every handshake field but the run's nonce and argument digest, the unit
/// correlation, and the artifact's path, bytes, freshness and SVH.
/// Loaded and external crates keep their name, `StableCrateId` and
/// artifact count, not their paths.
fn semantic_handshake(handshake: &protocol::Handshake) -> serde_json::Value {
    let crates = |crates: &[protocol::ExternalCrate]| {
        crates
            .iter()
            .map(|item| {
                serde_json::json!([item.crate_name, item.stable_crate_id, item.artifacts.len()])
            })
            .collect::<Vec<_>>()
    };
    let package = &handshake.package;
    let artifact = &handshake.artifact;
    serde_json::json!({
        "schema": handshake.schema,
        "package": [package.cargo_id, package.name, package.version, package.source],
        "root": format!("{:?}", handshake.root),
        "target": handshake.target,
        "target_kind": handshake.target_kind,
        "target_kinds": handshake.target_kinds,
        "crate_types": handshake.crate_types,
        "crate_name": handshake.crate_name,
        "edition": handshake.edition,
        "profile": handshake.profile,
        "compilation": format!("{:?}", handshake.compilation),
        "host": handshake.host,
        "selected_target": handshake.selected_target,
        "features": handshake.features,
        "compiler_commit": handshake.compiler_commit,
        "unit_key": handshake.unit_key,
        "dependencies": handshake.dependencies,
        "artifact": [artifact.profile, artifact.stable_crate_id, artifact.probe_alias],
        "sysroot": handshake.sysroot.iter().map(|sysroot| serde_json::json!([
            sysroot.compiler_commit,
            sysroot.selected_target,
            sysroot.crate_name,
            sysroot.stable_crate_id,
        ])).collect::<Vec<_>>(),
        "loaded_crates": crates(&handshake.loaded_crates),
        "external_crates": crates(&handshake.external_crates),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::Path;

    use sha2::{Digest as _, Sha256};

    use super::{
        append, append_document_prefix, join_path, run_nonce, temporary_path, Capture, ExternalJoin,
    };
    use crate::cargo::{self, Limits};
    use crate::extract::{protocol, Allocation, InvocationAuthority, Invocations};
    use crate::input::{ArtifactAuthority, ArtifactJoin};
    use crate::Error;

    /// Crates whose tables lack a unit the demand reaches are probed
    /// alone, as crates with no table are, while the rest replay: one
    /// demand round of iced's crates no longer probes all 178 crates.
    #[test]
    fn crates_whose_tables_lack_the_demand_are_probed_alone() {
        let crates = Box::from([Box::from("iced_core")]);
        let lacking = super::Unreplayed::Lacking(Box::clone(&crates));
        assert_eq!(lacking.narrowed(), Some(&*crates));
        let missing = super::Unreplayed::Missing(Box::clone(&crates));
        assert_eq!(missing.narrowed(), Some(&*crates));
        assert_eq!(super::Unreplayed::Unanswered.narrowed(), None);
        assert_eq!(super::Unreplayed::Changed(crates).narrowed(), None);
    }

    /// An edited member is probed with the crates whose tables don't
    /// answer, while every other crate replays: no edit probes every
    /// dependency (#1794).
    #[test]
    fn an_edited_crate_is_probed_alone_with_the_crates_lacking_a_table() {
        let narrowed: Box<[Box<str>]> = Box::from([Box::from("app 0.1.0"), Box::from("libc")]);
        let edited = super::Unreplayed::Edited {
            changed: Box::from([Box::from("app")]),
            narrowed: Box::clone(&narrowed),
        };
        assert_eq!(edited.narrowed(), Some(&*narrowed));
        assert!(edited.edited());
        assert!(super::Unreplayed::Changed(Box::from([Box::from("app")])).edited());
        assert!(!super::Unreplayed::Lacking(Box::clone(&narrowed)).edited());
        assert!(!super::Unreplayed::Missing(narrowed).edited());
        assert!(!super::Unreplayed::Unanswered.edited());
    }

    #[test]
    fn graph_artifact_hash_streams_and_keeps_original_refusals() {
        let root =
            std::env::temp_dir().join(format!("rawr-stream-artifact-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let path = root.join("libfixture.rmeta");
        let bytes = vec![93_u8; 2 * 64 * 1024 + 17];
        fs::write(&path, &bytes).unwrap();
        // Artifact bytes are streamed, not owned by the extraction decoder.
        let mut allocation = Allocation::with_limits(0, 0);
        let observed = super::artifact_digest(&path, &mut allocation, true).unwrap();
        assert_eq!(
            observed,
            (bytes.len() as u64, Sha256::digest(&bytes).into())
        );
        assert_eq!(allocation.usage(), (0, 0));
        // An unchanged artifact reuses its digest without a read; a new
        // status-change time gives it a new identity that is read again.
        assert_eq!(
            super::artifact_digest(&path, &mut allocation, true).unwrap(),
            observed
        );
        fs::set_permissions(&path, fs::metadata(&path).unwrap().permissions()).unwrap();
        // A new identity streams the artifact again and charges its content
        // bytes plus the EOF probe.
        assert_eq!(
            super::artifact_digest(&path, &mut allocation, true).unwrap(),
            observed
        );
        let linked = root.join("linked.rmeta");
        fs::hard_link(&path, &linked).unwrap();
        assert!(super::artifact_digest(&path, &mut allocation, true).is_err());
        fs::remove_file(&linked).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&path, &linked).unwrap();
            assert!(super::artifact_digest(&linked, &mut allocation, true).is_err());
        }
        fs::remove_dir_all(&root).unwrap();
    }

    fn authority(key: &str, package: &str) -> ArtifactAuthority {
        ArtifactAuthority {
            semantic_key: key.into(),
            package_id: package.into(),
            target: "/target/libdep.rmeta".into(),
            target_kinds: Box::from([Box::<str>::from("lib")]),
            crate_types: Box::from([Box::<str>::from("rlib")]),
            crate_name: "dep".into(),
            features: Box::default(),
        }
    }

    fn code(error: Error) -> &'static str {
        match error {
            Error::Extraction { code, .. } => code,
            other => panic!("expected extraction error, got {other:?}"),
        }
    }

    #[test]
    fn ambiguous_and_split_external_authority_are_fatal() {
        let ambiguous = ExternalJoin::default()
            .observe(ArtifactJoin::Ambiguous, "/target/libdep.rmeta")
            .expect_err("an ambiguous Cargo artifact cannot become path-local");
        assert_eq!(code(ambiguous), "ambiguous-external-artifact-join");

        let mut split = ExternalJoin::default();
        split
            .observe(
                ArtifactJoin::Available(authority("unit-a", "dep 1.0.0")),
                "/target/libdep.rmeta",
            )
            .expect("the first exact Cargo authority is admissible");
        let split = split
            .observe(
                ArtifactJoin::Available(authority("unit-b", "dep 2.0.0")),
                "/target/libdep.rlib",
            )
            .expect_err("two Cargo authorities cannot become path-local");
        assert_eq!(code(split), "split-external-crate-authority");
    }

    #[test]
    fn missing_is_only_local_when_every_artifact_has_zero_join() {
        let mut missing = ExternalJoin::default();
        missing
            .observe(ArtifactJoin::Missing, "/target/libdep.rmeta")
            .expect("a pure zero join remains path-local evidence");
        assert!(missing.authority.is_none());

        let partial = missing
            .observe(
                ArtifactJoin::Available(authority("unit-a", "dep 1.0.0")),
                "/target/libdep.rlib",
            )
            .expect_err("a split missing/available join is fatal");
        assert_eq!(code(partial), "partial-external-crate-authority");
    }

    #[test]
    fn fixed_control_paths_and_temporary_path_have_exact_cumulative_boundaries() {
        fn paths(allocation: &mut Allocation) -> crate::Result<()> {
            let root = join_path(Path::new("/cache"), Path::new("extraction"), allocation)?;
            let active = join_path(&root, Path::new("active"), allocation)?;
            let plan = join_path(&active, Path::new("plan.json"), allocation)?;
            let _protocol = join_path(&active, Path::new("protocol"), allocation)?;
            let _probe = join_path(&active, Path::new("probe.rs"), allocation)?;
            let _temporary = temporary_path(&plan, allocation)?;
            Ok(())
        }

        let mut measured = Allocation::with_limits(usize::MAX, usize::MAX);
        paths(&mut measured).expect("the fixed path fanout is measurable");
        let (items, bytes) = measured.usage();
        let mut exact = Allocation::with_limits(items, bytes);
        paths(&mut exact).expect("the exact fixed path boundary accepts");
        assert_eq!(exact.usage(), (items, bytes));
        // One short of the cumulative charge still completes the fixed
        // path fanout and records the crossed axis at its truthful high water.
        let mut item_short = Allocation::with_limits(items - 1, usize::MAX);
        paths(&mut item_short).expect("an item target records instead of refusing");
        assert_eq!(item_short.usage(), (items, bytes));
        assert!(!item_short.is_refused());
        let mut byte_short = Allocation::with_limits(usize::MAX, bytes - 1);
        paths(&mut byte_short).expect("a byte target records instead of refusing");
        assert_eq!(byte_short.usage(), (items, bytes));
        assert!(!byte_short.is_refused());
        // Terminal only through a genuine cause: a latched account owns no path.
        assert!(matches!(
            paths(&mut Allocation::refused()),
            Err(Error::Api(rawr_import_model::api::Error::Refused { operation }))
                if operation == crate::extract::REFUSED_ACCOUNT_OPERATION
        ));
    }

    #[test]
    fn attempt_reads_preserve_original_accounts_at_exact_and_short_floors() {
        let path =
            std::env::temp_dir().join(format!("rawr-attempt-account-{}", std::process::id()));
        fs::write(&path, b"attempt").unwrap();
        let length = 7;
        let mut allocation = Allocation::with_limits(usize::MAX, usize::MAX);
        allocation.items(1).unwrap();
        allocation.bytes(3).unwrap();
        let bytes = super::read_attempts(&path, &mut allocation).unwrap();
        assert_eq!(&*bytes, b"attempt");
        assert_eq!(allocation.usage(), (2, length + 3));
        // Terminal only through a genuine cause: a latched account reads nothing.
        assert!(matches!(
            super::read_attempts(&path, &mut Allocation::refused()),
            Err(Error::Api(rawr_import_model::api::Error::Refused { operation }))
                if operation == crate::extract::REFUSED_ACCOUNT_OPERATION
        ));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn repeated_control_and_sidecar_reads_charge_one_allocation() {
        let root = std::env::temp_dir().join(format!(
            "rawr-probe-replay-account-{}-{:?}",
            std::process::id(),
            std::thread::current().id(),
        ));
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let control = root.join("plan.json");
        let sidecar = root.join("sidecar.json");
        fs::write(&control, b"control").unwrap();
        fs::write(&sidecar, b"sidecar").unwrap();
        let digest = |bytes: &[u8]| <[u8; 32]>::from(Sha256::digest(bytes));
        let limits = Limits::standard();
        let mut capture = Capture {
            search: None,
            namespace: None,
            document: protocol::Document {
                schema: protocol::SCHEMA,
                fragments: Vec::new(),
            },
            deferred: false,
            invocations: Invocations {
                authority: InvocationAuthority {
                    expected: BTreeMap::new(),
                    external_units: BTreeMap::new(),
                },
                allocation: Allocation::new(&limits),
            },
            sidecars: Box::from([(sidecar, digest(b"sidecar"))]),
            controls: Box::from([(control, digest(b"control"))]),
            artifacts: Box::default(),
            owned: true,
            sharing: super::Sharing::default(),
            reuse: None,
            expansion: super::Expansion::default(),
        };
        capture.revalidate(&limits).unwrap();
        capture.revalidate(&limits).unwrap();
        assert_eq!(capture.invocations.allocation.usage(), (4, 28));
        capture.revalidate(&limits).unwrap();
        assert_eq!(capture.invocations.allocation.usage(), (6, 42));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn moved_document_keeps_control_sidecar_and_artifact_revalidation_fail_closed() {
        let root = std::env::temp_dir().join(format!(
            "rawr-revalidation-{}-{:?}",
            std::process::id(),
            std::thread::current().id(),
        ));
        fs::create_dir_all(&root).expect("the revalidation root is created");
        let control = root.join("plan.json");
        let sidecar = root.join("sidecar.json");
        let artifact = root.join("libfixture.rmeta");
        fs::write(&control, b"control").expect("the control fixture is written");
        fs::write(&sidecar, b"sidecar").expect("the sidecar fixture is written");
        fs::write(&artifact, b"artifact").expect("the artifact fixture is written");
        let digest = |bytes: &[u8]| <[u8; 32]>::from(Sha256::digest(bytes));
        let limits = Limits::standard();
        let capture = || Capture {
            search: None,
            namespace: None,
            document: protocol::Document {
                schema: protocol::SCHEMA,
                fragments: Vec::new(),
            },
            deferred: false,
            invocations: Invocations {
                authority: InvocationAuthority {
                    expected: BTreeMap::new(),
                    external_units: BTreeMap::new(),
                },
                allocation: Allocation::new(&limits),
            },
            sidecars: Box::from([(sidecar.clone(), digest(b"sidecar"))]),
            controls: Box::from([(control.clone(), digest(b"control"))]),
            artifacts: Box::from([(artifact.clone(), 8, digest(b"artifact"))]),
            owned: false,
            sharing: super::Sharing::default(),
            reuse: None,
            expansion: super::Expansion::default(),
        };

        capture()
            .revalidate(&limits)
            .expect("untouched evidence revalidates");
        fs::write(&control, b"changed").expect("the control fixture is tampered");
        assert_eq!(
            code(
                capture()
                    .revalidate(&limits)
                    .expect_err("control drift rejects")
            ),
            "metadata-probe-control-drift",
        );
        fs::write(&control, b"control").expect("the control fixture is restored");
        fs::write(&sidecar, b"changed").expect("the sidecar fixture is tampered");
        assert_eq!(
            code(
                capture()
                    .revalidate(&limits)
                    .expect_err("sidecar drift rejects")
            ),
            "compiler-sidecar-drift",
        );
        fs::write(&sidecar, b"sidecar").expect("the sidecar fixture is restored");
        fs::write(&artifact, b"artifacx").expect("the artifact fixture is tampered");
        assert_eq!(
            code(
                capture()
                    .revalidate(&limits)
                    .expect_err("artifact drift rejects")
            ),
            "selected-artifact-drift",
        );
        fs::remove_dir_all(root).expect("the revalidation root is removed");
    }

    /// A sealed replay reads only the handshakes; the complete document
    /// is decoded on demand from the same digest-checked sidecars.
    #[test]
    fn deferred_capture_decodes_digest_checked_sidecars_on_demand() {
        let root = std::env::temp_dir().join(format!("rawr-deferred-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let sidecar = root.join("unit.json");
        let id = "1".repeat(64);
        let fragment = serde_json::json!({
            "handshake": {
                "schema": protocol::SCHEMA,
                "package": {"cargo_id": "a 0.1.0", "name": "a", "version": "0.1.0", "source": "path+a"},
                "root": {"kind": "selected", "aliases": ["a"]},
                "target": "a", "target_kind": "lib", "target_kinds": ["lib"],
                "crate_types": ["lib"], "crate_name": "a", "edition": "2021", "profile": "dev",
                "compilation": "target", "host": "h", "selected_target": "h", "features": [],
                "probe_arguments_digest": id, "compiler_commit": "c", "invocation_nonce": id,
                "unit_correlation": id, "unit_key": "a", "dependencies": [],
                "artifact": {"path": "a", "length": 1, "digest": "d", "profile": "dev",
                    "fresh": true, "crate_hash": "x", "stable_crate_id": "y", "probe_alias": "a"},
                "sysroot": [], "loaded_crates": [], "external_crates": [],
            },
            "bindings": [], "roots": [], "definitions": [], "implementations": [],
            "scalar_predicate_proofs": [], "index": [],
        });
        let bytes = serde_json::to_vec(&fragment).unwrap();
        fs::write(&sidecar, &bytes).unwrap();
        let limits = Limits::standard();
        let mut allocation = Allocation::new(&limits);
        let mut document = Vec::new();
        append_document_prefix(&mut document, &mut allocation).unwrap();
        append(&mut document, &bytes, &mut allocation).unwrap();
        append(&mut document, b"]}", &mut allocation).unwrap();
        let full = protocol::decode(&document, &limits).unwrap();
        let handshakes = protocol::decode_handshakes(&document).unwrap();
        assert_eq!(handshakes, full);
        let capture = |digest: [u8; 32]| Capture {
            search: None,
            namespace: None,
            document: handshakes.clone(),
            deferred: true,
            invocations: Invocations {
                authority: InvocationAuthority {
                    expected: BTreeMap::new(),
                    external_units: BTreeMap::new(),
                },
                allocation: Allocation::new(&limits),
            },
            sidecars: Box::from([(sidecar.clone(), digest)]),
            controls: Box::default(),
            artifacts: Box::default(),
            owned: false,
            sharing: super::Sharing::default(),
            reuse: None,
            expansion: super::Expansion::default(),
        };
        let digest = <[u8; 32]>::from(Sha256::digest(&bytes));
        let (decoded, _) = capture(digest).into_parts(&limits).unwrap();
        assert_eq!(decoded, full);
        let Err(Error::Extraction { code, .. }) = capture([0; 32]).into_parts(&limits) else {
            panic!("a drifted sidecar must not decode");
        };
        assert_eq!(code, "compiler-sidecar-drift");
        fs::remove_dir_all(root).unwrap();
    }

    /// A sidecar's semantic key ignores the run's nonce, argument
    /// digest, artifact path, bytes and SVH, and follows its body and its
    /// semantic handshake fields.
    #[test]
    fn semantic_sidecars_follow_the_body_and_semantic_handshake_only() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/test-scratch")
            .join(format!("semantic-sidecars-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let sidecar = root.join("unit.json");
        let limits = Limits::standard();
        let handshake = |nonce: &str, crate_hash: &str, crate_name: &str| {
            serde_json::json!({
                "schema": protocol::SCHEMA,
                "package": {"cargo_id": "a 0.1.0", "name": "a", "version": "0.1.0", "source": "path+a"},
                "root": {"kind": "selected", "aliases": ["a"]},
                "target": "a", "target_kind": "lib", "target_kinds": ["lib"],
                "crate_types": ["lib"], "crate_name": crate_name, "edition": "2021", "profile": "dev",
                "compilation": "target", "host": "h", "selected_target": "h", "features": [],
                "probe_arguments_digest": nonce, "compiler_commit": "c", "invocation_nonce": nonce,
                "unit_correlation": nonce, "unit_key": "a", "dependencies": [],
                "artifact": {"path": nonce, "length": 1, "digest": nonce, "profile": "dev",
                    "fresh": true, "crate_hash": crate_hash, "stable_crate_id": "y", "probe_alias": "a"},
                "sysroot": [], "loaded_crates": [{"crate_name": "b", "stable_crate_id": "z",
                    "artifacts": [nonce]}], "external_crates": [],
            })
        };
        // The driver writes the handshake first, then the body's fields.
        let driver = |handshake: serde_json::Value, body: &str| {
            format!("{{\"handshake\":{handshake},\"ids\":[],\"reachable\":[],\"definitions\":[{body}],\"implementations\":[],\"scalar_predicate_proofs\":[],\"index\":[]}}")
                .into_bytes()
        };
        let key = |bytes: &[u8], digest: Option<[u8; 32]>| {
            fs::write(&sidecar, bytes).unwrap();
            Capture {
                search: None,
                namespace: None,
                document: protocol::Document {
                    schema: protocol::SCHEMA,
                    fragments: Vec::new(),
                },
                deferred: true,
                invocations: Invocations {
                    authority: InvocationAuthority {
                        expected: BTreeMap::new(),
                        external_units: BTreeMap::new(),
                    },
                    allocation: Allocation::new(&limits),
                },
                sidecars: Box::from([(
                    sidecar.clone(),
                    digest.unwrap_or_else(|| Sha256::digest(bytes).into()),
                )]),
                controls: Box::default(),
                artifacts: Box::default(),
                owned: false,
                sharing: super::Sharing::default(),
                reuse: None,
                expansion: super::Expansion::default(),
            }
            .sidecars()
            .semantic()
        };
        let first = key(&driver(handshake("n1", "h1", "a"), ""), None).expect("a driver sidecar");
        assert_eq!(first.len(), 1);
        let rerun = key(&driver(handshake("n2", "h2", "a"), ""), None).expect("a later run");
        assert_eq!(
            first, rerun,
            "nonce, paths, artifact bytes and SVH are not semantic"
        );
        let body = key(&driver(handshake("n1", "h1", "a"), "1"), None).unwrap();
        assert_eq!(body[0].0, first[0].0);
        assert_ne!(body[0].1, first[0].1, "a body change changes the key");
        let named = key(&driver(handshake("n1", "h1", "b"), ""), None).unwrap();
        assert_ne!(
            named[0].0, first[0].0,
            "a semantic handshake field changes the key"
        );
        let reordered = serde_json::to_vec(&serde_json::json!({
            "handshake": handshake("n1", "h1", "a"), "bindings": [], "roots": [], "definitions": [],
            "implementations": [], "scalar_predicate_proofs": [], "index": [],
        }))
        .unwrap();
        assert!(
            key(&reordered, None).is_none(),
            "only the driver's layout is keyed"
        );
        let bytes = driver(handshake("n1", "h1", "a"), "");
        assert!(
            key(&bytes, Some([0; 32])).is_none(),
            "a drifted sidecar is not keyed"
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// Read across cores, the sidecars' semantic keys are the ones a loop
    /// over them gives, in plan order, and one drifted sidecar fails both.
    #[test]
    fn semantic_sidecars_on_many_workers_are_those_of_one() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/test-scratch")
            .join(format!("semantic-sidecars-workers-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let sidecar = |index: usize| {
            let handshake = serde_json::json!({
                "schema": protocol::SCHEMA,
                "package": {"cargo_id": format!("c{index} 0.1.0"), "name": format!("c{index}"),
                    "version": "0.1.0", "source": "path+c"},
                "root": {"kind": "selected", "aliases": [format!("c{index}")]},
                "target": "c", "target_kind": "lib", "target_kinds": ["lib"],
                "crate_types": ["lib"], "crate_name": format!("c{index}"), "edition": "2021",
                "profile": "dev", "compilation": "target", "host": "h", "selected_target": "h",
                "features": [], "probe_arguments_digest": "n", "compiler_commit": "c",
                "invocation_nonce": "n", "unit_correlation": format!("u{index}"),
                "unit_key": format!("k{index}"), "dependencies": [],
                "artifact": {"path": "a", "length": 1, "digest": "d", "profile": "dev",
                    "fresh": true, "crate_hash": "h", "stable_crate_id": "y", "probe_alias": "a"},
                "sysroot": [], "loaded_crates": [], "external_crates": [],
            });
            // Bodies of uneven size, so the workers finish out of order.
            let body = "1,".repeat(index % 7 * 1000);
            let bytes = format!(
                "{{\"handshake\":{handshake},\"ids\":[],\"reachable\":[],\"definitions\":[{body}0],\"implementations\":[],\"scalar_predicate_proofs\":[],\"index\":[]}}"
            )
            .into_bytes();
            let path = root.join(format!("unit-{index}.json"));
            fs::write(&path, &bytes).unwrap();
            (path, <[u8; 32]>::from(Sha256::digest(&bytes)))
        };
        let sidecars = super::Sidecars((0..64).map(sidecar).collect());
        let serial = sidecars.semantic_on(1).expect("every sidecar is keyed");
        assert_eq!(serial.len(), 64);
        assert_eq!(sidecars.semantic_on(8), Some(serial));
        let mut drifted = sidecars.0.to_vec();
        drifted[40].1 = [0; 32];
        let drifted = super::Sidecars(drifted.into_boxed_slice());
        assert!(drifted.semantic_on(1).is_none());
        assert!(drifted.semantic_on(8).is_none());
        fs::remove_dir_all(root).unwrap();
    }

    /// Sidecar documents append and read without a JSON bound.
    #[test]
    fn sidecar_documents_append_and_read_unbounded() {
        assert_eq!(
            rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
            256 * 1024 * 1024
        );
        let mut allocation = Allocation::new(&Limits::standard());
        let mut bytes = Vec::new();
        append(&mut bytes, b"]}", &mut allocation).expect("the document appends");
        assert_eq!(bytes, b"]}");
        assert!(!allocation.is_refused());

        let root = std::env::temp_dir().join(format!(
            "rawr-sidecar-physical-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("fragment.json");
        fs::write(&path, b"{}\n").unwrap();
        let read = super::read_bounded_with_graph(&path, Some(&mut allocation))
            .expect("the sidecar reads");
        assert_eq!(&*read, b"{}\n");
        fs::remove_dir_all(root).unwrap();
    }

    /// Artifact hashing in namespace capture and validation streams the file
    /// with no read limit, so neither the JSON target nor any capture bound
    /// can refuse a compiler artifact.
    #[test]
    fn artifact_hashing_has_no_read_limit() {
        let root = std::env::temp_dir().join(format!(
            "rawr-artifact-physical-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let path = root.join("libfixture.rmeta");
        let bytes = vec![41_u8; 4096];
        fs::write(&path, &bytes).unwrap();
        let mut limits = Limits::standard();
        limits.json_bytes = 1;
        let mut allocation = Allocation::new(&limits);
        assert_eq!(
            super::artifact_digest(&path, &mut allocation, true).unwrap(),
            (bytes.len() as u64, Sha256::digest(&bytes).into())
        );
        let roots = vec![root.clone()];
        super::namespace::Snapshot::capture(
            &roots,
            &[],
            &mut allocation,
            &crate::node::GraphBudget::new(),
        )
        .expect("a candidate above the JSON target captures");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn capture_document_prefix_uses_the_decoder_schema_authority() {
        let limits = Limits::standard();
        let mut allocation = Allocation::new(&limits);
        let mut bytes = Vec::new();
        append_document_prefix(&mut bytes, &mut allocation).expect("the Capture prefix is bounded");
        append(&mut bytes, b"]}", &mut allocation).expect("the empty Capture document closes");
        let decoded = protocol::decode(&bytes, &limits)
            .expect("the Capture encoder and protocol decoder share one schema authority");
        assert_eq!(decoded.schema, protocol::SCHEMA);

        let stale = format!(
            "{{\"schema\":{},\"fragments\":[]}}",
            protocol::SCHEMA.saturating_sub(1)
        );
        assert_eq!(
            code(protocol::decode(stale.as_bytes(), &limits).expect_err("schema drift rejects")),
            "unknown-sidecar-schema",
        );
    }

    #[test]
    fn run_nonce_is_semantic_and_stable_across_process_local_state() {
        let limits = Limits::standard();
        let graph = cargo::digest(b"unit graph");
        let nonce = |graph, commit: &str, target: &str| {
            run_nonce(graph, commit, target, &mut Allocation::new(&limits))
                .expect("the semantic run nonce seals")
        };
        let expected = nonce(graph, "compiler", "aarch64-apple-darwin");
        assert_eq!(nonce(graph, "compiler", "aarch64-apple-darwin"), expected);
        assert_ne!(
            nonce(
                cargo::digest(b"changed graph"),
                "compiler",
                "aarch64-apple-darwin"
            ),
            expected
        );
        assert_ne!(
            nonce(graph, "changed compiler", "aarch64-apple-darwin"),
            expected
        );
        assert_ne!(
            nonce(graph, "compiler", "x86_64-unknown-linux-gnu"),
            expected
        );
    }
}
