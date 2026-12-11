//! Shared-store generated-runner bundle compilation and replay.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest as _, Sha256};

use super::directory::Directory;
use crate::node;
use crate::runner::artifact::retained;

const DOMAIN: &[u8] = b"rawr.runner.bundle-request/v2";
const MAGIC: &[u8; 8] = b"RAWRRUN3";
const BUNDLE_MAGIC: &[u8; 8] = b"RAWRBNDL";
const SCHEMA: u32 = 3;
const BUNDLE_SCHEMA: u32 = 2;
const COMMAND_SCHEMA: u32 = 9;
/// The generated runner's package.
const RUNNER: &str = "rawr-generated-runner";

/// The runner's store schema: its codec with every format version its
/// execution key carries, through the build request (request schema,
/// contract schema and classifier), the generated carrier's model versions,
/// the command and the attested toolchain (#577). The generator's version is
/// no format: the build request key and the manifest's digest hold it, so
/// another generator's runner is never found, and the bind, idle and size
/// rules retire it (D1179).
pub(crate) const EXECUTION_SCHEMA: u32 = {
    let carrier = rawr_import_model::runner::manifest::carrier_versions();
    let contract = rawr_import_model::classify::contract_versions();
    let toolchain = crate::cargo::toolchain::Schemas::execution_versions();
    node::reader_schema(
        SCHEMA,
        &[
            BUNDLE_SCHEMA,
            COMMAND_SCHEMA,
            carrier[0],
            carrier[1],
            carrier[2],
            carrier[3],
            contract[0],
            contract[1],
            crate::bridge::request_schema(),
            toolchain[0],
            toolchain[1],
            toolchain[2],
            toolchain[3],
        ],
    )
};
const PRODUCT_BYTES: usize = 288;
const BUNDLE_HEADER_BYTES: usize = 296;

#[cfg(all(test, feature = "test-fixtures"))]
mod hot;

#[cfg(all(test, feature = "test-fixtures", feature = "rustc-driver"))]
pub(crate) use hot::fixture_build;

pub(super) fn build<B>(
    mut manifest: super::super::Manifest<super::super::Generated, B>,
    lane: &mut crate::cargo::Lane,
    _cache: &crate::cache::Writer,
) -> Result<super::super::Manifest<super::super::Built, B>, super::Error> {
    let chain = manifest
        .chain
        .as_ref()
        .or_else(|| manifest.profile.chain())
        .cloned()
        .ok_or(node::Error::State(
            "cached runner build lost its generated-profile parent",
        ))?;
    let context = chain.context().clone();
    let toolchain = crate::cargo::toolchain::cached(&context, &crate::metrics::Current)?;
    let parallelism = crate::process::parallelism::Proof::discover()?;
    let inputs = Inputs::capture(&manifest)?;
    let authority = authority(&inputs, toolchain.as_ref(), parallelism, &context)?;
    let parents = [chain.parent(), node::Parent::validated(toolchain.as_ref())];
    let recipe = context.discover_with_parents::<Product>(&authority, &parents)?;
    let validation = inputs.clone();
    let store = context.open_store()?;
    let validation_store = store.clone();
    let retention = chain
        .retention()
        .map(|parent| {
            parent.union(&node::read_set::Retention::from_validated(
                toolchain.as_ref(),
                None,
            )?)
        })
        .transpose()?;
    let validate = move |candidate: &Product, budget: &node::GraphBudget| {
        candidate.revalidate(&validation_store, &validation, budget)
    };
    let execute = |attempt| {
        compile(
            &manifest,
            &inputs,
            &context,
            parallelism,
            lane,
            attempt,
            store.graph_budget(),
            || {
                if retention.is_some() {
                    recipe.revalidate_parents(&store)
                } else {
                    Ok(())
                }
            },
        )
    };
    let evaluator = node::Evaluator::new(&store, &crate::metrics::Current);
    let product = match &retention {
        Some(retention) => {
            evaluator.discover_bundled_retained_budgeted(&recipe, retention, validate, execute)
        }
        None => evaluator.discover_bundled_budgeted(&recipe, validate, execute),
    }?;
    let pin = crate::store::bundle::pin_budgeted(
        store.root(),
        product.value().reference,
        store.graph_budget(),
    )?;
    let native = product
        .value()
        .native(&store, &inputs, &manifest.generated, pin)?;
    let runner_chain = retain_runner(&chain, &product)?;
    let read_set = prepare_union(&runner_chain, manifest.overlay.as_ref())?;
    manifest.chain = Some(runner_chain);
    Ok(manifest.built(native, Some(read_set)))
}

pub(super) fn replay_hot<B>(
    manifest: &mut super::super::Manifest<super::super::Generated, B>,
    live: &super::super::Manifest<super::super::Built, B>,
) -> Result<node::read_set::Prepared, node::Error> {
    let chain = manifest.profile.chain().cloned().ok_or(node::Error::State(
        "hot runner request has no current shared profile evidence",
    ))?;
    let overlay = manifest.overlay.as_ref().ok_or(node::Error::State(
        "hot runner request has no owned overlay evidence",
    ))?;
    let previous = live.chain.as_ref().ok_or(node::Error::State(
        "live runner has no exact shared action evidence",
    ))?;
    let context = chain.context();
    if context.identity() != previous.context().identity()
        || context.identity() != overlay.context().identity()
        || previous.parent().kind() != node::Kind::Runner
    {
        return Err(node::Error::State(
            "hot runner context or action kind changed",
        ));
    }
    let toolchain = context.cached_toolchain().ok_or(node::Error::State(
        "hot runner request has no current attested toolchain",
    ))?;
    let inputs = Inputs::capture(manifest)?;
    let parallelism = crate::process::parallelism::Proof::discover()
        .map_err(|error| node::Error::Importer(Box::new(error)))?;
    let authority = authority(&inputs, &toolchain, parallelism, context)?;
    let parents = [chain.parent(), node::Parent::validated(toolchain.as_ref())];
    let recipe = context.discover_with_parents::<Product>(&authority, &parents)?;
    let store = context.open_store()?;
    let validation_store = store.clone();
    let validate: node::read_set::Validator<Product> = std::sync::Arc::new(move |value, budget| {
        value.revalidate(&validation_store, &inputs, budget)
    });
    // Only the live action is admissible. This API has no discovery, execution,
    // Cargo-owner acquisition, or transform callback to fall back to.
    let action = previous.parent().action();
    let replay = node::Evaluator::new(&store, &crate::metrics::Current)
        .replay_discovered_exact(&recipe, &validate, action)
        .and_then(|value| {
            value
                .filter(|product| product.value().native == live.native_identity())
                .ok_or(node::Error::StaleReadSet { action })
        });
    crate::metrics::Sink::node(
        &crate::metrics::Current,
        crate::metrics::NodeKind::Runner,
        if replay.is_ok() {
            crate::metrics::NodeEvent::ValidatedHit
        } else {
            crate::metrics::NodeEvent::RejectedHit
        },
    );
    let product = replay?;
    let runner = retain_runner(&chain, &product)?;
    let prepared = prepare_union(&runner, Some(overlay))?;
    manifest.chain = Some(runner);
    Ok(prepared)
}

/// The read set of a build a grown piece serves: its profile's and its
/// own overlay's. No runner node holds its inputs: the live runner runs it,
/// and that runner's bundle stays pinned by the live manifest, whose chain
/// the build takes for the saves after it.
pub(super) fn replay_grown<B>(
    manifest: &mut super::super::Manifest<super::super::Generated, B>,
    live: &super::super::Manifest<super::super::Built, B>,
) -> Result<node::read_set::Prepared, node::Error> {
    let chain = manifest.profile.chain().cloned().ok_or(node::Error::State(
        "hot runner request has no current shared profile evidence",
    ))?;
    let prepared = prepare_union(&chain, manifest.overlay.as_ref())?;
    manifest.chain = live.chain.clone();
    Ok(prepared)
}

fn retain_runner(
    parent: &node::Chain,
    product: &node::Validated<Product>,
) -> Result<node::Chain, node::Error> {
    let Some(initial) = parent.retention() else {
        return Ok(parent.child(product));
    };
    let retained = initial.extend_bundled_current(product, product.value().bundle_commitment())?;
    node::Chain::validated_retained(parent.context().clone(), product, retained)
}

fn prepare_union(
    runner: &node::Chain,
    overlay: Option<&super::super::overlay::Overlay>,
) -> Result<node::read_set::Prepared, node::Error> {
    super::super::overlay::prepare_union(runner, overlay)
}

fn authority(
    inputs: &Inputs,
    toolchain: &node::Validated<crate::cargo::toolchain::Attestation>,
    parallelism: crate::process::parallelism::Proof,
    context: &crate::context::Context,
) -> Result<Box<[u8]>, node::Error> {
    // The runtime's opt-level setting changes the runner it links (T302).
    let level = crate::runner::runtime::opt_level(context.environment())
        .map_err(|reason| node::Error::Transform(reason.into_boxed_str()))?
        .to_string();
    let retained = DOMAIN
        .len()
        .checked_add(32 * 3)
        .and_then(|length| length.checked_add(13 + level.len()))
        .ok_or(node::Error::Allocation)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(retained)
        .map_err(|_| node::Error::Allocation)?;
    bytes.extend_from_slice(DOMAIN);
    bytes.extend_from_slice(inputs.build.as_bytes());
    bytes.extend_from_slice(&inputs.manifest);
    bytes.extend_from_slice(&toolchain.content().digest().as_bytes());
    bytes.extend_from_slice(&COMMAND_SCHEMA.to_le_bytes());
    bytes.extend_from_slice(&parallelism.schema().to_le_bytes());
    bytes.extend_from_slice(&(parallelism.jobs().get() as u32).to_le_bytes());
    bytes.extend_from_slice(level.trim().as_bytes());
    // A runner on a floor links apart from one that links statically.
    bytes.push(u8::from(super::floor::applies(context.target())));
    Ok(bytes.into_boxed_slice())
}

/// How the project's Cargo runs for its runner: the shell's environment with
/// the floor's flags, and the build directory of the project's generation.
pub(super) struct Setup {
    pub(super) environment: Vec<(OsString, OsString)>,
    floor: Option<super::floor::Floor>,
    pub(super) directory: Directory,
    /// The build directory as Cargo is given it, made here.
    pub(super) build: PathBuf,
}

impl Setup {
    /// The setup of `context`'s runner build.
    pub(super) fn of(
        lane: &mut crate::cargo::Lane,
        context: &crate::context::Context,
    ) -> Result<Self, node::Error> {
        let mut environment = context
            .environment()
            .entries()
            .map(|(key, value)| (OsString::from(key), OsString::from(value)))
            .collect::<Vec<_>>();
        let toolchain = crate::runner::runtime::runner_toolchain(lane.compilers(), context)?;
        // The runner links its resident crates from one floor (D1149).
        #[cfg_attr(not(feature = "rustc-driver"), allow(unused_mut))]
        let mut floor = toolchain
            .as_ref()
            .and_then(|toolchain| super::floor::Floor::new(toolchain, context.target()));
        // rawr's driver observes the compile of the runner's root, which
        // records rustc's layout of each struct it binds a private field of
        // (D1197.3).
        #[cfg(feature = "rustc-driver")]
        if let Some(floor) = &mut floor {
            let driver = crate::process::runner_driver(context.environment())
                .map_err(|error| node::Error::Importer(Box::new(error)))?;
            floor.observe(driver, &work_directory(context.rawr()));
        }
        if let Some(floor) = &floor {
            floor.configure(
                context.project(),
                context.cargo_home(),
                context.target(),
                &mut environment,
            );
        }
        let directory = Directory::new(
            context,
            toolchain
                .as_ref()
                .map(crate::runner::runtime::Toolchain::version),
            &environment,
        );
        let build = crate::deps::directory(directory.path()).map_err(|source| node::Error::Io {
            operation: "create the runner's Cargo build directory",
            path: directory.path().to_path_buf(),
            source,
        })?;
        Ok(Self {
            environment,
            floor,
            directory,
            build,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn compile<B>(
    manifest: &super::super::Manifest<super::super::Generated, B>,
    inputs: &Inputs,
    context: &crate::context::Context,
    parallelism: crate::process::parallelism::Proof,
    lane: &mut crate::cargo::Lane,
    attempt: crate::store::bundle::Attempt,
    budget: &node::GraphBudget,
    before_cargo: impl FnOnce() -> Result<(), node::Error>,
) -> Result<node::Bundled<Product>, node::Error> {
    let staging = std::time::Instant::now();
    let generated = attempt.generated();
    materialize(manifest, &inputs.carrier, &attempt)?;
    let target = attempt.target();
    let work = work_directory(context.rawr());
    // Cargo builds the project's one runner in place; the sealed bundle
    // receives a copy of the executable it produced. Its final artifacts go
    // beside it, since the runner may take the project's own binary name.
    let built = work.join("target");
    // The project's own Cargo builds the runner as `cargo build` builds the
    // project (D609.1): the rustup proxy picks the project's toolchain from
    // the project root, with the shell's environment and the project's Cargo
    // config, no `--target` and the project's profile. Its units are those
    // of the project's generation in its env's build directory, or, in a
    // local env, the ones `cargo build` compiles in the project's own, and
    // Cargo decides which are fresh.
    let Setup {
        environment,
        floor,
        directory,
        build,
    } = Setup::of(lane, context)?;
    let flags = environment.clone();
    let build_value = toml_edit::Value::from(build.to_string_lossy().as_ref()).to_string();
    let prefix = vec![
        OsString::from("--config"),
        OsString::from(format!("build.build-dir={build_value}")),
    ];
    let tail = vec![
        // Artifacts as JSON name every unit this build used; rustc's
        // diagnostics still render on stderr.
        OsString::from("--message-format=json-render-diagnostics"),
        // A crate of adapters that fails stops none beside it, so one
        // build reports every crate's errors; a failed base still stops
        // the crates on it.
        OsString::from("--keep-going"),
        OsString::from("--locked"),
        OsString::from("--manifest-path"),
        work.join("Cargo.toml").into_os_string(),
        OsString::from("--target-dir"),
        built.into_os_string(),
    ];
    let command = crate::process::Command::cargo(
        prefix,
        crate::process::CargoAction::RunnerBuild(parallelism),
        tail,
        context.project().to_path_buf(),
        environment.into_boxed_slice(),
    )?;
    before_cargo()?;
    let shared = directory.lock(context)?;
    let carrier = &inputs.carrier;
    let file_of = |path: &str| {
        manifest
            .files
            .iter()
            .find(|file| file.path() == path)
            .map_or(&[][..], |file| file.bytes())
    };
    let (generated_manifest, generated_lock) = (file_of("Cargo.toml"), file_of("Cargo.lock"));
    // The resolution named rawr's crate at the host's Cargo view, which has
    // no sources; the runner compiles it from the host.
    let relocated = std::str::from_utf8(generated_manifest)
        .ok()
        .and_then(crate::host::relocated);
    let generated_manifest = relocated
        .as_deref()
        .map_or(generated_manifest, str::as_bytes);
    // rawr's own runtime, compiled once per machine, unless this runner
    // can't link it (D620).
    let mut runtime = crate::runner::runtime::prepare(
        lane.compilers(),
        context,
        generated_manifest,
        generated_lock,
    )?;
    let level = crate::runner::runtime::opt_level(context.environment())
        .map_err(|reason| node::Error::Transform(reason.into_boxed_str()))?;
    // The project's path packages keep their paths under the workspace root,
    // so Cargo hashes them as the project's `cargo build` does (T277), and
    // under the project's key in a shared target, so they hash apart from
    // every other project's there (#2423).
    let workspace = rawr_location::workspace_root(context.project());
    let keyed = directory.keyed(context);
    let key = keyed.as_deref().and_then(crate::runner::mirror::key_of);
    let mirrored = std::str::from_utf8(generated_manifest)
        .ok()
        .map(|text| crate::runner::mirror::mirror(&workspace, &work, key.as_deref(), text));
    let version = keyed.as_deref().map(super::directory::runner_version);
    // The project's own lock, which the runner starts from (#1912, #2142),
    // and rawr's, whose floors a runner that compiles rawr raises it to
    // (#2144).
    let project_lock = fs::read(workspace.join("Cargo.lock")).ok();
    let host_lock = crate::host::root()
        .ok()
        .and_then(|root| fs::read(root.join("Cargo.lock")).ok());
    let sources = |runtime: Option<&crate::runner::runtime::Runtime>| {
        runner_sources(
            manifest,
            Rewrites {
                mirrored: mirrored.as_deref(),
                project_lock: project_lock.as_deref(),
                host_lock: host_lock.as_deref(),
                runtime,
                level: &level,
                version: version.as_deref(),
            },
        )
    };
    // The sources, with `settled` in place of their lock and without the
    // patches it leaves unused (`runner::patches`), and the carrier.
    let sync = |sources: &[(&str, std::borrow::Cow<'_, [u8]>)], settled: Option<&str>| {
        let files = sources.len() + 1;
        let pruned = settled.and_then(|settled| {
            let manifest = sources
                .iter()
                .find(|(path, _)| *path == "Cargo.toml")
                .and_then(|(_, bytes)| std::str::from_utf8(bytes).ok())?;
            crate::runner::patches::pruned(manifest, settled)
        });
        crate::runner::workspace::sync_sources(
            &work,
            sources
                .iter()
                .map(|(path, bytes)| match (*path, settled, &pruned) {
                    ("Cargo.toml", _, Some((manifest, _))) => (*path, manifest.as_bytes()),
                    ("Cargo.lock", _, Some((_, lock))) => (*path, lock.as_bytes()),
                    ("Cargo.lock", Some(settled), None) => (*path, settled.as_bytes()),
                    _ => (*path, bytes.as_ref()),
                })
                .chain([("rawr-generated-manifest.carrier", carrier.as_ref())]),
        )
        .map(|written| (written.len(), files))
        .map_err(|source| node::Error::Io {
            operation: "update the stable generated runner sources",
            path: work.clone(),
            source,
        })
    };
    // The sources for `runtime`, written with the lock cargo settles them
    // to. The runner keeps the project's versions and revisions: linked to
    // the shared runtime, it adds none of rawr's graph; compiling rawr in
    // the project, it adds rawr's graph (#1914).
    let mut stage = |runtime: Option<&crate::runner::runtime::Runtime>| {
        let staged = sources(runtime);
        crate::progress::runner_sources(staged.iter().map(|(path, bytes)| (*path, bytes.len())));
        // The lock cargo settled this one to, at an earlier build.
        let settled = settled_lock(&work, &staged);
        let (mut written, files) = sync(&staged, settled.as_deref())?;
        if settled.is_none() {
            let file = |name: &str| {
                staged
                    .iter()
                    .find(|(path, _)| *path == name)
                    .map_or(&[][..], |(_, bytes)| bytes.as_ref())
            };
            let cargo = match runtime {
                Some(runtime) => runtime.cargo().to_path_buf(),
                None => crate::runner::runtime::project_cargo(lane.compilers(), context)?,
            };
            crate::runner::runtime::settle_lock(
                &cargo,
                &work,
                context.project(),
                context.environment(),
                &manifests(&staged),
                file("Cargo.lock"),
            )?;
            // Cargo settled with every patch; the runner builds without the
            // ones it left unused.
            let settled = settled_lock(&work, &staged);
            written += sync(&staged, settled.as_deref())?.0;
        }
        Ok::<_, node::Error>((written, files))
    };
    let (written, files) = stage(runtime.as_ref())?;
    // Settled from the project's lock, the runner must build each package
    // at the version the bindings were generated against (#1912).
    if runtime.is_some() {
        let lock = work.join("Cargo.lock");
        let settled = fs::read_to_string(&lock).map_err(|source| node::Error::Io {
            operation: "read the runner's settled lockfile",
            path: lock,
            source,
        })?;
        if let Some(reason) = crate::runner::runtime::disagreement(generated_lock, &settled) {
            return Err(node::Error::Transform(reason.into_boxed_str()));
        }
    }
    let before = crate::deps::project::Before::take(&build);
    #[cfg(feature = "rustc-driver")]
    let _ = fs::remove_file(work.join(crate::bindings::RUNNER_SCRIPTS));
    crate::progress::runner_staged(staging.elapsed(), written, files);
    let run = || {
        let began = std::time::Instant::now();
        crate::process::project_cargo(&command, context.limits().process_limits())
            .and_then(|output| {
                // A failed adapter compilation still gives build-script
                // evidence that can explain a nightly/project API mismatch.
                // A build that succeeds records it from its one decoding.
                #[cfg(feature = "rustc-driver")]
                if !output.success() {
                    crate::bindings::record_runner_scripts(
                        &work,
                        &crate::cargo::messages::Messages::parse(output.stdout()),
                    );
                }
                output.checked(crate::process::Program::Cargo)
            })
            .inspect(|messages| crate::progress::runner_built(messages, began.elapsed()))
    };
    let name = if cfg!(windows) {
        "rawr-generated-runner.exe"
    } else {
        "rawr-generated-runner"
    };
    // What a build that succeeded leaves, read from its decoded messages.
    let finish = |messages: &crate::cargo::messages::Messages<'_>,
                  bytes: &[u8],
                  linked: bool|
     -> Result<(), node::Error> {
        #[cfg(feature = "rustc-driver")]
        crate::bindings::record_runner_scripts(&work, messages);
        // Cargo's JSON names the rawr crate's sources and the executable.
        // What another project's last build named is that project's.
        let kept = crate::deps::project::named_elsewhere(&build, &work);
        crate::deps::prune_rawr(&build, bytes, &kept);
        // Linked to the shared runtime, the copies of rawr that earlier
        // builds compiled in the project are stale.
        if linked {
            crate::deps::prune_rawr_from(&build, &crate::runner::runtime::host_sources(), &kept);
        }
        let holder = match &directory {
            Directory::Env(_) => crate::deps::project::Holder::Env,
            Directory::Project(_) => crate::deps::project::Holder::Project,
        };
        crate::deps::project::prune(&build, messages, &before, &work, holder);
        if let Directory::Env(env) = &directory {
            crate::deps::generations::retire(env, &work);
        }
        let destination = target.join("debug");
        let executable = runner_executable(messages).ok_or_else(|| {
            node::Error::Transform("the runner build named no runner executable".into())
        })?;
        // Copy (a clone on APFS) under the lock, before another build of this
        // project replaces the executable.
        let copy = destination.join(name);
        fs::create_dir_all(&destination)
            .and_then(|()| fs::copy(&executable, &copy))
            .map_err(|source| node::Error::Io {
                operation: "copy the built runner into its bundle",
                path: copy.clone(),
                source,
            })?;
        // Written frozen, the copy keeps the identity its digest is memoized
        // under through the bundle's freeze, so it is hashed once.
        crate::store::bundle::freeze_file(&copy)?;
        // The floor goes beside it, where the runner's rpath finds it.
        if let Some(floor) = &floor {
            floor.seal(messages, &destination, &copy, &flags)?;
        }
        first_exec(&copy);
        clear_uplifted(&work.join("target"), &executable);
        Ok(())
    };
    let first = run();
    let decoded = first
        .as_deref()
        .ok()
        .map(crate::cargo::messages::Messages::parse);
    // A runner that can't link the shared runtime, such as through a native
    // symbol both define, builds rawr in the project as before. It says so
    // once, and the project's next build goes there directly.
    let local = match (&runtime, &first, &decoded) {
        (Some(_), Err(crate::Error::Process { stderr, .. }), _) => {
            crate::runner::runtime::link_failure(stderr)
        }
        (Some(shared), _, Some(messages)) => shared.native_clash(messages),
        _ => None,
    };
    let (result, copied) = match local {
        None => {
            let copied = decoded
                .as_ref()
                .zip(first.as_deref().ok())
                .map(|(messages, bytes)| finish(messages, bytes, runtime.is_some()));
            drop(decoded);
            (first, copied)
        }
        Some(reason) => {
            drop(decoded);
            crate::runner::runtime::record_local(
                context.rawr(),
                generated_manifest,
                generated_lock,
                &reason,
            );
            runtime = None;
            stage(None)?;
            #[cfg(feature = "rustc-driver")]
            let _ = fs::remove_file(work.join(crate::bindings::RUNNER_SCRIPTS));
            let second = run();
            let copied = second.as_deref().ok().map(|bytes| {
                finish(
                    &crate::cargo::messages::Messages::parse(bytes),
                    bytes,
                    false,
                )
            });
            (second, copied)
        }
    };
    drop((shared, runtime));
    result.map_err(|error| {
        super::call_site::mapped(error, manifest.generated.source_map(), &manifest.files)
    })?;
    copied.transpose()?;
    let executable = crate::store::bundle::path(
        &target,
        Path::new(if cfg!(windows) {
            "debug/rawr-generated-runner.exe"
        } else {
            "debug/rawr-generated-runner"
        }),
    )?;
    let artifact = super::super::artifact::BuiltArtifactProof::seal_budgeted(
        &manifest.generated,
        &executable,
        &target,
        &[],
        budget,
    )
    .map_err(|error| node::Error::Transform(error.to_string().into_boxed_str()))?;
    let executable = Evidence::capture(&executable)?;
    let carrier = Evidence::capture(&crate::store::bundle::path(
        &generated,
        Path::new("rawr-generated-manifest.carrier"),
    )?)?;
    let reference = attempt.reference();
    let retained = retained::Stored::capture(
        &attempt.root_budgeted()?,
        reference,
        retained::Mode::Pending,
    )?;
    let seal = bundle_seal(
        reference,
        manifest.generated.digest(),
        &carrier,
        &executable,
        artifact.digest(),
        &retained,
    )?;
    let product = Product::capture(
        reference,
        frozen_mode(executable.mode),
        executable.bytes,
        executable.digest,
        &seal,
        manifest.generated.digest(),
        artifact.digest(),
        &retained,
    )?;
    let pending = attempt.seal_budgeted(seal, budget)?;
    node::Bundled::validate(product, pending, |product, pending| {
        product.revalidate_pending(pending, inputs, budget)
    })
}

/// Remove the files Cargo copied out beside the runner's `executable` in
/// `target`, the work directory's target directory, once the bundle holds
/// its copy (#1752). The bundle's copy is the runner, so none of them is
/// read, and one left there would be an older build's: an executable Cargo
/// linked before a store hit, or one a runner named after the project's
/// binary left (#1723). Cargo links them again at its next build, fresh or
/// not, and its own `.cargo-lock` files stay.
fn clear_uplifted(target: &Path, executable: &Path) {
    let Some(directory) = executable
        .parent()
        .filter(|parent| parent.starts_with(target))
    else {
        return;
    };
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let cargo_own = entry.file_name().as_encoded_bytes().starts_with(b".");
        if !cargo_own && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// The executable of the runner's binary target, from Cargo's
/// `compiler-artifact` message for the `rawr-generated-runner` package.
fn runner_executable(messages: &crate::cargo::messages::Messages<'_>) -> Option<PathBuf> {
    messages
        .iter()
        .filter(|message| {
            message.reason() == Some("compiler-artifact")
                && message
                    .package_id()
                    .is_some_and(|package| package.contains("rawr-generated-runner"))
        })
        .find_map(|message| message.executable().map(PathBuf::from))
}

/// What [`runner_sources`] makes of the generated sources.
struct Rewrites<'a, 'r> {
    /// The runner's manifest with the project's path packages placed
    /// ([`crate::runner::mirror`]).
    mirrored: Option<&'a str>,
    /// The project's own `Cargo.lock`.
    project_lock: Option<&'a [u8]>,
    /// Rawr's own `Cargo.lock`, in the host the runner compiles.
    host_lock: Option<&'a [u8]>,
    /// The shared runtime the runner links, when it can.
    runtime: Option<&'r crate::runner::runtime::Runtime>,
    level: &'r toml_edit::Item,
    version: Option<&'r str>,
}

/// The runner's sources as Cargo builds them: the generated files with the
/// mirrored manifest, linked to the shared `runtime` when there is one, else
/// with the `rawr` crate at the opt-level setting (T302), and with the
/// runner at `version` when it has one (`directory::runner_version`). The runner starts
/// from the project's own lock when it has one (#1912, #2142). Each
/// member's manifest and lock entry take the runner's dependencies and
/// version from the runner's as rewritten (`runner::workspace::member`).
fn runner_sources<'a, B>(
    manifest: &'a super::super::Manifest<super::super::Generated, B>,
    rewrites: Rewrites<'a, '_>,
) -> Vec<(&'a str, std::borrow::Cow<'a, [u8]>)> {
    use crate::runner::workspace;
    use std::borrow::Cow;
    let Rewrites {
        mirrored,
        project_lock,
        host_lock,
        runtime,
        level,
        version,
    } = rewrites;
    // Each member's manifest, parsed once for the packages it leaves out,
    // which no rewrite changes, and for its rewrite.
    let members = manifest
        .files
        .iter()
        .enumerate()
        .filter(|(_, file)| workspace::is_member_manifest(file.path()))
        .filter_map(|(index, file)| {
            let text = std::str::from_utf8(file.bytes()).ok()?;
            Some((index, text.parse::<toml_edit::DocumentMut>().ok()?))
        })
        .collect::<Vec<_>>();
    let without = workspace::member::exclusions(members.iter().map(|(_, document)| document));
    let mut sources = manifest
        .files
        .iter()
        .map(|file| {
            let path = file.path();
            let bytes = match path {
                "Cargo.toml" => {
                    let base = mirrored.map_or(file.bytes(), str::as_bytes);
                    std::str::from_utf8(base)
                        .ok()
                        .and_then(|text| runner_manifest(text, runtime, level, version))
                        .map_or(Cow::Borrowed(base), |text| Cow::Owned(text.into_bytes()))
                }
                "Cargo.lock" => {
                    // The runner's lock starts from the project's own, which
                    // cargo settles to what the runner adds, keeping every
                    // version the project pins (#1912). It has every package
                    // the project's workspace locks, which the harness's lock
                    // lacks: a runner's mirrored path crates are members of
                    // its workspace, so cargo resolves their dev-dependencies
                    // too, and a dependency the lock lacks makes cargo
                    // re-resolve its whole git source at the branch head its
                    // git database names, not the revision the project pins
                    // (#2142). Compiling rawr, it takes rawr's version of
                    // each package the project locks below rawr's floor
                    // (#2144, `runner::floors`).
                    let base = project_lock.unwrap_or(file.bytes());
                    let host = host_lock.filter(|_| runtime.is_none());
                    runner_lock(base, host, runtime, version, &without)
                        .map_or(Cow::Borrowed(base), |text| Cow::Owned(text.into_bytes()))
                }
                path => {
                    let rewired = match (runtime, std::str::from_utf8(file.bytes()).ok()) {
                        (Some(runtime), Some(text)) if workspace::is_build_script(path) => {
                            runtime.build_script(text)
                        }
                        (Some(runtime), Some(text)) if workspace::is_crate_root(path) => {
                            Some(runtime.main(text))
                        }
                        _ => None,
                    };
                    rewired.map_or(Cow::Borrowed(file.bytes()), |text| {
                        Cow::Owned(text.into_bytes())
                    })
                }
            };
            (path, bytes)
        })
        .collect::<Vec<_>>();
    // The runner's manifest as rewritten, read once for every member.
    let runner = sources
        .iter()
        .find(|(path, _)| *path == "Cargo.toml")
        .and_then(|(_, bytes)| std::str::from_utf8(bytes).ok())
        .and_then(|text| text.parse::<toml_edit::DocumentMut>().ok());
    if let Some(runner) = &runner {
        for (index, mut member) in members {
            if workspace::member::rebase(runner, &mut member).is_some() {
                sources[index].1 = Cow::Owned(member.to_string().into_bytes());
            }
        }
    }
    sources
}

/// The runner's manifest `text` as Cargo builds it ([`runner_sources`]),
/// parsed and written once. `None` when no rewrite changes it.
fn runner_manifest(
    text: &str,
    runtime: Option<&crate::runner::runtime::Runtime>,
    level: &toml_edit::Item,
    version: Option<&str>,
) -> Option<String> {
    let mut document = text.parse::<toml_edit::DocumentMut>().ok()?;
    let linked = match runtime {
        Some(runtime) => runtime.manifest(&mut document),
        None => crate::runner::runtime::with_opt_level(&mut document, level),
    };
    let versioned = version.and_then(|version| with_version("Cargo.toml", &mut document, version));
    (linked.is_some() || versioned.is_some()).then(|| document.to_string())
}

/// The runner's lockfile `bytes` as Cargo builds them ([`runner_sources`]):
/// raised to the floors of rawr's lock `host`, pruned for the shared
/// `runtime`, at `version`, and with each member's entry filled in but the
/// packages it leaves out (`without`), parsed and written once. `None` when
/// no rewrite changes it.
fn runner_lock(
    bytes: &[u8],
    host: Option<&[u8]>,
    runtime: Option<&crate::runner::runtime::Runtime>,
    version: Option<&str>,
    without: &std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
) -> Option<String> {
    let mut document = std::str::from_utf8(bytes)
        .ok()?
        .parse::<toml_edit::DocumentMut>()
        .ok()?;
    let raised = host
        .and_then(|host| {
            std::str::from_utf8(host)
                .ok()?
                .parse::<toml_edit::DocumentMut>()
                .ok()
        })
        .and_then(|host| crate::runner::floors::raise(&mut document, &host));
    let pruned = runtime.and_then(|runtime| runtime.lock(&mut document));
    let versioned = version.and_then(|version| with_version("Cargo.lock", &mut document, version));
    let filled = crate::runner::workspace::member::fill_lock(&mut document, without);
    (raised.is_some() || pruned.is_some() || versioned.is_some() || filled.is_some())
        .then(|| document.to_string())
}

/// The runner's manifest or lockfile `document`, as `path` names it, with
/// the runner at `version`. `None`, with `document` as it was, for any
/// other file or one without the runner.
fn with_version(path: &str, document: &mut toml_edit::DocumentMut, version: &str) -> Option<()> {
    let package: &mut dyn toml_edit::TableLike = match path {
        "Cargo.toml" => document.get_mut("package")?.as_table_like_mut()?,
        "Cargo.lock" => document
            .get_mut("package")?
            .as_array_of_tables_mut()?
            .iter_mut()
            .find(|package| {
                package.get("name").and_then(toml_edit::Item::as_str) == Some(RUNNER)
                    && !package.contains_key("source")
            })?,
        _ => return None,
    };
    package.insert("version", toml_edit::value(version));
    Some(())
}

/// The settled lock for the manifests and the pruned lock in `sources`
/// (`Runtime::settle_lock`).
fn settled_lock(work: &Path, sources: &[(&str, std::borrow::Cow<'_, [u8]>)]) -> Option<String> {
    let lock = sources
        .iter()
        .find(|(path, _)| *path == "Cargo.lock")
        .map(|(_, bytes)| bytes.as_ref())?;
    crate::runner::runtime::Runtime::settled_lock(work, &manifests(sources), lock)
}

/// Every manifest of the runner's workspace in `sources`, the runner's and
/// each member's, each after its path and length: what Cargo settles the
/// lock against. Each member depends on what its sources name (#2650), so
/// a member's manifest changes the lock apart from the runner's.
fn manifests(sources: &[(&str, std::borrow::Cow<'_, [u8]>)]) -> Vec<u8> {
    let named = sources.iter().filter(|(path, _)| {
        *path == "Cargo.toml" || crate::runner::workspace::is_member_manifest(path)
    });
    let mut manifests = Vec::new();
    for (path, bytes) in named {
        manifests.extend_from_slice(&(path.len() as u64).to_le_bytes());
        manifests.extend_from_slice(path.as_bytes());
        manifests.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        manifests.extend_from_slice(bytes);
    }
    manifests
}

/// Keep the generated sources in the bundle as the manifests of their parts,
/// which repeat the last generation's and the facade's, and the `carrier`
/// whole. Cargo builds the work directory's copy (`work_directory`).
fn materialize<B>(
    manifest: &super::super::Manifest<super::super::Generated, B>,
    carrier: &[u8],
    attempt: &crate::store::bundle::Attempt,
) -> Result<(), node::Error> {
    let generated = attempt.generated();
    let parts = attempt.parts();
    for file in &manifest.files {
        joined(&generated, file.path())?;
    }
    // Until the index is in the bundle, nothing else names its parts.
    let hold = crate::store::parts::Hold::take(&parts)?;
    let index = crate::store::parts::sources::write(
        &parts,
        manifest
            .files
            .iter()
            .map(|file| (file.path(), file.bytes(), *file.digest())),
    )?;
    write_new(&generated.join(crate::store::parts::sources::FILE), &index)?;
    drop(hold);
    write_new(&generated.join("rawr-generated-manifest.carrier"), carrier)
}

/// The directory Cargo builds this project's runner from,
/// `<target>/rawr/runner`. Its path stays the same across edits, so Cargo keeps
/// one unit and rustc its incremental state for it. The sealed bundle keeps
/// its own copy of every file.
fn work_directory(rawr: &Path) -> PathBuf {
    rawr.join("runner")
}

#[derive(Clone)]
struct Inputs {
    build: rawr_import_model::bridge::BuildRequestKey,
    manifest: [u8; 32],
    /// The carrier, encoded once for every file and check that needs it.
    carrier: Box<[u8]>,
    carrier_digest: [u8; 32],
    files: Box<[InputFile]>,
}

#[derive(Clone)]
struct InputFile {
    path: Box<str>,
    bytes: usize,
    digest: [u8; 32],
}

impl Inputs {
    fn capture<B>(
        manifest: &super::super::Manifest<super::super::Generated, B>,
    ) -> Result<Self, node::Error> {
        let mut files = Vec::new();
        files
            .try_reserve_exact(manifest.files.len())
            .map_err(|_| node::Error::Allocation)?;
        for file in &manifest.files {
            files.push(InputFile {
                path: file.path().into(),
                bytes: file.bytes().len(),
                digest: *file.digest(),
            });
        }
        let carrier = manifest
            .generated
            .carrier()
            .map_err(|error| node::Error::Transform(error.to_string().into_boxed_str()))?;
        Ok(Self {
            build: manifest.generated.build_request_key(),
            manifest: manifest.generated.digest(),
            carrier_digest: Sha256::digest(&carrier).into(),
            carrier,
            files: files.into_boxed_slice(),
        })
    }

    fn validate(&self, root: &Path) -> Result<(), node::Error> {
        let generated = crate::store::bundle::path(root, Path::new("generated"))?;
        let path =
            crate::store::bundle::path(&generated, Path::new(crate::store::parts::sources::FILE))?;
        let index = crate::store::read_whole(&path)?;
        let entries = crate::store::parts::sources::entries(&index)?;
        let same = entries.len() == self.files.len()
            && entries.iter().zip(&self.files).all(|(entry, file)| {
                entry.path == &*file.path
                    && usize::try_from(entry.length).is_ok_and(|length| length == file.bytes)
                    && entry.digest == file.digest
            });
        if !same {
            return Err(node::Error::Corrupt {
                path,
                reason: "runner bundle generated input changed",
            });
        }
        validate_file(
            &crate::store::bundle::path(&generated, Path::new("rawr-generated-manifest.carrier"))?,
            self.carrier.len(),
            self.carrier_digest,
        )?;
        Ok(())
    }
}

struct Product {
    canonical: Box<[u8]>,
    reference: crate::store::bundle::BundleRef,
    mode: u32,
    executable_bytes: u64,
    executable_digest: [u8; 32],
    seal_bytes: usize,
    seal_digest: [u8; 32],
    manifest: [u8; 32],
    artifact: [u8; 32],
    retained: [u8; 32],
    native: [u8; 32],
}

impl Product {
    pub(crate) fn bundle_commitment(&self) -> crate::store::bundle::BundleCommitment {
        crate::store::bundle::BundleCommitment::new(
            self.reference,
            self.seal_bytes,
            self.seal_digest,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn capture(
        reference: crate::store::bundle::BundleRef,
        mode: u32,
        executable_bytes: u64,
        executable_digest: [u8; 32],
        seal: &[u8],
        manifest: [u8; 32],
        artifact: [u8; 32],
        retained: &retained::Stored,
    ) -> Result<Self, node::Error> {
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(PRODUCT_BYTES)
            .map_err(|_| node::Error::Allocation)?;
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&SCHEMA.to_le_bytes());
        bytes.extend_from_slice(&reference.execution().as_bytes());
        bytes.extend_from_slice(&reference.id().as_bytes());
        bytes.extend_from_slice(&mode.to_le_bytes());
        bytes.extend_from_slice(&executable_bytes.to_le_bytes());
        bytes.extend_from_slice(&executable_digest);
        bytes.extend_from_slice(&(seal.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&<[u8; 32]>::from(Sha256::digest(seal)));
        bytes.extend_from_slice(&manifest);
        bytes.extend_from_slice(&artifact);
        bytes.extend_from_slice(&retained.digest());
        bytes.extend_from_slice(&retained.native_identity(artifact));
        assert_eq!(
            bytes.len(),
            PRODUCT_BYTES,
            "a product encodes to its fixed width"
        );
        Self::decode_canonical(bytes.into_boxed_slice())
    }

    fn decode_canonical(canonical: Box<[u8]>) -> Result<Self, node::Error> {
        validate(&canonical)?;
        let reference = crate::store::bundle::BundleRef::new(
            node::ExecutionKey::from_bytes(array_at(&canonical, 12)?),
            crate::store::bundle::BundleId::from_bytes(array_at(&canonical, 44)?),
        );
        Ok(Self {
            mode: u32_at(&canonical, 76)?,
            executable_bytes: u64_at(&canonical, 80)?,
            executable_digest: array_at(&canonical, 88)?,
            seal_bytes: usize::try_from(u64_at(&canonical, 120)?).unwrap_or(usize::MAX),
            seal_digest: array_at(&canonical, 128)?,
            manifest: array_at(&canonical, 160)?,
            artifact: array_at(&canonical, 192)?,
            retained: array_at(&canonical, 224)?,
            native: array_at(&canonical, 256)?,
            canonical,
            reference,
        })
    }

    fn revalidate(
        &self,
        store: &crate::store::Store,
        inputs: &Inputs,
        budget: &node::GraphBudget,
    ) -> Result<Box<[u8]>, node::Error> {
        if self.manifest != inputs.manifest {
            return Err(node::Error::Codec(
                "runner bundle generated manifest changed",
            ));
        }
        let key = node::content_digest::<Self>(&self.canonical);
        let root = crate::store::bundle::validate_complete(
            store.root(),
            self.reference,
            node::Kind::Runner,
            EXECUTION_SCHEMA,
            key,
            self.seal_bytes,
            self.seal_digest,
            budget,
        )?;
        self.revalidate_root(&root, inputs, retained::Mode::Frozen, budget)?;
        Ok(self.canonical.clone())
    }

    fn revalidate_pending(
        &self,
        pending: &crate::store::bundle::Pending,
        inputs: &Inputs,
        budget: &node::GraphBudget,
    ) -> Result<Box<[u8]>, node::Error> {
        let root = pending.validate_unpublished_budgeted(
            self.reference,
            self.seal_bytes,
            self.seal_digest,
            budget,
        )?;
        self.revalidate_root(&root, inputs, retained::Mode::Pending, budget)?;
        Ok(self.canonical.clone())
    }

    fn revalidate_root(
        &self,
        root: &Path,
        inputs: &Inputs,
        mode: retained::Mode,
        budget: &node::GraphBudget,
    ) -> Result<retained::Stored, node::Error> {
        inputs.validate(root)?;
        let retained = self.inventory(root, inputs)?;
        retained.replay(root, mode, budget)?;
        let executable_path = crate::store::bundle::path(
            root,
            Path::new(if cfg!(windows) {
                "target/debug/rawr-generated-runner.exe"
            } else {
                "target/debug/rawr-generated-runner"
            }),
        )?;
        let executable = Evidence::capture(&executable_path)?;
        if frozen_mode(executable.mode) != self.mode
            || executable.bytes != self.executable_bytes
            || executable.digest != self.executable_digest
        {
            return Err(node::Error::Corrupt {
                path: executable_path,
                reason: "runner bundle executable changed",
            });
        }
        Ok(retained)
    }

    fn inventory(&self, root: &Path, inputs: &Inputs) -> Result<retained::Stored, node::Error> {
        let seal_path = crate::store::bundle::path(root, Path::new("seal"))?;
        let seal = crate::store::read_whole(&seal_path)?;
        if seal.len() != self.seal_bytes
            || <[u8; 32]>::from(Sha256::digest(&seal)) != self.seal_digest
            || seal.get(..8) != Some(BUNDLE_MAGIC)
            || u32_at(&seal, 8)? != BUNDLE_SCHEMA
            || array_at(&seal, 12)? != self.reference.execution().as_bytes()
            || array_at(&seal, 44)? != self.reference.id().as_bytes()
            || array_at(&seal, 76)? != self.manifest
            || self.manifest != inputs.manifest
            || u64_at(&seal, 108)? != inputs.carrier.len() as u64
            || array_at(&seal, 116)? != inputs.carrier_digest
            || u64_at(&seal, 148)? != self.executable_bytes
            || array_at(&seal, 156)? != self.executable_digest
            || u32_at(&seal, 188)? != self.mode
            || array_at(&seal, 192)? != self.artifact
            || array_at(&seal, 224)? != self.retained
            || array_at(&seal, 256)? != self.native
            || u64_at(&seal, 288)? != seal.len().saturating_sub(BUNDLE_HEADER_BYTES) as u64
        {
            return Err(node::Error::Codec("runner complete bundle seal changed"));
        }
        let stored = retained::Stored::decode(
            seal.get(BUNDLE_HEADER_BYTES..)
                .ok_or(node::Error::Codec("runner inventory missing"))?,
            root,
            self.reference,
        )?;
        if stored.digest() != self.retained || stored.native_identity(self.artifact) != self.native
        {
            return Err(node::Error::Codec("runner native identity changed"));
        }
        Ok(stored)
    }

    fn native(
        &self,
        store: &crate::store::Store,
        inputs: &Inputs,
        manifest: &rawr_import_model::runner::manifest::GeneratedManifest,
        pin: crate::store::bundle::Guard,
    ) -> Result<super::super::Native, super::Error> {
        self.revalidate(store, inputs, store.graph_budget())?;
        let root = crate::store::bundle::path(store.root(), &self.reference.relative_budgeted()?)?;
        let target = crate::store::bundle::path(&root, Path::new("target"))?;
        let executable = crate::store::bundle::path(
            &target,
            Path::new(if cfg!(windows) {
                "debug/rawr-generated-runner.exe"
            } else {
                "debug/rawr-generated-runner"
            }),
        )?;
        let artifact = super::super::artifact::BuiltArtifactProof::seal_budgeted(
            manifest,
            &executable,
            &target,
            &[],
            store.graph_budget(),
        )?;
        if artifact.digest() != self.artifact {
            return Err(node::Error::Corrupt {
                path: executable,
                reason: "runner bundle artifact proof changed",
            }
            .into());
        }
        let stored = self.inventory(&root, inputs)?;
        let retained = retained::Proof::validate(
            stored,
            store.clone(),
            retained::Control {
                schema: EXECUTION_SCHEMA,
                key: node::content_digest::<Self>(&self.canonical),
                seal_bytes: self.seal_bytes,
                seal_digest: self.seal_digest,
            },
        )?;
        Ok(super::super::Native::Shared {
            artifact,
            retained,
            _pin: pin,
        })
    }
}

impl node::Value for Product {
    const KIND: node::Kind = node::Kind::Runner;
    const SCHEMA: u32 = EXECUTION_SCHEMA;

    fn encode(&self) -> Result<Box<[u8]>, node::Error> {
        validate(&self.canonical)?;
        Ok(self.canonical.clone())
    }

    fn decode(bytes: &[u8]) -> Result<Self, node::Error> {
        validate(bytes)?;
        Self::decode_canonical(bytes.to_vec().into_boxed_slice())
    }
}

struct Evidence {
    bytes: u64,
    digest: [u8; 32],
    mode: u32,
}

impl Evidence {
    fn capture(path: &Path) -> Result<Self, node::Error> {
        let parent = path
            .parent()
            .ok_or_else(|| node::Error::Shape(path.to_path_buf()))?;
        if retained::directory(parent)? != parent {
            return Err(node::Error::OutsideRoot(path.to_path_buf()));
        }
        let metadata = fs::symlink_metadata(path).map_err(|source| node::Error::Io {
            operation: "inspect runner bundle file",
            path: path.to_path_buf(),
            source,
        })?;
        if metadata.file_type().is_symlink()
            || !metadata.is_file()
            || crate::store::bundle::hard_linked(&metadata)
        {
            return Err(node::Error::Shape(path.to_path_buf()));
        }
        let digest = retained::hash(path, &metadata)?;
        Ok(Self {
            bytes: metadata.len(),
            digest,
            mode: mode(&metadata),
        })
    }
}

fn bundle_seal(
    reference: crate::store::bundle::BundleRef,
    manifest: [u8; 32],
    carrier: &Evidence,
    executable: &Evidence,
    artifact: [u8; 32],
    retained: &retained::Stored,
) -> Result<Box<[u8]>, node::Error> {
    let length = BUNDLE_HEADER_BYTES
        .checked_add(retained.bytes().len())
        .ok_or(node::Error::Allocation)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| node::Error::Allocation)?;
    bytes.extend_from_slice(BUNDLE_MAGIC);
    bytes.extend_from_slice(&BUNDLE_SCHEMA.to_le_bytes());
    bytes.extend_from_slice(&reference.execution().as_bytes());
    bytes.extend_from_slice(&reference.id().as_bytes());
    bytes.extend_from_slice(&manifest);
    bytes.extend_from_slice(&carrier.bytes.to_le_bytes());
    bytes.extend_from_slice(&carrier.digest);
    bytes.extend_from_slice(&executable.bytes.to_le_bytes());
    bytes.extend_from_slice(&executable.digest);
    bytes.extend_from_slice(&frozen_mode(executable.mode).to_le_bytes());
    bytes.extend_from_slice(&artifact);
    bytes.extend_from_slice(&retained.digest());
    bytes.extend_from_slice(&retained.native_identity(artifact));
    bytes.extend_from_slice(&(retained.bytes().len() as u64).to_le_bytes());
    assert_eq!(
        bytes.len(),
        BUNDLE_HEADER_BYTES,
        "a bundle's header encodes to its fixed width"
    );
    bytes.extend_from_slice(retained.bytes());
    Ok(bytes.into_boxed_slice())
}

fn validate(bytes: &[u8]) -> Result<(), node::Error> {
    if bytes.len() != PRODUCT_BYTES {
        return Err(node::Error::Codec(
            "cached runner bundle product length changed",
        ));
    }
    if bytes.get(..8) != Some(MAGIC) || u32_at(bytes, 8)? != SCHEMA {
        return Err(node::Error::Codec(
            "cached runner bundle product schema changed",
        ));
    }
    validate_mode(u32_at(bytes, 76)?)?;
    if usize::try_from(u64_at(bytes, 120)?).unwrap_or(usize::MAX) <= BUNDLE_HEADER_BYTES {
        return Err(node::Error::Codec("runner bundle seal length changed"));
    }
    Ok(())
}

fn validate_file(path: &Path, expected: usize, digest: [u8; 32]) -> Result<(), node::Error> {
    let evidence = Evidence::capture(path)?;
    if usize::try_from(evidence.bytes).unwrap_or(usize::MAX) != expected
        || evidence.digest != digest
    {
        return Err(node::Error::Corrupt {
            path: path.to_path_buf(),
            reason: "runner bundle generated input changed",
        });
    }
    Ok(())
}

fn joined(root: &Path, relative: &str) -> Result<PathBuf, node::Error> {
    let relative = Path::new(relative);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(node::Error::OutsideRoot(relative.to_path_buf()));
    }
    Ok(root.join(relative))
}

/// macOS assesses a newly written executable on its first exec, about 0.9 s
/// for Gallery's runner; later execs of the same file start in a few
/// milliseconds. Exec the bundle's copy once now, without the protocol
/// environment so it exits at once, and that cost overlaps hashing, sealing
/// and publication instead of delaying the swap.
fn first_exec(executable: &Path) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let child = std::process::Command::new(executable)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut child) = child {
        std::thread::spawn(move || drop(child.wait()));
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), node::Error> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|source| node::Error::Io {
            operation: "create generated runner file",
            path: path.to_path_buf(),
            source,
        })?;
    // Not synced: the bundle is a recomputable cache whose
    // members are validated before use, and its freeze syncs the root.
    file.write_all(bytes).map_err(|source| node::Error::Io {
        operation: "write generated runner file",
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(all(test, feature = "test-fixtures"))]
fn executable(target: &Path) -> PathBuf {
    let name = if cfg!(windows) {
        "rawr-generated-runner.exe"
    } else {
        "rawr-generated-runner"
    };
    target.join("debug").join(name)
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, node::Error> {
    bytes
        .get(offset..offset.saturating_add(4))
        .and_then(|bytes| bytes.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or(node::Error::Codec("runner bundle u32 is truncated"))
}

fn u64_at(bytes: &[u8], offset: usize) -> Result<u64, node::Error> {
    bytes
        .get(offset..offset.saturating_add(8))
        .and_then(|bytes| bytes.try_into().ok())
        .map(u64::from_le_bytes)
        .ok_or(node::Error::Codec("runner bundle u64 is truncated"))
}

fn array_at(bytes: &[u8], offset: usize) -> Result<[u8; 32], node::Error> {
    bytes
        .get(offset..offset.saturating_add(32))
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or(node::Error::Codec("runner bundle digest is truncated"))
}

#[cfg(unix)]
fn mode(metadata: &fs::Metadata) -> u32 {
    use std::os::unix::fs::MetadataExt as _;
    metadata.mode() & 0o777
}

#[cfg(not(unix))]
fn mode(metadata: &fs::Metadata) -> u32 {
    u32::from(metadata.permissions().readonly())
}

#[cfg(unix)]
const fn frozen_mode(mode: u32) -> u32 {
    if mode & 0o111 != 0 {
        0o555
    } else {
        0o444
    }
}

#[cfg(not(unix))]
const fn frozen_mode(_mode: u32) -> u32 {
    1
}

#[cfg(unix)]
fn validate_mode(mode: u32) -> Result<(), node::Error> {
    if matches!(mode, 0o444 | 0o555) {
        Ok(())
    } else {
        Err(node::Error::Codec("runner bundle mode is invalid"))
    }
}

#[cfg(not(unix))]
fn validate_mode(mode: u32) -> Result<(), node::Error> {
    if mode == 1 {
        Ok(())
    } else {
        Err(node::Error::Codec("runner bundle mode is invalid"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::Value as _;

    #[test]
    fn runner_product_requires_complete_schema_and_bounded_inventory() {
        let mut bytes = vec![0; PRODUCT_BYTES];
        bytes[..8].copy_from_slice(MAGIC);
        bytes[8..12].copy_from_slice(&SCHEMA.to_le_bytes());
        bytes[76..80].copy_from_slice(&frozen_mode(0o755).to_le_bytes());
        bytes[120..128].copy_from_slice(&((BUNDLE_HEADER_BYTES + 1000) as u64).to_le_bytes());
        let product = Product::decode(&bytes).unwrap();
        assert_eq!(product.encode().unwrap().as_ref(), bytes);
        let mut old = bytes.clone();
        old[8..12].copy_from_slice(&2_u32.to_le_bytes());
        assert!(Product::decode(&old).is_err());
        assert!(Product::decode(&bytes[..224]).is_err());
        bytes[120..128].copy_from_slice(&228_u64.to_le_bytes());
        assert!(Product::decode(&bytes).is_err());
    }

    /// The runner's lock and manifest, parsed and written once, are the
    /// bytes each rewrite gives when it reads the text the last one wrote.
    #[test]
    fn the_runner_lock_and_manifest_rewrite_in_one_pass_as_one_by_one() {
        use std::collections::{BTreeMap, BTreeSet};
        use toml_edit::DocumentMut;

        let runtime = crate::runner::runtime::tests::runtime();
        let version = "0.0.0+ab";
        let reparsed = |document: DocumentMut| document.to_string().parse::<DocumentMut>().unwrap();
        let lock = "version = 4\n\n\
            [[package]]\nname = \"itoa\"\nversion = \"1.0.15\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n\
            [[package]]\nname = \"rawr\"\nversion = \"0.3.3\"\ndependencies = [\n \"itoa\",\n \"smartstring\",\n]\n\n\
            [[package]]\nname = \"rawr-generated-runner\"\nversion = \"0.0.0\"\ndependencies = [\n \"zeta\",\n \"itoa\",\n \"rawr\",\n \"rawr-generated-runner-adapters-iced\",\n \"rawr-generated-runner-base\",\n]\n\n\
            [[package]]\nname = \"rawr-generated-runner-adapters-iced\"\nversion = \"0.0.0\"\ndependencies = [\n \"rawr-generated-runner-base\",\n]\n\n\
            [[package]]\nname = \"rawr-generated-runner-base\"\nversion = \"0.0.0\"\n\n\
            [[package]]\nname = \"smartstring\"\nversion = \"1.0.1\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n\
            [[package]]\nname = \"zeta\"\nversion = \"1.0.0\"\n";
        let without = BTreeMap::from([(
            "rawr-generated-runner-adapters-iced".to_owned(),
            BTreeSet::from(["zeta".to_owned()]),
        )]);
        let mut document = lock.parse::<DocumentMut>().unwrap();
        runtime.lock(&mut document).unwrap();
        let mut document = reparsed(document);
        with_version("Cargo.lock", &mut document, version).unwrap();
        let mut document = reparsed(document);
        crate::runner::workspace::member::fill_lock(&mut document, &without).unwrap();
        let once = runner_lock(
            lock.as_bytes(),
            None,
            Some(&runtime),
            Some(version),
            &without,
        )
        .expect("the lock is rewritten");
        assert_eq!(once, document.to_string());
        assert!(!once.contains("smartstring"), "{once}");

        let manifest = "[workspace]\n\n[package]\nname = \"rawr-generated-runner\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
            [dependencies]\n__rawr_internal = { package = \"rawr\", path = \"/hosts/a\" }\nitoa = \"1\"\n\n\
            [profile.dev.package.\"path+file:///hosts/a#rawr@0.3.3\"]\nopt-level = 3\n";
        let level = toml_edit::value("1");
        for linked in [Some(&runtime), None] {
            let mut document = manifest.parse::<DocumentMut>().unwrap();
            match linked {
                Some(runtime) => runtime.manifest(&mut document).unwrap(),
                None => crate::runner::runtime::with_opt_level(&mut document, &level).unwrap(),
            }
            let mut document = reparsed(document);
            with_version("Cargo.toml", &mut document, version).unwrap();
            let once = runner_manifest(manifest, linked, &level, Some(version))
                .expect("the manifest is rewritten");
            assert_eq!(once, document.to_string());
        }
        assert_eq!(
            runner_manifest("[package]\nname = \"plain\"\n", None, &level, None),
            None
        );
    }
}
