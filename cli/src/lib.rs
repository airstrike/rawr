//! The `rawr` command. It runs Rawr programs on the base language. A
//! program an installed extension serves (a `rawr-<name>` binary whose
//! manifest claims it) is loaded here once and handed to that binary, which
//! reads the parse from the program's parse cells instead of parsing it
//! again. Commands `rawr` does not run itself go to the binary that provides
//! them. `rawr` knows extensions only as data.

#![deny(unsafe_code)]
// The proof that the debugger's registration closure is `Send` goes through
// the runtime's types more than 128 levels deep, and since
// nightly-2026-11-26 a proof past the limit warns (rust-lang/rust#159228).
#![recursion_limit = "256"]
// Commands return the public diagnostic Report, which carries the structured
// diagnostics they print. Boxing it would change this crate's public API.
#![allow(clippy::result_large_err)]

pub mod base;
pub mod cargo;
pub mod cells;
pub mod color;
pub mod dap;
pub mod diagnostic;
pub mod env;
pub mod events;
#[cfg(unix)]
pub mod gui;
pub mod harness;
pub mod init;
pub mod layer;
pub mod lsp;
pub mod mcp;
pub mod new;
pub mod supervise;
#[cfg(unix)]
pub mod tui;
pub mod web;

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// Run `rawr` with `arguments`, the executable name excluded.
pub fn main(arguments: Vec<OsString>) -> ExitCode {
    // The process `rawr run` starts for a program on the base language.
    if let Some(code) = supervise::child() {
        return code;
    }
    // Before any process starts, so none inherits it.
    #[cfg(unix)]
    let handed = events::session::adopt();
    #[cfg(not(unix))]
    let handed = None;
    let arguments = match target_arguments(arguments) {
        Ok(arguments) => arguments,
        Err(message) => {
            eprintln!("{}: {message}", color::label(color::Level::Error));
            return ExitCode::from(2);
        }
    };
    match parse(&arguments) {
        Ok(Request::Help) => {
            println!("{}", help(&layer::installed()));
            ExitCode::SUCCESS
        }
        Ok(Request::Version) => {
            println!("rawr {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(Request::Program {
            check,
            path,
            program,
        }) => self::program(check, path.as_ref(), &arguments, &program, handed),
        Ok(Request::Web { path, .. }) => on_web(path.as_ref(), &arguments),
        Ok(Request::Test { path, options }) => test(path.as_ref(), &arguments, &options),
        Ok(Request::Doctor { path }) => doctor(path.as_ref(), &arguments),
        Ok(Request::New(New::Help)) => {
            println!("{}", new_help(&layer::installed()));
            ExitCode::SUCCESS
        }
        Ok(Request::New(New::Create { path, template })) => {
            create(path, template.as_deref(), &arguments)
        }
        Ok(Request::Mcp { path }) => serve(path),
        Ok(Request::Dap { path }) => debug(path),
        Ok(Request::Lsp { path }) => language(path),
        #[cfg(unix)]
        Ok(Request::Tui { path, pid }) => tui::run(path, pid),
        #[cfg(not(unix))]
        Ok(Request::Tui { .. }) => {
            eprintln!(
                "{}: rawr tui runs on Unix only",
                color::label(color::Level::Error)
            );
            ExitCode::FAILURE
        }
        #[cfg(unix)]
        Ok(Request::Gui { path, pid }) => gui::open(path.as_ref(), pid),
        #[cfg(not(unix))]
        Ok(Request::Gui { .. }) => {
            eprintln!(
                "{}: rawr gui runs on Unix",
                color::label(color::Level::Error)
            );
            ExitCode::FAILURE
        }
        Ok(Request::Init {
            claude,
            codex,
            path,
        }) => register(claude, codex, path),
        Ok(Request::Env(request)) => environment(request),
        Ok(Request::Other) => forward(&arguments),
        Err(message) => {
            eprintln!(
                "{}: {message}\n\nFor more information, try `rawr --help`.",
                color::label(color::Level::Error)
            );
            ExitCode::from(2)
        }
    }
}

/// The arguments with `-p <package>` and `--bin <name>` in the places of
/// the paths they select, as `cargo run` selects them, and without the
/// feature flags (`--features`, `--no-default-features` and
/// `--all-features`), which become the selection every Cargo answer of the
/// process is asked with: what every binary that is handed the program
/// reads.
pub fn target_arguments(arguments: Vec<OsString>) -> Result<Vec<OsString>, String> {
    let arguments = color::take(arguments)?;
    let arguments = if arguments
        .first()
        .is_some_and(|command| command == "run" || command == "check" || command == "test")
    {
        let (selection, arguments) = rawr_runtime::features::Selection::take(arguments);
        selection.select();
        arguments
    } else {
        arguments
    };
    binary_arguments(package_arguments(arguments)?)
}

/// `rawr run --bin <name>`, `rawr check --bin <name>` and `rawr test --bin
/// <name>`, as under `cargo run --bin`: the arguments with the crate root
/// of the binary `name` in place of the option and of the directory the
/// arguments name, if any, which is where the package is found from (else
/// the current directory). A file a package lists as a binary runs as that
/// package's binary.
fn binary_arguments(arguments: Vec<OsString>) -> Result<Vec<OsString>, String> {
    if !arguments
        .first()
        .is_some_and(|command| command == "run" || command == "check" || command == "test")
    {
        return Ok(arguments);
    }
    let end = arguments
        .iter()
        .position(|argument| argument == "--")
        .unwrap_or(arguments.len());
    let Some(option) = arguments[..end].iter().position(|argument| {
        argument == "--bin" || argument.to_string_lossy().starts_with("--bin=")
    }) else {
        return Ok(arguments);
    };
    let (name, taken) = match arguments[option].to_string_lossy().strip_prefix("--bin=") {
        Some(name) => (name.to_owned(), 1),
        None => (
            arguments[..end]
                .get(option + 1)
                .map(|name| name.to_string_lossy().into_owned())
                .ok_or("`--bin` needs a binary name")?,
            2,
        ),
    };
    let directory = (1..end).find(|&index| {
        !(option..option + taken).contains(&index) && Path::new(&arguments[index]).is_dir()
    });
    let start = match directory {
        Some(index) => PathBuf::from(&arguments[index]),
        None => std::env::current_dir().map_err(|error| error.to_string())?,
    };
    let binary = rawr_resolve::project::Target::binary(
        &start,
        &name,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .map_err(|error| error.to_string())?;
    Ok(arguments
        .into_iter()
        .enumerate()
        .filter_map(|(index, argument)| {
            if index == option {
                Some(binary.clone().into_os_string())
            } else if (option + 1..option + taken).contains(&index) || Some(index) == directory {
                None
            } else {
                Some(argument)
            }
        })
        .collect())
}

/// `rawr run -p <name>`, `rawr check -p <name>` and `rawr test -p <name>`
/// (or `--package`), as under `cargo run -p`: the arguments with the directory of the
/// workspace's package `name` in place of the option, so every binary that
/// is handed the program reads a path.
fn package_arguments(mut arguments: Vec<OsString>) -> Result<Vec<OsString>, String> {
    if !arguments
        .first()
        .is_some_and(|command| command == "run" || command == "check" || command == "test")
    {
        return Ok(arguments);
    }
    let end = arguments
        .iter()
        .position(|argument| argument == "--")
        .unwrap_or(arguments.len());
    let Some(option) = arguments[..end]
        .iter()
        .position(|argument| argument == "-p" || argument == "--package")
    else {
        return Ok(arguments);
    };
    let name = arguments[..end]
        .get(option + 1)
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or("`-p` needs a package name")?;
    let current = std::env::current_dir().map_err(|error| error.to_string())?;
    let directory = rawr_location::package(&current, &name)
        .ok_or_else(|| format!("no package `{name}` in the workspace here"))?;
    arguments.splice(option..option + 2, [directory.into_os_string()]);
    Ok(arguments)
}

/// What the arguments ask of `rawr` itself.
#[derive(Debug, Eq, PartialEq)]
enum Request {
    Help,
    Version,
    /// `rawr [run] [path] [-- arguments]`, or `rawr check [path]`.
    Program {
        check: bool,
        path: Option<PathBuf>,
        /// What follows `--`, for the program.
        program: Vec<OsString>,
    },
    /// `rawr run --web [path]`: run the program in a browser, on a page
    /// the binary that serves it serves.
    Web {
        path: Option<PathBuf>,
        options: web::Options,
    },
    /// `rawr test [path] [filter] [-- options]`: run the program's tests,
    /// with libtest's filter and options.
    Test {
        path: Option<PathBuf>,
        options: harness::Options,
    },
    Doctor {
        path: Option<PathBuf>,
    },
    /// `rawr new`.
    New(New),
    /// `rawr mcp [path]`: serve agents, with relative paths from `path`.
    Mcp {
        path: Option<PathBuf>,
    },
    /// `rawr dap [path]`: serve an editor's debugger, with relative paths
    /// from `path`.
    Dap {
        path: Option<PathBuf>,
    },
    /// `rawr lsp [path]`: serve an editor's values and rawr's diagnostics
    /// beside rust-analyzer, for the program at `path` and those of the
    /// files the editor opens.
    Lsp {
        path: Option<PathBuf>,
    },
    /// `rawr tui [--pid <pid>] [path]`: the terminal debugger on the
    /// program's run, the one `pid` names or the newest.
    Tui {
        path: Option<PathBuf>,
        pid: Option<u32>,
    },
    /// `rawr gui [--pid <pid>] [path]`: the debugger window on the
    /// program's run, the one `pid` names or the newest.
    Gui {
        path: Option<PathBuf>,
        pid: Option<u32>,
    },
    /// `rawr init [--claude] [--codex] [path]`.
    Init {
        claude: bool,
        codex: bool,
        path: Option<PathBuf>,
    },
    /// `rawr env [path]` and `rawr env local [path]`.
    Env(EnvRequest),
    /// A command another binary may provide.
    Other,
}

/// What `rawr env` asks for.
#[derive(Debug, Eq, PartialEq)]
enum EnvRequest {
    /// Which env the project at the path is in, and why.
    Show(Option<PathBuf>),
    /// A `.renv` at the workspace root of the project at the path.
    Local(Option<PathBuf>),
}

/// What `rawr new` asks for.
#[derive(Debug, Eq, PartialEq)]
enum New {
    Help,
    /// A crate at `path`, plain or from an installed binary's `template`.
    Create {
        path: PathBuf,
        template: Option<String>,
    },
}

fn parse_new(arguments: &[OsString]) -> Result<New, String> {
    let mut path = None;
    let mut template = None;
    let mut arguments = arguments.iter().map(|argument| argument.to_string_lossy());
    while let Some(argument) = arguments.next() {
        match argument.as_ref() {
            "-h" | "--help" => return Ok(New::Help),
            "--template" => match arguments.next() {
                Some(name) if !name.starts_with('-') => template = Some(name.into_owned()),
                _ => return Err("`--template` needs a template name".to_owned()),
            },
            option if option.starts_with('-') => {
                return Err(format!("unknown argument `{option}`"));
            }
            _ if path.is_some() => return Err(format!("unexpected argument `{argument}`")),
            _ => path = Some(PathBuf::from(argument.as_ref())),
        }
    }
    let path = path.ok_or("`rawr new` needs the path of the crate to create")?;
    Ok(New::Create { path, template })
}

/// `rawr test`'s arguments: the program's path, then a test name filter,
/// and libtest's own after `--`, as `cargo test` takes them.
fn parse_test(arguments: &[OsString]) -> Result<Request, String> {
    let Some(TestArguments { path, libtest }) = test_arguments(arguments)? else {
        return Ok(Request::Help);
    };
    let options = harness::Options::parse(&libtest)?;
    Ok(Request::Test { path, options })
}

/// The arguments after `rawr test`, as `cargo test` takes them.
pub struct TestArguments {
    /// The program's path.
    pub path: Option<PathBuf>,
    /// libtest's arguments, as a libtest binary takes them: a test name
    /// filter, then what follows `--`.
    pub libtest: Vec<OsString>,
}

/// Read the arguments after `rawr test`. `None` asks for help.
///
/// # Errors
///
/// An argument `rawr test` does not take.
pub fn test_arguments(arguments: &[OsString]) -> Result<Option<TestArguments>, String> {
    let (ours, mut libtest) = split_program_arguments(arguments);
    let mut path = None;
    let mut filter = None;
    for argument in ours {
        match argument.to_string_lossy().as_ref() {
            "-h" | "--help" => return Ok(None),
            option if option.starts_with('-') => {
                return Err(format!("unknown argument `{option}`"));
            }
            _ if path.is_none() && filter.is_none() && is_path(argument) => {
                path = Some(PathBuf::from(argument));
            }
            other if filter.is_some() => return Err(format!("unexpected argument `{other}`")),
            _ => filter = Some(argument.clone()),
        }
    }
    if let Some(filter) = filter {
        libtest.insert(0, filter);
    }
    Ok(Some(TestArguments { path, libtest }))
}

fn parse_init(arguments: &[OsString]) -> Result<Request, String> {
    let (mut claude, mut codex, mut path) = (false, false, None);
    for argument in arguments {
        match argument.to_string_lossy().as_ref() {
            "--claude" => claude = true,
            "--codex" => codex = true,
            option if option.starts_with('-') => {
                return Err(format!("unknown argument `{option}`"));
            }
            other if path.is_some() => return Err(format!("unexpected argument `{other}`")),
            _ => path = Some(PathBuf::from(argument)),
        }
    }
    Ok(Request::Init {
        claude,
        codex,
        path,
    })
}

/// A shell's path and the pid of the run it names, if it names one.
fn parse_shell(arguments: &[OsString]) -> Result<(Option<PathBuf>, Option<u32>), String> {
    let (mut path, mut pid) = (None, None);
    let mut arguments = arguments.iter();
    while let Some(argument) = arguments.next() {
        match argument.to_string_lossy().as_ref() {
            "--pid" => {
                let Some(value) = arguments.next() else {
                    return Err("`--pid` takes the pid of a run".to_owned());
                };
                let value = value.to_string_lossy();
                pid = Some(
                    value
                        .parse()
                        .map_err(|_| format!("`--pid` takes a pid, not `{value}`"))?,
                );
            }
            option if option.starts_with('-') => {
                return Err(format!("unknown argument `{option}`"));
            }
            other if path.is_some() => return Err(format!("unexpected argument `{other}`")),
            _ => path = Some(PathBuf::from(argument)),
        }
    }
    Ok((path, pid))
}

/// The arguments before the first `--`, and those after it, which belong
/// to the program as `cargo run` gives them.
#[must_use]
pub fn split_program_arguments(arguments: &[OsString]) -> (&[OsString], Vec<OsString>) {
    match arguments.iter().position(|argument| argument == "--") {
        Some(at) => (&arguments[..at], arguments[at + 1..].to_vec()),
        None => (arguments, Vec::new()),
    }
}

fn parse(arguments: &[OsString]) -> Result<Request, String> {
    // `rawr run [path] -- ..` and `rawr [path] -- ..` give the program
    // what follows `--`.
    let runs = match arguments.first() {
        Some(first) => first == "run" || first == "--" || is_path(first),
        None => false,
    };
    if runs {
        let (arguments, program) = split_program_arguments(arguments);
        let (web, arguments) = web::Options::take(arguments)?;
        return match (parse_command(&arguments)?, web) {
            (
                Request::Program {
                    check: false, path, ..
                },
                Some(options),
            ) if program.is_empty() => Ok(Request::Web { path, options }),
            (Request::Program { check: false, .. }, Some(_)) => {
                Err("`--web` takes no program arguments: the page runs the program".to_owned())
            }
            (
                Request::Program {
                    check: false, path, ..
                },
                None,
            ) => Ok(Request::Program {
                check: false,
                path,
                program,
            }),
            (Request::Help, _) => Ok(Request::Help),
            (request, None) => Ok(request),
            (_, Some(_)) => Err("`--web` runs with `rawr run`".to_owned()),
        };
    }
    parse_command(arguments)
}

fn parse_command(arguments: &[OsString]) -> Result<Request, String> {
    let words: Vec<_> = arguments
        .iter()
        .map(|argument| argument.to_string_lossy())
        .collect();
    let path = |rest: &[OsString]| match rest {
        [] => Ok(None),
        [path] if !path.to_string_lossy().starts_with('-') => Ok(Some(PathBuf::from(path))),
        [option] => Err(format!("unknown argument `{}`", option.to_string_lossy())),
        [_, extra, ..] => Err(format!("unexpected argument `{}`", extra.to_string_lossy())),
    };
    let asks_help = arguments[1.min(arguments.len())..]
        .iter()
        .any(|argument| argument == "-h" || argument == "--help");
    match words.first().map(AsRef::as_ref) {
        None => Ok(Request::Program {
            check: false,
            path: None,
            program: Vec::new(),
        }),
        Some("-h" | "--help" | "help") => Ok(Request::Help),
        Some("-V" | "--version") => Ok(Request::Version),
        Some(
            "run" | "check" | "doctor" | "mcp" | "dap" | "lsp" | "tui" | "gui" | "init" | "env",
        ) if asks_help => Ok(Request::Help),
        Some("run") => path(&arguments[1..]).map(|path| Request::Program {
            check: false,
            path,
            program: Vec::new(),
        }),
        // `check` with an option `rawr` does not know is another binary's.
        Some("check")
            if arguments[1..]
                .iter()
                .any(|argument| argument.to_string_lossy().starts_with('-')) =>
        {
            Ok(Request::Other)
        }
        Some("check") => path(&arguments[1..]).map(|path| Request::Program {
            check: true,
            path,
            program: Vec::new(),
        }),
        Some("test") => parse_test(&arguments[1..]),
        Some("doctor") => path(&arguments[1..]).map(|path| Request::Doctor { path }),
        Some("new") => parse_new(&arguments[1..]).map(Request::New),
        Some("mcp") => path(&arguments[1..]).map(|path| Request::Mcp { path }),
        Some("dap") => path(&arguments[1..]).map(|path| Request::Dap { path }),
        Some("lsp") => path(&arguments[1..]).map(|path| Request::Lsp { path }),
        Some("tui") => parse_shell(&arguments[1..]).map(|(path, pid)| Request::Tui { path, pid }),
        Some("gui") => parse_shell(&arguments[1..]).map(|(path, pid)| Request::Gui { path, pid }),
        Some("init") => parse_init(&arguments[1..]),
        Some("env") => match words.get(1).map(AsRef::as_ref) {
            Some("local") => path(&arguments[2..]).map(EnvRequest::Local),
            _ => path(&arguments[1..]).map(EnvRequest::Show),
        }
        .map(Request::Env),
        Some(word) if word.starts_with('-') => Err(format!("unknown argument `{word}`")),
        Some(_) if is_path(&arguments[0]) => path(arguments).map(|path| Request::Program {
            check: false,
            path,
            program: Vec::new(),
        }),
        Some(_) => Ok(Request::Other),
    }
}

/// A first argument that names a program rather than a command.
fn is_path(argument: &OsStr) -> bool {
    // `rawr.toml` and `.rawr` count as paths only so discovery can say how
    // to convert them.
    if argument == "." || argument == ".." || argument == "Cargo.toml" || argument == "rawr.toml" {
        return true;
    }
    let extension = Path::new(argument).extension();
    extension == Some(OsStr::new("rawr"))
        || extension == Some(OsStr::new("rs"))
        || argument
            .to_string_lossy()
            .contains(std::path::MAIN_SEPARATOR)
}

fn help(installed: &[layer::Installed]) -> String {
    let mut help = String::from(
        "rawr: a Rust interpreter for dev builds\n\n\
         `rawr` runs a Cargo crate whose files start with `// rawr`, or one `.rs` file. \
         Installed extensions serve more programs and add commands: `rawr` hands a \
         program to the extension that serves it.\n\n\
         Usage:\n  rawr [run] [path] [-- args]   Run a program, with its arguments after `--`\n  \
         rawr check [path]             Check a program without running it\n  \
         rawr test [path] [filter] [-- options]\n                                \
         Run the program's `#[test]` functions, as `cargo test`\n  \
         rawr run -p <package>         Run a package of this workspace, as `cargo run -p`\n  \
         rawr run --bin <name>         Run a binary of the package, as `cargo run --bin`\n  \
         rawr run --features <list>    Enable features, as `cargo run --features`; also\n                                \
         `--no-default-features` and `--all-features`, for run, check and test\n  \
         rawr run --web [path] [--port <port>]\n                                \
         Run the program in a browser: its crates and runner are built\n                                \
         for wasm32 and its page is served here; a save reloads it\n  \
         rawr new <path>               Create a crate with a marked `src/main.rs`\n  \
         rawr doctor [path]            Report on the environment and the project\n  \
         rawr mcp [path]               Serve coding agents over MCP on stdio\n  \
         rawr dap [path]               Serve an editor's debugger over DAP on stdio\n  \
         rawr lsp [path]               Serve live values and rawr's diagnostics to an editor\n                                \
         over LSP on stdio, beside rust-analyzer\n  \
         rawr tui [path]               Debug the program's run in the terminal, attached to\n                                \
         its run or starting one\n  \
         rawr gui [path]               Open a debugger window on the program's run,\n                                \
         starting one when none is going\n  \
         rawr tui|gui --pid <pid>      Attach to the run of that pid, of several\n  \
         rawr init [--claude] [--codex] [path]\n                                \
         Register `rawr mcp` in the project's agent config\n  \
         rawr env [path]               Say which env the project resolves and builds in, and why\n  \
         rawr env local [path]         Give the project's workspace a local env, a `.renv`\n                                \
         at its root with its own installed set and builds\n",
    );
    for binary in installed {
        help.push_str(&format!(
            "\nFrom {} ({}):\n  programs that use {}\n",
            binary.manifest.name,
            binary.path.display(),
            base::uses(&binary.manifest.claims),
        ));
        let words: Vec<_> = binary
            .manifest
            .commands
            .iter()
            .filter(|command| command.word != "doctor")
            .map(ToString::to_string)
            .collect();
        if !words.is_empty() {
            help.push_str(&format!(
                "  {}\n  Run `rawr <command> --help` for each one.\n",
                words.join("\n  ")
            ));
        }
        if !binary.manifest.templates.is_empty() {
            help.push_str("  `rawr new <path> --template <name>`: see `rawr new --help`\n");
        }
    }
    for known in layer::catalog() {
        if !installed
            .iter()
            .any(|binary| binary.manifest.name == known.manifest.name)
        {
            help.push_str(&format!(
                "\n{} is not installed. Programs that use {} need it. Install it with:\n{}\n",
                known.manifest.name,
                base::uses(&known.manifest.claims),
                layer::install_lines(&known),
            ));
        }
    }
    help.push_str("\nOptions:\n  -h, --help       Show this help\n  -V, --version    Show the version\n  --color <when>   Colour errors: auto, always or never, as cargo's `--color`\n\nRAWR_VERBOSE=1 says how the program was loaded and where it went.");
    help
}

/// Load the program once, then run it here or hand it to the binary that
/// serves it.
fn program(
    check: bool,
    path: Option<&PathBuf>,
    arguments: &[OsString],
    program: &[OsString],
    handed: Option<events::Handed>,
) -> ExitCode {
    let loaded = base::load_own(
        path,
        base::Build::Program,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .and_then(|loaded| served(loaded, arguments, handed.as_ref()))
    .and_then(|served| whole(served, path, base::Build::Program));
    match loaded {
        Ok(Served::Base(loaded)) => on_base(*loaded, check, program, handed),
        Ok(Served::Handed(code)) => code,
        Err(report) => failure(&report),
    }
}

/// `rawr run --web`: load the program once and hand it to the binary that
/// serves it, which builds its runner for a browser and serves its page. A
/// program on the base language goes to the binary that provides `rawr run
/// --web`, which runs it on a runner of rawr and std alone.
fn on_web(path: Option<&PathBuf>, arguments: &[OsString]) -> ExitCode {
    match base::load_own(
        path,
        base::Build::Program,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .and_then(|loaded| served(loaded, arguments, None))
    {
        Ok(Served::Base(_)) => {
            let mut run = Vec::with_capacity(arguments.len() + 1);
            if arguments.first().is_none_or(|word| word != "run") {
                run.push(OsString::from("run"));
            }
            run.extend_from_slice(arguments);
            forward(&run)
        }
        Ok(Served::Handed(code)) => code,
        Err(report) => failure(&report),
    }
}

/// `rawr test`: load the program for its tests once, then run them here
/// or hand it to the binary that serves it.
fn test(path: Option<&PathBuf>, arguments: &[OsString], options: &harness::Options) -> ExitCode {
    match base::load_own(
        path,
        base::Build::Test,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .and_then(|loaded| served(loaded, arguments, None))
    .and_then(|served| whole(served, path, base::Build::Test))
    {
        Ok(Served::Base(loaded)) => harness::run(*loaded, options),
        Ok(Served::Handed(code)) => code,
        Err(report) => failure(&report),
    }
}

/// A program kept here, loaded whole: the crate sources its dependencies
/// run from, which the load that judged who serves it left out, read
/// again only when it has dependencies.
fn whole(
    served: Served,
    path: Option<&PathBuf>,
    build: base::Build,
) -> Result<Served, rawr_runtime::diagnostic::Report> {
    match served {
        Served::Base(loaded) if loaded.graph.declares_rust_import() => base::load(
            path,
            build,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .map(|loaded| Served::Base(Box::new(loaded))),
        served => Ok(served),
    }
}

/// Who serves a loaded program.
enum Served {
    /// The base language, here.
    Base(Box<base::Loaded>),
    /// The installed binary it was handed to, which ended with this status.
    Handed(ExitCode),
}

/// Hand the loaded program, with the same `arguments` and the listener a
/// shell `handed` this run, to the installed binary that serves it, or
/// keep it here on the base language.
fn served(
    loaded: base::Loaded,
    arguments: &[OsString],
    handed: Option<&events::Handed>,
) -> Result<Served, rawr_runtime::diagnostic::Report> {
    let installed = layer::installed();
    let facts = loaded.sheet.facts();
    match layer::claimed(&installed, facts) {
        Err(report) => return Err(report),
        Ok(Some(binary)) => {
            cells::keep("rawr", &loaded.cells, &loaded.graph);
            if cells::verbose() {
                eprintln!("rawr: handing this program to {}", binary.path.display());
            }
            return Ok(Served::Handed(hand_off(&binary.path, arguments, handed)));
        }
        Ok(None) => {}
    }
    cells::tell("rawr", &loaded.cells);
    if let Some(known) = layer::known_claimant(facts) {
        let report = rawr_runtime::diagnostic::Report::error(
            rawr_runtime::diagnostic::code::FRAMEWORK_EXTENSION,
            format!(
                "this program uses {}, which needs {}, and it is not installed",
                known.manifest.claims.reason(facts).unwrap_or_default(),
                known.manifest.name
            ),
        )
        .help(format!(
            "install {}:\n{}",
            known.manifest.name,
            layer::install_lines(&known)
        ))
        .finish();
        return Err(report);
    }
    Ok(Served::Base(Box::new(loaded)))
}

/// Run or check a loaded program on the base language: its top level,
/// then `fn main` if it has one, as in Rust. `cargo check` runs beside it
/// for a Cargo crate. A run goes in a process of its own, which gets
/// `arguments` and restarts when a save changes the program
/// ([`supervise`]), and hosts its session on the listener a shell
/// `handed` it.
pub fn on_base(
    loaded: base::Loaded,
    check: bool,
    arguments: &[OsString],
    handed: Option<events::Handed>,
) -> ExitCode {
    // rustc checks a Cargo crate of marked files while Rawr works.
    let cargo = cargo::begin(&loaded.graph);
    if !check {
        return supervise::run(loaded, arguments, cargo, handed);
    }
    let checked = base::check(loaded);
    if cargo::conclude(checked.as_deref(), cargo) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Run a loaded program once in this process: the process
/// [`supervise::run`] starts.
pub fn run_once(loaded: base::Loaded) -> ExitCode {
    let panic = loaded.graph.entry_package().panic();
    match base::run(loaded) {
        Ok(ended) => {
            if let Some(report) = ended.report() {
                program_stderr(&format!("{report}\n"));
            }
            ExitCode::from(ended.status())
        }
        Err(base::Failed::Compile(report)) => failure(&report),
        Err(base::Failed::Panic(report)) => {
            // What a Cargo-built program prints when it panics, with the
            // note on backtraces unless a thread's panic printed it first.
            program_stderr(&rawr_runtime::diagnostic::hooked(&report, "main"));
            // A profile's `panic = "abort"` aborts the process, as the
            // binary Cargo builds with it does.
            if panic == rawr_resolve::project::cargo::Panic::Abort {
                #[cfg(unix)]
                rawr_runtime::teller::finish();
                std::process::abort();
            }
            // Rust's exit status for a panic.
            ExitCode::from(101)
        }
    }
}

/// Write `text` to stderr as the program's own, which the run's session
/// hears too.
fn program_stderr(text: &str) {
    eprint!("{text}");
    #[cfg(unix)]
    rawr_runtime::teller::tell(rawr_runtime::Output::Stderr, text);
}

/// `rawr new --help`: the usage and the templates installed binaries offer.
fn new_help(installed: &[layer::Installed]) -> String {
    let mut help = String::from(
        "Create a Cargo crate whose `src/main.rs` starts with `// rawr`.\n\n\
         Usage:\n  rawr new <path>                     A program with no dependencies\n  \
         rawr new <path> --template <name>   A template an installed binary offers\n",
    );
    let offered: Vec<_> = installed
        .iter()
        .flat_map(|binary| {
            binary
                .manifest
                .templates
                .iter()
                .map(move |template| format!("  {template:<12} from {}", binary.manifest.name))
        })
        .collect();
    if !offered.is_empty() {
        help.push_str(&format!("\nTemplates:\n{}\n", offered.join("\n")));
    }
    for known in layer::catalog() {
        if known.manifest.templates.is_empty()
            || installed
                .iter()
                .any(|binary| binary.manifest.name == known.manifest.name)
        {
            continue;
        }
        help.push_str(&format!(
            "\n{} offers {}. Install it with:\n{}\n",
            known.manifest.name,
            known
                .manifest
                .templates
                .iter()
                .map(|template| format!("`{template}`"))
                .collect::<Vec<_>>()
                .join(", "),
            layer::install_lines(&known),
        ));
    }
    help
}

/// `rawr new`: a plain crate, or the template's crate written by the
/// installed binary that offers it.
fn create(path: PathBuf, template: Option<&str>, arguments: &[OsString]) -> ExitCode {
    if let Some(refusal) = new::outside_workspace(&path) {
        eprintln!("{}: {refusal}", color::label(color::Level::Error));
        return ExitCode::FAILURE;
    }
    let Some(template) = template else {
        return match new::create(path, new::plain) {
            Ok(created) => {
                println!(
                    "Created a Rawr crate at {root}\n\nNext:\n  cd {root}\n  rawr run",
                    root = created.root().display()
                );
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{}: {error}", color::label(color::Level::Error));
                ExitCode::FAILURE
            }
        };
    };
    let offers =
        |manifest: &layer::Manifest| manifest.templates.iter().any(|name| name == template);
    let installed = layer::installed();
    if let Some(binary) = installed.iter().find(|binary| offers(&binary.manifest)) {
        return hand_off(&binary.path, arguments, None);
    }
    if let Some(known) = layer::catalog()
        .into_iter()
        .find(|known| offers(&known.manifest))
    {
        eprintln!(
            "{}: the `{template}` template comes with {}, which is not installed. Install it with:\n{}", color::label(color::Level::Error),
            known.manifest.name,
            layer::install_lines(&known)
        );
        return ExitCode::FAILURE;
    }
    eprintln!(
        "{}: no installed binary offers a template named `{template}`\n\nFor the templates, try `rawr new --help`.", color::label(color::Level::Error)
    );
    ExitCode::from(2)
}

/// `rawr doctor`: what `rawr` knows, then each installed binary's own report.
fn doctor(path: Option<&PathBuf>, arguments: &[OsString]) -> ExitCode {
    let installed = layer::installed();
    println!("rawr {}", env!("CARGO_PKG_VERSION"));
    if let Ok(executable) = std::env::current_exe() {
        println!("  at {}", executable.display());
    }
    for known in layer::catalog() {
        match installed
            .iter()
            .find(|binary| binary.manifest.name == known.manifest.name)
        {
            Some(binary) => println!("{}: {}", known.manifest.name, binary.path.display()),
            None => println!(
                "{}: not installed; programs using {} need it. Install it with:\n{}",
                known.manifest.name,
                base::uses(&known.manifest.claims),
                layer::install_lines(&known)
            ),
        }
    }
    match base::discover(path, &mut rawr_resolve::project::cargo::Answers::new()) {
        Ok(target) => println!("program: {}", target.source().path().display()),
        Err(report) => {
            println!("program: none found");
            if path.is_some() {
                return failure(&report);
            }
        }
    }
    let mut code = ExitCode::SUCCESS;
    for binary in installed
        .iter()
        .filter(|binary| binary.manifest.provides_word("doctor"))
    {
        println!();
        match Command::new(&binary.path).args(arguments).status() {
            Ok(status) if status.success() => {}
            Ok(_) => code = ExitCode::FAILURE,
            Err(error) => {
                eprintln!(
                    "{}: cannot run {}: {error}",
                    color::label(color::Level::Error),
                    binary.path.display()
                );
                code = ExitCode::FAILURE;
            }
        }
    }
    code
}

/// A command `rawr` does not run itself: the installed binary providing it
/// runs it.
fn forward(arguments: &[OsString]) -> ExitCode {
    if let Some(binary) = layer::installed()
        .into_iter()
        .find(|binary| binary.manifest.provides(arguments))
    {
        return hand_off(&binary.path, arguments, None);
    }
    for known in layer::catalog() {
        if let Some(command) = known.manifest.provided(arguments) {
            eprintln!(
                "{}: `{command}` comes with {}, which is not installed. Install it with:\n{}",
                color::label(color::Level::Error),
                known.manifest.name,
                layer::install_lines(&known)
            );
            return ExitCode::FAILURE;
        }
    }
    let command = arguments
        .first()
        .map(|word| word.to_string_lossy().into_owned())
        .unwrap_or_default();
    eprintln!(
        "{}: unknown command `{command}`\n\nFor more information, try `rawr --help`.",
        color::label(color::Level::Error)
    );
    ExitCode::from(2)
}

/// Run `binary` with the same arguments and feature flags in place of this
/// process, keeping the listener a shell `handed` this run.
fn hand_off(binary: &Path, arguments: &[OsString], handed: Option<&events::Handed>) -> ExitCode {
    let mut command = Command::new(binary);
    command.args(arguments);
    rawr_runtime::features::Selection::selected().hand(&mut command);
    color::hand(&mut command);
    #[cfg(not(unix))]
    let _ = handed;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        // The binary hosts the run's session in this one's place.
        events::session::pass_on(&mut command, handed);
        let error = command.exec();
        eprintln!(
            "{}: cannot run {}: {error}",
            color::label(color::Level::Error),
            binary.display()
        );
        ExitCode::FAILURE
    }
    #[cfg(not(unix))]
    match command.status() {
        Ok(status) => ExitCode::from(status.code().map_or(1, |code| code as u8)),
        Err(error) => {
            eprintln!(
                "{}: cannot run {}: {error}",
                color::label(color::Level::Error),
                binary.display()
            );
            ExitCode::FAILURE
        }
    }
}

fn failure(report: &rawr_runtime::diagnostic::Report) -> ExitCode {
    diagnostic::emit(report);
    ExitCode::FAILURE
}

/// `rawr mcp [path]`.
fn serve(path: Option<PathBuf>) -> ExitCode {
    let root = match path.map_or_else(std::env::current_dir, Ok) {
        Ok(root) => std::fs::canonicalize(&root).unwrap_or(root),
        Err(error) => {
            eprintln!("{}: rawr mcp: {error}", color::label(color::Level::Error));
            return ExitCode::FAILURE;
        }
    };
    match mcp::serve(root) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}: rawr mcp: {error}", color::label(color::Level::Error));
            ExitCode::FAILURE
        }
    }
}

/// `rawr dap [path]`.
fn debug(path: Option<PathBuf>) -> ExitCode {
    let root = match path.map_or_else(std::env::current_dir, Ok) {
        Ok(root) => std::fs::canonicalize(&root).unwrap_or(root),
        Err(error) => {
            eprintln!("{}: rawr dap: {error}", color::label(color::Level::Error));
            return ExitCode::FAILURE;
        }
    };
    match dap::serve(root) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}: rawr dap: {error}", color::label(color::Level::Error));
            ExitCode::FAILURE
        }
    }
}

/// `rawr lsp [path]`.
fn language(path: Option<PathBuf>) -> ExitCode {
    let given = path.map(|path| std::fs::canonicalize(&path).unwrap_or(path));
    match lsp::serve(given) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}: rawr lsp: {error}", color::label(color::Level::Error));
            ExitCode::FAILURE
        }
    }
}

/// `rawr env`: say which env the project is in, or give its workspace a
/// `.renv`.
fn environment(request: EnvRequest) -> ExitCode {
    let said = match request {
        EnvRequest::Show(path) => {
            env::Project::find(path.as_deref()).map(|project| project.describe().to_string())
        }
        EnvRequest::Local(path) => env::Project::find(path.as_deref())
            .and_then(env::Project::make_local)
            .map(|made| made.to_string()),
    };
    match said {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}: rawr env: {error}", color::label(color::Level::Error));
            ExitCode::FAILURE
        }
    }
}

/// `rawr init`: register `rawr mcp` for the agents asked for, else for
/// those the project's directories name.
fn register(claude: bool, codex: bool, path: Option<PathBuf>) -> ExitCode {
    let root = path.unwrap_or_else(|| PathBuf::from("."));
    let (claude, codex) = if claude || codex {
        (claude, codex)
    } else {
        init::detect(&root)
    };
    if !claude && !codex {
        eprintln!(
            "{}: {} has no `.claude` or `.codex` directory; pass `--claude`, `--codex` or both",
            color::label(color::Level::Error),
            root.display()
        );
        return ExitCode::from(2);
    }
    let entry = match init::Entry::current(&root) {
        Ok(entry) => entry,
        Err(error) => {
            eprintln!(
                "{}: rawr init: {}: {error}",
                color::label(color::Level::Error),
                root.display()
            );
            return ExitCode::FAILURE;
        }
    };
    let mut agents = Vec::new();
    for (asked, write, agent) in [
        (
            claude,
            init::claude as fn(&init::Entry) -> Result<init::Written, init::Error>,
            "Claude Code",
        ),
        (codex, init::codex, "Codex"),
    ] {
        if !asked {
            continue;
        }
        match write(&entry) {
            Ok(written) => {
                println!("{written}");
                agents.push(agent);
            }
            Err(error) => {
                eprintln!("{}: rawr init: {error}", color::label(color::Level::Error));
                return ExitCode::FAILURE;
            }
        }
    }
    println!(
        "It runs {} mcp in {}. Restart {} to pick up rawr's tools.",
        entry.command.display(),
        entry.root.display(),
        agents.join(" and ")
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::{parse, Request};
    use std::ffi::OsString;
    use std::path::PathBuf;

    fn request(words: &[&str]) -> Result<Request, String> {
        parse(&words.iter().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn env_and_env_local_take_a_path() {
        use super::EnvRequest;
        assert_eq!(request(&["env"]), Ok(Request::Env(EnvRequest::Show(None))));
        assert_eq!(
            request(&["env", "local", "app"]),
            Ok(Request::Env(EnvRequest::Local(Some(PathBuf::from("app")))))
        );
        assert_eq!(
            request(&["env", "app"]),
            Ok(Request::Env(EnvRequest::Show(Some(PathBuf::from("app")))))
        );
        assert_eq!(request(&["env", "--help"]), Ok(Request::Help));
    }

    #[test]
    fn rawr_runs_and_checks_programs_and_leaves_other_commands_to_others() {
        let program = |check, path: Option<&str>| {
            Ok(Request::Program {
                check,
                path: path.map(PathBuf::from),
                program: Vec::new(),
            })
        };
        let with = |path: Option<&str>, arguments: &[&str]| {
            Ok(Request::Program {
                check: false,
                path: path.map(PathBuf::from),
                program: arguments.iter().map(OsString::from).collect(),
            })
        };
        assert_eq!(request(&[]), program(false, None));
        assert_eq!(
            request(&["run", "app", "--", "a", "--help", "--"]),
            with(Some("app"), &["a", "--help", "--"])
        );
        assert_eq!(request(&["run", "--", "a"]), with(None, &["a"]));
        assert_eq!(request(&["--", "-n"]), with(None, &["-n"]));
        assert_eq!(
            request(&["tool.rs", "--", "x"]),
            with(Some("tool.rs"), &["x"])
        );
        assert_eq!(request(&["check", ".", "--", "x"]), Ok(Request::Other));
        assert_eq!(request(&["run"]), program(false, None));
        assert_eq!(request(&["run", "app"]), program(false, Some("app")));
        assert_eq!(request(&["cart.rs"]), program(false, Some("cart.rs")));
        assert_eq!(request(&["Cargo.toml"]), program(false, Some("Cargo.toml")));
        assert_eq!(request(&["cart.rawr"]), program(false, Some("cart.rawr")));
        assert_eq!(request(&["check", "."]), program(true, Some(".")));
        assert_eq!(request(&["check", "--verbose"]), Ok(Request::Other));
        assert_eq!(request(&["preview", "x"]), Ok(Request::Other));
        assert_eq!(
            request(&["new", "hello"]),
            Ok(Request::New(super::New::Create {
                path: PathBuf::from("hello"),
                template: None,
            }))
        );
        assert_eq!(
            request(&["new", "--template", "shapes", "hello"]),
            Ok(Request::New(super::New::Create {
                path: PathBuf::from("hello"),
                template: Some("shapes".to_owned()),
            }))
        );
        assert_eq!(
            request(&["new", "hello", "--help"]),
            Ok(Request::New(super::New::Help))
        );
        assert!(request(&["new"]).is_err());
        assert!(request(&["new", "hello", "--template"]).is_err());
        assert_eq!(request(&["run", "--help"]), Ok(Request::Help));
        assert_eq!(
            request(&["tui"]),
            Ok(Request::Tui {
                path: None,
                pid: None
            })
        );
        assert_eq!(
            request(&["tui", "app"]),
            Ok(Request::Tui {
                path: Some(PathBuf::from("app")),
                pid: None
            })
        );
        assert_eq!(
            request(&["gui", "--pid", "42", "app"]),
            Ok(Request::Gui {
                path: Some(PathBuf::from("app")),
                pid: Some(42)
            })
        );
        assert!(request(&["tui", "--pid"]).is_err());
        assert!(request(&["tui", "--pid", "x"]).is_err());
        assert_eq!(request(&["tui", "--help"]), Ok(Request::Help));
        assert_eq!(request(&["--version"]), Ok(Request::Version));
        assert!(request(&["run", "a", "b"]).is_err());
        assert!(request(&["--bogus"]).is_err());
    }

    /// `rawr run --web` takes the program's path and the page's options,
    /// and no program arguments.
    #[test]
    fn rawr_run_web_takes_a_path_and_the_pages_options() {
        assert_eq!(
            request(&["run", "--web", "app", "--port", "8001"]),
            Ok(Request::Web {
                path: Some(PathBuf::from("app")),
                options: crate::web::Options {
                    out: None,
                    port: Some(8001),
                },
            })
        );
        assert_eq!(
            request(&["run", "--web"]),
            Ok(Request::Web {
                path: None,
                options: crate::web::Options::default(),
            })
        );
        assert_eq!(request(&["run", "--web", "--help"]), Ok(Request::Help));
        assert!(request(&["run", "--web", "--", "a"]).is_err());
        assert!(request(&["run", "--port", "8001"]).is_err());
    }

    #[test]
    fn rawr_test_takes_a_path_a_filter_and_libtests_options() {
        let test = |path: Option<&str>, libtest: &[&str]| {
            let libtest: Vec<_> = libtest.iter().map(OsString::from).collect();
            Ok(Request::Test {
                path: path.map(PathBuf::from),
                options: crate::harness::Options::parse(&libtest).unwrap(),
            })
        };
        assert_eq!(request(&["test"]), test(None, &[]));
        assert_eq!(request(&["test", "app.rs"]), test(Some("app.rs"), &[]));
        assert_eq!(request(&["test", "adds"]), test(None, &["adds"]));
        assert_eq!(
            request(&["test", ".", "adds", "--", "--exact", "--skip", "x"]),
            test(Some("."), &["adds", "--exact", "--skip", "x"])
        );
        assert_eq!(request(&["test", "--help"]), Ok(Request::Help));
        assert!(request(&["test", "a", "b"]).is_err());
        assert!(request(&["test", "--", "--bogus"]).is_err());
        assert_ne!(test(None, &["adds"]), test(None, &[]));
    }
}
