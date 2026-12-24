//! Direct Cargo commands inside an already-owned, unsealed resolution Layout.

use std::ffi::OsString;
use std::path::Path;

use super::layout;
use crate::bindings::format;
use crate::cargo::{self, Limits, Request};
use crate::process::{ProductionReplay, Program, ToolPaths};
use crate::{Error, Result};

impl Request {
    /// Reparse the paired retained documents under the caller's current accounts
    /// and supplied lock/context association. This produces pending observations;
    /// input replay and protected completion remain separate transformations.
    #[allow(
        clippy::too_many_arguments,
        clippy::type_complexity,
        reason = "paired document interpretation preserves the existing owner associations and accounts"
    )]
    pub(in crate::cargo) fn bind_retained_documents_in(
        &self,
        layout: &layout::Paths,
        documents: cargo::DocumentBytes<'_>,
        definition: &cargo::universe::Definition,
        lock: cargo::universe::Candidate,
        request: cargo::Digest,
        context: cargo::universe::ContextProof,
        receipt: Option<cargo::universe::Receipt>,
        cargo_limits: &Limits,
        cargo_allocation: &mut cargo::unit::Allocation,
    ) -> Result<(
        cargo::unit::Metadata,
        Box<[cargo::Selection]>,
        cargo::internal::Recipe,
        cargo::unit::BuildGraph,
        cargo::universe::Pending,
    )> {
        cargo_allocation.require(cargo_limits);
        let paths = layout.final_form();
        let (metadata, observation) = cargo::unit::Metadata::parse_versioned_in(
            documents.metadata,
            &self.dependencies,
            cargo_limits,
            self.toolchain.schemas().graph(),
            paths,
            cargo_allocation,
            definition,
        )?;
        let (metadata, selected, internal) = self.bind_fresh_metadata(
            metadata,
            None,
            &lock,
            (paths.manifest(), paths.source()),
            cargo_limits,
            cargo_allocation,
        )?;
        let (initial, pending) = self.bind_versioned_units(
            documents.units,
            &metadata,
            cargo_limits,
            cargo_allocation,
            definition,
            observation,
            lock,
            request,
            context,
            receipt,
        )?;
        Ok((metadata, selected, internal, initial, pending))
    }

    /// Complete the checked Build in its reserved Layout without acquiring another owner.
    #[cfg(test)]
    pub(in crate::cargo) fn complete_harness_in(
        self,
        lane: &mut cargo::Lane,
        cached: &cargo::CachedToolchain,
        layout: &layout::Layout,
        built: cargo::Built,
        limits: &Limits,
        cargo_limits: &Limits,
    ) -> Result<cargo::Resolution> {
        let completed =
            self.complete_parts_in(lane, cached, layout, built, limits, cargo_limits)?;
        Ok(completed.into_resolution(self))
    }

    /// Complete the same bounded cold tail while retaining the immutable request
    /// for subsequent current replay and graph validation.
    pub(in crate::cargo) fn complete_parts_in(
        &self,
        lane: &mut cargo::Lane,
        cached: &cargo::CachedToolchain,
        layout: &layout::Layout,
        built: cargo::Built,
        limits: &Limits,
        cargo_limits: &Limits,
    ) -> Result<cargo::CompletedHarness> {
        let cargo::Built { harness, build } = built;
        let native = self.native_for_harness_in(cached, layout, &harness, cargo_limits)?;
        require_configs(layout)?;
        let paths = layout.final_form();
        cargo::revalidate_harness(
            self,
            paths.manifest(),
            harness.manifest,
            paths.source(),
            harness.source,
            paths.lock(),
            harness.lock,
            limits,
            "reserved completion",
        )?;
        let manifest = paths.manifest().to_path_buf();
        let source = paths.source().to_path_buf();
        let lock = paths.lock().to_path_buf();
        self.complete_harness_parts(
            lane,
            &native.production(),
            harness,
            build,
            limits,
            [manifest, source, lock],
            layout.receipt(),
            None,
            Some(layout),
        )
    }

    /// Consume a prepared Layout harness into ordinary Build observations with
    /// the unchanged allocation lineage.
    pub(in crate::cargo) fn build_harness_in(
        &self,
        cached: &cargo::CachedToolchain,
        layout: &layout::Layout,
        mut harness: cargo::Harness,
        limits: &Limits,
        cargo_limits: &Limits,
    ) -> Result<cargo::Built> {
        crate::progress::built();
        let native = self.native_for_harness_in(cached, layout, &harness, cargo_limits)?;
        let native = native.production();
        let paths = layout.final_form();
        let environment =
            cargo::cargo_authoritative_environment(&native, self, &harness.extraction_plan)?;
        harness
            .workspace
            .require(&mut crate::input::workspace::Account::bounded(limits))?;
        let (bytes, environment) = build(&native, self, layout, environment, limits)?;
        crate::progress::phase("reading type-check output");
        let (build, initial) = self.check_build(
            &bytes,
            environment,
            harness.initial,
            &harness.cargo_allocation,
            &harness.toolchain,
            [
                (paths.manifest(), harness.manifest),
                (paths.source(), harness.source),
                (paths.lock(), harness.lock),
            ],
            limits,
            cargo_limits,
            &harness.workspace,
        )?;
        harness.initial = initial;
        Ok(cargo::Built { harness, build })
    }

    fn native_for_harness_in(
        &self,
        cached: &cargo::CachedToolchain,
        layout: &layout::Layout,
        harness: &cargo::Harness,
        cargo_limits: &Limits,
    ) -> Result<crate::process::Native> {
        harness.cargo_allocation.require(cargo_limits);
        if &harness.toolchain != cached.attestation.value().proof() {
            return Err(Error::Invariant {
                command: "reserved Build preparation",
                field: "prepared harness toolchain",
            });
        }
        let paths = layout.final_form();
        if harness.dag.is_some()
            || harness.documents.is_none()
            || harness.harness_root.as_os_str() != paths.root().as_os_str()
            || harness.command_target.as_os_str() != paths.target().as_os_str()
            || harness.extraction_plan.target_directory().as_os_str() != paths.target().as_os_str()
            || harness.extraction_plan.protocol_directory().as_os_str()
                != layout.extraction().protocol().as_os_str()
        {
            return Err(Error::Invariant {
                command: "reserved Build preparation",
                field: "prepared harness and extraction Layout",
            });
        }
        Ok(crate::process::Native::from_attestation(
            &cached.attestation,
        ))
    }

    /// Prepare only a selected Fresh versioned harness under its existing owner.
    /// This is not a dispatcher, persisted replay, or publication constructor.
    #[cfg(test)]
    pub(in crate::cargo) fn prepare_fresh_harness_in(
        &self,
        layout: &layout::Layout,
        cached: &cargo::CachedToolchain,
        limits: &Limits,
        cargo_limits: &Limits,
        cargo_allocation: cargo::unit::Allocation,
    ) -> Result<cargo::Harness> {
        self.prepare_selected_harness_in(
            layout,
            cached,
            limits,
            cargo_limits,
            cargo_allocation,
            true,
            &mut super::remembered::Remembered::default(),
        )
    }

    /// Reconstruct a selected current-universe harness in the reserved Layout,
    /// taking Cargo's outputs from those `remembered` holds when Cargo's view
    /// is unchanged. A persisted receipt selects input bytes, never portable
    /// completion authority.
    pub(in crate::cargo) fn prepare_harness_in(
        &self,
        layout: &layout::Layout,
        cached: &cargo::CachedToolchain,
        limits: &Limits,
        cargo_limits: &Limits,
        cargo_allocation: cargo::unit::Allocation,
        remembered: &mut super::remembered::Remembered,
    ) -> Result<cargo::Harness> {
        self.prepare_selected_harness_in(
            layout,
            cached,
            limits,
            cargo_limits,
            cargo_allocation,
            false,
            remembered,
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one preparation binds the reserved layout, its accounts and the owner's remembered Cargo outputs"
    )]
    fn prepare_selected_harness_in(
        &self,
        layout: &layout::Layout,
        cached: &cargo::CachedToolchain,
        limits: &Limits,
        cargo_limits: &Limits,
        mut cargo_allocation: cargo::unit::Allocation,
        fresh_only: bool,
        remembered: &mut super::remembered::Remembered,
    ) -> Result<cargo::Harness> {
        cargo_allocation.require(cargo_limits);
        let catalog = self
            .universe
            .as_ref()
            .expect("a reserved harness belongs to a request with a resolution universe");
        let provisional_manifest = cargo::render_manifest(self, None)?;
        let placement = cargo::select_placement(self, catalog, &provisional_manifest)?;
        assert!(
            !fresh_only || matches!(placement.state, cargo::PlacementState::Fresh),
            "a fresh-only harness is prepared only for a Fresh placement"
        );
        let toolchain = cached.attestation.value().proof().clone();
        let native = crate::process::Native::from_attestation(&cached.attestation);
        let native = native.production();
        self.revalidate(limits, "toolchain verification")?;
        let definition = catalog.current();
        let context = definition.validate_context(
            &self.target,
            &self.profile,
            toolchain.rustc_commit(),
            toolchain.cargo_commit(),
            self.config.projection_schema(),
            self.toolchain.schemas().graph(),
            self.toolchain.schemas().unit(),
            cohort(self, layout.paths())?,
            self.config.universe_context(),
            self.config.digest(),
        )?;
        require_configs(layout)?;
        let provisional = layout.provisional();
        let paths = layout.final_form();
        // Cargo's outputs for this request when only sources or the demand
        // changed.
        let remembered_base = super::remembered::base(&[
            cargo::cargo_identity(self, definition, &provisional_manifest).as_bytes(),
            context.digest().as_bytes(),
            toolchain.rustc_commit().as_bytes(),
            toolchain.cargo_commit().as_bytes(),
            self.target.as_bytes(),
            self.profile.as_bytes(),
        ]);
        // With the internal recipe the provisional metadata sealed, so that
        // is not observed again (#1837). A persisted placement takes them
        // while they hold its own lock: Cargo resolves nothing anew under
        // `--locked`, and reads what it read for them (#1847).
        let reuse = (|| {
            let outputs =
                remembered.lookup(&remembered_base, layout.root(), cached.context.rawr())?;
            let recalled = self.internal.recall(&outputs.internal)?;
            match &placement.state {
                cargo::PlacementState::Persisted { lock, .. } if *outputs.lock != *lock.bytes() => {
                    None
                }
                _ => Some((recalled, outputs)),
            }
        })();
        let (recalled, reuse) = match reuse {
            Some((recalled, outputs)) => (Some(recalled), Some(outputs)),
            None => (None, None),
        };
        let started = super::remembered::Started::now();
        let workspace = self.workspace_before_metadata(limits)?;
        let mut produced = None;
        let (metadata_transport, candidate_lock, internal) = match placement.state {
            cargo::PlacementState::Fresh => {
                cargo::write_atomic(provisional.manifest(), provisional_manifest.as_bytes())?;
                cargo::write_atomic(provisional.source(), cargo::HARNESS_SOURCE.as_bytes())?;
                // The provisional resolution starts from the lock the candidate
                // starts from (the project's own, else the universe's seed), so
                // Cargo reads its index cache instead of querying the registry
                // for every package.
                cargo::write_atomic(provisional.lock(), &self.starting_lock(definition))?;
                drop(provisional_manifest);
                let materialized = self.materialize_fresh(
                    limits,
                    &mut cargo_allocation,
                    definition,
                    (paths.manifest(), paths.source(), paths.lock()),
                    recalled,
                    |phase| match (phase, &reuse) {
                        (cargo::MetadataPhase::Provisional, _) => {
                            crate::progress::resolved();
                            provisional_metadata(&native, self, layout, limits)
                        }
                        (cargo::MetadataPhase::Candidate, Some(reuse)) => {
                            cargo::write_atomic(paths.lock(), &reuse.lock)?;
                            Ok(reuse.candidate.clone())
                        }
                        (cargo::MetadataPhase::Candidate, None) => {
                            let bytes = metadata(&native, self, layout, false, limits)?;
                            produced = Some(bytes.clone());
                            Ok(bytes)
                        }
                    },
                    |bytes, epoch| {
                        cargo::unit::Metadata::parse_in(
                            bytes,
                            &self.dependencies,
                            cargo_limits,
                            self.toolchain.schemas().graph(),
                            provisional,
                            epoch,
                        )
                    },
                )?;
                (
                    materialized.bytes,
                    materialized.lock,
                    Some(materialized.internal),
                )
            }
            cargo::PlacementState::Persisted { lock, receipt } => {
                // File reads are I/O retention bounded by physical
                // constants (manifest class: tail; lock class: capture).
                let manifest = cargo::read_bounded(
                    "selected persisted manifest",
                    &placement.root.join(cargo::HARNESS_MANIFEST),
                    rawr_import_vocabulary::limits::process::TAIL_BYTES,
                )?;
                let source = cargo::read_bounded(
                    "selected persisted source",
                    &placement.root.join("src/lib.rs"),
                    rawr_import_vocabulary::limits::process::TAIL_BYTES,
                )?;
                let locked = cargo::read_bounded(
                    "selected persisted lock",
                    &placement.root.join("Cargo.lock"),
                    rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
                )?;
                receipt.preflight_files(
                    cargo::digest(&manifest),
                    cargo::digest(&source),
                    cargo::digest(&locked),
                )?;
                if locked.as_slice() != lock.bytes() {
                    return Err(Error::Invariant {
                        command: "reserved persisted materialization",
                        field: "selected whole lock",
                    });
                }
                cargo::write_atomic(paths.manifest(), &manifest)?;
                cargo::write_atomic(paths.source(), &source)?;
                cargo::write_atomic(paths.lock(), &locked)?;
                let bytes = match &reuse {
                    Some(reuse) => reuse.candidate.clone(),
                    None => {
                        crate::progress::resolved();
                        let bytes = metadata(&native, self, layout, true, limits)?;
                        produced = Some(bytes.clone());
                        bytes
                    }
                };
                self.revalidate(limits, "reserved locked persisted metadata")?;
                cargo::require_exact_file(
                    "reserved persisted lock after metadata",
                    paths.lock(),
                    lock.bytes(),
                    rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
                )?;
                (bytes, lock, None)
            }
        };
        let metadata_bytes = cargo_allocation.retain_transport(metadata_transport)?;
        let (metadata, observation, selected, internal) = (|| {
            let (metadata, observation) = cargo::unit::Metadata::parse_versioned_in(
                metadata_bytes.bytes(),
                &self.dependencies,
                cargo_limits,
                self.toolchain.schemas().graph(),
                paths,
                &mut cargo_allocation,
                definition,
            )?;
            let (metadata, selected, internal) = self.bind_fresh_metadata(
                metadata,
                internal,
                &candidate_lock,
                (paths.manifest(), paths.source()),
                cargo_limits,
                &mut cargo_allocation,
            )?;
            Ok((metadata, observation, selected, internal))
        })()
        .map_err(|error| self.settle(limits, Some(&workspace), error))?;
        let manifest = cargo::digest(&cargo::read_bounded(
            "final-form harness manifest",
            paths.manifest(),
            rawr_import_vocabulary::limits::process::TAIL_BYTES,
        )?);
        let source = cargo::digest(&cargo::read_bounded(
            "generated harness source",
            paths.source(),
            rawr_import_vocabulary::limits::process::TAIL_BYTES,
        )?);
        let lock = candidate_lock.digest();
        let workspace = self.capture_workspace(workspace, &metadata, limits)?;
        let bytes = match &reuse {
            Some(reuse) => reuse.units.clone(),
            None => units(&native, self, layout, limits)?,
        };
        cargo::require_exact_file(
            "reserved final lock after units",
            paths.lock(),
            candidate_lock.bytes(),
            rawr_import_vocabulary::limits::process::CAPTURE_BYTES,
        )?;
        if let (None, Some(candidate), Some(recipe)) = (&reuse, produced, internal.encode()) {
            remembered.remember(
                remembered_base,
                layout.root(),
                &workspace.roots,
                super::remembered::Outputs {
                    internal: recipe,
                    candidate,
                    lock: candidate_lock.bytes().into(),
                    units: bytes.clone(),
                },
                cached.context.rawr(),
                started,
            );
        }
        let bytes = cargo_allocation.retain_transport(bytes)?;
        let (initial, universe) = self
            .bind_versioned_units(
                bytes.bytes(),
                &metadata,
                cargo_limits,
                &mut cargo_allocation,
                definition,
                observation,
                candidate_lock,
                placement.request,
                context,
                None,
            )
            .map_err(|error| self.settle(limits, Some(&workspace), error))?;
        // Which selected crates share their tables per machine, before
        // the unit graph's bytes move into the documents.
        let selected_units = initial
            .extraction()
            .iter()
            .map(|unit| crate::extract::shared::Selected {
                unit_key: unit.semantic_key(),
                package_id: unit.package_id(),
                target: unit.target(),
                mode: unit.mode(),
                features: unit.features(),
            })
            .collect::<Vec<_>>();
        let shared = crate::extract::shared::keys_local(
            bytes.bytes(),
            &metadata,
            &selected_units,
            toolchain.rustc_commit(),
            toolchain.host(),
            &self.target,
            &self
                .config
                .rustflags(&self.project_root, toolchain.native_paths().1, &self.target),
        );
        drop(selected_units);
        let local_closures = crate::extract::shared::local_closures(bytes.bytes(), &metadata);
        let documents = cargo::Documents::new(metadata_bytes, bytes);
        let mut extraction_plan = crate::extract::plan::Plan::prepare_in(
            layout,
            &initial,
            &toolchain,
            &self.target,
            limits,
        )?
        .demand(&self.demand)?
        .reuse(&format::project(
            cached.context.rawr(),
            format::Kept::Extraction,
        ))?
        .share(
            shared,
            local_closures,
            crate::bindings::directory(cached.context.cargo_home()),
            format::project(cached.context.rawr(), format::Kept::Bindings),
            crate::bindings::staged(cached.context.rawr()),
        );
        let command_target = extraction_plan.command_target()?;
        Ok(cargo::Harness {
            context: std::rc::Rc::new(cached.context.clone()),
            harness_root: paths.root().to_path_buf(),
            manifest,
            source,
            lock,
            metadata,
            workspace,
            cargo_allocation,
            selected,
            toolchain,
            internal,
            documents: Some(documents),
            universe: Some(universe),
            initial,
            command_target,
            dag: None,
            extraction_plan,
            closure_units: None,
        })
    }
}

pub(in crate::cargo) fn cohort(request: &Request, layout: &layout::Paths) -> Result<cargo::Digest> {
    cargo::command_cohort(
        request.toolchain.schemas().graph(),
        &request.target,
        &request.profile,
        request.parallelism,
        || prefix(request, Path::new("$RAWR_FINAL_BUILD_CONFIG")),
        Some(layout.final_form().config_bytes()),
    )
}

pub(in crate::cargo) fn provisional_metadata(
    native: &impl ProductionReplay,
    request: &Request,
    layout: &layout::Layout,
    limits: &Limits,
) -> Result<Box<[u8]>> {
    require_configs(layout)?;
    metadata_at(native, request, layout.provisional(), false, limits)
}

pub(in crate::cargo) fn metadata(
    native: &impl ProductionReplay,
    request: &Request,
    layout: &layout::Layout,
    locked: bool,
    limits: &Limits,
) -> Result<Box<[u8]>> {
    require_configs(layout)?;
    metadata_at(native, request, layout.final_form(), locked, limits)
}

fn metadata_at(
    native: &impl ProductionReplay,
    request: &Request,
    paths: &layout::Cargo,
    locked: bool,
    limits: &Limits,
) -> Result<Box<[u8]>> {
    let prefix = prefix(request, paths.config())?;
    let command = cargo::cargo_metadata_command(
        native,
        request,
        paths.manifest(),
        paths.target(),
        prefix,
        locked,
    )?;
    cargo::run_cargo(native, &command, limits)
}

pub(in crate::cargo) fn units(
    native: &impl ProductionReplay,
    request: &Request,
    layout: &layout::Layout,
    limits: &Limits,
) -> Result<Box<[u8]>> {
    require_configs(layout)?;
    let paths = layout.final_form();
    let prefix = prefix(request, paths.config())?;
    let command =
        cargo::cargo_unit_command(native, request, paths.manifest(), paths.target(), prefix)?;
    cargo::run_cargo(native, &command, limits)
}

#[allow(
    clippy::type_complexity,
    reason = "Build parsing retains the exact successful command environment"
)]
pub(in crate::cargo) fn build(
    native: &impl ProductionReplay,
    request: &Request,
    layout: &layout::Layout,
    environment: Box<[(OsString, OsString)]>,
    limits: &Limits,
) -> Result<(Box<[u8]>, Box<[(OsString, OsString)]>)> {
    require_configs(layout)?;
    let paths = layout.final_form();
    // The shared directory overrides the reserved config's bundle build root;
    // relocation then fills that root with the files this resolution reads.
    let prefix = prefix(request, paths.config())?;
    shared_build(
        native,
        request,
        prefix,
        paths.manifest(),
        environment,
        (paths.target(), paths.build()),
        crate::deps::nightly::Build::Resolution,
        limits,
    )
}

/// Build `manifest` in the pinned nightly's build directory and copy what
/// Cargo's messages name into `build`, the build root the unit graph names;
/// the messages returned name the copies. `target` is the Cargo target
/// directory, whose outputs are made the build's own (`relocate::unshare`).
/// `kind` names which of the project's builds it is, for the directory's
/// prune.
#[allow(
    clippy::type_complexity,
    reason = "Build parsing retains the exact successful command environment"
)]
#[allow(
    clippy::too_many_arguments,
    reason = "each argument is one Cargo input the two callers give apart"
)]
pub(in crate::cargo) fn shared_build(
    native: &impl ToolPaths,
    request: &Request,
    mut prefix: Vec<OsString>,
    manifest: &Path,
    environment: Box<[(OsString, OsString)]>,
    (target, build): (&Path, &Path),
    kind: crate::deps::nightly::Build,
    limits: &Limits,
) -> Result<(Box<[u8]>, Box<[(OsString, OsString)]>)> {
    // One build directory per volume per pinned toolchain, in rawr's home
    // or at the root of the project's volume (D700). Only this pinned nightly build uses it, so Cargo's freshness
    // there is this build's alone, `cargo build` never sees its units, and a
    // second project rechecks only what its own closure adds.
    let home = home(request)?;
    let rawr = crate::location::rawr_directory(&request.project_root, request.config.environment());
    let shared = crate::deps::nightly_directory(&home, &rawr);
    prefix.extend(shared_arguments(&shared));
    let tail = cargo::cargo_build_arguments(manifest, &request.target, &request.profile);
    let clean = prefix.clone();
    let command = cargo::cargo_build_command(request, prefix, tail, environment.clone())?;
    // Held across the Cargo run and the copy of what it wrote: another
    // project's build would rewrite those files, and cleanup skips a held
    // directory. Extraction then reads the bundle's copies.
    let lock =
        crate::deps::nightly_lock(&shared, &request.project_root).map_err(|source| Error::Io {
            operation: "lock rawr's nightly build directory",
            path: shared.clone(),
            source,
        })?;
    // A package whose build script gave a project other outputs than its
    // run here is cleaned first, so Cargo runs the script again with this
    // build's environment (D742). One this manifest doesn't resolve stays
    // marked for a build that does.
    let stale = crate::bindings::Stale::of(&shared);
    for package in stale.pending() {
        let command = cargo::cargo_clean_command(
            request,
            clean.clone(),
            manifest,
            &package,
            environment.clone(),
        )?;
        if native
            .run(&command, limits.process)
            .and_then(|output| output.checked(Program::Cargo))
            .is_ok()
        {
            stale.cleaned(&package);
        }
    }
    let named = native
        .run(&command, limits.process)?
        .checked(Program::Cargo)?;
    // A unit compiled before its package's build-script output was given,
    // with another output, compiles again at the next build, with it
    // (D609.4).
    let entries: std::collections::BTreeMap<String, String> = environment
        .iter()
        .filter_map(|(key, value)| Some((key.to_str()?, value.to_str()?)))
        .filter(|(key, _)| {
            rawr_import_model::record::is_tracked_by_wrapper(key)
                && key.starts_with(rawr_import_model::record::SCRIPT)
        })
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
    let unnoted = super::relocate::invalidate_unnoted(&named, &entries)?;
    if unnoted > 0 && crate::progress::verbose() {
        eprintln!(
            "rawr-import: {unnoted} units compiled without their build-script output, and the \
             next build compiles them with it"
        );
    }
    // A build that stops for calls checks again, at the next one, each
    // named unit that wrote none (D1135.2).
    if request.stops_for_calls() {
        let invalidated = super::relocate::invalidate_without_calls(&named, &request.called)?;
        if crate::progress::verbose() {
            eprintln!(
                "rawr-import: {invalidated} units of crates named for their calls had none, \
                 and the next build checks them"
            );
        }
    }
    let copying = std::time::Instant::now();
    super::relocate::unshare(target)?;
    let bytes = super::relocate::relocate(&named, &shared, build)?;
    crate::progress::timed("the build's outputs were copied", copying.elapsed());
    let key = crate::deps::nightly::Key {
        project: &request.project_root,
        build: kind,
        target: &request.target,
        profile: &request.profile,
        start: crate::deps::nightly::start(),
    };
    crate::deps::nightly::prune(&shared, &named, &key);
    drop(lock);
    crate::deps::retire_nightly(&shared);
    Ok((bytes, command.into_environment()))
}

/// Rawr's home for `request`'s environment.
pub(in crate::cargo) fn home(request: &Request) -> Result<std::path::PathBuf> {
    let cargo_home = request
        .config
        .environment()
        .cargo_home()?
        .ok_or_else(|| Error::Request {
            reason: "rawr's home needs the environment variable `CARGO_HOME` or `HOME`".into(),
        })?;
    Ok(rawr_location::env::home_in(&cargo_home))
}

/// Build in `shared`, the pinned nightly's build directory, with Cargo's own
/// freshness rules, so a later resolution, of this project or another,
/// reuses this one's units.
///
/// A path crate's units there are keyed by its directory, and outlive the
/// project's `target/`, so Cargo judges them by their files' contents, not
/// their times: a file put back with an older time than the unit's build,
/// as a copy or a checkout may, is a change that rebuilds (#1750).
pub(in crate::cargo) fn shared_arguments(shared: &Path) -> [OsString; 4] {
    let value = toml_edit::Value::from(shared.to_string_lossy().as_ref()).to_string();
    [
        "--config".into(),
        format!("build.build-dir={value}").into(),
        "-Z".into(),
        "checksum-freshness".into(),
    ]
}

pub(in crate::cargo) fn require_configs(layout: &layout::Layout) -> Result<()> {
    layout.require_configs().map_err(|source| Error::Node {
        operation: "reserved Cargo build configuration",
        source: Box::new(source),
    })
}

pub(in crate::cargo) fn prefix(request: &Request, config: &Path) -> Result<Vec<OsString>> {
    let mut prefix = cargo::config_arguments(request.config.explicit_configs());
    // Cargo applies later --config values after the explicit config files.
    prefix.push("--config".into());
    prefix.push(config.as_os_str().to_owned());
    Ok(prefix)
}

#[cfg(test)]
mod tests;
