//! Executable and native-use evidence from the same immutable snapshot pass.

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
pub(crate) mod native_tests;

use super::Reuse;
use crate::{diagnostic, host, package, program, reload, resolve, Engine, Scope, Span};
use rawr_import::classify::representability::convert;
use rawr_import::runner::manifest::{self, coverage};
use sha2::{Digest as _, Sha256};

/// Unbound compiler output. Native coverage and live-owner admission are still
/// required before this candidate can enter a resident reload transaction.
pub(crate) struct Output {
    pub(crate) candidate: reload::Candidate,
    pub(crate) imported: resolve::lower_nominal::ImportedOutput,
    /// The snapshot's sources, which a use the carrier misses is reported
    /// against.
    sources: Box<[diagnostic::Source]>,
    /// What a use the carrier misses grows what runs from source by.
    #[cfg(not(target_arch = "wasm32"))]
    rounds: package::import::Rounds,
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
    Source(#[from] package::Error),
    #[error(transparent)]
    NativeMiss(package::Error),
    /// A miss of a structural row of a type the running build holds
    /// natively, `what` naming the operation and the type: a save never
    /// prepares for it (D1157.3).
    #[error("{error}")]
    ResidentMiss { error: package::Error, what: String },
    #[error(transparent)]
    Resource(#[from] rawr_import::surface::Error),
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
        engine: &Engine,
        snapshot: &package::snapshot::Snapshot,
        allocation: &mut A,
        cache: Option<&mut package::import::resident::Cache>,
    ) -> Result<Self, Error> {
        Self::transform_settling(engine, snapshot, allocation, cache, Settling::ByCheck)
    }

    /// [`Self::transform_plain`], a failure in a from-source body the
    /// check settles growing what runs from source as `settling` says.
    pub(crate) fn transform_settling<A: host::ImportAllocation>(
        engine: &Engine,
        snapshot: &package::snapshot::Snapshot,
        allocation: &mut A,
        mut cache: Option<&mut package::import::resident::Cache>,
        settling: Settling,
    ) -> Result<Self, Error> {
        let reuse = cache.as_deref_mut().map_or(Reuse::Fresh, Reuse::Kept);
        #[cfg(not(target_arch = "wasm32"))]
        let settle = |(_, rounds): &(reload::source::Graph, package::import::Rounds),
                      sources: &[diagnostic::Source],
                      source: usize,
                      error: &resolve::Error| {
            if settling == Settling::ByCheck {
                return None;
            }
            let count = rounds.grew_at(sources, source, error, &engine.host_registry)?;
            let (path, records) = rounds.kept();
            Some((path, records, count))
        };
        #[cfg(target_arch = "wasm32")]
        let settle = |_: &(reload::source::Graph,),
                      _: &[diagnostic::Source],
                      _: usize,
                      _: &resolve::Error| {
            let _ = settling;
            None
        };
        let lowered = lower(
            engine,
            snapshot,
            allocation,
            reuse,
            |graph| {
                (
                    reload::source::Graph::from_package(graph),
                    #[cfg(not(target_arch = "wasm32"))]
                    package::import::Rounds::of(graph),
                )
            },
            settle,
        )?;
        #[cfg(not(target_arch = "wasm32"))]
        let (read, rounds) = lowered.read;
        #[cfg(target_arch = "wasm32")]
        let (read,) = lowered.read;
        let parses = cache.and_then(|cache| cache.parses());
        let candidate = reload::Candidate::from_package_plain(
            lowered.executable,
            read,
            engine,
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
    /// runs from source (D1140.2): the runner compiles the save again,
    /// in its own round, rather than preparing it. A use `carrier` holds at
    /// a trait's stand-in grows the crate types it gives there instead,
    /// which `registry` names: each is first used, so it runs from source
    /// and its value crosses at the stand-in (D1152.5).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn grew(&self, carrier: &manifest::Carrier, registry: &host::Registry) -> bool {
        let mut uncovered = Vec::new();
        let mut first = Vec::new();
        for used in self
            .imported
            .uses
            .iter()
            .filter(|used| !used.types.is_empty())
        {
            if matched(used, &self.imported, carrier).is_some() {
                continue;
            }
            match stands_in(used, &self.imported, carrier) {
                Some(positions) => first.extend(first_used(used, &positions, registry)),
                None => uncovered.push(used.clone()),
            }
        }
        let opened = !first.is_empty() && self.rounds.opened(&self.sources, &first);
        let grew = !uncovered.is_empty() && self.rounds.grew(&self.sources, &uncovered, registry);
        opened || grew
    }

    /// `snapshot`, this compile's, with the records its rounds kept where
    /// it holds those its check read: the next round's (D1140.2).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn grown(
        &self,
        snapshot: &package::snapshot::Snapshot,
    ) -> Result<package::snapshot::Snapshot, package::snapshot::Error> {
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
    native: &resolve::native::Capture,
    host: &host::Registry,
    source: crate::program::source::Id,
    error: &resolve::Error,
) -> bool {
    match error {
        resolve::Error::UnknownImport { path, .. } => {
            let site = native.at(source);
            site.missing_binding(host, path)
                || site.declared_binding(path)
                    && matches!(host.entry(path), Some(host::Entry::Module))
        }
        resolve::Error::UnknownImports { imports } => imports
            .iter()
            .any(|import| unheld_import(native, host, source, import)),
        _ => false,
    }
}

/// What a miss of a structural row did, `used`, to the type `error`
/// names, by the path the program reads it at: "lending this field
/// mutably (`&mut`) of `iced_core::widget::tree::Tree`".
fn resident_miss(used: &str, error: &resolve::Error) -> String {
    match error {
        resolve::Error::InvalidHostOperation { item, .. } => {
            let item = host::path::public(item);
            // A type of a crate whose modules run from source is read
            // through the crate's hidden root: `__rawr_source_iced_core`.
            let item = item.strip_prefix("__rawr_source_").unwrap_or(&item);
            format!("{used} of `{item}`")
        }
        resolve::Error::UnknownMember { owner, member, .. } => {
            let owner = host::path::public(owner);
            let owner = owner.strip_prefix("__rawr_source_").unwrap_or(&owner);
            format!("{used} `{member}` of `{owner}`")
        }
        _ => used.to_owned(),
    }
}

/// The steps of one compile against the retained native surface, each
/// named as it begins. Under `RAWR_VERBOSE=1` they are said once the
/// compile ends, whether it lowered or stopped at a miss, so a save's
/// round that grows what runs from source names its time too (#2698).
struct Steps {
    step: &'static str,
    since: std::time::Instant,
    took: Vec<(&'static str, std::time::Duration)>,
}

impl Steps {
    /// The compile's steps, from `step`, which begins now.
    fn begin(step: &'static str) -> Self {
        Self {
            step,
            since: std::time::Instant::now(),
            took: Vec::new(),
        }
    }

    /// End the current step and begin `step`.
    fn next(&mut self, step: &'static str) {
        let now = std::time::Instant::now();
        self.took.push((self.step, now.duration_since(self.since)));
        self.step = step;
        self.since = now;
    }
}

impl Drop for Steps {
    fn drop(&mut self) {
        if !std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
            return;
        }
        self.next("");
        let took = self
            .took
            .iter()
            .map(|(step, took)| format!("{step} {:.2} s", took.as_secs_f64()))
            .collect::<Vec<_>>();
        eprintln!("rawr runner: the compile's steps took: {}", took.join(", "));
    }
}

/// What one compile against the retained native surface lowered, and what
/// `read` took of its package graph first.
struct Lowered<T> {
    executable: program::Executable,
    imported: resolve::lower_nominal::ImportedOutput,
    sources: Box<[diagnostic::Source]>,
    read: T,
}

/// The program `snapshot` holds, compiled from the parses and lowerings
/// `reuse` lends, with the native uses its lowering inferred. A lookup
/// with native provenance that misses is [`Error::NativeMiss`].
fn lower<A: host::ImportAllocation, T>(
    engine: &Engine,
    snapshot: &package::snapshot::Snapshot,
    allocation: &mut A,
    reuse: Reuse<'_>,
    read: impl FnOnce(&package::Graph) -> T,
    settle: impl Fn(
        &T,
        &[diagnostic::Source],
        usize,
        &resolve::Error,
    ) -> Option<(std::path::PathBuf, String, usize)>,
) -> Result<Lowered<T>, Error> {
    // A compile lent no cache keeps what Cargo answers for itself alone.
    let mut answers = crate::project::cargo::Answers::new();
    let mut steps = Steps::begin("load");
    let (loaded, mut cache) = match reuse {
        Reuse::Fresh => (
            package::Graph::load_snapshot(engine, snapshot, &mut answers),
            None,
        ),
        Reuse::Kept(cache) => (cache.load_snapshot(engine, snapshot), Some(cache)),
        Reuse::Read(parses) => (
            package::Graph::load_snapshot_reading(engine, snapshot, parses, &mut answers),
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
    steps.next("expand crate macros");
    let expanded = graph.expand_crate_macros(&engine.host_registry);
    steps.next("capture native uses");
    let sources = graph.diagnostic_sources();
    let read = read(&graph);
    // The program modules that bind prepared items, whose failure only a
    // check's refusal settles (D1120.4).
    #[cfg(not(target_arch = "wasm32"))]
    let bindings = graph.entry_package().crate_source_bindings(graph.sources());
    let native = resolve::native::Capture::from_graph(&graph, allocation)?;
    steps.next("resolve");
    let program = expanded
        .and_then(|()| {
            let kept = cache
                .as_deref_mut()
                .map(package::import::resident::Cache::lowerings);
            resolve::lower_nominal::kept::resolve(engine, graph, native.clone(), kept)
        })
        .map_err(|failure| {
            // A crate derive whose item changed, or a crate macro's
            // call an edit made, is expanded by preparation, as a
            // native miss is answered (#593, #1125).
            let missed = matches!(
                failure.error,
                resolve::Error::ExpansionRequired { .. }
                    | resolve::Error::MacroExpansionRequired { .. }
            ) || native.matches(
                crate::program::source::Id::from_index(failure.primary.index()),
                &failure.error,
            ) || unheld_import(
                &native,
                &engine.host_registry,
                crate::program::source::Id::from_index(failure.primary.index()),
                &failure.error,
            );
            #[cfg(not(target_arch = "wasm32"))]
            let missed = missed
                || package::import::refusable(
                    bindings.as_ref(),
                    &sources,
                    failure.primary.index(),
                    &failure.error,
                )
                || package::import::settled_by_check(
                    bindings.as_ref(),
                    failure.primary.index(),
                    &failure.error,
                );
            #[cfg(not(target_arch = "wasm32"))]
            if (package::import::settled_by_check(
                bindings.as_ref(),
                failure.primary.index(),
                &failure.error,
            ) || package::import::grows_import(&failure.error))
                && let Some((path, records, count)) =
                    settle(&read, &sources, failure.primary.index(), &failure.error)
            {
                return Error::Grew {
                    records: path,
                    text: records,
                    count,
                };
            }
            let resident = native
                .resident(
                    crate::program::source::Id::from_index(failure.primary.index()),
                    &failure.error,
                )
                .map(|used| resident_miss(used, &failure.error));
            let error = package::Error::resolution(sources.clone(), failure);
            match resident {
                Some(what) => Error::ResidentMiss { error, what },
                None if missed => Error::NativeMiss(error),
                None => Error::Source(error),
            }
        })?;
    // A failure at a crate item in a crate module run from source, which
    // the check settles (`settled_by_check`).
    #[cfg(not(target_arch = "wasm32"))]
    let settled = |source, error: &resolve::Error| {
        package::import::settled_by_check(bindings.as_ref(), source, error)
    };
    #[cfg(target_arch = "wasm32")]
    let settled = |_: usize, _: &resolve::Error| false;
    steps.next("lower");
    let (executable, imported) = resolve::lower_package_with_uses(
        engine,
        cache.map(package::import::resident::Cache::lowerings),
        program,
        allocation,
        Some(&Scope::new()),
        engine.optimization_level,
    )
    .map_err(|failure| match failure {
        resolve::ImportedFailure::Surface(error) => Error::Resource(error),
        resolve::ImportedFailure::Lowering(failure) => {
            let (evidence, mut error) = failure.into_parts();
            // A miss a proof could settle is still the miss here: this
            // compilation proves nothing, so the host's full preparation
            // does.
            #[cfg(feature = "rust-import")]
            if let crate::ParseErrorType::Resolution(
                resolve::Error::ImportedApplicationRequired {
                    miss: Some(miss), ..
                },
            ) = error.err_type()
            {
                let miss = crate::ParseErrorType::Resolution((**miss).clone());
                error = crate::ParseError(Box::new(miss), error.position(), error.2.clone());
            }
            let resident = match (&evidence, error.err_type()) {
                (
                    resolve::LoweringEvidence::Original(source),
                    crate::ParseErrorType::Resolution(error),
                ) => native
                    .resident(*source, error)
                    .map(|used| resident_miss(used, error)),
                _ => None,
            };
            let missed = match (&evidence, error.err_type()) {
                // A crate macro's call an edit made: preparation
                // expands it (#1125).
                (
                    _,
                    crate::ParseErrorType::Resolution(resolve::Error::MacroExpansionRequired {
                        ..
                    }),
                ) => true,
                (
                    resolve::LoweringEvidence::Original(source),
                    crate::ParseErrorType::Resolution(error),
                ) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    if (settled(source.index(), error) || package::import::grows_import(error))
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
                        || unheld_import(&native, &engine.host_registry, *source, error)
                        || settled(source.index(), error)
                }
                _ => false,
            };
            let error = package::Error::compilation(sources.clone(), evidence, error);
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
    imported: &resolve::lower_nominal::ImportedOutput,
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
fn structural_operation(selector: &rawr_import::surface::identity::Selector) -> Option<String> {
    use rawr_import::surface::identity::Selector;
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
    used: &resolve::lower_nominal::ImportedUse,
    imported: &resolve::lower_nominal::ImportedOutput,
    carrier: &'c manifest::Carrier,
) -> Option<coverage::Matched<'c>> {
    // A dependency crate's item from that crate's root, as the carrier
    // names it: `iced::__rawr_crate_iced_widget_<id>::Column` is
    // `iced_widget::Column`.
    let path = host::path::public(&used.path);
    // The impls that cross with its script types, as the runner was built
    // with them: a changed shape is a use it doesn't cover (#326).
    let impls = package::import::crossing_impls(
        &used.types,
        &imported.impls,
        imported.programs.source(used.source),
    );
    carrier.cover(
        coverage::Use {
            path: &*path,
            selector: &used.selector,
            endpoint: None,
            types: &used.types,
            constants: &used.constants,
            slots: &used.slots,
            impls: &impls,
        },
        used.functions.iter().map(|function| coverage::Function {
            position: function.position,
            path: &*function.path,
            selector: &function.selector,
        }),
        used.mappers.iter().map(|mapper| coverage::Mapper {
            position: mapper.position,
            seal: &mapper.seal,
        }),
    )
}

/// The positions of `used`'s types at which `carrier` holds its item at a
/// trait's stand-in where `used` gives a crate type of its own, as a save
/// that adds a `container(..)` to a `column![..]` sees `Widget::boxed` at
/// a `Container` the floor never held: the container runs from source
/// next round and its value crosses as `Widget`'s stand-in, which the
/// floor holds `boxed` at (D1156.2, D1156.3), so `boxed` runs from source
/// for no round. `None` when `carrier` holds it at no stand-in.
#[cfg(not(target_arch = "wasm32"))]
fn stands_in(
    used: &resolve::lower_nominal::ImportedUse,
    imported: &resolve::lower_nominal::ImportedOutput,
    carrier: &manifest::Carrier,
) -> Option<Box<[usize]>> {
    let path = host::path::public(&used.path);
    let impls = package::import::crossing_impls(
        &used.types,
        &imported.impls,
        imported.programs.source(used.source),
    );
    let held = carrier.stands_in(
        coverage::Use {
            path: &*path,
            selector: &used.selector,
            endpoint: None,
            types: &used.types,
            constants: &used.constants,
            slots: &used.slots,
            impls: &impls,
        },
        used.functions.iter().map(|function| coverage::Function {
            position: function.position,
            path: &*function.path,
            selector: &function.selector,
        }),
        used.mappers.iter().map(|mapper| coverage::Mapper {
            position: mapper.position,
            seal: &mapper.seal,
        }),
    );
    if held.is_some() && std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
        eprintln!(
            "rawr: crate use {} is held at a trait's stand-in, which its value crosses as once it runs from source",
            used.path
        );
    }
    held
}

/// The crate types `used` gives at `positions`, the stand-in's, each by
/// the path `registry` holds it at: the types the floor holds no instance
/// at, which are first used (D1152.5).
#[cfg(not(target_arch = "wasm32"))]
fn first_used(
    used: &resolve::lower_nominal::ImportedUse,
    positions: &[usize],
    registry: &host::Registry,
) -> Vec<package::crate_source::interpreted::FirstUsed> {
    positions
        .iter()
        .filter_map(|position| match used.types.get(*position)? {
            convert::Type::Nominal {
                definition,
                arguments,
            } => {
                let identity = host::type_def::import::Identity::new(*definition.as_bytes());
                Some(package::crate_source::interpreted::FirstUsed {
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
/// `native`, the engine's retained native surface ([`Output::transform_plain`]
/// then [`Output::cover`]), with the [`program::Positions`] that place its
/// steps in its files. A source whose text `parses` holds the parse of is
/// read from it, and nothing the compile does is kept. A use `native`'s
/// carrier doesn't cover is the error [`Unbound::running`] reports: code
/// a debugger evaluates in a paused run can't make a use its build lacks.
pub(crate) fn positioned(
    engine: &Engine,
    native: &package::import::runner::account::Native,
    snapshot: &package::snapshot::Snapshot,
    parses: Option<&package::Parses>,
) -> Result<(crate::AST, program::Positions), package::Error> {
    let resource = |error| package::Error::import(package::import::Error::Surface(error));
    let mut attempt = package::import::runner::account::support::Pending::transform(
        native.attempt().map_err(resource)?,
    );
    let reuse = parses.map_or(Reuse::Fresh, Reuse::Read);
    let lowered = match lower(
        engine,
        snapshot,
        &mut attempt,
        reuse,
        |_| (),
        |_, _, _, _| None,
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
    let mut executable = lowered.executable;
    executable.retain_imported(attempt.finish());
    Ok(executable.into_ast_with_positions())
}

/// A use of a crate this compiler has no binding for: a lookup with native
/// provenance that missed, or a use at types the carrier doesn't cover.
/// A universe runner (`rawr_import::universe`), which binds what its own
/// program uses and prepares nothing more, reports it as the program's
/// error where the program makes the use ([`Self::error`]). So does code
/// a debugger evaluates in a paused run, whose process gains no native
/// code while it runs ([`Self::running`]). Any other runner prepares it.
pub(crate) struct Unbound {
    at: Option<(diagnostic::Source, Span)>,
    /// The lookup's own error, reported when it has no position.
    miss: Option<package::Error>,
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
    pub(crate) fn missed(error: package::Error) -> Self {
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
    pub(crate) fn resident(error: package::Error, what: String) -> Self {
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
    pub(crate) fn refused(self) -> package::Error {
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
    pub(crate) fn error(self) -> package::Error {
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
    pub(crate) fn running(self) -> package::Error {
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
    ) -> package::Error {
        let Some((source, span)) = self.at else {
            return self.miss.unwrap_or_else(|| {
                package::Error::diagnostic(diagnostic::Error::EmptySourceIdentity)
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
            Ok(report) => package::Error::import_diagnostic(report),
            Err(error) => package::Error::diagnostic(error),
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
    let byte = |at: crate::Position| {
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
    use rawr_import::surface::identity::Definition;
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
        Definition::std_path(bytes)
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
