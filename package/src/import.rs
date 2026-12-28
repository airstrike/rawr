//! Symbolic imported contract integration for Rawr package compilation.

use rawr_import_vocabulary::classify::representability::{self, Representability};

use rawr_runtime::{capability, diagnostic, host, receiver, ImmutableString};

pub mod runner;

mod cases;
mod converted;
#[cfg(not(target_arch = "wasm32"))]
mod copied;
mod kept;
mod moved_self;
mod saved;
mod unresolved;

pub use kept::Kept;

/// The digest of the sources this build of rawr was compiled from, its
/// lowering's own among them, which keys the records a check keeps. A
/// check cached by another build lowered the program with other code, so
/// its native uses may not be this build's.
pub const BUILD: &str = env!("RAWR_BUILD_DIGEST");

/// Same-pass compilation against metadata owned by the retained native compiler.
pub mod resident;

/// Unforgeable Rawr ownership brand retained by every Engine-sealed demand.
///
/// The private field prevents external callers from minting Rawr-branded
/// importer evidence:
///
/// ```compile_fail
/// let _brand = rawr_package::import::Brand { _private: () };
/// ```
///
/// ```compile_fail
/// # fn clone_brand(brand: &rawr_package::import::Brand) {
/// let _: rawr_package::import::Brand = brand.clone();
/// # }
/// ```
///
/// ```compile_fail
/// let _: rawr_package::import::Brand = Default::default();
/// ```
pub struct Brand {
    /// The facade plan's bytes, in the one buffer its store node holds.
    facade: std::sync::Arc<Box<[u8]>>,
}

struct CompiledImported {
    demand: rawr_import_model::Demand<rawr_import_model::Sealed, Brand>,
}

impl Brand {
    fn mint(facade: std::sync::Arc<Box<[u8]>>) -> Self {
        Self { facade }
    }

    /// Reconstruct the Rawr ownership brand from the bytes of a validated
    /// facade plan, as a check does when it replays a cached facade node
    /// instead of compiling it again. The brand shares the node's buffer:
    /// a large workspace's plan is hundreds of megabytes, and no copy of it
    /// is made.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn replay(facade: std::sync::Arc<Box<[u8]>>) -> Self {
        Self::mint(facade)
    }
}

impl rawr_import_model::surface::Runner for Brand {
    fn compile_snapshot(&self) -> bool {
        true
    }

    fn facade_plan(&self) -> Option<&[u8]> {
        Some(&self.facade[..])
    }
}

/// Failure to transform a classified importer contract into compiler facades.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The canonical Rawr target can no longer be discovered.
    #[error(transparent)]
    Project(#[from] rawr_resolve::project::Error),
    /// Cargo could not lock a script's dependencies. The text says why.
    #[error("{0}")]
    Lock(Box<str>),
    /// Exact Rawr snapshot evidence changed during symbolic compilation.
    #[error(transparent)]
    Snapshot(#[from] crate::reload::source::Error),
    /// The imported demand could not be bounded or sealed.
    #[error(transparent)]
    Surface(#[from] rawr_import_model::surface::Error),
    /// Semantic selector derivation could not preserve the classified contract.
    #[error(transparent)]
    Classification(#[from] rawr_import_model::classify::Error),
    /// A file of the program changed while it was built.
    #[error("`{}` changed during the build; run it again", .path.display())]
    SnapshotMismatch {
        /// The file that changed, as it is on disk now.
        path: std::path::PathBuf,
    },
    /// The program uses a crate item that the build of its dependencies
    /// couldn't bind. `selector` is for tests and never shown.
    #[error("`{path}` is not supported in Rawr yet")]
    UnmappedImportedUse {
        /// Fully qualified imported path.
        path: Box<str>,
        /// Closed semantic operation selector.
        selector: rawr_identity::Selector,
    },
    /// A round found crate generic instances the program runs from source
    /// in crate modules no round loaded yet (D1120.2): the next round loads
    /// them, against a runner's copy that opens them.
    #[error("the program runs {count} more crate generic instances from source; check it again")]
    CrateSourcesGrew {
        /// How many instances the round found.
        count: usize,
    },
    /// The records of what runs from source changed after the snapshot
    /// being checked read them (D1140), as a runner's round grows them:
    /// the next round reads them.
    #[error("the records of what runs from source changed; check it again")]
    RecordsChanged,
    /// rawr's check refused prepared items' bindings in crate modules'
    /// program modules (D1120.4): the next check binds them no more.
    #[error("rawr's check refused {count} prepared items; check it again")]
    PreparedRefused {
        /// How many items it refused.
        count: usize,
    },
    /// rawr's check missed paths in prepared items' bindings that a demand
    /// may give (D1127.3): the round demands them, and refuses `deferred`
    /// only when none is new. `count` items it refused besides.
    #[error("rawr's check missed {} paths of prepared items; check it again", deferred.len())]
    PreparedMissed {
        /// How many items it refused besides.
        count: usize,
        /// The file of refused items (`prepared::refuse`).
        file: std::path::PathBuf,
        /// Each prepared module whose bindings missed, with the items
        /// refused when the demand gives nothing new.
        deferred: Vec<(Box<[ImmutableString]>, Vec<String>)>,
    },
    /// A crate generic use the configuration's prepared set doesn't give
    /// and that can't run from source, in the test mode that holds the
    /// check to the prepared set alone (D1121.7, `RAWR_PREPARED_ONLY`).
    #[error("`{use_}` is outside the prepared set, and it can't run from source")]
    OutsidePrepared {
        /// The use, by its path and types.
        use_: String,
    },
    /// Imported contract lookup evidence could not reserve its exact capacity.
    #[error("out of memory while reading the program's dependencies")]
    Allocation,
    /// A crate's own root named as an item.
    #[error("`{path}` is not supported in Rawr yet")]
    InvalidPath {
        /// Rejected unchanged Rust path.
        path: Box<str>,
    },
    /// Static facade validation rejected the imported proof.
    #[error(transparent)]
    Host(#[from] host::Error),
}

impl From<rawr_identity::Allocation> for Error {
    fn from(error: rawr_identity::Allocation) -> Self {
        Self::Surface(error.into())
    }
}

impl From<rawr_import_vocabulary::Error> for Error {
    fn from(error: rawr_import_vocabulary::Error) -> Self {
        Self::Surface(error.into())
    }
}

impl super::Compiler<'_> {
    /// Compile one classified Rust API contract against exact Rawr source bytes.
    ///
    /// This transform performs static name resolution and body type-checking
    /// only. It neither links nor invokes imported Rust code.
    pub fn compile_imported(
        &self,
        contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
        snapshot: crate::reload::source::Snapshot,
    ) -> Result<rawr_import_model::Demand<rawr_import_model::Sealed, Brand>, super::Error> {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        // A one-off compile keeps what Cargo answers for itself alone.
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        self.compile_imported_applied(
            contract,
            snapshot,
            &limits,
            &[],
            None,
            None,
            None,
            &mut answers,
        )
        .map(|compiled| compiled.demand)
    }

    /// Compile against a contract with the proof-backed applications its
    /// program's imported calls need (D650). Each was proved locally from
    /// intrinsic facts; a call none answers fails with the call to prove.
    /// `facade` is the plan of the contract's cached facade node, in the
    /// node's own buffer, which the check shares instead of copying it or
    /// generating it a second time, and the program is
    /// loaded through `cells`, so a check that remembers its parses parses
    /// each source once across its rounds (#1618). A check against the API
    /// the check `kept` installed shares its registry (#1755). What Cargo
    /// answers is kept in the check's `answers`.
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::too_many_arguments)]
    pub fn compile_imported_with_applications(
        &self,
        contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
        facade: std::sync::Arc<Box<[u8]>>,
        snapshot: crate::reload::source::Snapshot,
        applications: &[rawr_import_vocabulary::surface::application::Application],
        cells: &super::Cells,
        kept: &mut Kept,
        answers: &mut rawr_resolve::project::cargo::Answers,
    ) -> Result<rawr_import_model::Demand<rawr_import_model::Sealed, Brand>, super::Error> {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        self.compile_imported_applied(
            contract,
            snapshot,
            &limits,
            applications,
            Some(facade),
            Some(cells),
            Some(kept),
            answers,
        )
        .map(|compiled| compiled.demand)
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_imported_applied(
        &self,
        contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
        snapshot: crate::reload::source::Snapshot,
        limits: &rawr_import_vocabulary::limits::Limits,
        applications: &[rawr_import_vocabulary::surface::application::Application],
        facade: Option<std::sync::Arc<Box<[u8]>>>,
        cells: Option<&super::Cells>,
        mut kept: Option<&mut Kept>,
        answers: &mut rawr_resolve::project::cargo::Answers,
    ) -> Result<CompiledImported, super::Error> {
        let mut step = rawr_runtime::Instant::now();
        let mut steps = Vec::new();
        let mut took = |name| {
            steps.push((name, step.elapsed()));
            step = rawr_runtime::Instant::now();
        };
        begin_step("checking › loading sources");
        snapshot
            .revalidate()
            .map_err(Error::from)
            .map_err(super::Error::import)?;
        let imported_snapshot = snapshot
            .imported(limits)
            .map_err(Error::from)
            .map_err(super::Error::import)?;

        let target = rawr_resolve::project::Target::discover(snapshot.entry(), answers)
            .map_err(Error::from)
            .map_err(super::Error::import)?;
        let mut graph = match cells {
            Some(cells) => super::Graph::load_with_cells(self.engine(), &target, cells, answers)?,
            None => super::Graph::load(self.engine(), &target, answers)?,
        };
        let project = graph.entry_package().root().to_path_buf();
        // A load of the program the snapshot kept its source graph of is
        // compared with that graph where it is; any other is snapshotted
        // again, to name the file that moved.
        if !snapshot.is_of(&graph) {
            let current_source = crate::reload::source::Graph::from_package(&graph);
            let current_snapshot = crate::reload::source::Snapshot::from_graph(&current_source);
            if let Some(path) = snapshot.changed_in(&current_snapshot) {
                return Err(super::Error::import(Error::SnapshotMismatch { path }));
            }
            if snapshot.carried_changed_in(&current_snapshot) {
                return Err(super::Error::import(Error::RecordsChanged));
            }
        }
        took("loading");
        begin_step("checking › loading dependency APIs");
        // The program's own items as loaded, before any expansion, and what
        // each source's failures are kept by, whose records keep what its
        // rounds find (D1120.2, D1140).
        #[cfg(not(target_arch = "wasm32"))]
        let crate_source_records = Records {
            items: graph.crate_source_items(),
            origins: graph.entry_package().crate_source_origins(graph.sources()),
        };

        let mut allocation = contract
            .allocation(limits)
            .map_err(Error::from)
            .map_err(super::Error::import)?;
        let facade = match facade {
            Some(facade) => facade,
            None => std::sync::Arc::new(
                rawr_import_model::surface::facade::Plan::encode(contract)
                    .map_err(Error::from)
                    .map_err(super::Error::import)?,
            ),
        };
        allocation
            .retain(1, facade.len())
            .map_err(Error::from)
            .map_err(super::Error::import)?;
        let paths = imported_paths(contract, &mut allocation, kept.as_deref_mut())
            .map_err(super::Error::import)?;
        // Every lowering below shares this one copy.
        let registry = self
            .installed(contract, applications, &mut allocation, kept.as_deref_mut())
            .map_err(super::Error::import)?;
        took("installing");
        begin_step("checking › resolving names");
        // A dependency's macro called where an item goes expands first,
        // its items laid out after their source's text.
        let expanded = graph.expand_crate_macros(&registry);
        let unexpanded = graph.unexpanded_calls();
        let sources = graph.diagnostic_sources();
        // The kept expansion sources loading and expanding the program
        // read, which the check's owner holds until a check passes and
        // prunes by them, whether this check passes or not.
        let mut named = graph.take_named();
        if let Some(kept) = kept.as_deref_mut() {
            kept.named().append(&mut named);
        }
        // The program as the crate index reads it, for the crate generic
        // instances this round finds the next runs from source (D1120.2).
        #[cfg(not(target_arch = "wasm32"))]
        let crate_program = graph.crate_program();
        #[cfg(not(target_arch = "wasm32"))]
        let crate_indexes = kept.as_deref().and_then(Kept::crate_indexes);
        // The program modules that bind prepared items, whose failures
        // refuse the item and check again (D1120.4).
        #[cfg(not(target_arch = "wasm32"))]
        let crate_bindings = graph.entry_package().crate_source_bindings(graph.sources());
        // The native callees of included from-source bodies, which a
        // failure in such a body runs from source next round (D1137.2).
        #[cfg(not(target_arch = "wasm32"))]
        let crate_natives = graph.entry_package().crate_source_natives(graph.sources());
        // The from-source items no seed included, which a from-source
        // body's path that misses one includes next round (D1137.2).
        #[cfg(not(target_arch = "wasm32"))]
        let crate_unincluded = graph.entry_package().crate_source_unincluded();
        // The names seeds include of each module run from source: a
        // failure at any other of its items is that item's (D1152.4).
        #[cfg(not(target_arch = "wasm32"))]
        let crate_reached = graph.entry_package().crate_source_reached().clone();
        let crate_held_calls = graph.entry_package().crate_source_held_calls().to_vec();
        let crate_objected = graph.entry_package().crate_source_objected().to_vec();
        #[cfg(not(target_arch = "wasm32"))]
        let runner = kept.as_deref().and_then(Kept::runner).cloned();
        // A failure in a unit that binds prepared items goes on to the
        // next unit, so the check refuses each such unit's binding at once
        // (D1120.4). So does a path a demand may give, so the round
        // demands every path the pass misses, where each round demanded
        // the first alone, as a cold start's from-source `iced_winit` missed
        // futures' channel types one round each.
        #[cfg(not(target_arch = "wasm32"))]
        let others = std::cell::RefCell::new(Vec::new());
        // What resolved of a pass that goes on past a unit's failure, which
        // the round lowers only for its misses (D1189.1).
        #[cfg(not(target_arch = "wasm32"))]
        let gathering = std::cell::RefCell::new(None);
        #[cfg(not(target_arch = "wasm32"))]
        let resolved = expanded.and_then(|()| {
            // A kept module's path goes on past too: its unit's types
            // stay (`Passing::Path`).
            let tolerated = |source: super::source::Id,
                             error: &rawr_resolve::Error,
                             passing: crate::resolution::Passing| {
                !matches!(
                    error,
                    rawr_resolve::Error::MacroExpansionRequired { .. }
                        | rawr_resolve::Error::ImportedApplicationRequired { .. }
                ) && (crate_bindings.as_ref().is_some_and(|bindings| {
                    (passing == crate::resolution::Passing::Path
                        || !bindings.unbound.contains(&source.index()))
                        && bound_items(bindings, &sources, source.index(), error).is_some()
                }) || demanded_miss(contract, error).is_some())
            };
            crate::resolution::resolve_tolerating(
                graph,
                &registry,
                kept.as_deref_mut().map(Kept::resolutions),
                &tolerated,
                (&others, Some(&gathering)),
            )
        });
        #[cfg(target_arch = "wasm32")]
        let resolved = expanded.and_then(|()| crate::resolution::resolve(graph, &registry));
        let program = match resolved {
            Ok(program) => program,
            Err(failure) => {
                if let rawr_resolve::Error::ImportedApplicationRequired { call, .. } =
                    &failure.error
                {
                    let call = call.clone();
                    return Err(super::Error::resolution(sources.clone(), failure)
                        .with_rust_application(call));
                }
                // rustc expands a crate macro's call first, with every
                // other the graph found (#1125).
                // A macro its path may name once demanded is demanded
                // first (`rust_miss`).
                if matches!(
                    failure.error,
                    rawr_resolve::Error::MacroExpansionRequired { .. }
                ) {
                    let misses = match rust_miss(contract, &failure.error) {
                        Some(Miss::Demand(path, through_alias, member)) => {
                            vec![(path, through_alias, member)]
                        }
                        _ => Vec::new(),
                    };
                    return Err(super::Error::resolution(sources.clone(), failure)
                        .with_rust_macro_calls(unexpanded)
                        .with_rust_misses(misses));
                }
                #[cfg(not(target_arch = "wasm32"))]
                if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
                    said_host_imports(
                        &registry,
                        &failure.error,
                        others.borrow().iter().map(|other| &other.error),
                    );
                }
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(refused) = refused_bindings(
                    "resolving",
                    |error| demanded_miss(contract, error),
                    |owner| paths.outcomes(owner).next().is_some(),
                    crate_bindings.as_ref(),
                    &sources,
                    (failure.primary.index(), &failure.error),
                    others
                        .borrow()
                        .iter()
                        .map(|other| (other.primary.index(), &other.error)),
                ) {
                    return Err(refused);
                }
                // What every failure of the pass grows of the crate code
                // run from source, in one round, when the first grows: an
                // item no seed includes left out (D1152.4), refused
                // instances and unincluded items run from source (D1120.2,
                // D1137.2) (D1156.4, D1189).
                #[cfg(not(target_arch = "wasm32"))]
                let growth = Growth {
                    project: &project,
                    records: &crate_source_records,
                    sources: &sources,
                    reached: &crate_reached,
                    unincluded: &crate_unincluded,
                    natives: &crate_natives,
                    instances: crate_program
                        .as_deref()
                        .map(|program| (program, crate_indexes, &paths)),
                };
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(grew) = growth.round(
                    (failure.primary.index(), &failure.error),
                    others
                        .borrow()
                        .iter()
                        .map(|other| (other.primary.index(), &other.error)),
                ) {
                    return Err(grew);
                }
                if let Some(report) =
                    imported_resolution_report(&failure, &sources, &paths, &project)
                        .map_err(super::Error::diagnostic)?
                {
                    return Err(super::Error::import_diagnostic(report));
                }
                let demand = match rust_miss(contract, &failure.error) {
                    Some(Miss::Unresolved(import)) => {
                        let source = sources
                            .get(failure.primary.index())
                            .ok_or(diagnostic::Error::EmptySourceIdentity)
                            .map_err(super::Error::diagnostic)?;
                        let at = failure.error.primary_span();
                        let report = match &failure.error {
                            rawr_resolve::Error::UnknownImport { .. }
                            | rawr_resolve::Error::UnknownImports { .. } => {
                                import.report(source, at)
                            }
                            _ => import.plain(source, at),
                        }
                        .map_err(super::Error::diagnostic)?;
                        return Err(super::Error::import_diagnostic(report));
                    }
                    Some(Miss::Demand(path, through_alias, member)) => {
                        Some((path, through_alias, member))
                    }
                    None => None,
                };
                let hidden = hidden_member_misses(contract, &failure.error);
                // Each other member of the failing `use`, and each later
                // path the pass went on past, demanded with it.
                #[cfg(not(target_arch = "wasm32"))]
                let hidden = {
                    let members = match &failure.error {
                        rawr_resolve::Error::UnknownImports { imports } => imports.get(1..),
                        _ => None,
                    };
                    let others = others.borrow();
                    let later = others.iter().map(|other| &other.error);
                    hidden
                        .into_iter()
                        .chain(
                            members
                                .into_iter()
                                .flatten()
                                .chain(later)
                                .filter_map(|error| demanded_miss(contract, error)),
                        )
                        .collect::<Vec<_>>()
                };
                // What the units that resolved miss as the lowering reads
                // them, asked for with the resolution's misses rather than
                // in the round after (D1189.1). Nothing lowered here runs
                // or is kept.
                #[cfg(not(target_arch = "wasm32"))]
                let hidden = match gathering.take().filter(|_| demand.is_some()) {
                    Some(partial) => {
                        let store = || crate_indexes.and_then(|find| find());
                        let boundary = crate_program.as_ref().map(|crate_program| {
                            super::crate_source::interpreted::Boundary::new(
                                crate_program,
                                &store,
                                super::crate_source::verdict::Coverage::Plan,
                                &registry,
                            )
                        });
                        let gathered = rawr_lower::gather(
                            self.engine(),
                            partial,
                            &registry,
                            &mut runner::account::Contract::new(&mut allocation),
                            boundary
                                .as_ref()
                                .map(|boundary| boundary as &dyn rawr_lower::Sourcing),
                        );
                        let mut hidden = hidden;
                        for miss in &gathered {
                            hidden.extend(demanded_miss(contract, miss));
                            hidden.extend(hidden_member_misses(contract, miss));
                        }
                        hidden
                    }
                    None => hidden,
                };
                said_misses("resolve", demand.iter().chain(&hidden));
                // A round that goes again for its demand grows what the
                // failures past its first grow too, and asks for both.
                #[cfg(not(target_arch = "wasm32"))]
                if demand.is_some()
                    && let Some(grew) = growth.beside(
                        others
                            .borrow()
                            .iter()
                            .map(|other| (other.primary.index(), &other.error)),
                    )
                {
                    return Err(match &demand {
                        Some((path, through_alias, member)) => {
                            grew.with_rust_demand(path, *through_alias, *member)
                        }
                        None => grew,
                    }
                    .with_rust_misses(hidden));
                }
                let error = super::Error::resolution(sources.clone(), failure);
                return Err(match demand {
                    Some((path, through_alias, member)) => {
                        error.with_rust_demand(&path, through_alias, member)
                    }
                    None => error,
                }
                .with_rust_misses(hidden));
            }
        };
        took("resolving");
        begin_step("checking › lowering the program");
        // rustc resolves each macro a `use` binds by name with the calls the
        // pass finds, in one driver run (#2155).
        let unresolved =
            program.unresolved_crate_macros(&project, &crate::manifest::script::home(), &mut named);
        if let Some(kept) = kept.as_deref_mut() {
            kept.named().append(&mut named);
        }
        // The check decides each crate use at type arguments against the
        // native generation plan it builds, as a runner decides it against
        // its carrier (D1186.1, D1186.2).
        #[cfg(not(target_arch = "wasm32"))]
        let store = || crate_indexes.and_then(|find| find());
        #[cfg(not(target_arch = "wasm32"))]
        let boundary = crate_program.as_ref().map(|crate_program| {
            super::crate_source::interpreted::Boundary::new(
                crate_program,
                &store,
                super::crate_source::verdict::Coverage::Plan,
                &registry,
            )
        });
        #[cfg(not(target_arch = "wasm32"))]
        let sourcing = boundary
            .as_ref()
            .map(|boundary| boundary as &dyn rawr_lower::Sourcing);
        #[cfg(target_arch = "wasm32")]
        let sourcing = None;
        let (revealed, symbolic) = match lower_imported(
            self.engine(),
            program,
            &registry,
            &mut runner::account::Contract::new(&mut allocation),
            (
                kept.map(Kept::lowerings),
                self.native().map(|native| *native.carrier().identity()),
                sourcing,
            ),
            &|miss| refuses(contract, miss, &paths),
        ) {
            Ok(lowered) => match unresolved_uses(&sources, &unresolved) {
                Some(error) => return Err(error),
                None => lowered,
            },
            Err(rawr_resolve::ImportedFailure::Surface(error)) => {
                return Err(super::Error::import(Error::Surface(error.into())));
            }
            Err(rawr_resolve::ImportedFailure::Lowering(mut failure)) => {
                // What the pass missed besides this failure, asked for
                // with it (#662).
                let unknowns = failure.take_unknowns();
                // The crate macro calls the pass found with no expansion,
                // and each `use` of a crate macro rustc hasn't resolved,
                // which a round that checks again for another reason
                // expands with it, rather than finding them by failing
                // once its other misses are settled (D1156.4).
                #[cfg(not(target_arch = "wasm32"))]
                let expanding = |error: super::Error| {
                    let calls = macro_calls(
                        unknowns
                            .iter()
                            .chain(unresolved.iter().map(|(_, error)| error)),
                    );
                    if calls.is_empty() {
                        error
                    } else {
                        error.with_rust_macro_calls(calls)
                    }
                };
                // Each later body's failure, whose bindings are refused
                // with this one's (D1120.4).
                #[cfg(not(target_arch = "wasm32"))]
                let others = failure.take_others();
                let mut misses = unknowns
                    .iter()
                    .filter_map(|unknown| match rust_miss(contract, unknown) {
                        Some(Miss::Demand(path, through_alias, member)) => {
                            Some((path, through_alias, member))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                for unknown in &unknowns {
                    misses.extend(hidden_member_misses(contract, unknown));
                }
                let (evidence, mut error) = failure.into_parts();
                // rustc expands a crate macro's call first, with every
                // other the pass found, and checking again reads their
                // expansions (#1125, #2151). What the pass missed, the
                // call's own macro among it (`rust_miss`), is demanded
                // before that.
                if let rawr_resolve::compile::Kind::Resolution(
                    own @ rawr_resolve::Error::MacroExpansionRequired { .. },
                ) = error.kind()
                {
                    if let Some(Miss::Demand(path, through_alias, member)) =
                        rust_miss(contract, own)
                    {
                        misses.insert(0, (path, through_alias, member));
                    }
                    let calls = unknowns
                        .iter()
                        .chain(unresolved.iter().map(|(_, error)| error))
                        .filter_map(|unknown| match unknown {
                            rawr_resolve::Error::MacroExpansionRequired { call, .. } => {
                                Some(call.clone())
                            }
                            _ => None,
                        })
                        .collect();
                    return Err(super::Error::compilation(sources.clone(), evidence, error)
                        .with_rust_macro_calls(calls)
                        .with_rust_misses(misses));
                }
                // A miss a proof may settle is reported and demanded as
                // the ordinary miss, carrying the call to prove first.
                let mut proving = None;
                if let rawr_resolve::compile::Kind::Resolution(
                    rawr_resolve::Error::ImportedApplicationRequired { call, miss, .. },
                ) = error.kind()
                {
                    let call = call.clone();
                    match miss {
                        None => {
                            return Err(super::Error::compilation(
                                sources.clone(),
                                evidence,
                                error,
                            )
                            .with_rust_application(call));
                        }
                        Some(miss) => {
                            error = rawr_resolve::compile::Error::from((**miss).clone())
                                .at(error.position());
                            proving = Some(call);
                        }
                    }
                }
                let proving = |error: super::Error| match &proving {
                    Some(call) => error.with_rust_application(call.clone()),
                    None => error,
                };
                if let rawr_resolve::compile::Kind::Resolution(resolution) = error.kind() {
                    misses.extend(hidden_member_misses(contract, resolution));
                }
                let demand = match error.kind() {
                    rawr_resolve::compile::Kind::Resolution(resolution) => {
                        match rust_miss(contract, resolution) {
                            Some(Miss::Demand(path, through_alias, member)) => {
                                Some((path, through_alias, member))
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                };
                said_misses("lowering", demand.iter().chain(&misses));
                #[cfg(not(target_arch = "wasm32"))]
                if let (Some(crate_program), rawr_resolve::compile::Kind::Resolution(resolution)) =
                    (&crate_program, error.kind())
                {
                    let source = match &evidence {
                        rawr_resolve::LoweringEvidence::Original(source)
                        | rawr_resolve::LoweringEvidence::Generated { source, .. } => Some(*source),
                        rawr_resolve::LoweringEvidence::Unmapped(_) => None,
                    };
                    let growth = Growth {
                        project: &project,
                        records: &crate_source_records,
                        sources: &sources,
                        reached: &crate_reached,
                        unincluded: &crate_unincluded,
                        natives: &crate_natives,
                        instances: Some((crate_program, crate_indexes, &paths)),
                    };
                    if let Some(source) = source
                        && let Some(refused) = refused_bindings(
                            "lowering",
                            |error| demanded_miss(contract, error),
                            |owner| paths.outcomes(owner).next().is_some(),
                            crate_bindings.as_ref(),
                            &sources,
                            (source.index(), resolution),
                            others.iter().map(|(source, error)| (source.index(), error)),
                        )
                    {
                        return Err(expanding(proving(refused)));
                    }
                    // What every failure of the pass grows of the crate
                    // code run from source, in one round, when the first
                    // grows (D1156.4, D1189).
                    if let Some(source) = source
                        && let Some(grew) = growth.round(
                            (source.index(), resolution),
                            others.iter().map(|(source, error)| (source.index(), error)),
                        )
                    {
                        return Err(expanding(proving(
                            match &demand {
                                Some((path, through_alias, member)) => {
                                    grew.with_rust_demand(path, *through_alias, *member)
                                }
                                None => grew,
                            }
                            .with_rust_misses(misses),
                        )));
                    }
                    // A round that goes again for what it missed grows what
                    // the failures past its first grow too, and asks for
                    // both.
                    if (demand.is_some() || !misses.is_empty())
                        && let Some(grew) = growth
                            .beside(others.iter().map(|(source, error)| (source.index(), error)))
                    {
                        return Err(expanding(proving(
                            match &demand {
                                Some((path, through_alias, member)) => {
                                    grew.with_rust_demand(path, *through_alias, *member)
                                }
                                None => grew,
                            }
                            .with_rust_misses(misses),
                        )));
                    }
                }
                if let Some(report) =
                    imported_lowering_report(&evidence, &error, &sources, &paths, &project)
                        .map_err(super::Error::diagnostic)?
                {
                    let error = super::Error::import_diagnostic(report);
                    return Err(proving(match demand {
                        Some((path, through_alias, member)) => error
                            .with_rust_demand(&path, through_alias, member)
                            .with_rust_misses(misses),
                        None => error.with_rust_misses(misses),
                    }));
                }
                let error = super::Error::compilation(sources.clone(), evidence, error);
                return Err(proving(match demand {
                    Some((path, through_alias, member)) => error
                        .with_rust_demand(&path, through_alias, member)
                        .with_rust_misses(misses),
                    None => error.with_rust_misses(misses),
                }));
            }
        };
        took("lowering");
        begin_step("checking › recording crate uses");
        // Each prepared binding that bound nothing is kept beside the
        // configuration's refusals, with why (#2698): its item is in no
        // runner, and a save that misses it can say so.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(bindings) = &crate_bindings {
            for dropped in &symbolic.dropped {
                if let Some((module, item)) = dropped_item(bindings, &sources, dropped) {
                    super::crate_source::prepared::refuse_dropped(
                        &bindings.file,
                        module,
                        item,
                        &dropped.reason,
                    );
                }
            }
        }
        let mut compiler = contract
            .compiler_with_allocation(Brand::mint(facade), imported_snapshot, limits, allocation)
            .map_err(Error::from)
            .map_err(super::Error::import)?;
        let impls = symbolic.impls;
        // A test mode holds the check to the configuration's prepared set
        // alone (D1121.7): a start's runner then holds only what the
        // prepared set gives, as ruling A's runner would.
        #[cfg(not(target_arch = "wasm32"))]
        let prepared_only = std::env::var_os("RAWR_PREPARED_ONLY").is_some_and(|only| only == "1");
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(crate_program) = &crate_program {
            // The check decides each use against the native generation
            // plan it builds, as a runner decides it against its carrier
            // (D1186.1).
            let crossing = |using: &rawr_resolve::imported_use::ImportedUse| {
                crossing_impls(&using.types, &impls, symbolic.programs.source(using.source))
            };
            let resident = |using: &rawr_resolve::imported_use::ImportedUse| {
                super::crate_source::interpreted::resident(using, &registry)
            };
            let build = super::crate_source::verdict::Build::new(
                if prepared_only {
                    super::crate_source::verdict::Coverage::Prepared(&symbolic.prepared)
                } else {
                    super::crate_source::verdict::Coverage::Plan
                },
                &crossing,
                &resident,
            );
            let interpreted = super::crate_source::interpreted::of_uses(
                crate_program,
                &symbolic.uses,
                || crate_indexes.and_then(|find| find()),
                &build,
            )
            .instances;
            if prepared_only
                && let Some(outside) = super::crate_source::interpreted::outside(
                    crate_program,
                    &symbolic.uses,
                    || crate_indexes.and_then(|find| find()),
                    |using| symbolic.prepared.binary_search(using).is_ok(),
                )
            {
                return Err(super::Error::import(Error::OutsidePrepared {
                    use_: outside,
                }));
            }
            if let Some(grew) = next_round(&project, &crate_source_records, &sources, &interpreted)
            {
                return Err(grew);
            }
        }
        // A prepared binding whose use no crate item at its path accepts,
        // as a literal of a type the classification left out, binds
        // nothing: it is refused, and the next check writes it no more
        // (D1120.4).
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(bindings) = &crate_bindings {
            let mut refused = std::collections::BTreeMap::<_, Vec<&str>>::new();
            for used in symbolic.uses.iter().filter(|used| {
                used.application.is_none()
                    && !paths.outcomes(used.path.as_str()).any(|outcome| {
                        contract
                            .accept(&outcome.identity().to_identity(), &used.selector)
                            .is_some()
                    })
            }) {
                if let Some((module, item)) = bound_use(bindings, &sources, used.source, used.span)
                {
                    refused.entry(module).or_default().push(item);
                }
            }
            let count = refused
                .iter()
                .filter(|(module, items)| {
                    super::crate_source::prepared::refuse(&bindings.file, module, items)
                })
                .map(|(_, items)| items.len())
                .sum::<usize>();
            if count > 0 {
                return Err(super::Error::import(Error::PreparedRefused { count }));
            }
        }
        // Each native type a program callable's output crosses as its
        // bound's stand-in, held beside each use at the stand-in (D1200.2).
        compiler.hold_rows(symbolic.rows.iter().filter_map(|row| match &row.types[..] {
            [stand_in, hidden] => Some((stand_in.clone(), hidden.clone())),
            _ => None,
        }));
        // The crate generic uses the last runner doesn't hold (D1120.2).
        #[cfg(not(target_arch = "wasm32"))]
        let mut unheld = Vec::new();
        for used in symbolic.uses {
            // The script's impls for the script types the instance takes,
            // which cross with them (D594).
            let crossing =
                crossing_impls(&used.types, &impls, symbolic.programs.source(used.source));
            let source = revealed
                .program()
                .source()
                .table()
                .resolve(revealed.program().source().key(used.source))
                .expect("a use's source is in its program's source table");
            // The compiler records each use at the span it read in this text.
            let range = |span| {
                rawr_lower::imported_range(source.text(), span)
                    .expect("a use's span lies in its source's text")
            };
            if let Some(identity) = used.application {
                let application = applications
                    .iter()
                    .find(|application| *application.identity() == identity)
                    .expect("a use names an application the compilation was given");
                let (start, end) = range(used.span);
                compiler
                    .require_application(application, source.identity(), start, end)
                    .map_err(Error::from)
                    .map_err(super::Error::import)?;
                continue;
            }
            let mut accepted = None;
            for outcome in paths.outcomes(used.path.as_str()) {
                let Some(found) =
                    contract.accept(&outcome.identity().to_identity(), &used.selector)
                else {
                    continue;
                };
                assert!(
                    accepted.replace(found).is_none(),
                    "one crate item at a path accepts a use's selector"
                );
            }
            let accepted = match accepted {
                Some(accepted) => accepted,
                None => {
                    let report = diagnostic::Report::error(
                        diagnostic::code::RESOLVE_HOST_OPERATION,
                        Error::UnmappedImportedUse {
                            path: used.path.as_str().into(),
                            selector: used.selector,
                        }
                        .to_string(),
                    )
                    .primary(
                        diagnostic::Source::new(source.identity(), source.text())
                            .map_err(super::Error::diagnostic)?,
                        used.span,
                        Some("not supported in Rawr yet".into()),
                    )
                    .map_err(super::Error::diagnostic)?
                    .finish();
                    let mut outcomes = Vec::new();
                    let retained = paths.outcomes(used.path.as_str());
                    outcomes
                        .try_reserve_exact(retained.len())
                        .map_err(|_| super::Error::import(Error::Allocation))?;
                    outcomes.extend(retained);
                    let report = augment_external(report.clone(), outcomes, &paths, &project)
                        .map_err(super::Error::diagnostic)?
                        .unwrap_or(report);
                    return Err(super::Error::import_diagnostic(report));
                }
            };
            let (start, end) = range(used.span);
            if used.types.is_empty()
                && used.constants.is_empty()
                && used.functions.is_empty()
                && used.slots.is_empty()
            {
                compiler
                    .require_selected(accepted, source.identity(), start, end)
                    .map_err(|error| {
                        unsupported_use(
                            error,
                            &used.path,
                            source.identity(),
                            source.text(),
                            used.span,
                        )
                    })?;
                continue;
            }
            #[cfg(not(target_arch = "wasm32"))]
            let asked = runner.as_ref().map(|_| used.clone());
            let mut functions = Vec::new();
            functions
                .try_reserve_exact(used.functions.len())
                .map_err(|_| super::Error::import(Error::Allocation))?;
            for function in used.functions {
                let mut selected = None;
                for outcome in paths.outcomes(function.path.as_str()) {
                    let Some(found) =
                        contract.accept(&outcome.identity().to_identity(), &function.selector)
                    else {
                        continue;
                    };
                    assert!(
                        selected.replace(found).is_none(),
                        "one crate item at a path accepts a use's selector"
                    );
                }
                let selected = selected.ok_or_else(|| {
                    super::Error::import(Error::UnmappedImportedUse {
                        path: function.path.as_str().into(),
                        selector: function.selector.clone(),
                    })
                })?;
                // A generic function, at the types its use infers. Where the
                // program names it is no part of the runner it needs.
                let instance = if function.types.is_empty() {
                    None
                } else {
                    let instance = rawr_import_vocabulary::surface::instance::Arguments::new(
                        function.types,
                        Box::default(),
                        Box::default(),
                        None,
                        limits,
                    )
                    .map_err(Error::from)
                    .map_err(super::Error::import)?;
                    Some(instance)
                };
                functions.push(selected.into_function_item(function.position, instance));
            }
            let mut mappers = Vec::new();
            mappers
                .try_reserve_exact(used.mappers.len())
                .map_err(|_| super::Error::import(Error::Allocation))?;
            for mapper in used.mappers {
                mappers.push(
                    rawr_import_vocabulary::surface::instance::EventMapper::selected(
                        mapper.position,
                        mapper.seal,
                    )
                    .map_err(Error::from)
                    .map_err(super::Error::import)?,
                );
            }
            // A closure argument is a one-shot callable (D513.7 b), or a
            // `'static` one native code may call again, shared or mutable
            // (D551.6).
            let outcome = accepted.outcome();
            let class = match outcome.representability() {
                Representability::FunctionItem(plan) => plan.class(),
                Representability::Invocation(plan) => plan.class(),
                _ => None,
            }
            .filter(|_| used.callable);
            // A closure the native call runs only while it runs, as
            // `PaneGrid::new`'s pane closure is (D558 tier 2).
            let binders = match outcome.representability() {
                Representability::FunctionItem(plan) => Some(plan.binders()),
                Representability::Invocation(plan) => Some(plan.binders()),
                _ => None,
            }
            .map(|binders| binders.to_vec().into_boxed_slice())
            .unwrap_or_default();
            // Script functions that fill callables as slots (D594) take
            // no closure class.
            let class = class.filter(|_| used.slots.is_empty());
            let slotted = !used.slots.is_empty();
            let instance = if slotted {
                rawr_import_vocabulary::surface::instance::Arguments::new(
                    used.types,
                    used.constants,
                    Box::default(),
                    None,
                    limits,
                )
                .and_then(|instance| instance.with_slots(used.slots))
            } else if let Some(rawr_import_vocabulary::surface::callable::Class::Borrowed(_)) =
                class
            {
                rawr_import_vocabulary::surface::instance::Arguments::borrowed(
                    used.types,
                    used.constants,
                    binders,
                    limits,
                )
            } else if let Some(rawr_import_vocabulary::surface::callable::Class::Shared(proof)) =
                class
            {
                rawr_import_vocabulary::surface::instance::Arguments::shared(
                    used.types,
                    used.constants,
                    binders,
                    proof.scope(),
                    limits,
                )
            } else if let Some(rawr_import_vocabulary::surface::callable::Class::Mutable(_)) = class
            {
                rawr_import_vocabulary::surface::instance::Arguments::mutable(
                    used.types,
                    used.constants,
                    binders,
                    limits,
                )
            } else if used.callable && !slotted {
                rawr_import_vocabulary::surface::instance::Arguments::once(
                    used.types,
                    used.constants,
                    binders,
                    limits,
                )
            } else {
                rawr_import_vocabulary::surface::instance::Arguments::new(
                    used.types,
                    used.constants,
                    Box::default(),
                    None,
                    limits,
                )
            }
            .map(|instance| instance.with_impls(crossing))
            .and_then(|instance| instance.with_function_items(functions.into_boxed_slice()))
            .and_then(|instance| instance.with_event_mappers(mappers.into_boxed_slice()))
            .map_err(Error::from)
            .map_err(super::Error::import)?;
            compiler
                .require_instance(accepted, instance, source.identity(), start, end)
                .map_err(|error| {
                    unsupported_use(
                        error,
                        &used.path,
                        source.identity(),
                        source.text(),
                        used.span,
                    )
                })?;
            #[cfg(not(target_arch = "wasm32"))]
            if let (Some(runner), Some(asked), Some(identity)) =
                (&runner, asked, compiler.last_identity())
                && !runner.holds(identity)
            {
                unheld.push(asked);
            }
        }
        // A later save runs from source each crate generic use the
        // runner doesn't hold, rather than building another runner
        // (D1120.2). A use of a native item still asks for one.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(crate_program) = &crate_program
            && !unheld.is_empty()
        {
            let crossing = |using: &rawr_resolve::imported_use::ImportedUse| {
                crossing_impls(&using.types, &impls, symbolic.programs.source(using.source))
            };
            let resident = |using: &rawr_resolve::imported_use::ImportedUse| {
                super::crate_source::interpreted::resident(using, &registry)
            };
            let build = super::crate_source::verdict::Build::new(
                super::crate_source::verdict::Coverage::Unheld,
                &crossing,
                &resident,
            );
            let interpreted = super::crate_source::interpreted::of_uses(
                crate_program,
                &unheld,
                || crate_indexes.and_then(|find| find()),
                &build,
            )
            .instances;
            if let Some(grew) = next_round(&project, &crate_source_records, &sources, &interpreted)
            {
                return Err(grew);
            }
        }

        // The program's impls of crates' traits its build carries, which
        // prove a bound at an instance of its types its own adapters hold
        // a trait impl member at (D1159).
        for native in &impls {
            let script = &native.script;
            if !script.generics().is_empty() {
                continue;
            }
            let Some(identity) = rawr_resolve::crate_trait_identity(&registry, script.trait_path())
            else {
                continue;
            };
            compiler.carry(script.owner().clone(), identity, script.arguments().into());
        }
        // Each recorded call of a trait impl's body the program's adapters
        // hold at each instance of the trait the start holds at a stand-in
        // (D1157.2, D1159.1), by the trait's and the callee's type's
        // identities the registry holds them at.
        let held = crate_held_calls
            .iter()
            .filter_map(|(trait_path, owner_path, member, positions)| {
                let trait_identity = rawr_resolve::crate_trait_identity(&registry, trait_path)?;
                let owner = *registry
                    .type_(owner_path)?
                    .identity()
                    .imported()?
                    .as_bytes();
                // A field the callee's impl touches is written `.` and
                // its name (`crate_source::prepared::FIELD`, D1159.3).
                let member = match member.strip_prefix(crate::crate_source::prepared::FIELD) {
                    Some(field) => rawr_import_model::surface::HeldMember::Field(field.into()),
                    None => rawr_import_model::surface::HeldMember::Call(member.clone()),
                };
                Some(rawr_import_model::surface::HeldCall {
                    trait_identity,
                    owner,
                    member,
                    positions: positions.clone(),
                })
            })
            .collect::<Vec<_>>();
        compiler.hold_calls(held);
        // Each type a crate's body coerces a borrow of to a crate trait's
        // object, by the identities the registry holds both at (D1157.2).
        compiler.hold_objects(crate_objected.iter().filter_map(|(owner, trait_path)| {
            use rawr_import_vocabulary::classify::representability::convert;
            // `String` and a primitive are named bare
            // (`reach::fixed::Coerced::Plain`), and a crate's type by a path.
            let owner = if &**owner == "String" {
                rawr_import_model::surface::Coerced::Plain(convert::Builtin::String)
            } else if let Some(primitive) = convert::Builtin::primitive(owner) {
                rawr_import_model::surface::Coerced::Plain(primitive)
            } else {
                rawr_import_model::surface::Coerced::Declared(
                    rawr_identity::Definition::authenticated(
                        *registry.type_(owner)?.identity().imported()?.as_bytes(),
                    ),
                )
            };
            Some(rawr_import_model::surface::Objected {
                owner,
                trait_identity: rawr_identity::Definition::authenticated(
                    rawr_resolve::crate_trait_identity(&registry, trait_path)?,
                ),
            })
        }));
        snapshot
            .revalidate()
            .map_err(Error::from)
            .map_err(super::Error::import)?;
        let demand = compiler
            .seal()
            .map_err(Error::from)
            .map_err(super::Error::import)?;
        took("requiring");
        // The steps are said on the host, where `RAWR_VERBOSE` reaches.
        #[cfg(not(target_arch = "wasm32"))]
        rawr_import_model::progress::hook::checked_steps(&steps);
        Ok(CompiledImported { demand })
    }
}

/// Name `step` of the program's check as it begins, on a launch's line
/// and in the round it is part of: the host's progress, which a wasm
/// build has none of.
fn begin_step(step: &'static str) {
    #[cfg(not(target_arch = "wasm32"))]
    rawr_import_model::progress::hook::phase(step);
    #[cfg(target_arch = "wasm32")]
    let _ = step;
}

/// The core future facade's type a projected identity names, by its path
/// there: a Rust future, a task's `Context` or its `Poll<T>`.
fn core_future_type(identity: &[u8; 32]) -> Option<&'static str> {
    [
        (
            rawr_import_vocabulary::surface::identity::future(),
            "future::Future",
        ),
        (
            rawr_import_vocabulary::surface::identity::context(),
            "future::Context",
        ),
        (
            rawr_import_vocabulary::surface::identity::waker(),
            "future::Waker",
        ),
        (
            rawr_import_vocabulary::surface::identity::poll(),
            "future::Poll",
        ),
    ]
    .into_iter()
    .find_map(|(definition, path)| (definition.as_bytes() == identity).then_some(path))
}

/// A crate item's use the program wrote that the build of its dependencies
/// can't take at the types or arguments it gives, reported at that use in
/// Rust's terms (D664): the call and the item. Any other failure is the
/// build's own.
fn unsupported_use(
    error: rawr_import_model::surface::Error,
    path: &str,
    identity: &str,
    text: &str,
    span: rawr_runtime::Span,
) -> super::Error {
    use rawr_import_model::surface::Error as Surface;
    let (message, label) = match error {
        Surface::UnconstrainedGeneric => (
            format!(
                "this use of `{path}` leaves one of its type parameters unknown, which isn't \
                 supported yet"
            ),
            "type parameter not known here",
        ),
        Surface::InstanceMismatch => (
            format!("calling `{path}` with these arguments isn't supported yet"),
            "not supported in Rawr yet",
        ),
        error => return super::Error::import(Error::from(error)),
    };
    let report = diagnostic::Source::new(identity, text).and_then(|source| {
        diagnostic::Report::error(diagnostic::code::RESOLVE_HOST_OPERATION, message)
            .primary(source, span, Some(label.into()))
            .map(diagnostic::Builder::finish)
    });
    match report {
        Ok(report) => super::Error::import_diagnostic(report),
        Err(error) => super::Error::diagnostic(error),
    }
}

/// Admit each proof-backed application's method into `registry`, by the key
/// of the source call it answers, owned by its receiver's facade. The host
/// and a generated runner admit the same applications the same way.
pub(crate) fn admit_applications(
    registry: &mut host::Registry,
    applications: &[rawr_import_vocabulary::surface::application::Application],
) -> Result<(), Error> {
    for application in applications {
        let signature = application.signature();
        // An application names no type parameter (#1278).
        let named = signature.inputs().iter().chain([signature.output()]);
        if Undeclared::first(named, &[]).is_some() {
            continue;
        }
        let mut builder = host::signature::Builder::new();
        for input in signature.inputs() {
            builder.try_parameter(Types::convert_charged(input, &[])?)?;
        }
        builder.output(Types::convert_charged(signature.output(), &[])?);
        let path = format!("{}::{}", application.receiver_path(), application.name());
        let item = host::item::Definition::method(
            path,
            receiver(application.ownership()),
            builder.finish(),
        )?
        .imported(rawr_identity::Selector::Method {
            item: application.declaration(),
            receiver: application.ownership(),
        })
        .applied(*application.identity());
        registry.admit_applied(application.call().key(), application.root(), item)?;
    }
    Ok(())
}

/// The impls in `impls` for the script types `types` name at any depth,
/// each once, of the types `program` declares: a universe runner's
/// programs name their types alike.
pub(crate) fn crossing_impls(
    types: &[representability::convert::Type],
    impls: &[rawr_lower::NativeImpl],
    program: &str,
) -> Box<[rawr_import_vocabulary::surface::instance::ScriptImpl]> {
    fn paths<'a>(ty: &'a representability::convert::Type, found: &mut Vec<&'a str>) {
        use representability::convert::Type;
        match ty {
            // A mirror's impls are rawr's copy of the crate's own (#1249).
            // A unit enum's holder takes the script's impls as a proxy
            // does, as a program's `From<Language> for String` (#1987).
            Type::Script {
                path,
                arguments,
                holder,
            } => {
                if !matches!(holder, representability::convert::Holder::Mirror) {
                    found.push(path);
                }
                arguments.iter().for_each(|argument| paths(argument, found));
            }
            Type::Nominal { arguments, .. } | Type::Tuple(arguments) => {
                arguments.iter().for_each(|argument| paths(argument, found));
            }
            Type::Option(inner)
            | Type::Range(inner)
            | Type::Borrowed { ty: inner, .. }
            | Type::Sequence { element: inner, .. }
            | Type::ConstArray { element: inner, .. }
            | Type::ProfileMessage { payload: inner, .. }
            | Type::Projection { base: inner, .. } => paths(inner, found),
            Type::Result(ok, err) => {
                paths(ok, found);
                paths(err, found);
            }
            Type::FunctionItem { input, output } => {
                paths(input, found);
                paths(output, found);
            }
            Type::Object(object) => object.types().for_each(|ty| paths(ty, found)),
            Type::Unit
            | Type::Never
            | Type::Builtin(_)
            | Type::Parameter(_)
            | Type::Constant(_)
            | Type::Inferred => {}
        }
    }
    if impls.is_empty() {
        return Box::default();
    }
    let mut found = Vec::new();
    for ty in types {
        paths(ty, &mut found);
    }
    impls
        .iter()
        .filter(|native| *native.program == *program && found.contains(&native.owner.as_ref()))
        .map(|native| native.script.clone())
        .collect()
}

/// What a check keeps its rounds' findings by (D1140): the program's
/// items, and what each source's failures are kept by.
#[cfg(not(target_arch = "wasm32"))]
struct Records {
    items: std::collections::BTreeSet<String>,
    origins: Vec<super::crate_source::Origin>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Records {
    /// What a failure at `span` of the source at `source` of `sources` is
    /// kept by: the program item there, or the crate module run from
    /// source there. A place in a macro's expansion, laid out past the
    /// file's lines, is its outermost call's in the file, as `column![..]`
    /// holds iced's `container(..)`.
    fn cause(
        &self,
        sources: &[diagnostic::Source],
        source: usize,
        span: rawr_runtime::Span,
    ) -> Option<super::crate_source::Cause> {
        let diagnostic = sources.get(source)?;
        let text = diagnostic.text();
        let start = diagnostic
            .expansion_at(span.start())
            .map_or(span.start(), |expansion| expansion.call().start());
        let at = rawr_runtime::diagnostic::offset(
            text,
            start.line().unwrap_or(1),
            start.position().unwrap_or(1),
        );
        self.origins.get(source)?.cause(text, at)
    }
}

/// The failure that starts the next round when `instances` add to the
/// crate code the program in `project` runs from source (D1120.2), each
/// kept by what its place in `sources` is kept by (D1140). Until D1120.3's
/// source package, the next round reads each instance's module whole
/// (`crate_source::modules_in`). `None` when the records hold them
/// already.
#[cfg(not(target_arch = "wasm32"))]
fn next_round(
    project: &std::path::Path,
    records: &Records,
    sources: &[diagnostic::Source],
    instances: &[super::crate_source::interpreted::Instance],
) -> Option<super::Error> {
    let mut grew = None;
    for instance in instances {
        let Some(cause) = records.cause(sources, instance.source.index(), instance.span) else {
            continue;
        };
        let canonical = &instance.item.canonical;
        let seed =
            super::crate_source::seed(&canonical.package, &canonical.module, &canonical.name);
        if let Some(error) = grown(project, records, &cause, &[(instance.module.clone(), seed)]) {
            grew.get_or_insert(error);
        }
    }
    grew
}

/// The crate module run from source, by the program's path to it, and the
/// name of its item `error`, at `source` of `sources`, fails in, when no
/// seed includes that item (`reached` holds what seeds include, by the
/// module, and `origins` each source's module): its module declares it
/// with its other items (D1152.4), and nothing the program uses reaches
/// it. A type a `use` of the module names that resolves to nothing rawr
/// can name, as `LocalPinned` of events' `pub use parts::tally::
/// {LocalPinned, Pinned};`, fails alike where no seed includes that name:
/// the `use`'s name is kept by its [`refused_import`] key, as a check's
/// refusal keeps it (D1120.4), and the module's next text leaves that name
/// alone out. `None` for a failure anywhere else.
///
/// [`refused_import`]: super::crate_source::generic::refused_import
#[cfg(not(target_arch = "wasm32"))]
fn unreached_item(
    origins: &[super::crate_source::Origin],
    reached: &std::collections::BTreeMap<
        Box<[ImmutableString]>,
        std::collections::BTreeSet<String>,
    >,
    sources: &[diagnostic::Source],
    source: usize,
    error: &rawr_resolve::Error,
) -> Option<(Box<[ImmutableString]>, String)> {
    let super::crate_source::Origin::Module(module) = origins.get(source)? else {
        return None;
    };
    let reached = reached.get(module)?;
    let span = error.primary_span();
    if span.is_none() {
        return None;
    }
    let text = sources.get(source)?.text();
    let start = span.start();
    let at = rawr_runtime::diagnostic::offset(
        text,
        start.line().unwrap_or(1),
        start.position().unwrap_or(1),
    );
    let tokens = rawr_resolve::project::polyglot::placed(text);
    let item = rawr_resolve::project::polyglot::module_items(text, &tokens)
        .into_iter()
        .filter(|item| {
            matches!(
                item.keyword,
                "fn" | "struct" | "enum" | "union" | "type" | "impl" | "use"
            )
        })
        .find(|item| item.bytes.contains(&at))?;
    // Only a type the `use` names that resolves to nothing nameable; an
    // unknown import is the use's own failure.
    if item.keyword == "use" {
        if !matches!(error, rawr_resolve::Error::UnknownType { .. }) {
            return None;
        }
        let named = text.get(at..)?;
        let name = &named[..named
            .find(|character: char| !(character.is_alphanumeric() || character == '_'))
            .unwrap_or(named.len())];
        if name.is_empty() || reached.contains(name) {
            return None;
        }
        let import = super::crate_source::generic::refused_import(text, at)?;
        return Some((module.clone(), import));
    }
    // A method of an impl is a member its module declares by its own
    // name, as a concrete type's generic method (`generic::Asked`).
    let name = match item.keyword {
        "impl" if item.header.end < item.end => {
            rawr_resolve::project::polyglot::module_items(
                text,
                &tokens[item.header.end + 1..item.end],
            )
            .into_iter()
            .find(|method| method.keyword == "fn" && method.bytes.contains(&at))?
            .name?
        }
        "impl" => return None,
        _ => item.name?,
    };
    (!reached.contains(name)).then(|| (module.clone(), name.to_owned()))
}

/// Keep the item `name` of the crate module run from source at `module`,
/// which failed where no seed included it, as a failed record for the
/// next round, which leaves it out of its module's text (D1152.4): the
/// failure that starts that round, or `None` when the records held it.
#[cfg(not(target_arch = "wasm32"))]
fn failed_item(
    project: &std::path::Path,
    records: &Records,
    module: Box<[ImmutableString]>,
    name: String,
) -> Option<super::Error> {
    let rawr = rawr_location::rawr_directory_here(project);
    let cause = super::crate_source::Cause::Failed(module.clone());
    let named = format!("{}::{name}", module.join("::"));
    if !super::crate_source::keep_in(&rawr, &records.items, &cause, &[(module, name)]) {
        return None;
    }
    if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
        eprintln!(
            "rawr: `{named}`, which nothing the program uses reaches, failed to resolve: its \
             module leaves it out next round"
        );
    }
    Some(super::Error::import(Error::CrateSourcesGrew { count: 1 }))
}

/// Keep `seeds`, each with its module, as records of `cause` for the next
/// round, when that grows what runs from source.
#[cfg(not(target_arch = "wasm32"))]
fn grown(
    project: &std::path::Path,
    records: &Records,
    cause: &super::crate_source::Cause,
    seeds: &[(Box<[ImmutableString]>, String)],
) -> Option<super::Error> {
    let rawr = rawr_location::rawr_directory_here(project);
    if seeds.is_empty() || !super::crate_source::keep_in(&rawr, &records.items, cause, seeds) {
        return None;
    }
    rawr_import_model::progress::hook::grew_from_source();
    if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
        eprintln!(
            "rawr: {} crate generic instances run from source next round, kept by {cause:?}: \
             a growth round, which D1186.5 counts a defect (#2698)",
            seeds.len()
        );
    }
    Some(super::Error::import(Error::CrateSourcesGrew {
        count: seeds.len(),
    }))
}

/// What a check's pass grows of the crate code its program runs from
/// source, read from every failure the pass found (D1156.4, D1189): each
/// failure grows as the round's first one would, so failures that grow
/// independently grow in one round, where each took a round of its own.
#[cfg(not(target_arch = "wasm32"))]
struct Growth<'g> {
    project: &'g std::path::Path,
    records: &'g Records,
    sources: &'g [diagnostic::Source],
    /// What seeds include of each module run from source.
    reached:
        &'g std::collections::BTreeMap<Box<[ImmutableString]>, std::collections::BTreeSet<String>>,
    unincluded: &'g super::crate_source::Unincluded,
    natives: &'g [(usize, Vec<super::crate_source::Native>)],
    /// The program as the crate index reads it, with where the crate
    /// indexes are kept, and the paths the contract classifies.
    instances: Option<Instancing<'g>>,
}

/// What reads the instances a check refused ([`refused_instances`]): the
/// program as the crate index reads it, where the crate indexes are kept,
/// and the paths the contract classifies.
#[cfg(not(target_arch = "wasm32"))]
type Instancing<'g> = (
    &'g super::crate_source::interpreted::Program,
    Option<fn() -> Option<std::path::PathBuf>>,
    &'g ImportedPaths<'g>,
);

#[cfg(not(target_arch = "wasm32"))]
impl Growth<'_> {
    /// What a pass's failures grow together when its `first`, at `source`,
    /// grows: `others`, each at its source, grow with it, and the failure
    /// that starts the next round counts every record kept. `None` when
    /// the first grows nothing.
    fn round<'e>(
        &self,
        (source, first): (usize, &'e rawr_resolve::Error),
        others: impl IntoIterator<Item = (usize, &'e rawr_resolve::Error)>,
    ) -> Option<super::Error> {
        let first = self.failure(source, first)?;
        self.summed(Some(first), others)
    }

    /// What `others`, the failures a pass found past its first, grow
    /// together, in a round that goes again for its first failure's demand
    /// rather than for growth: the round grows them too, so the next one
    /// doesn't find them by failing again.
    fn beside<'e>(
        &self,
        others: impl IntoIterator<Item = (usize, &'e rawr_resolve::Error)>,
    ) -> Option<super::Error> {
        self.summed(None, others)
    }

    /// The failure that starts the next round for `count` records kept
    /// already and those `failures` keep, or `None` when none was kept.
    fn summed<'e>(
        &self,
        mut count: Option<usize>,
        failures: impl IntoIterator<Item = (usize, &'e rawr_resolve::Error)>,
    ) -> Option<super::Error> {
        for (source, error) in failures {
            if let Some(grew) = self.failure(source, error) {
                *count.get_or_insert(0) += grew;
            }
        }
        if count.is_some_and(|count| count > 1)
            && std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1")
        {
            eprintln!(
                "rawr: one round grew what runs from source for every failure it found ({} \
                 records)",
                count.unwrap_or_default()
            );
        }
        count.map(|count| super::Error::import(Error::CrateSourcesGrew { count }))
    }

    /// How many records `error`, at `source`, keeps for the next round, in
    /// the order a round's first failure grows: an item no seed includes
    /// left out (D1152.4), instances the check refused run from source
    /// (D1120.2), then a from-source item no seed included or the failing
    /// body's native callees (D1137.2). `None` when it grows nothing.
    fn failure(&self, source: usize, error: &rawr_resolve::Error) -> Option<usize> {
        let counted = |grew: super::Error| grew.grown_count().unwrap_or(1);
        if let Some((module, name)) = unreached_item(
            &self.records.origins,
            self.reached,
            self.sources,
            source,
            error,
        ) && let Some(grew) = failed_item(self.project, self.records, module, name)
        {
            return Some(counted(grew));
        }
        if let Some((program, indexes, paths)) = self.instances {
            let refused = refused_instances(
                program,
                indexes,
                error,
                paths,
                rawr_runtime::program::source::Id::from_index(source),
            );
            if let Some(grew) = next_round(self.project, self.records, self.sources, &refused) {
                return Some(counted(grew));
            }
        }
        if at_resident_type(error) {
            return None;
        }
        let failed = unincluded_miss(self.unincluded, error)
            .or_else(|| failed_natives(self.natives, self.sources, source, error))?;
        let cause = self
            .records
            .cause(self.sources, source, error.primary_span())?;
        grown(self.project, self.records, &cause, &failed).map(counted)
    }
}

/// The from-source item `error` misses in a program module of a crate
/// module, which no seed included, with its module: it runs from source
/// next round (D1137.2), as `window::Manager` in iced_winit's
/// `run_instance`. `None` when the error names no such item.
#[cfg(not(target_arch = "wasm32"))]
fn unincluded_miss(
    unincluded: &super::crate_source::Unincluded,
    error: &rawr_resolve::Error,
) -> Option<Vec<(Box<[ImmutableString]>, String)>> {
    let (path, _) = diagnostic_path(error)?;
    unincluded.of(&path).map(|found| vec![found])
}

/// Whether `error`, a from-source body's failure, is at a resident type:
/// a body that builds a native struct it can't write a literal of, as
/// `text()` builds the resident `Text` and `application` builds
/// `Application`. Such a body can't run from source. The type is resident
/// (D1152.5), so the failure is reported at that operation, and the body's
/// native callees never run from source for it, which would open a
/// resident type's module, as `Element::new`'s or `iced_winit`'s. A start
/// and a save stop here alike.
#[cfg(not(target_arch = "wasm32"))]
fn at_resident_type(error: &rawr_resolve::Error) -> bool {
    matches!(error, rawr_resolve::Error::InvalidConstruction { .. })
}

/// The native callees of the from-source body `error` failed in, at
/// `source` of `sources`, that run from source next round (D1137.2): those
/// the failing span writes, or every one of the body's when it writes
/// none, as a mismatch of a native value with a from-source one names
/// neither. `None` when the failure is in no such body.
#[cfg(not(target_arch = "wasm32"))]
fn failed_natives(
    natives: &[(usize, Vec<super::crate_source::Native>)],
    sources: &[diagnostic::Source],
    source: usize,
    error: &rawr_resolve::Error,
) -> Option<Vec<(Box<[ImmutableString]>, String)>> {
    let (_, natives) = natives.iter().find(|(index, _)| *index == source)?;
    let text = sources.get(source)?.text();
    if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
        let failure = format!("{error:?}");
        eprintln!(
            "rawr: a from-source body failed, so its native callees run from source: {}",
            failure
                .get(..failure.floor_char_boundary(600))
                .unwrap_or(&failure)
        );
    }
    let span = error.primary_span();
    let written = if span.is_none() {
        Default::default()
    } else {
        rawr_resolve::project::polyglot::placed(span.text(text))
            .into_iter()
            .filter_map(|(token, _)| match token {
                rawr_resolve::project::polyglot::Token::Ident(word, _) => Some(word.to_owned()),
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>()
    };
    let named = natives
        .iter()
        .filter(|native| written.contains(native.name()))
        .collect::<Vec<_>>();
    let failed = if named.is_empty() {
        natives.iter().collect()
    } else {
        named
    };
    Some(
        failed
            .into_iter()
            .map(|native| (native.module.clone(), native.seed.clone()))
            .collect(),
    )
}

/// The failure that checks again once `first`, an error in the source at
/// its index of `sources`, is a failure inside a program module's binding
/// of a prepared item (D1120.4): the item is refused for the configuration
/// and the next check binds it no more, so one item rawr's check can't
/// take stops no program. Each of `others`, a later failure of the same
/// pass, refuses its binding's item with it, so a check refuses every
/// failing binding it found in one round. `None` when `first` refuses no
/// binding anew.
///
/// A failure that misses a path a demand may give, as `demandable` reads
/// it, refuses nothing yet (D1127.3): the failure is `PreparedMissed`, which
/// carries every such path, and the round's owner, which holds the demand
/// it read, demands them. It refuses their items (`refuse_missed`) only
/// when none of the paths is new, so an item is refused only once it still
/// fails after its demand is read.
///
/// When `first` is no binding's failure, as a program's own miss, the
/// round is that failure's, and `None` is returned. A later failure that
/// is a proven refusal, a structural row's member its held type's shape
/// lacks, is still refused in this round, so the round after it never
/// finds that row by failing again (D1156.4, #2733).
#[cfg(not(target_arch = "wasm32"))]
fn refused_bindings<'e>(
    phase: &str,
    demandable: impl Fn(&rawr_resolve::Error) -> Option<(String, bool, bool)>,
    held: impl Fn(&str) -> bool,
    bindings: Option<&super::crate_source::Bindings>,
    sources: &[diagnostic::Source],
    first: (usize, &'e rawr_resolve::Error),
    others: impl IntoIterator<Item = (usize, &'e rawr_resolve::Error)>,
) -> Option<super::Error> {
    type Items<'b> =
        std::collections::BTreeMap<&'b [ImmutableString], std::collections::BTreeSet<String>>;
    let bindings = bindings?;
    let leads = bound_items(bindings, sources, first.0, first.1).is_some();
    let mut refused = Items::new();
    let mut deferred = Items::new();
    let mut misses = Vec::<(String, bool, bool)>::new();
    for (source, error) in std::iter::once(first).chain(others) {
        let Some((module, items)) = bound_items(bindings, sources, source, error) else {
            continue;
        };
        // A structural row's field or variant its type's classification
        // lacks, where the classification holds the type: the type's
        // shape was read whole, so no demand of the member gives it, and
        // the row is refused in this round (D1127.3).
        let structural = !items.is_empty()
            && items
                .iter()
                .all(|item| !item.starts_with("impl#") && item.contains('.'));
        let owner = match error {
            rawr_resolve::Error::UnknownMember { owner, .. }
            | rawr_resolve::Error::NoItem { owner, .. } => Some(owner.as_str()),
            _ => None,
        };
        if structural && owner.is_some_and(&held) {
            refused.entry(module).or_default().extend(items);
            continue;
        }
        // A binding's other failure may yet pass once the program's own
        // miss is answered: it waits for a round a binding leads.
        if !leads {
            continue;
        }
        match demandable(error) {
            Some(first) => {
                // One unit's unresolved imports, gathered in one error, each
                // demanded in this round rather than one round each.
                let members = match error {
                    rawr_resolve::Error::UnknownImports { imports } => imports.get(1..),
                    _ => None,
                };
                let rest = members.into_iter().flatten().filter_map(&demandable);
                for miss in std::iter::once(first).chain(rest) {
                    if !misses.iter().any(|(known, ..)| *known == miss.0) {
                        misses.push(miss);
                    }
                }
                deferred.entry(module).or_default().extend(items);
            }
            _ => refused.entry(module).or_default().extend(items),
        }
    }
    let mut count = 0;
    for (module, items) in &refused {
        let items = items.iter().map(String::as_str).collect::<Vec<_>>();
        if super::crate_source::prepared::refuse(&bindings.file, module, &items) {
            count += items.len();
        }
    }
    if !leads {
        if count > 0 && std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
            eprintln!(
                "rawr: rawr's check refused {count} rows of prepared items beside the \
                 program's own failure ({phase}), which the next check binds no more"
            );
        }
        return None;
    }
    if !misses.is_empty() {
        if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
            eprintln!(
                "rawr: rawr's check missed {} paths of prepared items, demanded before they \
                 are refused: {}",
                misses.len(),
                misses
                    .iter()
                    .map(|(path, ..)| path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            eprintln!("rawr: the first miss's error ({phase}): {}", first.1);
            if let Some(line) = written_line(sources, first.0, first.1) {
                eprintln!("rawr: the first miss's line: {line}");
            }
            for (module, items) in &deferred {
                eprintln!(
                    "rawr: the misses' bindings of `{}`: {}",
                    module
                        .iter()
                        .map(ImmutableString::as_str)
                        .collect::<Vec<_>>()
                        .join("::"),
                    items
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", "),
                );
            }
        }
        let deferred = deferred
            .into_iter()
            .map(|(module, items)| (Box::from(module), items.into_iter().collect()))
            .collect();
        return Some(
            super::Error::import(Error::PreparedMissed {
                count,
                file: bindings.file.clone(),
                deferred,
            })
            .with_rust_misses(misses),
        );
    }
    if count == 0 {
        return None;
    }
    if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
        for (module, items) in &refused {
            eprintln!(
                "rawr: rawr's check refused {} of `{}`, which the next check binds no more",
                items
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                module
                    .iter()
                    .map(ImmutableString::as_str)
                    .collect::<Vec<_>>()
                    .join("::"),
            );
        }
        eprintln!("rawr: the first refusal's error ({phase}): {}", first.1);
        if let Some(line) = written_line(sources, first.0, first.1) {
            eprintln!("rawr: the first refusal's line: {line}");
        }
    }
    Some(super::Error::import(Error::PreparedRefused { count }))
}

/// Says what the host holds of each unresolved import's path and of its
/// owner, as each lookup reads them: a path through a whole-crate
/// re-export, as iced's `pub use Length::Fill` through iced_winit's
/// `core`, misses where its owner resolves (#2698).
#[cfg(not(target_arch = "wasm32"))]
fn said_host_imports<'e>(
    host: &host::Registry,
    first: &'e rawr_resolve::Error,
    others: impl Iterator<Item = &'e rawr_resolve::Error>,
) {
    let entry = |path: &str| match host.entry(path) {
        Some(host::Entry::Module) => "module",
        Some(host::Entry::ModuleItem(_)) => "module item",
        Some(host::Entry::Type(_)) => "type",
        Some(host::Entry::Item(_)) => "item",
        Some(host::Entry::Builtin(_)) => "builtin",
        Some(host::Entry::TypeAlias(_)) => "type alias",
        None => "none",
    };
    let mut said = 0;
    for error in std::iter::once(first).chain(others) {
        let imports = match error {
            rawr_resolve::Error::UnknownImports { imports } => imports.iter().collect(),
            one => vec![one],
        };
        for import in imports {
            let rawr_resolve::Error::UnknownImport { path, .. } = import else {
                continue;
            };
            let path = path.to_string();
            let owner = path.rsplit_once("::").map_or("", |(owner, _)| owner);
            eprintln!(
                "rawr: the host of the unresolved import `{path}`: entry {}, canonical `{}`, \
                 variant of {:?}; its owner `{owner}`: entry {}, canonical `{}`",
                entry(&path),
                host.canonical_str(&path),
                host.enum_variant(&path),
                entry(owner),
                host.canonical_str(owner),
            );
            said += 1;
            if said == 12 {
                return;
            }
        }
    }
}

/// The call each of `unknowns`, a pass's misses, asks rustc to expand
/// (#1125).
#[cfg(not(target_arch = "wasm32"))]
fn macro_calls<'e>(unknowns: impl Iterator<Item = &'e rawr_resolve::Error>) -> Vec<Box<[u8]>> {
    unknowns
        .filter_map(|unknown| match unknown {
            rawr_resolve::Error::MacroExpansionRequired { call, .. } => Some(call.clone()),
            _ => None,
        })
        .collect()
}

/// The line of the source at its index of `sources` where `error` is,
/// trimmed: a program module's text is rawr's, so its position alone
/// says little.
#[cfg(not(target_arch = "wasm32"))]
fn written_line(
    sources: &[diagnostic::Source],
    source: usize,
    error: &rawr_resolve::Error,
) -> Option<String> {
    let line = error.primary_span().start().line()?;
    let text = sources.get(source)?.text();
    Some(text.lines().nth(line.checked_sub(1)?)?.trim().to_owned())
}

/// The path `error` misses that a demand may give, as `rust_miss` reads it.
#[cfg(not(target_arch = "wasm32"))]
fn demanded_miss(
    contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
    error: &rawr_resolve::Error,
) -> Option<(String, bool, bool)> {
    match rust_miss(contract, error) {
        Some(Miss::Demand(path, through_alias, member)) => Some((path, through_alias, member)),
        _ => None,
    }
}

/// Refuse the items `error`'s bindings missed paths in, when it is
/// `PreparedMissed` and its demand gave nothing new (D1127.3). Whether it
/// refused one anew.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn refuse_missed(error: &Error) -> bool {
    let Error::PreparedMissed { file, deferred, .. } = error else {
        return false;
    };
    let mut fresh = false;
    for (module, items) in deferred {
        let items = items.iter().map(String::as_str).collect::<Vec<_>>();
        fresh |= super::crate_source::prepared::refuse(file, module, &items);
    }
    fresh
}

/// Whether `error`, in the source at `source` of `sources`, fails in a
/// program module that binds prepared items, which a check refuses and
/// checks again (D1120.4). A runner binds with its check's refusals and
/// keeps none of its own, so a save whose compile fails there goes to the
/// check, as a native miss does.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn refusable(
    bindings: Option<&super::crate_source::Bindings>,
    sources: &[diagnostic::Source],
    source: usize,
    error: &rawr_resolve::Error,
) -> bool {
    bindings.is_some_and(|bindings| {
        !bindings.unbound.contains(&source)
            && bound_items(bindings, sources, source, error).is_some()
    })
}

/// Whether `error`, in the source at `source`, fails at a crate item in a
/// program module of a crate module run from source. Only a check settles
/// how each crate generic instance there is held (D1120.2): one the
/// runner can't hold runs from source in its next round, as `Runner {
/// .. }` of private fields at a program closure does. So a save whose
/// compile fails there goes to the check, as a native miss does.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn settled_by_check(
    bindings: Option<&super::crate_source::Bindings>,
    source: usize,
    error: &rawr_resolve::Error,
) -> bool {
    bindings.is_some_and(|bindings| bindings.modules.iter().any(|(index, _)| *index == source))
        && diagnostic_path(error).is_some()
}

/// The prepared module whose binding bound nothing (`Dropped`), with the
/// item its binding binds: the binding whose text holds where its
/// lowering failed. `None` when that is in no prepared module's binding.
#[cfg(not(target_arch = "wasm32"))]
fn dropped_item<'b, 't>(
    bindings: &'b super::crate_source::Bindings,
    sources: &'t [diagnostic::Source],
    dropped: &rawr_lower::Dropped,
) -> Option<(&'b [ImmutableString], &'t str)> {
    bound_use(bindings, sources, dropped.source, dropped.span)
}

/// The prepared module whose binding holds `span` of the source `source`,
/// with the item that binding binds. `None` when no prepared module's
/// binding holds it.
#[cfg(not(target_arch = "wasm32"))]
fn bound_use<'b, 't>(
    bindings: &'b super::crate_source::Bindings,
    sources: &'t [diagnostic::Source],
    source: rawr_runtime::program::source::Id,
    span: rawr_runtime::Span,
) -> Option<(&'b [ImmutableString], &'t str)> {
    let source = source.index();
    let (_, module) = bindings
        .modules
        .iter()
        .find(|(index, _)| *index == source)?;
    let text = sources.get(source)?.text();
    let start = span.start();
    let at = rawr_runtime::diagnostic::offset(
        text,
        start.line().unwrap_or(1),
        start.position().unwrap_or(1),
    );
    Some((module, super::crate_source::bound::bound_item(text, at)?))
}

/// The prepared module whose binding `error`, in the source at `source` of
/// `sources`, failed in, with the items it refuses: the item of the
/// binding whose text holds the error's span, else each one whose binding
/// writes the name the error misses, as a binding that names a type
/// through the module's glob fails at the glob. `None` when the error is
/// in no program module that binds prepared items, or refuses no item.
#[cfg(not(target_arch = "wasm32"))]
fn bound_items<'b>(
    bindings: &'b super::crate_source::Bindings,
    sources: &[diagnostic::Source],
    source: usize,
    error: &rawr_resolve::Error,
) -> Option<(&'b [ImmutableString], Vec<String>)> {
    let (_, module) = bindings
        .modules
        .iter()
        .find(|(index, _)| *index == source)?;
    let text = sources.get(source)?.text();
    let start = error.primary_span().start();
    let at = rawr_runtime::diagnostic::offset(
        text,
        start.line().unwrap_or(1),
        start.position().unwrap_or(1),
    );
    let items = match super::crate_source::bound::bound_item(text, at) {
        Some(item) => vec![item.to_owned()],
        // A failure in a body the module runs from source refuses no
        // binding that merely writes the name it fails at.
        None if super::crate_source::generic::in_own_item(text, at) => return None,
        None => {
            // A type a `use` names that resolves to nothing rawr can name,
            // as an alias of std's `Iterator` object no header declares,
            // misses its path as an unknown import does.
            let path = match error {
                rawr_resolve::Error::UnknownType { name, .. } => name.to_string(),
                _ => diagnostic_path(error)?.0,
            };
            let path = path.split('<').next().unwrap_or(&path);
            let name = path.rsplit("::").next().unwrap_or(path);
            let writing = super::crate_source::bound::items_writing(text, name);
            // An import of the module's own that no binding's name explains,
            // as glam's `use core::arch::aarch64::*;`, is refused itself. So
            // is one that names the item itself, as iced_core's `pub use
            // transformation::Transformation;`: the import fails whatever a
            // binding writes, and a binding that needed it fails on its own.
            // A glob fails for the binding that names a type through it.
            match super::crate_source::generic::refused_import(text, at)
                .filter(|import| writing.is_empty() || !import.contains('*'))
            {
                Some(import) => vec![import],
                None => writing.into_iter().map(str::to_owned).collect(),
            }
        }
    };
    (!items.is_empty()).then_some((&**module, items))
}

/// The instances the check refused at crate items that run from source
/// (D1120.2): each item `error` names whose native signature the check
/// can't take, and the crate generic type whose native instance it can't
/// hold, which the next round runs from source at `error`'s span in
/// `source`. The crate indexes are kept where `store` finds.
#[cfg(not(target_arch = "wasm32"))]
fn refused_instances(
    program: &super::crate_source::interpreted::Program,
    store: Option<fn() -> Option<std::path::PathBuf>>,
    error: &rawr_resolve::Error,
    paths: &ImportedPaths<'_>,
    source: rawr_runtime::program::source::Id,
) -> Vec<super::crate_source::interpreted::Instance> {
    use super::crate_source::index::package::Namespace;
    let mut named = match diagnostic_path(error) {
        Some((path, namespace)) => paths
            .outcomes(&path)
            .filter(|outcome| namespace.accepts(outcome.representability()))
            .map(|outcome| (path.clone(), outcome))
            .collect::<Vec<_>>(),
        None => Vec::new(),
    };
    if let rawr_resolve::Error::UnknownMember { owner, member, .. } = error {
        let path = format!("{owner}::{member}");
        named.extend(paths.outcomes(&path).map(|outcome| (path.clone(), outcome)));
    }
    // Each item carries why the check refused it, for the verbose log:
    // its classification's refusal, or the check's own error.
    let failure = format!("{error:?}");
    let failure = failure
        .get(..failure.floor_char_boundary(600))
        .unwrap_or(&failure);
    let mut items = named
        .into_iter()
        .filter_map(|(path, outcome)| {
            let why = refusal(outcome, paths)?;
            let namespace = match outcome.representability() {
                Representability::Struct(_) | Representability::Enum(_) => Namespace::Type,
                // A trait is in the type namespace, as `canvas::Program` of
                // a program's impl is.
                Representability::Rejected(reason)
                    if matches!(
                        reason.kind(),
                        representability::reject::Kind::Trait
                            | representability::reject::Kind::Union
                    ) =>
                {
                    Namespace::Type
                }
                _ => Namespace::Value,
            };
            Some((path, namespace, format!("{why}, at {failure}")))
        })
        .collect::<Vec<_>>();
    // A use whose type argument Rust can't take fails at its own types
    // (D1137.1), as a trait's provided method called at a program type
    // whose signature projects its `Self` (D1138.5).
    if let Some(path) = rawr_lower::keyless_item(error) {
        items.push((path, Namespace::Value, failure.to_owned()));
    }
    // A native instance of a crate generic type the runner can't hold.
    // The calls that made its value run from source with it.
    if let rawr_resolve::Error::UnsupportedNominalSyntax { construct, .. } = error
        && let Some(path) = construct.instance()
    {
        items.push((path.to_owned(), Namespace::Type, failure.to_owned()));
        items.extend(construct.producers().iter().map(|producer| {
            (
                producer.to_string(),
                Namespace::Value,
                format!("it makes `{path}`'s value, at {failure}"),
            )
        }));
    }
    items
        .into_iter()
        .filter_map(|(path, namespace, why)| {
            super::crate_source::interpreted::refused(
                program,
                || store.and_then(|find| find()),
                &path,
                namespace,
                &why,
                Box::default(),
                source,
                error.primary_span(),
            )
        })
        .collect()
}

/// Why the check can't take `outcome`, a crate item: a signature it
/// rejects, a callable protocol it can't write, or a type no facade
/// declares (`names_declared`). `None` when it takes it.
fn refusal(
    outcome: rawr_import_model::classify::Outcome<'_>,
    paths: &ImportedPaths<'_>,
) -> Option<&'static str> {
    match outcome.representability() {
        Representability::Rejected(reason) => Some(reason.describe()),
        Representability::Invocation(plan)
            if !writes_declared(plan.signature(), plan.call(), plan.crossings()) =>
        {
            Some(representability::reject::Kind::CallableProtocol.describe())
        }
        _ if !names_declared(outcome, paths.declared()) => Some(UNDECLARED),
        _ => None,
    }
}

/// The failure that asks rustc to resolve each of `unresolved`, the
/// `use`s of crate macros a passing pass found unresolved
/// ([`rawr_resolve::Program::unresolved_crate_macros`]), in one driver
/// run: the first is its own miss, the others kept beside it. `None` when
/// there are none.
fn unresolved_uses(
    sources: &[diagnostic::Source],
    unresolved: &[(rawr_runtime::program::source::Id, rawr_resolve::Error)],
) -> Option<super::Error> {
    let ((source, error), others) = unresolved.split_first()?;
    let calls = others
        .iter()
        .filter_map(|(_, error)| match error {
            rawr_resolve::Error::MacroExpansionRequired { call, .. } => Some(call.clone()),
            _ => None,
        })
        .collect();
    let failure = crate::resolution::Failure {
        primary: super::source::Id::from_index(source.index()),
        secondary: None,
        error: error.clone(),
    };
    Some(super::Error::resolution(sources.into(), failure).with_rust_macro_calls(calls))
}

fn imported_resolution_report(
    failure: &crate::resolution::Failure,
    sources: &[diagnostic::Source],
    paths: &ImportedPaths<'_>,
    project: &std::path::Path,
) -> Result<Option<diagnostic::Report>, diagnostic::Error> {
    let rawr_resolve::Error::UnknownImport {
        path, reference, ..
    } = &failure.error
    else {
        let Some((path, namespace)) = diagnostic_path(&failure.error) else {
            return Ok(None);
        };
        let outcomes = diagnostic_outcomes(paths, &path, namespace)?;
        if outcomes.is_empty() {
            return Ok(None);
        }
        let primary = sources
            .get(failure.primary.index())
            .ok_or(diagnostic::Error::EmptySourceIdentity)?;
        let secondary = failure
            .secondary
            .and_then(|source| sources.get(source.index()))
            .cloned();
        let report = rawr_resolve::report::resolution_report_with_sources(
            primary.clone(),
            secondary,
            &failure.error,
        )?;
        return augment_external(report, outcomes, paths, project);
    };
    let outcomes = paths.outcomes(path.as_str());
    if outcomes.len() == 0 {
        return Ok(None);
    }
    let mut evidence = Vec::new();
    evidence
        .try_reserve_exact(outcomes.len())
        .map_err(|_| diagnostic::Error::Allocation)?;
    let mut declared = None;
    for outcome in outcomes {
        if let Some(retained) = unavailable_evidence(outcome) {
            evidence.push(retained);
            continue;
        }
        // An item whose signature names a type no facade declares is left
        // out of the facade, as a function beside a module of its name can
        // be (`mod text` and `fn text`).
        let declared = declared.get_or_insert_with(|| paths.declared());
        if !names_declared(outcome, declared)
            && let Some(origin) = outcome.origin()
        {
            evidence.push(UnavailableEvidence {
                reason: UNDECLARED.into(),
                source: origin.source(),
                declaration: origin.declaration(),
                declared: DEFINED,
            });
        }
    }
    evidence.sort_unstable_by(|left, right| {
        left.reason
            .cmp(&right.reason)
            .then_with(|| left.source.cmp(right.source))
            .then_with(|| left.declaration.cmp(right.declaration))
    });
    evidence.dedup_by(|left, right| {
        left.reason == right.reason
            && left.source == right.source
            && left.declaration == right.declaration
    });
    if evidence.is_empty() {
        return Ok(None);
    }
    let reason = joined_reasons(&evidence)?;
    let source = sources
        .get(failure.primary.index())
        .ok_or(diagnostic::Error::EmptySourceIdentity)?;
    let mut builder = diagnostic::Report::error(
        diagnostic::code::RESOLVE_UNKNOWN_IMPORT,
        format!("`{path}` can't be used yet: {reason}"),
    )
    .primary(source.clone(), *reference, None)?;
    let mut external = Vec::new();
    let external_capacity = evidence
        .len()
        .checked_mul(2)
        .ok_or(diagnostic::Error::Allocation)?;
    external
        .try_reserve_exact(external_capacity)
        .map_err(|_| diagnostic::Error::Allocation)?;
    for unavailable in &evidence {
        external.push((unavailable.declaration, unavailable.declared));
        if unavailable.declaration != unavailable.source {
            external.push((unavailable.source, "exported here"));
        }
    }
    external.sort_unstable();
    external.dedup();
    builder.reserve_external_labels(external.len())?;
    for (span, message) in external {
        builder =
            builder.secondary_external(external_position(span, project)?, Some(message.into()));
    }
    Ok(Some(builder.finish()))
}

fn joined_reasons(evidence: &[UnavailableEvidence<'_>]) -> Result<Box<str>, diagnostic::Error> {
    let mut bytes = 0_usize;
    let mut previous = None;
    for retained in evidence {
        if previous == Some(retained.reason.as_ref()) {
            continue;
        }
        bytes = bytes
            .checked_add(retained.reason.len())
            .and_then(|bytes| bytes.checked_add(usize::from(previous.is_some()) * 2))
            .ok_or(diagnostic::Error::Allocation)?;
        previous = Some(retained.reason.as_ref());
    }
    let mut joined = String::new();
    joined
        .try_reserve_exact(bytes)
        .map_err(|_| diagnostic::Error::Allocation)?;
    previous = None;
    for retained in evidence {
        if previous == Some(retained.reason.as_ref()) {
            continue;
        }
        if previous.is_some() {
            joined.push_str("; ");
        }
        joined.push_str(&retained.reason);
        previous = Some(retained.reason.as_ref());
    }
    Ok(joined.into_boxed_str())
}

/// Why an item whose signature names a type no facade declares can't be
/// used.
const UNDECLARED: &str = "its signature names a type that isn't supported yet";

/// The label at an unavailable item's definition.
const DEFINED: &str = "defined here";

struct UnavailableEvidence<'a> {
    reason: Box<str>,
    /// Where the path is made public.
    source: &'a rawr_import_vocabulary::api::model::Span,
    /// Where the item is defined, or where it was excluded.
    declaration: &'a rawr_import_vocabulary::api::model::Span,
    /// The label at `declaration`.
    declared: &'static str,
}

fn unavailable_evidence<'contract>(
    outcome: rawr_import_model::classify::Outcome<'contract>,
) -> Option<UnavailableEvidence<'contract>> {
    use rawr_import_vocabulary::classify::representability::Representability as R;

    let evidence = match outcome.representability() {
        R::Excluded(reason) => UnavailableEvidence {
            reason: reason.reason().into(),
            source: reason.source_span(),
            declaration: reason.policy_span(),
            declared: "excluded here",
        },
        R::Rejected(reason) => UnavailableEvidence {
            reason: reason.describe().into(),
            source: reason.span(),
            declaration: reason.span(),
            declared: DEFINED,
        },
        R::Value(_) => UnavailableEvidence {
            reason: "it is a type alias, which isn't supported as a path yet".into(),
            source: outcome.origin()?.source(),
            declaration: outcome.origin()?.declaration(),
            declared: DEFINED,
        },
        R::FunctionItem(plan) if callable_generic(plan) => return None,
        R::FunctionItem(_) => UnavailableEvidence {
            reason: "it is a generic function with a const or closure parameter".into(),
            source: outcome.origin()?.source(),
            declaration: outcome.origin()?.declaration(),
            declared: DEFINED,
        },
        R::Invocation(plan)
            if !writes_declared(plan.signature(), plan.call(), plan.crossings()) =>
        {
            UnavailableEvidence {
                reason: representability::reject::Kind::CallableProtocol
                    .describe()
                    .into(),
                source: outcome.origin()?.source(),
                declaration: outcome.origin()?.declaration(),
                declared: DEFINED,
            }
        }
        R::Invocation(_) => return None,
        R::Struct(plan) if plan.declaration_only() => UnavailableEvidence {
            reason: "it is a generic struct, which can't be constructed yet".into(),
            source: outcome.origin()?.source(),
            declaration: outcome.origin()?.declaration(),
            declared: DEFINED,
        },
        R::Enum(plan) if plan.declaration_only() => UnavailableEvidence {
            reason: "it is a generic enum, which can't be constructed yet".into(),
            source: outcome.origin()?.source(),
            declaration: outcome.origin()?.declaration(),
            declared: DEFINED,
        },
        R::Struct(_) | R::Enum(_) | R::Function(_) | R::Method(_) | R::Constant(_) => return None,
    };
    Some(evidence)
}

/// The place of `span`, the program's own file for a span in rawr's copy of
/// the program's crate under `project`, as rustc names the program's code.
fn external_position(
    span: &rawr_import_vocabulary::api::model::Span,
    project: &std::path::Path,
) -> Result<diagnostic::ExternalPosition, diagnostic::Error> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(position) = copied::program(span, project) {
        return position;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = project;
    let bytes = span.byte_range();
    let (start, end) = span.positions();
    diagnostic::ExternalPosition::checked(span.file(), bytes.start, bytes.end, start, end)
}

#[derive(Clone, Copy)]
enum ImportedNamespace {
    Type,
    Value,
    Either,
}

impl ImportedNamespace {
    fn accepts(self, representability: &Representability) -> bool {
        match self {
            Self::Type => matches!(
                representability,
                Representability::Value(_)
                    | Representability::Struct(_)
                    | Representability::Enum(_)
            ),
            Self::Value => matches!(
                representability,
                Representability::Function(_)
                    | Representability::Method(_)
                    | Representability::Constant(_)
                    | Representability::FunctionItem(_)
            ),
            Self::Either => true,
        }
    }
}

/// Under `RAWR_VERBOSE=1`, one line on stderr naming what a pass of the
/// check, `pass`, missed and the next round demands.
fn said_misses<'m>(pass: &str, misses: impl Iterator<Item = &'m (String, bool, bool)>) {
    if std::env::var_os("RAWR_VERBOSE").is_none_or(|verbose| verbose != "1") {
        return;
    }
    let paths = misses.map(|(path, ..)| path.as_str()).collect::<Vec<_>>();
    if !paths.is_empty() {
        eprintln!("rawr-import: the {pass} pass missed {}", paths.join(", "));
    }
}

/// A Rust path that resolution missed.
enum Miss {
    /// The path may resolve once demanded, and whether it lies below a
    /// wholesale crate re-export (`pub use other_crate;`), which
    /// extraction names without walking. A path below a dependency extracted
    /// from demand may resolve once demanded too; the caller
    /// knows which those are. The last flag marks a member of a type.
    Demand(String, bool, bool),
    /// The dependency's name index has no such path: a Rust-style
    /// unresolved import, never retried.
    Unresolved(unresolved::Import),
}

fn rust_miss(
    contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
    error: &rawr_resolve::Error,
) -> Option<Miss> {
    use rawr_import_vocabulary::api::ledger::Lookup;
    use rawr_resolve::Error as R;
    let path = match error {
        R::UnknownImport { path, .. } => path.to_string(),
        // One `use`'s members: the first's miss, asked for before the rest.
        R::UnknownImports { imports } => return rust_miss(contract, &imports[0]),
        R::UnknownType { name, .. } => name.to_string(),
        R::UnknownMember { owner, member, .. } | R::NoItem { owner, member, .. } => {
            format!("{owner}::{member}")
        }
        R::NotInModule { module, item, .. } => format!("{module}::{item}"),
        R::MacroExpansionRequired { .. } => return macro_miss(error),
        // A crate's type the program never names, as the `Bytes` of
        // `response.bytes().await?`, arrives without its impl tables: its
        // `Debug` is there once the type is demanded. A type of no crate's
        // index is no miss: its trait is missing (E0277).
        R::MissingCapability { owner, .. } => {
            let path = owner.split('<').next().unwrap_or(owner);
            // A type of a crate's own table under its segment is demanded
            // through a selected root that reaches it (D1211.1).
            let path = contract.demand_path(path);
            let path = path.as_ref();
            let crates = path.contains("::")
                && matches!(
                    contract.rust_lookup(path),
                    Some(Lookup::Present | Lookup::ThroughCrate)
                );
            return crates.then(|| {
                let through_alias = contract.reaches_through_crate_alias(path);
                Miss::Demand(path.to_owned(), through_alias, false)
            });
        }
        _ => return None,
    };
    // A path into a crate's own table under its segment is demanded through
    // a selected root that reaches it (D1211.1).
    let path = contract.demand_path(&path).into_owned();
    // A member of a type not known yet, as a second pass past a miss may
    // ask for (`_::Image`), names no crate path to demand, and neither does
    // a member of a type no path names (`&[u8]::deref_mut`, `<f32 as
    // Num>::FromStrRadixErr`): no demand gives it, so it is refused at once.
    if !path.contains("::")
        || path.split("::").any(|segment| segment == "_")
        || !path.starts_with(|first: char| first.is_alphanumeric() || first == '_')
    {
        return None;
    }
    let through_alias = contract.reaches_through_crate_alias(&path);
    // A member missing from a resolved owner may be one a trait the type
    // implements provides. A demanded type brings its own impl tables, and
    // demanding `Type::member` brings the member of each trait it
    // implements. Demanded once, a member still missing is a real miss.
    if matches!(error, R::UnknownMember { .. } | R::NoItem { .. }) {
        return Some(Miss::Demand(path, through_alias, true));
    }
    match contract.rust_lookup(&path) {
        Some(missing @ Lookup::Missing { .. }) => {
            unresolved::Import::from_lookup(path, missing).map(Miss::Unresolved)
        }
        Some(Lookup::ThroughCrate) => Some(Miss::Demand(path, true, false)),
        _ => Some(Miss::Demand(path, through_alias, false)),
    }
}

/// The demand a crate macro's call that `error` asks rustc to expand
/// makes first. A macro an expansion names through its crate's hidden
/// segment (`$crate::support::format_args!`) is named by no source, so no
/// seed demanded it: the facade may hold it once it is demanded, as a
/// re-export of std's macro or a `macro_rules!`, and only a path still
/// empty after that is rustc's to expand. A path the source writes was
/// demanded with the source's, so it asks for nothing more.
fn macro_miss(error: &rawr_resolve::Error) -> Option<Miss> {
    let rawr_resolve::Error::MacroExpansionRequired { path, .. } = error else {
        return None;
    };
    rawr_runtime::host::path::is_hidden(path).then(|| Miss::Demand(path.to_string(), true, false))
}

/// A member `error` misses on a crate's type, demanded as well where each
/// other crate's table names the type's crate: a trait of that crate may
/// give the member by an impl for the type, and only that crate's table
/// reaches the trait (#1450). Each path runs through a hidden crate segment.
fn hidden_member_misses(
    contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
    error: &rawr_resolve::Error,
) -> Vec<(String, bool, bool)> {
    let rawr_resolve::Error::UnknownMember { owner, member, .. } = error else {
        return Vec::new();
    };
    contract
        .hidden_owner_paths(owner)
        .into_iter()
        .map(|owner| (format!("{owner}::{member}"), true, true))
        .collect()
}

fn diagnostic_path(error: &rawr_resolve::Error) -> Option<(String, ImportedNamespace)> {
    use rawr_resolve::Error as R;
    match error {
        R::InvalidTypeArguments { ty, .. } => Some((ty.to_string(), ImportedNamespace::Type)),
        R::UnknownMember { owner, .. }
        | R::NoField { owner, .. }
        | R::NoItem { owner, .. }
        | R::InvalidConstruction { owner, .. }
        | R::MissingCapability { owner, .. }
        | R::InvalidMatch { owner, .. } => Some((owner.to_string(), ImportedNamespace::Type)),
        R::InvalidHostOperation { item, .. } | R::ImportedApplicationRequired { item, .. } => {
            Some((item.to_string(), ImportedNamespace::Either))
        }
        // A module's path called as a function, as iced's `combo_box`: the
        // function beside it says why rawr can't call it.
        R::UnknownImport { path, .. } => Some((path.to_string(), ImportedNamespace::Either)),
        // One `use`'s members: the first's, which is asked for first.
        R::UnknownImports { imports } => diagnostic_path(&imports[0]),
        R::NotInModule { module, item, .. } => {
            Some((format!("{module}::{item}"), ImportedNamespace::Either))
        }
        R::ArgumentCount { name, .. } => Some((name.to_string(), ImportedNamespace::Value)),
        // A crate method that took the moved value as its `self`.
        R::MovedValue {
            cause: Some(cause), ..
        } if cause.receiver.is_some() => cause
            .receiver
            .as_ref()
            .map(|method| (method.to_string(), ImportedNamespace::Value)),
        R::InvalidMethodCall { owner, method, .. }
        | R::InvalidMethodSignature { owner, method, .. } => Some((
            rawr_resolve::Qualified(owner, method).to_string(),
            ImportedNamespace::Value,
        )),
        R::TypeMismatch {
            expected, actual, ..
        }
        | R::OpaqueMismatch {
            expected, actual, ..
        } => Some((
            if actual.contains("::") {
                actual.to_string()
            } else {
                expected.to_string()
            },
            ImportedNamespace::Type,
        )),
        R::ArgumentMismatch(mismatch) => Some((
            if mismatch.actual.contains("::") {
                mismatch.actual.to_string()
            } else {
                mismatch.expected.to_string()
            },
            ImportedNamespace::Type,
        )),
        R::LetMismatch(mismatch) => Some((
            if mismatch.actual.contains("::") {
                mismatch.actual.to_string()
            } else {
                mismatch.expected.to_string()
            },
            ImportedNamespace::Type,
        )),
        R::DuplicateItem { .. }
        | R::DuplicateImport { .. }
        | R::Redefined { .. }
        | R::PrivateItem { .. }
        | R::UnknownType { .. }
        | R::UnknownFunction { .. }
        | R::UnknownVariable { .. }
        | R::UnknownMacro { .. }
        | R::WrongKind { .. }
        | R::UnknownField { .. }
        | R::Unimplemented { .. }
        | R::UnsharedStatic { .. }
        | R::IfWithoutElse { .. }
        | R::ReturnWithoutValue { .. }
        | R::MovedValue { .. }
        | R::BorrowConflict { .. }
        | R::Outlives(_)
        | R::TailTemporary(_)
        | R::ImmutableBorrow { .. }
        | R::InvalidImport { .. }
        | R::LoweringUnavailable { .. }
        | R::InvalidDerive { .. }
        | R::ExpansionRequired { .. }
        | R::MacroExpansionRequired { .. }
        | R::DuplicateMember { .. }
        | R::ImmutableBinding { .. }
        | R::InvalidImplOwner { .. }
        | R::DuplicateMethod { .. }
        | R::UnusedValue { .. }
        | R::SelfOutsideImpl { .. }
        | R::ImmutableReceiver { .. }
        | R::NonExhaustive { .. }
        | R::Refutable { .. }
        | R::PatternFields { .. }
        | R::UnboundAlternative { .. }
        | R::ArrayPatternLength { .. }
        | R::PatternMismatch { .. }
        | R::SlicePattern { .. }
        | R::RepeatedRest { .. }
        | R::UnsupportedNominalSyntax { .. }
        | R::Syntax { .. }
        | R::Macro { .. }
        | R::UnlabeledJumpInWhileCondition { .. }
        | R::AsyncMain { .. }
        | R::Unboxed { .. }
        | R::UnscopedWrite { .. }
        | R::UnscopedMethod { .. }
        | R::InvalidAssignee { .. }
        | R::StdPath { .. }
        | R::UnknownTrait { .. }
        | R::NotYet { .. }
        | R::NativePrivateField { .. }
        | R::TypeAnnotationsNeeded { .. }
        | R::CannotCompare { .. }
        | R::BinaryOperation { .. }
        | R::ArgumentSignature { .. }
        | R::MemberKind { .. }
        | R::OverflowingLiteral { .. }
        | R::KnownPanic { .. }
        | R::Uninitialized { .. }
        | R::LocalTypeNeeded { .. } => None,
    }
}

/// The crate items `resolution` names that the importer saw, whose
/// outcomes say why the check can't take them.
fn resolution_outcomes<'contract>(
    resolution: &rawr_resolve::Error,
    paths: &'contract ImportedPaths<'contract>,
) -> Result<Vec<rawr_import_model::classify::Outcome<'contract>>, diagnostic::Error> {
    let mut outcomes = match diagnostic_path(resolution) {
        Some((path, namespace)) => diagnostic_outcomes(paths, &path, namespace)?,
        None => Vec::new(),
    };
    // A member the importer saw and couldn't bind: its own outcome says why.
    if let rawr_resolve::Error::UnknownMember { owner, member, .. } = resolution {
        let retained = paths.outcomes(&format!("{owner}::{member}"));
        outcomes
            .try_reserve(retained.len())
            .map_err(|_| diagnostic::Error::Allocation)?;
        outcomes.extend(retained);
    }
    Ok(outcomes)
}

/// Whether asking for `miss` can't give a lowering that still misses it
/// anything new: no path to it can be asked for (`rust_miss`), as a bare
/// `Mat4` a crate module names by its own dependency, or its own path
/// already has outcomes. A crate-source binding that misses one binds
/// nothing (D1120.4). A crate macro's call is expanded, never refused.
fn refuses(
    contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
    miss: &rawr_resolve::Error,
    paths: &ImportedPaths<'_>,
) -> bool {
    use rawr_resolve::Error as R;
    let path = match miss {
        R::MacroExpansionRequired { .. } => return false,
        R::UnknownImports { imports } => {
            return imports
                .first()
                .is_some_and(|first| refuses(contract, first, paths));
        }
        R::UnknownMember { owner, member, .. } | R::NoItem { owner, member, .. } => {
            format!("{owner}::{member}")
        }
        R::NotInModule { module, item, .. } => format!("{module}::{item}"),
        R::UnknownImport { path, .. } => path.to_string(),
        R::UnknownType { name, .. } => name.to_string(),
        _ => return false,
    };
    // A member of a trait the string's method call names is its impl's for
    // `str` or `&str` (`surface::text`): the trait's own declaration of it
    // doesn't answer the call, so its impls are asked for, as
    // unicode_segmentation's `graphemes` on a `String`.
    let text_member = match miss {
        R::UnknownMember { owner, member, .. } => {
            paths.outcomes(owner).any(|outcome| {
                matches!(
                    outcome.representability(),
                    Representability::Rejected(reason)
                        if reason.kind() == representability::reject::Kind::Trait
                )
            }) && paths
                .outcomes(&rawr_import_vocabulary::surface::text::path(owner, member))
                .next()
                .is_none()
        }
        _ => false,
    };
    !matches!(rust_miss(contract, miss), Some(Miss::Demand(..)))
        || (paths.outcomes(&path).next().is_some() && !text_member)
}

fn imported_lowering_report(
    evidence: &rawr_resolve::LoweringEvidence,
    error: &rawr_resolve::compile::Error,
    sources: &[diagnostic::Source],
    paths: &ImportedPaths<'_>,
    project: &std::path::Path,
) -> Result<Option<diagnostic::Report>, diagnostic::Error> {
    let rawr_resolve::compile::Kind::Resolution(resolution) = error.kind() else {
        return Ok(None);
    };
    let outcomes = resolution_outcomes(resolution, paths)?;
    if outcomes.is_empty() {
        return Ok(None);
    }
    let report = match evidence {
        rawr_resolve::LoweringEvidence::Original(source) => {
            let source = sources
                .get(source.index())
                .ok_or(diagnostic::Error::EmptySourceIdentity)?;
            error.report(source.clone())?
        }
        rawr_resolve::LoweringEvidence::Generated { source, span } => {
            let source = sources
                .get(source.index())
                .ok_or(diagnostic::Error::EmptySourceIdentity)?;
            error.report_at(source.clone(), *span)?
        }
        rawr_resolve::LoweringEvidence::Unmapped(_) => return Ok(None),
    };
    if let rawr_resolve::Error::MovedValue {
        name,
        cause: Some(cause),
        ..
    } = resolution
        && let Some(method) = &cause.receiver
    {
        return moved_by_receiver(report, &outcomes, method, name, project);
    }
    augment_external(report, outcomes, paths, project)
}

fn augment_external(
    report: diagnostic::Report,
    outcomes: Vec<rawr_import_model::classify::Outcome<'_>>,
    paths: &ImportedPaths<'_>,
    project: &std::path::Path,
) -> Result<Option<diagnostic::Report>, diagnostic::Error> {
    let mut spans = Vec::new();
    let span_capacity = outcomes
        .len()
        .checked_mul(2)
        .ok_or(diagnostic::Error::Allocation)?;
    spans
        .try_reserve_exact(span_capacity)
        .map_err(|_| diagnostic::Error::Allocation)?;
    let mut reasons = Vec::new();
    for outcome in outcomes {
        // Where the item is defined, and the path that makes it public
        // when that is elsewhere, as a `pub use` is: the first of a span's
        // labels is kept.
        if let Some(origin) = outcome.origin() {
            spans.push((
                origin.declaration(),
                0,
                format!("`{}` is defined here", outcome.name()),
            ));
            spans.push((
                origin.source(),
                1,
                format!("`{}` is exported here", outcome.name()),
            ));
        }
        if let Some(reason) = refusal(outcome, paths) {
            reasons.push(format!("`{}` can't be used yet: {reason}", outcome.name()));
        }
    }
    spans.sort_unstable();
    spans.dedup_by(|later, earlier| later.0 == earlier.0);
    reasons.sort_unstable();
    reasons.dedup();
    if spans.is_empty() && reasons.is_empty() {
        return Ok(None);
    }
    let mut builder = rebuilt(&report)?;
    for reason in reasons {
        builder = builder.note(reason);
    }
    builder.reserve_external_labels(spans.len())?;
    for (span, _, label) in spans {
        builder = builder.secondary_external(external_position(span, project)?, Some(label.into()));
    }
    Ok(Some(builder.finish()))
}

/// `report`, a moved local's E0382, with rustc's note at the `self` of the
/// crate method `method` whose call moved it, where the crate's source has
/// it, from the method's outcome in `outcomes`.
fn moved_by_receiver(
    report: diagnostic::Report,
    outcomes: &[rawr_import_model::classify::Outcome<'_>],
    method: &str,
    moved: &str,
    project: &std::path::Path,
) -> Result<Option<diagnostic::Report>, diagnostic::Error> {
    let Some(origin) = outcomes
        .iter()
        .find_map(rawr_import_model::classify::Outcome::origin)
    else {
        return Ok(None);
    };
    let declaration = external_position(origin.declaration(), project)?;
    let Some(note) = moved_self::note(method, moved, &declaration) else {
        return Ok(None);
    };
    Ok(Some(rebuilt(&report)?.section(note)?.finish()))
}

/// A builder holding all of `report`, which a caller adds to.
fn rebuilt(report: &diagnostic::Report) -> Result<diagnostic::Builder, diagnostic::Error> {
    let mut builder = diagnostic::Report::error(report.code(), report.message());
    for source in report.sources() {
        builder = builder.source(source.clone());
    }
    for label in report.labels() {
        let message = label.message().map(ImmutableString::from);
        builder = match label.kind() {
            diagnostic::LabelKind::Primary => {
                builder.primary(label.source().clone(), label.span(), message)?
            }
            diagnostic::LabelKind::Secondary => {
                builder.secondary(label.source().clone(), label.span(), message)?
            }
        };
    }
    for label in report.external_labels() {
        builder = builder.secondary_external(
            label.position().clone(),
            label.message().map(ImmutableString::from),
        );
    }
    if let Some(help) = report.help() {
        builder = builder.help(help);
    }
    for note in report.notes() {
        builder = builder.note(note);
    }
    for section in report.sections() {
        builder = builder.section(section.clone())?;
    }
    for suggestion in report.suggestions() {
        builder = builder.suggestion(suggestion.clone());
    }
    Ok(builder)
}

fn diagnostic_outcomes<'contract>(
    paths: &'contract ImportedPaths<'contract>,
    path: &str,
    namespace: ImportedNamespace,
) -> Result<Vec<rawr_import_model::classify::Outcome<'contract>>, diagnostic::Error> {
    let retained = paths.outcomes(path);
    let mut outcomes = Vec::new();
    outcomes
        .try_reserve_exact(retained.len())
        .map_err(|_| diagnostic::Error::Allocation)?;
    outcomes.extend(retained.filter(|outcome| namespace.accepts(outcome.representability())));
    Ok(outcomes)
}

/// Each path a program may name in a contract's crates, sorted, with the
/// outcome it reads at the same place.
struct ImportedPaths<'contract> {
    /// The paths, which the check's [`Kept`] keeps for the next check
    /// against the same contract.
    paths: std::sync::Arc<[Box<str>]>,
    outcomes: Vec<rawr_import_model::classify::Outcome<'contract>>,
    /// The crate types its outcomes declare, once asked ([`Self::declared`]).
    declared: std::cell::OnceCell<std::collections::BTreeSet<rawr_identity::Definition>>,
}

/// A contract's path index as a check's [`Kept`] keeps it for the next
/// check against the same contract: the sorted paths, where the walk of
/// the contract reaches each path's outcome, and what building the paths
/// charged the check's allocation, which each check that shares them
/// charges again.
pub(super) struct KeptPaths {
    contract: rawr_import_model::contract::fingerprint::Fingerprint,
    paths: std::sync::Arc<[Box<str>]>,
    walked: Box<[usize]>,
    charged: (usize, usize),
}

impl KeptPaths {
    /// Whether these are the paths of the contract `fingerprint` names.
    pub(super) fn of(
        &self,
        fingerprint: rawr_import_model::contract::fingerprint::Fingerprint,
    ) -> bool {
        self.contract == fingerprint
    }
}

impl<'contract> ImportedPaths<'contract> {
    fn outcomes(
        &self,
        path: &str,
    ) -> impl ExactSizeIterator<Item = rawr_import_model::classify::Outcome<'contract>> + '_ {
        let start = self.paths.partition_point(|entry| entry.as_ref() < path);
        let end = self.paths.partition_point(|entry| entry.as_ref() <= path);
        self.outcomes[start..end].iter().copied()
    }

    /// The crate types a facade's items can name, as the facade build reads
    /// them: each struct and enum outcome's definition, in its own facade or
    /// in the one it resolves the type through.
    /// Made once for the index, where each refusal's reason made it again.
    fn declared(&self) -> &std::collections::BTreeSet<rawr_identity::Definition> {
        self.declared.get_or_init(|| {
            self.outcomes
                .iter()
                .filter(|outcome| outcome.variant().is_none())
                .filter(|outcome| {
                    matches!(
                        outcome.representability(),
                        Representability::Struct(_) | Representability::Enum(_)
                    ) && undeclared(**outcome).is_none()
                })
                .filter_map(|outcome| outcome.identity().definition())
                .collect()
        })
    }
}

/// The path index of `contract`. The one `kept` keeps for the same
/// contract is shared, its paths charged again and their outcomes found by
/// walking the contract without spelling a path; any other is built, and
/// kept. A check's rounds against one API spelled and sorted every path of
/// its contract again, each round (#2904).
fn imported_paths<'contract>(
    contract: &'contract rawr_import_model::Contract<rawr_import_model::Classified>,
    allocation: &mut rawr_import_model::contract::Allocation,
    kept: Option<&mut Kept>,
) -> Result<ImportedPaths<'contract>, Error> {
    let homes = rawr_import_model::surface::facade::Homes::new(contract.raw_graph());
    if let Some(held) = kept
        .as_deref()
        .and_then(|kept| kept.paths(contract.fingerprint()))
    {
        let mut walked = Vec::new();
        walked
            .try_reserve_exact(held.walked.len())
            .map_err(|_| Error::Allocation)?;
        walk_paths(contract, &homes, None, &mut |_, outcome| {
            walked.push(outcome);
            Ok(())
        })?;
        if walked.len() == held.walked.len() {
            allocation.retain(held.charged.0, held.charged.1)?;
            return Ok(ImportedPaths {
                paths: std::sync::Arc::clone(&held.paths),
                outcomes: held.walked.iter().map(|&at| walked[at]).collect(),
                declared: std::cell::OnceCell::new(),
            });
        }
    }
    let (items, bytes) = allocation.retained_usage();
    // Each moved impl's segment, read once whatever paths read its type.
    let mut counted = std::collections::HashSet::new();
    let mut capacity = contract.outcomes().len();
    for outcome in contract.outcomes() {
        // Each item of a trait impl another crate writes, again at its
        // segment of that crate's table (D1209.2).
        if let Some(extends) = outcome.identity().definition() {
            for implementation in outcome.implementations() {
                if implementation
                    .writer()
                    .is_some_and(|writer| homes.get(writer).is_some())
                    && counted.insert(rawr_import_model::surface::facade::segment(
                        implementation.identity().as_bytes(),
                        extends.as_bytes(),
                        implementation.role(),
                    ))
                {
                    capacity = capacity
                        .checked_add(implementation.associated().len())
                        .ok_or(Error::Allocation)?;
                }
            }
        }
        // Each associated item, and each member of the opaque type a
        // trait's method over its `Self` gives (`surface::opaque`).
        let associated = outcome
            .implementations()
            .flat_map(rawr_import_model::classify::ImplementationOutcome::associated)
            .map(|associated| {
                associated
                    .implementations()
                    .map(rawr_import_model::classify::ImplementationOutcome::associated)
                    .map(|members| members.len())
                    .try_fold(1_usize, usize::checked_add)
            })
            .try_fold(0_usize, |count, items| count.checked_add(items?))
            .ok_or(Error::Allocation)?;
        capacity = capacity.checked_add(associated).ok_or(Error::Allocation)?;
    }
    allocation.retain_checked(
        Some(capacity),
        capacity.checked_mul(std::mem::size_of::<(
            Box<str>,
            rawr_import_model::classify::Outcome<'_>,
            usize,
        )>()),
    )?;
    let mut entries = Vec::new();
    entries
        .try_reserve_exact(capacity)
        .map_err(|_| Error::Allocation)?;
    walk_paths(contract, &homes, Some(allocation), &mut |path, outcome| {
        let at = entries.len();
        entries.push((path.unwrap_or_default(), outcome, at));
        Ok(())
    })?;
    assert_eq!(
        entries.len(),
        capacity,
        "the path index holds each item and each associated item once"
    );
    entries.sort_unstable_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.identity().cmp(&right.1.identity()))
    });
    let (all_items, all_bytes) = allocation.retained_usage();
    let mut paths = Vec::with_capacity(entries.len());
    let mut outcomes = Vec::with_capacity(entries.len());
    let mut walked = Vec::with_capacity(entries.len());
    for (path, outcome, at) in entries {
        paths.push(path);
        outcomes.push(outcome);
        walked.push(at);
    }
    let paths = std::sync::Arc::<[Box<str>]>::from(paths);
    if let Some(kept) = kept {
        kept.keep_paths(KeptPaths {
            contract: contract.fingerprint(),
            paths: std::sync::Arc::clone(&paths),
            walked: walked.into_boxed_slice(),
            charged: (all_items - items, all_bytes - bytes),
        });
    }
    Ok(ImportedPaths {
        paths,
        outcomes,
        declared: std::cell::OnceCell::new(),
    })
}

/// Give `push` each path of `contract`'s index with its outcome, in the
/// order of the contract's outcomes. With `allocation`, each path is
/// spelled and charged to it; without, none is spelled, and `push` gets no
/// path, only the outcome at its place in the walk.
fn walk_paths<'contract>(
    contract: &'contract rawr_import_model::Contract<rawr_import_model::Classified>,
    homes: &rawr_import_model::surface::facade::Homes<'_>,
    mut allocation: Option<&mut rawr_import_model::contract::Allocation>,
    push: &mut dyn FnMut(
        Option<Box<str>>,
        rawr_import_model::classify::Outcome<'contract>,
    ) -> Result<(), Error>,
) -> Result<(), Error> {
    /// Give `push` `outcome` and, with `allocation`, the path `spell`
    /// spells, charged to it.
    fn emit<'contract>(
        allocation: Option<&mut rawr_import_model::contract::Allocation>,
        push: &mut dyn FnMut(
            Option<Box<str>>,
            rawr_import_model::classify::Outcome<'contract>,
        ) -> Result<(), Error>,
        outcome: rawr_import_model::classify::Outcome<'contract>,
        spell: impl FnOnce() -> Result<String, Error>,
    ) -> Result<(), Error> {
        let path = match allocation {
            Some(allocation) => {
                let path = spell()?;
                allocation.retain(1, path.len())?;
                Some(path.into_boxed_str())
            }
            None => None,
        };
        push(path, outcome)
    }
    let spelled = allocation.is_some();
    let mut held_segments = std::collections::HashSet::new();
    for outcome in contract.outcomes() {
        let path = match allocation.as_deref_mut() {
            Some(allocation) => import_path(outcome.export(), allocation)?,
            None => String::new(),
        };
        // A function's members are those of the opaque type it gives.
        let owner = if spelled
            && matches!(
                outcome.representability(),
                Representability::Function(_)
                    | Representability::FunctionItem(_)
                    | Representability::Invocation(_)
            ) {
            rawr_import_vocabulary::surface::opaque::path(&path, 0)
        } else {
            path.clone()
        };
        let definition = outcome.identity().definition();
        // The names of the type's associated items so far, by which an
        // opaque type a method gives is apart from its namesakes'.
        let mut seen = std::collections::HashMap::<&str, usize>::new();
        for (implementation, associated) in outcome.implementations().flat_map(|implementation| {
            implementation
                .associated()
                .map(move |associated| (implementation.identity(), associated))
        }) {
            let count = seen.entry(associated.name()).or_default();
            let sibling = *count;
            *count += 1;
            // A trait's method over its `Self` is reached beside the trait
            // (`surface::member`).
            if definition.is_some_and(|definition| {
                rawr_import_vocabulary::surface::member::is_members(implementation, &definition)
            }) {
                let associated_path = if spelled {
                    rawr_import_vocabulary::surface::member::path(&path, associated.name())
                } else {
                    String::new()
                };
                let owner = if spelled {
                    rawr_import_vocabulary::surface::opaque::path(&associated_path, 0)
                } else {
                    String::new()
                };
                for member in associated
                    .implementations()
                    .flat_map(rawr_import_model::classify::ImplementationOutcome::associated)
                {
                    emit(allocation.as_deref_mut(), push, member, || {
                        Ok(format!("{owner}::{}", member.name()))
                    })?;
                }
                emit(allocation.as_deref_mut(), push, associated, || {
                    Ok(associated_path)
                })?;
                continue;
            }
            // A method of a trait's impl for `&str` is reached beside the
            // trait (`surface::text`).
            if rawr_import_vocabulary::surface::text::is_member(associated.representability()) {
                emit(allocation.as_deref_mut(), push, associated, || {
                    Ok(rawr_import_vocabulary::surface::text::path(
                        &path,
                        associated.name(),
                    ))
                })?;
                continue;
            }
            // A member of a trait's impl for a number, `bool` or `char`,
            // and a trait's method on its object, are reached beside the
            // trait (`surface::scalar`, `surface::object`).
            let beside = rawr_import_vocabulary::surface::scalar::of(associated.representability())
                .map(|scalar| {
                    rawr_import_vocabulary::surface::scalar::path(&path, scalar, associated.name())
                })
                .or_else(|| {
                    rawr_import_vocabulary::surface::object::of(associated.representability()).then(
                        || rawr_import_vocabulary::surface::object::path(&path, associated.name()),
                    )
                })
                .or_else(|| {
                    rawr_import_vocabulary::surface::slice::is_member(associated.representability())
                        .then(|| {
                            rawr_import_vocabulary::surface::slice::path(&path, associated.name())
                        })
                });
            if let Some(associated_path) = beside {
                emit(allocation.as_deref_mut(), push, associated, || {
                    Ok(associated_path)
                })?;
                continue;
            }
            // The members of the opaque type an inherent method gives,
            // declared in its owner's module (`opaque_types`), each impl's
            // apart (`opaque::inherent_owner`).
            let opaque = if spelled {
                rawr_import_vocabulary::surface::opaque::path(
                    &rawr_import_vocabulary::surface::opaque::inherent_owner(
                        &owner,
                        associated.name(),
                        sibling,
                    ),
                    0,
                )
            } else {
                String::new()
            };
            for member in associated
                .implementations()
                .flat_map(rawr_import_model::classify::ImplementationOutcome::associated)
            {
                emit(allocation.as_deref_mut(), push, member, || {
                    Ok(format!("{opaque}::{}", member.name()))
                })?;
            }
            emit(allocation.as_deref_mut(), push, associated, || {
                let bytes = owner
                    .len()
                    .checked_add(2)
                    .and_then(|bytes| bytes.checked_add(associated.name().len()))
                    .ok_or(Error::Allocation)?;
                let mut associated_path = String::new();
                associated_path
                    .try_reserve_exact(bytes)
                    .map_err(|_| Error::Allocation)?;
                associated_path.push_str(&owner);
                associated_path.push_str("::");
                associated_path.push_str(associated.name());
                Ok(associated_path)
            })?;
        }
        // A trait impl another crate writes for the type is also read at
        // its segment of that crate's table, where its items are held
        // (D1209.2).
        if let Some(extends) = definition {
            for implementation in outcome.implementations() {
                let Some(writer) = implementation.writer() else {
                    continue;
                };
                // A sysroot crate's impl has no table (D1211.6).
                let Some(root) = homes.of(writer)? else {
                    continue;
                };
                let segment = rawr_import_model::surface::facade::segment(
                    implementation.identity().as_bytes(),
                    extends.as_bytes(),
                    implementation.role(),
                );
                if !held_segments.insert(segment.clone()) {
                    continue;
                }
                for associated in implementation.associated() {
                    emit(allocation.as_deref_mut(), push, associated, || {
                        Ok(format!("{root}::{segment}::{}", associated.name()))
                    })?;
                }
            }
        }
        emit(allocation.as_deref_mut(), push, outcome, || Ok(path))?;
    }
    Ok(())
}

fn import_path(
    key: &rawr_import_vocabulary::api::identity::Export,
    allocation: &mut rawr_import_model::contract::Allocation,
) -> Result<String, Error> {
    let bytes = key
        .path()
        .try_fold(key.root_alias().len(), |bytes, segment| {
            bytes.checked_add(2)?.checked_add(segment.len())
        });
    let bytes = bytes.ok_or(Error::Allocation)?;
    allocation.retain(1, bytes)?;
    let mut path = String::new();
    path.try_reserve_exact(bytes)
        .map_err(|_| Error::Allocation)?;
    path.push_str(key.root_alias());
    for segment in key.path() {
        path.push_str("::");
        path.push_str(segment);
    }
    Ok(path)
}

struct Facade<'contract> {
    root: &'contract str,
    entries: Vec<Entry<'contract>>,
    /// The traits and the modules the program names: modules, as in the
    /// facade plan.
    traits: Vec<Box<str>>,
    /// Each trait the program names with its identity, whose header fixes
    /// a type its defaults leave open (D604).
    trait_identities: Vec<(Box<str>, [u8; 32])>,
    /// The re-exported enum variants, as `pub use Alignment::Center;`: each
    /// path, its enum and the variant's name.
    variants: Vec<(Box<str>, rawr_identity::Definition, &'contract str)>,
    /// The root's `macro_rules!` macros, as in the facade plan.
    macros: Vec<&'contract rawr_import_model::surface::facade::Macro>,
    /// The root's derive macros, as in the facade plan.
    derives: Vec<&'contract str>,
    /// The methods the traits the program names give Rawr's string through
    /// their impls for `&str`, each at its path (`surface::text`).
    text_members: Vec<(String, rawr_import_model::classify::Outcome<'contract>)>,
    /// The members the traits the program names give a number, `bool` or
    /// `char` through their impls for it, their methods on their objects,
    /// and the members their blanket impls give slices, each a function at
    /// its path (`surface::scalar`, `surface::object`, `surface::slice`).
    scalar_members: Vec<(String, rawr_import_model::classify::Outcome<'contract>)>,
    /// The methods of the traits the program names that take `self` by
    /// value, each a function generic over the trait's `Self` at its path,
    /// which a program's own type that implements the trait calls
    /// (`surface::member`).
    self_members: Vec<(String, rawr_import_model::classify::Outcome<'contract>)>,
    /// The members of the opaque type each of `self_members` gives, each at
    /// its path beside that type, as iced's `Widget::explain` gives one
    /// whose `boxed` a program calls (`surface::opaque`).
    opaque_members: Vec<(String, rawr_import_model::classify::Outcome<'contract>)>,
    /// The root's re-exports of std items, as iced's `time::Duration`:
    /// each path and the std path it names (`std::time::Duration`).
    std_reexports: Vec<(Box<str>, Box<str>)>,
    /// The re-exported enum variants whose enum another root alias's facade
    /// declares: each path and the variant's path from that alias, after a
    /// leading `::` (D1207.2).
    foreign_variants: Vec<(Box<str>, Box<str>)>,
    /// The trait impls the root's crate writes for other crates' types,
    /// each held once under its own segment (D1209.2): the segment, the
    /// identity of the type it extends, and the impl.
    moved: Vec<(
        String,
        [u8; 32],
        rawr_import_model::classify::ImplementationOutcome<'contract>,
    )>,
}

impl<'contract> Facade<'contract> {
    /// The facade of `root`, which holds nothing yet.
    fn empty(root: &'contract str) -> Self {
        Self {
            root,
            entries: Vec::new(),
            traits: Vec::new(),
            trait_identities: Vec::new(),
            variants: Vec::new(),
            macros: Vec::new(),
            derives: Vec::new(),
            text_members: Vec::new(),
            scalar_members: Vec::new(),
            self_members: Vec::new(),
            opaque_members: Vec::new(),
            std_reexports: Vec::new(),
            foreign_variants: Vec::new(),
            moved: Vec::new(),
        }
    }
}

/// What every facade reads of the contract, read once for all of them
/// rather than once per facade.
struct Surface<'contract> {
    /// The identities of the opaque types the API's functions give
    /// (`api::opaque::identities`), which a facade adds its own to.
    opaque: std::collections::BTreeSet<[u8; 32]>,
    /// The graph as each facade's trait and impl headers read it.
    headers: rawr_import_model::surface::headers::Index<'contract>,
    /// The traits whose header holds the vtable of the runner's one
    /// stand-in for each (#2698).
    objects: std::collections::BTreeMap<[u8; 32], host::facade::Supertraits>,
    /// How many workers a facade's items convert on (`converted`).
    workers: usize,
    /// How every facade's items convert their types.
    types: Types,
}

impl<'contract> Surface<'contract> {
    fn new(
        contract: &'contract rawr_import_model::Contract<rawr_import_model::Classified>,
        workers: usize,
    ) -> Self {
        let objects = contract
            .outcomes()
            .filter_map(|outcome| {
                Some((
                    *outcome.identity().definition()?.as_bytes(),
                    runner::stand_in(outcome.outputs())?,
                ))
            })
            .collect();
        Self {
            opaque: rawr_import_model::api::opaque::identities(contract.raw_graph()),
            headers: rawr_import_model::surface::headers::Index::new(contract.raw_graph()),
            objects,
            workers,
            types: Types::default(),
        }
    }
}

/// How many of `entries` are a struct or an enum whose definition no
/// entry before it has: each crate type once, however many paths reach it.
fn first_types<'a, 'contract: 'a>(entries: impl Iterator<Item = &'a Entry<'contract>>) -> usize {
    let mut seen = std::collections::BTreeSet::new();
    entries
        .filter(|entry| {
            let first = seen.insert(entry.definition);
            first
                && matches!(
                    entry.outcome.representability(),
                    Representability::Struct(_) | Representability::Enum(_)
                )
        })
        .count()
}

struct Entry<'contract> {
    relative: Box<str>,
    definition: rawr_identity::Definition,
    outcome: rawr_import_model::classify::Outcome<'contract>,
}

/// How the install converts a classified type, with each case list the
/// signatures' relations name converted once for every facade it builds
/// (`cases`).
#[derive(Default)]
struct Types {
    cases: std::sync::Mutex<cases::Converted>,
}

fn relative_path(
    key: &rawr_import_vocabulary::api::identity::Export,
    allocation: &mut rawr_import_model::contract::Allocation,
) -> Result<String, Error> {
    let mut segments = key.path();
    let bytes = segments.try_fold(0_usize, |bytes, segment| {
        bytes
            .checked_add(segment.len())?
            .checked_add(if bytes == 0 { 0 } else { 2 })
    });
    let bytes = bytes.ok_or(Error::Allocation)?;
    allocation.retain(1, bytes)?;
    let mut relative = String::new();
    relative
        .try_reserve_exact(bytes)
        .map_err(|_| Error::Allocation)?;
    for (index, segment) in key.path().enumerate() {
        if index != 0 {
            relative.push_str("::");
        }
        relative.push_str(segment);
    }
    Ok(relative)
}

/// A struct's fields, and the names of its private fields no import names
/// the type of (`struct_fields`).
type Carried = (Box<[host::type_def::Field]>, Box<[ImmutableString]>);

/// Every field of the struct `plan` gives, in declared order (D1193.1):
/// its public ones as its API has them and each private one whose type an
/// import names, each with its visibility and its family; and the names
/// of the private fields whose type none names, which a program's E0616
/// names all the same. A plan with no shape record gives its public
/// fields alone.
fn struct_fields(
    plan: &representability::structure::Plan,
    types: &Types,
    declared: &std::collections::BTreeSet<rawr_identity::Definition>,
    allocation: &mut rawr_import_model::contract::Allocation,
) -> Result<Carried, Error> {
    let public = |field: &representability::structure::Field,
                  allocation: &mut rawr_import_model::contract::Allocation|
     -> Result<host::type_def::Field, Error> {
        Ok(host::type_def::Field::new(
            field.name().into(),
            types.convert(field.ty(), plan.parameters(), allocation)?,
            field.selector().try_clone()?,
        ))
    };
    let mut fields = Vec::new();
    fields
        .try_reserve_exact(plan.fields().len().max(plan.shape().len()))
        .map_err(|_| Error::Allocation)?;
    let mut withheld = Vec::new();
    for entry in plan.shape() {
        let family = runner::family(entry.family());
        if entry.public() {
            // A public field rawr can't hold is the plan's `unsupported`.
            if let Some(field) = plan
                .fields()
                .iter()
                .find(|field| field.name() == entry.name())
            {
                fields.push(
                    public(field, allocation)?
                        .with_place(host::type_def::FieldVisibility::Public, family),
                );
            }
            continue;
        }
        match entry.ty().filter(|ty| ty_ok(ty, declared)) {
            Some(ty) => {
                let selector = rawr_identity::Selector::StructField(rawr_identity::Field::new(
                    entry.index(),
                    entry.name().into(),
                ));
                allocation.retain(1, selector.retained_bytes().ok_or(Error::Allocation)?)?;
                fields.push(
                    host::type_def::Field::new(
                        entry.name().into(),
                        types.convert(ty, plan.parameters(), allocation)?,
                        selector,
                    )
                    .with_place(host::type_def::FieldVisibility::Private, family),
                );
            }
            None => {
                allocation.retain(1, entry.name().len())?;
                withheld.push(entry.name().into());
            }
        }
    }
    // A plan with no shape record, and any public field it doesn't list.
    for field in plan.fields() {
        if !plan
            .shape()
            .iter()
            .any(|entry| entry.name() == field.name())
        {
            fields.push(public(field, allocation)?);
        }
    }
    Ok((fields.into_boxed_slice(), withheld.into_boxed_slice()))
}

fn shape_usage(representability: &Representability) -> Result<(usize, usize), Error> {
    match representability {
        Representability::Struct(plan) => {
            let constructor = plan
                .constructor()
                .map_or(Some(0), rawr_identity::Selector::retained_bytes)
                .ok_or(Error::Allocation)?;
            let base = std::mem::size_of::<host::type_def::Shape>()
                .checked_add(constructor)
                .ok_or(Error::Allocation)?;
            let bytes = plan
                .fields()
                .iter()
                .try_fold(base, |bytes, field| {
                    bytes
                        .checked_add(std::mem::size_of::<host::type_def::Field>())?
                        .checked_add(field.name().len())?
                        .checked_add(field.selector().retained_bytes()?)
                })
                .ok_or(Error::Allocation)?;
            Ok((
                plan.fields()
                    .len()
                    .checked_add(1)
                    .ok_or(Error::Allocation)?,
                bytes,
            ))
        }
        Representability::Enum(plan) => {
            let (items, bytes) = plan
                .variants()
                .iter()
                .try_fold(
                    (1_usize, std::mem::size_of::<host::type_def::Shape>()),
                    |(items, bytes), variant| {
                        variant.fields().iter().try_fold(
                            (
                                items.checked_add(1)?,
                                bytes
                                    .checked_add(std::mem::size_of::<host::type_def::Variant>())?
                                    .checked_add(variant.name().len())?
                                    .checked_add(variant.selector().retained_bytes()?)?,
                            ),
                            |(items, bytes), field| {
                                Some((
                                    items.checked_add(1)?,
                                    bytes
                                        .checked_add(std::mem::size_of::<host::type_def::Field>())?
                                        .checked_add(field.name().len())?
                                        .checked_add(field.selector().retained_bytes()?)?,
                                ))
                            },
                        )
                    },
                )
                .ok_or(Error::Allocation)?;
            Ok((items, bytes))
        }
        Representability::Value(_)
        | Representability::Function(_)
        | Representability::Method(_)
        | Representability::Constant(_)
        | Representability::FunctionItem(_)
        | Representability::Invocation(_)
        | Representability::Excluded(_)
        | Representability::Rejected(_) => Ok((0, 0)),
    }
}

impl super::Compiler<'_> {
    /// This compiler's registry with `contract`'s facades installed and
    /// `applications` admitted. The registry the check `kept` installed for
    /// the same API and over the same registry of this compiler's is
    /// shared, its install charged again, and copied only to admit
    /// applications; any other is installed, and kept (#1755).
    fn installed(
        &self,
        contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
        applications: &[rawr_import_vocabulary::surface::application::Application],
        allocation: &mut rawr_import_model::contract::Allocation,
        mut kept: Option<&mut Kept>,
    ) -> Result<rawr_runtime::Shared<host::Registry>, Error> {
        let own = self.engine().host_registry().share();
        let shared = match kept
            .as_deref()
            .and_then(|kept| kept.registry(&own, contract))
        {
            Some((installed, (items, bytes))) => {
                allocation.retain(items, bytes)?;
                rawr_runtime::Shared::clone(installed)
            }
            None => {
                let (items, bytes) = allocation.retained_usage();
                let (mut registry, reports) = match kept.as_deref_mut().and_then(Kept::saved) {
                    Some(saved) => {
                        let installed = saved.installed(&own, contract, allocation)?;
                        (installed.registry, installed.reports)
                    }
                    None => {
                        let mut registry =
                            own.clone_for_import(&mut runner::account::Contract::new(allocation))?;
                        let reports = install(
                            contract,
                            &mut registry,
                            allocation,
                            converted::workers(),
                            &mut |_| {},
                        )?;
                        (registry, reports)
                    }
                };
                report(&reports);
                let Some(kept) = kept else {
                    admit_applications(&mut registry, applications)?;
                    return Ok(rawr_runtime::Shared::new(registry));
                };
                let (all_items, all_bytes) = allocation.retained_usage();
                let installed = rawr_runtime::Shared::new(registry);
                kept.keep(
                    own,
                    contract,
                    rawr_runtime::Shared::clone(&installed),
                    (all_items - items, all_bytes - bytes),
                );
                installed
            }
        };
        if applications.is_empty() {
            return Ok(shared);
        }
        let mut registry = host::Registry::clone(&shared);
        admit_applications(&mut registry, applications)?;
        Ok(rawr_runtime::Shared::new(registry))
    }
}

/// Install `contract`'s facades into `registry`, each facade's items
/// converted on at most `workers` threads, with the same result however
/// many (`converted`), each facade shown to `keep` just before it is
/// installed. Gives the lines the install reports under `RAWR_VERBOSE=1`
/// (`Reports`).
fn install(
    contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
    registry: &mut host::Registry,
    allocation: &mut rawr_import_model::contract::Allocation,
    workers: usize,
    keep: &mut dyn FnMut(&host::facade::Definition),
) -> Result<Box<[Box<str>]>, Error> {
    let retained = contract
        .outcomes()
        .filter(|outcome| {
            !matches!(
                outcome.representability(),
                Representability::Excluded(_) | Representability::Rejected(_)
            )
        })
        .count();
    // A facade for each root, whose items may all be left out (#1267). The
    // roots are counted once over the outcomes, sorted, since a pass over the
    // prior outcomes for each one is quadratic (minutes on a thousand-package
    // workspace).
    let mut roots = Vec::<&str>::new();
    // Each trait impl another crate writes for a type, by its writer
    // (D1209.2).
    let mut moved = Vec::new();
    for outcome in contract.outcomes() {
        let root = outcome.export().root_alias();
        if let Err(index) = roots.binary_search(&root) {
            roots.try_reserve(1).map_err(|_| Error::Allocation)?;
            roots.insert(index, root);
        }
    }
    let facade_count = roots.len();
    allocation.retain_checked(
        retained.checked_add(facade_count),
        retained
            .checked_mul(std::mem::size_of::<Entry<'_>>())
            .and_then(|bytes| {
                bytes.checked_add(facade_count.checked_mul(std::mem::size_of::<Facade<'_>>())?)
            }),
    )?;
    let macros = rawr_import_model::surface::facade::macros(contract.raw_graph())?;
    let derives = rawr_import_model::surface::facade::derives(contract.raw_graph())?;
    let module_reexports =
        rawr_import_model::surface::facade::module_reexports(contract.raw_graph())?;
    let mut facades = Vec::<Facade<'_>>::new();
    facades
        .try_reserve_exact(facade_count)
        .map_err(|_| Error::Allocation)?;
    for (root, rules) in &macros {
        let index = match facades.binary_search_by(|facade| facade.root.cmp(root)) {
            Ok(index) => index,
            Err(index) => {
                facades.try_reserve(1).map_err(|_| Error::Allocation)?;
                facades.insert(index, Facade::empty(root));
                index
            }
        };
        facades[index].macros.push(rules);
    }
    for rawr_import_model::surface::facade::Derive { root, path } in &derives {
        let index = match facades.binary_search_by(|facade| facade.root.cmp(root)) {
            Ok(index) => index,
            Err(index) => {
                facades.try_reserve(1).map_err(|_| Error::Allocation)?;
                facades.insert(index, Facade::empty(root));
                index
            }
        };
        facades[index].derives.push(path);
    }
    // A root alias whose crate another alias holds has a facade of its
    // re-exports alone (D1207.2).
    for reexport in &module_reexports {
        if let Err(index) = facades.binary_search_by(|facade| facade.root.cmp(&reexport.root)) {
            facades.try_reserve(1).map_err(|_| Error::Allocation)?;
            facades.insert(index, Facade::empty(&reexport.root));
        }
    }
    for outcome in contract.outcomes() {
        let named_trait = matches!(
            outcome.representability(),
            Representability::Rejected(reason)
                if reason.kind() == representability::reject::Kind::Trait
        );
        if named_trait {
            let root = outcome.export().root_alias();
            let relative = relative_path(outcome.export(), allocation)?;
            let index = match facades.binary_search_by(|facade| facade.root.cmp(root)) {
                Ok(index) => index,
                Err(index) => {
                    facades.try_reserve(1).map_err(|_| Error::Allocation)?;
                    facades.insert(index, Facade::empty(root));
                    index
                }
            };
            if let Some(definition) = outcome.identity().definition() {
                let identities = &mut facades[index].trait_identities;
                identities.try_reserve(1).map_err(|_| Error::Allocation)?;
                identities.push((relative.clone().into_boxed_str(), *definition.as_bytes()));
            }
            for associated in outcome
                .implementations()
                .flat_map(rawr_import_model::classify::ImplementationOutcome::associated)
                .filter(|associated| {
                    rawr_import_vocabulary::surface::text::is_member(associated.representability())
                })
            {
                let members = &mut facades[index].text_members;
                members.try_reserve(1).map_err(|_| Error::Allocation)?;
                members.push((
                    rawr_import_vocabulary::surface::text::path(&relative, associated.name()),
                    associated,
                ));
            }
            for associated in outcome
                .implementations()
                .flat_map(rawr_import_model::classify::ImplementationOutcome::associated)
            {
                let representability = associated.representability();
                let path = match rawr_import_vocabulary::surface::scalar::of(representability) {
                    Some(scalar) => rawr_import_vocabulary::surface::scalar::path(
                        &relative,
                        scalar,
                        associated.name(),
                    ),
                    None if rawr_import_vocabulary::surface::object::of(representability) => {
                        rawr_import_vocabulary::surface::object::path(&relative, associated.name())
                    }
                    None if rawr_import_vocabulary::surface::slice::is_member(representability) => {
                        rawr_import_vocabulary::surface::slice::path(&relative, associated.name())
                    }
                    None => continue,
                };
                let members = &mut facades[index].scalar_members;
                members.try_reserve(1).map_err(|_| Error::Allocation)?;
                members.push((path, associated));
            }
            if let Some(definition) = outcome.identity().definition() {
                for associated in outcome
                    .implementations()
                    .filter(|implementation| {
                        rawr_import_vocabulary::surface::member::is_members(
                            implementation.identity(),
                            &definition,
                        )
                    })
                    .flat_map(rawr_import_model::classify::ImplementationOutcome::associated)
                {
                    let path =
                        rawr_import_vocabulary::surface::member::path(&relative, associated.name());
                    let owner = rawr_import_vocabulary::surface::opaque::path(&path, 0);
                    for member in associated
                        .implementations()
                        .flat_map(rawr_import_model::classify::ImplementationOutcome::associated)
                    {
                        let members = &mut facades[index].opaque_members;
                        members.try_reserve(1).map_err(|_| Error::Allocation)?;
                        members.push((format!("{owner}::{}", member.name()), member));
                    }
                    let members = &mut facades[index].self_members;
                    members.try_reserve(1).map_err(|_| Error::Allocation)?;
                    members.push((path, associated));
                }
            }
            let traits = &mut facades[index].traits;
            if let Err(position) = traits.binary_search_by(|path| path.as_ref().cmp(&relative)) {
                traits.try_reserve(1).map_err(|_| Error::Allocation)?;
                traits.insert(position, relative.into_boxed_str());
            }
            continue;
        }
        let key = outcome.export();
        let root = key.root_alias();
        // A crate whose every item is left out still has its facade, with
        // nothing in it, as the facade plan has: the program's path into the
        // crate finds its module and says why the item can't be used yet
        // (#1267).
        let facade_index = match facades.binary_search_by(|facade| facade.root.cmp(root)) {
            Ok(index) => index,
            Err(index) => {
                facades.insert(index, Facade::empty(root));
                index
            }
        };
        // A module the program names (`use crate::icon;`) is a module, as
        // the facade plan has it, so an import that nothing below it uses
        // resolves, as rustc's does (#1436).
        if let Representability::Rejected(reason) = outcome.representability()
            && reason.kind() == representability::reject::Kind::Module
        {
            let relative = relative_path(key, allocation)?;
            let traits = &mut facades[facade_index].traits;
            if let Err(position) = traits.binary_search_by(|path| path.as_ref().cmp(&relative)) {
                traits.try_reserve(1).map_err(|_| Error::Allocation)?;
                traits.insert(position, relative.into_boxed_str());
            }
            continue;
        }
        if matches!(
            outcome.representability(),
            Representability::Excluded(_) | Representability::Rejected(_)
        ) {
            continue;
        }
        let definition = outcome
            .identity()
            .definition()
            .expect("a type parameter's index names a declared parameter");
        let relative = relative_path(key, allocation)?;
        if relative.is_empty() {
            return Err(Error::InvalidPath { path: root.into() });
        }
        let facade = &mut facades[facade_index];
        // A re-exported variant, as `pub use Alignment::Center;`, is its
        // enum's variant.
        if let Some(variant) = outcome.variant() {
            facade
                .variants
                .try_reserve(1)
                .map_err(|_| Error::Allocation)?;
            facade
                .variants
                .push((relative.into_boxed_str(), definition, variant));
            continue;
        }
        facade
            .entries
            .try_reserve(1)
            .map_err(|_| Error::Allocation)?;
        facade.entries.push(Entry {
            relative: relative.into_boxed_str(),
            definition,
            outcome,
        });
        // A trait impl another crate writes for the type is held in that
        // crate's facade, under its own segment (D1209.2).
        for implementation in outcome.implementations() {
            if let Some(writer) = implementation.writer() {
                moved.try_reserve(1).map_err(|_| Error::Allocation)?;
                moved.push((writer, definition, implementation));
            }
        }
    }
    // Each moved impl in the facade of the table that holds its writer,
    // once whatever paths read its type (D1209.2, D1209.5, D1211.2).
    let homes = rawr_import_model::surface::facade::Homes::new(contract.raw_graph());
    for (writer, extends, implementation) in moved {
        // A sysroot crate's impl has no table (D1211.6).
        let Some(root) = homes.of(writer)? else {
            continue;
        };
        let extends = *extends.as_bytes();
        let segment = rawr_import_model::surface::facade::segment(
            implementation.identity().as_bytes(),
            &extends,
            implementation.role(),
        );
        let index = match facades.binary_search_by(|facade| facade.root.cmp(root)) {
            Ok(index) => index,
            Err(index) => {
                facades.try_reserve(1).map_err(|_| Error::Allocation)?;
                facades.insert(index, Facade::empty(root));
                index
            }
        };
        let held = &mut facades[index].moved;
        if let Err(position) = held.binary_search_by(|(known, ..)| known.cmp(&segment)) {
            held.try_reserve(1).map_err(|_| Error::Allocation)?;
            held.insert(position, (segment, extends, implementation));
        }
    }
    // A crate's re-export of a std item is that item, so the program names
    // it by its std path (`iced::time::Duration` is `std::time::Duration`).
    for rawr_import_model::surface::facade::StdReexport {
        root,
        path: relative,
        std,
    } in rawr_import_model::surface::facade::std_reexports(contract.raw_graph())?
    {
        allocation.retain(1, relative.len() + std.len())?;
        let index = match facades.binary_search_by(|facade| facade.root.cmp(&root)) {
            Ok(index) => index,
            Err(index) => {
                let Some(root) = contract
                    .outcomes()
                    .map(|outcome| outcome.export().root_alias())
                    .find(|alias| *alias == &*root)
                else {
                    continue;
                };
                facades.try_reserve(1).map_err(|_| Error::Allocation)?;
                facades.insert(index, Facade::empty(root));
                index
            }
        };
        let reexports = &mut facades[index].std_reexports;
        reexports.try_reserve(1).map_err(|_| Error::Allocation)?;
        reexports.push((relative, std));
    }

    // A variant whose enum its own facade does not declare names it where
    // another root alias's facade does (D1207.2).
    let mut enums = std::collections::BTreeMap::new();
    for facade in &facades {
        for entry in &facade.entries {
            if matches!(entry.outcome.representability(), Representability::Enum(_)) {
                enums
                    .entry(entry.definition)
                    .or_insert((facade.root, &*entry.relative));
            }
        }
    }
    let mut foreign_variants = Vec::new();
    for (index, facade) in facades.iter().enumerate() {
        for (path, definition, variant) in &facade.variants {
            let own = facade.entries.iter().any(|entry| {
                entry.definition == *definition
                    && matches!(entry.outcome.representability(), Representability::Enum(_))
            });
            let Some((root, relative)) = enums.get(definition).filter(|_| !own) else {
                continue;
            };
            let target = format!("::{root}::{relative}::{variant}");
            allocation.retain(1, path.len() + target.len())?;
            foreign_variants.push((index, path.clone(), target.into_boxed_str()));
        }
    }
    for (index, path, target) in foreign_variants {
        facades[index].foreign_variants.push((path, target));
    }
    let shape_count = first_types(facades.iter().flat_map(|facade| &facade.entries));
    allocation.retain_checked(
        Some(shape_count),
        shape_count.checked_mul(std::mem::size_of::<(
            rawr_identity::Definition,
            rawr_runtime::Shared<host::type_def::Shape>,
        )>()),
    )?;
    let mut shapes = Vec::new();
    shapes
        .try_reserve_exact(shape_count)
        .map_err(|_| Error::Allocation)?;
    let surface = Surface::new(contract, workers);
    // A facade resolves a type it names and another facade declares through
    // the table that holds it, as in the facade plan the runner builds
    // (`facade::Resolution`). An item whose signature names a type
    // no facade declares (one the importer could not model) is unavailable
    // by itself.
    // Each declared type's parameter count, whichever table declares it:
    // another table's items name it by its identity with these (D1212.2).
    let mut parameters = std::collections::BTreeMap::new();
    let declared = facades
        .iter()
        .map(|facade| {
            let mut declared = std::collections::BTreeSet::new();
            for entry in facade
                .entries
                .iter()
                .filter(|entry| undeclared(entry.outcome).is_none())
            {
                let count = match entry.outcome.representability() {
                    Representability::Struct(plan) => plan.parameters().len(),
                    Representability::Enum(plan) => plan.parameters().len(),
                    _ => continue,
                };
                declared.insert(entry.definition);
                parameters.entry(entry.definition).or_insert(count);
            }
            let mut opaque = std::collections::BTreeSet::new();
            for (_, definition, parameters_of, _) in opaque_types(&surface.opaque, facade) {
                declared.insert(definition);
                opaque.insert(*definition.as_bytes());
                parameters.entry(definition).or_insert(parameters_of.len());
            }
            (declared, opaque)
        })
        .collect::<Vec<_>>();
    // Each facade's opaque types, a trait method's type parameter's
    // among them, which `opaque_types` finds beside the API's own: any
    // declaring facade's (D1211.6).
    let (declared, opaque): (Vec<_>, Vec<_>) = declared.into_iter().unzip();
    // A type at a path into a crate another facade holds, as a crate's
    // `pub use other::Thing;` reaches it, resolves through that facade
    // (`facade::Table::foreign`, D1207.1).
    let tables =
        facades
            .iter()
            .zip(&declared)
            .zip(&opaque)
            .map(
                |((facade, declared), opaque)| rawr_import_model::surface::facade::Table {
                    root: facade.root,
                    declared: declared
                        .iter()
                        .map(|definition| *definition.as_bytes())
                        .collect(),
                    foreign: facade
                        .entries
                        .iter()
                        .filter(|entry| declared.contains(&entry.definition))
                        .filter(|entry| {
                            homes
                                .get(homes.defining(
                                    Some(entry.definition.as_bytes()),
                                    entry.outcome.krate(),
                                ))
                                .is_some_and(|home| home != facade.root)
                        })
                        .map(|entry| *entry.definition.as_bytes())
                        .collect(),
                    // An opaque type each facade that gives it spells from its
                    // own root, as a re-exported type's method gives one at
                    // each path the type is (`opaque_types`), and a type of a
                    // crate no table holds, the sysroot's, are any declaring
                    // facade's (D1211.6).
                    shared: facade
                        .entries
                        .iter()
                        .filter(|entry| declared.contains(&entry.definition))
                        .filter(|entry| {
                            homes
                                .get(homes.defining(
                                    Some(entry.definition.as_bytes()),
                                    entry.outcome.krate(),
                                ))
                                .is_none()
                        })
                        .map(|entry| *entry.definition.as_bytes())
                        .chain(opaque.iter().copied())
                        .collect(),
                    named: facade_named(facade),
                },
            )
            .collect::<Vec<_>>();
    // A type a facade holds is its defining crate's (D1211.2, D1212.1).
    for table in &tables {
        for identity in table.declared.iter().filter(|identity| {
            !table.foreign.contains(*identity) && !table.shared.contains(*identity)
        }) {
            homes.holds(table.root, identity).map_err(|misplaced| {
                rawr_import_model::surface::Error::Tables(Box::new(misplaced))
            })?;
        }
    }
    let resolution = rawr_import_model::surface::facade::Resolution::new(&tables)
        .map_err(|unresolved| rawr_import_model::surface::Error::Tables(Box::new(unresolved)))?;
    let roots = facades
        .iter()
        .map(|facade| rawr_runtime::ImmutableString::from(facade.root))
        .collect::<Vec<_>>();
    let mut families = Vec::new();
    let reports = Reports::default();
    // In root order, which expresses no dependency: the tables link by
    // identity once all are in (D1212.2).
    for (index, facade) in facades.into_iter().enumerate() {
        let through = resolution.through(index);
        let resolved = declared[index]
            .iter()
            .copied()
            .chain(
                through
                    .iter()
                    .map(|(identity, _)| rawr_identity::Definition::authenticated(*identity)),
            )
            .collect::<std::collections::BTreeSet<_>>();
        allocation.retain_checked(
            Some(through.len()),
            through
                .len()
                .checked_mul(std::mem::size_of::<host::facade::Foreign>()),
        )?;
        // A type another table holds is named by its identity alone, with
        // the parameters it declares there (D1212.2).
        let foreign = through
            .iter()
            .map(|(identity, _)| {
                let parameters = parameters
                    .get(&rawr_identity::Definition::authenticated(*identity))
                    .copied()
                    .expect("the table that holds a type declares it");
                (host::type_def::import::Identity::new(*identity), parameters)
            })
            .collect();
        let start = module_reexports.partition_point(|reexport| *reexport.root < *facade.root);
        let end = module_reexports.partition_point(|reexport| *reexport.root <= *facade.root);
        let (definition, pending) = build(
            &surface,
            facade,
            &module_reexports[start..end],
            &declared[index],
            &resolved,
            foreign,
            &mut shapes,
            allocation,
            &reports,
        )?;
        let (items, bytes) = definition.registry_usage();
        allocation.retain_checked(items, bytes)?;
        keep(&definition);
        registry.install(definition)?;
        families.extend(pending);
    }
    // The tables link by identity once all are in, each crate type bound
    // to the one table that holds it (D1212.2).
    registry.link_imported(
        resolution.homes().map(|(identity, home)| {
            (
                host::type_def::import::Identity::new(identity),
                roots[home].clone(),
            )
        }),
        families,
    )?;
    Ok(reports.into_lines())
}

/// Each crate type a facade's items and types name, as `names_declared` reads them,
/// other than those every facade has (`facade::Facade::named`).
fn facade_named(facade: &Facade<'_>) -> std::collections::BTreeMap<[u8; 32], Box<str>> {
    use representability::signature::Parameter;
    fn walk(
        ty: &representability::convert::Type,
        named: &mut std::collections::BTreeSet<[u8; 32]>,
    ) {
        use representability::convert::Type;
        match ty {
            Type::Nominal {
                definition,
                arguments,
            } => {
                if !rawr_import_vocabulary::surface::identity::is_projected(definition.as_bytes())
                    && *definition != rawr_import_vocabulary::surface::identity::callable()
                {
                    named.insert(*definition.as_bytes());
                }
                for argument in arguments {
                    walk(argument, named);
                }
            }
            Type::FunctionItem { input, output } | Type::Result(input, output) => {
                walk(input, named);
                walk(output, named);
            }
            Type::Option(element)
            | Type::Borrowed { ty: element, .. }
            | Type::Range(element)
            | Type::Sequence { element, .. }
            | Type::ConstArray { element, .. }
            | Type::ProfileMessage {
                payload: element, ..
            }
            | Type::Projection { base: element, .. } => walk(element, named),
            Type::Tuple(members)
            | Type::Script {
                arguments: members, ..
            } => {
                for member in members {
                    walk(member, named);
                }
            }
            // Its trait is named by the facade's trait headers.
            Type::Object(object) => {
                for ty in object.types() {
                    walk(ty, named);
                }
            }
            Type::Inferred
            | Type::Unit
            | Type::Never
            | Type::Builtin(_)
            | Type::Parameter(_)
            | Type::Constant(_) => {}
        }
    }
    fn outcome(
        outcome: rawr_import_model::classify::Outcome<'_>,
        named: &mut std::collections::BTreeSet<[u8; 32]>,
    ) {
        let (signature, call, crossings) = match outcome.representability() {
            Representability::Function(plan) => (plan.signature(), None, &[][..]),
            Representability::Method(plan) => (plan.signature(), None, &[][..]),
            Representability::FunctionItem(plan) => {
                (plan.signature(), plan.call(), plan.crossings())
            }
            Representability::Invocation(plan) => (plan.signature(), plan.call(), plan.crossings()),
            Representability::Constant(plan) => return walk(plan.ty(), named),
            // A type's fields and its parameters' defaults may name a type
            // another root alias holds (D1207.2).
            Representability::Struct(plan) => {
                let fields = plan
                    .fields()
                    .iter()
                    .map(representability::structure::Field::ty);
                for ty in fields.chain(plan.parameters().iter().filter_map(Parameter::default)) {
                    walk(ty, named);
                }
                return;
            }
            Representability::Enum(plan) => {
                let fields = plan
                    .variants()
                    .iter()
                    .flat_map(representability::enumeration::Variant::fields)
                    .map(representability::structure::Field::ty);
                for ty in fields.chain(plan.parameters().iter().filter_map(Parameter::default)) {
                    walk(ty, named);
                }
                return;
            }
            _ => return,
        };
        for input in signature.inputs().iter().chain(signature.instance()) {
            walk(input, named);
        }
        walk(signature.output(), named);
        for callable in call.into_iter().chain(crossings) {
            for input in callable.inputs() {
                walk(input, named);
            }
            walk(callable.output(), named);
        }
    }
    // Each type with the first entry that names it, at its path from the
    // root, which a message names (D1212.1).
    let mut naming = std::collections::BTreeMap::<[u8; 32], Box<str>>::new();
    let mut name = |named: std::collections::BTreeSet<[u8; 32]>, path: &str| {
        for identity in named {
            naming
                .entry(identity)
                .or_insert_with(|| format!("{}::{path}", facade.root).into_boxed_str());
        }
    };
    for entry in &facade.entries {
        let mut named = std::collections::BTreeSet::new();
        outcome(entry.outcome, &mut named);
        // Another crate's impl is in its own facade (D1209.2).
        for associated in entry
            .outcome
            .implementations()
            .filter(|implementation| implementation.writer().is_none())
            .flat_map(rawr_import_model::classify::ImplementationOutcome::associated)
        {
            outcome(associated, &mut named);
        }
        name(named, &entry.relative);
    }
    // An impl this crate writes for another crate's type names the type
    // it extends (D1209.3).
    for (segment, extends, implementation) in &facade.moved {
        let mut named = std::collections::BTreeSet::from([*extends]);
        for associated in implementation.associated() {
            outcome(associated, &mut named);
        }
        name(named, segment);
    }
    for (path, associated) in facade
        .text_members
        .iter()
        .chain(&facade.scalar_members)
        .chain(&facade.self_members)
    {
        let mut named = std::collections::BTreeSet::new();
        outcome(*associated, &mut named);
        name(named, path);
    }
    naming
}

#[allow(clippy::too_many_arguments)]
fn build<'contract>(
    surface: &Surface<'_>,
    mut facade: Facade<'contract>,
    reexports: &[rawr_import_model::surface::facade::ModuleReexport],
    declared: &std::collections::BTreeSet<rawr_identity::Definition>,
    resolved: &std::collections::BTreeSet<rawr_identity::Definition>,
    foreign: Box<[host::facade::Foreign]>,
    shapes: &mut Vec<(
        rawr_identity::Definition,
        rawr_runtime::Shared<host::type_def::Shape>,
    )>,
    allocation: &mut rawr_import_model::contract::Allocation,
    reports: &Reports,
) -> Result<(host::facade::Definition, Vec<host::family::Pending>), Error> {
    facade.entries.sort_unstable_by(|left, right| {
        left.relative
            .cmp(&right.relative)
            .then_with(|| left.outcome.identity().cmp(&right.outcome.identity()))
    });
    let type_count = first_types(facade.entries.iter());
    allocation.retain_checked(
        Some(type_count),
        type_count.checked_mul(std::mem::size_of::<(rawr_identity::Definition, usize)>()),
    )?;
    let mut type_entries = Vec::new();
    type_entries
        .try_reserve_exact(type_count)
        .map_err(|_| Error::Allocation)?;
    for (index, entry) in facade.entries.iter().enumerate() {
        if !matches!(
            entry.outcome.representability(),
            Representability::Struct(_) | Representability::Enum(_)
        ) {
            continue;
        }
        let entry_index = match type_entries
            .binary_search_by_key(&entry.definition, |(definition, _)| *definition)
        {
            Ok(_) => continue,
            Err(entry_index) => entry_index,
        };
        type_entries.insert(entry_index, (entry.definition, index));
    }
    let types = &surface.types;
    // An item left out for naming a type parameter it doesn't declare is
    // reported under `RAWR_VERBOSE=1`, its crate types named by the
    // facade's paths to them.
    let type_paths = |definition: &rawr_identity::Definition| {
        facade
            .entries
            .iter()
            .find(|entry| entry.definition == *definition)
            .map(|entry| format!("{}::{}", facade.root, entry.relative))
    };
    let left_out = |path: &str, outcome: rawr_import_model::classify::Outcome<'_>| {
        let undeclared = undeclared(outcome);
        if let Some(undeclared) = &undeclared {
            reports.undeclared(facade.root, path, undeclared, &type_paths);
        }
        undeclared.is_some()
    };
    let abi = host::facade::Abi::new(1)?;
    let mut builder = host::facade::Builder::new_imported(
        facade.root,
        abi,
        &mut runner::account::Contract::new(allocation),
    )?;
    let mut modules = Vec::new();
    for entry in &facade.entries {
        let is_type = matches!(
            entry.outcome.representability(),
            Representability::Struct(_) | Representability::Enum(_)
        );
        collect_modules(
            &entry.relative,
            is_type,
            &facade.entries,
            &type_entries,
            &mut modules,
            allocation,
        )?;
    }
    for module in modules {
        builder.imported_module(&module, &mut runner::account::Contract::new(allocation))?;
    }
    // A trait the program names is a module (`use rand::Rng;`), unless a
    // type already has its path; so is the module a macro is in.
    let macro_modules = facade.macros.iter().filter_map(|rules| {
        rules
            .path()
            .rsplit_once("::")
            .map(|(module, _)| Box::from(module))
    });
    // So is the module beside a trait that holds the methods its impls for
    // `&str` give Rawr's string (`surface::text`).
    let text_modules = facade
        .text_members
        .iter()
        .chain(&facade.scalar_members)
        .chain(&facade.self_members)
        .filter_map(|(path, _)| {
            path.rsplit_once("::")
                .map(|(module, _)| Box::<str>::from(module))
        });
    // So is the module a derive macro is in.
    let derive_modules = facade.derives.iter().filter_map(|path| {
        path.rsplit_once("::")
            .map(|(module, _)| Box::<str>::from(module))
    });
    let modules = facade
        .traits
        .iter()
        .cloned()
        .chain(macro_modules)
        .chain(derive_modules)
        .chain(text_modules)
        .collect::<Vec<_>>();
    for path in &modules {
        let prefixes = path.match_indices("::").map(|(end, _)| &path[..end]);
        for module in prefixes.chain(std::iter::once(path.as_ref())) {
            match builder.imported_module(module, &mut runner::account::Contract::new(allocation)) {
                Ok(_)
                | Err(host::Error::DuplicateFacadeEntry {
                    existing: "module", ..
                }) => {}
                // A prefix that is a type or a re-export, as bytemuck's
                // `pub use ::core as __core;`, holds no modules of the
                // crate's: what lies under it is reached through it.
                Err(host::Error::DuplicateFacadeEntry { .. }) => break,
                Err(error) => return Err(error.into()),
            }
        }
    }
    // A module reached again is the module at the path it is kept at,
    // which holds its entries once (D1206.2).
    for reexport in reexports {
        builder.imported_reexport(
            &reexport.path,
            &reexport.to,
            &mut runner::account::Contract::new(allocation),
        )?;
    }

    // An opaque `impl Trait` type a function gives is a type of its own,
    // declared beside the function, at the type arguments its caller fixes.
    // Its paths are the owners its members are declared under.
    let mut opaque_paths = std::collections::BTreeSet::new();
    let opaque_types = opaque_types(&surface.opaque, &facade);
    // Each opaque type's parameter count, as `opaque_types` declares it.
    let opaque = opaque_types
        .iter()
        .map(|(_, definition, parameters, _)| (*definition.as_bytes(), parameters.len()))
        .collect::<std::collections::BTreeMap<_, _>>();
    for (path, definition, parameters, associated) in opaque_types {
        let shape = rawr_runtime::Shared::new(host::type_def::Shape::Opaque);
        // An iterator, as `impl Iterator<Item = T>` is, whatever bound
        // makes it one (`Definition::iterator`'s mark).
        let iterator = rawr_import_vocabulary::surface::identity::iterator();
        let implemented = associated
            .iter()
            .any(|(identity, ..)| identity == iterator.as_bytes())
            .then_some(rawr_runtime::capability::Kind::Iterator);
        match builder.imported_opaque_type(
            &path,
            imported_identity(definition),
            implemented.as_slice(),
            parameters,
            Box::default(),
            associated,
            None,
            shape,
            0,
            None,
            &mut runner::account::Contract::new(allocation),
        ) {
            Ok(_) | Err(host::Error::DuplicateFacadeEntry { .. }) => {}
            Err(error) => return Err(error.into()),
        }
        opaque_paths.insert(path);
    }
    for entry in &facade.entries {
        // A type whose fields, target or defaults name a parameter it
        // doesn't declare is left out, and reported below with the items.
        if undeclared(entry.outcome).is_some() {
            continue;
        }
        let (parameters, defaults, implemented) = match entry.outcome.representability() {
            Representability::Struct(plan) => (
                names(plan.parameters(), allocation)?,
                defaults(types, plan.parameters(), allocation)?,
                implemented([
                    plan.copy(),
                    plan.default(),
                    plan.debug(),
                    plan.cloneable(),
                    plan.partial_eq(),
                    plan.eq(),
                    plan.hash(),
                    plan.partial_ord(),
                    plan.ord(),
                    plan.iterator(),
                    plan.error(),
                ]),
            ),
            Representability::Enum(plan) => (
                names(plan.parameters(), allocation)?,
                defaults(types, plan.parameters(), allocation)?,
                implemented([
                    plan.copy(),
                    plan.default(),
                    plan.debug(),
                    plan.cloneable(),
                    plan.partial_eq(),
                    plan.eq(),
                    plan.hash(),
                    plan.partial_ord(),
                    plan.ord(),
                    plan.iterator(),
                    plan.error(),
                ]),
            ),
            // A type alias of a builtin, as iced's `markdown::Uri` is `String`.
            Representability::Value(plan) => {
                if plan.parameters().is_empty()
                    && let Some(builtin) =
                        rawr_import_model::surface::facade::builtin_alias(plan.ty())
                {
                    builder.builtin_alias(entry.relative.as_ref(), builtin)?;
                } else if ty_ok(plan.ty(), declared)
                    && plan
                        .parameters()
                        .iter()
                        .filter_map(representability::signature::Parameter::default)
                        .all(|default| ty_ok(default, declared))
                {
                    // Any other type alias, as `iced::Result`, names its
                    // target with its own parameters.
                    builder.type_alias(
                        entry.relative.as_ref(),
                        names(plan.parameters(), allocation)?,
                        defaults(types, plan.parameters(), allocation)?,
                        types.convert(plan.ty(), plan.parameters(), allocation)?,
                    )?;
                }
                continue;
            }
            Representability::Function(_)
            | Representability::Method(_)
            | Representability::Constant(_)
            | Representability::FunctionItem(_)
            | Representability::Invocation(_)
            | Representability::Excluded(_)
            | Representability::Rejected(_) => continue,
        };
        let shape_index = shapes.binary_search_by_key(&entry.definition, |(identity, _)| *identity);
        let shape = match shape_index {
            Ok(index) => shapes[index].1.clone(),
            Err(index) => {
                let (items, bytes) = shape_usage(entry.outcome.representability())?;
                allocation.retain(items, bytes)?;
                let new_shape = match entry.outcome.representability() {
                    Representability::Struct(plan) => {
                        let (fields, withheld) = struct_fields(plan, types, declared, allocation)?;
                        host::type_def::Shape::Struct {
                            form: match plan.form() {
                                rawr_import_vocabulary::api::model::FieldForm::Unit => {
                                    host::type_def::Form::Unit
                                }
                                rawr_import_vocabulary::api::model::FieldForm::Tuple => {
                                    host::type_def::Form::Tuple
                                }
                                rawr_import_vocabulary::api::model::FieldForm::Record => {
                                    host::type_def::Form::Record
                                }
                            },
                            constructor: plan
                                .constructor()
                                .map(rawr_identity::Selector::try_clone)
                                .transpose()?,
                            fields,
                            constructible: plan.constructible(),
                            unsupported: plan.unsupported().map(|unsupported| {
                                Box::new(host::type_def::Unsupported {
                                    field: unsupported.field().into(),
                                    ty: unsupported.ty().into(),
                                })
                            }),
                            layout: plan.layout().map(runner::layout),
                            places: host::type_def::Places {
                                withheld,
                                borrowing: plan.lifetimes() > 0,
                            },
                        }
                    }
                    Representability::Enum(plan) => {
                        let mut variants = Vec::new();
                        variants
                            .try_reserve_exact(plan.variants().len())
                            .map_err(|_| Error::Allocation)?;
                        for variant in plan.variants() {
                            let mut fields = Vec::new();
                            fields
                                .try_reserve_exact(variant.fields().len())
                                .map_err(|_| Error::Allocation)?;
                            for field in variant.fields() {
                                fields.push(host::type_def::Field::new(
                                    field.name().into(),
                                    types.convert(field.ty(), plan.parameters(), allocation)?,
                                    field.selector().try_clone()?,
                                ));
                            }
                            variants.push(
                                host::type_def::Variant::new(
                                    variant.name().into(),
                                    fields.into_boxed_slice(),
                                    variant.constructible(),
                                    variant.selector().try_clone()?,
                                )
                                .with_unsupported(
                                    variant.unsupported().map(|unsupported| {
                                        host::type_def::Unsupported {
                                            field: unsupported.field().into(),
                                            ty: unsupported.ty().into(),
                                        }
                                    }),
                                ),
                            );
                        }
                        host::type_def::Shape::Enum {
                            variants: variants.into_boxed_slice(),
                            non_exhaustive: plan.non_exhaustive(),
                        }
                    }
                    Representability::Value(_)
                    | Representability::Function(_)
                    | Representability::Method(_)
                    | Representability::Constant(_)
                    | Representability::FunctionItem(_)
                    | Representability::Invocation(_)
                    | Representability::Excluded(_)
                    | Representability::Rejected(_) => {
                        unreachable!("a type's entry is a struct or an enum")
                    }
                };
                let shape = rawr_runtime::Shared::new(new_shape);
                shapes.insert(index, (entry.definition, shape.clone()));
                shape
            }
        };
        let declaration_bytes = entry.outcome.identity().selector().retained_bytes();
        let definition_bytes = declaration_bytes.and_then(|selector| {
            std::mem::size_of::<host::type_def::Definition>().checked_add(selector)
        });
        allocation.retain_checked(Some(1), definition_bytes)?;
        let dropped = match entry.outcome.representability() {
            Representability::Struct(plan) => plan.dropped() as usize,
            _ => 0,
        };
        let spelled = match entry.outcome.representability() {
            Representability::Struct(plan) => plan.spelled().map(ImmutableString::from),
            _ => None,
        };
        // What `.await` on a value of the type gives, when it is a future.
        // Its `Output` may name the output of a future that fills one of
        // its parameters (`signature::with_awaited`).
        let awaited = |parameters| {
            rawr_import_vocabulary::classify::representability::signature::with_awaited(parameters)
        };
        let future = match entry.outcome.representability() {
            Representability::Struct(plan) => plan
                .future()
                .map(|output| types.convert(output, &awaited(plan.parameters()), allocation))
                .transpose()?,
            Representability::Enum(plan) => plan
                .future()
                .map(|output| types.convert(output, &awaited(plan.parameters()), allocation))
                .transpose()?,
            _ => None,
        };
        builder.imported_opaque_type(
            entry.relative.as_ref(),
            imported_identity(entry.definition),
            &implemented,
            parameters,
            defaults,
            Box::default(),
            future,
            shape,
            dropped,
            spelled,
            &mut runner::account::Contract::new(allocation),
        )?;
    }

    // The items the entries give, in the order the facade takes them, with
    // each step around them: the paths retained and the items reported
    // left out. The items convert apart, then join in this order.
    let mut steps = Vec::new();
    let mut jobs = Vec::new();
    let mut take = |steps: &mut Vec<converted::Step<'contract>>,
                    path: String,
                    outcome: rawr_import_model::classify::Outcome<'contract>,
                    alias: bool| {
        let left = undeclared(outcome).is_some();
        if left {
            steps.push(converted::Step::LeftOut(path, outcome));
        } else if names_declared(outcome, resolved) {
            steps.push(converted::Step::Convert);
            jobs.push(converted::Job::new(path, outcome, alias));
        }
        left
    };
    for entry in &facade.entries {
        // A type left out above has no members either.
        let left = take(&mut steps, entry.relative.to_string(), entry.outcome, false);
        if left
            && matches!(
                entry.outcome.representability(),
                Representability::Struct(_)
                    | Representability::Enum(_)
                    | Representability::Value(_)
            )
        {
            continue;
        }
        // A function's members are those of the opaque type it gives.
        let owner = if matches!(
            entry.outcome.representability(),
            Representability::Function(_)
                | Representability::FunctionItem(_)
                | Representability::Invocation(_)
        ) {
            rawr_import_vocabulary::surface::opaque::path(&entry.relative, 0)
        } else {
            entry.relative.to_string()
        };
        let mut seen = std::collections::HashMap::<&str, usize>::new();
        // A trait impl another crate writes is in that crate's facade
        // (`Facade::moved`, D1209.2).
        for associated in entry
            .outcome
            .implementations()
            .filter(|implementation| implementation.writer().is_none())
            .flat_map(rawr_import_model::classify::ImplementationOutcome::associated)
        {
            let count = seen.entry(associated.name()).or_default();
            let sibling = *count;
            *count += 1;
            let path_bytes = owner
                .len()
                .checked_add(2)
                .and_then(|bytes| bytes.checked_add(associated.name().len()))
                .ok_or(Error::Allocation)?;
            steps.push(converted::Step::Retain(path_bytes));
            let mut path = String::new();
            path.try_reserve_exact(path_bytes)
                .map_err(|_| Error::Allocation)?;
            path.push_str(&owner);
            path.push_str("::");
            path.push_str(associated.name());
            // An alias that passes its parameters on to a type has that
            // type's associated functions, as `widget::Text::new`; its
            // methods are reached through the type's values.
            let alias = matches!(entry.outcome.representability(), Representability::Value(_));
            take(&mut steps, path, associated, alias);
            // The members of the opaque type the method gives, declared in
            // its owner's module (`opaque_types`), each with its owner.
            let opaque = rawr_import_vocabulary::surface::opaque::path(
                &rawr_import_vocabulary::surface::opaque::inherent_owner(
                    &entry.relative,
                    associated.name(),
                    sibling,
                ),
                0,
            );
            let members = associated
                .implementations()
                .flat_map(rawr_import_model::classify::ImplementationOutcome::associated)
                .filter(|_| opaque_paths.contains(&opaque));
            for member in members {
                take(
                    &mut steps,
                    format!("{opaque}::{}", member.name()),
                    member,
                    false,
                );
            }
        }
    }
    // A member of the opaque type a trait's method over its `Self` gives,
    // as a function's member is (`surface::opaque`).
    for (path, member) in &facade.opaque_members {
        take(&mut steps, path.clone(), *member, false);
    }
    // The items of each trait impl this crate writes for another crate's
    // type, under the impl's own segment, which extends the type: only the
    // type it is for, as a type's own impls are read (D1209.2-3).
    for (segment, extends, implementation) in &facade.moved {
        let mut extended = false;
        for associated in implementation.associated() {
            if let Representability::Invocation(plan) = associated.representability()
                && let Some(representability::convert::Type::Nominal { definition, .. }) =
                    plan.signature().instance()
                && definition.as_bytes() != extends
            {
                continue;
            }
            // A segment the impl's items of another type alone fill
            // extends nothing.
            if !extended {
                builder.extension(segment, *extends, implementation.role())?;
                extended = true;
            }
            take(
                &mut steps,
                format!("{segment}::{}", associated.name()),
                associated,
                false,
            );
        }
    }
    let mut converted = converted::convert(&jobs, types, allocation, surface.workers).into_iter();
    for step in steps {
        match step {
            converted::Step::Retain(bytes) => allocation.retain(1, bytes)?,
            converted::Step::LeftOut(path, outcome) => {
                left_out(&path, outcome);
            }
            // The values form stands alone where no closure fills the
            // callable form, as iced's `selector::find(S)` takes a widget
            // `Id` through `Selector`, which iced also implements for
            // `FnMut` closures, and iced_test's `Simulator::click(S)` takes
            // a `&str` through `Selector`, which it also implements for
            // closures over a `Candidate<'_>` that Rawr can't write (#1678).
            converted::Step::Convert => {
                let mut next = converted
                    .next()
                    .expect("each item the steps convert has converted");
                if let Some(item) = next.item(allocation)? {
                    builder.imported_item(item)?;
                }
                if let Some(values) = next.values(allocation)? {
                    builder.imported_item(values)?;
                }
            }
        }
    }
    // A trait's member its impl for a number, `bool` or `char` gives it: a
    // function of the scalar (`surface::scalar`); and a trait's method on
    // its object, a function of the object (`surface::object`). Members of
    // one path whose inputs are the same differ only in the trait's
    // arguments, as num-traits' `impl AsPrimitive<u8> for bool` and `impl
    // AsPrimitive<u16> for bool` give `as_(self)` each: rustc picks one by
    // the type the call is expected to have, which no overload is chosen by,
    // so they are left out.
    let ambiguous = return_only_members(&facade.scalar_members);
    for (path, member) in &facade.scalar_members {
        if left_out(path, *member)
            || !names_declared(*member, resolved)
            || ambiguous.contains(path.as_str())
        {
            continue;
        }
        let selector_bytes = member.identity().selector().retained_bytes();
        let bytes = selector_bytes.and_then(|selector| {
            std::mem::size_of::<host::item::Definition>()
                .checked_add(unqualified_path_bytes(path)?)?
                .checked_add(selector)
        });
        // A method on an object takes it as `&impl Trait`, as any `&dyn`
        // input is read, which the object fills (`surface::object`). A
        // member on a slice is generic over the slice's element, which the
        // call infers (`surface::slice`).
        if let Representability::FunctionItem(plan) = member.representability()
            && (rawr_import_vocabulary::surface::object::of(member.representability())
                || rawr_import_vocabulary::surface::slice::is_member(member.representability()))
            && callable_generic(plan)
        {
            allocation.retain_checked(Some(1), bytes)?;
            builder.item(
                host::item::Definition::function(
                    path,
                    callable_signature(
                        types,
                        plan.signature(),
                        plan.call(),
                        plan.crossings(),
                        allocation,
                    )?,
                )?
                .imported(member.identity().selector().try_clone()?)
                .lending_static(lent_static(plan.signature()))
                .lending(lends(plan.signature()))
                .keeping_receiver(kept_receiver(plan.signature()))
                .lending_receiver(plan.signature().lends_receiver()),
            )?;
            continue;
        }
        let Representability::Function(plan) = member.representability() else {
            continue;
        };
        allocation.retain_checked(Some(1), bytes)?;
        builder.item(
            host::item::Definition::function(
                path,
                signature(types, plan.signature(), allocation)?,
            )?
            .imported(member.identity().selector().try_clone()?)
            .lending_static(lent_static(plan.signature()))
            .lending(lends(plan.signature()))
            .keeping_receiver(kept_receiver(plan.signature()))
            .lending_receiver(plan.signature().lends_receiver()),
        )?;
    }
    // A trait's method its impl for `&str` gives Rawr's string: a function
    // whose first input is the string (`surface::text`).
    for (path, associated) in &facade.text_members {
        let Representability::Invocation(plan) = associated.representability() else {
            continue;
        };
        // Its signature is written with no closure, so a callable
        // parameter would be named undeclared. A method that borrows the
        // `&str` itself takes the string all the same: the runner lends the
        // borrow (`surface::text`).
        if plan.receiver().is_none()
            || !writes_declared(plan.signature(), None, &[])
            || left_out(path, *associated)
            || !names_declared(*associated, resolved)
        {
            continue;
        }
        let selector_bytes = associated.identity().selector().retained_bytes();
        let bytes = selector_bytes.and_then(|selector| {
            std::mem::size_of::<host::item::Definition>()
                .checked_add(unqualified_path_bytes(path)?)?
                .checked_add(selector)
        });
        allocation.retain_checked(Some(1), bytes)?;
        // The string at the impl's lifetime: an impl for `&'static str`
        // alone borrows its receiver for `'static`, as D694 lends a
        // `&'static str` input, and its inputs come after the receiver.
        let instance = plan.signature().instance().cloned().unwrap_or(
            representability::convert::Type::Builtin(representability::convert::Builtin::Str),
        );
        // A `&str` receiver, as rustc's `<&str as Trait>::method(text)`
        // takes it, not a `String` (#706). A method that borrows the `&str`
        // mutably may make it another string: it takes the program's string
        // as a `&mut String`, copied in and back out (D558 slice 2).
        let instance = if plan.receiver() == Some(rawr_identity::ownership::Receiver::Mutable)
            && instance
                == representability::convert::Type::Builtin(representability::convert::Builtin::Str)
        {
            representability::convert::Type::Borrowed {
                mutable: true,
                ty: Box::new(representability::convert::Type::Builtin(
                    representability::convert::Builtin::String,
                )),
            }
        } else {
            instance
        };
        let receiver = types.convert_input(&instance, &[], allocation)?;
        let signature = signature_with(types, plan.signature(), Some(receiver), allocation)?;
        let lent = (lent_static(plan.signature()) << 1)
            | u32::from(
                instance
                    == representability::convert::Type::Builtin(
                        representability::convert::Builtin::StaticStr,
                    ),
            );
        builder.item(
            host::item::Definition::function(path, signature)?
                .imported(associated.identity().selector().try_clone()?)
                .lending_static(lent)
                .implementing(associated.trait_of().map(|trait_of| *trait_of.as_bytes()))
                .implementing_std(associated.std_trait().map(ImmutableString::from)),
        )?;
    }
    // A trait's method over its `Self`, which a program's own type that
    // implements the trait calls: a function whose first input is the
    // receiver (`surface::member`).
    for (path, associated) in &facade.self_members {
        let Representability::Invocation(plan) = associated.representability() else {
            continue;
        };
        if !writes_declared(plan.signature(), plan.call(), plan.crossings())
            || left_out(path, *associated)
            || !names_declared(*associated, resolved)
        {
            continue;
        }
        let selector_bytes = associated.identity().selector().retained_bytes();
        let bytes = selector_bytes.and_then(|selector| {
            std::mem::size_of::<host::item::Definition>()
                .checked_add(unqualified_path_bytes(path)?)?
                .checked_add(selector)
        });
        allocation.retain_checked(Some(1), bytes)?;
        // A callable `Self`, as a function is of iced's `Function::with`,
        // is the closure's type.
        let signature = callable_signature(
            types,
            plan.signature(),
            plan.call(),
            plan.crossings(),
            allocation,
        )?;
        builder.item(
            host::item::Definition::function(path, signature)?
                .imported(associated.identity().selector().try_clone()?),
        )?;
    }
    // The headers of the traits the program names and of the crate's trait
    // impls, which fix a type a trait's defaults leave open (D604). A header
    // naming a type the facade can't write is left out.
    let declared_bytes = declared
        .iter()
        .map(|definition| *definition.as_bytes())
        .collect::<std::collections::BTreeSet<_>>();
    let (trait_headers, impl_headers) =
        surface
            .headers
            .headers(&declared_bytes, &opaque, &facade.trait_identities);
    for header in trait_headers {
        if let Some(undeclared) =
            Undeclared::first(header.defaults.iter().flatten(), &header.parameters)
        {
            reports.undeclared(facade.root, &header.path, &undeclared, &type_paths);
            continue;
        }
        let defaults = header
            .defaults
            .iter()
            .map(|default| {
                default
                    .as_ref()
                    .map(|default| types.convert(default, &header.parameters, allocation))
                    .transpose()
            })
            .collect::<Result<Box<[_]>, _>>();
        let Ok(defaults) = defaults else {
            continue;
        };
        // The callable the trait's impl for every callable takes, its
        // inputs as one: unit, the one input, or their tuple.
        let call = header.call.as_ref().and_then(|(inputs, output)| {
            let mut converted = inputs
                .iter()
                .map(|input| types.convert(input, &header.parameters, allocation).ok())
                .collect::<Option<Vec<_>>>()?;
            let input = match converted.len() {
                0 => host::type_ref::Type::unit(),
                1 => converted.pop()?,
                _ => host::type_ref::Type::tuple(converted).ok()?,
            };
            let output = types.convert(output, &header.parameters, allocation).ok()?;
            Some(host::type_ref::Type::callable(input, output))
        });
        builder.trait_header(
            &header.path,
            header.identity,
            header
                .parameters
                .iter()
                .map(|parameter| ImmutableString::from(parameter.name()))
                .collect(),
            defaults,
            call,
            surface.objects.get(&header.identity).cloned(),
            header
                .associated
                .iter()
                .map(|name| ImmutableString::from(&**name))
                .collect(),
            header
                .supertraits
                .iter()
                .map(|path| ImmutableString::from(&**path))
                .collect(),
        )?;
        builder
            .associated_bounds(
                header
                    .associated_bounds
                    .iter()
                    .map(|(name, traits)| (&**name, &**traits)),
            )
            .reference_forwards(&header.reference_forwards)
            .trait_methods(header.methods.as_deref())
            .trait_implementors(header.implementors.as_ref().map(runner::implementors));
    }
    for header in impl_headers {
        // A type naming a parameter the impl doesn't declare is left out,
        // as one the facade can't write is.
        let bounds = header
            .bounds
            .iter()
            .flat_map(|bound| std::iter::once(&bound.ty).chain(&bound.arguments));
        let projections = header.projections.iter().flat_map(|projection| {
            [&projection.ty, &projection.value].into_iter().chain(
                projection
                    .cases
                    .iter()
                    .flat_map(|(this, value)| [this, value]),
            )
        });
        let named = header
            .arguments
            .iter()
            .chain([&header.self_type])
            .chain(bounds)
            .chain(projections);
        if let Some(undeclared) = Undeclared::first(named, &header.parameters) {
            let path = format!(
                "impl for {}",
                written(&header.self_type, &header.parameters, &type_paths)
            );
            reports.undeclared(facade.root, &path, &undeclared, &type_paths);
        }
        let mut convert = |ty: &representability::convert::Type| {
            undeclared_parameter(ty, &header.parameters)
                .is_none()
                .then(|| types.convert(ty, &header.parameters, allocation).ok())
                .flatten()
        };
        let Some(arguments) = header
            .arguments
            .iter()
            .map(&mut convert)
            .collect::<Option<Box<[_]>>>()
        else {
            continue;
        };
        let Some(self_type) = convert(&header.self_type) else {
            continue;
        };
        let bounds = header
            .bounds
            .iter()
            .filter_map(|bound| {
                Some(host::facade::ImplBound::new(
                    convert(&bound.ty)?,
                    bound.trait_identity,
                    bound
                        .arguments
                        .iter()
                        .map(&mut convert)
                        .collect::<Option<Box<[_]>>>()?,
                ))
            })
            .collect();
        let projections = header
            .projections
            .iter()
            .filter_map(|projection| {
                Some(host::facade::ImplProjection::new(
                    convert(&projection.ty)?,
                    convert(&projection.value)?,
                    projection
                        .cases
                        .iter()
                        .map(|(this, value)| Some((convert(this)?, convert(value)?)))
                        .collect::<Option<_>>()?,
                ))
            })
            .collect();
        builder.impl_header(host::facade::ImplHeader::new(
            header
                .parameters
                .iter()
                .map(|parameter| ImmutableString::from(parameter.name()))
                .collect(),
            header.trait_identity,
            arguments,
            self_type,
            bounds,
            projections,
            header
                .associated
                .iter()
                .filter_map(|(name, value)| Some((ImmutableString::from(&**name), convert(value)?)))
                .collect(),
            header
                .defaulted
                .iter()
                .map(|name| ImmutableString::from(&**name))
                .collect(),
        ))?;
    }
    // A re-exported variant names its enum's variant, through a path the
    // facade declares the enum at, or another root alias's facade does
    // (`foreign_variants`). One of an enum no facade declares is
    // unavailable.
    for (path, definition, variant) in &facade.variants {
        let Some(owner) = facade.entries.iter().find(|entry| {
            entry.definition == *definition
                && matches!(entry.outcome.representability(), Representability::Enum(_))
        }) else {
            continue;
        };
        let target = format!("{}::{variant}", owner.relative);
        allocation.retain(1, target.len())?;
        builder.variant_alias(path.as_ref(), &target)?;
    }
    for (path, target) in &facade.foreign_variants {
        builder.variant_alias(path.as_ref(), target)?;
    }
    for (path, std) in &facade.std_reexports {
        match builder.std_alias(path.as_ref(), std.as_ref()) {
            // A path the crate also declares something at keeps that.
            Ok(_) | Err(host::Error::DuplicateFacadeEntry { .. }) => {}
            Err(error) => return Err(error.into()),
        }
    }
    // A dependency's `macro_rules!` macros, which Rawr expands: `$crate`
    // reads as the defining crate's root through this root.
    for rules in &facade.macros {
        let item = host::item::Definition::macro_rules(
            rules.path(),
            rules.source(),
            format!("{}::{}", facade.root, rules.krate()),
        )?;
        match builder.item(item) {
            Ok(_) | Err(host::Error::DuplicateFacadeEntry { .. }) => {}
            Err(error) => return Err(error.into()),
        }
    }
    // A dependency's derive macros, which a program's `#[derive(..)]` names.
    for path in &facade.derives {
        builder.derive(path)?;
    }
    builder
        .finish_imported(foreign, &mut runner::account::Contract::new(allocation))
        .map_err(Error::from)
}

fn imported_item(
    types: &Types,
    path: &str,
    outcome: rawr_import_model::classify::Outcome<'_>,
    allocation: &mut rawr_import_model::contract::Allocation,
) -> Result<Option<host::item::Definition>, Error> {
    use rawr_identity::Selector;

    let retains_item = match outcome.representability() {
        Representability::Function(_)
        | Representability::Method(_)
        | Representability::Constant(_) => true,
        // A callable parameter whose closure Rawr can't make, as cosmic
        // text's `with_buffer_mut<F: FnOnce(&mut Borrowed<..>) -> T, T>`
        // and tokio's `MappedMutexGuard::map<U, F: FnOnce(&mut T) -> &mut
        // U>` take, leaves the item uncallable: no binding, and the crate's
        // other items stay importable.
        Representability::Invocation(plan) => {
            writes_declared(plan.signature(), plan.call(), plan.crossings())
        }
        Representability::FunctionItem(plan) => callable_generic(plan),
        _ => false,
    };
    if !retains_item {
        return Ok(None);
    }
    let selector_bytes = outcome.identity().selector().retained_bytes();
    let bytes = selector_bytes.and_then(|selector| {
        std::mem::size_of::<host::item::Definition>()
            .checked_add(unqualified_path_bytes(path)?)?
            .checked_add(selector)
    });
    allocation.retain_checked(Some(1), bytes)?;
    let item = match outcome.representability() {
        Representability::Function(plan) => Some(
            match outcome.identity().selector() {
                Selector::AssociatedFunction { .. } => host::item::Definition::associated_function(
                    path,
                    signature(types, plan.signature(), allocation)?,
                )?,
                Selector::Function { .. } => host::item::Definition::function(
                    path,
                    signature(types, plan.signature(), allocation)?,
                )?,
                _ => unreachable!("an item's plan is of its selector's kind"),
            }
            .imported(outcome.identity().selector().try_clone()?)
            .lending_static(lent_static(plan.signature()))
            .lending(lends(plan.signature()))
            .keeping_receiver(kept_receiver(plan.signature()))
            .lending_receiver(plan.signature().lends_receiver()),
        ),
        Representability::Method(plan) => Some(
            host::item::Definition::method(
                path,
                receiver(plan.receiver()),
                signature(types, plan.signature(), allocation)?,
            )?
            .imported(outcome.identity().selector().try_clone()?)
            .guarded(guard(plan.signature()))
            .opening(plan.signature().scope())
            .lending_static(lent_static(plan.signature()))
            .lending(lends(plan.signature()))
            .keeping_receiver(kept_receiver(plan.signature()))
            .lending_receiver(plan.signature().lends_receiver()),
        ),
        Representability::Constant(plan) => Some(
            match outcome.identity().selector() {
                Selector::AssociatedConstant { .. } => host::item::Definition::associated_value(
                    path,
                    types.convert(plan.ty(), &[], allocation)?,
                )?,
                Selector::Constant { .. } => {
                    host::item::Definition::value(path, types.convert(plan.ty(), &[], allocation)?)?
                }
                _ => unreachable!("an item's plan is of its selector's kind"),
            }
            .imported(outcome.identity().selector().try_clone()?),
        ),
        Representability::Invocation(plan) => Some(
            match outcome.identity().selector() {
                // A closure the item takes, as a generic type's `style(impl
                // Fn(&Theme, Status) -> Style + 'a)`, is the closure's type.
                Selector::AssociatedFunction { .. } => host::item::Definition::associated_function(
                    path,
                    callable_signature(
                        types,
                        plan.signature(),
                        plan.call(),
                        plan.crossings(),
                        allocation,
                    )?,
                )?,
                Selector::Method { .. } => host::item::Definition::method(
                    path,
                    receiver(plan.receiver().expect("a method's plan has its receiver")),
                    callable_signature(
                        types,
                        plan.signature(),
                        plan.call(),
                        plan.crossings(),
                        allocation,
                    )?,
                )?,
                _ => unreachable!("an item's plan is of its selector's kind"),
            }
            .imported(outcome.identity().selector().try_clone()?)
            .receiving(receiver_parameters(plan, allocation)?)
            .guarded(guard(plan.signature()))
            .opening(plan.signature().scope())
            .lending_static(lent_static(plan.signature()))
            .lending(lends(plan.signature()))
            .keeping_receiver(kept_receiver(plan.signature()))
            .lending_receiver(plan.signature().lends_receiver()),
        ),
        // A generic function Rawr calls at the types it infers or a
        // turbofish names. The bridge calls it at those types, where rustc
        // checks its bounds.
        Representability::FunctionItem(plan) if callable_generic(plan) => Some(
            match outcome.identity().selector() {
                Selector::AssociatedFunction { .. } => host::item::Definition::associated_function(
                    path,
                    callable_signature(
                        types,
                        plan.signature(),
                        plan.call(),
                        plan.crossings(),
                        allocation,
                    )?,
                )?,
                Selector::Function { .. } => host::item::Definition::function(
                    path,
                    callable_signature(
                        types,
                        plan.signature(),
                        plan.call(),
                        plan.crossings(),
                        allocation,
                    )?,
                )?,
                Selector::Method { .. } => host::item::Definition::method(
                    path,
                    receiver(plan.receiver().expect("a method's plan has its receiver")),
                    callable_signature(
                        types,
                        plan.signature(),
                        plan.call(),
                        plan.crossings(),
                        allocation,
                    )?,
                )?,
                _ => unreachable!("an item's plan is of its selector's kind"),
            }
            .imported(outcome.identity().selector().try_clone()?)
            .guarded(guard(plan.signature()))
            .opening(plan.signature().scope())
            .lending_static(lent_static(plan.signature()))
            .lending(lends(plan.signature()))
            .keeping_receiver(kept_receiver(plan.signature()))
            .lending_receiver(plan.signature().lends_receiver()),
        ),
        Representability::Value(_)
        | Representability::Struct(_)
        | Representability::Enum(_)
        | Representability::FunctionItem(_)
        | Representability::Excluded(_)
        | Representability::Rejected(_) => None,
    };
    let member = outcome.member().map(|member| *member.as_bytes());
    let trait_of = outcome.trait_of().map(|trait_of| *trait_of.as_bytes());
    let std_trait = outcome.std_trait().map(ImmutableString::from);
    Ok(item.map(|item| {
        item.instancing(member)
            .implementing(trait_of)
            .implementing_std(std_trait)
    }))
}

/// The inputs of `signature`, by bit, whose borrows the output keeps for
/// as long as it lives (`Signature::lends`). An opaque output also keeps
/// those of each input whose type is a type parameter it captures, as
/// `wrap(shown: impl Show) -> impl Show` keeps what `shown` borrows (#856).
fn lends(signature: &representability::signature::Signature) -> u32 {
    use representability::convert::Type;
    fn names(ty: &Type, parameter: u32) -> bool {
        match ty {
            Type::Parameter(index) => *index == parameter,
            Type::Nominal { arguments, .. } | Type::Tuple(arguments) => {
                arguments.iter().any(|ty| names(ty, parameter))
            }
            Type::Option(inner)
            | Type::Range(inner)
            | Type::Borrowed { ty: inner, .. }
            | Type::Sequence { element: inner, .. } => names(inner, parameter),
            Type::Result(ok, error) => names(ok, parameter) || names(error, parameter),
            _ => false,
        }
    }
    let output = signature.output();
    let opaque = matches!(output, Type::Nominal { definition, .. }
        if signature
            .opaques()
            .iter()
            .any(|opaque| opaque.definition() == definition.as_bytes()));
    // An async fn's future holds every input the call takes, as rustc's
    // desugaring moves each into it: the future keeps their borrows while
    // it lives, as the runtime leases them (D683.2).
    let future = is_future(output);
    let captured = signature
        .inputs()
        .iter()
        .enumerate()
        .filter(|(_, input)| {
            future
                || opaque
                    && matches!(input, Type::Parameter(parameter) if names(output, *parameter))
        })
        .filter_map(|(index, _)| u32::try_from(index).ok());
    signature
        .lends()
        .iter()
        .copied()
        .chain(captured)
        .filter(|index| *index < 32)
        .fold(0, |bits, index| bits | 1 << index)
}

/// Whether `ty` is a future, the type an imported `async fn`'s output, or
/// any `impl Future`, crosses as.
fn is_future(ty: &representability::convert::Type) -> bool {
    matches!(ty, representability::convert::Type::Nominal { definition, .. }
        if *definition == rawr_import_vocabulary::surface::identity::future())
}

/// The inputs of `signature`, by bit, whose `&mut` value keeps the
/// receiver borrowed for as long as it lives (`Signature::keep_receiver`).
fn kept_receiver(signature: &representability::signature::Signature) -> u32 {
    signature
        .keep_receiver()
        .iter()
        .filter(|index| **index < 32)
        .fold(0, |bits, index| bits | 1 << index)
}

/// The inputs of `signature`, by bit, that only a borrow at `'static`
/// fills: one written `&'static str`, as iced's `Font::with_name` takes, or
/// another shared reference at `'static`, as `State::new(blocks: &'static
/// [Block])` takes, or a type parameter a `&str` fills only at `'static`,
/// as iced's `title(impl Title<State>)` is, which iced implements for
/// `&'static str`.
fn lent_static(signature: &representability::signature::Signature) -> u32 {
    use representability::convert::{Builtin, Type};
    let statics = signature.statics();
    signature
        .inputs()
        .iter()
        .enumerate()
        .take(32)
        .filter(|(index, input)| match input {
            _ if u32::try_from(*index).is_ok_and(|index| statics.contains(&index)) => true,
            Type::Builtin(Builtin::StaticStr) => true,
            Type::Parameter(index) => signature
                .parameters()
                .iter()
                .any(|parameter| parameter.index() == *index && parameter.static_str()),
            _ => false,
        })
        .fold(0, |bits, (index, _)| bits | 1 << index)
}

/// The form of `outcome`'s item that a value fills where the item takes a
/// callable through a crate's trait over `Fn` the crate also implements for
/// a type of its own, as iced's `.theme(Theme::Dark)` fills `impl
/// ThemeFn<State, Theme>` (`callable::Item::values`): another form of the
/// item, beside the one a script function fills.
fn imported_values(
    types: &Types,
    path: &str,
    outcome: rawr_import_model::classify::Outcome<'_>,
    allocation: &mut rawr_import_model::contract::Allocation,
) -> Result<Option<host::item::Definition>, Error> {
    use rawr_identity::Selector;

    let (values, retains) = match outcome.representability() {
        Representability::FunctionItem(plan) => match plan.values() {
            Some(values) => (values, callable_generic(values)),
            None => return Ok(None),
        },
        Representability::Invocation(plan) => match plan.item().values() {
            Some(values) => (
                values,
                writes_declared(values.signature(), values.call(), values.crossings()),
            ),
            None => return Ok(None),
        },
        _ => return Ok(None),
    };
    if !retains {
        return Ok(None);
    }
    let selector = outcome.identity().selector();
    let bytes = selector.retained_bytes().and_then(|selector| {
        std::mem::size_of::<host::item::Definition>()
            .checked_add(unqualified_path_bytes(path)?)?
            .checked_add(selector)
    });
    allocation.retain_checked(Some(1), bytes)?;
    let signature = callable_signature(
        types,
        values.signature(),
        values.call(),
        values.crossings(),
        allocation,
    )?;
    let definition = match selector {
        Selector::AssociatedFunction { .. } => {
            host::item::Definition::associated_function(path, signature)?
        }
        Selector::Function { .. } => host::item::Definition::function(path, signature)?,
        Selector::Method { .. } => host::item::Definition::method(
            path,
            receiver(values.receiver().expect("a method's plan has its receiver")),
            signature,
        )?,
        _ => unreachable!("an item's plan is of its selector's kind"),
    };
    Ok(Some(
        definition
            .imported(selector.try_clone()?)
            .guarded(guard(values.signature()))
            .opening(values.signature().scope())
            .lending_static(lent_static(values.signature()))
            .lending(lends(values.signature()))
            .keeping_receiver(kept_receiver(values.signature()))
            .lending_receiver(values.signature().lends_receiver()),
    ))
}

/// The paths among `members` that two functions of the same inputs share,
/// which differ only in what they return.
fn return_only_members<'a>(
    members: &'a [(String, rawr_import_model::classify::Outcome<'_>)],
) -> std::collections::BTreeSet<&'a str> {
    fn inputs<'o>(
        member: &rawr_import_model::classify::Outcome<'o>,
    ) -> Option<&'o [rawr_import_vocabulary::classify::representability::convert::Type]> {
        match member.representability() {
            Representability::Function(plan) => Some(plan.signature().inputs()),
            _ => None,
        }
    }
    let mut ambiguous = std::collections::BTreeSet::new();
    for (index, (path, member)) in members.iter().enumerate() {
        let Some(own) = inputs(member) else {
            continue;
        };
        if members[index + 1..]
            .iter()
            .any(|(other, member)| other == path && inputs(member) == Some(own))
        {
            ambiguous.insert(path.as_str());
        }
    }
    ambiguous
}

/// Whether every imported type the outcome's signature names is declared,
/// and every type parameter its binding names is one it declares, not
/// another item's (#1278).
fn names_declared(
    outcome: rawr_import_model::classify::Outcome<'_>,
    declared: &std::collections::BTreeSet<rawr_identity::Definition>,
) -> bool {
    if undeclared(outcome).is_some() {
        return false;
    }
    let (signature, call, crossings) = match outcome.representability() {
        Representability::Function(plan) => (plan.signature(), None, &[][..]),
        Representability::Method(plan) => (plan.signature(), None, &[][..]),
        Representability::FunctionItem(plan) => (plan.signature(), plan.call(), plan.crossings()),
        Representability::Invocation(plan) => (plan.signature(), plan.call(), plan.crossings()),
        Representability::Constant(plan) => return ty_ok(plan.ty(), declared),
        _ => return true,
    };
    let ok = |ty| ty_ok(ty, declared);
    // What a callable it takes is given and gives, as `Cache::draw`'s
    // `&mut Frame<Renderer>`, is named in the bridge too. So is the
    // receiver's type its impl fixes, as objc2-core-foundation's `impl
    // CFArray` fixes `CFArray<Opaque>` at a `pub(crate)` type.
    signature.inputs().iter().all(ok)
        && ok(signature.output())
        && signature.instance().is_none_or(ok)
        && call
            .into_iter()
            .chain(crossings)
            .all(|callable| callable.inputs().iter().all(ok) && ok(callable.output()))
}

/// The first type parameter `ty` names that isn't among `parameters`,
/// walked as `type_usage` walks it, which needs each one declared.
fn undeclared_parameter(
    ty: &representability::convert::Type,
    parameters: &[representability::signature::Parameter],
) -> Option<u32> {
    use representability::convert::Type;
    let undeclared = |ty| undeclared_parameter(ty, parameters);
    match ty {
        Type::Parameter(index) => {
            let declared = parameters
                .iter()
                .any(|parameter| parameter.index() == *index);
            (!declared).then_some(*index)
        }
        Type::Nominal { arguments, .. }
        | Type::Tuple(arguments)
        | Type::Script { arguments, .. } => arguments.iter().find_map(undeclared),
        Type::Option(element)
        | Type::Borrowed { ty: element, .. }
        | Type::Range(element)
        | Type::Sequence { element, .. }
        | Type::ProfileMessage {
            payload: element, ..
        }
        | Type::Projection { base: element, .. } => undeclared(element),
        Type::ConstArray { element, parameter } => {
            if parameters
                .iter()
                .any(|declared| declared.index() == *parameter)
            {
                undeclared(element)
            } else {
                Some(*parameter)
            }
        }
        Type::Result(first, second)
        | Type::FunctionItem {
            input: first,
            output: second,
        } => undeclared(first).or_else(|| undeclared(second)),
        Type::Object(object) => object.types().find_map(undeclared),
        Type::Unit | Type::Never | Type::Builtin(_) | Type::Inferred | Type::Constant(_) => None,
    }
}

/// A type a binding names with a type parameter its declaration doesn't
/// have: the type, the parameter's index, and the declaration's parameters.
struct Undeclared<'a> {
    ty: &'a representability::convert::Type,
    index: u32,
    parameters: &'a [representability::signature::Parameter],
}

impl<'a> Undeclared<'a> {
    /// The first of `types` that names a parameter `parameters` lacks.
    fn first(
        types: impl IntoIterator<Item = &'a representability::convert::Type>,
        parameters: &'a [representability::signature::Parameter],
    ) -> Option<Self> {
        types.into_iter().find_map(|ty| {
            undeclared_parameter(ty, parameters).map(|index| Self {
                ty,
                index,
                parameters,
            })
        })
    }

    /// The first type of `signature`'s inputs and output, and of the
    /// callables `calls` it takes, that names one it lacks.
    fn signature(
        signature: &'a representability::signature::Signature,
        calls: impl Iterator<Item = &'a representability::callable::Call>,
    ) -> Option<Self> {
        let calls = calls.flat_map(|call| call.inputs().iter().chain([call.output()]));
        Self::first(
            signature
                .inputs()
                .iter()
                .chain([signature.output()])
                .chain(calls),
            signature.parameters(),
        )
    }

    /// An item's, or its values form's.
    fn item(item: &'a representability::callable::Item) -> Option<Self> {
        let form = |item: &'a representability::callable::Item| {
            Self::signature(
                item.signature(),
                item.call().into_iter().chain(item.crossings()),
            )
        };
        form(item).or_else(|| item.values().and_then(form))
    }
}

/// The first type the facade build converts for `outcome` that names a type
/// parameter its declaration doesn't have: one its signature, its
/// callables or its values form name, a constant's type, or a type's
/// fields, target or parameters' defaults. The outcome is left out (#1278).
fn undeclared(outcome: rawr_import_model::classify::Outcome<'_>) -> Option<Undeclared<'_>> {
    use representability::signature::Parameter;
    fn defaults(
        parameters: &[Parameter],
    ) -> impl Iterator<Item = &representability::convert::Type> {
        parameters.iter().filter_map(Parameter::default)
    }
    match outcome.representability() {
        Representability::Function(plan) => {
            Undeclared::signature(plan.signature(), std::iter::empty())
        }
        Representability::Method(plan) => {
            Undeclared::signature(plan.signature(), std::iter::empty())
        }
        Representability::FunctionItem(plan) => Undeclared::item(plan),
        Representability::Invocation(plan) => Undeclared::item(plan.item()),
        Representability::Constant(plan) => Undeclared::first([plan.ty()], &[]),
        Representability::Value(plan) => Undeclared::first(
            std::iter::once(plan.ty()).chain(defaults(plan.parameters())),
            plan.parameters(),
        ),
        Representability::Struct(plan) => Undeclared::first(
            plan.fields()
                .iter()
                .map(representability::structure::Field::ty)
                .chain(defaults(plan.parameters())),
            plan.parameters(),
        ),
        Representability::Enum(plan) => Undeclared::first(
            plan.variants()
                .iter()
                .flat_map(representability::enumeration::Variant::fields)
                .map(representability::structure::Field::ty)
                .chain(defaults(plan.parameters())),
            plan.parameters(),
        ),
        Representability::Excluded(_) | Representability::Rejected(_) => None,
    }
}

/// The lines an install reports under `RAWR_VERBOSE=1`, in the order it
/// made them. A kept install keeps them, so a check that loads it reports
/// what the install did (#2735).
#[derive(Default)]
struct Reports(std::cell::RefCell<Vec<Box<str>>>);

impl Reports {
    /// Say why `path` of `krate` is left out: the parameter index its type
    /// names, how many parameters its declaration has, and the type as
    /// Rust writes it (#1278).
    fn undeclared(
        &self,
        krate: &str,
        path: &str,
        undeclared: &Undeclared<'_>,
        names: &dyn Fn(&rawr_identity::Definition) -> Option<String>,
    ) {
        let line = format!(
            "rawr: {krate}: `{path}` left out: it names type parameter {} and declares {} \
             parameters, in `{}`",
            undeclared.index,
            undeclared.parameters.len(),
            written(undeclared.ty, undeclared.parameters, names),
        );
        self.0.borrow_mut().push(line.into_boxed_str());
    }

    fn into_lines(self) -> Box<[Box<str>]> {
        self.0.into_inner().into_boxed_slice()
    }
}

/// Under `RAWR_VERBOSE=1`, each of an install's `lines` on stderr.
fn report(lines: &[Box<str>]) {
    if std::env::var_os("RAWR_VERBOSE").is_none_or(|verbose| verbose != "1") {
        return;
    }
    for line in lines {
        eprintln!("{line}");
    }
}

/// `ty` as Rust writes it, for `Reports::undeclared`: a parameter the
/// declaration lacks is `?index`, and a crate type `names` has no path for
/// is `#` and its definition's first bytes.
fn written(
    ty: &representability::convert::Type,
    parameters: &[representability::signature::Parameter],
    names: &dyn Fn(&rawr_identity::Definition) -> Option<String>,
) -> String {
    use representability::convert::Type;
    let write = |ty: &Type| written(ty, parameters, names);
    let list = |types: &[Type]| types.iter().map(write).collect::<Vec<_>>().join(", ");
    match ty {
        Type::Unit => "()".into(),
        Type::Never => "!".into(),
        Type::Inferred => "_".into(),
        Type::Constant(constant) => constant.to_string(),
        Type::Builtin(builtin) => builtin
            .rust_name()
            .map_or_else(|| format!("{builtin:?}"), Into::into),
        Type::Parameter(index) => parameters
            .iter()
            .find(|parameter| parameter.index() == *index)
            .map_or_else(|| format!("?{index}"), |parameter| parameter.name().into()),
        Type::Nominal {
            definition,
            arguments,
        } => {
            let name = names(definition).unwrap_or_else(|| {
                let prefix = definition.as_bytes()[..4]
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>();
                format!("#{prefix}")
            });
            if arguments.is_empty() {
                name
            } else {
                format!("{name}<{}>", list(arguments))
            }
        }
        Type::Script {
            path, arguments, ..
        } if arguments.is_empty() => path.to_string(),
        Type::Script {
            path, arguments, ..
        } => format!("{path}<{}>", list(arguments)),
        Type::Tuple(members) => format!("({})", list(members)),
        Type::Option(element) => format!("Option<{}>", write(element)),
        Type::Result(ok, err) => format!("Result<{}, {}>", write(ok), write(err)),
        Type::Borrowed { mutable, ty } => {
            format!("&{}{}", if *mutable { "mut " } else { "" }, write(ty))
        }
        Type::Range(element) => format!("Range<{}>", write(element)),
        Type::Sequence {
            element,
            length: Some(length),
            ..
        } => format!("[{}; {length}]", write(element)),
        Type::Sequence {
            element,
            owned: true,
            ..
        } => format!("Vec<{}>", write(element)),
        Type::Sequence { element, .. } => format!("&[{}]", write(element)),
        Type::ConstArray { element, parameter } => {
            let length = parameters
                .iter()
                .find(|declared| declared.index() == *parameter)
                .map_or_else(
                    || format!("?{parameter}"),
                    |declared| declared.name().into(),
                );
            format!("[{}; {length}]", write(element))
        }
        Type::FunctionItem { input, output } => {
            format!("fn({}) -> {}", write(input), write(output))
        }
        Type::ProfileMessage { payload, .. } => write(payload),
        Type::Projection {
            base,
            principal,
            name,
        } => {
            let principal = names(principal).unwrap_or_else(|| {
                let prefix = principal.as_bytes()[..4]
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>();
                format!("#{prefix}")
            });
            format!("<{} as {principal}>::{name}", write(base))
        }
        Type::Object(object) => {
            use rawr_identity::object::Pointer;
            let principal = object.principal();
            let mut name = names(principal).unwrap_or_else(|| {
                let prefix = principal.as_bytes()[..4]
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>();
                format!("#{prefix}")
            });
            let mut arguments = object.arguments().iter().map(write).collect::<Vec<_>>();
            for binding in object.bindings() {
                arguments.push(format!("{} = {}", binding.name(), write(binding.ty())));
            }
            if !arguments.is_empty() {
                name = format!("{name}<{}>", arguments.join(", "));
            }
            match object.pointer() {
                Pointer::Lasting => format!("&'static dyn {name}"),
                Pointer::Shared => format!("&dyn {name}"),
                Pointer::Mutable => format!("&mut dyn {name}"),
                Pointer::Boxed => format!("Box<dyn {name}>"),
                Pointer::Pinned => format!("Pin<Box<dyn {name}>>"),
                Pointer::Rc => format!("Rc<dyn {name}>"),
                Pointer::Arc => format!("Arc<dyn {name}>"),
                Pointer::StandIn => format!("impl {name}"),
            }
        }
    }
}

/// An opaque type a facade declares: its path, its definition, the names
/// of its parameters, and the associated types it binds.
type OpaqueType = (
    String,
    rawr_identity::Definition,
    Box<[ImmutableString]>,
    Box<[host::type_def::Associated]>,
);

/// The opaque `impl Trait` types the facade's functions and methods give:
/// each one's path beside each function that gives it, its definition,
/// and its type parameters, named as the function's parameters its
/// arguments are, so its members' signatures name them.
fn opaque_types(
    identities: &std::collections::BTreeSet<[u8; 32]>,
    facade: &Facade<'_>,
) -> Vec<OpaqueType> {
    fn walk<'t>(
        ty: &'t representability::convert::Type,
        opaque: &std::collections::BTreeSet<[u8; 32]>,
        found: &mut Vec<(
            rawr_identity::Definition,
            &'t [representability::convert::Type],
        )>,
    ) {
        use representability::convert::Type;
        match ty {
            Type::Nominal {
                definition,
                arguments,
            } => {
                if opaque.contains(definition.as_bytes()) {
                    found.push((*definition, arguments));
                }
                for argument in arguments {
                    walk(argument, opaque, found);
                }
            }
            Type::Option(inner)
            | Type::Borrowed { ty: inner, .. }
            | Type::Range(inner)
            | Type::Sequence { element: inner, .. } => walk(inner, opaque, found),
            Type::Result(ok, err) => {
                walk(ok, opaque, found);
                walk(err, opaque, found);
            }
            Type::Tuple(members) => {
                for member in members {
                    walk(member, opaque, found);
                }
            }
            _ => {}
        }
    }
    // So is the opaque type a trait method's type parameter is, which the
    // function beside the trait's methods over its `Self` gives
    // (`surface::opaque::parameter_name`).
    let mut opaque = std::borrow::Cow::Borrowed(identities);
    for (path, associated) in &facade.self_members {
        if let Representability::Function(plan) = associated.representability()
            && rawr_import_vocabulary::surface::opaque::is_parameter(path)
            && let representability::convert::Type::Nominal { definition, .. } =
                plan.signature().output()
            && !opaque.contains(definition.as_bytes())
        {
            opaque.to_mut().insert(*definition.as_bytes());
        }
    }
    if opaque.is_empty() {
        return Vec::new();
    }
    let mut types: Vec<OpaqueType> = Vec::new();
    // `served` says whether the type declared at a path already serves this
    // one: a member's output only names a type, so one declared anywhere
    // does; a type's method's output has members reached through each path
    // to the type, so only one declared beside the method over a trait's
    // `Self` does, as the runner's facade declares them.
    let mut visit = |path: &str,
                     outcome: rawr_import_model::classify::Outcome<'_>,
                     served: fn(&str) -> bool| {
        let signature = match outcome.representability() {
            Representability::Function(plan) => plan.signature(),
            Representability::FunctionItem(plan) => plan.signature(),
            Representability::Invocation(plan) => plan.signature(),
            Representability::Method(plan) => plan.signature(),
            _ => return,
        };
        let mut found = Vec::new();
        walk(signature.output(), &opaque, &mut found);
        // Declared beside each path to the function, which its members
        // are reached through.
        for (index, (definition, arguments)) in found.into_iter().enumerate() {
            let path = rawr_import_vocabulary::surface::opaque::path(path, index);
            if types.iter().any(|(known, declared, ..)| {
                *known == path || (*declared == definition && served(known))
            }) {
                continue;
            }
            let names = arguments
                .iter()
                .enumerate()
                .map(|(position, argument)| match argument {
                    representability::convert::Type::Parameter(index) => signature
                        .parameters()
                        .iter()
                        .find(|parameter| parameter.index() == *index)
                        .map_or_else(
                            || format!("T{position}").into_boxed_str(),
                            |parameter| parameter.name().into(),
                        ),
                    _ => format!("T{position}").into_boxed_str(),
                })
                .collect();
            // The associated types it binds, each one of its arguments.
            let bound = signature
                .opaques()
                .iter()
                .find(|opaque| opaque.definition() == definition.as_bytes())
                .map_or(&[][..], |opaque| opaque.associated());
            let names = rawr_import_vocabulary::surface::opaque::parameters(names, bound)
                .iter()
                .map(|name| ImmutableString::from(&**name))
                .collect();
            let associated = bound
                .iter()
                .map(|(associated, position)| {
                    (
                        associated.trait_identity(),
                        ImmutableString::from(associated.name()),
                        *position as usize,
                    )
                })
                .collect();
            types.push((path, definition, names, associated));
        }
    };
    for entry in &facade.entries {
        visit(&entry.relative, entry.outcome, |_| false);
    }
    // A trait's method over its `Self` is a function of its own
    // (`surface::member`), as the runner's facade declares it.
    for (path, associated) in &facade.self_members {
        visit(path, *associated, |_| false);
    }
    for (path, member) in &facade.opaque_members {
        visit(path, *member, |_| true);
    }
    // A member's opaque output is declared in its owner's module, as
    // `image::io::__rawr_opaque_Reader__into_decoder` for `Reader`'s
    // `into_decoder`: a type or a function is no module to declare it in.
    // Each path to the type declares it, as `next` of the iterator a type's
    // method gives is reached through each.
    for entry in &facade.entries {
        let mut seen = std::collections::HashMap::<&str, usize>::new();
        for associated in entry
            .outcome
            .implementations()
            .flat_map(rawr_import_model::classify::ImplementationOutcome::associated)
        {
            let count = seen.entry(associated.name()).or_default();
            let sibling = *count;
            *count += 1;
            visit(
                &rawr_import_vocabulary::surface::opaque::inherent_owner(
                    &entry.relative,
                    associated.name(),
                    sibling,
                ),
                associated,
                rawr_import_vocabulary::surface::member::declared,
            );
        }
    }
    types
}

/// Whether every imported type `ty` names is declared.
fn ty_ok(
    ty: &representability::convert::Type,
    declared: &std::collections::BTreeSet<rawr_identity::Definition>,
) -> bool {
    use representability::convert::Type;
    match ty {
        Type::Nominal {
            definition,
            arguments,
        } => {
            (declared.contains(definition)
                || rawr_import_vocabulary::surface::identity::is_projected(definition.as_bytes())
                || *definition == rawr_import_vocabulary::surface::identity::callable())
                && arguments.iter().all(|ty| ty_ok(ty, declared))
        }
        Type::FunctionItem { input, output } | Type::Result(input, output) => {
            ty_ok(input, declared) && ty_ok(output, declared)
        }
        Type::Option(element)
        | Type::Borrowed { ty: element, .. }
        | Type::Range(element)
        | Type::Sequence { element, .. }
        | Type::ConstArray { element, .. } => ty_ok(element, declared),
        Type::Tuple(members)
        | Type::Script {
            arguments: members, ..
        } => members.iter().all(|ty| ty_ok(ty, declared)),
        Type::ProfileMessage { payload, .. } => ty_ok(payload, declared),
        // Its trait is the facade's trait header's.
        Type::Object(object) => object.types().all(|ty| ty_ok(ty, declared)),
        Type::Projection { base, .. } => ty_ok(base, declared),
        Type::Inferred | Type::Constant(_) => true,
        Type::Unit | Type::Never | Type::Builtin(_) | Type::Parameter(_) => true,
    }
}

/// A generic item Rawr calls directly: every parameter a type, none a
/// callable (those are function-item operands).
fn callable_generic(plan: &representability::callable::Item) -> bool {
    let kinds = match plan.class() {
        // A script function fills each callable parameter as a slot,
        // as `iced::run(update, view)` takes them (D594).
        None if !plan.crossings().is_empty() => {
            plan.signature().parameters().iter().all(|parameter| {
                matches!(
                    parameter.kind(),
                    representability::signature::Kind::Type
                        | representability::signature::Kind::Future
                        | representability::signature::Kind::Callable
                        | representability::signature::Kind::Constant
                )
            })
        }
        // `F: Future` takes a script future (D527).
        // A const parameter a call's argument gives, as an array's length
        // gives `N` (#1330).
        None => plan.signature().parameters().iter().all(|parameter| {
            matches!(
                parameter.kind(),
                representability::signature::Kind::Type
                    | representability::signature::Kind::Future
                    | representability::signature::Kind::Constant
            )
        }),
        // `F: FnOnce(..) -> R`, as `spawn_blocking` takes: a script closure
        // runs there (D513.7 b). `F: Fn(..) -> R + 'static`, as Freya's
        // `AppComponent` holds, may call it again, and so may
        // `F: FnMut(..) -> R + 'static`, as Freya's `EventHandler` holds.
        // A closure that takes a `&mut` borrow, as iced's `Path::new(impl
        // FnOnce(&mut Builder))` gives one, is described by its crossing,
        // as it is for a generic type's `Cache::draw`. An `Fn` or `FnMut`
        // with no `'static` bound, as image's `ImageBuffer::from_fn(w, h,
        // |x, y| ..)` takes, is borrowed for the call alone.
        Some(
            rawr_import_vocabulary::surface::callable::Class::Once(_)
            | rawr_import_vocabulary::surface::callable::Class::Shared(_)
            | rawr_import_vocabulary::surface::callable::Class::Mutable(_)
            | rawr_import_vocabulary::surface::callable::Class::Borrowed(_),
        ) => plan.call().is_some() || !plan.crossings().is_empty(),
    };
    kinds && writes_declared(plan.signature(), plan.call(), plan.crossings())
}

/// Whether the binding of `signature`, with a script closure (`call`) or a
/// script function's slots (`crossings`) for its callables, names only the
/// type parameters it declares. A signature declares only its type
/// parameters and writes each filled callable as the closure's type. The
/// classifier keeps items that break this when it can't name what a
/// callable takes or gives, as tokio's `MappedMutexGuard::map` and cosmic
/// text's `with_buffer_mut` are, or when a closure gives a future parameter,
/// as warp's `Ws::on_upgrade(F) where F: FnOnce(WebSocket) -> U, U: Future`
/// does. Such an item has no binding (T313).
fn writes_declared(
    signature: &representability::signature::Signature,
    call: Option<&representability::callable::Call>,
    crossings: &[representability::callable::Call],
) -> bool {
    use representability::convert::Type;
    use representability::signature::Kind;

    fn declared(ty: &Type, parameters: &[representability::signature::Parameter]) -> bool {
        match ty {
            Type::Parameter(index) => parameters
                .iter()
                .find(|parameter| parameter.index() == *index)
                .is_none_or(|parameter| parameter.kind() == Kind::Type),
            // `N` among a type's arguments, as `&Buf<N>` takes it: a const
            // parameter whose value the call's argument gives.
            Type::Nominal { arguments, .. } => arguments.iter().all(|ty| match ty {
                Type::Parameter(index) => parameters
                    .iter()
                    .find(|parameter| parameter.index() == *index)
                    .is_none_or(|parameter| {
                        matches!(parameter.kind(), Kind::Type | Kind::Constant)
                    }),
                ty => declared(ty, parameters),
            }),
            Type::Tuple(arguments) | Type::Script { arguments, .. } => {
                arguments.iter().all(|ty| declared(ty, parameters))
            }
            Type::Option(element)
            | Type::Borrowed { ty: element, .. }
            | Type::Range(element)
            | Type::Sequence { element, .. }
            | Type::ProfileMessage {
                payload: element, ..
            }
            | Type::Projection { base: element, .. } => declared(element, parameters),
            // A const length a call's argument gives (#1330).
            Type::ConstArray { element, parameter } => {
                parameters.iter().any(|declared| {
                    declared.index() == *parameter && declared.kind() == Kind::Constant
                }) && declared(element, parameters)
            }
            Type::Result(first, second)
            | Type::FunctionItem {
                input: first,
                output: second,
            } => declared(first, parameters) && declared(second, parameters),
            Type::Object(object) => object.types().all(|ty| declared(ty, parameters)),
            Type::Unit | Type::Never | Type::Builtin(_) | Type::Inferred | Type::Constant(_) => {
                true
            }
        }
    }

    let parameters = signature.parameters();
    let calls = || call.into_iter().chain(crossings);
    let filled = parameters
        .iter()
        .filter(|parameter| parameter.kind() == Kind::Callable)
        .all(|parameter| calls().any(|call| call.parameter() == parameter.index()));
    // An input a closure fills, a borrow of one, or an `Option` of the one
    // Rawr makes, is written as the closure's type (`callable_signature`):
    // a trait's `&self` method over a callable `Self` borrows the function
    // that fills it, as `UpdateFn::update` of a blanket impl over `Fn`.
    let closure = |input: &Type| {
        calls().any(|filled| match input {
            Type::Borrowed { ty, .. } => **ty == Type::Parameter(filled.parameter()),
            input => *input == Type::Parameter(filled.parameter()),
        }) || call.is_some_and(|call| {
            matches!(input, Type::Option(inner)
                if **inner == Type::Parameter(call.parameter()))
        })
    };
    filled
        && signature
            .inputs()
            .iter()
            .filter(|input| !closure(input))
            .chain([signature.output()])
            .all(|ty| declared(ty, parameters))
        && calls().all(|call| {
            call.inputs()
                .iter()
                .chain([call.output()])
                .all(|ty| declared(ty, parameters))
        })
}

fn unqualified_path_bytes(path: &str) -> Option<usize> {
    let segments = path.split("::").count();
    let strings = path
        .split("::")
        .try_fold(0_usize, |bytes, segment| bytes.checked_add(segment.len()))?;
    segments
        .checked_mul(std::mem::size_of::<ImmutableString>())?
        .checked_add(strings)
}

impl Types {
    fn convert(
        &self,
        ty: &representability::convert::Type,
        parameters: &[representability::signature::Parameter],
        allocation: &mut rawr_import_model::contract::Allocation,
    ) -> Result<host::type_ref::Type, Error> {
        let (items, bytes) = type_usage(ty, parameters)?;
        allocation.retain(items, bytes)?;
        Self::convert_charged(ty, parameters)
    }

    /// An item's input. A `&str` or `&'static str` is a shared reference to
    /// the string, as rustc sees it, so it stays apart from a `String`
    /// input: iced's `Id::from` has both, and the argument picks one.
    fn convert_input(
        &self,
        ty: &representability::convert::Type,
        parameters: &[representability::signature::Parameter],
        allocation: &mut rawr_import_model::contract::Allocation,
    ) -> Result<host::type_ref::Type, Error> {
        let (items, bytes) = type_usage(ty, parameters)?;
        allocation.retain(items, bytes)?;
        Self::item_input(ty, parameters)
    }

    /// `convert_input` of a charged type. A `Cow<'a, str>` input is std's
    /// `Cow<str>`, apart from a `String` and a `&str`: `From<String>`,
    /// `From<&'a str>` and `From<Cow<'a, str>>` of one type are three forms
    /// an argument picks, as rustc's impl selection has them (#1390).
    fn item_input(
        ty: &representability::convert::Type,
        parameters: &[representability::signature::Parameter],
    ) -> Result<host::type_ref::Type, Error> {
        use representability::convert::{Builtin, Type};
        if matches!(ty, Type::Builtin(Builtin::Text)) {
            return Ok(host::type_ref::Type::builtin(host::type_ref::Builtin::Text));
        }
        Self::input_charged(ty, parameters)
    }

    /// `item_input` of a type other than `Cow<str>`. A `&str` that an
    /// input holds, as a future's `Option<&str>` or `(&str, &Index)`
    /// does, is a borrow there too (#677).
    fn input_charged(
        ty: &representability::convert::Type,
        parameters: &[representability::signature::Parameter],
    ) -> Result<host::type_ref::Type, Error> {
        use representability::convert::{Builtin, Type};
        Ok(match ty {
            Type::Builtin(Builtin::Str | Builtin::StaticStr) => {
                host::type_ref::Type::reference(false, Self::convert_charged(ty, parameters)?)
            }
            Type::Option(element) => {
                host::type_ref::Type::option(Self::input_charged(element, parameters)?)
            }
            Type::Tuple(members) => host::type_ref::Type::tuple(
                members
                    .iter()
                    .map(|member| Self::input_charged(member, parameters))
                    .collect::<Result<Vec<_>, _>>()?,
            )?,
            // A shared borrow of a tuple that holds borrows, as log's
            // `&(&str, &'static str, ..)`: a borrow of the tuple of what
            // each lends.
            Type::Borrowed { mutable: false, ty } if matches!(**ty, Type::Tuple(_)) => {
                host::type_ref::Type::reference(false, Self::input_charged(ty, parameters)?)
            }
            _ => Self::convert_charged(ty, parameters)?,
        })
    }

    fn convert_charged(
        ty: &representability::convert::Type,
        parameters: &[representability::signature::Parameter],
    ) -> Result<host::type_ref::Type, Error> {
        use representability::convert::{Builtin, Type};
        Ok(match ty {
            Type::Inferred => unreachable!("a crate item's signature names no inferred type"),
            // A private field's projection, by its trait's identity
            // (D1197.3).
            Type::Projection {
                base,
                principal,
                name,
            } => host::type_ref::Type::projection(
                Self::convert_charged(base, parameters)?,
                *principal.as_bytes(),
                ImmutableString::from(&**name),
            ),
            // A crate's trait object, named by its trait's identity (D872),
            // its bindings after its arguments (D1142.4).
            Type::Object(object) => host::type_ref::Type::object(
                object.pointer(),
                *object.principal().as_bytes(),
                object
                    .arguments()
                    .iter()
                    .chain(object.bindings().iter().map(|binding| binding.ty()))
                    .map(|argument| Self::convert_charged(argument, parameters))
                    .collect::<Result<Box<[_]>, _>>()?,
                object
                    .bindings()
                    .iter()
                    .map(|binding| ImmutableString::from(binding.name()))
                    .collect(),
                object.auto().into(),
            ),
            Type::Unit => host::type_ref::Type::unit(),
            Type::Never => host::type_ref::Type::builtin(host::type_ref::Builtin::Never),
            Type::Constant(constant) => host::type_ref::Type::constant(constant.as_ref().into()),
            Type::Builtin(builtin) => host::type_ref::Type::builtin(match builtin {
                Builtin::Bool => host::type_ref::Builtin::Bool,
                Builtin::Char => host::type_ref::Builtin::Char,
                Builtin::F64 => host::type_ref::Builtin::F64,
                Builtin::I64 => host::type_ref::Builtin::I64,
                Builtin::InclusiveRange => host::type_ref::Builtin::InclusiveRange,
                Builtin::String | Builtin::Str | Builtin::StaticStr | Builtin::Text => {
                    host::type_ref::Builtin::String
                }
                Builtin::Arguments => host::type_ref::Builtin::Arguments,
                Builtin::I8 => host::type_ref::Builtin::I8,
                Builtin::I16 => host::type_ref::Builtin::I16,
                Builtin::I32 => host::type_ref::Builtin::I32,
                Builtin::Isize => host::type_ref::Builtin::Isize,
                Builtin::U8 => host::type_ref::Builtin::U8,
                Builtin::U16 => host::type_ref::Builtin::U16,
                Builtin::U32 => host::type_ref::Builtin::U32,
                Builtin::U64 => host::type_ref::Builtin::U64,
                Builtin::Usize => host::type_ref::Builtin::Usize,
                Builtin::F32 => host::type_ref::Builtin::F32,
            }),
            Type::Parameter(index) => {
                let parameter = parameters
                    .iter()
                    .find(|parameter| parameter.index() == *index)
                    .expect("a type parameter's index names a declared parameter");
                host::type_ref::Type::parameter(parameter.name())?
            }
            Type::Nominal {
                definition,
                arguments,
            } => {
                let mut converted = Vec::new();
                converted
                    .try_reserve_exact(arguments.len())
                    .map_err(|_| Error::Allocation)?;
                for argument in arguments {
                    converted.push(Self::convert_charged(argument, parameters)?);
                }
                // A program with no host profile: a Rust future is the
                // core's future (D513.3), and std's `Duration` and `Instant`
                // Rawr's own.
                if let Some(path) = core_future_type(definition.as_bytes()) {
                    let future = rawr_runtime::future::facade::definition()?.export_type(path)?;
                    return Ok(host::type_ref::Type::external(future, converted)?);
                }
                // A program's iterator where a crate takes one, as
                // itertools' `cartesian_product(self, other: J)`: an iterator
                // of its item, which a program's iterator fills, as it is in
                // the `Product<Self, J::IntoIter>` the call gives.
                if *definition == rawr_import_vocabulary::surface::identity::iterator()
                    && converted.len() == 1
                    && let Some(item) = converted.pop()
                {
                    return Ok(host::type_ref::Type::iterator(item));
                }
                // A script closure where a signature names its type, as
                // iced's `Widget::map` gives `Map<Self, F, Message>`: the
                // closure's type, as the input that takes it is (T417).
                if *definition == rawr_import_vocabulary::surface::identity::callable() {
                    let (output, inputs) = arguments
                        .split_last()
                        .expect("a type parameter's index names a declared parameter");
                    let input = match inputs {
                        [] => host::type_ref::Type::unit(),
                        [single] => Self::convert_charged(single, parameters)?,
                        many => host::type_ref::Type::tuple(
                            many.iter()
                                .map(|ty| Self::convert_charged(ty, parameters))
                                .collect::<Result<Vec<_>, _>>()?,
                        )?,
                    };
                    return Ok(host::type_ref::Type::callable(
                        input,
                        Self::convert_charged(output, parameters)?,
                    ));
                }
                // std's `Cell`, `RefCell` or `Mutex`: rawr's cell of that
                // kind, which an owned value moves into and out of
                // (D1139.1).
                if let Some(kind) =
                    rawr_import_vocabulary::surface::identity::std_cell(definition.as_bytes())
                    && converted.len() == 1
                    && let Some(element) = converted.pop()
                {
                    return Ok(host::type_ref::Type::cell(kind, element));
                }
                // std's `PathBuf`, `io::Error` and the others Rawr's std
                // holds as their Rust values: Rawr's std's own type.
                if let Some(path) =
                    rawr_import_vocabulary::surface::identity::std_path(definition.as_bytes())
                {
                    let std = rawr_runtime::std_facade::definition().export_type(path)?;
                    return Ok(host::type_ref::Type::external(std, converted)?);
                }
                if *definition == rawr_import_vocabulary::surface::identity::duration()
                    && converted.is_empty()
                {
                    return Ok(host::type_ref::Type::builtin(
                        host::type_ref::Builtin::Duration,
                    ));
                }
                if *definition == rawr_import_vocabulary::surface::identity::instant()
                    && converted.is_empty()
                {
                    return Ok(host::type_ref::Type::builtin(
                        host::type_ref::Builtin::Instant,
                    ));
                }
                // core's `RangeInclusive<T>`: Rawr's range of `T`'s kind of
                // number.
                if *definition == rawr_import_vocabulary::surface::identity::range_inclusive()
                    && converted.len() == 1
                    && let Some(element) = converted.pop()
                {
                    return Ok(host::type_ref::Type::range_inclusive_of(element));
                }
                // alloc's `Box<T>`: rawr's `Box` (D711 step 5).
                if *definition == rawr_import_vocabulary::surface::identity::boxed()
                    && converted.len() == 1
                    && let Some(element) = converted.pop()
                {
                    return Ok(host::type_ref::Type::boxed(element));
                }
                // A thread's `JoinHandle<T>` a crate gives: rawr's (#1266).
                if *definition == rawr_import_vocabulary::surface::identity::join_handle()
                    && converted.len() == 1
                    && let Some(element) = converted.pop()
                {
                    return Ok(host::type_ref::Type::join_handle(element));
                }
                // std's map or set: rawr's of its kind (#777).
                if let Some(kind) =
                    rawr_import_vocabulary::surface::identity::keyed_kind(definition.as_bytes())
                {
                    return Ok(host::type_ref::Type::keyed(
                        kind,
                        std::mem::take(&mut converted).into_boxed_slice(),
                    ));
                }
                // alloc's `Rc<T>` or `Arc<T>` of a crate's type: rawr's,
                // standing for the crate's own pointer (#775).
                if let Some(arc) =
                    rawr_import_vocabulary::surface::identity::counter(definition.as_bytes())
                    && converted.len() == 1
                    && let Some(element) = converted.pop()
                {
                    return Ok(host::type_ref::Type::counted(arc, element));
                }
                // alloc's `Weak<T>`: rawr's (#2810).
                if let Some(arc) =
                    rawr_import_vocabulary::surface::identity::weak_counter(definition.as_bytes())
                    && converted.len() == 1
                    && let Some(element) = converted.pop()
                {
                    return Ok(host::type_ref::Type::weak(arc, element));
                }
                host::type_ref::Type::imported_boxed(
                    imported_identity(*definition),
                    converted.into_boxed_slice(),
                )
            }
            Type::FunctionItem { input, output } => host::type_ref::Type::imported_function_item(
                Self::convert_charged(input, parameters)?,
                Self::convert_charged(output, parameters)?,
            ),
            Type::ProfileMessage { payload, .. } => Self::convert_charged(payload, parameters)?,
            Type::Option(element) => {
                host::type_ref::Type::option(Self::convert_charged(element, parameters)?)
            }
            Type::Borrowed { mutable, ty } => {
                host::type_ref::Type::reference(*mutable, Self::convert_charged(ty, parameters)?)
            }
            Type::Range(element) => {
                host::type_ref::Type::range(Self::convert_charged(element, parameters)?)
            }
            Type::Result(ok, err) => host::type_ref::Type::result(
                Self::convert_charged(ok, parameters)?,
                Self::convert_charged(err, parameters)?,
            ),
            Type::Sequence {
                element,
                length: Some(length),
                ..
            } => host::type_ref::Type::array(
                Self::convert_charged(element, parameters)?,
                usize::try_from(*length).expect("an array length fits in usize"),
            ),
            // A crate's `[T]`, whose elements a call copies, or its `Vec<T>`.
            // `&[&'static str]`: a slice of `&str`.
            Type::Sequence {
                element,
                owned: false,
                ..
            } if matches!(**element, Type::Builtin(Builtin::Str | Builtin::StaticStr)) => {
                host::type_ref::Type::slice(Self::input_charged(element, parameters)?)
            }
            Type::Sequence {
                element,
                owned: false,
                ..
            } => host::type_ref::Type::slice(Self::convert_charged(element, parameters)?),
            Type::Sequence { element, .. } => {
                host::type_ref::Type::vec(Self::convert_charged(element, parameters)?)
            }
            Type::ConstArray { element, parameter } => {
                let length = parameters
                    .iter()
                    .find(|declared| declared.index() == *parameter)
                    .expect("an array's length names a declared parameter");
                host::type_ref::Type::array_of_length(
                    Self::convert_charged(element, parameters)?,
                    length.name().into(),
                )
            }
            Type::Tuple(members) => host::type_ref::Type::tuple(
                members
                    .iter()
                    .map(|member| Self::convert_charged(member, parameters))
                    .collect::<Result<Vec<_>, _>>()?,
            )?,
            // A script type's proxy fills a call's instance; no Rust
            // declaration names one (D594).
            Type::Script { .. } => unreachable!("no crate declaration names a program's type"),
        })
    }
}

/// What the type that fills an imported type parameter must implement: the
/// derivable std traits its bounds name, which a script type filling it as
/// `Value` is checked for (review 3), and `Iterator`, which an array
/// doesn't fill (E0277). `Copy` and `Eq` bring the traits they extend.
pub(crate) fn requirements(bounds: &[Box<str>]) -> Vec<capability::Kind> {
    let mut kinds = Vec::new();
    for name in bounds {
        let kind = match &**name {
            "Iterator" => Some(capability::Kind::Iterator),
            name => capability::Kind::from_derive(name),
        };
        let Some(kind) = kind else {
            continue;
        };
        let implied = match kind {
            capability::Kind::Copy => Some(capability::Kind::Clone),
            capability::Kind::Eq => Some(capability::Kind::PartialEq),
            _ => None,
        };
        for kind in [Some(kind), implied].into_iter().flatten() {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
    }
    kinds
}

fn signature(
    types: &Types,
    signature: &representability::signature::Signature,
    allocation: &mut rawr_import_model::contract::Allocation,
) -> Result<host::signature::Definition, Error> {
    signature_with(types, signature, None, allocation)
}

/// `signature`, with `receiver` as its first input when given.
fn signature_with(
    types: &Types,
    signature: &representability::signature::Signature,
    receiver: Option<host::type_ref::Type>,
    allocation: &mut rawr_import_model::contract::Allocation,
) -> Result<host::signature::Definition, Error> {
    let bytes = signature.parameters().iter().try_fold(
        std::mem::size_of::<host::signature::Definition>(),
        |bytes, parameter| {
            bytes
                .checked_add(parameter.name().len())?
                .checked_add(parameter.renamed().map_or(0, str::len))
        },
    );
    let items = signature
        .parameters()
        .len()
        .checked_add(signature.inputs().len())
        .and_then(|items| items.checked_add(1));
    allocation.retain_checked(items, bytes)?;
    let mut builder = host::signature::Builder::new();
    declare_parameters(&mut builder, signature)?;
    if let Some(receiver) = receiver {
        builder.try_parameter(receiver)?;
    }
    for input in signature.inputs() {
        builder.try_parameter(types.convert_input(input, signature.parameters(), allocation)?)?;
    }
    builder.output(types.convert(signature.output(), signature.parameters(), allocation)?);
    if let Some(instance) = fixed_instance(types, signature, allocation)? {
        builder.instance(instance);
    }
    relations(types, &mut builder, signature)?;
    Ok(builder.finish())
}

/// The signature's type parameters, and its const parameters as the
/// lengths a call's arguments give (#1330).
fn declare_parameters(
    builder: &mut host::signature::Builder,
    signature: &representability::signature::Signature,
) -> Result<(), Error> {
    for parameter in signature.parameters() {
        match parameter.kind() {
            representability::signature::Kind::Type => {
                builder.type_parameter(parameter.name(), &requirements(parameter.bounds()))?;
            }
            representability::signature::Kind::Constant => {
                builder.type_parameter(parameter.name(), &[])?;
                builder.length(parameter.name().into())?;
            }
            representability::signature::Kind::Callable
            | representability::signature::Kind::Future => continue,
        }
        if let Some(shown) = parameter.renamed() {
            builder.shown(parameter.name().into(), shown.into())?;
        }
        if let Some(outlived) = parameter.outlived() {
            let outlived = match outlived {
                representability::signature::Outlived::Static => host::signature::Outlived::Static,
                representability::signature::Outlived::Parameter => {
                    host::signature::Outlived::Parameter
                }
            };
            builder.outlived(parameter.name().into(), outlived)?;
        }
    }
    Ok(())
}

/// The signature's relations, each a relation of `builder`'s, each case
/// list converted once in `types` for every signature that names it.
fn relations(
    types: &Types,
    builder: &mut host::signature::Builder,
    signature: &representability::signature::Signature,
) -> Result<(), Error> {
    let parameters = signature.parameters();
    let pattern = |ty: &representability::convert::Type| converted_pattern(ty, parameters);
    let mut converted = types
        .cases
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let cases::Converted {
        relations,
        projections,
    } = &mut *converted;
    for source in signature.relations() {
        let Some(parameter) = parameters
            .iter()
            .find(|parameter| parameter.index() == source.parameter())
        else {
            continue;
        };
        let Ok(cases) = relations.convert(source.shared_cases(), parameters, || {
            Ok::<_, std::convert::Infallible>(converted_cases(
                source.cases().iter().map(|case| {
                    let held = case
                        .projections()
                        .iter()
                        .filter_map(|projection| {
                            let Ok(cases) =
                                projections.convert(projection.shared_cases(), parameters, || {
                                    Ok::<_, std::convert::Infallible>(converted_projection_cases(
                                        projection.cases(),
                                        pattern,
                                    ))
                                });
                            converted_projection(
                                projection.ty(),
                                projection.value(),
                                cases,
                                projection.associated().map(|associated| {
                                    (associated.trait_identity(), associated.name())
                                }),
                                pattern,
                            )
                        })
                        .collect();
                    (case.this(), case.arguments(), held)
                }),
                pattern,
            ))
        });
        if let Some(relation) = relation(
            parameter.name(),
            source.arguments(),
            cases,
            source.trait_identity(),
            source
                .associated()
                .map(|associated| (associated.trait_identity(), associated.name())),
            source.std_trait(),
            source.is_exhaustive(),
            pattern,
        ) {
            builder.relation(relation)?;
        }
    }
    Ok(())
}

/// A relation's cases as host patterns, and whether a case that can't be
/// one was dropped.
#[derive(Clone)]
pub(crate) struct Cases {
    list: rawr_runtime::Shared<[host::signature::Case]>,
    dropped: bool,
}

/// Each of `cases`, its types made patterns by `pattern`, with its bounds
/// that fix an associated type: a case that can't be is dropped.
pub(crate) fn converted_cases<'a, T: 'a>(
    cases: impl Iterator<Item = (&'a T, &'a [T], Box<[host::signature::Projection]>)>,
    pattern: impl Fn(&T) -> Option<host::signature::Pattern>,
) -> Cases {
    let mut dropped = false;
    let list = cases
        .filter_map(|(this, implemented, projections)| {
            let case = (|| {
                Some(host::signature::Case::new(
                    pattern(this)?,
                    implemented
                        .iter()
                        .map(&pattern)
                        .collect::<Option<Box<[_]>>>()?,
                ))
            })();
            dropped |= case.is_none();
            Some(case?.with_projections(projections))
        })
        .collect();
    Cases { list, dropped }
}

/// A projection's cases as patterns: `None` when one of them can't be.
pub(crate) fn converted_projection_cases<T>(
    cases: &[(T, T)],
    pattern: impl Fn(&T) -> Option<host::signature::Pattern>,
) -> Option<rawr_runtime::Shared<[(host::signature::Pattern, host::signature::Pattern)]>> {
    cases
        .iter()
        .map(|(this, at)| Some((pattern(this)?, pattern(at)?)))
        .collect()
}

/// A case's bound `<ty as Trait>::Name == value` whose cases are `cases`:
/// `None` when `ty`, `value` or the cases can't be patterns.
pub(crate) fn converted_projection<T>(
    ty: &T,
    value: &T,
    cases: Option<rawr_runtime::Shared<[(host::signature::Pattern, host::signature::Pattern)]>>,
    associated: Option<([u8; 32], &str)>,
    pattern: impl Fn(&T) -> Option<host::signature::Pattern>,
) -> Option<host::signature::Projection> {
    Some(host::signature::Projection::new(
        pattern(ty)?,
        pattern(value)?,
        cases?,
        associated.map(|(identity, name)| (identity, name.into())),
    ))
}

/// A relation on `parameter` of `cases`, its trait arguments made patterns
/// by `pattern`: `None` when one of them can't be one. A relation without
/// cases, a trait or an associated type is none. Its cases are every impl
/// of its trait when `exhaustive` says the source's are and none was
/// dropped.
#[allow(clippy::too_many_arguments)]
pub(crate) fn relation<T>(
    parameter: &str,
    arguments: &[T],
    cases: Cases,
    trait_identity: Option<[u8; 32]>,
    associated: Option<([u8; 32], &str)>,
    std_trait: Option<&str>,
    exhaustive: bool,
    pattern: impl Fn(&T) -> Option<host::signature::Pattern>,
) -> Option<host::signature::Relation> {
    let arguments = arguments
        .iter()
        .map(&pattern)
        .collect::<Option<Box<[_]>>>()?;
    (!cases.list.is_empty() || trait_identity.is_some() || associated.is_some()).then(|| {
        host::signature::Relation::new(parameter, arguments, cases.list)
            .of_trait(trait_identity)
            .of_associated(associated.map(|(identity, name)| (identity, name.into())))
            .of_std(std_trait.map(Into::into))
            .of_exhaustive(exhaustive && !cases.dropped)
    })
}

/// A classified type as a relation's pattern.
fn converted_pattern(
    ty: &representability::convert::Type,
    parameters: &[representability::signature::Parameter],
) -> Option<host::signature::Pattern> {
    use host::signature::Pattern;
    use representability::convert::{Builtin, Type};
    use representability::signature::IMPL_PARAMETER;
    Some(match ty {
        Type::Unit => Pattern::Unit,
        Type::Parameter(index) if index & IMPL_PARAMETER != 0 => {
            Pattern::Variable(index & !IMPL_PARAMETER)
        }
        Type::Parameter(index) => Pattern::Parameter(
            parameters
                .iter()
                .find(|parameter| parameter.index() == *index)?
                .name()
                .into(),
        ),
        // A `&str` an implementation is for, as the program's string slice
        // is (#1678).
        Type::Builtin(Builtin::Str | Builtin::StaticStr) => {
            Pattern::Type(Types::input_charged(ty, parameters).ok()?)
        }
        Type::Builtin(builtin) => {
            Pattern::Builtin(host::type_ref::Builtin::primitive(builtin.rust_name()?)?)
        }
        Type::Range(element) => Pattern::Range(Box::new(converted_pattern(element, parameters)?)),
        Type::Option(element) => Pattern::Option(Box::new(converted_pattern(element, parameters)?)),
        Type::Tuple(members) => Pattern::Tuple(
            members
                .iter()
                .map(|member| converted_pattern(member, parameters))
                .collect::<Option<_>>()?,
        ),
        Type::Nominal { .. } | Type::Sequence { .. } | Type::Result(..)
            if !names_impl_parameter(ty) =>
        {
            if undeclared_parameter(ty, parameters).is_some() {
                return None;
            }
            Pattern::Type(Types::convert_charged(ty, parameters).ok()?)
        }
        // A crate type that names the impl's own parameters, as `Text<'a,
        // Theme, Renderer>` of `From<Text<..>> for Element<..>`: each is
        // named as the case's variable, as is a `Result` of them.
        Type::Nominal { .. } | Type::Sequence { .. } | Type::Result(..) => {
            let mut indices = Vec::new();
            impl_parameters(ty, &mut indices);
            let mut named = parameters.to_vec();
            for index in indices {
                named.push(representability::signature::Parameter::new(
                    index,
                    host::signature::case_variable(index & !IMPL_PARAMETER).into(),
                    representability::signature::Kind::Type,
                ));
            }
            if undeclared_parameter(ty, &named).is_some() {
                return None;
            }
            Pattern::Generic(Types::convert_charged(ty, &named).ok()?)
        }
        _ => return None,
    })
}

/// The indexes of the implementation's own type parameters `ty` names.
fn impl_parameters(ty: &representability::convert::Type, found: &mut Vec<u32>) {
    use representability::convert::Type;
    match ty {
        Type::Parameter(index) if index & representability::signature::IMPL_PARAMETER != 0 => {
            if !found.contains(index) {
                found.push(*index);
            }
        }
        Type::Nominal { arguments, .. }
        | Type::Tuple(arguments)
        | Type::Script { arguments, .. } => {
            for argument in arguments {
                impl_parameters(argument, found);
            }
        }
        Type::Option(element)
        | Type::Borrowed { ty: element, .. }
        | Type::Range(element)
        | Type::Sequence { element, .. } => impl_parameters(element, found),
        Type::Result(ok, err) => {
            impl_parameters(ok, found);
            impl_parameters(err, found);
        }
        _ => {}
    }
}

/// Whether `ty` names an implementation's own type parameter.
fn names_impl_parameter(ty: &representability::convert::Type) -> bool {
    use representability::convert::Type;
    match ty {
        Type::Parameter(index) => index & representability::signature::IMPL_PARAMETER != 0,
        Type::Inferred | Type::Constant(_) => false,
        Type::Unit | Type::Never | Type::Builtin(_) => false,
        Type::Nominal { arguments, .. }
        | Type::Tuple(arguments)
        | Type::Script { arguments, .. } => arguments.iter().any(names_impl_parameter),
        Type::Option(element)
        | Type::Borrowed { ty: element, .. }
        | Type::Range(element)
        | Type::Sequence { element, .. }
        | Type::ConstArray { element, .. } => names_impl_parameter(element),
        Type::Result(ok, err) => names_impl_parameter(ok) || names_impl_parameter(err),
        Type::FunctionItem { input, output } => {
            names_impl_parameter(input) || names_impl_parameter(output)
        }
        Type::ProfileMessage { payload, .. } | Type::Projection { base: payload, .. } => {
            names_impl_parameter(payload)
        }
        Type::Object(object) => object.types().any(names_impl_parameter),
    }
}

/// The parameters of `plan`'s signature its receiver's type arguments
/// give, in their order: an impl that fixes none of them leads its
/// signature with them, as it declares them, whatever it names them. An
/// impl that fixes some is reached at its own instance, which names them.
fn receiver_parameters(
    plan: &representability::callable::Invocation,
    allocation: &mut rawr_import_model::contract::Allocation,
) -> Result<Box<[ImmutableString]>, Error> {
    let signature = plan.signature();
    if signature.instance().is_some() {
        return Ok(Box::default());
    }
    let parameters = signature
        .parameters()
        .get(..plan.container_parameters())
        .unwrap_or_default();
    let bytes = parameters.iter().try_fold(0_usize, |bytes, parameter| {
        bytes.checked_add(parameter.name().len())
    });
    allocation.retain_checked(Some(parameters.len()), bytes)?;
    Ok(parameters
        .iter()
        .map(|parameter| ImmutableString::from(parameter.name()))
        .collect())
}

/// The signature of a generic item whose callable parameter takes a script
/// closure: that parameter is the closure's type, `Fn(..) -> R` of its
/// bound's inputs and output (D513.7 b).
fn callable_signature(
    types: &Types,
    signature: &representability::signature::Signature,
    call: Option<&representability::callable::Call>,
    crossings: &[representability::callable::Call],
    allocation: &mut rawr_import_model::contract::Allocation,
) -> Result<host::signature::Definition, Error> {
    if call.is_none() && crossings.is_empty() {
        return self::signature(types, signature, allocation);
    }
    let mut builder = host::signature::Builder::new();
    declare_parameters(&mut builder, signature)?;
    // A script function fills each callable parameter as a slot (D594).
    if !crossings.is_empty() {
        builder.crossing();
    }
    // A function pointer input takes only a script function's own slot.
    for (position, input) in signature.inputs().iter().enumerate() {
        if crossings.iter().any(|crossing| {
            crossing.pointer()
                && *input == representability::convert::Type::Parameter(crossing.parameter())
        }) && let Ok(position) = u32::try_from(position)
        {
            builder.slotted(position);
        }
    }
    let convert = |ty: &representability::convert::Type,
                   allocation: &mut rawr_import_model::contract::Allocation| {
        types.convert(ty, signature.parameters(), allocation)
    };
    let closure = |call: &representability::callable::Call,
                   allocation: &mut rawr_import_model::contract::Allocation|
     -> Result<host::type_ref::Type, Error> {
        let input = match call.inputs() {
            [] => host::type_ref::Type::unit(),
            [single] => convert(single, allocation)?,
            many => host::type_ref::Type::tuple(
                many.iter()
                    .map(|ty| convert(ty, allocation))
                    .collect::<Result<Vec<_>, _>>()?,
            )?,
        };
        Ok(host::type_ref::Type::callable(
            input,
            convert(call.output(), allocation)?,
        ))
    };
    for input in signature.inputs() {
        let found = crossings
            .iter()
            .chain(call)
            .find(|call| *input == representability::convert::Type::Parameter(call.parameter()));
        // An `Option` of the closure Rawr makes, as `on_toggle_maybe` takes.
        let optional = call.filter(|call| {
            matches!(input, representability::convert::Type::Option(inner)
                if **inner == representability::convert::Type::Parameter(call.parameter()))
        });
        // A borrow of the closure, as a borrowed callable's object is read
        // (`&mut dyn FnMut(..)` of iced's `Operation::traverse`), or of the
        // function a trait's `&self` method over a callable `Self` takes.
        let borrowed = call
            .into_iter()
            .chain(crossings)
            .find_map(|call| match input {
                representability::convert::Type::Borrowed { mutable, ty }
                    if **ty == representability::convert::Type::Parameter(call.parameter()) =>
                {
                    Some((call, *mutable))
                }
                _ => None,
            });
        if let Some(call) = found {
            builder.try_parameter(closure(call, allocation)?)?;
        } else if let Some((call, mutable)) = borrowed {
            builder.try_parameter(host::type_ref::Type::reference(
                mutable,
                closure(call, allocation)?,
            ))?;
        } else if let Some(call) = optional {
            builder.try_parameter(host::type_ref::Type::option(closure(call, allocation)?))?;
        } else {
            builder.try_parameter(types.convert_input(
                input,
                signature.parameters(),
                allocation,
            )?)?;
        }
    }
    builder.output(convert(signature.output(), allocation)?);
    if let Some(instance) = fixed_instance(types, signature, allocation)? {
        builder.instance(instance);
    }
    // A closure's input the receiver fixes, as `P::State` of
    // `.subscription(|state| ..)`, as the facade's signature keeps them.
    relations(types, &mut builder, signature)?;
    Ok(builder.finish())
}

/// The receiver's type a method's impl fixes, when one of its arguments
/// is more than a parameter, as `impl<T> Task<Option<T>>` fixes
/// `Task<Option<T>>` and `impl From<Text<'a, Theme>> for Slot<'a, M>`
/// fixes the receiver of `Text`'s `into` to the crate's own `Theme`: which
/// form of an overloaded method a receiver takes, and the arguments the
/// receiver's type left open, as rustc's impl selection binds them. A
/// receiver that names a parameter the signature declares no type
/// parameter for, as an opaque program's members name the callables
/// `timed(..)` captured, fixes no form a call can name.
fn fixed_instance(
    types: &Types,
    signature: &representability::signature::Signature,
    allocation: &mut rawr_import_model::contract::Allocation,
) -> Result<Option<host::type_ref::Type>, Error> {
    use representability::convert::Type;
    fn names_parameter(ty: &Type, matching: &dyn Fn(u32) -> bool) -> bool {
        let names = |ty: &Type| names_parameter(ty, matching);
        match ty {
            Type::Parameter(index) => matching(*index),
            Type::Nominal { arguments, .. }
            | Type::Tuple(arguments)
            | Type::Script { arguments, .. } => arguments.iter().any(names),
            Type::Option(element)
            | Type::Borrowed { ty: element, .. }
            | Type::Range(element)
            | Type::Sequence { element, .. } => names(element),
            Type::Result(ok, err) => names(ok) || names(err),
            _ => false,
        }
    }
    let Some(instance @ Type::Nominal { arguments, .. }) = signature.instance() else {
        return Ok(None);
    };
    let undeclared = |index: u32| {
        !signature.parameters().iter().any(|parameter| {
            parameter.index() == index
                && parameter.kind() == representability::signature::Kind::Type
        })
    };
    if names_parameter(instance, &undeclared)
        || arguments
            .iter()
            .all(|argument| matches!(argument, Type::Parameter(_)))
    {
        return Ok(None);
    }
    Ok(Some(types.convert(
        instance,
        signature.parameters(),
        allocation,
    )?))
}

fn type_usage(
    ty: &representability::convert::Type,
    parameters: &[representability::signature::Parameter],
) -> Result<(usize, usize), Error> {
    use representability::convert::Type;

    let (nested_items, nested_bytes) = match ty {
        Type::Parameter(index) => {
            let parameter = parameters
                .iter()
                .find(|parameter| parameter.index() == *index)
                .expect("a type parameter's index names a declared parameter");
            (0, parameter.name().len())
        }
        Type::Nominal { arguments, .. } => {
            arguments
                .iter()
                .try_fold((0_usize, 0_usize), |(items, bytes), argument| {
                    let (argument_items, argument_bytes) = type_usage(argument, parameters)?;
                    Ok::<_, Error>((
                        items.checked_add(argument_items).ok_or(Error::Allocation)?,
                        bytes.checked_add(argument_bytes).ok_or(Error::Allocation)?,
                    ))
                })?
        }
        Type::FunctionItem { input, output } | Type::Result(input, output) => {
            let (input_items, input_bytes) = type_usage(input, parameters)?;
            let (output_items, output_bytes) = type_usage(output, parameters)?;
            (
                input_items
                    .checked_add(output_items)
                    .ok_or(Error::Allocation)?,
                input_bytes
                    .checked_add(output_bytes)
                    .ok_or(Error::Allocation)?,
            )
        }
        Type::ProfileMessage { payload, .. }
        | Type::Option(payload)
        | Type::Borrowed { ty: payload, .. }
        | Type::Range(payload)
        | Type::Sequence {
            element: payload, ..
        }
        | Type::ConstArray {
            element: payload, ..
        } => type_usage(payload, parameters)?,
        Type::Tuple(members)
        | Type::Script {
            arguments: members, ..
        } => members
            .iter()
            .try_fold((0_usize, 0_usize), |(items, bytes), member| {
                let (member_items, member_bytes) = type_usage(member, parameters)?;
                Ok::<_, Error>((
                    items.checked_add(member_items).ok_or(Error::Allocation)?,
                    bytes.checked_add(member_bytes).ok_or(Error::Allocation)?,
                ))
            })?,
        Type::Object(object) => {
            object
                .types()
                .try_fold((0_usize, 0_usize), |(items, bytes), member| {
                    let (member_items, member_bytes) = type_usage(member, parameters)?;
                    Ok::<_, Error>((
                        items.checked_add(member_items).ok_or(Error::Allocation)?,
                        bytes.checked_add(member_bytes).ok_or(Error::Allocation)?,
                    ))
                })?
        }
        Type::Projection { base, name, .. } => {
            let (items, bytes) = type_usage(base, parameters)?;
            (
                items,
                bytes
                    .checked_add(std::mem::size_of::<host::type_ref::Projection>())
                    .and_then(|bytes| bytes.checked_add(name.len()))
                    .ok_or(Error::Allocation)?,
            )
        }
        Type::Inferred => (0, 0),
        Type::Constant(constant) => (0, constant.len()),
        Type::Unit | Type::Never | Type::Builtin(_) => (0, 0),
    };
    Ok((
        nested_items.checked_add(1).ok_or(Error::Allocation)?,
        nested_bytes
            .checked_add(std::mem::size_of::<host::type_ref::Type>())
            .ok_or(Error::Allocation)?,
    ))
}

fn names(
    parameters: &[representability::signature::Parameter],
    allocation: &mut rawr_import_model::contract::Allocation,
) -> Result<Box<[ImmutableString]>, Error> {
    let bytes = parameters.iter().try_fold(0_usize, |bytes, parameter| {
        bytes.checked_add(parameter.name().len())
    });
    allocation.retain_checked(Some(parameters.len()), bytes)?;
    let mut names = Vec::new();
    names
        .try_reserve_exact(parameters.len())
        .map_err(|_| Error::Allocation)?;
    for parameter in parameters {
        names.push(parameter.name().into());
    }
    Ok(names.into_boxed_slice())
}

/// The traits a crate implements for a type, in the order `copy`,
/// `default`, `debug`, `clone`, `partial_eq`, `eq`, `hash`, `partial_ord`,
/// `ord`, `iterator` and `error`, as the capabilities they give it.
pub(crate) fn implemented(traits: [bool; 11]) -> Vec<rawr_runtime::capability::Kind> {
    use rawr_runtime::capability::Kind;
    [
        Kind::Copy,
        Kind::Default,
        Kind::Debug,
        Kind::Clone,
        Kind::PartialEq,
        Kind::Eq,
        Kind::Hash,
        Kind::PartialOrd,
        Kind::Ord,
        Kind::Iterator,
        Kind::Error,
    ]
    .into_iter()
    .zip(traits)
    .filter_map(|(kind, implemented)| implemented.then_some(kind))
    .collect()
}

/// Each parameter's default type, or none when no parameter has one.
fn defaults(
    types: &Types,
    parameters: &[representability::signature::Parameter],
    allocation: &mut rawr_import_model::contract::Allocation,
) -> Result<Box<[Option<host::type_ref::Type>]>, Error> {
    if parameters
        .iter()
        .all(|parameter| parameter.default().is_none())
    {
        return Ok(Box::default());
    }
    let mut defaults = Vec::new();
    defaults
        .try_reserve_exact(parameters.len())
        .map_err(|_| Error::Allocation)?;
    for parameter in parameters {
        defaults.push(
            parameter
                .default()
                .map(|default| types.convert(default, parameters, allocation))
                .transpose()?,
        );
    }
    Ok(defaults.into_boxed_slice())
}

/// How a method's borrow guard output is reached, when it gives one.
fn guard(signature: &representability::signature::Signature) -> Option<host::item::Guard> {
    signature.guard().map(|guard| match guard {
        representability::signature::Guard::Shared => host::item::Guard::Shared,
        representability::signature::Guard::Mutable => host::item::Guard::Mutable,
        representability::signature::Guard::OptionShared => host::item::Guard::OptionShared,
        representability::signature::Guard::OptionMutable => host::item::Guard::OptionMutable,
    })
}

fn receiver(receiver: rawr_identity::ownership::Receiver) -> receiver::Mode {
    match receiver {
        rawr_identity::ownership::Receiver::Owned => receiver::Mode::Owned,
        rawr_identity::ownership::Receiver::Shared => receiver::Mode::Shared,
        rawr_identity::ownership::Receiver::Mutable => receiver::Mode::Mutable,
    }
}

fn imported_identity(definition: rawr_identity::Definition) -> host::type_def::import::Identity {
    host::type_def::import::Identity::new(*definition.as_bytes())
}

fn collect_modules(
    path: &str,
    is_type: bool,
    entries: &[Entry<'_>],
    types: &[(rawr_identity::Definition, usize)],
    modules: &mut Vec<Box<str>>,
    allocation: &mut rawr_import_model::contract::Allocation,
) -> Result<(), Error> {
    for (separator, _) in path.match_indices("::") {
        let candidate = &path[..separator];
        if types
            .iter()
            .any(|(_, index)| entries[*index].relative.as_ref() == candidate)
        {
            break;
        }
        let index = match modules.binary_search_by(|module| module.as_ref().cmp(candidate)) {
            Ok(_) => continue,
            Err(index) => index,
        };
        allocation.retain_checked(
            Some(1),
            std::mem::size_of::<Box<str>>().checked_add(candidate.len()),
        )?;
        modules.try_reserve(1).map_err(|_| Error::Allocation)?;
        modules.insert(index, candidate.into());
    }
    if is_type && let Ok(index) = modules.binary_search_by(|module| module.as_ref().cmp(path)) {
        modules.remove(index);
    }
    Ok(())
}

/// `program` with its opaque outputs revealed, and the native uses its
/// bodies make, reusing and keeping lowerings in `kept`, lent to a compile
/// against `carrier`, its native carrier's identity, each crate use at type
/// arguments decided by `sourcing` (D1186.2).
fn lower_imported<A: host::ImportAllocation>(
    engine: &rawr_runtime::Engine,
    program: rawr_resolve::Program,
    host: &rawr_runtime::Shared<host::Registry>,
    allocation: &mut A,
    (kept, carrier, sourcing): (
        Option<&mut rawr_lower::Lowerings>,
        Option<[u8; 32]>,
        Option<&dyn rawr_lower::Sourcing>,
    ),
    refused: &dyn Fn(&rawr_resolve::Error) -> bool,
) -> Result<(rawr_lower::Revealed, rawr_lower::ImportedOutput), rawr_resolve::ImportedFailure> {
    let mut kept = kept.map(|kept| kept.lend(carrier));
    let revealed = rawr_lower::Revealed::sourcing(
        engine,
        program,
        host,
        allocation,
        kept.as_deref_mut(),
        sourcing,
    )?;
    let imported = rawr_lower::imported(engine, &revealed, allocation, kept, refused)?;
    Ok((revealed, imported))
}

#[cfg(test)]
mod tests {
    use super::Error;

    /// A replayed brand holds the facade plan in the buffer it was given,
    /// the facade node's own, never a copy of it.
    #[test]
    fn a_replayed_brand_shares_the_plans_buffer() {
        use rawr_import_model::surface::Runner as _;
        let plan = std::sync::Arc::new(Box::<[u8]>::from(&b"plan"[..]));
        let brand = super::Brand::replay(std::sync::Arc::clone(&plan));
        let held = brand.facade_plan().expect("a brand holds its plan");
        assert!(std::ptr::eq(held, &plan[..]));
        assert_eq!(std::sync::Arc::strong_count(&plan), 2);
    }

    /// A check against the contract an earlier check built the path index
    /// of shares that index: each path reads the outcomes a fresh index
    /// gives it, and the check is charged as much.
    #[test]
    fn a_kept_path_index_is_the_index_a_fresh_build_makes() {
        use rawr_import_model::test_fixture;
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        for graph in [
            test_fixture::graph(),
            test_fixture::support_outcomes(),
            test_fixture::captured_support_outcomes(),
            test_fixture::classification_implementation_outcomes(),
        ] {
            let contract = graph
                .classify(&rawr_import_model::classify::Policy::standard(), &limits)
                .expect("the fixture classifies");
            let read = |paths: &super::ImportedPaths<'_>| {
                paths
                    .paths
                    .iter()
                    .map(|path| {
                        let identities = paths
                            .outcomes(path)
                            .map(|outcome| format!("{:?}", outcome.identity()))
                            .collect::<Vec<_>>();
                        (path.clone(), identities)
                    })
                    .collect::<Vec<_>>()
            };
            let mut fresh_allocation = contract.allocation(&limits).unwrap();
            let fresh = super::imported_paths(&contract, &mut fresh_allocation, None).unwrap();
            let mut kept = super::Kept::default();
            let mut first_allocation = contract.allocation(&limits).unwrap();
            super::imported_paths(&contract, &mut first_allocation, Some(&mut kept)).unwrap();
            assert!(kept.paths(contract.fingerprint()).is_some());
            let mut shared_allocation = contract.allocation(&limits).unwrap();
            let shared =
                super::imported_paths(&contract, &mut shared_allocation, Some(&mut kept)).unwrap();
            assert!(std::sync::Arc::ptr_eq(
                &shared.paths,
                &kept.paths(contract.fingerprint()).unwrap().paths
            ));
            assert!(!shared.paths.is_empty());
            assert_eq!(read(&shared), read(&fresh));
            assert_eq!(shared.declared(), fresh.declared());
            assert_eq!(
                shared_allocation.retained_usage(),
                fresh_allocation.retained_usage()
            );
        }
    }

    /// What a program meets here speaks about its files and the crate items
    /// it names, never about rawr's snapshots, selectors or ledgers (#523).
    #[test]
    fn messages_name_the_program() {
        let cases = [
            (
                Error::SnapshotMismatch {
                    path: "src/main.rs".into(),
                },
                "`src/main.rs` changed during the build; run it again",
            ),
            (
                Error::UnmappedImportedUse {
                    path: "iced::widget::text".into(),
                    selector: rawr_identity::Selector::Unavailable,
                },
                "`iced::widget::text` is not supported in Rawr yet",
            ),
            (
                Error::Allocation,
                "out of memory while reading the program's dependencies",
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(error.to_string(), expected);
        }
    }

    /// A crate item's use the build of the dependencies can't take is
    /// reported at that use, naming the item, and never as a "surface
    /// instance" (#565).
    #[test]
    fn an_unsupported_crate_use_reports_at_its_span() {
        use rawr_import_model::surface::Error as Surface;
        let text = "fn main() { modal(base, content, hide); }";
        let start = text.find("modal").unwrap();
        let span = rawr_runtime::Span::new(
            rawr_runtime::Position::new(1, start as u32 + 1),
            rawr_runtime::Position::new(1, start as u32 + 6),
        );
        for (error, expected) in [
            (
                Surface::InstanceMismatch,
                "calling `iced::widget::stack` with these arguments isn't supported yet",
            ),
            (
                Surface::UnconstrainedGeneric,
                "this use of `iced::widget::stack` leaves one of its type parameters \
                 unknown, which isn't supported yet",
            ),
        ] {
            let report =
                super::unsupported_use(error, "iced::widget::stack", "main.rs", text, span)
                    .report()
                    .expect("the use's report");
            assert_eq!(report.message(), expected);
            assert_eq!(report.labels().len(), 1);
            assert!(!report.message().contains("surface"));
        }
        // A failure that isn't the use's stays the build's own.
        assert!(matches!(
            super::unsupported_use(Surface::Allocation, "a::b", "main.rs", text, span).report(),
            Ok(report) if !report.message().contains("calling")
        ));
    }

    /// A contract's facades installed with their items converted on several
    /// workers are those one thread converting in order installs, and
    /// retain as much.
    #[test]
    fn facades_whose_items_convert_on_several_workers_install_as_on_one() {
        use rawr_import_model::test_fixture;
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        for graph in [
            test_fixture::graph(),
            test_fixture::support_outcomes(),
            test_fixture::captured_support_outcomes(),
            test_fixture::future_closure_functions(),
        ] {
            let contract = graph
                .classify(&rawr_import_model::classify::Policy::standard(), &limits)
                .expect("the fixture classifies");
            let install = |workers| {
                let mut registry = rawr_runtime::host::Registry::default();
                let mut allocation = contract
                    .allocation(&limits)
                    .expect("the contract's allocation");
                super::install(
                    &contract,
                    &mut registry,
                    &mut allocation,
                    workers,
                    &mut |_| {},
                )
                .expect("the fixture installs");
                (registry.facades().to_vec(), allocation.retained_usage())
            };
            let alone = install(1);
            assert!(!alone.0.is_empty(), "the fixture has a facade");
            for workers in [2, 4, 8] {
                assert_eq!(install(workers), alone);
            }
        }
    }

    /// A crate's `String`, `&str` and `Cow<'a, str>` inputs are three host
    /// shapes, so `From<String>`, `From<&'a str>` and `From<Cow<'a, str>>`
    /// for one type stay three forms the argument's type picks (#1390).
    #[test]
    fn a_cow_str_input_is_apart_from_string_and_str() {
        use super::representability::convert::{Builtin, Type};
        use rawr_runtime::host::{signature, type_ref};
        let input = |builtin| super::Types::item_input(&Type::Builtin(builtin), &[]).unwrap();
        assert_eq!(
            input(Builtin::Text),
            type_ref::Type::builtin(type_ref::Builtin::Text)
        );
        let forms = [Builtin::String, Builtin::Str, Builtin::Text].map(|builtin| {
            let mut builder = signature::Builder::new();
            builder.parameter(input(builtin));
            builder.finish()
        });
        for (index, form) in forms.iter().enumerate() {
            for (other, against) in forms.iter().enumerate() {
                assert_eq!(form.same_inputs(against).unwrap(), index == other);
            }
        }
    }

    /// Signatures whose relations name one case list, each its own
    /// allocation of it as two layers give, hold one host list of it; one
    /// whose cases name a parameter its signature names apart holds its
    /// own.
    #[test]
    fn signatures_naming_one_case_list_share_its_host_cases() {
        use super::representability::convert::Type;
        use super::representability::signature::{
            Case, Kind, Parameter, Relation, Signature, IMPL_PARAMETER,
        };
        let signature = |names: [&str; 2], cases: Vec<Case>| {
            let parameters = (0..)
                .zip(names)
                .map(|(index, name)| Parameter::new(index, name.into(), Kind::Type))
                .collect();
            Signature::new(parameters, Box::new([Type::Parameter(0)]), Type::Unit).with_relations(
                Box::new([Relation::new(
                    0,
                    Box::new([Type::Parameter(1)]),
                    std::sync::Arc::from(cases),
                )]),
            )
        };
        let impls = || {
            vec![
                Case::new(Type::Unit, Box::new([Type::Parameter(IMPL_PARAMETER)])),
                Case::new(Type::Parameter(IMPL_PARAMETER), Box::new([Type::Unit])),
            ]
        };
        let named = || vec![Case::new(Type::Unit, Box::new([Type::Parameter(1)]))];
        let types = super::Types::default();
        let host = |signature: &Signature| {
            let mut builder = rawr_runtime::host::signature::Builder::new();
            super::relations(&types, &mut builder, signature).unwrap();
            builder.finish()
        };
        let first = host(&signature(["R", "T"], impls()));
        let second = host(&signature(["S", "U"], impls()));
        assert_eq!(first.relations()[0].cases(), second.relations()[0].cases());
        assert!(std::ptr::eq(
            first.relations()[0].cases(),
            second.relations()[0].cases()
        ));

        let first = host(&signature(["R", "T"], named()));
        let second = host(&signature(["R", "U"], named()));
        let [first, second] = [&first, &second].map(|host| host.relations()[0].cases());
        assert_ne!(first, second, "each names its own parameter");
    }

    /// A dependency macro's expansion that calls a macro through its own
    /// `$crate`, as `$crate::support::format_args!("{}", $crate::support::
    /// line!())` does, names the macro through the crate's hidden segment,
    /// which no seed demanded. That call is demanded before rustc expands
    /// it, so a re-export of std's macro is read as std's once the facade
    /// holds it. A macro path the source writes asks for nothing more.
    #[test]
    fn a_macro_an_expansion_names_through_its_crate_is_demanded_before_rustc_expands_it() {
        let required = |path: &str| rawr_resolve::Error::MacroExpansionRequired {
            path: path.into(),
            call: Box::default(),
            reference: rawr_runtime::Span::NONE,
        };
        let expanded = "located::__rawr_crate_located_00000000000000ab::support::format_args";
        let Some(super::Miss::Demand(path, through_alias, member)) =
            super::macro_miss(&required(expanded))
        else {
            panic!("the expansion's macro is demanded");
        };
        assert_eq!(path, expanded);
        assert!(through_alias && !member);
        assert!(super::macro_miss(&required("wrap::name")).is_none());
        assert!(super::macro_miss(&rawr_resolve::Error::NotInModule {
            module: "located::__rawr_crate_located_00000000000000ab::support".into(),
            item: "line".into(),
            reference: rawr_runtime::Span::NONE,
        })
        .is_none());
    }

    /// Every failing binding a check found is refused in one round, each
    /// in its own module, not one binding per round (D1120.4).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_checks_failing_bindings_are_refused_together() {
        let text = "pub struct Pair { pub left: u8 }\n\
                    impl Pair {\n\
                    pub fn sum(&self) -> u8 { self.left }\n\
                    pub fn half(&self) -> u8 { self.left }\n\
                    pub fn keep(&self) -> u8 { self.left }\n\
                    }\n";
        let written =
            crate::crate_source::bound::functions(text, &[], &|_| true, &Default::default());
        let error = |name: &str| {
            let at = written.find(&format!("Pair::{name}(")).expect(&written);
            let line = written[..at].matches('\n').count() + 1;
            let column = at - written[..at].rfind('\n').map_or(0, |end| end + 1) + 1;
            let position = rawr_runtime::Position::new(
                u32::try_from(line).expect("a short text"),
                u32::try_from(column).expect("a short text"),
            );
            rawr_resolve::Error::UnknownMember {
                owner: "Pair".into(),
                member: name.into(),
                reference: rawr_runtime::Span::new(position, position),
            }
        };
        let directory =
            std::env::temp_dir().join(format!("rawr-refused-together-{}", std::process::id()));
        let file = directory.join("set.refused");
        let _ = std::fs::remove_file(&file);
        let module: Box<[rawr_runtime::ImmutableString]> = Box::new(["demo".into(), "pair".into()]);
        let bindings = crate::crate_source::Bindings {
            unbound: Vec::new(),
            file: file.clone(),
            modules: vec![(1, module.clone())],
        };
        let sources = [
            rawr_runtime::diagnostic::Source::new("main.rs", "fn main() {}").expect("source"),
            rawr_runtime::diagnostic::Source::new("pair.rs", written.as_str()).expect("source"),
        ];
        let (sum, half) = (error("sum"), error("half"));
        let refused = super::refused_bindings(
            "resolving",
            |_| None,
            |_| false,
            Some(&bindings),
            &sources,
            (1, &sum),
            [(1, &half)],
        );
        let refused = refused.map(|refused| refused.to_string());
        assert_eq!(
            refused.as_deref(),
            Some("rawr's check refused 2 prepared items; check it again")
        );
        let kept = std::fs::read_to_string(&file).expect("the refusals are kept");
        let mut lines = kept.lines().collect::<Vec<_>>();
        lines.sort_unstable();
        assert_eq!(
            lines,
            ["demo::pair\timpl#0::half", "demo::pair\timpl#0::sum"]
        );
        // Refused already, they refuse nothing again.
        assert!(super::refused_bindings(
            "resolving",
            |_| None,
            |_| false,
            Some(&bindings),
            &sources,
            (1, &sum),
            [(1, &half)]
        )
        .is_none());
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A failing import that names the item itself is refused itself, as
    /// iced_core's `pub use transformation::Transformation;`, though a
    /// binding writes the name: the import fails whatever the binding
    /// does. A glob's failure refuses the binding that names a type
    /// through it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_failing_named_import_is_refused_though_a_binding_writes_its_name() {
        let text = "pub use shape::Shape;\npub use shape::*;\n\
                    pub fn area(shape: &Shape) -> u8 { 0 }\n";
        let written = format!(
            "{text}{}",
            crate::crate_source::bound::functions(text, &[], &|_| true, &Default::default(),)
        );
        let error = |line: u32, column: u32| rawr_resolve::Error::UnknownImport {
            path: "shape::Shape".into(),
            reference: rawr_runtime::Span::new(
                rawr_runtime::Position::new(line, column),
                rawr_runtime::Position::new(line, column),
            ),
            missing: rawr_resolve::Unresolved::Path,
        };
        let module: Box<[rawr_runtime::ImmutableString]> = Box::new(["demo".into()]);
        let bindings = crate::crate_source::Bindings {
            unbound: Vec::new(),
            file: std::path::PathBuf::from("unused.refused"),
            modules: vec![(1, module.clone())],
        };
        let sources = [
            rawr_runtime::diagnostic::Source::new("main.rs", "fn main() {}").expect("source"),
            rawr_runtime::diagnostic::Source::new("demo.rs", written.as_str()).expect("source"),
        ];
        let named = super::bound_items(&bindings, &sources, 1, &error(1, 16));
        assert_eq!(
            named.map(|(_, items)| items),
            Some(vec!["use shape::Shape;@0".to_owned()])
        );
        let globbed = super::bound_items(&bindings, &sources, 1, &error(2, 16))
            .map(|(_, items)| items)
            .expect("the binding");
        assert!(
            !globbed.iter().any(|item| item.starts_with("use ")),
            "{globbed:?}"
        );
    }

    /// A group's name whose path resolves to a type rawr can't name, as
    /// `LocalPinned` of `pub use parts::tally::{LocalPinned, Pinned};` once
    /// the prepared set binds `parts::tally` and the alias's object is std's
    /// `Iterator`, refuses that name alone (D1120.4), as an unknown import
    /// at it does.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_unnameable_type_at_a_groups_name_refuses_that_name() {
        let text = "pub use parts::tally::{LocalPinned, Pinned};\n";
        let error = rawr_resolve::Error::UnknownType {
            name: "__rawr_source_parts::tally::LocalPinned".into(),
            reference: rawr_runtime::Span::new(
                rawr_runtime::Position::new(1, 24),
                rawr_runtime::Position::new(1, 34),
            ),
            path: false,
            imports: Default::default(),
        };
        let module: Box<[rawr_runtime::ImmutableString]> =
            Box::new(["events".into(), "framed".into()]);
        let bindings = crate::crate_source::Bindings {
            unbound: Vec::new(),
            file: std::path::PathBuf::from("unused.refused"),
            modules: vec![(1, module)],
        };
        let sources = [
            rawr_runtime::diagnostic::Source::new("main.rs", "fn main() {}").expect("source"),
            rawr_runtime::diagnostic::Source::new("framed.rs", text).expect("source"),
        ];
        let refused = super::bound_items(&bindings, &sources, 1, &error);
        assert_eq!(
            refused.map(|(_, items)| items),
            Some(vec!["use parts::tally::{@0#23".to_owned()])
        );
    }

    /// The same group's name in a module a runner's save opens, which no
    /// check refused and no seed reaches, as events' `framed` once a save
    /// first uses its `Framed` (D1187.5), fails where no seed includes it:
    /// a round keeps it by the key a check's refusal keeps it by, so the
    /// module's next text leaves that name alone out (D1152.4). A name a
    /// seed includes, or an import a round may grow from source, is no
    /// such failure.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_unnameable_type_at_an_opened_modules_group_is_left_out_by_its_name() {
        let text = "pub use parts::tally::{LocalPinned, Pinned};\n";
        let at = rawr_runtime::Span::new(
            rawr_runtime::Position::new(1, 24),
            rawr_runtime::Position::new(1, 34),
        );
        let error = rawr_resolve::Error::UnknownType {
            name: "__rawr_source_parts::tally::LocalPinned".into(),
            reference: at,
            path: false,
            imports: Default::default(),
        };
        let module: Box<[rawr_runtime::ImmutableString]> =
            Box::new(["events".into(), "framed".into()]);
        let origins = [
            crate::crate_source::Origin::Other,
            crate::crate_source::Origin::Module(module.clone()),
        ];
        let sources = [
            rawr_runtime::diagnostic::Source::new("main.rs", "fn main() {}").expect("source"),
            rawr_runtime::diagnostic::Source::new("framed.rs", text).expect("source"),
        ];
        let mut reached = std::collections::BTreeMap::from([(
            module.clone(),
            std::collections::BTreeSet::from(["Framed".to_owned()]),
        )]);
        assert_eq!(
            super::unreached_item(&origins, &reached, &sources, 1, &error),
            Some((module.clone(), "use parts::tally::{@0#23".to_owned()))
        );
        let import = rawr_resolve::Error::UnknownImport {
            path: "parts::tally::LocalPinned".into(),
            reference: at,
            missing: rawr_resolve::Unresolved::Path,
        };
        assert_eq!(
            super::unreached_item(&origins, &reached, &sources, 1, &import),
            None
        );
        reached
            .get_mut(&module)
            .expect("reached")
            .insert("LocalPinned".to_owned());
        assert_eq!(
            super::unreached_item(&origins, &reached, &sources, 1, &error),
            None
        );
    }

    /// Two failures one pass found in two modules run from source, each at
    /// an item no seed includes, grow in one round: the round keeps both
    /// records where each took a round of its own, and the records it
    /// leaves are those the two rounds left. The round after grows nothing
    /// (D1156.4, D1189, #2733).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_passs_independent_growths_take_one_round() {
        let text = "pub fn shown() -> u8 {\n    Missing::new()\n}\n";
        let at = rawr_runtime::Span::new(
            rawr_runtime::Position::new(2, 5),
            rawr_runtime::Position::new(2, 12),
        );
        let error = rawr_resolve::Error::UnknownType {
            name: "Missing".into(),
            reference: at,
            path: false,
            imports: Default::default(),
        };
        let left: Box<[rawr_runtime::ImmutableString]> = Box::new(["events".into(), "left".into()]);
        let right: Box<[rawr_runtime::ImmutableString]> =
            Box::new(["events".into(), "right".into()]);
        let records = super::Records {
            items: std::collections::BTreeSet::new(),
            origins: vec![
                crate::crate_source::Origin::Other,
                crate::crate_source::Origin::Module(left.clone()),
                crate::crate_source::Origin::Module(right.clone()),
            ],
        };
        let sources = [
            rawr_runtime::diagnostic::Source::new("main.rs", "fn main() {}").expect("source"),
            rawr_runtime::diagnostic::Source::new("left.rs", text).expect("source"),
            rawr_runtime::diagnostic::Source::new("right.rs", text).expect("source"),
        ];
        let reached = std::collections::BTreeMap::from([
            (
                left,
                std::collections::BTreeSet::from(["Framed".to_owned()]),
            ),
            (
                right,
                std::collections::BTreeSet::from(["Framed".to_owned()]),
            ),
        ]);
        let unincluded = crate::crate_source::Unincluded::default();
        let project = |name: &str| {
            let root =
                std::env::temp_dir().join(format!("rawr-growth-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).expect("the project directory");
            root
        };
        let round = |project: &std::path::Path, failures: &[usize]| {
            let growth = super::Growth {
                project,
                records: &records,
                sources: &sources,
                reached: &reached,
                unincluded: &unincluded,
                natives: &[],
                instances: None,
            };
            let (first, others) = failures.split_first()?;
            growth
                .round(
                    (*first, &error),
                    others.iter().map(|source| (*source, &error)),
                )
                .and_then(|grew| grew.grown_count())
        };
        let kept = |project: &std::path::Path| {
            let rawr = rawr_location::rawr_directory_here(project);
            std::fs::read_to_string(rawr.join("crate-source-modules/records.3"))
                .expect("the round kept records")
        };
        let together = project("together");
        assert_eq!(
            round(&together, &[1, 2]),
            Some(2),
            "one round grows for both failures"
        );
        assert_eq!(
            round(&together, &[1, 2]),
            None,
            "the round after grows nothing"
        );
        let apart = project("apart");
        assert_eq!(round(&apart, &[1]), Some(1));
        assert_eq!(
            round(&apart, &[2]),
            Some(1),
            "alone, each failure takes a round"
        );
        assert_eq!(kept(&together), kept(&apart));
        let _ = std::fs::remove_dir_all(&together);
        let _ = std::fs::remove_dir_all(&apart);
    }

    /// A runner's compile that fails at a group's name of a module that
    /// binds prepared items, as the fixture's `pub use parts::tally::
    /// {LocalPinned, Pinned};` once a save's round runs `framed` from
    /// source, fails where only a check's refusal settles it, so the save
    /// goes to the check (D1120.4). The same failure in the program's own
    /// source, or in a kept module that binds no prepared item, is the
    /// program's error.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_runners_failure_that_a_refusal_settles_goes_to_the_check() {
        let text = "pub use parts::tally::{LocalPinned, Pinned};\n";
        let error = rawr_resolve::Error::UnknownImport {
            path: "parts::tally::LocalPinned".into(),
            reference: rawr_runtime::Span::new(
                rawr_runtime::Position::new(1, 24),
                rawr_runtime::Position::new(1, 24),
            ),
            missing: rawr_resolve::Unresolved::Path,
        };
        let module: Box<[rawr_runtime::ImmutableString]> =
            Box::new(["events".into(), "framed".into()]);
        let mut bindings = crate::crate_source::Bindings {
            unbound: Vec::new(),
            file: std::path::PathBuf::from("unused.refused"),
            modules: vec![(1, module)],
        };
        let sources = [
            rawr_runtime::diagnostic::Source::new("main.rs", text).expect("source"),
            rawr_runtime::diagnostic::Source::new("framed.rs", text).expect("source"),
        ];
        assert!(super::refusable(Some(&bindings), &sources, 1, &error));
        assert!(!super::refusable(Some(&bindings), &sources, 0, &error));
        assert!(!super::refusable(None, &sources, 1, &error));
        bindings.unbound.push(1);
        assert!(!super::refusable(Some(&bindings), &sources, 1, &error));
    }

    /// A unit's unresolved imports, which its resolution gathers in one
    /// error, as iced_winit's `use crate::core::{Alignment::Center,
    /// Length::{Fill, Shrink}};`, are each demanded in the same round, not
    /// one round each (D1137.2).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_units_unresolved_imports_are_demanded_in_one_round() {
        let text = "pub use parts::tally::{LocalPinned, Pinned};\n";
        let import = |name: &str, column: u32| rawr_resolve::Error::UnknownImport {
            path: format!("parts::tally::{name}").into(),
            reference: rawr_runtime::Span::new(
                rawr_runtime::Position::new(1, column),
                rawr_runtime::Position::new(1, column),
            ),
            missing: rawr_resolve::Unresolved::Path,
        };
        let error = import("LocalPinned", 24).with_unknown_import(import("Pinned", 37));
        let module: Box<[rawr_runtime::ImmutableString]> =
            Box::new(["events".into(), "framed".into()]);
        let bindings = crate::crate_source::Bindings {
            unbound: Vec::new(),
            file: std::path::PathBuf::from("unused.refused"),
            modules: vec![(1, module)],
        };
        let sources = [
            rawr_runtime::diagnostic::Source::new("main.rs", "fn main() {}").expect("source"),
            rawr_runtime::diagnostic::Source::new("framed.rs", text).expect("source"),
        ];
        // As `rust_miss` reads them: a `use`'s members by its first.
        let demandable = |error: &rawr_resolve::Error| {
            let first = match error {
                rawr_resolve::Error::UnknownImports { imports } => &imports[0],
                one => one,
            };
            match first {
                rawr_resolve::Error::UnknownImport { path, .. } => {
                    Some((path.to_string(), false, false))
                }
                _ => None,
            }
        };
        let missed = super::refused_bindings(
            "resolving",
            demandable,
            |_| false,
            Some(&bindings),
            &sources,
            (1, &error),
            [],
        )
        .expect("the misses");
        let paths = missed
            .rust_misses()
            .into_iter()
            .map(|(path, ..)| path)
            .collect::<Vec<_>>();
        assert_eq!(paths, ["parts::tally::LocalPinned", "parts::tally::Pinned"]);
    }

    /// A round that checks again for another reason, as refusing prepared
    /// items, carries the crate macro calls its pass found with no
    /// expansion, so the round expands them with it rather than finding
    /// them by failing once its other misses are settled (D1156.4).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_refusing_round_carries_its_passs_macro_calls() {
        use rawr_import_vocabulary::expand::call;
        let column = call::Call {
            path: "iced::widget::column".to_owned(),
            delimiter: call::Delimiter::Bracket,
            input: "text(\"hello\")".to_owned(),
            place: call::Place::Expression,
        };
        let unknowns = [
            rawr_resolve::Error::MacroExpansionRequired {
                path: "iced::widget::column".into(),
                call: serde_json::to_vec(&column).unwrap().into(),
                reference: rawr_runtime::Span::NONE,
            },
            rawr_resolve::Error::UnknownMember {
                owner: "demo::Pair".into(),
                member: "left".into(),
                reference: rawr_runtime::Span::NONE,
            },
        ];
        // A `use` of a crate macro rustc hasn't resolved, which the check
        // finds before lowering, is carried as a call too.
        let used = call::Call::used("iced::widget::column");
        let unresolved = rawr_resolve::Error::MacroExpansionRequired {
            path: "iced::widget::column".into(),
            call: serde_json::to_vec(&used).unwrap().into(),
            reference: rawr_runtime::Span::NONE,
        };
        let refused = crate::Error::import(super::Error::PreparedRefused { count: 1 });
        assert!(refused.rust_macro_calls().is_empty());
        let carried = refused.with_rust_macro_calls(super::macro_calls(
            unknowns.iter().chain(std::iter::once(&unresolved)),
        ));
        assert!(carried.crate_sources_grew());
        assert_eq!(carried.rust_macro_calls(), [column, used]);
    }

    /// A structural row's field its type's classification lacks, where
    /// the classification holds the type, is refused in the round that
    /// misses it: the type's shape was read whole, so no demand of the
    /// field gives it, and asking first only checks again (#2698).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_rows_field_its_held_types_shape_lacks_is_refused_at_once() {
        let text = "pub struct Pair { pub left: u8 }\n";
        let written =
            crate::crate_source::bound::functions(text, &[], &|_| true, &Default::default());
        let at = written.find("__a0.left").expect(&written) + "__a0.".len();
        let line = written[..at].matches('\n').count() + 1;
        let column = at - written[..at].rfind('\n').map_or(0, |end| end + 1) + 1;
        let position = rawr_runtime::Position::new(
            u32::try_from(line).expect("a short text"),
            u32::try_from(column).expect("a short text"),
        );
        let error = rawr_resolve::Error::UnknownMember {
            owner: "demo::Pair".into(),
            member: "left".into(),
            reference: rawr_runtime::Span::new(position, position),
        };
        let directory =
            std::env::temp_dir().join(format!("rawr-row-refused-{}", std::process::id()));
        let file = directory.join("set.refused");
        let _ = std::fs::remove_file(&file);
        let bindings = crate::crate_source::Bindings {
            unbound: Vec::new(),
            file: file.clone(),
            modules: vec![(1, Box::new(["demo".into(), "pair".into()]))],
        };
        let sources = [
            rawr_runtime::diagnostic::Source::new("main.rs", "fn main() {}").expect("source"),
            rawr_runtime::diagnostic::Source::new("pair.rs", written.as_str()).expect("source"),
        ];
        let demandable = |error: &rawr_resolve::Error| match error {
            rawr_resolve::Error::UnknownMember { owner, member, .. } => {
                Some((format!("{owner}::{member}"), false, true))
            }
            _ => None,
        };
        let refused = super::refused_bindings(
            "lowering",
            demandable,
            |owner| owner == "demo::Pair",
            Some(&bindings),
            &sources,
            (1, &error),
            [],
        )
        .expect("the row is refused");
        assert!(refused.rust_misses().is_empty());
        assert_eq!(
            refused.to_string(),
            "rawr's check refused 1 prepared items; check it again"
        );
        let kept = std::fs::read_to_string(&file).expect("the refusal is kept");
        assert_eq!(kept.lines().collect::<Vec<_>>(), ["demo::pair\tPair.left"]);
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A round whose first failure is the program's own miss still refuses
    /// a later failure's row its held type's shape lacks, so the round
    /// after it never finds the row by failing again. A binding's other
    /// failure waits, as it may pass once the program's miss is answered,
    /// and the round stays the program's (#2733).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_rows_proven_refusal_rides_a_round_the_programs_miss_leads() {
        let text = "pub struct Pair { pub left: u8 }\n\
                    impl Pair {\n\
                    pub fn sum(&self) -> u8 { self.left }\n\
                    }\n";
        let written =
            crate::crate_source::bound::functions(text, &[], &|_| true, &Default::default());
        let span = |needle: &str, skip: usize| {
            let at = written.find(needle).expect(&written) + skip;
            let line = written[..at].matches('\n').count() + 1;
            let column = at - written[..at].rfind('\n').map_or(0, |end| end + 1) + 1;
            let position = rawr_runtime::Position::new(
                u32::try_from(line).expect("a short text"),
                u32::try_from(column).expect("a short text"),
            );
            rawr_runtime::Span::new(position, position)
        };
        let row = rawr_resolve::Error::UnknownMember {
            owner: "demo::Pair".into(),
            member: "left".into(),
            reference: span("__a0.left", "__a0.".len()),
        };
        let method = rawr_resolve::Error::InvalidConstruction {
            owner: "demo::Pair".into(),
            reason: "a resident type".into(),
            construction: span("Pair::sum(", 0),
        };
        let program = rawr_resolve::Error::UnknownMember {
            owner: "app::Backend".into(),
            member: "on_key_event".into(),
            reference: rawr_runtime::Span::NONE,
        };
        let directory = std::env::temp_dir().join(format!("rawr-row-rides-{}", std::process::id()));
        let file = directory.join("set.refused");
        let _ = std::fs::remove_file(&file);
        let bindings = crate::crate_source::Bindings {
            unbound: Vec::new(),
            file: file.clone(),
            modules: vec![(1, Box::new(["demo".into(), "pair".into()]))],
        };
        let sources = [
            rawr_runtime::diagnostic::Source::new("main.rs", "fn main() {}").expect("source"),
            rawr_runtime::diagnostic::Source::new("pair.rs", written.as_str()).expect("source"),
        ];
        let led = super::refused_bindings(
            "lowering",
            |_| None,
            |owner| owner == "demo::Pair",
            Some(&bindings),
            &sources,
            (0, &program),
            [(1, &row), (1, &method)],
        );
        assert!(led.is_none(), "the round stays the program's miss's");
        let kept = std::fs::read_to_string(&file).expect("the row's refusal is kept");
        assert_eq!(kept.lines().collect::<Vec<_>>(), ["demo::pair\tPair.left"]);
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A binding's miss a demand may give refuses nothing yet: the check
    /// asks for it, beside the bindings it refused, and refuses its item
    /// only once the demand gives nothing new (D1127.3).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_bindings_miss_is_demanded_before_its_item_is_refused() {
        let text = "pub struct Pair { pub left: u8 }\n\
                    impl Pair {\n\
                    pub fn sum(&self) -> u8 { self.left }\n\
                    pub fn half(&self) -> u8 { self.left }\n\
                    }\n";
        let written =
            crate::crate_source::bound::functions(text, &[], &|_| true, &Default::default());
        let error = |name: &str| {
            let at = written.find(&format!("Pair::{name}(")).expect(&written);
            let line = written[..at].matches('\n').count() + 1;
            let column = at - written[..at].rfind('\n').map_or(0, |end| end + 1) + 1;
            let position = rawr_runtime::Position::new(
                u32::try_from(line).expect("a short text"),
                u32::try_from(column).expect("a short text"),
            );
            rawr_resolve::Error::UnknownMember {
                owner: "demo::Pair".into(),
                member: name.into(),
                reference: rawr_runtime::Span::new(position, position),
            }
        };
        let directory =
            std::env::temp_dir().join(format!("rawr-missed-first-{}", std::process::id()));
        let file = directory.join("set.refused");
        let _ = std::fs::remove_file(&file);
        let bindings = crate::crate_source::Bindings {
            unbound: Vec::new(),
            file: file.clone(),
            modules: vec![(1, Box::new(["demo".into(), "pair".into()]))],
        };
        let sources = [
            rawr_runtime::diagnostic::Source::new("main.rs", "fn main() {}").expect("source"),
            rawr_runtime::diagnostic::Source::new("pair.rs", written.as_str()).expect("source"),
        ];
        let (sum, half) = (error("sum"), error("half"));
        let demandable = |error: &rawr_resolve::Error| match error {
            rawr_resolve::Error::UnknownMember { owner, member, .. } if &**member == "sum" => {
                Some((format!("{owner}::{member}"), false, true))
            }
            _ => None,
        };
        let missed = super::refused_bindings(
            "resolving",
            demandable,
            |_| false,
            Some(&bindings),
            &sources,
            (1, &sum),
            [(1, &half)],
        )
        .expect("the miss is demanded");
        assert_eq!(
            missed.rust_misses(),
            [("demo::Pair::sum", false, Some("demo::Pair"))]
        );
        let kept = std::fs::read_to_string(&file).expect("the other binding is refused");
        assert_eq!(
            kept.lines().collect::<Vec<_>>(),
            ["demo::pair\timpl#0::half"]
        );
        assert_eq!(missed.prepared_missed(), Some(1));
        assert!(missed.refuse_missed());
        let kept = std::fs::read_to_string(&file).expect("the refusals are kept");
        assert!(
            kept.lines().any(|line| line == "demo::pair\timpl#0::sum"),
            "{kept}"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }
}
