#![allow(dead_code)]

use std::fs;
use std::path::Path;

use rawr_import::cargo::config::{Dependency, Environment};
use rawr_import::extract;
use rawr_import::process::Native;
use rawr_import_model::classify::Policy;
use rawr_import_model::surface::{Origin, Snapshot};
use rawr_import_vocabulary::classify::representability::Representability;

const SNAPSHOT_ENTRY: &str = "application.rs";
const SNAPSHOT_SOURCE: &[u8] = b"exact p3 surface";

/// The symbolic fixture's generated runner, generated once per test thread for
/// tests that only read it.
pub fn generated() -> &'static rawr_import::runner::Manifest<rawr_import::runner::Generated, ()> {
    // It holds read sets, whose validators stay on the thread that made
    // them, so each test thread makes its own, once.
    thread_local! {
        static MANIFEST: &'static rawr_import::runner::Manifest<rawr_import::runner::Generated, ()> = {
            let value = {
                let project = rawr_import::store::TestProject::new("rawr-p3-generate");
                generated_at(project.path())
            };
            Box::leak(Box::new(value))
        };
    }
    MANIFEST.with(|value| *value)
}

pub fn generated_at(
    root: &Path,
) -> rawr_import::runner::Manifest<rawr_import::runner::Generated, ()> {
    request_at(root, SNAPSHOT_SOURCE, Surface::Complete)
        .0
        .generate(rawr_import_generate::generator())
        .expect("the deterministic generated manifest seals")
}

#[derive(Clone, Copy)]
pub enum Surface {
    Complete,
    First,
    /// Every demand but the outcome demand at this index.
    Without(usize),
}

pub struct Compiled;

impl rawr_import_model::surface::Runner for Compiled {
    fn compile_snapshot(&self) -> bool {
        true
    }
}

pub fn request_at(
    root: &Path,
    source: &[u8],
    surface: Surface,
) -> (
    rawr_import::bridge::GenerationRequestKey<()>,
    rawr_import_model::supervisor::snapshot::Bytes,
) {
    let mut supervisor = rawr_import_model::supervisor::Owner::new();
    let revision = supervisor.revision().expect("the first revision exists");
    request_at_revision(root, source, surface, revision)
}

pub fn request_at_revision(
    root: &Path,
    source: &[u8],
    surface: Surface,
    revision: rawr_import_model::supervisor::Revision,
) -> (
    rawr_import::bridge::GenerationRequestKey<()>,
    rawr_import_model::supervisor::snapshot::Bytes,
) {
    request_at_revision_with_brand(root, source, surface, revision, (), None)
}

pub fn compiled_request_at(
    root: &Path,
    source: &[u8],
) -> (
    rawr_import::bridge::GenerationRequestKey<Compiled>,
    rawr_import_model::supervisor::snapshot::Bytes,
) {
    let mut supervisor = rawr_import_model::supervisor::Owner::new();
    let revision = supervisor.revision().expect("the first revision exists");
    request_at_revision_with_brand(root, source, Surface::Complete, revision, Compiled, None)
}

/// A complete request under the shared node context the product always has,
/// which hot admission requires; its snapshot lives on disk under `root`.
pub fn dag_request_at(
    root: &Path,
    chain: &rawr_import::node::Chain,
    source: &[u8],
    surface: Surface,
) -> (
    rawr_import::bridge::GenerationRequestKey<()>,
    rawr_import_model::supervisor::snapshot::Bytes,
) {
    let mut supervisor = rawr_import_model::supervisor::Owner::new();
    let revision = supervisor.revision().expect("the first revision exists");
    request_at_revision_with_brand(root, source, surface, revision, (), Some(chain))
}

/// The shared node context for `root`, in the isolated test store.
pub fn dag_chain(root: &Path) -> rawr_import::node::Chain {
    rawr_location::env::isolate_for_tests();
    // The runner builds in the suite's build directory, as a project whose
    // Cargo config names a shared `build-dir` builds in it.
    let build = crate::shared::build_directory()
        .to_str()
        .expect("the shared build directory is Unicode");
    let context = rawr_import::context::Context::capture(
        root,
        Environment::capture()
            .and_then(|environment| environment.setting("CARGO_BUILD_BUILD_DIR", build))
            .expect("the P3 DAG environment captures"),
        "aarch64-apple-darwin",
        &rawr_import::cargo::Limits::standard(),
    )
    .expect("the P3 DAG context captures");
    rawr_import::node::Chain::fixture(context).expect("the P3 DAG parent validates")
}

fn request_at_revision_with_brand<B>(
    root: &Path,
    source: &[u8],
    surface: Surface,
    revision: rawr_import_model::supervisor::Revision,
    brand: B,
    dag: Option<&rawr_import::node::Chain>,
) -> (
    rawr_import::bridge::GenerationRequestKey<B>,
    rawr_import_model::supervisor::snapshot::Bytes,
)
where
    B: rawr_import_model::surface::Runner,
{
    let limits = rawr_import::cargo::Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let mut lane = crate::shared::lane();
    let graph = request(root, &limits)
        .resolve(&mut lane, &native, &limits)
        .and_then(|resolution| extract::from_resolution(resolution, &mut lane, &native, &limits))
        .expect("real facade evidence canonicalizes");
    drop(lane);
    let fresh = graph
        .classify(&Policy::standard(), &limits)
        .expect("real facade evidence classifies");
    let contract = fresh.value();

    // The supervisor revalidates a DAG request's snapshot sources on disk.
    let entry = match dag {
        Some(_) => {
            let path = root.join(SNAPSHOT_ENTRY);
            fs::write(&path, source).expect("the P3 snapshot source writes");
            path.to_str()
                .expect("the P3 snapshot path is Unicode")
                .to_owned()
        }
        None => SNAPSHOT_ENTRY.to_owned(),
    };
    let snapshot = snapshot_with(&limits, &entry, source);
    let mut compiler = contract
        .compiler(brand, snapshot, &limits)
        .expect("the demand compiler starts");
    let mut position = 0_u32;
    let mut skip = match surface {
        Surface::Without(index) => Some(index),
        Surface::Complete | Surface::First => None,
    };
    for outcome in contract.outcomes() {
        require_outcome(&mut compiler, outcome, &entry, &mut position, &mut skip);
        if matches!(surface, Surface::First) && position != 0 {
            break;
        }
        match outcome.representability() {
            Representability::Struct(plan) if plan.parameters().is_empty() => {
                if let Some(selector) = plan.constructor() {
                    compiler
                        .require_selected(
                            contract
                                .accept(
                                    &outcome.identity().to_identity(),
                                    &selector
                                        .try_clone()
                                        .expect("the constructor selector duplicates"),
                                )
                                .unwrap(),
                            &entry,
                            position,
                            position + 1,
                        )
                        .expect("the constructor is demanded");
                    position += 1;
                }
                for field in plan.fields() {
                    compiler
                        .require_selected(
                            contract
                                .accept(
                                    &outcome.identity().to_identity(),
                                    &field
                                        .selector()
                                        .try_clone()
                                        .expect("the field selector duplicates"),
                                )
                                .unwrap(),
                            &entry,
                            position,
                            position + 1,
                        )
                        .expect("the field is demanded");
                    position += 1;
                }
            }
            Representability::Enum(plan) if plan.parameters().is_empty() => {
                for variant in plan
                    .variants()
                    .iter()
                    .filter(|variant| variant.constructible())
                {
                    compiler
                        .require_selected(
                            contract
                                .accept(
                                    &outcome.identity().to_identity(),
                                    &variant
                                        .selector()
                                        .try_clone()
                                        .expect("the variant selector duplicates"),
                                )
                                .unwrap(),
                            &entry,
                            position,
                            position + 1,
                        )
                        .expect("the variant is demanded");
                    position += 1;
                }
            }
            _ => {}
        }
        for implementation in outcome.implementations() {
            for associated in implementation.associated() {
                require_outcome(&mut compiler, associated, &entry, &mut position, &mut skip);
            }
        }
    }
    let demand = compiler.seal().expect("the complete demand seals");
    let proof = fresh.into_native_proof();
    let profile = rawr_import_model::profile::Proof::neutral();
    let request = match dag {
        Some(chain) => rawr_import::bridge::GenerationRequestKey::evaluated(
            demand,
            proof,
            rawr_import::node::Evaluated::fixture(profile, chain.clone()),
            revision,
            rawr_import_generate::VERSION,
        ),
        None => rawr_import::bridge::GenerationRequestKey::new(
            demand,
            proof,
            profile,
            revision,
            rawr_import_generate::VERSION,
        ),
    }
    .expect("the exact generation request seals");
    (request, snapshot_transport_with(&entry, source))
}

pub fn snapshot_transport() -> rawr_import_model::supervisor::snapshot::Bytes {
    let limits = rawr_import::cargo::Limits::standard();
    let expected = snapshot(&limits);
    let mut capture = rawr_import_model::supervisor::snapshot::Bytes::capture(&limits);
    capture
        .entry(SNAPSHOT_ENTRY)
        .expect("the transport entry is bounded");
    capture
        .file(SNAPSHOT_ENTRY, SNAPSHOT_SOURCE)
        .expect("the transport source is bounded");
    capture
        .bind(expected)
        .expect("the moved transport matches its sealed snapshot")
}

pub fn other_snapshot_transport() -> rawr_import_model::supervisor::snapshot::Bytes {
    snapshot_transport_with(SNAPSHOT_ENTRY, b"other p3 surface")
}

fn snapshot_transport_with(
    entry: &str,
    source: &[u8],
) -> rawr_import_model::supervisor::snapshot::Bytes {
    let limits = rawr_import::cargo::Limits::standard();
    let expected = snapshot_with(&limits, entry, source);
    let mut capture = rawr_import_model::supervisor::snapshot::Bytes::capture(&limits);
    capture
        .entry(entry)
        .expect("the other transport entry is bounded");
    capture
        .file(entry, source)
        .expect("the other transport source is bounded");
    capture
        .bind(expected)
        .expect("the other moved transport matches its own snapshot")
}

fn snapshot(limits: &rawr_import::cargo::Limits) -> Snapshot {
    snapshot_with(limits, SNAPSHOT_ENTRY, SNAPSHOT_SOURCE)
}

fn snapshot_with(limits: &rawr_import::cargo::Limits, entry: &str, source: &[u8]) -> Snapshot {
    let mut snapshot = Snapshot::builder(limits);
    snapshot.entry(entry).expect("the entry path is bounded");
    snapshot
        .file(entry, source)
        .expect("the source bytes are bounded");
    snapshot.seal().expect("the source snapshot seals")
}

fn require_outcome<'contract, B>(
    compiler: &mut rawr_import_model::surface::Compiler<'contract, B>,
    outcome: rawr_import_model::classify::Outcome<'contract>,
    entry: &str,
    position: &mut u32,
    skip: &mut Option<usize>,
) {
    if !outcome.representability().is_demandable()
        || has_unresolved_structural_parameters(outcome.representability())
    {
        return;
    }
    match skip {
        Some(0) => {
            *skip = None;
            return;
        }
        Some(remaining) => *remaining -= 1,
        None => {}
    }
    compiler
        .require(
            outcome,
            Origin::checked(entry, *position, *position + 1).expect("the Rawr origin is bounded"),
        )
        .expect("the admitted outcome is demanded");
    *position += 1;
}

fn has_unresolved_structural_parameters(representability: &Representability) -> bool {
    match representability {
        Representability::Struct(plan) => !plan.parameters().is_empty(),
        Representability::Enum(plan) => !plan.parameters().is_empty(),
        // A generic invocation, as a trait's member through its `Self`, takes
        // its types from an instance or an alias, which a bare demand lacks.
        Representability::Invocation(plan) => !plan.signature().parameters().is_empty(),
        _ => false,
    }
}

fn request(root: &Path, limits: &rawr_import::cargo::Limits) -> rawr_import::cargo::Request {
    crate::shared::build_directory();
    let environment = Environment::capture()
        .and_then(|environment| environment.setting("CARGO_NET_OFFLINE", "true"))
        .expect("the P3 environment is sealable");
    let fixture = fs::canonicalize(crate::shared::fixtures().join("symbolic-api"))
        .expect("the immutable symbolic fixture exists");
    rawr_import::cargo::Request::builder(root, &root.join("target/rawr/cache"), limits)
        .expect("the limits-bound request builder seals")
        .environment(environment)
        .policy(extract::Policy::manifest().seal())
        .dependency(
            Dependency::path("facade_a", &fixture)
                .and_then(|dependency| dependency.package("symbolic-api"))
                .expect("the first facade alias is exact"),
        )
        .build()
        .expect("the P3 request seals")
}
