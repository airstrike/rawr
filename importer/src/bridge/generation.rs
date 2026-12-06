//! Generation: a request key to its sealed generated manifest, by the
//! generator it is handed, through the overlay node its profile keeps.

use super::request;
use crate::node;
use crate::runner::overlay;
use rawr_import_model::runner::manifest;

// v3: the generated source never reads the Rawr snapshot, so a Rawr-only edit
// reuses the overlay instead of regenerating identical source.
// v4: nor the native build, but for the harness's manifest and lock and the
// path packages, so a native edit that leaves them reuses it too (#1821).
const DOMAIN: &[u8] = b"rawr.generated.overlay/v4";

impl<B: rawr_import_model::surface::Runner> super::GenerationRequestKey<B> {
    /// Generate this request's runner with `generator` and seal its
    /// manifest: the overlay its profile kept, or else `generator`'s
    /// rendering, whose paths are checked against the runner's workspace
    /// and whose files are hashed here, with the rows `generator` gives.
    /// It is the only way to a generated manifest, whose files the
    /// request's generator rendered for exactly this request, hashed and
    /// bound here; which crate wrote them is not sealed.
    ///
    /// # Errors
    ///
    /// The request's sources can't be rendered, or a cache entry it read
    /// went stale.
    ///
    /// # Panics
    ///
    /// `generator` is another than the one this request is for.
    pub fn generate(
        self,
        generator: super::Generator<B>,
    ) -> Result<crate::runner::Manifest<crate::runner::Generated, B>, request::Error> {
        assert_eq!(
            self.generator(),
            generator.version(),
            "a binary that generates keys its requests for the generator it links"
        );
        // A launch is building its runner from here, a build hit included:
        // its sources are generated first.
        crate::progress::stage(3, "generating your program's runner");
        let began = std::time::Instant::now();
        // Under `RAWR_VERBOSE`, what keys the runner's sources: the build
        // request key, the rendering key, the profile parent's read-set
        // receipt, which the kept overlay is found under, and the branch
        // (#2698).
        if crate::progress::verbose() {
            let (branch, receipt) = match &self.profile {
                super::profile::Profile::Historical(pair) => {
                    ("historical", Some(pair.generated_fragment().digest()))
                }
                profile => match profile.node_chain() {
                    Some(chain) => ("cached", Some(chain.current_parent().read_set().digest())),
                    None => ("uncached", None),
                },
            };
            let rendering = self.rendering_key();
            let hex = |bytes: &[u8]| {
                bytes
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            };
            crate::process::say(format_args!(
                "rawr-import: generating the runner's sources ({branch}): build key {}, rendering key {}, parent receipt {}",
                hex(self.build.as_bytes()),
                hex(&rendering),
                receipt.map_or_else(|| "none".to_owned(), |receipt| receipt.to_string()),
            ));
        }
        let generated = if matches!(&self.profile, super::profile::Profile::Historical(_)) {
            historical(self, generator)
        } else if self.profile.node_chain().is_some() {
            cached(self, generator)
        } else {
            crate::metrics::executed(crate::metrics::NodeKind::Overlay, || {
                uncached(self, generator)
            })
        };
        crate::progress::runner_generated(
            began.elapsed(),
            generated
                .as_ref()
                .map_or(0, |manifest| manifest.files.len()),
        );
        generated
    }
}

/// `key`'s runner with no profile node: `generator`'s rendering, sealed
/// with no overlay.
fn uncached<B: rawr_import_model::surface::Runner>(
    key: super::GenerationRequestKey<B>,
    generator: super::Generator<B>,
) -> Result<crate::runner::Manifest<crate::runner::Generated, B>, request::Error> {
    let rows = table(&key, generator)?;
    let product = rendered(&key, generator, &rows)?;
    assemble(key, &product, rows, None)
}

/// The runner table's rows `generator` gives `key`, whose first carry its
/// plans' identities in the plans' order.
fn table<B: rawr_import_model::surface::Runner>(
    key: &super::GenerationRequestKey<B>,
    generator: super::Generator<B>,
) -> Result<Box<[rawr_import_model::runner::manifest::Entry]>, request::Error> {
    let rows = generator.entries(&key.request)?;
    let plans = key.request.plans();
    if rows.len() < plans.len()
        || plans
            .iter()
            .zip(&rows)
            .any(|(plan, row)| plan.identity().as_bytes() != row.identity())
    {
        return Err(request::drift("generated entry identities"));
    }
    Ok(rows)
}

/// `generator`'s rendering of `key`, sealed into an overlay's product with
/// `rows`: the harness it renders from is read and checked here.
fn rendered<B: rawr_import_model::surface::Runner>(
    key: &super::GenerationRequestKey<B>,
    generator: super::Generator<B>,
    rows: &[rawr_import_model::runner::manifest::Entry],
) -> Result<overlay::Product, request::Error> {
    let harness = key
        .native
        .runner_harness(key.request.allocation().limits().1)?;
    let paths = key.native.runner_path_packages();
    let rendering = super::Rendering::new(&key.request, &harness, &paths, key.profile.value());
    overlay::Product::seal(generator.render(&rendering)?, rows)
}

/// The generated manifest of the runner `product` holds for `key`, with
/// `rows`, under `chain`, the profile node the overlay was found under.
fn assemble<B: rawr_import_model::surface::Runner>(
    mut key: super::GenerationRequestKey<B>,
    product: &overlay::Product,
    rows: Box<[rawr_import_model::runner::manifest::Entry]>,
    chain: Option<crate::node::Chain>,
) -> Result<crate::runner::Manifest<crate::runner::Generated, B>, request::Error> {
    // The inventory receives the whole JSON target rather than the remainder
    // after `total`: the remainder is not a gate, and a generation
    // already past its target must not turn the inventory's own comparison
    // into a refusal. It pairs the plans' rows with the plans one to one.
    let plans = key.request.plans().len();
    let coverage = rawr_import_model::runner::manifest::coverage::Inventory::project(
        &mut key.request,
        &rows[..plans],
        key.profile.value(),
    )?;
    let (generated, files) = product.manifest(key.build, rows, coverage, key.generator())?;
    Ok(crate::runner::Manifest {
        request: key.request,
        native: key.native,
        profile: key.profile.into_current()?,
        revision: key.revision,
        generated,
        files,
        chain,
        overlay: None,
        phase: crate::runner::Generated { _private: () },
    })
}

/// `key`'s runner under its current profile node: the overlay kept there,
/// or else `generator`'s rendering, which the node keeps.
fn cached<B: rawr_import_model::surface::Runner>(
    key: super::GenerationRequestKey<B>,
    generator: super::Generator<B>,
) -> Result<crate::runner::Manifest<crate::runner::Generated, B>, request::Error> {
    let chain = key.profile.node_chain().cloned().ok_or_else(|| {
        request::Error::Node(Box::new(node::Error::State(
            "cached overlay lost its generated-profile parent",
        )))
    })?;
    let authority = authority(&key)?;
    let rows = table(&key, generator)?;
    let retained = key.request.owns_runner() && chain.retention().is_some();
    let (product, overlay) = if retained {
        overlay::evaluate_retained(&chain, &authority, || render(&key, generator, &rows))
            .map_err(|error| request::Error::Node(Box::new(error)))?
    } else {
        let product = overlay::evaluate(&chain, &authority, || render(&key, generator, &rows))?;
        let overlay = if let Some(initial) = chain.retention() {
            let retention = initial
                .extend_current(&product)
                .map_err(|error| request::Error::Node(Box::new(error)))?;
            node::Chain::validated_retained(chain.context().clone(), &product, retention)
                .map_err(|error| request::Error::Node(Box::new(error)))?
        } else {
            chain.child(&product)
        };
        let overlay = overlay::Overlay::from_current(overlay)
            .map_err(|error| request::Error::Node(Box::new(error)))?;
        (node::staging::Owned::Current(product), overlay)
    };
    let mut manifest = assemble(key, product.value(), rows, Some(chain))?;
    manifest.overlay = Some(overlay);
    Ok(manifest)
}

/// Carry owned profile generation to the fresh harness-render consumer.
fn historical<B: rawr_import_model::surface::Runner>(
    key: super::GenerationRequestKey<B>,
    generator: super::Generator<B>,
) -> Result<crate::runner::Manifest<crate::runner::Generated, B>, request::Error> {
    use node::staging::{Outcome, Owned, Recipe};
    let super::profile::Profile::Historical(pair) = &key.profile else {
        return cached(key, generator);
    };
    let context = pair.context.clone();
    let initial = pair.retention.try_clone().map_err(node_error)?;
    let recipe = Recipe::<overlay::Product>::from_inputs(
        &context,
        &[pair.generated.input()],
        &authority(&key)?,
    )
    .map_err(node_error)?;
    let rows = table(&key, generator)?;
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
            let overlay = overlay::Overlay::retain(&chain, &product)?;
            Ok((product, overlay, key, chain))
        })
        .map_err(node_error)?;
    let mut manifest = assemble(key, product.value(), rows, Some(chain))?;
    manifest.overlay = Some(overlay);
    Ok(manifest)
}

fn node_error(error: node::Error) -> request::Error {
    request::Error::Node(Box::new(error))
}

/// The product of `generator`'s rendering of `key` with `rows`, for the
/// overlay node a miss runs.
fn render<B: rawr_import_model::surface::Runner>(
    key: &super::GenerationRequestKey<B>,
    generator: super::Generator<B>,
    rows: &[manifest::Entry],
) -> Result<overlay::Product, node::Error> {
    // Under `RAWR_VERBOSE`, that no kept overlay had these sources
    // (#2698).
    if crate::progress::verbose() {
        crate::process::say("rawr-import: no kept overlay; rendering the runner's sources");
    }
    rendered(key, generator, rows)
        .map_err(|error| node::Error::Transform(error.to_string().into_boxed_str()))
}

/// The overlay's own inputs, under its profile parent: the request's
/// generator and what rendering its sources reads
/// ([`super::GenerationRequestKey::rendering_key`]), not the build
/// request, which carries the native build. The product holds nothing else
/// of the request: its assembly adds the build request key. So a native
/// edit that leaves what rendering reads as it was, as a private field's
/// does, finds the overlay its last rendering kept and renders and stores
/// nothing (#1821).
fn authority<B: rawr_import_model::surface::Runner>(
    key: &super::GenerationRequestKey<B>,
) -> Result<Box<[u8]>, request::Error> {
    let rendering = key.rendering_key();
    let mut authority = Vec::new();
    authority
        .try_reserve_exact(DOMAIN.len().saturating_add(4 + rendering.len()))
        .map_err(|_| request::Error::Allocation)?;
    authority.extend_from_slice(DOMAIN);
    authority.extend_from_slice(&key.generator().get().to_le_bytes());
    authority.extend_from_slice(&rendering);
    Ok(authority.into_boxed_slice())
}

#[cfg(all(test, feature = "test-fixtures"))]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Instant;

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

    /// The generator the reuse test's requests are for, whose runner the
    /// pipeline's fixture renders.
    const GENERATOR: rawr_import_model::generator::Version =
        rawr_import_model::generator::Version::new(1);

    #[test]
    fn identical_overlay_and_runner_reuse_zero_transform_and_cargo_children() {
        let project = crate::store::TestProject::new("rawr-overlay-runner-dag");
        let root = project.path();
        let cargo_home = root.join("cargo-home");
        fs::create_dir(&cargo_home).expect("the overlay-runner Cargo home creates");
        let harness = crate::bridge::fixture_runner_harness(root)
            .expect("the overlay-runner harness manifest writes");
        fs::write(
            harness.with_file_name("Cargo.lock"),
            b"version = 4\n\n[[package]]\nname = \"rawr-resolution-harness\"\nversion = \"0.0.0\"\n",
        )
        .expect("the overlay-runner harness lock writes");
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
        let mut supervisor = rawr_import_model::supervisor::Owner::new();
        let snapshot = rawr_import_model::surface::Snapshot::from_rawr_digest([0x53; 32]);
        let request = |revision| {
            crate::bridge::fixture_generation(
                chain.clone(),
                root,
                snapshot,
                revision,
                &limits,
                GENERATOR,
            )
            .expect("the overlay-runner request seals")
        };
        let generator = crate::bridge::fixture_generator(GENERATOR);

        let cold_counts = Arc::new(Counts::default());
        let cold_scope = crate::metrics::Scope::transform_at(
            Arc::clone(&cold_counts) as Arc<dyn crate::metrics::Sink>,
            1,
        )
        .expect("the cold overlay-runner scope opens");
        let cold_started = Instant::now();
        let cold_request = request(supervisor.revision().expect("the cold revision seals"));
        let key = cold_request.build_request_key();
        let cold = cold_request
            .generate(generator)
            .expect("the cold overlay materializes");
        let cold = cold
            .build(&mut crate::store::test_lane(), &cache)
            .expect("the cold overlay-runner artifact seals");
        cold.artifact()
            .revalidate()
            .expect("the cold overlay-runner artifact revalidates");
        let cold_elapsed = cold_started.elapsed();
        drop(cold);
        drop(cold_scope);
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
        let warm_request = request(supervisor.revision().expect("the warm revision seals"));
        assert_eq!(warm_request.build_request_key(), key);
        let warm = warm_request
            .generate(generator)
            .expect("the warm overlay materializes");
        let warm = warm
            .build(&mut crate::store::test_lane(), &cache)
            .expect("the warm runner restores from the shared DAG");
        warm.artifact()
            .revalidate()
            .expect("the warm overlay-runner artifact revalidates");
        let warm_elapsed = warm_started.elapsed();
        drop(warm);
        drop(warm_scope);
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
