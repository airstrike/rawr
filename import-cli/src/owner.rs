//! The owner of a program's runner: it prepares the program through a
//! [`crate::Profile`], builds and starts the runner, and on each save
//! prepares again and swaps the runner's generation, keeping the last good
//! one when a save fails.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rawr_cli::color;
use rawr_import::runner::{Generated, Manifest};
use rawr_runtime::diagnostic;

use crate::report::Task;

const DEBOUNCE: Duration = Duration::from_millis(30);

/// The runner lane of a program.
pub type Lane = crate::native::Lane<rawr_package::import::Brand>;
type Built = rawr_import::runner::Manifest<rawr_import::runner::Built, rawr_package::import::Brand>;

mod native_form;
pub mod resident;

struct Initial {
    built: Built,
    snapshot: rawr_import_model::supervisor::snapshot::Bytes,
    inputs: rawr_package::reload::source::Inputs,
    manifests: resident::Manifests,
    /// The program the preparation read, which the first save starts from.
    base: Option<resident::Base>,
}

/// Check one imported application without opening a native window: its
/// Rust imports are resolved and extracted and the Rawr source is checked
/// against them. No runner is built; `rawr run` builds it. The shared
/// bindings the check used or extracted come back with the source, to
/// settle against the build-script outputs of the project's runner build
/// ([`settle_checked`]).
pub fn check(
    target: &rawr_resolve::project::Target,
    graph: Option<rawr_package::Graph>,
    profile: &dyn crate::Profile,
) -> Result<(PathBuf, rawr_import::bindings::Settlement), Unchecked> {
    same_build(target, &mut crate::project::Versions::default())?;
    let source = target.source().path().to_path_buf();
    let fallback = fallback(target)?;
    let revision = rawr_import_model::supervisor::Owner::new()
        .revision()
        .map_err(|error| framework(error, fallback.clone()))?;
    let mut prepared = profile
        .prepare(
            target,
            graph,
            revision,
            &rawr_import::supervisor::snapshot::attempt::Scope::begin(),
            // A check is its own run owner, with a lane of its own.
            &mut rawr_import::cargo::Lane::new(),
            None,
        )
        .map_err(|error| unchecked(error, fallback.clone()))?;
    // The check settled its final demand and binds nothing: the rounds
    // before it go now, as a bind would retire them (#2168).
    prepared
        .retire_superseded_rounds()
        .map_err(|error| Unchecked::Report(framework(error, fallback)))?;
    Ok((source, prepared.take_settlement()))
}

/// Why a check failed: the program's report, or a failed build of rawr's
/// copy of the program, whose report waits for `cargo check` to say whose
/// error it is.
pub enum Unchecked {
    /// What the program got wrong, or rawr did.
    Report(diagnostic::Report),
    /// Cargo failed to build rawr's copy of the program.
    Copy {
        /// What Cargo said.
        failure: rawr_import::location::copy::Failure,
        /// The program's entry source, the report's source.
        source: diagnostic::Source,
    },
}

impl Unchecked {
    /// The report, once `cargo` says how the program checks, or `None`
    /// when `cargo check` fails too: the program's error is cargo's to
    /// show, at the program's own paths, and neither rawr's check nor the
    /// copy's build shows its own. A failure cargo doesn't share is rawr's
    /// to report, the copy's without its paths or generated names.
    #[must_use]
    pub fn report(self, cargo: Option<&rawr_cli::cargo::Status>) -> Option<diagnostic::Report> {
        if failing(cargo).is_some() {
            return None;
        }
        Some(self.into_report())
    }

    /// The report with no word from `cargo check`: a failed build of the
    /// copy is rawr's.
    #[must_use]
    pub fn into_report(self) -> diagnostic::Report {
        match self {
            Self::Report(report) => report,
            Self::Copy { failure, source } => copied(failure, source),
        }
    }

    /// Whether this waits for `cargo check` to say whose error it is.
    const fn is_copy(&self) -> bool {
        matches!(self, Self::Copy { .. })
    }
}

/// What a `cargo check` that failed said.
fn failing(cargo: Option<&rawr_cli::cargo::Status>) -> Option<&rawr_cli::cargo::Outcome> {
    match cargo {
        Some(rawr_cli::cargo::Status::Finished(outcome)) if !outcome.is_clean() => Some(outcome),
        _ => None,
    }
}

/// A failed preparation: a failed build of rawr's copy of the program
/// waits for `cargo check`.
fn unchecked(error: crate::Error, source: diagnostic::Source) -> Unchecked {
    match error {
        crate::Error::Copy(failure) => Unchecked::Copy { failure, source },
        error => Unchecked::Report(import(error, source)),
    }
}

/// `cargo check` of the program at `location` as it is on disk now, run
/// when rawr's copy of it failed to build. `None` when it is no Cargo
/// crate or doesn't load. What Cargo answers is kept in `answers`.
fn checked_now(
    location: &Path,
    answers: &mut rawr_resolve::project::cargo::Answers,
) -> Option<rawr_cli::cargo::Status> {
    let target = rawr_resolve::project::Target::discover(location, answers).ok()?;
    let graph = rawr_package::Graph::load(&rawr_runtime::Engine::new(), &target, answers).ok()?;
    rawr_cli::cargo::begin(&graph).map(rawr_cli::cargo::Pending::finish)
}

impl From<diagnostic::Report> for Unchecked {
    fn from(report: diagnostic::Report) -> Self {
        Self::Report(report)
    }
}

/// The project's `cargo check` beside `rawr run` or `rawr test`, read for
/// its status alone: the runner's own build settles the shared bindings
/// (D609.4), so no build script's outputs are read. It waits for the
/// first runner build to end ([`Companion::started`]), and is reaped as it
/// ends.
enum Companion {
    /// Not started yet.
    Deferred(rawr_cli::cargo::Deferred),
    /// Running, waited for on a thread of its own.
    Running(std::thread::JoinHandle<rawr_cli::cargo::Status>),
}

impl Companion {
    /// The check, started now unless it already runs.
    #[must_use]
    fn started(self) -> Self {
        match self {
            Self::Deferred(deferred) => {
                let pending = deferred.start();
                Self::Running(std::thread::spawn(move || pending.finish()))
            }
            running @ Self::Running(_) => running,
        }
    }

    /// What the check said, once it ends; started now if it wasn't.
    #[must_use]
    fn finish(self) -> rawr_cli::cargo::Status {
        match self {
            Self::Deferred(deferred) => deferred.start().finish(),
            Self::Running(thread) => thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        }
    }
}

/// Publish, or refuse, the shared bindings a check used or extracted,
/// against the build-script outputs of the project's runner build, as a run
/// does after its runner build (D609.4, #661): those its runner's scripts
/// gave at the runner's profile when the runner was never built (D1160.7).
/// Without them the tables stay in the project. A table whose build scripts
/// gave the nightly other outputs is checked again, once its stale run is
/// cleaned (D742).
///
/// A failed check's report is [`Unchecked::report`]'s, with `cargo`'s
/// status, `None` when cargo's report is the whole of it.
pub fn settle_checked(
    mut checked: Result<(PathBuf, rawr_import::bindings::Settlement), Unchecked>,
    cargo: Option<&rawr_cli::cargo::Status>,
    target: &rawr_resolve::project::Target,
    profile: &dyn crate::Profile,
) -> Result<PathBuf, Option<diagnostic::Report>> {
    let reported = |unchecked: Unchecked| unchecked.report(cargo);
    let mut restarts = crate::Restarts::default();
    loop {
        let (source, settlement) = checked.map_err(reported)?;
        match settlement.settle_checked() {
            Ok(()) => return Ok(source),
            Err(error) if restarts.again(&error) => checked = check(target, None, profile),
            Err(error) => return Err(Some(framework(error, fallback(target).ok()))),
        }
    }
}

/// Run one imported application or preview under the generated child owner.
/// `graph` is the target's load when the caller already has it. `Ok(false)`
/// is a program that ended with a failing exit: it printed its own error as
/// it ran.
pub fn run(
    target: &rawr_resolve::project::Target,
    graph: Option<rawr_package::Graph>,
    lifecycle: rawr_import::process::Lifecycle,
    profile: &dyn crate::Profile,
) -> Result<bool, diagnostic::Report> {
    let mut kept = crate::Kept::default();
    let cells = cells(target, profile, &mut kept);
    let ran = session(
        target,
        Origin::graph(graph),
        lifecycle,
        profile,
        None,
        None,
        &cells,
        &mut kept,
        &mut None,
    )
    .map_err(Unchecked::into_report);
    events(ran.as_ref().map_err(Some), None);
    ran.map(|ended| matches!(ended, Ended::Exit(0) | Ended::Restart(..)))
}

/// Tell a supervising `rawr mcp` how a session ended (D537.4). A failure
/// without a report is `cargo`'s.
fn events(
    ran: Result<&Ended, Option<&diagnostic::Report>>,
    cargo: Option<&rawr_cli::cargo::Status>,
) {
    match ran {
        Ok(Ended::Exit(code)) => rawr_cli::events::ended(*code),
        Ok(Ended::Restart(..)) => {}
        Err(Some(report)) => rawr_cli::events::failed(report),
        Err(None) => {
            if let Some(outcome) = failing(cargo) {
                rawr_cli::events::failed_cargo(outcome);
            }
        }
    }
}

/// `rawr run` of a program (D500.1): it runs with `arguments` after its
/// name, as `cargo run` gives them, and with this process's stdin. A save
/// swaps or restarts it as [`run`] does. A program that panics or exits
/// with an error runs again on a save when stdin is a terminal or a `rawr
/// mcp` supervises the run; otherwise, or when it exits with status 0 or
/// Ctrl-C ended it, this returns its exit status (#1800). Its session is
/// hosted on the listener a shell `handed` the run, or on a socket of its
/// own.
///
/// `cargo`'s errors are printed when the program first ends. A program
/// whose copy fails to build as `cargo check` fails shows cargo's errors
/// alone, and fails with no report of its own (`Err(None)`).
pub fn run_program(
    target: &rawr_resolve::project::Target,
    graph: Option<rawr_package::Graph>,
    profile: &dyn crate::Profile,
    arguments: &[std::ffi::OsString],
    cargo: Option<rawr_cli::cargo::Deferred>,
    handed: Option<rawr_cli::events::Handed>,
    answers: rawr_resolve::project::cargo::Answers,
) -> Result<i32, Option<diagnostic::Report>> {
    // Ctrl-C at the terminal ends the program with SIGINT, as a shell
    // reports it.
    const INTERRUPTED: i32 = 128 + 2;
    // Cargo starts once the first runner is built, and is reaped as it
    // ends, not when the session first ends, so no finished check is left
    // a zombie through a long run.
    let mut cargo = cargo.map(Companion::Deferred);
    let program = rawr_import::process::Arguments {
        name: rawr_cli::supervise::program_name(target),
        arguments: arguments.to_vec(),
        prepare: Some(prepare),
        output: Some(output),
    };
    // Shells attach to the run here (D1053.2).
    let _session =
        rawr_cli::events::session::open(&rawr_cli::events::session::root(target), handed);
    // A run's human lines stay above its status line.
    rawr_cli::events::say_with(|line| rawr_import::process::say(line));
    // The program hears its reload outcomes on this stream (#1166). A
    // program runs without it when it can't be made.
    let reload = rawr_cli::events::reload::Stream::open()
        .inspect_err(|error| {
            rawr_import::process::say(format_args!(
                "rawr: the program won't hear its reload outcomes: {error}"
            ));
        })
        .ok();
    // A program whose profile has `panic = "abort"` ends a panic, which the
    // runner reports as Rust's status 101, as SIGABRT does in a shell.
    const ABORTED: i32 = 128 + 6;
    let aborts = |graph: Option<&rawr_package::Graph>| {
        graph.is_some_and(|graph| {
            graph.entry_package().panic() == rawr_resolve::project::cargo::Panic::Abort
        })
    };
    let mut abort = aborts(graph.as_ref());
    let lifecycle = rawr_import::process::Lifecycle::Run;
    let interactive = rawr_cli::supervise::interactive();
    let mut watcher = graph.as_ref().and_then(rawr_cli::supervise::Watcher::open);
    // The API graph each session's saves share, kept across restarts, and
    // what Cargo answered the command's load.
    let mut kept = crate::Kept::with_cargo(answers);
    let cells = cells(target, profile, &mut kept);
    let mut ran = session(
        target,
        Origin::graph(graph),
        lifecycle,
        profile,
        Some(&program),
        reload.as_ref(),
        &cells,
        &mut kept,
        &mut cargo,
    );
    loop {
        let restarted = matches!(ran, Ok(Ended::Restart(..)));
        // A session that ended hears from `cargo check`: the one started
        // with the run, or, for a later copy that failed to build, one of
        // the program as it is now.
        let checked = if restarted {
            None
        } else {
            let pending = cargo.take().map(Companion::finish);
            match &ran {
                Err(unchecked) if unchecked.is_copy() && pending.is_none() => {
                    checked_now(&location(target), kept.cargo())
                }
                _ => pending,
            }
        };
        let mut settled = ran.map_err(|unchecked| unchecked.report(checked.as_ref()));
        events(settled.as_ref().map_err(Option::as_ref), checked.as_ref());
        if let Some(reload) = &reload {
            reload.starting(match &settled {
                Ok(Ended::Restart(reason, _)) => Some(reason.as_str()),
                _ => None,
            });
        }
        // The preparation a restart already made, which the next session
        // starts from while it holds (#1761).
        let carried = match &mut settled {
            Ok(Ended::Restart(_, prepared)) => prepared.take(),
            _ => None,
        };
        if !restarted {
            rawr_cli::cargo::after_run(checked);
            match settled {
                Ok(Ended::Exit(101)) if abort && !interactive => return Ok(ABORTED),
                Ok(Ended::Exit(code)) if !interactive || code == 0 || code == INTERRUPTED => {
                    return Ok(code);
                }
                Ok(_) => rawr_import::process::say(format_args!(
                    "rawr: the program ended; a save runs it again"
                )),
                Err(report) if !interactive || watcher.is_none() => return Err(report),
                Err(Some(report)) => {
                    rawr_import::process::say(rawr_cli::diagnostic::render(&report))
                }
                Err(None) => {}
            }
            let Some(waiting) = watcher.as_mut() else {
                return Ok(0);
            };
            // A save that changed the program's files; a build touching
            // them without changing them is no save.
            let answers = kept.cargo();
            let ended = rawr_resolve::project::Target::discover(location(target), answers)
                .ok()
                .and_then(|target| contents(&target, &cells, answers));
            loop {
                waiting.wait();
                let now = rawr_resolve::project::Target::discover(location(target), answers)
                    .ok()
                    .and_then(|target| contents(&target, &cells, answers));
                if now.is_none() || now != ended {
                    break;
                }
            }
            start_again(reload.as_ref());
        }
        let next = match rawr_resolve::project::Target::discover(location(target), kept.cargo()) {
            Ok(next) => next,
            Err(error) => {
                ran = Err(rawr_resolve::report::from_project(&error).into());
                continue;
            }
        };
        let parsed = cells.counts().parsed;
        let graph = load(&next, &cells, kept.cargo()).ok();
        if rawr_cli::cells::verbose() {
            rawr_import::process::say(format_args!(
                "rawr-import: a new session's load parsed {} sources",
                cells.counts().parsed - parsed
            ));
        }
        if let Some(next) = graph.as_ref().and_then(rawr_cli::supervise::Watcher::open) {
            watcher = Some(next);
        }
        abort = aborts(graph.as_ref());
        ran = session(
            &next,
            Origin {
                graph,
                prepared: carried,
            },
            lifecycle,
            profile,
            Some(&program),
            reload.as_ref(),
            &cells,
            &mut kept,
            &mut cargo,
        );
    }
}

/// Why a save starts a program that ended.
const SAVED_AFTER_END: &str = "a save after the program ended";

/// A save reached a program that ended: say at once that it starts again,
/// before its preparation, so a shell waiting on the save hears from it
/// whether the start then runs or fails. The new program's reload
/// connections hear `restarted` first.
fn start_again(reload: Option<&rawr_cli::events::reload::Stream>) {
    rawr_import::process::say(format_args!("rawr: {SAVED_AFTER_END}; starting it again"));
    rawr_cli::events::restarting(SAVED_AFTER_END);
    if let Some(reload) = reload {
        reload.starting(Some(SAVED_AFTER_END));
    }
}

/// `rawr test` of a program (#1653): its runner runs the tests built as
/// `cargo test` builds them, with libtest's `arguments`, and reports as
/// libtest does. It runs them once, as `cargo test` does: a save that
/// restarts the runner runs them again from the program as it is then.
/// The status is libtest's.
///
/// `cargo`'s errors are printed after the report. Tests whose copy fails
/// to build as `cargo check` fails show cargo's errors alone, and fail
/// with no report of their own (`Err(None)`).
pub fn run_tests(
    target: &rawr_resolve::project::Target,
    graph: rawr_package::Graph,
    profile: &dyn crate::Profile,
    arguments: &[std::ffi::OsString],
    cargo: Option<rawr_cli::cargo::Deferred>,
    answers: rawr_resolve::project::cargo::Answers,
) -> Result<i32, Option<diagnostic::Report>> {
    let program = rawr_import::process::Arguments {
        name: rawr_cli::supervise::program_name(target),
        arguments: arguments.to_vec(),
        prepare: None,
        output: None,
    };
    let lifecycle = rawr_import::process::Lifecycle::Run;
    // Cargo starts once the first runner is built, and is reaped as it
    // ends, as for a run.
    let mut cargo = cargo.map(Companion::Deferred);
    let mut origin = Origin::graph(Some(graph));
    let mut kept = crate::Kept::with_cargo(answers);
    let cells = cells(target, profile, &mut kept);
    let ran = loop {
        match session(
            target,
            std::mem::take(&mut origin),
            lifecycle,
            profile,
            Some(&program),
            None,
            &cells,
            &mut kept,
            &mut cargo,
        ) {
            Ok(Ended::Restart(_, prepared)) => {
                origin = Origin {
                    graph: None,
                    prepared,
                };
            }
            Ok(Ended::Exit(code)) => break Ok(code),
            Err(unchecked) => break Err(unchecked),
        }
    };
    let checked = cargo.map(Companion::finish);
    let checked = match (&ran, checked) {
        (Err(unchecked), None) if unchecked.is_copy() => {
            checked_now(&location(target), kept.cargo())
        }
        (_, checked) => checked,
    };
    let settled = ran.map_err(|unchecked| unchecked.report(checked.as_ref()));
    rawr_cli::cargo::after_run(checked);
    settled
}

/// What each runner's command gets before it spawns: the program's reload
/// stream, and its debugger's sockets, which it registers a debugger on at
/// a shell's first request when none asked for one yet. No hook
/// runs in the child, so std spawns it with `posix_spawn` and copies none
/// of this process's memory. The runner clears the signal mask it inherits
/// itself.
fn prepare(command: &mut std::process::Command) {
    if let Some(path) = rawr_cli::events::reload::path() {
        command.env(rawr_cli::events::reload::VARIABLE, path);
    }
    rawr_cli::events::session::prepare(command);
}

/// The program's output, as this process copies it to its own stdout and
/// stderr, goes to the run's session too (#2288), which may take it in
/// place of this process's stream (#2367).
fn output(stream: rawr_import::process::Stream, bytes: &[u8]) -> bool {
    let stream = match stream {
        rawr_import::process::Stream::Stdout => rawr_runtime::Output::Stdout,
        rawr_import::process::Stream::Stderr => rawr_runtime::Output::Stderr,
    };
    rawr_cli::events::session::output(stream, bytes)
}

/// The contents of the program's files: its sources, its native modules
/// and its manifests, loaded through `cells`. `None` when it doesn't load.
fn contents(
    target: &rawr_resolve::project::Target,
    cells: &rawr_package::Cells,
    answers: &mut rawr_resolve::project::cargo::Answers,
) -> Option<Vec<(PathBuf, Option<Vec<u8>>)>> {
    let graph = load(target, cells, answers).ok()?;
    Some(rawr_cli::supervise::contents(&graph))
}

/// The program `target` selects, each source read from its parse in
/// `cells` while its text is the same, and parsed otherwise (#1762). What
/// Cargo answers is kept in `answers`.
fn load(
    target: &rawr_resolve::project::Target,
    cells: &rawr_package::Cells,
    answers: &mut rawr_resolve::project::cargo::Answers,
) -> Result<rawr_package::Graph, rawr_package::Error> {
    rawr_package::Graph::load_with_cells(&rawr_runtime::Engine::new(), target, cells, answers)
}

/// The parse cells of the program `target` selects, built as `profile`
/// builds it, remembered across its loads: each save and each session of
/// a run reads a source again only when its text changed (#1604, #1762).
/// They are `kept`'s, so a preparation that reads the same cells shares
/// them (#1849), and a test build's parses stay apart from the program's.
fn cells(
    target: &rawr_resolve::project::Target,
    profile: &dyn crate::Profile,
    kept: &mut crate::Kept,
) -> std::rc::Rc<rawr_package::Cells> {
    kept.cells(profile.build().cells(target))
}

/// Where the program is: the crate's root, or its single file.
fn location(target: &rawr_resolve::project::Target) -> PathBuf {
    target.project().map_or_else(
        || target.source().path().to_path_buf(),
        |project| project.location().to_path_buf(),
    )
}

/// How a [`session`] ended.
enum Ended {
    /// The program exited with this status.
    Exit(i32),
    /// A save changed the program in a way its running process can't
    /// take, for this reason; its runner is gone. The preparation the save
    /// made comes along, for the next session to start from (#1761).
    Restart(String, Option<Box<crate::Prepared>>),
}

/// What a [`session`] starts its program from: the caller's load of it,
/// and the preparation a restart already made, which the session's start
/// uses instead of preparing again while the files it read hold (#1761).
#[derive(Default)]
struct Origin {
    graph: Option<rawr_package::Graph>,
    prepared: Option<Box<crate::Prepared>>,
}

impl Origin {
    /// A start from the caller's load, with no preparation yet.
    const fn graph(graph: Option<rawr_package::Graph>) -> Self {
        Self {
            graph,
            prepared: None,
        }
    }
}

/// One run of the program's runners, until the program ends or a save
/// restarts it with a new start. A restart that needs no native build
/// starts a new process of the same runner here instead (D553.6), and
/// `reload`'s connections hear it restarted. Each save reads the program's
/// unchanged sources from their parses in `cells`, and parses only those
/// whose text changed (#1604). Each save shares the API graph `kept`, which
/// outlasts the session (#1822). The project's `cargo` check starts once
/// the session's first runner build ends, so the runner never waits behind
/// it for the build directory's lock (#2655).
#[allow(clippy::too_many_arguments)]
fn session(
    target: &rawr_resolve::project::Target,
    origin: Origin,
    lifecycle: rawr_import::process::Lifecycle,
    profile: &dyn crate::Profile,
    program: Option<&rawr_import::process::Arguments>,
    reload: Option<&rawr_cli::events::reload::Stream>,
    cells: &rawr_package::Cells,
    kept: &mut crate::Kept,
    cargo: &mut Option<Companion>,
) -> Result<Ended, Unchecked> {
    same_build(target, kept.versions())?;
    // Each save that changes Rawr source reads the same API fragments.
    kept.memos().keep_reads();
    let source = fallback(target)?;
    let root = project(target).ok_or_else(|| {
        framework(
            "cannot find a Cargo project for this program",
            source.clone(),
        )
    })?;
    // Where a save finds the program again: the crate's root, or a
    // script's own file.
    let target_path = location(target);
    // A host's window may listen on a socket under `target/rawr`; a killed
    // window cannot remove it, so its owner does, and `cargo clean` never
    // meets a stale one.
    let _socket = profile
        .socket(&root)
        .map(rawr_import::process::remove_on_exit);
    // A `rawr mcp` that started this run hears what happens (D537.3–4),
    // and the death of whatever started it, a server, a shell or a test,
    // ends the run and its program.
    rawr_cli::events::watch_parent(|| {
        rawr_cli::cargo::retire();
        drop(rawr_import::process::retire_owned());
    });
    if rawr_cli::events::supervised() {
        rawr_import::progress::listen(rawr_cli::events::building);
    }
    rawr_import::progress::begin(&root, "loading your program");
    // rawr's runtime compiles alongside the start, as nothing before the
    // runner's build reads it.
    rawr_import::runner::runtime::warm_ahead(&root);
    let start = resident::Start::now();
    let initial = initial_watched_program(
        target,
        origin,
        &target_path,
        lifecycle,
        profile,
        program,
        Some(&mut *kept),
    );
    *cargo = cargo.take().map(Companion::started);
    rawr_import::progress::finish(initial.is_ok());
    start.tell();
    let Some((mut lane, mut adapter, mut manifests, mut native_baseline, mut watched)) = initial?
    else {
        return Ok(Ended::Exit(0));
    };
    rawr_cli::events::running();

    let mut marked = marked(program.is_some(), &manifests);
    let mut admits = admits(program.is_some(), &manifests);
    // Whether a save swapped into the running `main`.
    let mut swapped_marked = false;
    let mut refresh_required = false;
    // The preparation a restart was last announced for.
    let mut announced = None;
    // Each save parses the program as its start did: a test build's with
    // `cfg(test)` holding, so the tests its runner runs stay in it.
    let parser = profile.build().parser();
    // The last save the runner compiled in place, which a restart as the
    // program refuses it, or panics after it, starts from.
    let mut swap = None;
    // A save whose runner build found a cache entry stale is attempted
    // again, whose preparation rebuilds it (#613).
    let mut restarts = crate::Restarts::default();
    // The runner's growth by the native form of what a save runs from
    // source, built beside the save loop (D1152.7 step 9).
    let mut growth = native_form::Growth::new(rawr_package::records::recorded(&root));
    // The program's run, as a block whose failures are checked against
    // the program's own end below.
    let ran = (|| -> Result<Ended, diagnostic::Report> {
        loop {
            match reaped(&mut lane, swapped_marked, lifecycle, &source)? {
                // The running build still stands when no native input
                // changed since it was checked.
                Some(Ended::Restart(reason, _))
                    if !refresh_required && adapter.resident_eligible(&native_baseline) =>
                {
                    if let Some(save) = swap.take()
                        && respawned(
                            &mut lane,
                            save,
                            adapter.unchanged(&native_baseline),
                            &reason,
                            reload,
                        )
                    {
                        swapped_marked = false;
                        continue;
                    }
                    return Ok(Ended::Restart(reason, None));
                }
                Some(ended) => return Ok(ended),
                None => {}
            }
            let now = Instant::now();
            // A runner that retired asked, as it retired, for its program to
            // be refreshed: the save is attempted again in full.
            if lane.take_refresh() {
                refresh_required = true;
                adapter
                    .observe(now)
                    .map_err(|error| framework(error, source.clone()))?;
            }
            // A native build that ended grows the runner, and its
            // generation swaps in as a save's does.
            if growth.finish(&mut lane, &root, kept, &adapter.waker()) {
                swapped_marked = true;
            }
            if let Some(watch_request) = adapter.start(now) {
                // A build in flight serves an older revision.
                growth.saved();
                // The program taking the save says how long it took, from
                // when the watcher saw it.
                rawr_cli::events::saved(watch_request.observed());
                let revision = match lane.revision() {
                    Ok(revision) => revision,
                    Err(error) => {
                        settle_failure(&mut lane, &mut adapter, framework(error, source.clone()))?;
                        continue;
                    }
                };
                let started = lane
                    .begin_compile()
                    .map_err(|error| framework(error, source.clone()))?;
                let scope = rawr_import::supervisor::snapshot::attempt::Scope::begin();
                let next_target =
                    match rawr_resolve::project::Target::discover(&target_path, kept.cargo()) {
                        Ok(target) => target,
                        Err(error) => {
                            lane.cancel_compile(started)
                                .map_err(|error| framework(error, source.clone()))?;
                            settle_failure(
                                &mut lane,
                                &mut adapter,
                                rawr_resolve::report::from_project(&error),
                            )?;
                            continue;
                        }
                    };
                let work = resident::Work::now(cells);
                let _fallback_inputs = match resident::attempt(
                    &mut lane,
                    &mut adapter,
                    &watch_request,
                    started,
                    revision,
                    &next_target,
                    &manifests,
                    &native_baseline,
                    refresh_required,
                    &mut watched,
                    &scope,
                    &parser,
                    cells,
                    kept.cargo(),
                    &source,
                ) {
                    Ok(resident::Attempt::Settled) => continue,
                    // The runner admits the generation at its
                    // next call from native code, and says `swapped` then
                    // (D553.3).
                    Ok(resident::Attempt::Swapped(save)) if admits => {
                        swapped_marked = true;
                        swap = Some(save);
                        rawr_cli::events::queued();
                        work.tell(cells);
                        // Crate code the save runs from source that the
                        // runner's build doesn't hold is owed its native
                        // form, which builds beside the program (D1147.1,
                        // D1148.3).
                        growth.swapped(rawr_package::records::recorded(&root));
                        continue;
                    }
                    Ok(resident::Attempt::Swapped(save)) => {
                        swap = Some(save);
                        rawr_cli::events::swapped();
                        work.tell(cells);
                        continue;
                    }
                    // The running `main` can't take the save, and said
                    // why: it restarts now, with no native build prepared
                    // for a swap that couldn't happen (D553.6). The runner
                    // compiled the save against its own build, so a new
                    // process of it runs the save.
                    Ok(resident::Attempt::Restart(reason, save, staged)) => {
                        rawr_import::process::say(format_args!(
                            "rawr: {reason}; restarting the program"
                        ));
                        rawr_cli::events::restarting(&reason);
                        // A native input that changed since the compile
                        // takes a new native build, which prepares and
                        // builds below while the program keeps running.
                        if !adapter.resident_eligible(&native_baseline) {
                            Some(staged)
                        } else if !respawned(
                            &mut lane,
                            save,
                            adapter.unchanged(&native_baseline),
                            &reason,
                            reload,
                        ) {
                            return Ok(Ended::Restart(reason.into(), None));
                        } else {
                            swapped_marked = false;
                            swap = None;
                            for error in adapter
                                .commit_inputs(staged)
                                .map_err(|error| watching(error, source.clone()))?
                            {
                                rawr_import::process::say(format_args!(
                                    "{}: file watcher: {error}",
                                    color::label(color::Level::Warning)
                                ));
                            }
                            continue;
                        }
                    }
                    Ok(resident::Attempt::Prepare(staged, reason, loaded)) => {
                        rawr_import::process::say(format_args!("rawr: preparing again: {reason}"));
                        rawr_cli::events::preparing(&reason.to_string());
                        kept.offer(cells, *loaded);
                        staged
                    }
                    Err(report) => {
                        settle_failure(&mut lane, &mut adapter, report)?;
                        continue;
                    }
                };
                let preparation = resident::Start::now();
                let store_work = rawr_import::progress::store_work();
                let prepared = profile.prepare(
                    &next_target,
                    None,
                    revision,
                    &scope,
                    lane.cargo(),
                    Some(&mut *kept),
                );
                preparation.tell_preparation();
                work.tell_reads();
                let prepared = match prepared {
                    Ok(prepared) => prepared,
                    // A newer save; its own attempt follows.
                    Err(crate::Error::Rawr(error)) if error.source_changed() => continue,
                    Err(error) => {
                        settle_failure(&mut lane, &mut adapter, import(error, source.clone()))?;
                        continue;
                    }
                };
                let next_manifests = prepared.manifests.clone();
                let demand = prepared.demand().to_vec();
                let mut prepared = prepared;
                let base = prepared.take_base();
                let (request, snapshot, project, inputs) = prepared.into_parts();
                let inputs = Arc::new(inputs);
                // What a new process of the running runner starts from when
                // the running `main` refuses this save, as it compiles it or
                // as it admits it (#1761).
                let respawn_from = admits.then(|| snapshot.clone());
                let observation = match inputs.encode_observation() {
                    Ok(observation) => observation,
                    Err(error) => {
                        settle_failure(&mut lane, &mut adapter, watching(error, source.clone()))?;
                        continue;
                    }
                };
                // A program with native islands (D501) keeps its runner while
                // the native build stays the same: the new generation swaps in
                // at its next call through a trampoline. Any other program's
                // swap went by the resident route above.
                let started = if next_manifests.has_islands() || marked {
                    match lane.begin_compile() {
                        Ok(started) => started,
                        Err(error) => {
                            settle_failure(
                                &mut lane,
                                &mut adapter,
                                framework(error, source.clone()),
                            )?;
                            continue;
                        }
                    }
                } else {
                    None
                };
                let preparation =
                    match lane.prepare_started_compile(started, request, snapshot, &observation) {
                        Ok(preparation) => preparation,
                        // The runner refused a generation the running
                        // `main` can't take, and said why (D553.6).
                        Err(crate::native::Error::Process(
                            rawr_import::process::RunnerError::ProfileRejected(reason),
                        )) if admits => {
                            rawr_import::process::say(format_args!(
                                "rawr: {reason}; restarting the program"
                            ));
                            rawr_cli::events::restarting(&reason);
                            // The runner compiled the save against its own
                            // build, whose request key the preparation kept:
                            // a new process of it runs the save (D553.6).
                            let next_native_baseline = adapter.native_baseline();
                            let save = respawn_from.map(|snapshot| {
                                resident::Respawn::new(snapshot, observation.into())
                            });
                            let staged = match save {
                                Some(save) => adapter
                                    .prepare_inputs(Arc::clone(&inputs))
                                    .ok()
                                    .filter(|_| {
                                        respawned(
                                            &mut lane,
                                            save,
                                            adapter.unchanged(&next_native_baseline),
                                            &reason,
                                            reload,
                                        )
                                    }),
                                None => None,
                            };
                            let Some(staged) = staged else {
                                return Ok(Ended::Restart(reason.into(), None));
                            };
                            manifests = next_manifests;
                            native_baseline = next_native_baseline;
                            watched = resident::Watched::default();
                            swapped_marked = false;
                            swap = None;
                            refresh_required = false;
                            restarts = crate::Restarts::default();
                            for error in adapter
                                .commit_inputs(staged)
                                .map_err(|error| watching(error, source.clone()))?
                            {
                                rawr_import::process::say(format_args!(
                                    "{}: file watcher: {error}",
                                    color::label(color::Level::Warning)
                                ));
                            }
                            continue;
                        }
                        Err(error) => {
                            settle_failure(
                                &mut lane,
                                &mut adapter,
                                framework(error, source.clone()),
                            )?;
                            continue;
                        }
                    };
                let staged = match adapter.prepare_inputs(Arc::clone(&inputs)) {
                    Ok(staged) => staged,
                    Err(error) => {
                        let report = match preparation {
                        rawr_import::process::hot::Preparation::Prepared(prepared) => {
                            match lane.abort_compile(prepared) {
                                Ok(()) => framework(error, source.clone()),
                                Err(cleanup) => framework(
                                    format!("cannot watch the program's files: {error}; cancelling the reload also failed: {cleanup}"),
                                    source.clone(),
                                ),
                            }
                        }
                        rawr_import::process::hot::Preparation::Miss(_) => {
                            framework(error, source.clone())
                        }
                    };
                        settle_failure(&mut lane, &mut adapter, report)?;
                        continue;
                    }
                };
                // Capture before the full path's final current validation, never
                // after adoption where an intervening native event could disappear.
                let next_native_baseline = adapter.native_baseline();
                // A hot commit swaps; a new runner restarts the program.
                let mut swapped = matches!(
                    preparation,
                    rawr_import::process::hot::Preparation::Prepared(_)
                );
                let mut stale = false;
                let admitted = match preparation {
                    rawr_import::process::hot::Preparation::Prepared(prepared) => lane
                        .revalidate_compile(prepared)
                        // The runner's own watcher revokes its request; this
                        // owner's gate is consulted only between these steps,
                        // never through validation, pinning or hot IPC.
                        .and_then(|prepared| lane.commit_compile(prepared))
                        .map(|_| crate::native::Watched::Installed)
                        .or_else(|error| {
                            // A newer save supersedes it, and its attempt follows.
                            if error.source_changed() {
                                Ok(crate::native::Watched::Obsolete)
                            } else {
                                Err(framework(error, source.clone()))
                            }
                        }),
                    // D500.4: a new native build restarts the program, and
                    // says why in one line, once for each new build. It
                    // builds from this preparation while the program keeps
                    // running (#1761, #1810); a build that fails leaves it
                    // running.
                    rawr_import::process::hot::Preparation::Miss(miss) => 'miss: {
                        let reason = if marked {
                            Some(manifests.restart_line(&next_manifests))
                        } else if announced.as_ref() != Some(&next_manifests) {
                            manifests.restart_reason(&next_manifests, || {
                                let outputs = rawr_location::outputs_here(&project);
                                lane.native_change(&miss, &outputs)
                            })
                        } else {
                            None
                        };
                        let (request, snapshot) = miss.into_parts();
                        let record = request.kept().ok();
                        let generated = request.generate(rawr_import_generate::generator());
                        // A running `main` whose save needs only adapters
                        // its build lacks grows a piece into its runner
                        // and takes the save in place (D1149).
                        let generated = match generated {
                            Ok(generated) if admits => {
                                match grow(&mut lane, generated, &snapshot, &observation, &project)
                                {
                                    Ok(grown) => {
                                        swapped = true;
                                        // The next cold start builds them
                                        // into its floor.
                                        if let Some(record) = &record {
                                            crate::runner_demand::store(&project, record, &demand);
                                            kept.run_on(record);
                                        }
                                        break 'miss grown
                                            .map(|_| crate::native::Watched::Installed)
                                            .or_else(|error| {
                                                // A newer save supersedes it.
                                                if error.source_changed() {
                                                    Ok(crate::native::Watched::Obsolete)
                                                } else {
                                                    Err(framework(error, source.clone()))
                                                }
                                            });
                                    }
                                    Err(generated) => Ok(*generated),
                                }
                            }
                            generated => generated,
                        };
                        if let Some(reason) = &reason {
                            rawr_import::process::say(format_args!(
                                "rawr: {reason}; restarting the program"
                            ));
                            rawr_cli::events::restarting(reason);
                            announced = Some(next_manifests.clone());
                        }
                        let mut report = |task, error: &dyn std::fmt::Display, again: bool| {
                            stale |= again;
                            crate::report::failure(task, error, Some(source.clone()))
                        };
                        let walks = rawr_import::progress::read_set_walks();
                        let built = generated
                            .map_err(|error| report(Task::Build, &error, restarts.again(&error)))
                            .and_then(|generated| {
                                lane.build(generated).map_err(|error| {
                                    report(Task::Build, &error, restarts.again(&error))
                                })
                            })
                            .inspect(|_| {
                                if let Some(record) = &record {
                                    crate::runner_demand::store(&project, record, &demand);
                                    kept.run_on(record);
                                }
                            })
                            .and_then(|mut built| {
                                built.retain_startup(&snapshot).map_err(|error| {
                                    report(Task::Start, &error, restarts.again(&error))
                                })?;
                                Ok(built)
                            });
                        // A program that exited with status 0 as its next
                        // runner built ended the run (D951). One that failed
                        // runs again from the save.
                        if built.is_ok() && matches!(lane.reap_if_exited(), Ok(true)) {
                            return Ok(Ended::Exit(0));
                        }
                        // A marked `main` ends before the new one runs, as a
                        // new session's start would end it (D943).
                        let handover = if marked {
                            if let (Some(reload), Some(reason)) = (reload, &reason) {
                                reload.starting(Some(reason.as_str()));
                            }
                            crate::native::Handover::Retire
                        } else {
                            crate::native::Handover::Overlap
                        };
                        // A build that failed leaves the running runner
                        // owing nothing: a save back to what it was built
                        // from swaps in place (#1892).
                        let built = built.inspect_err(|_| lane.forget_miss(revision));
                        built
                            .and_then(|built| {
                                // Its start walks its read set once, as the
                                // new runner observes its inputs (#1760).
                                lane.replace_built_started_request(
                                    built,
                                    snapshot,
                                    &mut adapter,
                                    &observation,
                                    watch_request,
                                    handover,
                                )
                                .map_err(|error| {
                                    report(Task::Start, &error, restarts.again(&error))
                                })
                            })
                            .inspect(|_| {
                                if rawr_cli::cells::verbose() {
                                    rawr_import::process::say(format_args!(
                                        "rawr-import: a new runner started, read-set walks {}",
                                        rawr_import::progress::read_set_walks() - walks
                                    ));
                                }
                            })
                    }
                };
                // What the save's store work came to, each cost that grows
                // with the whole store (#1843, #1844).
                if rawr_cli::cells::verbose() {
                    rawr_import::process::say(format_args!(
                        "rawr-import: a save's store work: {}",
                        rawr_import::progress::store_work().since(store_work)
                    ));
                }
                match admitted {
                    Ok(crate::native::Watched::Installed) => {
                        // The runner admits the generation at
                        // its next call from native code, and says `swapped`
                        // then (D553.3).
                        if swapped && admits {
                            swapped_marked = true;
                            rawr_cli::events::queued();
                        } else if swapped {
                            rawr_cli::events::swapped();
                        } else {
                            // A new runner: its program has taken no swap,
                            // and its kind is its new manifests'.
                            swapped_marked = false;
                            marked = self::marked(program.is_some(), &next_manifests);
                            admits = self::admits(program.is_some(), &next_manifests);
                            rawr_cli::events::running();
                        }
                        manifests = next_manifests;
                        native_baseline = next_native_baseline;
                        // The next save starts from the program this
                        // preparation read (D1152.1).
                        watched = ran(&lane, base, inputs, &observation);
                        // A swap the program refuses as it admits it, or
                        // panics after, restarts from it in a new process
                        // of this runner (#1761).
                        swap = respawn_from
                            .filter(|_| swapped)
                            .map(|snapshot| resident::Respawn::new(snapshot, observation.into()));
                        refresh_required = false;
                        restarts = crate::Restarts::default();
                        for error in adapter
                            .commit_inputs(staged)
                            .map_err(|error| watching(error, source.clone()))?
                        {
                            rawr_import::process::say(format_args!(
                                "{}: file watcher: {error}",
                                color::label(color::Level::Warning)
                            ));
                        }
                    }
                    Ok(crate::native::Watched::Obsolete) => warn(adapter.withdraw(staged)),
                    // The old program ended for the new one, which didn't
                    // start: no program runs, and it takes the full start.
                    Err(report) if lane.current_key().is_none() => {
                        warn(adapter.withdraw(staged));
                        rawr_import::process::say(rawr_cli::diagnostic::render(&report));
                        return Ok(Ended::Restart(
                            manifests.restart_line(&next_manifests),
                            None,
                        ));
                    }
                    // The save is attempted again, and its preparation rebuilds
                    // the entry that went stale.
                    Err(_) if stale => {
                        warn(adapter.withdraw(staged));
                        adapter
                            .observe(Instant::now())
                            .map_err(|error| watching(error, source.clone()))?;
                    }
                    Err(report) => {
                        warn(adapter.withdraw(staged));
                        settle_failure(&mut lane, &mut adapter, report)?;
                    }
                }
            }

            // What a save left owed a native form builds beside the save
            // loop, which a build's end wakes.
            if admits {
                growth.start(
                    &mut lane,
                    native_form::Start {
                        profile,
                        target: &target_path,
                        root: &root,
                        waker: adapter.waker(),
                    },
                );
            }
            // The next file event, the debounce's end, or the program's end
            // wakes the owner (D765).
            match adapter.wait() {
                Ok(()) => {}
                Err(rawr_watch::Notice::Backend(error)) => {
                    retain_report(
                    &mut lane,
                    watching(
                        format!("the file watcher stopped, so saves no longer reload the program: {error}"),
                        source.clone(),
                    ),
                )?;
                    return wait_for_window(&mut lane, &mut adapter, &source)
                        .map(|()| Ended::Exit(0));
                }
                Err(rawr_watch::Notice::Schedule(error)) => {
                    retain_report(
                    &mut lane,
                    framework(
                        format!("the reload scheduler stopped, so saves no longer reload the program: {error}"),
                        source.clone(),
                    ),
                )?;
                    return wait_for_window(&mut lane, &mut adapter, &source)
                        .map(|()| Ended::Exit(0));
                }
            }
        }
    })();
    match ran {
        // A program that ended as its owner asked its runner something
        // ended the run: its status stands, not the ask's failure.
        Err(report) if lane.exited() => {
            Ok(reaped(&mut lane, swapped_marked, lifecycle, &source)?.ok_or(report)?)
        }
        ran => Ok(ran?),
    }
}

/// Grow the running runner to `generated`, the build a save prepared, with
/// a piece built under the project's `target/rawr/pieces` (D1149), and
/// compile and commit the save against it. The build comes back when no
/// piece holds it, the piece doesn't build or load, or the save doesn't
/// compile against it, for a new runner to build from, and `RAWR_VERBOSE`
/// says why.
fn grow<B: rawr_import_model::surface::Runner>(
    lane: &mut crate::native::Lane<B>,
    generated: Manifest<Generated, B>,
    snapshot: &rawr_import_model::supervisor::snapshot::Bytes,
    observation: &[u8],
    project: &Path,
) -> Result<
    Result<rawr_import_model::supervisor::GenerationKey, crate::native::Error>,
    Box<Manifest<Generated, B>>,
> {
    let began = Instant::now();
    let Some(outputs) = rawr_location::outputs_here(project).first().cloned() else {
        return Err(Box::new(generated));
    };
    let grown = lane
        .grow(&generated, &outputs.join("rawr").join("pieces"))
        .and_then(|()| lane.begin_compile());
    let started = match grown {
        Ok(Some(started)) => started,
        Ok(None) => return Err(Box::new(generated)),
        Err(error) => {
            if rawr_cli::cells::verbose() {
                rawr_import::process::say(format_args!("rawr: no piece grows the runner: {error}"));
            }
            return Err(Box::new(generated));
        }
    };
    if rawr_cli::cells::verbose() {
        rawr_import::process::say(format_args!(
            "rawr: a piece grew the runner in {:.1} s",
            began.elapsed().as_secs_f64()
        ));
    }
    // A save that doesn't compile against the grown runner builds a new
    // one, as a save no piece holds does.
    let prepared =
        match lane.prepare_grown_compile(started, generated, snapshot.clone(), observation) {
            Ok(prepared) => prepared,
            Err(ungrown) if ungrown.rebuilds() => {
                if rawr_cli::cells::verbose() {
                    rawr_import::process::say(format_args!(
                        "rawr: the save didn't compile against the grown runner: {}",
                        ungrown.error
                    ));
                }
                return Err(ungrown.manifest);
            }
            Err(ungrown) => return Ok(Err(crate::native::Error::Process(ungrown.error))),
        };
    Ok(lane
        .revalidate_compile(prepared)
        .and_then(|prepared| lane.commit_compile(prepared)))
}

/// Whether the program is a marked `main`, which keeps running across a
/// save: the runner compiles the new generation beside it and admits it at
/// its next call from native code into script code (D553), an async
/// `main`'s included: its runtime's entry polls it on the thread that owns
/// the program (D527), and each step it runs there admits.
fn marked(program: bool, manifests: &resident::Manifests) -> bool {
    program && !manifests.has_islands()
}

/// Whether the running `main` admits a save: a marked one, or a native one
/// (D501), which runs on the thread that owns the program too (#1119) and
/// admits a save at its next call into marked code, and refuses one it
/// can't take, as a marked `main`'s does.
fn admits(program: bool, manifests: &resident::Manifests) -> bool {
    marked(program, manifests) || (program && manifests.has_islands())
}

/// Restart the program for `reason` in a new process of its runner, from
/// `save`, with no check and no native build (D553.6), and with
/// `unchanged`, no walk of its read set (#1755). `false` when it didn't
/// start, and no runner runs: the program takes the full start.
fn respawned(
    lane: &mut Lane,
    save: resident::Respawn,
    unchanged: Option<rawr_watch::native::Unchanged>,
    reason: &str,
    reload: Option<&rawr_cli::events::reload::Stream>,
) -> bool {
    if let Some(reload) = reload {
        reload.starting(Some(reason));
    }
    let walks = rawr_import::progress::read_set_walks();
    match save.start(lane, unchanged) {
        Ok(_) => {
            if rawr_cli::cells::verbose() {
                rawr_import::process::say(format_args!(
                    "rawr-import: a restart respawned its runner with no check, read-set walks {}",
                    rawr_import::progress::read_set_walks() - walks
                ));
            }
            rawr_cli::events::running();
            true
        }
        Err(error) => {
            // Each cause down to the runner's own reason, as when the new
            // process refuses the save at its first compile (#1761).
            if rawr_cli::cells::verbose() {
                let mut reason = error.to_string();
                let mut cause = std::error::Error::source(&error);
                while let Some(next) = cause {
                    // A wrapper that shows its cause already says it.
                    let said = next.to_string();
                    if !reason.ends_with(&said) {
                        reason = format!("{reason}: {said}");
                    }
                    cause = next.source();
                }
                rawr_import::process::say(format_args!(
                    "rawr-import: a restart couldn't respawn its runner: {reason}"
                ));
            }
            false
        }
    }
}

/// How the session ends when its program ended: `None` while it runs.
fn reaped(
    lane: &mut Lane,
    swapped_marked: bool,
    lifecycle: rawr_import::process::Lifecycle,
    source: &diagnostic::Source,
) -> Result<Option<Ended>, diagnostic::Report> {
    match lane.reap_if_exited() {
        Ok(true) => Ok(Some(Ended::Exit(0))),
        Ok(false) => Ok(None),
        // A panic in the first call after a swap, such as a framework's
        // own check that its hooks keep their order, restarts the program
        // with the new code instead of ending the run (D553.6): the
        // framework may be half-changed, so going back is not safe. The
        // runner says so by its status; a later panic is the program's
        // own, and ends it with 101.
        Err(crate::native::Error::Process(rawr_import::process::RunnerError::Exit(Some(
            rawr_runtime::future::PANICKED_AFTER_SAVE,
        )))) if swapped_marked && lifecycle == rawr_import::process::Lifecycle::Run => {
            let reason = "the program panicked after a save";
            rawr_import::process::say(format_args!("rawr: {reason}; restarting the program"));
            rawr_cli::events::restarting(reason);
            Ok(Some(Ended::Restart(reason.to_owned(), None)))
        }
        // The runner refused, as it admitted it, a save a value or a
        // callable made since its compile depends on the old types of, and
        // said why: the program starts again with the new code (#1746).
        Err(crate::native::Error::Process(rawr_import::process::RunnerError::Exit(Some(
            rawr_runtime::island::REFUSED,
        )))) if swapped_marked && lifecycle == rawr_import::process::Lifecycle::Run => {
            let reason = "a value made before a save took effect holds its old types";
            rawr_cli::events::restarting(reason);
            Ok(Some(Ended::Restart(reason.to_owned(), None)))
        }
        // rawr's Restart item in the program's menu bar asked for a new
        // start (#1990), and the runner said so.
        Err(crate::native::Error::Process(rawr_import::process::RunnerError::Exit(Some(
            rawr_runtime::process::RESTART,
        )))) if lifecycle == rawr_import::process::Lifecycle::Run => {
            let reason = "its menu asked for a restart";
            rawr_cli::events::restarting(reason);
            Ok(Some(Ended::Restart(reason.to_owned(), None)))
        }
        Err(crate::native::Error::Process(rawr_import::process::RunnerError::Exit(Some(code))))
            if lifecycle == rawr_import::process::Lifecycle::Run =>
        {
            Ok(Some(Ended::Exit(code)))
        }
        Err(error) => Err(framework(error, source.clone())),
    }
}

/// Prepare, build and install the program's first generation on a new
/// lane, started when `started` (a run or a preview) and not otherwise.
pub fn initial(
    target: &rawr_resolve::project::Target,
    graph: Option<rawr_package::Graph>,
    lifecycle: rawr_import::process::Lifecycle,
    started: bool,
    profile: &dyn crate::Profile,
) -> Result<(Lane, rawr_package::reload::source::Inputs), diagnostic::Report> {
    let source = fallback(target)?;
    let mut lane = open_lane(target, lifecycle, None, profile, &source)?;
    let Initial {
        built,
        snapshot,
        inputs,
        manifests: _,
        base: _,
    } = prepare_on_lane(
        &mut lane,
        target,
        Origin::graph(graph),
        profile,
        &source,
        None,
    )
    .map_err(Unchecked::into_report)?;
    let installed = if started {
        lane.replace_built_started(built, snapshot)
    } else {
        lane.replace_built(built, snapshot)
    };
    if let Err(error) = installed {
        drop(lane.shutdown());
        return Err(framework(error, source));
    }
    Ok((lane, inputs))
}

/// [`initial`], started and registered with a watcher over its inputs.
/// `None` when Cargo built the runner for a target this machine can't run,
/// as for a browser: the build is the whole run, and nothing starts.
#[allow(clippy::type_complexity)]
fn initial_watched_program(
    target: &rawr_resolve::project::Target,
    origin: Origin,
    target_path: &Path,
    lifecycle: rawr_import::process::Lifecycle,
    profile: &dyn crate::Profile,
    program: Option<&rawr_import::process::Arguments>,
    mut kept: Option<&mut crate::Kept>,
) -> Result<
    Option<(
        Lane,
        rawr_watch::Adapter,
        resident::Manifests,
        rawr_watch::native::Baseline,
        resident::Watched,
    )>,
    Unchecked,
> {
    let source = fallback(target)?;
    let mut lane = open_lane(target, lifecycle, program, profile, &source)?;
    let mut initial = prepare_on_lane(
        &mut lane,
        target,
        origin,
        profile,
        &source,
        kept.as_deref_mut(),
    )?;
    if let Some(foreign) = initial.built.foreign_target() {
        // A caller that takes the runner says where it runs.
        if !rawr_import::universe::delivery::delivers() {
            rawr_import::process::say(format_args!(
                "rawr: the runner is built for `{foreign}`, which this machine can't run, so it \
                 doesn't start"
            ));
        }
        drop(lane.shutdown());
        return Ok(None);
    }
    // A universe runner its caller takes is the caller's to start, as
    // ?play starts one as the server its snippets run on: the build is the
    // whole run, and the program doesn't run here, where it would reach
    // everything a program `rawr run` runs reaches.
    if rawr_import_vocabulary::universe::enabled() && rawr_import::universe::delivery::delivers() {
        drop(lane.shutdown());
        return Ok(None);
    }
    let mut adapter = match rawr_watch::Adapter::open_inputs(initial.inputs.clone(), DEBOUNCE) {
        Ok(adapter) => adapter,
        Err(error) => {
            drop(lane.shutdown());
            return Err(watching(error, source).into());
        }
    };
    // Each runner's end wakes the owner, which reaps it.
    #[cfg(unix)]
    lane.wake_on_exit(adapter.waker());

    loop {
        let staged = match adapter.prepare_inputs(initial.inputs.clone()) {
            Ok(staged) => staged,
            Err(error) => {
                drop(lane.shutdown());
                return Err(framework(error, source).into());
            }
        };
        let checkpoint = match adapter.checkpoint() {
            Ok(checkpoint) => checkpoint,
            Err(error) => {
                drop(lane.shutdown());
                return Err(framework(error, source).into());
            }
        };
        let native_baseline = adapter.native_baseline();
        // The runner walks its read set once, after this checkpoint, as it
        // observes its inputs (#1760).
        let observation = initial
            .inputs
            .encode_observation()
            .map_err(|error| watching(error, source.clone()))?;
        match lane.replace_built_started_watched(
            initial.built,
            initial.snapshot,
            &mut adapter,
            &observation,
            checkpoint,
        ) {
            Ok(crate::native::Watched::Installed) => {
                for error in adapter
                    .commit_inputs(staged)
                    .map_err(|error| framework(error, source.clone()))?
                {
                    rawr_import::process::say(format_args!(
                        "{}: file watcher: {error}",
                        color::label(color::Level::Warning)
                    ));
                }
                if let Some(project) = project(target) {
                    let home = rawr_location::env::home_in(&rawr_location::env::cargo_home());
                    crate::installed::grow(&project, &home);
                }
                // The first save starts from the program the runner started
                // with (D1152.1).
                let watched = ran(&lane, initial.base, Arc::new(initial.inputs), &observation);
                return Ok(Some((
                    lane,
                    adapter,
                    initial.manifests,
                    native_baseline,
                    watched,
                )));
            }
            Ok(crate::native::Watched::Obsolete) => {
                warn(adapter.withdraw(staged));
                initial = refresh_initial(
                    &mut lane,
                    target_path,
                    profile,
                    &source,
                    kept.as_deref_mut(),
                )?;
            }
            // An input of the build changed since it was prepared: it is
            // prepared again, whose lookups rebuild what went stale.
            Err(error) if error.read_set_stale() => {
                warn(adapter.withdraw(staged));
                initial = refresh_initial(
                    &mut lane,
                    target_path,
                    profile,
                    &source,
                    kept.as_deref_mut(),
                )?;
            }
            // A save as the program started (D531.9): it starts again from
            // the saved files.
            Err(error) if error.source_changed() => {
                warn(adapter.withdraw(staged));
                prepare_again(error.changed_source().unwrap_or(target_path));
                initial = refresh_initial(
                    &mut lane,
                    target_path,
                    profile,
                    &source,
                    kept.as_deref_mut(),
                )?;
            }
            Err(error) => {
                warn(adapter.withdraw(staged));
                drop(lane.shutdown());
                return Err(framework(error, source).into());
            }
        }
    }
}

/// What a save watches once `lane`'s runner runs `base`, which `inputs`
/// watch and it observes as `observation`: nothing saved when the
/// preparation kept no base or the runner's build has no proof.
fn ran(
    lane: &Lane,
    base: Option<resident::Base>,
    inputs: Arc<rawr_package::reload::source::Inputs>,
    observation: &[u8],
) -> resident::Watched {
    match (base, lane.native_fingerprint()) {
        (Some(base), Ok(proof)) => resident::Watched::ran(proof, base, inputs, observation.into()),
        _ => resident::Watched::default(),
    }
}

fn open_lane(
    target: &rawr_resolve::project::Target,
    lifecycle: rawr_import::process::Lifecycle,
    program: Option<&rawr_import::process::Arguments>,
    profile: &dyn crate::Profile,
    source: &diagnostic::Source,
) -> Result<Lane, diagnostic::Report> {
    let project = project(target).ok_or_else(|| {
        framework(
            "cannot find a Cargo project for this program",
            source.clone(),
        )
    })?;
    Lane::for_program(&project, lifecycle, program.cloned())
        .map(|lane| lane.with_target(build_target(target, profile)))
        .map_err(|error| framework(error, source.clone()))
}

/// The build target a program's runners are generations of: its path and
/// how its profile builds it. A run and a test run of one program, or two
/// of a project's binaries, are different targets.
fn build_target(
    target: &rawr_resolve::project::Target,
    profile: &dyn crate::Profile,
) -> rawr_import::store::Target {
    let mut name = Vec::from(target.source().path().as_os_str().as_encoded_bytes());
    name.push(0);
    name.extend_from_slice(match profile.build() {
        rawr_cli::base::Build::Program => b"program".as_slice(),
        rawr_cli::base::Build::Test => b"test".as_slice(),
    });
    rawr_import::store::Target::named(&name)
}

fn prepare_on_lane(
    lane: &mut Lane,
    target: &rawr_resolve::project::Target,
    origin: Origin,
    profile: &dyn crate::Profile,
    source: &diagnostic::Source,
    mut kept: Option<&mut crate::Kept>,
) -> Result<Initial, Unchecked> {
    // A cache entry that went stale before the runner's build used it
    // prepares again, whose lookups rebuild it (#613).
    let mut restarts = crate::Restarts::default();
    // What Cargo answers a discovery of the saved files, when no owner
    // keeps the answers.
    let mut own_answers = rawr_resolve::project::cargo::Answers::new();
    let Origin {
        mut graph,
        mut prepared,
    } = origin;
    // A runner built before its settlement sent tables to be extracted
    // again (D742, D609.4), by what it serves: the next pass's preparation
    // extracts only those tables, and when its API means the same for the
    // same program, this runner is it, whatever identities changed. It
    // serves the pass right after its own, and no pass after a save.
    let mut settled_runner = None;
    held_pass(target, prepare_again, |target| {
        let settled = settled_runner.take();
        let revision = lane
            .revision()
            .map_err(|error| framework(error, source.clone()))?;
        // A restart's own preparation is used once: one that no longer
        // holds, as its runner binds the files it read, prepares again.
        let prepared = match prepared.take() {
            Some(prepared) => {
                if rawr_cli::cells::verbose() {
                    rawr_import::process::say(format_args!(
                        "rawr-import: a start used the preparation its restart made"
                    ));
                }
                Ok(*prepared)
            }
            None => profile.prepare(
                target,
                graph.take(),
                revision,
                &rawr_import::supervisor::snapshot::attempt::Scope::begin(),
                lane.cargo(),
                kept.as_deref_mut(),
            ),
        };
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(crate::Error::Rawr(error)) => match error.changed_source() {
                Some(changed) => {
                    return Pass::saved(changed, target, answers(&mut kept, &mut own_answers));
                }
                None => return Err(unchecked(crate::Error::Rawr(error), source.clone())),
            },
            Err(error) => return Err(unchecked(error, source.clone())),
        };
        let manifests = prepared.manifests.clone();
        let mut prepared = prepared;
        let settlement = prepared.take_settlement();
        let demand = prepared.demand().to_vec();
        let base = prepared.take_base();
        let (request, snapshot, project, inputs) = prepared.into_parts();
        if rawr_cli::cells::verbose() {
            let api = request.api();
            let hex = api.as_bytes().iter().map(|byte| format!("{byte:02x}"));
            rawr_import::process::say(format_args!(
                "rawr-import: the API means {}",
                hex.collect::<String>()
            ));
        }
        let meaning = request.meaning();
        let kept_runner = settled.and_then(|(kept, built)| (kept == meaning).then_some(built));
        let mut built = match kept_runner {
            Some(built) => {
                if rawr_cli::cells::verbose() {
                    rawr_import::process::say(format_args!(
                        "rawr-import: the tables extracted again give the runner already built"
                    ));
                }
                built
            }
            None => {
                let record = request.kept().ok();
                let generated = match request.generate(rawr_import_generate::generator()) {
                    Ok(generated) => generated,
                    Err(error) if restarts.again(&error) => return Ok(Pass::Stale),
                    Err(error) => return Err(framework(error, source.clone()).into()),
                };
                // The API phase has ended; hand its freed allocator pages back before the build.
                crate::release::freed_memory();
                match lane.build(generated) {
                    Ok(built) => {
                        if let Some(record) = &record {
                            crate::runner_demand::store(&project, record, &demand);
                            if let Some(kept) = kept.as_deref_mut() {
                                kept.run_on(record);
                            }
                        }
                        built
                    }
                    Err(error) if restarts.again(&error) => return Ok(Pass::Stale),
                    Err(error) => {
                        return Err(match settlement.drift_diagnostic() {
                            // A stale build-script run in the shared nightly
                            // directory may be why: it is cleaned, and preparing
                            // again extracts afresh (D742).
                            Err(rerun) if restarts.again(&rerun) => return Ok(Pass::Stale),
                            Err(rerun) => framework(explained(&error, &rerun), source.clone()),
                            Ok(Some(drift)) => framework(explained(&error, &drift), source.clone()),
                            Ok(None) => framework(error, source.clone()),
                        }
                        .into());
                    }
                }
            }
        };
        // Shared bindings are published, or refused, once the project's
        // own build has run their build scripts (D609.4). A table whose
        // build scripts gave the nightly other outputs is extracted again,
        // and the runner built here is kept for a preparation that asks for
        // the same one.
        match settlement.settle() {
            Ok(()) => {}
            Err(error) if restarts.again(&error) => {
                settled_runner = Some((meaning, built));
                return Ok(Pass::Stale);
            }
            Err(error) => return Err(framework(error, source.clone()).into()),
        }
        match built.retain_startup(&snapshot) {
            Ok(()) => Ok(Pass::Held(Initial {
                built,
                snapshot,
                inputs,
                manifests,
                base,
            })),
            // A save while the runner built (D531.9): the build is kept,
            // and the program is prepared again from the saved files.
            Err(rawr_import::node::Error::SourceChanged(changed)) => {
                Pass::saved(&changed, target, answers(&mut kept, &mut own_answers))
            }
            Err(error) if restarts.again(&error) => Ok(Pass::Stale),
            Err(error) => {
                Err(crate::report::failure(Task::Start, error, Some(source.clone())).into())
            }
        }
    })
}

/// What one pass of a start's preparation came to.
enum Pass<T> {
    /// It holds.
    Held(T),
    /// A save landed as it ran (D531.9): `changed` is the file it changed,
    /// and `target` the program as it is saved.
    Saved {
        changed: PathBuf,
        target: rawr_resolve::project::Target,
    },
    /// It runs again from the same files: a cache entry it read went
    /// stale (#613).
    Stale,
}

impl<T> Pass<T> {
    /// A save changed `changed` as the pass of `target` ran: the program
    /// as it is saved, found again with `answers`.
    fn saved(
        changed: &Path,
        target: &rawr_resolve::project::Target,
        answers: &mut rawr_resolve::project::cargo::Answers,
    ) -> Result<Self, Unchecked> {
        Ok(Self::Saved {
            changed: changed.to_path_buf(),
            target: discover(target, answers)?,
        })
    }
}

/// Run a start's passes from `target` to the first that holds. A save as
/// one runs prepares the program again from the saved files (D531.9), from
/// what the passes before it kept, as a reload does; `told` hears which
/// file changed each time, so a writer that keeps rewriting one is seen.
fn held_pass<T>(
    target: &rawr_resolve::project::Target,
    mut told: impl FnMut(&Path),
    mut pass: impl FnMut(&rawr_resolve::project::Target) -> Result<Pass<T>, Unchecked>,
) -> Result<T, Unchecked> {
    let mut saved = None;
    loop {
        match pass(saved.as_ref().unwrap_or(target))? {
            Pass::Held(held) => return Ok(held),
            Pass::Saved { changed, target } => {
                told(&changed);
                saved = Some(target);
            }
            Pass::Stale => {}
        }
    }
}

/// Say that a save changed `changed` as the program started, so it is
/// prepared again (D531.9): on stderr, every time, and to a supervising
/// shell, whose status then says the session prepares.
fn prepare_again(changed: &Path) {
    let reason = format!("`{}` changed as the program started", changed.display());
    rawr_import::process::say(format_args!("rawr: {reason}; preparing it again"));
    rawr_cli::events::preparing(&reason);
    rawr_import::progress::again("loading your program");
}

/// The program as it is on disk now.
fn discover(
    target: &rawr_resolve::project::Target,
    answers: &mut rawr_resolve::project::cargo::Answers,
) -> Result<rawr_resolve::project::Target, diagnostic::Report> {
    rawr_resolve::project::Target::discover(location(target), answers)
        .map_err(|error| rawr_resolve::report::from_project(&error))
}

/// The Cargo answers `kept` holds, or `own` when no owner keeps them.
fn answers<'a>(
    kept: &'a mut Option<&mut crate::Kept>,
    own: &'a mut rawr_resolve::project::cargo::Answers,
) -> &'a mut rawr_resolve::project::cargo::Answers {
    match kept {
        Some(kept) => kept.cargo(),
        None => own,
    }
}

fn refresh_initial(
    lane: &mut Lane,
    target_path: &Path,
    profile: &dyn crate::Profile,
    source: &diagnostic::Source,
    mut kept: Option<&mut crate::Kept>,
) -> Result<Initial, Unchecked> {
    let mut own_answers = rawr_resolve::project::cargo::Answers::new();
    let target =
        rawr_resolve::project::Target::discover(target_path, answers(&mut kept, &mut own_answers))
            .map_err(|error| rawr_resolve::report::from_project(&error))?;
    prepare_on_lane(lane, &target, Origin::default(), profile, source, kept)
}

/// Latest wins: once a newer change is waiting, an older attempt's failure is
/// superseded instead of reported. The newer attempt runs next and reports
/// for itself if the failure persists.
fn settle_failure(
    lane: &mut Lane,
    adapter: &mut rawr_watch::Adapter,
    report: diagnostic::Report,
) -> Result<(), diagnostic::Report> {
    // A newer save reports for itself, and a program that ended as the
    // save ran ends the run at the next reap.
    if adapter.deadline().is_some() || lane.exited() {
        return Ok(());
    }
    retain_report(lane, report)
}

fn retain_report(lane: &mut Lane, report: diagnostic::Report) -> Result<(), diagnostic::Report> {
    rawr_cli::events::failed(&report);
    rawr_import::process::say(format_args!(
        "rawr: the save failed; the last good program keeps running\n{}",
        rawr_cli::diagnostic::render(&report)
    ));
    lane.report(&diagnostic::render(&report))
        .map_err(|error| framework(error, None))
}

/// Wait for the program to end, once saves no longer reload it: the
/// runner's end wakes the adapter, as any file event still does.
fn wait_for_window(
    lane: &mut Lane,
    adapter: &mut rawr_watch::Adapter,
    source: &diagnostic::Source,
) -> Result<(), diagnostic::Report> {
    while !lane
        .reap_if_exited()
        .map_err(|error| framework(error, source.clone()))?
    {
        // A later terminal notice changes nothing: saves already stopped.
        drop(adapter.wait());
    }
    Ok(())
}

/// Say each of the file watcher's `warnings`.
fn warn(warnings: Vec<rawr_watch::Error>) {
    for warning in warnings {
        rawr_import::process::say(format_args!(
            "{}: file watcher: {warning}",
            color::label(color::Level::Warning)
        ));
    }
}

/// A project that builds as Rawr builds it, or the error saying what to
/// change.
pub fn same_build(
    target: &rawr_resolve::project::Target,
    versions: &mut crate::project::Versions,
) -> Result<(), diagnostic::Report> {
    let Some(root) = project(target) else {
        return Ok(());
    };
    crate::project::same_build(&root, versions).map_err(|message| {
        diagnostic::Report::error(diagnostic::code::ENVIRONMENT_PROJECT_BUILD, message).finish()
    })?;
    crate::project::toolchain(&root).map_err(|message| {
        diagnostic::Report::error(diagnostic::code::ENVIRONMENT_PROJECT_BUILD, message).finish()
    })
}

/// The program's package root, where Cargo builds its runner: the crate's
/// root, or a script's directory in rawr's area (D608 point 6), created
/// here on a script's first run. `None` for another single file.
fn project(target: &rawr_resolve::project::Target) -> Option<PathBuf> {
    if let Some(project) = target.project() {
        return Some(project.root().as_path().to_path_buf());
    }
    if !rawr_runtime::frontmatter::is_script(target.source().text()) {
        return None;
    }
    let root = rawr_package::Graph::root_of(target);
    // A failure to create it is the lane's to report.
    let _ = std::fs::create_dir_all(&root);
    Some(root)
}

/// The program's entry source, for a diagnostic with nothing more precise.
pub fn fallback(
    target: &rawr_resolve::project::Target,
) -> Result<diagnostic::Source, diagnostic::Report> {
    diagnostic::Source::new(
        target.source().path().to_string_lossy().into_owned(),
        target.source().text(),
    )
    .map_err(|error| framework(error, None))
}

fn import(error: crate::Error, source: diagnostic::Source) -> diagnostic::Report {
    match error {
        crate::Error::Rawr(error) => crate::report::package(&error, source),
        error => framework(error, source),
    }
}

/// A failed build of rawr's copy of the program, reported at the marked
/// item's declaration when rustc's error is in code rawr generated for it,
/// and else against `source`.
fn copied(
    failure: rawr_import::location::copy::Failure,
    source: diagnostic::Source,
) -> diagnostic::Report {
    let Some(generated) = failure.generated() else {
        return framework(failure, source);
    };
    let report = (|| {
        let marked = diagnostic::Source::new(
            generated.file().to_string_lossy().into_owned(),
            generated.text(),
        )
        .ok()?;
        let (line, column) = generated.place();
        let line = u16::try_from(line).ok()?;
        let start = u16::try_from(column).ok()?;
        let end = u16::try_from(column + generated.width()).ok()?;
        let span = rawr_runtime::Span::new(
            rawr_runtime::Position::new(line, start),
            rawr_runtime::Position::new(line, end),
        );
        let headline = crate::report::Task::Build.headline(Some(marked.identity()));
        diagnostic::Report::error(diagnostic::code::FRAMEWORK_NATIVE, headline)
            .primary(marked, span, None)
            .ok()
            .map(|report| report.note(failure.to_string()))
    })();
    match report {
        Some(report) => report.finish(),
        None => framework(failure, source),
    }
}

/// A failure of the runner's machinery while it builds the program,
/// reported against `source` as rustc reports a failure of its own.
pub fn framework(
    error: impl std::fmt::Display,
    source: impl Into<Option<diagnostic::Source>>,
) -> diagnostic::Report {
    crate::report::failure(crate::report::Task::Build, error, source.into())
}

/// A failed build's error, then a build-script difference that may be why:
/// the build's own error leads, since the difference may have nothing to
/// do with it (#1423).
fn explained(error: &impl std::fmt::Display, cause: &impl std::fmt::Display) -> String {
    format!("{error}\n\nThis may be why: {cause}")
}

/// A failure to watch the program's files for saves, reported against
/// `source` as [`framework`] reports a failure.
fn watching(error: impl std::fmt::Display, source: diagnostic::Source) -> diagnostic::Report {
    crate::report::failure(crate::report::Task::Watch, error, Some(source))
}

#[cfg(test)]
mod tests {
    /// A save onto a program that ended says at once that it starts again,
    /// and the new program's reload connections hear `restarted` first.
    #[test]
    fn a_save_after_the_end_says_restarted_at_once() {
        use std::io::BufRead as _;
        let stream = rawr_cli::events::reload::Stream::open().unwrap();
        super::start_again(Some(&stream));
        let connection = std::os::unix::net::UnixStream::connect(stream.path()).unwrap();
        let mut line = String::new();
        std::io::BufReader::new(connection)
            .read_line(&mut line)
            .unwrap();
        let heard: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(heard["event"], "restarted");
        assert_eq!(heard["reason"], super::SAVED_AFTER_END);
    }

    /// A failed build reports its own error first, and a build-script
    /// difference after it only as a possible cause (#1423).
    #[test]
    fn a_failed_build_leads_with_its_own_error() {
        let shown = super::explained(&"error[E0425]: cannot find value `x`", &"`ring` differs");
        assert_eq!(
            shown,
            "error[E0425]: cannot find value `x`\n\nThis may be why: `ring` differs"
        );
    }

    /// A save as a start prepares the program (D531.9) prepares it once
    /// more, from the saved file, and says which file changed (#2571).
    #[test]
    fn a_save_during_a_start_prepares_once_more_and_says_the_file() {
        let root = std::env::temp_dir().join(format!("rawr-start-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"start-save\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        let main = root.join("src/main.rs");
        std::fs::write(&main, "// rawr\nfn main() {}\n").unwrap();
        let saved = "// rawr\nfn main() { println!(\"saved\"); }\n";
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();

        let mut passes = 0;
        let mut told = Vec::new();
        let held = super::held_pass(
            &target,
            |changed| told.push(changed.to_path_buf()),
            |target| {
                passes += 1;
                let read = std::fs::read_to_string(&main).unwrap();
                // A writer in the tree saves as the first pass runs.
                if passes == 1 {
                    std::fs::write(&main, saved).unwrap();
                }
                if std::fs::read_to_string(&main).unwrap() == read {
                    Ok(super::Pass::Held(read))
                } else {
                    super::Pass::saved(&main, target, &mut answers)
                }
            },
        );
        let held = held.map_err(super::Unchecked::into_report).unwrap();
        assert_eq!(passes, 2, "one save prepares once more");
        assert_eq!(held, saved, "the second pass reads the saved file");
        assert_eq!(told, [main], "the save names the file it changed");
        let _ = std::fs::remove_dir_all(&root);
    }
}
