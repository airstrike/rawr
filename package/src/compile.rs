//! One aggregate package compiler shared by the library, the CLI and hosts.

#[cfg(feature = "rust-import")]
pub mod captured;

use rawr_resolve::project;
use rawr_runtime::{Engine, Scope};

use super::{Error, Graph};

/// What a compile of a snapshot reuses of earlier compiles.
#[cfg(feature = "rust-import")]
pub(crate) enum Reuse<'a> {
    /// Nothing: each source is parsed and lowered.
    Fresh,
    /// A runner's cache, which the compile reads and keeps its own work in.
    Kept(&'a mut super::import::resident::Cache),
    /// The parses a generation compiled from, read and never written:
    /// what code a debugger evaluates in it compiles from.
    Read(&'a super::Parses),
}

type ExecutableEvidence = (
    crate::program::Executable,
    Box<[rawr_runtime::diagnostic::Source]>,
    crate::source::Id,
    Option<crate::reload::source::Graph>,
);

pub(crate) fn executable(
    engine: &Engine,
    target: &project::Target,
    answers: &mut project::cargo::Answers,
) -> Result<crate::program::Executable, Error> {
    executable_with_evidence(engine, target, false, answers).map(|(executable, ..)| executable)
}

/// One in-memory file, `text` named `identity` and already parsed as
/// `unit` with `features`, compiled with them as the root of a crate: each inline module (`mod
/// geometry { .. }`) is read from the file's own text, as `rawr run` reads
/// it, without a file or a project. A file module (`mod util;`) needs the
/// project, so the single-file compiler refuses it.
///
/// The program is the single-file compiler's
/// ([`Executable::into_one_file`](crate::program::Executable::into_one_file)).
pub(crate) fn one_file(
    engine: &Engine,
    (unit, features): (rawr_runtime::parse::Unit, &rawr_runtime::features::Enabled),
    (identity, text): (&str, &str),
    (scope, optimization_level): (Option<&Scope>, rawr_runtime::OptimizationLevel),
) -> Result<crate::program::Executable, rawr_resolve::compile::Error> {
    for item in unit.items() {
        if let rawr_runtime::item::Parsed::Module(module) = item
            && module.inline.is_none()
        {
            return Err(rawr_resolve::Error::UnsupportedNominalSyntax {
                construct: "file modules require project/package compilation".into(),
                source: module.span,
            }
            .into());
        }
    }
    // A name no path can hold, as `../x`, is the file's name only.
    let snapshot = |identity: &str| {
        let path = std::path::Path::new("/").join(identity);
        super::snapshot::Snapshot::new(path.clone(), vec![(path, text.into())])
            .map(|snapshot| snapshot.with_features(features.clone()))
    };
    let snapshot = snapshot(identity)
        .or_else(|_| snapshot("main.rs"))
        .expect("one absolute file is a valid snapshot");
    // A file with no manifest asks Cargo nothing.
    let compiled = Graph::load_parsed(engine, &snapshot, unit, &mut project::cargo::Answers::new())
        .and_then(|graph| lower_graph(engine, graph, false, (scope, optimization_level)))
        .map_err(Error::into_file_error);
    compiled.map(|(executable, ..)| executable.into_one_file())
}

#[cfg(feature = "rust-import")]
pub(crate) fn snapshot(
    compiler: super::Compiler<'_>,
    snapshot: &super::snapshot::Snapshot,
) -> Result<rawr_runtime::AST, Error> {
    snapshot_program(compiler, snapshot, Reuse::Fresh, |_| ())
        .map(|(executable, ())| executable.into_hosted_ast())
}

/// The program `snapshot` holds, compiled as a runner compiles its start
/// ([`snapshot_generation_plain`]), with the [`crate::program::Positions`] that
/// place its steps in its files: code a debugger evaluates checks in the
/// program as the run checked it (#2292). On a compiler that lends a
/// native surface, that is a save's covered compile, so a use the
/// runner's build lacks is refused where it is written (#2406). A source
/// whose text `parses` holds the parse of is read from it; nothing the
/// compile does is kept.
#[cfg(feature = "rust-import")]
pub(crate) fn snapshot_with_positions(
    compiler: super::Compiler<'_>,
    snapshot: &super::snapshot::Snapshot,
    parses: Option<&super::Parses>,
) -> Result<(rawr_runtime::AST, crate::program::Positions), Error> {
    if let Some(native) = compiler.native() {
        return captured::positioned(compiler, native, snapshot, parses);
    }
    let reuse = parses.map_or(Reuse::Fresh, Reuse::Read);
    snapshot_program(compiler, snapshot, reuse, |_| ())
        .map(|(executable, ())| executable.into_ast_with_positions())
}

/// A generation of any program, a plain one included, for a runner with no
/// host profile. A compile lent `cache` reads and keeps there.
#[cfg(feature = "rust-import")]
pub(crate) fn snapshot_generation_plain(
    compiler: super::Compiler<'_>,
    snapshot: &super::snapshot::Snapshot,
    mut cache: Option<&mut super::import::resident::Cache>,
) -> Result<crate::reload::Candidate, Error> {
    let reuse = cache.as_deref_mut().map_or(Reuse::Fresh, Reuse::Kept);
    let (executable, (source, declared)) = snapshot_program(compiler, snapshot, reuse, |graph| {
        // A crate built for its tests runs them in place of its `main`.
        let declared = graph
            .entry_package()
            .features()
            .test()
            .then(|| super::test::Declared::of(graph));
        (crate::reload::source::Graph::from_package(graph), declared)
    })?;
    let tests = declared.map(|declared| super::test::Declared::compiled_in(declared, &executable));
    // The start compiled: what it ran from source, the runner carries
    // (D1165.1), and what it found on this thread, the next compile's
    // thread takes (#2698).
    if let Some(cache) = cache.as_deref_mut() {
        cache.carry();
        cache.hold();
    }
    let parses = cache.and_then(|cache| cache.parses());
    Ok(
        crate::reload::Candidate::from_package_plain(
            executable, source, compiler, snapshot, parses,
        )
        .with_tests(tests),
    )
}

/// The program `snapshot` holds, lowered as a runner lowers it: the
/// dependencies' macro calls expanded, and on a compiler that lends a
/// native surface, lowered against it, which reveals each opaque return
/// type (`fn view() -> impl Widget`) before a crate's generic call takes
/// it. `read` takes what it needs of the loaded graph first.
#[cfg(feature = "rust-import")]
fn snapshot_program<T>(
    compiler: super::Compiler<'_>,
    snapshot: &super::snapshot::Snapshot,
    reuse: Reuse<'_>,
    read: impl FnOnce(&Graph) -> T,
) -> Result<(crate::program::Executable, T), Error> {
    let engine = compiler.engine();
    // A compile lent no cache keeps what Cargo answers for itself alone.
    let mut answers = project::cargo::Answers::new();
    let (mut graph, mut cache) = match reuse {
        Reuse::Fresh => (Graph::load_snapshot(engine, snapshot, &mut answers)?, None),
        Reuse::Kept(cache) => (
            cache.load_snapshot_lent(engine, snapshot, compiler.native())?,
            Some(cache),
        ),
        Reuse::Read(parses) => (
            Graph::load_snapshot_reading(engine, snapshot, parses, &mut answers)?,
            None,
        ),
    };
    let expanded = graph.expand_crate_macros(engine.host_registry());
    let sources = graph.diagnostic_sources();
    let read = read(&graph);
    let resource = |error| Error::import(super::import::Error::Surface(error));
    let Some(native) = compiler.native() else {
        let program = expanded
            .and_then(|()| crate::resolution::resolve(graph, engine.host_registry()))
            .map_err(|failure| Error::resolution(sources.clone(), failure))?;
        return plain_executable(engine, program, &sources).map(|executable| (executable, read));
    };
    let mut attempt = super::import::runner::account::support::Pending::transform(
        native.attempt().map_err(resource)?,
    );
    // The program as the crate index reads it, which the verdict on its
    // crate uses reads (D1186.2).
    #[cfg(not(target_arch = "wasm32"))]
    let crate_program = graph.crate_program();
    // The scope each piece the reveal appends resolves in (D1187.2).
    #[cfg(not(target_arch = "wasm32"))]
    let mut scope = None;
    #[cfg(not(target_arch = "wasm32"))]
    let tolerated = |_: crate::source::Id, _: &rawr_resolve::Error, _| false;
    #[cfg(not(target_arch = "wasm32"))]
    let others = std::cell::RefCell::new(Vec::new());
    #[cfg(not(target_arch = "wasm32"))]
    let kept = cache
        .as_deref_mut()
        .map(|cache| std::cell::RefCell::new(std::mem::take(cache.resolutions())));
    let program = match cache.as_deref_mut() {
        // A runner's start resolves as each save's compile does, against
        // its native carrier, and keeps each unit's resolution and
        // declaring in the runner's cache: the save thread's first compile
        // reuses them rather than resolving the program again (#2698).
        #[cfg(not(target_arch = "wasm32"))]
        Some(cache) => {
            let capture = graph
                .native_capture(&mut attempt)
                .map_err(|error| resource(error.into()))?;
            let resolved = expanded.and_then(|()| {
                crate::resolution::resolve_scoped(
                    graph,
                    engine.host_registry(),
                    Some(capture),
                    kept.as_ref(),
                    &tolerated,
                    &others,
                )
            });
            if let Some(kept) = &kept {
                let resolutions = cache.resolutions();
                *resolutions = kept.take();
                resolutions.said();
            }
            match resolved {
                Ok((program, resolved)) => {
                    scope = Some(resolved);
                    Ok(program)
                }
                // A start the carrier's capture refuses, as a miss in a
                // prepared binding's signature, which a start binds
                // unbound, is resolved as a start always was.
                Err(_) => {
                    let mut graph =
                        cache.load_snapshot_lent(engine, snapshot, compiler.native())?;
                    graph
                        .expand_crate_macros(engine.host_registry())
                        .and_then(|()| crate::resolution::resolve(graph, engine.host_registry()))
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        Some(cache) => {
            let capture = graph
                .native_capture(&mut attempt)
                .map_err(|error| resource(error.into()))?;
            let kept = expanded.and_then(|()| {
                crate::resolution::resolve_gathering(
                    graph,
                    engine.host_registry(),
                    capture,
                    Some(cache.resolutions()),
                    &|_, _, _| false,
                    &std::cell::RefCell::new(Vec::new()),
                )
            });
            match kept {
                Ok(program) => Ok(program),
                Err(_) => {
                    let mut graph =
                        cache.load_snapshot_lent(engine, snapshot, compiler.native())?;
                    graph
                        .expand_crate_macros(engine.host_registry())
                        .and_then(|()| crate::resolution::resolve(graph, engine.host_registry()))
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        None => expanded.and_then(|()| {
            crate::resolution::resolve_scoped(
                graph,
                engine.host_registry(),
                None,
                None,
                &tolerated,
                &others,
            )
            .map(|(program, resolved)| {
                scope = Some(resolved);
                program
            })
        }),
        #[cfg(target_arch = "wasm32")]
        None => expanded.and_then(|()| crate::resolution::resolve(graph, engine.host_registry())),
    }
    .map_err(|failure| Error::resolution(sources.clone(), failure))?;
    let kept = cache.map(super::import::resident::Cache::lowerings);
    // Initial, neutral and ordinary checked outputs overlap resident candidates
    // too. Their executable and captured support share this one contribution;
    // converting a neutral executable into its AST must retain live support.
    // Each crate use at type arguments decided against the runner's
    // carrier, as each save's compile decides it (D1186.2).
    #[cfg(not(target_arch = "wasm32"))]
    let boundary = crate_program.as_ref().map(|crate_program| {
        super::crate_source::interpreted::Boundary::new(
            crate_program,
            &super::crate_source::interpreted::indexes,
            super::crate_source::verdict::Coverage::Carrier(native.carrier()),
            engine.host_registry(),
        )
    });
    #[cfg(not(target_arch = "wasm32"))]
    let pieces = |source, piece| {
        scope
            .as_ref()
            .and_then(|scope: &crate::resolution::Scope<'_>| scope.piece(engine, source, piece))
    };
    #[cfg(not(target_arch = "wasm32"))]
    let boundary = boundary.map(|boundary| boundary.with_pieces(&pieces));
    #[cfg(not(target_arch = "wasm32"))]
    let sourcing = boundary
        .as_ref()
        .map(|boundary| boundary as &dyn rawr_lower::Sourcing);
    #[cfg(target_arch = "wasm32")]
    let sourcing = None;
    let (executable, _uses) = crate::program::Executable::from_package_with_uses(
        engine,
        (kept, Some(*native.carrier().identity()), sourcing),
        program,
        &mut attempt,
        Some(&Scope::new()),
        engine.optimization_level(),
    )
    .map_err(|failure| match failure {
        rawr_resolve::ImportedFailure::Surface(error) => resource(error.into()),
        rawr_resolve::ImportedFailure::Lowering(failure) => {
            let (evidence, error) = failure.into_parts();
            Error::compilation(sources.clone(), evidence, error)
        }
    })?;
    attempt.finish().require(executable.kept());
    Ok((executable, read))
}

/// The executable of `program`, compiled with no native carrier.
#[cfg(feature = "rust-import")]
fn plain_executable(
    engine: &Engine,
    program: rawr_resolve::Program,
    sources: &[rawr_runtime::diagnostic::Source],
) -> Result<crate::program::Executable, Error> {
    crate::program::Executable::from_package_resolved(
        engine,
        program,
        Some(&Scope::new()),
        engine.optimization_level(),
    )
    .map_err(|failure| {
        let (evidence, error) = failure.into_parts();
        Error::compilation(sources.into(), evidence, error)
    })
}

fn executable_with_evidence(
    engine: &Engine,
    target: &project::Target,
    retain_source: bool,
    answers: &mut project::cargo::Answers,
) -> Result<ExecutableEvidence, Error> {
    executable_from_graph(engine, Graph::load(engine, target, answers)?, retain_source)
}

/// [`executable_with_evidence`] of a graph already loaded.
pub(crate) fn executable_from_graph(
    engine: &Engine,
    graph: Graph,
    retain_source: bool,
) -> Result<ExecutableEvidence, Error> {
    lower_graph(
        engine,
        graph,
        retain_source,
        (Some(&Scope::new()), engine.optimization_level()),
    )
}

/// [`executable_from_graph`], lowered with `scope`'s constants at
/// `optimization_level`.
fn lower_graph(
    engine: &Engine,
    graph: Graph,
    retain_source: bool,
    (scope, optimization_level): (Option<&Scope>, rawr_runtime::OptimizationLevel),
) -> Result<ExecutableEvidence, Error> {
    let sources = graph.diagnostic_sources();
    let entry = graph.entry_source().id();
    let source = retain_source.then(|| crate::reload::source::Graph::from_package(&graph));
    let program = crate::resolution::resolve(graph, engine.host_registry())
        .map_err(|failure| Error::resolution(sources.clone(), failure))?;
    let executable = crate::program::Executable::from_package_resolved(
        engine,
        program,
        scope,
        optimization_level,
    )
    .map_err(|failure| {
        let (evidence, error) = failure.into_parts();
        Error::compilation(sources.clone(), evidence, error)
    })?;
    Ok((executable, sources, entry, source))
}
