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
}

impl Output {
    /// Compile any program, a plain one included. A compile lent `cache`
    /// reads and keeps there.
    pub(crate) fn transform_plain<A: host::ImportAllocation>(
        compiler: crate::Compiler<'_>,
        snapshot: &crate::snapshot::Snapshot,
        allocation: &mut A,
        mut cache: Option<&mut crate::import::resident::Cache>,
    ) -> Result<Self, Error> {
        // The compile's steps, said once it ends, a compile that stops at
        // a miss included (#2698).
        let _steps = rawr_resolve::steps::Collect::begin("load");
        let reuse = cache.as_deref_mut().map_or(Reuse::Fresh, Reuse::Kept);
        let lowered = lower(
            compiler,
            snapshot,
            allocation,
            reuse,
            reload::source::Graph::from_package,
        )?;
        let read = lowered.read;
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
        })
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
/// with native provenance that misses is [`Error::NativeMiss`].
fn lower<A: host::ImportAllocation, T>(
    compiler: crate::Compiler<'_>,
    snapshot: &crate::snapshot::Snapshot,
    allocation: &mut A,
    reuse: Reuse<'_>,
    read: impl FnOnce(&crate::Graph) -> T,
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
    // A compile stops at its first failure: no round grows what runs from
    // source past it (D1186 (e)).
    let goes_past =
        |_: crate::source::Id, _: &rawr_resolve::Error, _: crate::resolution::Passing| false;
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
    // What the runner's earlier compiles joined is the program's from its
    // start, where it ran (D1165.1, D1165.4).
    #[cfg(not(target_arch = "wasm32"))]
    let mut program = program;
    #[cfg(not(target_arch = "wasm32"))]
    let unjoined = match (cache.as_deref(), boundary.is_some()) {
        (Some(cache), true) => crate::crate_source::interpreted::Joined::join(
            cache.pieces(),
            &mut program,
            &pieces,
            engine.host_registry(),
        ),
        _ => Vec::new(),
    };
    #[cfg(not(target_arch = "wasm32"))]
    let boundary = boundary.map(|boundary| boundary.with_pieces(&pieces).with_carried(unjoined));
    #[cfg(not(target_arch = "wasm32"))]
    let sourcing = boundary
        .as_ref()
        .map(|boundary| boundary as &dyn rawr_lower::Sourcing);
    #[cfg(target_arch = "wasm32")]
    let sourcing = None;
    let (executable, imported) = crate::program::Executable::from_package_with_uses(
        engine,
        (
            cache
                .as_deref_mut()
                .map(crate::import::resident::Cache::lowerings),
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
    // Each crate type a piece joined the compile with, which the runner
    // carries once the compile succeeds (D1165.1).
    #[cfg(not(target_arch = "wasm32"))]
    if let (Some(cache), Some(boundary)) = (cache, boundary.as_ref()) {
        cache.joined(boundary.joined());
    }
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
                format!("`{path}`, which shares compiled code with other functions")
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
    // Each native type a program callable's output crosses as its
    // bound's stand-in, which the running build holds by a row of its
    // own: one it lacks is a resident miss (D1200.2, D1157.3).
    for row in &imported.rows {
        let [stand_in, hidden] = &row.types[..] else {
            continue;
        };
        if carrier.holds_row(stand_in, hidden) {
            digest.update(b"stand-in row");
            digest.update(
                rawr_import_vocabulary::classify::representability::object::tag(hidden)
                    .unwrap_or_default()
                    .as_bytes(),
            );
            continue;
        }
        use rawr_import_vocabulary::classify::representability::object;
        let unheld = match stand_in {
            convert::Type::Object(made) => {
                object::Row::new(made, hidden).map(|row| object::Unheld::new(row).to_string())
            }
            _ => None,
        }
        .unwrap_or_else(|| "holding a native value as its trait's stand-in".to_owned());
        return Err(Box::new(Unbound {
            at: sources
                .get(row.source.index())
                .map(|source| (source.clone(), row.span)),
            miss: None,
            what: Some(unheld.clone()),
            types: row.types.clone(),
            resident: Some(unheld),
        }));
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
    let lowered = match lower(compiler, snapshot, &mut attempt, reuse, |_| ()) {
        Ok(lowered) => lowered,
        Err(Error::NativeMiss(error) | Error::ResidentMiss { error, .. }) => {
            return Err(Unbound::missed(error).running());
        }
        Err(Error::Source(error)) => return Err(error),
        Err(Error::Resource(error)) => return Err(resource(error)),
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
        // A path nothing resolves, as an import of a crate module the save
        // opens that names what neither the module nor the build holds, is
        // that error as rustc gives it, never a missing operation (D1157.4).
        if self.resident.is_none()
            && let Some(miss) = &self.miss
            && miss.report().is_ok_and(|report| unresolved(report.code()))
        {
            return self.miss.unwrap_or_else(|| unreachable!("checked above"));
        }
        let what = self
            .resident
            .clone()
            .unwrap_or_else(|| "this use of a crate".to_owned());
        self.reported(
            |_| format!("{what} is not compiled into the running build"),
            "the running build was not compiled with this operation",
            Some("the previous version is still running, and a restart compiles this in"),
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
            (Some(place), None) => format!("{place}: a use not compiled into the running build"),
            (None, Some(miss)) => miss,
            (None, None) => "a use not compiled into the running build".to_owned(),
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
                Some(written) => format!("`{written}` is not compiled into the running build"),
                None => "this use of a crate is not compiled into the running build".to_owned(),
            },
            "the running build was not compiled with this use",
            Some("write this use in the program and save it to compile it in"),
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
            // A use no loaded source holds lies in a crate item's source a
            // save appended: the report names it, with no position, rather
            // than failing to place it (#2698).
            let what = self.what;
            return self.miss.unwrap_or_else(|| {
                let report = diagnostic::Report::error(
                    diagnostic::code::RESOLVE_HOST_OPERATION,
                    message(None),
                )
                .note(match what {
                    Some(what) => {
                        format!("the use of {what} is in dependency source this save loaded")
                    }
                    None => "the use is in dependency source this save loaded".to_owned(),
                });
                let report = match note {
                    Some(note) => report.note(note),
                    None => report,
                };
                crate::Error::import_diagnostic(report.finish())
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
        convert::Type::Projection {
            base,
            principal,
            name,
        } => {
            let principal = principal.as_bytes();
            let principal = registry.trait_name(principal).map_or_else(
                || format!("<trait {}>", unnamed(principal)),
                |name| name.to_string(),
            );
            format!("<{} as {principal}>::{name}", spelled(base, registry))
        }
    }
}

/// Whether `code` is rustc's for a path that resolves to nothing: an
/// unresolved import (E0432) or a path through a module or crate no scope
/// holds (E0433).
fn unresolved(code: diagnostic::code::Code) -> bool {
    [
        diagnostic::code::RESOLVE_UNKNOWN_IMPORT,
        diagnostic::code::RESOLVE_UNRESOLVED_IMPORT,
        diagnostic::code::RESOLVE_FAILED_PATH,
    ]
    .contains(&code)
}
