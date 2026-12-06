//! The fresh-process resolution worker and its drivers: a test binary
//! runs it again as a child for each mode, so each run's node hits and
//! misses are a new process's. Its full-DAG mode generates and admits a
//! real runner with the generator its caller links (D1180.5).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::toolchain::Attestation;
use super::{cached, cached_build, cached_locked_with_toolchain, cached_unit_graph};
use crate::node;
use crate::process::{self, ProductionReplay as _, ToolPaths as _};
use crate::{context::Context, metrics};

const ROOT_ENV: &str = "RAWR_RESOLUTION_NODE_ROOT";
const REPORT_ENV: &str = "RAWR_RESOLUTION_NODE_REPORT";
const MODE_ENV: &str = "RAWR_RESOLUTION_NODE_MODE";

/// What one run counted: each node kind's hits, misses and publications,
/// and the processes it launched.
#[derive(Default)]
pub(super) struct Counts {
    pub(super) toolchain_hit: AtomicUsize,
    pub(super) toolchain_miss: AtomicUsize,
    pub(super) resolution_hit: AtomicUsize,
    pub(super) resolution_miss: AtomicUsize,
    pub(super) resolution_published: AtomicUsize,
    pub(super) native_hit: AtomicUsize,
    pub(super) native_miss: AtomicUsize,
    pub(super) native_published: AtomicUsize,
    pub(super) api_hit: AtomicUsize,
    pub(super) api_miss: AtomicUsize,
    pub(super) api_published: AtomicUsize,
    pub(super) facade_hit: AtomicUsize,
    pub(super) facade_miss: AtomicUsize,
    pub(super) facade_published: AtomicUsize,
    pub(super) profile_hit: AtomicUsize,
    pub(super) profile_miss: AtomicUsize,
    pub(super) profile_published: AtomicUsize,
    pub(super) profile_proof_hit: AtomicUsize,
    pub(super) profile_proof_miss: AtomicUsize,
    pub(super) profile_proof_published: AtomicUsize,
    pub(super) generic_hit: AtomicUsize,
    pub(super) generic_miss: AtomicUsize,
    pub(super) generic_published: AtomicUsize,
    pub(super) checked_hit: AtomicUsize,
    pub(super) checked_miss: AtomicUsize,
    pub(super) checked_published: AtomicUsize,
    pub(super) overlay_hit: AtomicUsize,
    pub(super) overlay_miss: AtomicUsize,
    pub(super) overlay_published: AtomicUsize,
    pub(super) runner_hit: AtomicUsize,
    pub(super) runner_miss: AtomicUsize,
    pub(super) runner_published: AtomicUsize,
    pub(super) cargo: AtomicUsize,
    pub(super) cargo_runner: AtomicUsize,
    pub(super) runner_process: AtomicUsize,
    pub(super) admitted: AtomicUsize,
    pub(super) processes: AtomicUsize,
}

impl metrics::Sink for Counts {
    fn node(&self, kind: metrics::NodeKind, event: metrics::NodeEvent) {
        let counter = match (kind, event) {
            (metrics::NodeKind::Toolchain, metrics::NodeEvent::ValidatedHit) => {
                Some(&self.toolchain_hit)
            }
            (metrics::NodeKind::Toolchain, metrics::NodeEvent::ExecutedMiss) => {
                Some(&self.toolchain_miss)
            }
            (metrics::NodeKind::Resolution, metrics::NodeEvent::ValidatedHit) => {
                Some(&self.resolution_hit)
            }
            (metrics::NodeKind::Resolution, metrics::NodeEvent::ExecutedMiss) => {
                Some(&self.resolution_miss)
            }
            (metrics::NodeKind::Resolution, metrics::NodeEvent::Published) => {
                Some(&self.resolution_published)
            }
            (metrics::NodeKind::NativeProduct, metrics::NodeEvent::ValidatedHit) => {
                Some(&self.native_hit)
            }
            (metrics::NodeKind::NativeProduct, metrics::NodeEvent::ExecutedMiss) => {
                Some(&self.native_miss)
            }
            (metrics::NodeKind::NativeProduct, metrics::NodeEvent::Published) => {
                Some(&self.native_published)
            }
            (metrics::NodeKind::Api, metrics::NodeEvent::ValidatedHit) => Some(&self.api_hit),
            (metrics::NodeKind::Api, metrics::NodeEvent::ExecutedMiss) => Some(&self.api_miss),
            (metrics::NodeKind::Api, metrics::NodeEvent::Published) => Some(&self.api_published),
            (metrics::NodeKind::Facade, metrics::NodeEvent::ValidatedHit) => Some(&self.facade_hit),
            (metrics::NodeKind::Facade, metrics::NodeEvent::ExecutedMiss) => {
                Some(&self.facade_miss)
            }
            (metrics::NodeKind::Facade, metrics::NodeEvent::Published) => {
                Some(&self.facade_published)
            }
            (metrics::NodeKind::Profile, metrics::NodeEvent::ValidatedHit) => {
                Some(&self.profile_hit)
            }
            (metrics::NodeKind::Profile, metrics::NodeEvent::ExecutedMiss) => {
                Some(&self.profile_miss)
            }
            (metrics::NodeKind::Profile, metrics::NodeEvent::Published) => {
                Some(&self.profile_published)
            }
            (metrics::NodeKind::ProfileProof, metrics::NodeEvent::ValidatedHit) => {
                Some(&self.profile_proof_hit)
            }
            (metrics::NodeKind::ProfileProof, metrics::NodeEvent::ExecutedMiss) => {
                Some(&self.profile_proof_miss)
            }
            (metrics::NodeKind::ProfileProof, metrics::NodeEvent::Published) => {
                Some(&self.profile_proof_published)
            }
            (metrics::NodeKind::Generic, metrics::NodeEvent::ValidatedHit) => {
                Some(&self.generic_hit)
            }
            (metrics::NodeKind::Generic, metrics::NodeEvent::ExecutedMiss) => {
                Some(&self.generic_miss)
            }
            (metrics::NodeKind::Generic, metrics::NodeEvent::Published) => {
                Some(&self.generic_published)
            }
            (metrics::NodeKind::Checked, metrics::NodeEvent::ValidatedHit) => {
                Some(&self.checked_hit)
            }
            (metrics::NodeKind::Checked, metrics::NodeEvent::ExecutedMiss) => {
                Some(&self.checked_miss)
            }
            (metrics::NodeKind::Checked, metrics::NodeEvent::Published) => {
                Some(&self.checked_published)
            }
            (metrics::NodeKind::Overlay, metrics::NodeEvent::ValidatedHit) => {
                Some(&self.overlay_hit)
            }
            (metrics::NodeKind::Overlay, metrics::NodeEvent::ExecutedMiss) => {
                Some(&self.overlay_miss)
            }
            (metrics::NodeKind::Overlay, metrics::NodeEvent::Published) => {
                Some(&self.overlay_published)
            }
            (metrics::NodeKind::Runner, metrics::NodeEvent::ValidatedHit) => Some(&self.runner_hit),
            (metrics::NodeKind::Runner, metrics::NodeEvent::ExecutedMiss) => {
                Some(&self.runner_miss)
            }
            (metrics::NodeKind::Runner, metrics::NodeEvent::Published) => {
                Some(&self.runner_published)
            }
            _ => None,
        };
        if let Some(counter) = counter {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn process(&self, kind: metrics::ProcessKind) {
        if kind == metrics::ProcessKind::CargoResolution {
            self.cargo.fetch_add(1, Ordering::Relaxed);
        }
        if kind == metrics::ProcessKind::CargoRunner {
            self.cargo_runner.fetch_add(1, Ordering::Relaxed);
        }
        if kind == metrics::ProcessKind::Runner {
            self.runner_process.fetch_add(1, Ordering::Relaxed);
        }
        self.processes.fetch_add(1, Ordering::Relaxed);
    }

    fn milestone(&self, milestone: metrics::Milestone, _observed_ns: Option<u64>) {
        if milestone == metrics::Milestone::Admitted {
            self.admitted.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn runner_owned(&self, _owned: &metrics::runner::Owned) {}
    fn scope_opened(&self) {}
    fn scope_joined(&self) {}
}
struct CachedProfileChecked;
struct CachedProfileDefinition;

impl rawr_import_model::profile::Checked for CachedProfileChecked {
    fn profile_fingerprint(&self) -> [u8; 32] {
        [7; 32]
    }
}

impl rawr_import_model::profile::Definition<CachedProfileChecked> for CachedProfileDefinition {
    fn identity(&self) -> rawr_import_model::profile::Identity {
        rawr_import_model::profile::Identity::new("rawr.profile.fresh-process")
    }

    fn version(&self) -> rawr_import_model::profile::Version {
        rawr_import_model::profile::Version::new(1)
    }

    fn classify(
        &self,
        _graph: &rawr_import_model::api::Graph,
        _output: &mut rawr_import_model::profile::contract::Builder<'_>,
    ) -> Result<(), rawr_import_model::profile::Error> {
        Ok(())
    }

    fn demand(
        &self,
        _contract: &rawr_import_model::profile::Contract,
        _checked: &CachedProfileChecked,
        _output: &mut rawr_import_model::profile::demand::Builder<'_>,
    ) -> Result<(), rawr_import_model::profile::Error> {
        Ok(())
    }

    fn generate(
        &self,
        _demand: &rawr_import_model::profile::Demand,
        _output: &mut rawr_import_model::profile::demand::Generator<'_>,
    ) -> Result<(), rawr_import_model::profile::Error> {
        Ok(())
    }
}

fn runner_snapshot(
    limits: &super::super::Limits,
) -> (
    rawr_import_model::surface::Snapshot,
    rawr_import_model::supervisor::snapshot::Bytes,
) {
    const ENTRY: &str = "application.rs";
    const SOURCE: &[u8] = b"full cached owner DAG";
    let mut snapshot = rawr_import_model::surface::Snapshot::builder(limits);
    snapshot
        .entry(ENTRY)
        .expect("the full-DAG snapshot entry is bounded");
    snapshot
        .file(ENTRY, SOURCE)
        .expect("the full-DAG snapshot source is bounded");
    let snapshot = snapshot.seal().expect("the full-DAG snapshot seals");

    let mut transport = rawr_import_model::supervisor::snapshot::Bytes::capture(limits);
    transport
        .entry(ENTRY)
        .expect("the full-DAG transport entry is bounded");
    transport
        .file(ENTRY, SOURCE)
        .expect("the full-DAG transport source is bounded");
    let transport = transport
        .bind(snapshot)
        .expect("the full-DAG transport matches its snapshot");
    (snapshot, transport)
}

/// Run the mode the environment names over the fixture under its root and
/// write the run's counts to its report. The full-DAG mode, `runner-chain`,
/// generates its runner with `generator`, the one its caller links, and
/// takes none in a pipeline that links no generator.
///
/// # Panics
///
/// The environment names no root, report or mode, a node fails, or the
/// mode is `runner-chain` and there is no `generator`.
pub fn run(generator: Option<crate::bridge::Generator<()>>) {
    let root =
        PathBuf::from(std::env::var_os(ROOT_ENV).expect("the worker receives its fixture root"));
    let report_path =
        PathBuf::from(std::env::var_os(REPORT_ENV).expect("the worker receives its report path"));
    let mode = std::env::var(MODE_ENV).expect("the worker receives its mode");
    let environment = super::super::config::Environment::capture()
        .expect("the worker environment captures")
        .removing(ROOT_ENV)
        .expect("the root control is excluded")
        .removing(REPORT_ENV)
        .expect("the report control is excluded")
        .removing(MODE_ENV)
        .expect("the mode control is excluded")
        .setting(
            "CARGO_HOME",
            root.join("cargo-home")
                .to_str()
                .expect("the Cargo home is Unicode"),
        )
        .expect("the Cargo home is sealed");
    let context = Context::capture(
        &root.join("project"),
        environment,
        super::super::toolchain::HOST,
        &super::super::Limits::standard(),
    )
    .expect("the resolution context seals");
    let counts = Arc::new(Counts::default());
    let scope = metrics::Scope::transform(Arc::clone(&counts) as Arc<dyn metrics::Sink>)
        .expect("the worker installs its metric sink");
    let toolchain = super::super::toolchain::cached(&context, counts.as_ref())
        .expect("the toolchain parent validates");
    if mode == "resolution" {
        let resolved =
            cached(&context, &toolchain, counts.as_ref()).expect("the leaf resolution validates");
        assert!(!resolved.value().canonical().is_empty());
    } else if mode == "chain"
        || mode == "build-chain"
        || mode == "api-chain"
        || mode == "facade-chain"
        || mode == "profile-chain"
        || mode == "runner-chain"
    {
        let manifest = context.project().join("Cargo.toml");
        let lock = context.project().join("Cargo.lock");
        let target = context.project().join("target");
        let metadata = cached_locked_with_toolchain(
            &context,
            &toolchain,
            b"fresh-process-locked-metadata/v1",
            &manifest,
            &lock,
            &target,
            counts.as_ref(),
            || execute_leaf_metadata(&context, &toolchain, &manifest, &target),
        )
        .expect("the path-bound metadata node validates");
        let unit = cached_unit_graph(
            &context,
            &metadata,
            b"fresh-process-unit-graph/v1",
            counts.as_ref(),
            || execute_leaf_unit_graph(&context, &toolchain, &manifest, &target),
        )
        .expect("the parented unit-graph node validates");
        assert!(!metadata.value().raw().is_empty());
        assert!(!unit.value().raw().is_empty());
        if mode == "build-chain"
            || mode == "api-chain"
            || mode == "facade-chain"
            || mode == "profile-chain"
            || mode == "runner-chain"
        {
            let protocol = context.project().join("protocol");
            fs::create_dir_all(&target).expect("the build target exists");
            fs::create_dir_all(&protocol).expect("the protocol root exists");
            let build = cached_build(
                &context,
                &unit,
                b"fresh-process-authoritative-build/v1",
                &target,
                &protocol,
                counts.as_ref(),
                || {
                    let raw = execute_leaf_build(&context, &toolchain, &manifest, &target)?;
                    fs::write(protocol.join("sidecar.json"), b"sidecar\n").map_err(|source| {
                        crate::Error::Io {
                            operation: "write build-chain protocol fixture",
                            path: protocol.join("sidecar.json"),
                            source,
                        }
                    })?;
                    Ok(raw)
                },
            )
            .expect("the authoritative build product validates");
            assert!(!build.value().raw().is_empty());
            assert!(target.join("debug").is_dir());
            assert_eq!(
                fs::read(protocol.join("sidecar.json")).expect("the restored sidecar reads"),
                b"sidecar\n"
            );
            if mode == "api-chain"
                || mode == "facade-chain"
                || mode == "profile-chain"
                || mode == "runner-chain"
            {
                let (api, graph) = crate::api::cached::evaluate(
                    &context,
                    &[42; 32],
                    &crate::extract::Policy::empty()
                        .cache_identity()
                        .expect("fixture policy identity"),
                    &build,
                    counts.as_ref(),
                    |stored| {
                        let limits = super::super::Limits::standard();
                        let mut allocation = crate::extract::Allocation::new(&limits);
                        let context = rawr_import_model::api::Context::fixture();
                        if let crate::api::retained::Basis::Stored(stored) = stored {
                            return stored.replay(&context, Vec::new(), &limits, &mut allocation);
                        }
                        rawr_import_model::api::Graph::seal(
                            &context,
                            Vec::new(),
                            Vec::new(),
                            Vec::new(),
                            Vec::new(),
                            Vec::new(),
                            Vec::new(),
                            Vec::new(),
                            &mut rawr_import_model::api::Account::new(),
                        )
                        .map_err(crate::Error::from)
                    },
                )
                .expect("the captured API graph validates");
                assert!(!graph.canonical_bytes().is_empty());
                if mode == "facade-chain" {
                    let graph = crate::api::fresh::Fresh::evaluated(
                        graph,
                        crate::input::proof::Proof::fixture(),
                        context.clone(),
                        &api,
                    );
                    let contract = graph
                        .classify_evaluated(
                            &rawr_import_model::classify::Policy::standard(),
                            &super::super::Limits::standard(),
                        )
                        .expect("the fixture API graph classifies");
                    let facade = crate::surface::facade::cached::Cached::encode(contract.value())
                        .expect("the facade node validates");
                    assert!(!facade.bytes().is_empty());
                } else if mode == "profile-chain" {
                    let graph = crate::api::fresh::Fresh::evaluated(
                        graph,
                        crate::input::proof::Proof::fixture(),
                        context.clone(),
                        &api,
                    );
                    let profile =
                        crate::profile::cached::classify(&CachedProfileDefinition, &graph)
                            .expect("the profile classification node validates");
                    assert_eq!(
                        profile.value().graph_fingerprint(),
                        graph.value().fingerprint()
                    );
                    let demand = crate::profile::demand::cached::evaluate(
                        &CachedProfileDefinition,
                        &profile,
                        &CachedProfileChecked,
                        None,
                    )
                    .expect("the profile demand node validates");
                    crate::profile::demand::cached::generate(&CachedProfileDefinition, &demand)
                        .expect("the generated profile proof node validates");
                } else if mode == "runner-chain" {
                    let generator = generator.expect(
                        "the full-DAG runner is generated by the generator its caller links",
                    );
                    let limits = super::super::Limits::standard();
                    let graph = crate::api::fresh::Fresh::evaluated(
                        graph,
                        crate::input::proof::Proof::fixture(),
                        context.clone(),
                        &api,
                    );
                    let profile =
                        crate::profile::cached::classify(&CachedProfileDefinition, &graph)
                            .expect("the full-DAG profile classification validates");
                    let contract = graph
                        .classify_evaluated(
                            &rawr_import_model::classify::Policy::standard(),
                            &limits,
                        )
                        .expect("the full-DAG generic classification validates");
                    let facade = crate::surface::facade::cached::Cached::encode(contract.value())
                        .expect("the full-DAG facade validates");
                    let (snapshot, transport) = runner_snapshot(&limits);
                    let checked =
                        crate::checked::evaluate(&contract, &profile, &facade, snapshot, || {
                            let compiler = contract
                                .value()
                                .value()
                                .compiler((), snapshot, &limits)
                                .map_err(|_| ())?;
                            let demand = compiler.seal().map_err(|_| ())?;
                            Ok::<_, ()>((demand, CachedProfileChecked))
                        })
                        .unwrap_or_else(|_| panic!("the full-DAG checked node validates"));
                    let demand = checked
                        .replay_demand((), contract.value().value(), snapshot, &limits)
                        .expect("the full-DAG checked demand replays");
                    let profile_demand = crate::profile::demand::cached::evaluate(
                        &CachedProfileDefinition,
                        &profile,
                        &CachedProfileChecked,
                        Some(checked.node_chain()),
                    )
                    .expect("the full-DAG profile demand validates");
                    let profile = crate::profile::demand::cached::generate(
                        &CachedProfileDefinition,
                        &profile_demand,
                    )
                    .expect("the full-DAG generated profile validates");
                    let mut supervisor = rawr_import_model::supervisor::Owner::new();
                    let native =
                        crate::input::proof::Proof::fixture_runner_harness(context.project())
                            .expect("the full-DAG native proof reads its harness");
                    let request = crate::bridge::GenerationRequestKey::evaluated(
                        demand,
                        native,
                        profile,
                        supervisor
                            .revision()
                            .expect("the full-DAG runner revision seals"),
                        generator.version(),
                    )
                    .expect("the full-DAG generation request seals");
                    let generated = request
                        .generate(generator)
                        .expect("the full-DAG overlay validates");
                    let cache = crate::cache::Writer::new(context.project())
                        .expect("the full-DAG local runner cache binds");
                    let built = generated
                        .build(&mut crate::store::test_lane(), &cache)
                        .expect("the full-DAG runner validates");
                    let process = crate::process::Owner::new(context.project())
                        .expect("the full-DAG process socket seals");
                    let admitted = built
                        .bootstrap(&mut supervisor, transport, &process)
                        .expect("the full-DAG runner reaches admitted state");
                    admitted
                        .shutdown()
                        .expect("the full-DAG runner exits and reaps");
                }
            }
        }
    } else {
        assert_eq!(mode, "toolchain");
    }
    drop(scope);
    let report = format!(
        "toolchain_hits={}\ntoolchain_misses={}\nresolution_hits={}\nresolution_misses={}\nresolution_published={}\nnative_hits={}\nnative_misses={}\nnative_published={}\napi_hits={}\napi_misses={}\napi_published={}\ngeneric_hits={}\ngeneric_misses={}\ngeneric_published={}\nfacade_hits={}\nfacade_misses={}\nfacade_published={}\nchecked_hits={}\nchecked_misses={}\nchecked_published={}\nprofile_hits={}\nprofile_misses={}\nprofile_published={}\nprofile_proof_hits={}\nprofile_proof_misses={}\nprofile_proof_published={}\noverlay_hits={}\noverlay_misses={}\noverlay_published={}\nrunner_hits={}\nrunner_misses={}\nrunner_published={}\ncargo={}\ncargo_runner={}\nrunner_process={}\nadmitted={}\nprocesses={}\n",
        counts.toolchain_hit.load(Ordering::Relaxed),
        counts.toolchain_miss.load(Ordering::Relaxed),
        counts.resolution_hit.load(Ordering::Relaxed),
        counts.resolution_miss.load(Ordering::Relaxed),
        counts.resolution_published.load(Ordering::Relaxed),
        counts.native_hit.load(Ordering::Relaxed),
        counts.native_miss.load(Ordering::Relaxed),
        counts.native_published.load(Ordering::Relaxed),
        counts.api_hit.load(Ordering::Relaxed),
        counts.api_miss.load(Ordering::Relaxed),
        counts.api_published.load(Ordering::Relaxed),
        counts.generic_hit.load(Ordering::Relaxed),
        counts.generic_miss.load(Ordering::Relaxed),
        counts.generic_published.load(Ordering::Relaxed),
        counts.facade_hit.load(Ordering::Relaxed),
        counts.facade_miss.load(Ordering::Relaxed),
        counts.facade_published.load(Ordering::Relaxed),
        counts.checked_hit.load(Ordering::Relaxed),
        counts.checked_miss.load(Ordering::Relaxed),
        counts.checked_published.load(Ordering::Relaxed),
        counts.profile_hit.load(Ordering::Relaxed),
        counts.profile_miss.load(Ordering::Relaxed),
        counts.profile_published.load(Ordering::Relaxed),
        counts.profile_proof_hit.load(Ordering::Relaxed),
        counts.profile_proof_miss.load(Ordering::Relaxed),
        counts.profile_proof_published.load(Ordering::Relaxed),
        counts.overlay_hit.load(Ordering::Relaxed),
        counts.overlay_miss.load(Ordering::Relaxed),
        counts.overlay_published.load(Ordering::Relaxed),
        counts.runner_hit.load(Ordering::Relaxed),
        counts.runner_miss.load(Ordering::Relaxed),
        counts.runner_published.load(Ordering::Relaxed),
        counts.cargo.load(Ordering::Relaxed),
        counts.cargo_runner.load(Ordering::Relaxed),
        counts.runner_process.load(Ordering::Relaxed),
        counts.admitted.load(Ordering::Relaxed),
        counts.processes.load(Ordering::Relaxed),
    );
    fs::write(report_path, report.as_bytes()).expect("the worker report writes");
}

/// The full owner DAG from a fresh process: a cold run of every node to an
/// admitted runner, then a warm one that reuses each and launches no Cargo,
/// each run a child running the test `worker`, whose body is [`run`] with a
/// generator.
///
/// # Panics
///
/// A run fails, or the warm run misses a node or launches Cargo.
pub fn full_owner_dag(worker: &str) {
    let project = temporary("full-owner-dag");
    let root = project.path().to_path_buf();
    prepare_fixture(&root);
    let harness = crate::bridge::fixture_runner_harness(&root.join("project"))
        .expect("the full-DAG runner harness materializes");
    let lock = Command::new("cargo")
        .arg("+nightly-2026-07-11")
        .arg("generate-lockfile")
        .arg("--offline")
        .arg("--manifest-path")
        .arg(&harness)
        .status()
        .expect("the full-DAG harness lock command launches");
    assert!(lock.success(), "the full-DAG harness lock seals");

    let setup_report = root.with_extension("full-owner-setup.report");
    let first_report = root.with_extension("full-owner-first.report");
    let second_report = root.with_extension("full-owner-second.report");
    let _ = run_worker(&root, &setup_report, "toolchain", worker);

    let first_elapsed = run_worker(&root, &first_report, "runner-chain", worker);
    let first = parse_report(&first_report);
    for key in [
        "api_misses",
        "generic_misses",
        "facade_misses",
        "checked_misses",
        "profile_misses",
        "overlay_misses",
        "runner_misses",
    ] {
        assert_eq!(first.get(key), Some(&1), "cold `{key}` must execute once");
    }
    assert_eq!(first.get("profile_proof_misses"), Some(&2));
    assert_eq!(first.get("cargo"), Some(&3));
    assert_eq!(first.get("cargo_runner"), Some(&1));
    assert_eq!(first.get("runner_process"), Some(&1));
    assert_eq!(first.get("admitted"), Some(&1));
    let sealed = snapshot(&root.join("project/target/rawr/store"));
    fs::remove_dir_all(root.join("project/target")).expect("the cold target retires");
    fs::remove_dir_all(root.join("project/protocol")).expect("the cold protocol retires");
    fs::remove_dir_all(root.join("project/target/rawr/cache/runners"))
        .expect("the cold local runner materialization retires");

    let second_elapsed = run_worker(&root, &second_report, "runner-chain", worker);
    let second = parse_report(&second_report);
    assert_eq!(second.get("resolution_hits"), Some(&2));
    assert_eq!(second.get("native_hits"), Some(&1));
    assert_eq!(second.get("profile_proof_hits"), Some(&2));
    for key in [
        "api_hits",
        "generic_hits",
        "facade_hits",
        "checked_hits",
        "profile_hits",
        "overlay_hits",
        "runner_hits",
    ] {
        assert_eq!(second.get(key), Some(&1), "warm `{key}` must validate once");
    }
    for key in [
        "resolution_misses",
        "native_misses",
        "api_misses",
        "generic_misses",
        "facade_misses",
        "checked_misses",
        "profile_misses",
        "profile_proof_misses",
        "overlay_misses",
        "runner_misses",
        "cargo",
        "cargo_runner",
    ] {
        assert_eq!(second.get(key), Some(&0), "warm `{key}` must stay zero");
    }
    assert_eq!(second.get("runner_process"), Some(&1));
    assert_eq!(second.get("admitted"), Some(&1));
    assert_eq!(second.get("processes"), Some(&1));
    assert_eq!(snapshot(&root.join("project/target/rawr/store")), sealed);

    let saved = first_elapsed.saturating_sub(second_elapsed);
    let reduction = if first_elapsed.is_zero() {
        0.0
    } else {
        saved.as_secs_f64() * 100.0 / first_elapsed.as_secs_f64()
    };
    eprintln!(
        "FULL_OWNER_DAG_READY cold_ms={} warm_ms={} saved_ms={} reduction_percent={reduction:.1} warm_resolution=4 warm_native=1 warm_api=1 warm_generic=1 warm_facade=1 warm_checked=1 warm_profile=1 warm_profile_proof=2 warm_overlay=1 warm_runner=1 warm_cargo=0 warm_cargo_runner=0 warm_owner_process=1 warm_admitted=1",
        first_elapsed.as_millis(),
        second_elapsed.as_millis(),
        saved.as_millis(),
    );
    assert!(
        second_elapsed < first_elapsed,
        "the full warm DAG must be faster"
    );

    for report in [setup_report, first_report, second_report] {
        fs::remove_file(report).expect("the full-DAG report retires");
    }
    retire_bundled_fixture(&root, "the full-owner DAG fixture retires");
}

fn execute_leaf_metadata(
    context: &Context,
    toolchain: &node::Validated<Attestation>,
    manifest: &Path,
    target: &Path,
) -> crate::Result<Box<[u8]>> {
    execute_leaf_cargo(
        context,
        toolchain,
        target,
        vec!["--offline".into()],
        process::CargoAction::Metadata,
        super::super::cargo_metadata_arguments(1, manifest, context.target(), true),
    )
}

fn execute_leaf_unit_graph(
    context: &Context,
    toolchain: &node::Validated<Attestation>,
    manifest: &Path,
    target: &Path,
) -> crate::Result<Box<[u8]>> {
    let mut prefix = vec!["--offline".into()];
    prefix.extend(["-Z".into(), "unstable-options".into()]);
    execute_leaf_cargo(
        context,
        toolchain,
        target,
        prefix,
        process::CargoAction::UnitBuild(process::parallelism::Proof::discover()?),
        super::super::cargo_unit_arguments(manifest, context.target(), "dev"),
    )
}

fn execute_leaf_build(
    context: &Context,
    toolchain: &node::Validated<Attestation>,
    manifest: &Path,
    target: &Path,
) -> crate::Result<Box<[u8]>> {
    execute_leaf_cargo(
        context,
        toolchain,
        target,
        vec!["--offline".into()],
        process::CargoAction::AuthoritativeBuild(process::parallelism::Proof::discover()?),
        super::super::cargo_build_arguments(manifest, context.target(), "dev"),
    )
}

fn execute_leaf_cargo(
    context: &Context,
    toolchain: &node::Validated<Attestation>,
    target: &Path,
    prefix: Vec<OsString>,
    action: process::CargoAction,
    tail: Vec<OsString>,
) -> crate::Result<Box<[u8]>> {
    let native = process::Native::from_attestation(toolchain);
    let production = native.production();
    let tools = production.cargo_tools();
    let environment = context
        .environment()
        .command_values(target, tools.0, tools.1)?;
    let command = process::Command::cargo(
        prefix,
        action,
        tail,
        context.project().to_path_buf(),
        environment,
    )?;
    production
        .cargo()
        .run(&command, context.limits().process_limits())?
        .checked(process::Program::Cargo)
}

/// Write the one-package fixture project and its Cargo home under `root`.
pub(super) fn prepare_fixture(root: &Path) {
    fs::create_dir(root.join("cargo-home")).expect("the fixture Cargo home exists");
    fs::create_dir_all(root.join("project/src")).expect("the fixture project exists");
    fs::write(
        root.join("project/Cargo.toml"),
        b"[package]\nname = \"rawr-resolution-leaf\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\npath = \"src/lib.rs\"\n",
    )
    .expect("the fixture manifest writes");
    fs::write(
        root.join("project/Cargo.lock"),
        b"# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = \"rawr-resolution-leaf\"\nversion = \"0.0.0\"\n",
    )
    .expect("the fixture lock writes");
    fs::write(root.join("project/src/lib.rs"), b"pub fn leaf() {}\n")
        .expect("the fixture source writes");
}

/// Run the test `worker` as a child in `mode` over the fixture under
/// `root`, writing its counts to `report`, and time it.
pub(super) fn run_worker(root: &Path, report: &Path, mode: &str, worker: &str) -> Duration {
    let started = Instant::now();
    let output = Command::new(std::env::current_exe().expect("the test executable resolves"))
        .arg("--ignored")
        .arg("--exact")
        .arg(worker)
        .arg("--nocapture")
        .env(ROOT_ENV, root)
        .env(REPORT_ENV, report)
        .env(MODE_ENV, mode)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("the fresh resolution worker launches");
    assert!(
        output.status.success(),
        "fresh resolution worker failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    started.elapsed()
}

/// The counts a run wrote to `path`, by name.
pub(super) fn parse_report(path: &Path) -> BTreeMap<Box<str>, usize> {
    fs::read_to_string(path)
        .expect("the report exists")
        .lines()
        .map(|line| {
            let (key, value) = line.split_once('=').expect("the report row is key/value");
            (
                Box::<str>::from(key),
                value.parse().expect("the report value is numeric"),
            )
        })
        .collect()
}

/// Retire the fixture under `root` and its store.
pub(super) fn retire_bundled_fixture(root: &Path, reason: &str) {
    crate::store::Store::open(&root.join("project/target/rawr/store"), [0_u8; 32])
        .expect("the fixture store opens for retirement")
        .retire_fixture()
        .expect("the immutable fixture store retires");
    fs::remove_dir_all(root).unwrap_or_else(|error| panic!("{reason}: {error}"));
}

/// A fresh project directory for the fixture `label`.
pub(super) fn temporary(label: &str) -> crate::store::TestProject {
    crate::store::TestProject::new(&format!("rawr-{label}"))
}

/// Every file under `root`, by path, with its bytes.
pub(super) fn snapshot(root: &Path) -> BTreeMap<PathBuf, Box<[u8]>> {
    let mut pending = vec![root.to_path_buf()];
    let mut retained = BTreeMap::new();
    while let Some(path) = pending.pop() {
        let metadata = fs::symlink_metadata(&path).expect("the store entry inspects");
        if metadata.is_dir() {
            let mut children = fs::read_dir(&path)
                .expect("the store directory reads")
                .map(|entry| entry.expect("the store child reads").path())
                .collect::<Vec<_>>();
            children.sort_unstable();
            pending.extend(children.into_iter().rev());
        } else if metadata.is_file() {
            retained.insert(
                path.strip_prefix(root)
                    .expect("the store path remains rooted")
                    .to_path_buf(),
                fs::read(path)
                    .expect("the store file reads")
                    .into_boxed_slice(),
            );
        }
    }
    retained
}
