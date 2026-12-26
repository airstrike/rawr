//! The `rawr-import` command. `rawr` hands it a program with Rust
//! dependencies in `Cargo.toml`, or native modules, after loading the
//! program through its parse cells; rawr-import reads the cells and parses
//! nothing again. `run` builds the program's runner and starts it, or only
//! builds it when Cargo builds for a target this machine can't run, and
//! `check` checks the program against the Rust it imports and runs
//! `cargo check` beside it, and `test` runs its tests in its runner, as
//! `cargo test` runs them.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rawr_cli::color;

use crate::owner;
use crate::plain::Plain;

const HELP: &str = "rawr-import: run rawr programs that use Rust crates\n\n\
`rawr` hands it a program with Rust dependencies in Cargo.toml or a script's\n\
frontmatter, or native modules. The program runs in a binary that links the\n\
rawr crate and the program's own dependencies, built in the project's target\n\
directory beside `cargo build`.\n\n\
Usage:\n  rawr-import [run] [path] [-- args]   Run a program, with its arguments after `--`\n  rawr-import run --web [path] [--port <port>]\n                                       Run it in a browser, on a page served here\n  rawr-import run --web --out <dir> [path]\n                                       Write that page's files to `dir`, serving nothing\n  rawr-import check [path]            Check a program without running it\n  rawr-import test [path] [filter] [-- options]\n                                       Run the program's `#[test]` functions, as `cargo test`\n  rawr-import cache warm               Build what a first run builds for this toolchain\n  rawr-import cache clean              Remove cached builds no project is using\n\n\
Options:\n  -h, --help       Show this help\n  -V, --version    Show the version\n  --color <when>   Coloring: auto, always or never, as cargo's `--color`";

/// Run `rawr-import` with `arguments`, the executable name excluded.
pub fn main(arguments: Vec<OsString>) -> ExitCode {
    if arguments
        .first()
        .is_some_and(|argument| argument == rawr_cli::layer::FLAG)
    {
        print!("{}", crate::MANIFEST);
        return ExitCode::SUCCESS;
    }
    // The process `rawr run` starts for a program on the base language.
    if let Some(code) = rawr_cli::supervise::child() {
        return code;
    }
    // The session listener a shell handed `rawr run`, before any process
    // starts, so none inherits it.
    #[cfg(unix)]
    let handed = rawr_cli::events::session::adopt();
    #[cfg(not(unix))]
    let handed = None;
    // A universe runner, as `?play`'s image builds it (#434).
    if std::env::var_os(rawr_import_vocabulary::universe::VARIABLE)
        .is_some_and(|value| value == "1")
    {
        rawr_import_vocabulary::universe::set();
    }
    // The browser universe's debugger build (D1071).
    if std::env::var_os(rawr_import_vocabulary::universe::DEBUGGER_VARIABLE)
        .is_some_and(|value| value == "1")
    {
        rawr_import_vocabulary::universe::debug();
    }
    // The directory its caller takes the runner from (#1752), a universe's
    // or a project's that `run --web` serves.
    if let Some(directory) = std::env::var_os(rawr_import::universe::delivery::DIRECTORY) {
        rawr_import::universe::delivery::deliver_into(std::path::Path::new(&directory));
    }
    let arguments = match rawr_cli::target_arguments(arguments) {
        Ok(arguments) => arguments,
        Err(message) => {
            eprintln!("{}: {message}", color::label(color::Level::Error));
            return ExitCode::from(2);
        }
    };
    if arguments.first().is_some_and(|command| command == "test") {
        return match rawr_cli::test_arguments(&arguments[1..]) {
            Ok(Some(rawr_cli::TestArguments { path, libtest })) => tests(path.as_ref(), &libtest),
            Ok(None) => {
                println!("{HELP}");
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!(
                    "{}: {message}\n\nFor more information, try `rawr-import --help`.",
                    color::label(color::Level::Error)
                );
                ExitCode::from(2)
            }
        };
    }
    // What follows `--` is the program's.
    let (arguments, program_arguments) = rawr_cli::split_program_arguments(&arguments);
    // `run --web` and the page's options.
    let (web, arguments) = match rawr_cli::web::Options::take(arguments) {
        Ok(taken) => taken,
        Err(message) => {
            eprintln!(
                "{}: {message}\n\nFor more information, try `rawr-import --help`.",
                color::label(color::Level::Error)
            );
            return ExitCode::from(2);
        }
    };
    let words: Vec<_> = arguments
        .iter()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let path = |rest: &[String]| match rest {
        [] => Ok(None),
        [path] if !path.starts_with('-') => Ok(Some(PathBuf::from(path))),
        [option] => Err(format!("unknown argument `{option}`")),
        [_, extra, ..] => Err(format!("unexpected argument `{extra}`")),
    };
    let request = match words.first().map(String::as_str) {
        Some("-h" | "--help" | "help") => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Some("-V" | "--version") => {
            println!("rawr-import {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("cache") => return cache(&words[1..]),
        Some("run") if web.is_some() && !program_arguments.is_empty() => {
            Err("`--web` takes no program arguments: the page runs the program".to_owned())
        }
        Some("run") => path(&words[1..]).map(|path| (false, path)),
        _ if web.is_some() => Err("`--web` requires `run`".to_owned()),
        Some("check") if !program_arguments.is_empty() => {
            Err("`check` takes no program arguments".to_owned())
        }
        Some("check") => path(&words[1..]).map(|path| (true, path)),
        _ => path(&words).map(|path| (false, path)),
    };
    match (request, web) {
        (Ok((_, path)), Some(options)) => crate::web::run(path.as_ref(), &options),
        (Ok((check, path)), None) => program(check, path.as_ref(), &program_arguments, handed),
        (Err(message), _) => {
            eprintln!(
                "{}: {message}\n\nFor more information, try `rawr-import --help`.",
                color::label(color::Level::Error)
            );
            ExitCode::from(2)
        }
    }
}

/// What `rawr cache warm` says when everything was built already.
const WARMED: &str = "rawr: cache already warm for this toolchain, nothing to build";

/// `rawr cache warm`: build what [`warm`] builds. `rawr cache clean`:
/// remove what rawr's home holds per machine and no build is using now
/// (hosts, runtimes, bindings and the nightly check build), as D608.7 lets
/// cleanup do. `cargo clean` removes the rest.
fn cache(words: &[String]) -> ExitCode {
    match words {
        [word] if word == "warm" => return warm(),
        [clean] if clean == "clean" => {}
        [help] if matches!(help.as_str(), "-h" | "--help") => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!(
                "{}: `cache` takes `warm` or `clean`\n\nFor more information, try `rawr-import --help`.",
                color::label(color::Level::Error)
            );
            return ExitCode::from(2);
        }
    }
    let Some(cargo_home) = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo")))
    else {
        eprintln!(
            "{}: rawr's home needs the environment variable `CARGO_HOME` or `HOME`",
            color::label(color::Level::Error)
        );
        return ExitCode::FAILURE;
    };
    rawr_import::host::clean(&cargo_home);
    ExitCode::SUCCESS
}

/// `rawr cache warm`: build what a project's first run here builds once per
/// toolchain, printing what that run prints: the nightly that reads crate
/// APIs here (the pinned one outside a project) with its driver and std
/// table, and rawr's runtime for the compiler this directory builds with.
/// `cargo install` has no step that could do it (#1388).
fn warm() -> ExitCode {
    let directory = match std::env::current_dir() {
        Ok(directory) => directory,
        Err(error) => {
            eprintln!(
                "{}: the current directory can't be read: {error}",
                color::label(color::Level::Error)
            );
            return ExitCode::FAILURE;
        }
    };
    let said = rawr_import::progress::said();
    if let Err(message) = crate::project::toolchain(&directory) {
        eprintln!("{}: {message}", color::label(color::Level::Error));
        return ExitCode::FAILURE;
    }
    if let Err(error) = rawr_import::runner::runtime::warm(&directory) {
        eprintln!("{}: {error}", color::label(color::Level::Error));
        return ExitCode::FAILURE;
    }
    if rawr_import::progress::said() == said {
        eprintln!("{WARMED}");
    }
    ExitCode::SUCCESS
}

/// Run or check the program at `path`, hosting its session on the listener
/// a shell `handed` this run.
fn program(
    check: bool,
    path: Option<&PathBuf>,
    arguments: &[OsString],
    handed: Option<rawr_cli::events::Handed>,
) -> ExitCode {
    // What Cargo answered the load, which the run's owner keeps.
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    // A check shows its steps as a launch does, its load's among them.
    if check {
        let directory = path
            .map(|path| {
                if path.is_file() {
                    path.parent().map_or_else(PathBuf::new, Path::to_path_buf)
                } else {
                    path.clone()
                }
            })
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        rawr_import::progress::begin_check(&directory, "loading the program");
    }
    // A check's through cells that remember each parse, which its rounds
    // load the program again through. A run's owner keeps cells of its
    // own.
    let load = if check {
        rawr_cli::base::load_remembering
    } else {
        rawr_cli::base::load
    };
    let loaded = match load(path, rawr_cli::base::Build::Program, &mut answers) {
        Ok(loaded) => loaded,
        Err(report) => {
            rawr_import::progress::stop();
            return failure(&report);
        }
    };
    rawr_cli::cells::keep("rawr-import", &loaded.cells, &loaded.graph);
    // A program that imports no Rust runs on the base language, unless the
    // caller takes its runner: that runner is rawr and std alone.
    if !loaded.graph.declares_rust_import() && !rawr_import::universe::delivery::delivers() {
        rawr_import::progress::stop();
        return rawr_cli::on_base(loaded, check, arguments, handed);
    }
    let rawr_cli::base::Loaded {
        target,
        graph,
        cells,
        ..
    } = loaded;
    if check {
        crate::plain::offer_cells(cells);
        // rustc checks the crate while Rawr works.
        let cargo = rawr_cli::cargo::begin(&graph);
        let checked = owner::check(&target, Some(graph), &Plain::PROGRAM);
        rawr_import::progress::phase("waiting for cargo check");
        let cargo = cargo.map(rawr_cli::cargo::Pending::finish);
        rawr_import::progress::finish(checked.is_ok());
        if rawr_cli::cells::verbose() {
            eprintln!(
                "rawr-import: check rounds {}, {}",
                crate::plain::rounds(),
                rawr_import::progress::work()
            );
            for (index, round) in rawr_import::progress::rounds().iter().enumerate() {
                eprintln!("rawr-import: round {}: {round}", index + 1);
            }
        }
        let checked = owner::settle_checked(checked, cargo.as_ref(), &target, &Plain::PROGRAM);
        let checked = checked.as_deref().map_err(Option::as_ref);
        return if rawr_cli::cargo::concluded(checked, cargo) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    // rustc checks the crate once the runner is built.
    let cargo = rawr_cli::cargo::defer(&graph);
    let ran = owner::run_program(
        &target,
        Some(graph),
        &Plain::PROGRAM,
        arguments,
        cargo,
        handed,
        answers,
    );
    // What the run's preparation did: a warm start reads, classifies,
    // generates and compiles nothing (#1604).
    if rawr_cli::cells::verbose() {
        eprintln!(
            "rawr-import: run rounds {}, {}, runner builds {}, runner units compiled {}",
            crate::plain::rounds(),
            rawr_import::progress::work(),
            rawr_import::progress::runner_builds(),
            rawr_import::progress::runner_units()
        );
        for (index, round) in rawr_import::progress::rounds().iter().enumerate() {
            eprintln!("rawr-import: round {}: {round}", index + 1);
        }
    }
    ended(ran)
}

/// `rawr test`: the program built as `cargo test` builds it, its tests
/// run in its runner with libtest's `arguments`, as `rawr run` runs its
/// `main` there (#1653). A program that imports no Rust runs them on the
/// base language.
fn tests(path: Option<&PathBuf>, arguments: &[OsString]) -> ExitCode {
    let options = match rawr_cli::harness::Options::parse(arguments) {
        Ok(options) => options,
        Err(message) => {
            eprintln!(
                "{}: {message}\n\nFor more information, try `rawr-import --help`.",
                color::label(color::Level::Error)
            );
            return ExitCode::from(2);
        }
    };
    // What Cargo answered the load, which the run's owner keeps.
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    let loaded = match rawr_cli::base::load(path, rawr_cli::base::Build::Test, &mut answers) {
        Ok(loaded) => loaded,
        Err(report) => return failure(&report),
    };
    rawr_cli::cells::keep("rawr-import", &loaded.cells, &loaded.graph);
    if !loaded.graph.declares_rust_import() {
        return rawr_cli::harness::run(loaded, &options);
    }
    let rawr_cli::base::Loaded { target, graph, .. } = loaded;
    // rustc checks the tests once the runner is built.
    let cargo = rawr_cli::cargo::defer_tests(&graph);
    ended(owner::run_tests(
        &target,
        graph,
        &Plain::TEST,
        arguments,
        cargo,
        answers,
    ))
}

/// The status of a program that ran, or the report of one that didn't.
fn ended(ran: Result<i32, Option<rawr_runtime::diagnostic::Report>>) -> ExitCode {
    match ran {
        // The program printed its own error as it ran; its status stands.
        Ok(code) => ExitCode::from(u8::try_from(code & 0xff).unwrap_or(1)),
        Err(Some(report)) => failure(&report),
        // Cargo's errors said it all.
        Err(None) => ExitCode::FAILURE,
    }
}

fn failure(report: &rawr_runtime::diagnostic::Report) -> ExitCode {
    rawr_cli::diagnostic::emit(report);
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use std::process::ExitCode;

    /// `cache warm` takes no other word, and `cache` names both of its
    /// commands when it gets neither.
    #[test]
    fn cache_takes_warm_or_clean_alone() {
        let words = |words: &[&str]| {
            words
                .iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(super::cache(&words(&["warm", "now"])), ExitCode::from(2));
        assert_eq!(super::cache(&words(&["heat"])), ExitCode::from(2));
        assert!(super::HELP.contains("rawr-import cache warm"));
        assert!(super::WARMED.ends_with("nothing to build"));
    }
}
