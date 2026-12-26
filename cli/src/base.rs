//! The base every program gets: the language and its core intrinsics
//! (`format!`, `println!`, ..). A program an installed extension serves is
//! handed to it after this one load; see `crate::main`.
//! A program nothing else serves runs once here: its top level, then
//! `fn main` if there is one, as in Rust.

use std::path::{Path, PathBuf};

use rawr_package::Cells;
use rawr_resolve::layer::{Claims, Sheet};
use rawr_resolve::project;
use rawr_runtime::{diagnostic, CallFnOptions, Dynamic, Engine, Scope};

/// A program as the command loaded it: the one parse every later step of
/// the command uses, its facts and the parse cells it was loaded through.
pub struct Loaded {
    /// The discovered target.
    pub target: project::Target,
    /// The program's package graph.
    pub graph: rawr_package::Graph,
    /// Its facts, one cell per source.
    pub sheet: Sheet,
    /// The parse cells it was loaded through.
    pub cells: Cells,
}

/// Discover the program at `path` (the current directory when `None`),
/// keeping what Cargo answers in `answers`.
pub fn discover(
    path: Option<&PathBuf>,
    answers: &mut project::cargo::Answers,
) -> Result<project::Target, diagnostic::Report> {
    match path {
        Some(path) => project::Target::discover(path, answers),
        None => project::Target::current(answers),
    }
    .map_err(|error| rawr_resolve::report::from_project(&error))
}

/// How a command builds the program it loads: as `cargo build` does, or
/// as `cargo test` does, with `cfg(test)` holding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Build {
    /// `rawr run` and `rawr check`.
    Program,
    /// `rawr test`.
    Test,
}

impl Build {
    /// An engine that parses a program for this build. Its async code
    /// gives the core's future, as rustc's needs no runtime crate until a
    /// future is polled.
    #[must_use]
    pub fn parser(self) -> Engine {
        let mut engine = rawr_runtime::future::facade::engine();
        engine.set_test(self == Self::Test);
        engine
    }

    /// The parse cells directory of `target` for this build: a test
    /// build's parse differs, so its cells are kept apart.
    #[must_use]
    pub fn cells(self, target: &project::Target) -> PathBuf {
        let directory = crate::cells::directory(target);
        match self {
            Self::Program => directory,
            Self::Test => directory.join("test"),
        }
    }
}

/// Discover and load the program at `path` once, with its facts, for
/// `build`. A source whose parse cell holds its text is read from the
/// cell, not parsed. Discovery and the load keep what Cargo answers in
/// `answers`.
pub fn load(
    path: Option<&PathBuf>,
    build: Build,
    answers: &mut project::cargo::Answers,
) -> Result<Loaded, diagnostic::Report> {
    load_reading(
        path,
        build,
        answers,
        rawr_package::Graph::load_with_cells,
        Cells::new,
    )
}

/// [`load`] through cells that remember each parse they read or make, for
/// a process that loads the program again: each later load reads an
/// unchanged source from memory rather than from its cell.
pub fn load_remembering(
    path: Option<&PathBuf>,
    build: Build,
    answers: &mut project::cargo::Answers,
) -> Result<Loaded, diagnostic::Report> {
    load_reading(
        path,
        build,
        answers,
        rawr_package::Graph::load_with_cells,
        |directory| Cells::new(directory).remember(),
    )
}

/// [`load`] without the crate sources a dependency runs from: enough to
/// judge who serves the program, which the binary it is handed to loads
/// whole.
pub fn load_own(
    path: Option<&PathBuf>,
    build: Build,
    answers: &mut project::cargo::Answers,
) -> Result<Loaded, diagnostic::Report> {
    load_reading(
        path,
        build,
        answers,
        rawr_package::Graph::load_own_with_cells,
        Cells::new,
    )
}

/// [`load`], loading the graph with `graph` through the cells `cells`
/// opens in their directory.
fn load_reading(
    path: Option<&PathBuf>,
    build: Build,
    answers: &mut project::cargo::Answers,
    graph: fn(
        &rawr_runtime::Engine,
        &project::Target,
        &Cells,
        &mut project::cargo::Answers,
    ) -> Result<rawr_package::Graph, rawr_package::Error>,
    cells: fn(PathBuf) -> Cells,
) -> Result<Loaded, diagnostic::Report> {
    let target = discover(path, answers)?;
    if let Some(package) = target.project().and_then(project::Project::package) {
        crate::cargo::settle(package.manifest());
    }
    let cells = cells(build.cells(&target));
    let graph = graph(&build.parser(), &target, &cells, answers)
        .map_err(|error| compile_report(&error, &target))?;
    let mut sheet = Sheet::default();
    sheet.update(&graph.loaded());
    Ok(Loaded {
        target,
        graph,
        sheet,
        cells,
    })
}

/// A live session's program, judged again across reloads: each reload
/// brings the sheet to its new load, and the claims are judged again only
/// when the facts changed. A session cannot hand its program elsewhere in
/// place: a program that no longer uses what the session serves gets a
/// diagnostic asking for a restart, and the running program stays as it
/// was, as for any failed reload.
pub struct Session {
    claims: Claims,
    sheet: Sheet,
    verdict: Result<(), diagnostic::Report>,
}

impl Session {
    /// A session serving the program `claims` claimed.
    #[must_use]
    pub const fn new(claims: Claims, sheet: Sheet) -> Self {
        Self {
            claims,
            sheet,
            verdict: Ok(()),
        }
    }

    /// Whether this session still serves this reload's load.
    pub fn judge(&mut self, graph: &rawr_package::Graph) -> Result<(), diagnostic::Report> {
        if self.sheet.update(&graph.loaded()).changed {
            self.verdict = if self.claims.claim(self.sheet.facts()) {
                Ok(())
            } else {
                Err(diagnostic::Report::error(
                    diagnostic::code::FRAMEWORK_EXTENSION,
                    format!("this program no longer uses {}", uses(&self.claims)),
                )
                .help("stop it and run it again with `rawr run`")
                .finish())
            };
        }
        self.verdict.clone()
    }
}

/// What `claims` names, as a user reads it: the crates quoted (`` `name` ``)
/// and the sections (`Rust dependencies in Cargo.toml or a script's
/// frontmatter`), joined by "or".
#[must_use]
pub fn uses(claims: &Claims) -> String {
    claims
        .crates
        .iter()
        .map(|name| format!("`{name}`"))
        .chain(
            claims
                .sections
                .iter()
                .map(|section| rawr_resolve::layer::section_reason(section)),
        )
        .collect::<Vec<_>>()
        .join(" or ")
}

/// An engine for a program `rawr run`, `rawr check` or `rawr test` reads:
/// one that may reach everything, as a program Cargo builds may (D683.4).
#[must_use]
pub fn engine(build: Build) -> Engine {
    let mut engine = build.parser();
    engine.set_access(rawr_runtime::Access::all());
    engine
}

/// Compile a base program; the source path checked.
pub fn check(loaded: Loaded) -> Result<PathBuf, diagnostic::Report> {
    rawr_package::Compiler::new(&engine(Build::Program))
        .compile_package(loaded.graph)
        .map_err(|error| compile_report(&error, &loaded.target))?;
    Ok(loaded.target.source().path().to_path_buf())
}

/// Why a base program did not finish.
pub enum Failed {
    /// It did not compile.
    Compile(diagnostic::Report),
    /// It panicked or failed at run time. Rust exits with 101 for a panic.
    Panic(diagnostic::Report),
}

/// Run a base program once: how its `main`'s output ends the process, as
/// std's `Termination` reports it (a script without `main` succeeds).
pub fn run(loaded: Loaded) -> Result<rawr_runtime::program::Termination, Failed> {
    let Loaded { target, graph, .. } = loaded;
    let target = &target;
    // The process exits when `main` returns, ending the threads the program
    // left running, as a Rust program's does.
    let engine = engine(Build::Program).leak();
    // What the program prints goes to the terminal, then to the run's
    // session, when it has one (#2288).
    #[cfg(unix)]
    if rawr_runtime::teller::is_open() {
        engine.on_output(rawr_runtime::teller::write);
    }
    // The inspector serves from the start; its debugger is registered
    // with the running engine when a shell first needs it (#2297).
    let served = Served::serve(engine);
    let engine: &'static Engine = engine;
    // Code evaluated at a pause compiles into the program as it was read
    // (#490).
    let snapshot = served.as_ref().and_then(|_| {
        rawr_package::snapshot::Snapshot::of(&graph)
            .map_err(|error| {
                eprintln!(
                    "{}: `eval` is unavailable in this run: {error}",
                    crate::color::label(crate::color::Level::Warning)
                )
            })
            .ok()
    });
    let (ast, main, positions) = rawr_package::Compiler::new(engine)
        .compile_package_with_positions(graph)
        .map_err(|error| Failed::Compile(compile_report(&error, target)))?;
    let ast = std::sync::Arc::new(ast);
    let positions = std::sync::Arc::new(positions);
    if let Some(served) = served {
        if let Some(entry) = source(target) {
            let inspector = &served.inspector;
            let positions = std::sync::Arc::clone(&positions);
            let program = snapshot.map(|snapshot| {
                rawr::inspect::Program::new(
                    snapshot,
                    entry.clone(),
                    std::sync::Arc::clone(&positions),
                )
            });
            inspector.place(program, move |position| {
                let (file, span) = positions.locate_statement(&entry, position)?;
                Some((file.identity().to_owned(), span.start().line()?))
            });
        }
        served.compiled(engine, std::sync::Arc::clone(&ast));
    }
    locate_panics(target, &positions);
    let runtime = |error: Box<rawr_runtime::EvalAltResult>| {
        Failed::Panic(located(&error, target, &positions))
    };
    let mut scope = Scope::new();
    let value = engine
        .eval_ast_with_scope::<Dynamic>(&mut scope, &ast)
        .map_err(runtime)?;
    let Some(main) = main else {
        // A script's final value, as Rust's `{:?}` shows it.
        if !value.is_unit() {
            println!("{value:?}");
        }
        return Ok(rawr_runtime::program::Termination::of(Dynamic::UNIT));
    };
    let returned = engine
        .call_fn_with_options::<Dynamic>(
            CallFnOptions::new().eval_ast(false).rewind_scope(false),
            &mut scope,
            &ast,
            main,
            (),
        )
        .map_err(runtime)?;
    Ok(rawr_runtime::program::Termination::of(returned))
}

/// Locate a panic on any of the program's threads as [`located`] does.
pub(crate) fn locate_panics(
    target: &project::Target,
    positions: &std::sync::Arc<rawr_package::program::Positions>,
) {
    let target = target.clone();
    let positions = std::sync::Arc::clone(positions);
    diagnostic::locate_panics_with(move |error| Some(located(error, &target, &positions)));
}

/// A runtime `error` as Rust reports its panic. Its position is in the
/// lowered program: the compiler's `positions` map it back to its file,
/// the entry or a module's, or to none in code it wrote.
pub(crate) fn located(
    error: &rawr_runtime::EvalAltResult,
    target: &project::Target,
    positions: &rawr_package::program::Positions,
) -> diagnostic::Report {
    let Some(entry) = source(target) else {
        return diagnostic::Report::from_evaluation(None, error)
            .unwrap_or_else(|_| report(diagnostic::code::ENVIRONMENT_DIAGNOSTIC, error, None));
    };
    let located = match positions.locate(&entry, error) {
        Some((file, span)) => diagnostic::Report::from_evaluation_located(
            cargo_named(file, target),
            Some(span),
            error,
        ),
        None => {
            diagnostic::Report::from_evaluation_located(cargo_named(&entry, target), None, error)
        }
    };
    located.unwrap_or_else(|_| report(diagnostic::code::ENVIRONMENT_DIAGNOSTIC, error, Some(entry)))
}

/// The inspector a run's session named a socket for, served from the
/// program's start. Each step's file and line come from the compiler's
/// positions once the program compiled.
struct Served {
    inspector: rawr::inspect::Inspector,
    /// Where the compiled program hands over its debugger's registration,
    /// when a shell's first request for the debugger registers it: that
    /// request may come while the program compiles, and waits for it.
    on_request: Option<std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>>>,
}

impl Served {
    /// Serve the inspector on the socket the session named, ready for
    /// `engine` to take its debugger while it runs.
    fn serve(engine: &mut Engine) -> Option<Self> {
        let socket = std::env::var_os(crate::events::INSPECT).filter(|path| !path.is_empty())?;
        #[cfg(unix)]
        match rawr::inspect::Inspector::bind(Path::new(&socket)) {
            Ok(inspector) => {
                inspector.prepare(engine);
                let on_request = std::env::var_os(crate::events::DEBUGGER_ON_REQUEST)
                    .is_some_and(|value| !value.is_empty())
                    .then(|| {
                        let (send, registration) =
                            std::sync::mpsc::channel::<Box<dyn FnOnce() + Send>>();
                        inspector.register_on_request(move || {
                            if let Ok(register) = registration.recv() {
                                register();
                            }
                        });
                        send
                    });
                Some(Self {
                    inspector,
                    on_request,
                })
            }
            Err(error) => {
                eprintln!(
                    "{}: `inspect` is unavailable in this run: {error}",
                    crate::color::label(crate::color::Level::Warning)
                );
                None
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (engine, socket);
            None
        }
    }

    /// The program `engine` runs compiled as `ast`: register the debugger
    /// now, or at a shell's first request for it. Its breakpoints are
    /// placed on `ast` then.
    fn compiled(self, engine: &'static Engine, ast: std::sync::Arc<rawr_runtime::AST>) {
        let inspector = self.inspector;
        let register = move || {
            inspector.compiled(&ast);
            inspector.attach_running(engine);
        };
        match self.on_request {
            Some(on_request) => {
                let _ = on_request.send(Box::new(register));
            }
            None => register(),
        }
    }
}

fn source(target: &project::Target) -> Option<diagnostic::Source> {
    diagnostic::Source::new(
        target.source().path().to_string_lossy().into_owned(),
        target.source().text(),
    )
    .ok()
}

/// `file` named as a Cargo-built program names it in a panic: by its path
/// from the workspace root, or a lone file's from the current directory.
fn cargo_named(file: &diagnostic::Source, target: &project::Target) -> diagnostic::Source {
    cargo_path(Path::new(file.identity()), target)
        .and_then(|relative| {
            diagnostic::Source::new(relative.to_string_lossy().into_owned(), file.text()).ok()
        })
        .unwrap_or_else(|| file.clone())
}

/// `path` as a Cargo-built program names it in a panic, when it is under
/// the workspace root, or a lone file's under the current directory.
pub(crate) fn cargo_path<'a>(path: &'a Path, target: &project::Target) -> Option<&'a Path> {
    let base = match target.project() {
        Some(project) => Some(rawr_location::workspace_root(project.root().as_path())),
        None => std::env::current_dir().and_then(std::fs::canonicalize).ok(),
    }?;
    path.strip_prefix(base).ok()
}

pub(crate) fn compile_report(
    error: &rawr_package::Error,
    target: &project::Target,
) -> diagnostic::Report {
    error.report().unwrap_or_else(|report_error| {
        report(
            diagnostic::code::ENVIRONMENT_DIAGNOSTIC,
            error.unplaced(&report_error),
            source(target),
        )
    })
}

fn report(
    code: diagnostic::code::Code,
    message: impl std::fmt::Display,
    source: Option<diagnostic::Source>,
) -> diagnostic::Report {
    let builder = diagnostic::Report::error(code, message.to_string());
    match source {
        Some(source) => builder.source(source).finish(),
        None => builder.finish(),
    }
}
