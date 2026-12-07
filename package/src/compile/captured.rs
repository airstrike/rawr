//! Executable and native-use evidence from the same immutable snapshot pass.

#[cfg(any(test, feature = "test-fixtures"))]
pub mod fixtures;
#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
pub(crate) mod native_tests;

use super::Reuse;
use crate::crate_source::verdict;
use crate::reload;
use rawr_import_model::runner::manifest;
use rawr_import_model::runner::manifest::coverage;
use rawr_import_vocabulary::classify::representability::convert;
use rawr_runtime::{diagnostic, host, Scope, Span};
use sha2::{Digest as _, Sha256};

/// Unbound compiler output. Native coverage and live-owner admission are still
/// required before this candidate can enter a resident reload transaction.
pub(crate) struct Output {
    pub(crate) candidate: reload::Candidate,
    pub(crate) imported: rawr_lower::ImportedOutput,
    /// The snapshot's sources, which a use the carrier misses is reported
    /// against.
    sources: Box<[diagnostic::Source]>,
    /// What a use the carrier misses grows what runs from source by.
    #[cfg(not(target_arch = "wasm32"))]
    rounds: crate::import::Rounds,
}

/// The intact compiler output joined to exact native inventory metadata.
/// This does not establish live native ownership or runtime binding.
pub(crate) struct Matched {
    output: Output,
    carrier: [u8; 32],
    coverage: [u8; 32],
}

pub(crate) enum Coverage {
    Matched(Box<Matched>),
    /// The first use the carrier doesn't cover.
    Uncovered(Box<Unbound>),
}

/// Only a terminal lookup with native provenance may request preparation.
/// Source diagnostics and allocation refusals keep their original meanings.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error(transparent)]
    Source(#[from] crate::Error),
    #[error(transparent)]
    NativeMiss(crate::Error),
    /// A miss of a structural row of a type the running build holds
    /// natively, `what` naming the operation and the type: a save never
    /// prepares for it (D1157.3).
    #[error("{error}")]
    ResidentMiss { error: crate::Error, what: String },
    #[error(transparent)]
    Resource(#[from] rawr_import_model::surface::Error),
    /// A failure in a from-source body the check settles grew what runs
    /// from source in a runner's round (D1140.2): the records file, at the
    /// path the snapshot holds it by, with the records kept there now,
    /// which the next round compiles against.
    #[cfg(not(target_arch = "wasm32"))]
    #[error("a runner's round grew what runs from source by {count} instances")]
    Grew {
        records: std::path::PathBuf,
        text: String,
        count: usize,
    },
}

/// Whether a compile's failure in a from-source body the check settles
/// grows what runs from source in the compile's own round, as a resident
/// runner's rounds do (D1140.2), or goes to the check.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Settling {
    /// The check settles it: a native miss.
    ByCheck,
    /// The round grows the body's native callees and compiles again.
    InRound,
}

impl Output {
    /// Compile any program, a plain one included. A compile lent `cache`
    /// reads and keeps there.
    #[cfg(test)]
    pub(crate) fn transform_plain<A: host::ImportAllocation>(
        compiler: crate::Compiler<'_>,
        snapshot: &crate::snapshot::Snapshot,
        allocation: &mut A,
        cache: Option<&mut crate::import::resident::Cache>,
    ) -> Result<Self, Error> {
        Self::transform_settling(compiler, snapshot, allocation, cache, Settling::ByCheck)
    }

    /// [`Self::transform_plain`], a failure in a from-source body the
    /// check settles growing what runs from source as `settling` says.
    pub(crate) fn transform_settling<A: host::ImportAllocation>(
        compiler: crate::Compiler<'_>,
        snapshot: &crate::snapshot::Snapshot,
        allocation: &mut A,
        mut cache: Option<&mut crate::import::resident::Cache>,
        settling: Settling,
    ) -> Result<Self, Error> {
        let engine = compiler.engine();
        // The compile's steps, said once it ends, a round that stops at a
        // miss included (#2698).
        let _steps = rawr_resolve::steps::Collect::begin("load");
        let reuse = cache.as_deref_mut().map_or(Reuse::Fresh, Reuse::Kept);
        #[cfg(not(target_arch = "wasm32"))]
        let settle = |(_, rounds): &(reload::source::Graph, crate::import::Rounds),
                      sources: &[diagnostic::Source],
                      source: usize,
                      error: &rawr_resolve::Error| {
            if settling == Settling::ByCheck {
                return None;
            }
            let count = rounds.grew_at(sources, source, error, engine.host_registry())?;
            let (path, records) = rounds.kept();
            Some((path, records, count))
        };
        #[cfg(target_arch = "wasm32")]
        let settle = |_: &(reload::source::Graph,),
                      _: &[diagnostic::Source],
                      _: usize,
                      _: &rawr_resolve::Error| {
            let _ = settling;
            None
        };
        // A failure at an item of a module run from source that no seed
        // includes, which the round leaves out of the module (D1152.4).
        #[cfg(not(target_arch = "wasm32"))]
        let unreached = |(_, rounds): &(reload::source::Graph, crate::import::Rounds),
                         sources: &[diagnostic::Source],
                         source: usize,
                         error: &rawr_resolve::Error| {
            settling == Settling::InRound && rounds.unreached_at(sources, source, error)
        };
        #[cfg(target_arch = "wasm32")]
        let unreached = |_: &(reload::source::Graph,),
                         _: &[diagnostic::Source],
                         _: usize,
                         _: &rawr_resolve::Error| false;
        let lowered = lower(
            compiler,
            snapshot,
            allocation,
            reuse,
            |graph| {
                (
                    reload::source::Graph::from_package(graph),
                    #[cfg(not(target_arch = "wasm32"))]
                    crate::import::Rounds::of(graph),
                )
            },
            (settle, unreached),
            settling == Settling::InRound,
        )?;
        #[cfg(not(target_arch = "wasm32"))]
        let (read, rounds) = lowered.read;
        #[cfg(target_arch = "wasm32")]
        let (read,) = lowered.read;
        rawr_resolve::steps::next("make the candidate");
        let parses = cache.and_then(|cache| cache.parses());
        let candidate = reload::Candidate::from_package_plain(
            lowered.executable,
            read,
            compiler,
            snapshot,
            parses,
        );
        Ok(Self {
            candidate,
            imported: lowered.imported,
            sources: lowered.sources,
            #[cfg(not(target_arch = "wasm32"))]
            rounds,
        })
    }

    /// Whether the crate generic uses `carrier` doesn't cover grew what
    /// runs from source (D1140.2): the runner compiles the save again, in
    /// its own round, rather than preparing it. Each use is decided by the
    /// verdict the check gives it, against the running build (D1186.1). A
    /// use `carrier` holds at a trait's stand-in grows the crate types it
    /// gives there instead, which `registry` names: each is first used, so
    /// it runs from source and its value crosses at the stand-in (D1152.5).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn grew(&self, carrier: &manifest::Carrier, registry: &host::Registry) -> bool {
        let crossing = |used: &rawr_resolve::imported_use::ImportedUse| {
            crate::import::crossing_impls(
                &used.types,
                &self.imported.impls,
                self.imported.programs.source(used.source),
            )
        };
        let resident = |used: &rawr_resolve::imported_use::ImportedUse| {
            crate::crate_source::interpreted::resident(used, registry)
        };
        let build = verdict::Build::new(verdict::Coverage::Carrier(carrier), &crossing, &resident);
        let decided = self.rounds.decided(&self.imported.uses, &build);
        let first = decided
            .stand_ins
            .iter()
            .flat_map(|(at, positions)| first_used(&self.imported.uses[*at], positions, registry))
            .collect::<Vec<_>>();
        let opened = !first.is_empty() && self.rounds.opened(&self.sources, &first);
        let grew = self
            .rounds
            .grew(&self.sources, &decided.instances, registry);
        opened || grew
    }

    /// `snapshot`, this compile's, with the records its rounds kept where
    /// it holds those its check read: the next round's (D1140.2).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn grown(
        &self,
        snapshot: &crate::snapshot::Snapshot,
    ) -> Result<crate::snapshot::Snapshot, crate::snapshot::Error> {
        let (path, text) = self.rounds.kept();
        snapshot.with_file(path, text.into_boxed_str())
    }

    /// Consume the actual compiled output only after every captured native use
    /// matches the same carrier. Runtime projections remain in its candidate
    /// for the normal off-live binding gate.
    pub(crate) fn cover(self, carrier: &manifest::Carrier) -> Coverage {
        match covered(&self.imported, &self.sources, carrier) {
            Ok(coverage) => Coverage::Matched(Box::new(Matched {
                output: self,
                carrier: *carrier.identity(),
                coverage,
            })),
            Err(unbound) => Coverage::Uncovered(unbound),
        }
    }
}

/// Whether `error` is an unresolved `use` of a path into a crate the
/// package declares, at which the retained facades hold no item, as `use
/// iced::widget::container` that a save adds back after the running build
/// was prepared without it: the build's miss, which preparation answers,
/// wherever the use is reported, as in a crate macro's expansion that
/// names the imported name. The facades may hold a module of the name, as
/// iced's `container` module, whose `Style` the build holds, beside the
/// function `container` it doesn't.
fn unheld_import(
    native: &rawr_resolve::native::Capture,
    host: &host::Registry,
    source: rawr_runtime::program::source::Id,
    error: &rawr_resolve::Error,
) -> bool {
    match error {
        rawr_resolve::Error::UnknownImport { path, .. } => {
            let site = native.at(source);
            site.missing_binding(host, path)
                || site.declared_binding(path)
                    && matches!(host.entry(path), Some(host::Entry::Module))
        }
        rawr_resolve::Error::UnknownImports { imports } => imports
            .iter()
            .any(|import| unheld_import(native, host, source, import)),
        _ => false,
    }
}

/// Whether `error`, at `source`, is a failure a runner's round may grow
/// what runs from source by: one in a program module of a crate module
/// run from source, which the check settles (`settled_by_check`), or an
/// import of a crate function the build holds no native code for
/// (`grows_import`).
#[cfg(not(target_arch = "wasm32"))]
fn growable(
    bindings: Option<&crate::crate_source::Bindings>,
    source: usize,
    error: &rawr_resolve::Error,
) -> bool {
    crate::import::settled_by_check(bindings, source, error) || crate::import::grows_import(error)
}

/// What growing what runs from source by each of `failures` kept, as
/// `settle` grows each one: the records file and its records after the
/// last that grew, and how many instances they all grew by. `None` when
/// none grew.
#[cfg(not(target_arch = "wasm32"))]
fn settled_all<F>(
    failures: impl IntoIterator<Item = F>,
    mut settle: impl FnMut(F) -> Option<(std::path::PathBuf, String, usize)>,
) -> Option<(std::path::PathBuf, String, usize)> {
    let mut grew: Option<(std::path::PathBuf, String, usize)> = None;
    for failure in failures {
        if let Some((records, text, count)) = settle(failure) {
            let earlier = grew.as_ref().map_or(0, |(_, _, earlier)| *earlier);
            grew = Some((records, text, earlier + count));
        }
    }
    grew
}

/// What a miss of a structural row did, `used`, to the type `error`
/// names, by the path the program reads it at: "lending this field
/// mutably (`&mut`) of `iced_core::widget::tree::Tree`".
fn resident_miss(used: &str, error: &rawr_resolve::Error) -> String {
    match error {
        rawr_resolve::Error::InvalidHostOperation { item, .. } => {
            let item = host::path::public(item);
            // A type of a crate whose modules run from source is read
            // through the crate's hidden root: `__rawr_source_iced_core`.
            let item = item.strip_prefix("__rawr_source_").unwrap_or(&item);
            format!("{used} of `{item}`")
        }
        rawr_resolve::Error::UnknownMember { owner, member, .. } => {
            let owner = host::path::public(owner);
            let owner = owner.strip_prefix("__rawr_source_").unwrap_or(&owner);
            format!("{used} `{member}` of `{owner}`")
        }
        _ => used.to_owned(),
    }
}

/// What one compile against the retained native surface lowered, and what
/// `read` took of its package graph first.
struct Lowered<T> {
    executable: crate::program::Executable,
    imported: rawr_lower::ImportedOutput,
    sources: Box<[diagnostic::Source]>,
    read: T,
}

/// The program `snapshot` holds, compiled from the parses and lowerings
/// `reuse` lends, with the native uses its lowering inferred. A lookup
/// with native provenance that misses is [`Error::NativeMiss`]. A compile
/// that `gathers` goes on past each failure in a from-source body that
/// `settle` may grow, and grows every one it meets at once. A resolution
/// failure `unreached` takes, at an item no seed includes, `settle` keeps
/// as the item's own.
fn lower<A: host::ImportAllocation, T>(
    compiler: crate::Compiler<'_>,
    snapshot: &crate::snapshot::Snapshot,
    allocation: &mut A,
    reuse: Reuse<'_>,
    read: impl FnOnce(&crate::Graph) -> T,
    (settle, unreached): (
        impl Fn(
            &T,
            &[diagnostic::Source],
            usize,
            &rawr_resolve::Error,
        ) -> Option<(std::path::PathBuf, String, usize)>,
        impl Fn(&T, &[diagnostic::Source], usize, &rawr_resolve::Error) -> bool,
    ),
    gathers: bool,
) -> Result<Lowered<T>, Error> {
    let engine = compiler.engine();
    // A compile lent no cache keeps what Cargo answers for itself alone.
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    rawr_resolve::steps::next("load");
    let (loaded, mut cache) = match reuse {
        Reuse::Fresh => (
            crate::Graph::load_snapshot(engine, snapshot, &mut answers),
            None,
        ),
        Reuse::Kept(cache) => (cache.load_snapshot(engine, snapshot), Some(cache)),
        Reuse::Read(parses) => (
            crate::Graph::load_snapshot_reading(engine, snapshot, parses, &mut answers),
            None,
        ),
    };
    // A file the snapshot lacks is one a save's edit made the program read,
    // which a load of the program supplies, as it answers a native miss
    // (D1152.1).
    let mut graph = loaded.map_err(|error| {
        if error.absent_from_snapshot() {
            Error::NativeMiss(error)
        } else {
            Error::Source(error)
        }
    })?;
    rawr_resolve::steps::next("expand crate macros");
    let expanded = graph.expand_crate_macros(engine.host_registry());
    rawr_resolve::steps::next("capture native uses");
    let sources = graph.diagnostic_sources();
    let read = read(&graph);
    // The program as the crate index reads it, which the verdict on its
    // crate uses reads (D1186.2).
    #[cfg(not(target_arch = "wasm32"))]
    let crate_program = crate::crate_source::interpreted::Program::of(&graph);
    // The program modules that bind prepared items, whose failure only a
    // check's refusal settles (D1120.4).
    #[cfg(not(target_arch = "wasm32"))]
    let bindings = graph.entry_package().crate_source_bindings(graph.sources());
    let native = graph
        .native_capture(allocation)
        .map_err(rawr_import_model::surface::Error::from)?;
    rawr_resolve::steps::next("resolve");
    // A round that grows what runs from source goes on past each failure
    // its growth may settle, so it grows the whole frontier the pass meets
    // in one round, as a check's round demands each path it misses
    // (38baa6dc3, #2698), rather than one failure per round.
    #[cfg(not(target_arch = "wasm32"))]
    let goes_past =
        |source: crate::source::Id, error: &rawr_resolve::Error, _: crate::resolution::Passing| {
            gathers && growable(bindings.as_ref(), source.index(), error)
        };
    #[cfg(target_arch = "wasm32")]
    let goes_past =
        |_: crate::source::Id, _: &rawr_resolve::Error, _: crate::resolution::Passing| {
            let _ = gathers;
            false
        };
    let others = std::cell::RefCell::new(Vec::new());
    // A compile lent a cache reuses each unit's resolution an earlier
    // compile kept there while what it reads is as it was (#1876).
    #[cfg(not(target_arch = "wasm32"))]
    let kept = cache.as_deref_mut().map(|cache| {
        std::cell::RefCell::new(std::mem::take(crate::import::resident::Cache::resolutions(
            cache,
        )))
    });
    #[cfg(not(target_arch = "wasm32"))]
    let resolved = expanded.and_then(|()| {
        crate::resolution::resolve_scoped(
            graph,
            engine.host_registry(),
            Some(native.clone()),
            kept.as_ref(),
            &goes_past,
            &others,
        )
    });
    #[cfg(not(target_arch = "wasm32"))]
    if let (Some(cache), Some(kept)) = (cache.as_deref_mut(), &kept) {
        let resolutions = crate::import::resident::Cache::resolutions(cache);
        *resolutions = kept.take();
        resolutions.said();
    }
    // The compile's scope, which resolves each piece its reveal appends
    // (D1187.2).
    #[cfg(not(target_arch = "wasm32"))]
    let (program, scope) = match resolved {
        Ok((program, scope)) => (Ok(program), Some(scope)),
        Err(failure) => (Err(failure), None),
    };
    #[cfg(target_arch = "wasm32")]
    let program = expanded.and_then(|()| {
        crate::resolution::resolve_gathering(
            graph,
            engine.host_registry(),
            native.clone(),
            cache
                .as_deref_mut()
                .map(crate::import::resident::Cache::resolutions),
            &goes_past,
            &others,
        )
    });
    let program = program.map_err(|failure| {
        // A crate derive whose item changed, or a crate macro's
        // call an edit made, is expanded by preparation, as a
        // native miss is answered (#593, #1125).
        let missed = matches!(
            failure.error,
            rawr_resolve::Error::ExpansionRequired { .. }
                | rawr_resolve::Error::MacroExpansionRequired { .. }
        ) || native.matches(
            rawr_runtime::program::source::Id::from_index(failure.primary.index()),
            &failure.error,
        ) || unheld_import(
            &native,
            engine.host_registry(),
            rawr_runtime::program::source::Id::from_index(failure.primary.index()),
            &failure.error,
        );
        #[cfg(not(target_arch = "wasm32"))]
        let missed = missed
            || crate::import::refusable(
                bindings.as_ref(),
                &sources,
                failure.primary.index(),
                &failure.error,
            )
            || crate::import::settled_by_check(
                bindings.as_ref(),
                failure.primary.index(),
                &failure.error,
            );
        // The pass's failure and each it went on past grow what runs
        // from source together, in one round.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((records, text, count)) = settled_all(
            std::iter::once(&failure).chain(others.borrow().iter()),
            |failure| {
                let source = failure.primary.index();
                (growable(bindings.as_ref(), source, &failure.error)
                    || unreached(&read, &sources, source, &failure.error))
                .then(|| settle(&read, &sources, source, &failure.error))
                .flatten()
            },
        ) {
            return Error::Grew {
                records,
                text,
                count,
            };
        }
        let resident = native
            .resident(
                rawr_runtime::program::source::Id::from_index(failure.primary.index()),
                &failure.error,
            )
            .map(|used| resident_miss(used, &failure.error));
        let error = crate::Error::resolution(sources.clone(), failure);
        match resident {
            Some(what) => Error::ResidentMiss { error, what },
            None if missed => Error::NativeMiss(error),
            None => Error::Source(error),
        }
    })?;
    // A failure at a crate item in a crate module run from source, which
    // the check settles (`settled_by_check`).
    #[cfg(not(target_arch = "wasm32"))]
    let settled = |source, error: &rawr_resolve::Error| {
        crate::import::settled_by_check(bindings.as_ref(), source, error)
    };
    #[cfg(target_arch = "wasm32")]
    let settled = |_: usize, _: &rawr_resolve::Error| false;
    rawr_resolve::steps::next("lower");
    // A running build decides each crate use at type arguments against its
    // carrier, as the check decided it against its plan (D1186.2).
    #[cfg(not(target_arch = "wasm32"))]
    let boundary = compiler
        .native()
        .zip(crate_program.as_ref())
        .map(|(native, crate_program)| {
            crate::crate_source::interpreted::Boundary::new(
                crate_program,
                &crate::crate_source::interpreted::indexes,
                verdict::Coverage::Carrier(native.carrier()),
                engine.host_registry(),
            )
        });
    #[cfg(not(target_arch = "wasm32"))]
    let pieces = |source, piece| {
        scope
            .as_ref()
            .and_then(|scope| scope.piece(engine, source, piece))
    };
    #[cfg(not(target_arch = "wasm32"))]
    let boundary = boundary.map(|boundary| boundary.with_pieces(&pieces));
    #[cfg(not(target_arch = "wasm32"))]
    let sourcing = boundary
        .as_ref()
        .map(|boundary| boundary as &dyn rawr_lower::Sourcing);
    #[cfg(target_arch = "wasm32")]
    let sourcing = None;
    let (executable, imported) = crate::program::Executable::from_package_with_uses(
        engine,
        (
            cache.map(crate::import::resident::Cache::lowerings),
            compiler.native().map(|native| *native.carrier().identity()),
            sourcing,
        ),
        program,
        allocation,
        Some(&Scope::new()),
        engine.optimization_level(),
    )
    .map_err(|failure| match failure {
        rawr_resolve::ImportedFailure::Surface(error) => Error::Resource(error.into()),
        rawr_resolve::ImportedFailure::Lowering(failure) => {
            let (evidence, mut error) = failure.into_parts();
            // A miss a proof could settle is still the miss here: this
            // compilation proves nothing, so the host's full preparation
            // does.
            #[cfg(feature = "rust-import")]
            if let rawr_resolve::compile::Kind::Resolution(
                rawr_resolve::Error::ImportedApplicationRequired {
                    miss: Some(miss), ..
                },
            ) = error.kind()
            {
                error = rawr_resolve::compile::Error::from((**miss).clone()).at(error.position());
            }
            let resident = match (&evidence, error.kind()) {
                (
                    rawr_resolve::LoweringEvidence::Original(source),
                    rawr_resolve::compile::Kind::Resolution(error),
                ) => native
                    .resident(*source, error)
                    .map(|used| resident_miss(used, error)),
                _ => None,
            };
            let missed = match (&evidence, error.kind()) {
                // A crate macro's call an edit made: preparation
                // expands it (#1125).
                (
                    _,
                    rawr_resolve::compile::Kind::Resolution(
                        rawr_resolve::Error::MacroExpansionRequired { .. },
                    ),
                ) => true,
                (
                    rawr_resolve::LoweringEvidence::Original(source),
                    rawr_resolve::compile::Kind::Resolution(error),
                ) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    if (settled(source.index(), error)
                        || crate::import::grows_import(error)
                        || unreached(&read, &sources, source.index(), error))
                        && let Some((path, records, count)) =
                            settle(&read, &sources, source.index(), error)
                    {
                        return Error::Grew {
                            records: path,
                            text: records,
                            count,
                        };
                    }
                    native.matches(*source, error)
                        || unheld_import(&native, engine.host_registry(), *source, error)
                        || settled(source.index(), error)
                }
                _ => false,
            };
            let error = crate::Error::compilation(sources.clone(), evidence, error);
            match resident {
                Some(what) => Error::ResidentMiss { error, what },
                None if missed => Error::NativeMiss(error),
                None => Error::Source(error),
            }
        }
    })?;
    Ok(Lowered {
        executable,
        imported,
        sources,
        read,
    })
}

/// Whether `carrier` covers each native use `imported` holds: the digest
/// of what each matched, or the first use it doesn't cover, placed in
/// `sources`.
fn covered(
    imported: &rawr_lower::ImportedOutput,
    sources: &[diagnostic::Source],
    carrier: &manifest::Carrier,
) -> Result<[u8; 32], Box<Unbound>> {
    let mut digest = Sha256::new();
    digest.update(b"rawr.resident.compiled-uses/v1");
    digest.update(carrier.identity());
    digest.update(carrier.coverage_digest());
    // The script functions each adapter holds: one adapter holds one
    // function at each slot, so two uses that pass two need two.
    let mut held = std::collections::BTreeMap::new();
    for used in &imported.uses {
        let path = host::path::public(&used.path);
        let matched = matched(used, imported, carrier);
        let shared = matched
            .as_ref()
            .and_then(coverage::Matched::entry)
            .filter(|_| !used.fillers.is_empty())
            .is_some_and(|entry| {
                **held.entry(*entry.identity()).or_insert(&*used.fillers) != *used.fillers
            });
        let Some(matched) = matched.filter(|_| !shared) else {
            // A use the carrier holds at a trait's stand-in is covered: the
            // crate type it gives there runs from source, and its value
            // crosses as the stand-in (D1156.2, D1152.5).
            #[cfg(not(target_arch = "wasm32"))]
            if !shared && stands_in(used, imported, carrier).is_some() {
                digest.update(b"stand-in");
                digest.update(path.as_bytes());
                continue;
            }
            let what = if shared {
                format!("`{path}`: its adapter already holds other script functions")
            } else {
                format!("`{path}`")
            };
            // An instance at a crate type is one the running build holds
            // natively, and the save's rounds couldn't run it from source.
            // So is a structural row of a crate type, which only code
            // compiled for the type has (D1157.3–4).
            let resident = if shared {
                None
            } else if let Some(operation) = structural_operation(&used.selector) {
                Some(format!("{operation} of {what}"))
            } else {
                used.types
                    .iter()
                    .any(names_crate_type)
                    .then(|| format!("{what} at its types"))
            };
            return Err(Box::new(Unbound {
                at: sources
                    .get(used.source.index())
                    .map(|source| (source.clone(), used.span)),
                miss: None,
                what: Some(what),
                types: if shared {
                    Box::default()
                } else {
                    used.types.clone()
                },
                resident,
            }));
        };
        digest.update(matched.digest());
    }
    Ok(digest.finalize().into())
}

/// What a use of a type's structure that `selector` selects does, as a
/// refusal names it (D1157.4): `None` for a selector that names an item.
fn structural_operation(selector: &rawr_identity::Selector) -> Option<String> {
    use rawr_identity::Selector;
    match selector {
        Selector::StructConstructor(_) => Some("the construction".to_owned()),
        Selector::StructField(field) => Some(format!("the field `{}`", field.name())),
        Selector::EnumVariant { name, .. } => Some(format!("the variant `{name}`")),
        Selector::Declaration
        | Selector::Function { .. }
        | Selector::Constant { .. }
        | Selector::Method { .. }
        | Selector::AssociatedFunction { .. }
        | Selector::AssociatedConstant { .. }
        | Selector::Unavailable => None,
    }
}

/// Whether `ty` names a crate's type anywhere in it.
fn names_crate_type(ty: &convert::Type) -> bool {
    match ty {
        convert::Type::Nominal { .. } => true,
        convert::Type::Option(inner)
        | convert::Type::Range(inner)
        | convert::Type::Sequence { element: inner, .. }
        | convert::Type::ConstArray { element: inner, .. }
        | convert::Type::Borrowed { ty: inner, .. }
        | convert::Type::ProfileMessage { payload: inner, .. } => names_crate_type(inner),
        convert::Type::Result(ok, err) => names_crate_type(ok) || names_crate_type(err),
        convert::Type::FunctionItem { input, output } => {
            names_crate_type(input) || names_crate_type(output)
        }
        convert::Type::Tuple(members)
        | convert::Type::Script {
            arguments: members, ..
        } => members.iter().any(names_crate_type),
        _ => false,
    }
}

/// What `carrier` holds for `used`, a native use of `imported`, or `None`
/// when it doesn't cover it.
fn matched<'c>(
    used: &rawr_resolve::imported_use::ImportedUse,
    imported: &rawr_lower::ImportedOutput,
    carrier: &'c manifest::Carrier,
) -> Option<coverage::Matched<'c>> {
    // The impls that cross with its script types, as the runner was built
    // with them: a changed shape is a use it doesn't cover (#326).
    let impls = crate::import::crossing_impls(
        &used.types,
        &imported.impls,
        imported.programs.source(used.source),
    );
    verdict::matched(used, &impls, carrier)
}

/// Where `carrier` holds `used`, a native use of `imported`, at a trait's
/// stand-in (`verdict::stands_in`).
#[cfg(not(target_arch = "wasm32"))]
fn stands_in(
    used: &rawr_resolve::imported_use::ImportedUse,
    imported: &rawr_lower::ImportedOutput,
    carrier: &manifest::Carrier,
) -> Option<Box<[usize]>> {
    let impls = crate::import::crossing_impls(
        &used.types,
        &imported.impls,
        imported.programs.source(used.source),
    );
    verdict::stands_in(used, &impls, carrier)
}

/// The crate types `used` gives at `positions`, the stand-in's, each by
/// the path `registry` holds it at: the types the floor holds no instance
/// at, which are first used (D1152.5).
#[cfg(not(target_arch = "wasm32"))]
fn first_used(
    used: &rawr_resolve::imported_use::ImportedUse,
    positions: &[usize],
    registry: &host::Registry,
) -> Vec<crate::crate_source::interpreted::FirstUsed> {
    positions
        .iter()
        .filter_map(|position| match used.types.get(*position)? {
            convert::Type::Nominal {
                definition,
                arguments,
            } => {
                let identity = host::type_def::import::Identity::new(*definition.as_bytes());
                Some(crate::crate_source::interpreted::FirstUsed {
                    path: registry.imported_type_name(&identity)?.to_string().into(),
                    arguments: arguments.clone(),
                    source: used.source,
                    span: used.span,
                })
            }
            _ => None,
        })
        .collect()
}

/// The program `snapshot` holds, compiled as a save compiles it against
/// `native`, the native surface `compiler` lends ([`Output::transform_plain`]
/// then [`Output::cover`]), with the [`crate::program::Positions`] that place its
/// steps in its files. A source whose text `parses` holds the parse of is
/// read from it, and nothing the compile does is kept. A use `native`'s
/// carrier doesn't cover is the error [`Unbound::running`] reports: code
/// a debugger evaluates in a paused run can't make a use its build lacks.
pub(crate) fn positioned(
    compiler: crate::Compiler<'_>,
    native: &crate::import::runner::account::Native,
    snapshot: &crate::snapshot::Snapshot,
    parses: Option<&crate::Parses>,
) -> Result<(rawr_runtime::AST, crate::program::Positions), crate::Error> {
    let resource = |error| crate::Error::import(crate::import::Error::Surface(error));
    let mut attempt = crate::import::runner::account::support::Pending::transform(
        native.attempt().map_err(resource)?,
    );
    let reuse = parses.map_or(Reuse::Fresh, Reuse::Read);
    let lowered = match lower(
        compiler,
        snapshot,
        &mut attempt,
        reuse,
        |_| (),
        (|_, _, _, _| None, |_, _, _, _| false),
        false,
    ) {
        Ok(lowered) => lowered,
        Err(Error::NativeMiss(error) | Error::ResidentMiss { error, .. }) => {
            return Err(Unbound::missed(error).running());
        }
        Err(Error::Source(error)) => return Err(error),
        Err(Error::Resource(error)) => return Err(resource(error)),
        #[cfg(not(target_arch = "wasm32"))]
        Err(Error::Grew { .. }) => unreachable!("a debugger's compile grows nothing"),
    };
    covered(&lowered.imported, &lowered.sources, native.carrier())
        .map_err(|unbound| unbound.running())?;
    let executable = lowered.executable;
    attempt.finish().require(executable.kept());
    Ok(executable.into_ast_with_positions())
}

/// A use of a crate this compiler has no binding for: a lookup with native
/// provenance that missed, or a use at types the carrier doesn't cover.
/// A universe runner (`rawr_import_vocabulary::universe`), which binds what its own
/// program uses and prepares nothing more, reports it as the program's
/// error where the program makes the use ([`Self::error`]). So does code
/// a debugger evaluates in a paused run, whose process gains no native
/// code while it runs ([`Self::running`]). Any other runner prepares it.
pub struct Unbound {
    at: Option<(diagnostic::Source, Span)>,
    /// The lookup's own error, reported when it has no position.
    miss: Option<crate::Error>,
    /// The use the carrier lacks, for `RAWR_VERBOSE`'s line.
    what: Option<String>,
    /// The types it is used at, which that line names by path.
    types: Box<[convert::Type]>,
    /// What the use does to a type the running build holds natively,
    /// when it misses a structural row of that type or an instance at it:
    /// a save is refused there and never prepares (D1157.3).
    resident: Option<String>,
}

impl Unbound {
    /// A lookup with native provenance that missed, at the position its
    /// own error reports.
    pub(crate) fn missed(error: crate::Error) -> Self {
        let at = error.report().ok().and_then(|report| {
            report
                .labels()
                .iter()
                .find(|label| label.kind() == diagnostic::LabelKind::Primary)
                .map(|label| (label.source().clone(), label.span()))
        });
        Self {
            at,
            miss: Some(error),
            what: None,
            types: Box::default(),
            resident: None,
        }
    }

    /// A miss of a structural row of a type the running build holds
    /// natively, `what` naming the operation and the type.
    pub(crate) fn resident(error: crate::Error, what: String) -> Self {
        Self {
            resident: Some(what),
            ..Self::missed(error)
        }
    }

    /// Whether the use misses something of a type the running build holds
    /// natively: a structural row, or an instance at that type.
    pub(crate) const fn is_resident(&self) -> bool {
        self.resident.is_some()
    }

    /// The error at the use in a save the running build can't take: it
    /// misses a structural row or an instance of a type the build holds
    /// natively, which the save never prepares for, so the program keeps
    /// running its previous generation (D1157.3, D1156.1).
    pub(crate) fn refused(self) -> crate::Error {
        let what = self
            .resident
            .clone()
            .unwrap_or_else(|| "this use of a crate".to_owned());
        self.reported(
            |_| format!("the running build holds no native code for {what}"),
            "the running build was not compiled with this operation",
            Some("the program keeps running its previous version; restarting it builds this in"),
        )
    }

    /// Where the use is, as its file's path and the line and column it
    /// starts at, and what missed, in one line, with its types named by
    /// the paths `registry` holds them at.
    pub(crate) fn describe(&self, registry: &host::Registry) -> String {
        let place = self.at.as_ref().map(|(source, span)| {
            let start = span.start();
            format!(
                "{}:{}:{}",
                source.identity(),
                start.line().unwrap_or(0),
                start.position().unwrap_or(0)
            )
        });
        let miss = self.miss.as_ref().map(ToString::to_string).or_else(|| {
            let what = self.what.clone()?;
            Some(if self.types.is_empty() {
                what
            } else {
                let types = self
                    .types
                    .iter()
                    .map(|ty| spelled(ty, registry))
                    .collect::<Vec<_>>();
                format!("{what} at types [{}]", types.join(", "))
            })
        });
        match (place, miss) {
            (Some(place), Some(miss)) => format!("{place}: {miss}"),
            (Some(place), None) => format!("{place}: a use the carrier doesn't cover"),
            (None, Some(miss)) => miss,
            (None, None) => "a use the carrier doesn't cover".to_owned(),
        }
    }

    /// The program's error at the use.
    pub fn error(self) -> crate::Error {
        self.reported(
            |_| "this use of a crate is not available in this prebuilt runner".to_owned(),
            "the runner was not built with this call",
            None,
        )
    }

    /// The error at the use in code evaluated in a paused run, which names
    /// the use as the code writes it. The running process holds the native
    /// code its build compiled, and the use isn't in it; a save that writes
    /// the use in the program rebuilds the runner with it.
    pub(crate) fn running(self) -> crate::Error {
        self.reported(
            |written| match written {
                Some(written) => format!("the running build has no binding for `{written}`"),
                None => "the running build has no binding for this use of a crate".to_owned(),
            },
            "the running build was not compiled with this use",
            Some("writing this use in the program and saving it rebuilds the runner with it"),
        )
    }

    /// The report at the use: `message` given the code at its span, with
    /// `label` on it and `note` after it. With no position, the lookup's
    /// own error.
    fn reported(
        self,
        message: impl FnOnce(Option<&str>) -> String,
        label: &str,
        note: Option<&str>,
    ) -> crate::Error {
        let Some((source, span)) = self.at else {
            return self.miss.unwrap_or_else(|| {
                crate::Error::diagnostic(diagnostic::Error::EmptySourceIdentity)
            });
        };
        let message = message(written(&source, span));
        let report = diagnostic::Report::error(diagnostic::code::RESOLVE_HOST_OPERATION, message)
            .primary(source, span, Some(label.into()))
            .map(|report| match note {
                Some(note) => report.note(note).finish(),
                None => report.finish(),
            });
        match report {
            Ok(report) => crate::Error::import_diagnostic(report),
            Err(error) => crate::Error::diagnostic(error),
        }
    }
}

impl Matched {
    pub(crate) fn into_parts(self) -> (Output, [u8; 32], [u8; 32]) {
        (self.output, self.carrier, self.coverage)
    }
}

/// The code `span` covers in `source`, on one line: `None` when it covers
/// nothing. A span's end is where its last token starts: a call's `)`, or
/// a field's name, whose span is the point it starts at (`meter.count`
/// ends at `c`). The code goes on to that token's end.
fn written(source: &diagnostic::Source, span: Span) -> Option<&str> {
    let text = source.text();
    let byte = |at: rawr_runtime::Position| {
        diagnostic::offset(text, at.line().unwrap_or(1), at.position().unwrap_or(1))
    };
    let start = byte(span.start());
    let last = byte(span.end()).max(start);
    let rest = text.get(last..)?;
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let token = match rest.chars().next() {
        Some(first) if word(first) => rest.find(|c: char| !word(c)).unwrap_or(rest.len()),
        Some(first) => first.len_utf8(),
        None => 0,
    };
    let code = text.get(start..last + token)?.trim();
    (!code.is_empty() && !code.contains('\n')).then_some(code)
}

/// `ty` as Rust writes it, each crate type and trait by the path
/// `registry` holds it at, for a diagnostic. A definition no facade holds
/// is its digest's first bytes.
fn spelled(ty: &convert::Type, registry: &host::Registry) -> String {
    use rawr_identity::Definition;
    let all = |types: &[convert::Type]| {
        types
            .iter()
            .map(|ty| spelled(ty, registry))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let generic = |name: String, arguments: &[convert::Type]| {
        if arguments.is_empty() {
            name
        } else {
            format!("{name}<{}>", all(arguments))
        }
    };
    let unnamed = |bytes: &[u8; 32]| {
        bytes[..4]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let named = |definition: &Definition| {
        let bytes = definition.as_bytes();
        rawr_import_vocabulary::surface::identity::std_path(bytes)
            .map(|path| format!("std::{path}"))
            .or_else(|| {
                registry
                    .imported_type_name(&host::type_def::import::Identity::new(*bytes))
                    .map(|path| path.to_string())
            })
            .unwrap_or_else(|| format!("<definition {}>", unnamed(bytes)))
    };
    match ty {
        convert::Type::Unit => "()".to_owned(),
        convert::Type::Never => "!".to_owned(),
        convert::Type::Builtin(convert::Builtin::String) => "String".to_owned(),
        convert::Type::Builtin(convert::Builtin::Str) => "&str".to_owned(),
        convert::Type::Builtin(convert::Builtin::StaticStr) => "&'static str".to_owned(),
        convert::Type::Builtin(builtin) => builtin
            .rust_name()
            .map_or_else(|| format!("{builtin:?}"), str::to_owned),
        convert::Type::Nominal {
            definition,
            arguments,
        } => generic(named(definition), arguments),
        convert::Type::Option(element) => format!("Option<{}>", spelled(element, registry)),
        convert::Type::Result(ok, err) => format!(
            "Result<{}, {}>",
            spelled(ok, registry),
            spelled(err, registry)
        ),
        convert::Type::Sequence {
            element,
            length: Some(length),
            ..
        } => format!("[{}; {length}]", spelled(element, registry)),
        convert::Type::Sequence {
            element,
            owned: true,
            ..
        } => format!("Vec<{}>", spelled(element, registry)),
        convert::Type::Sequence { element, .. } => format!("&[{}]", spelled(element, registry)),
        convert::Type::ConstArray { element, parameter } => {
            format!("[{}; #{parameter}]", spelled(element, registry))
        }
        convert::Type::Tuple(members) => format!("({})", all(members)),
        convert::Type::Borrowed { mutable, ty } => format!(
            "&{}{}",
            if *mutable { "mut " } else { "" },
            spelled(ty, registry)
        ),
        convert::Type::Range(element) => format!("Range<{}>", spelled(element, registry)),
        convert::Type::FunctionItem { input, output } => format!(
            "fn({}) -> {}",
            spelled(input, registry),
            spelled(output, registry)
        ),
        convert::Type::ProfileMessage { payload, .. } => spelled(payload, registry),
        convert::Type::Parameter(index) => format!("#{index}"),
        convert::Type::Script {
            path, arguments, ..
        } => generic(format!("{path} (the program's)"), arguments),
        convert::Type::Inferred => "_".to_owned(),
        convert::Type::Object(object) => {
            let principal = object.principal().as_bytes();
            let name = registry.trait_name(principal).map_or_else(
                || format!("<trait {}>", unnamed(principal)),
                |name| name.to_string(),
            );
            format!(
                "{:?} dyn {}",
                object.pointer(),
                generic(name, object.arguments())
            )
        }
        convert::Type::Constant(value) => value.to_string(),
    }
}
