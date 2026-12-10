//! `rawr run` of a program on the base language (D500.1). The program runs
//! in a process of its own, which `rawr` starts again as itself. That
//! process sees the arguments after `--` as `std::env::args()`, the first
//! one being the program's name as `cargo run` gives it, and it inherits
//! stdin, stdout and stderr. `rawr` watches the program's files meanwhile:
//! a save that still compiles restarts a program that is running, and
//! runs again one that failed when stdin is a terminal. A program that
//! exits with status 0 ends the command, and so does any end without a
//! terminal: the command ends with the program's exit status (#1800).

use std::ffi::{OsStr, OsString};
use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus};
use std::time::{Duration, Instant};

use crate::base;
use crate::color;

/// The variable that tells a `rawr` process to run the program at its path
/// once, as the process [`run`] starts.
const PROGRAM: &str = "RAWR_RUN_PROGRAM";

const DEBOUNCE: Duration = Duration::from_millis(30);

/// In the process [`run`] starts: run the program once and give its exit
/// status. `None` in any other process.
#[must_use]
pub fn child() -> Option<ExitCode> {
    let path = PathBuf::from(std::env::var_os(PROGRAM)?);
    // What the program prints reaches the run's session too (#2288).
    #[cfg(unix)]
    rawr_runtime::teller::open(rawr_runtime::teller::Streams::Both);
    let code = match base::load(
        Some(&path),
        base::Build::Program,
        &mut rawr_resolve::project::cargo::Answers::new(),
    ) {
        Ok(loaded) => crate::run_once(loaded),
        Err(report) => crate::failure(&report),
    };
    #[cfg(unix)]
    rawr_runtime::teller::finish();
    Some(code)
}

/// The name a program sees as its first argument: the path of the binary
/// `cargo run` builds, `<target>/debug/<name>` in the crate's Cargo target
/// directory (the workspace's, for a member), or the
/// file's path without `.rs` for a single file.
#[must_use]
pub fn program_name(target: &rawr_resolve::project::Target) -> OsString {
    let Some(project) = target.project() else {
        return target.source().path().with_extension("").into_os_string();
    };
    let root = project.root().as_path();
    // The binary that runs: the program's own, or the one that runs its
    // library, as Cargo names it.
    let binary = project.package().and_then(|package| {
        package
            .target_at(project.source().path())
            .filter(|target| target.kind() == rawr_resolve::project::cargo::Kind::Binary)
            .or_else(|| package.run_binary())
            .map(|binary| binary.name().to_owned())
    });
    let name = binary
        .or_else(|| package_name(&root.join("Cargo.toml")))
        .unwrap_or_else(|| {
            root.file_name().map_or_else(
                || "main".to_owned(),
                |name| name.to_string_lossy().into_owned(),
            )
        });
    crate::cells::target_directory(root)
        .join("debug")
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
        .into_os_string()
}

/// The name of the default binary, `src/main.rs`, without Cargo: its
/// package's name.
fn package_name(manifest: &Path) -> Option<String> {
    let text = std::fs::read_to_string(manifest).ok()?;
    let document = text.parse::<toml_edit::DocumentMut>().ok()?;
    document
        .get("package")?
        .get("name")?
        .as_str()
        .map(str::to_owned)
}

/// The contents of the files `graph` loaded: the program's sources, its
/// native modules and its manifests. A save changes them; a build that
/// touches a file without changing it doesn't.
#[must_use]
pub fn contents(graph: &rawr_package::Graph) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let source = rawr_package::reload::source::Graph::from_package(graph);
    rawr_package::reload::source::Inputs::from_graph(&source)
        .paths()
        .iter()
        .map(|path| (path.clone(), std::fs::read(path).ok()))
        .collect()
}

/// Where the program is, for the process that runs it: the crate's root,
/// or the single file.
fn location(target: &rawr_resolve::project::Target) -> PathBuf {
    target.project().map_or_else(
        || target.source().path().to_path_buf(),
        |project| project.location().to_path_buf(),
    )
}

/// Whether a program that panicked or exited with an error runs again on a
/// save: when someone at a terminal can give it input again, or a `rawr
/// mcp` supervises the run. A program that exits with status 0 ends the
/// run either way (#1800).
#[must_use]
pub fn interactive() -> bool {
    std::io::stdin().is_terminal() || crate::events::supervised()
}

/// The exit status a command gives for a program's `status`.
#[must_use]
pub fn exit_code(status: ExitStatus) -> ExitCode {
    if let Some(code) = status.code() {
        return ExitCode::from(u8::try_from(code & 0xff).unwrap_or(1));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        if let Some(signal) = status.signal() {
            return ExitCode::from(u8::try_from(128 + signal).unwrap_or(1));
        }
    }
    ExitCode::FAILURE
}

/// Run the loaded program in its own process with `arguments`, restart it
/// on each save that compiles, and run it again after it fails when
/// [`interactive`]. `cargo`'s errors are printed when the program first
/// ends.
#[must_use]
pub fn run(
    loaded: base::Loaded,
    arguments: &[OsString],
    mut cargo: Option<crate::cargo::Pending>,
    handed: Option<crate::events::Handed>,
) -> ExitCode {
    let location = location(&loaded.target);
    let name = program_name(&loaded.target);
    // What Cargo answers each save's load, for as long as the run lasts.
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    let mut watcher = Watcher::open(&loaded.graph);
    let mut started_from = contents(&loaded.graph);
    // Shells attach to the run here (D1053.2).
    #[cfg(unix)]
    let _session =
        crate::events::session::open(&crate::events::session::root(&loaded.target), handed);
    #[cfg(not(unix))]
    let _ = handed;
    drop(loaded);
    // The program shares this process's group, which the watch ends when
    // this process's parent dies.
    crate::events::watch_parent(|| {});
    let mut child = match start(&location, &name, arguments) {
        Ok(child) => Some(child),
        Err(error) => {
            eprintln!(
                "{}: cannot start the program: {error}",
                color::label(color::Level::Error)
            );
            return ExitCode::FAILURE;
        }
    };
    if let (Some(watching), Some(running)) = (&watcher, &child) {
        watching.wake_on_exit(running);
    }
    crate::events::running();
    let interactive = interactive();
    loop {
        if let Some(running) = child.as_mut() {
            match running.try_wait() {
                Ok(Some(status)) => {
                    child = None;
                    crate::events::exited(status);
                    crate::cargo::after_run(cargo.take().map(crate::cargo::Pending::finish));
                    if !interactive || watcher.is_none() || status.success() {
                        return exit_code(status);
                    }
                    eprintln!("rawr: program exited, waiting for changes");
                }
                Ok(None) => {}
                Err(error) => {
                    eprintln!(
                        "{}: cannot wait for the program: {error}",
                        color::label(color::Level::Error)
                    );
                    return ExitCode::FAILURE;
                }
            }
        }
        let Some(watching) = watcher.as_mut() else {
            // Nothing to watch: the run ends with the program, which the
            // next turn reaps.
            let Some(running) = child.as_mut() else {
                return ExitCode::SUCCESS;
            };
            drop(running.wait());
            continue;
        };
        if !watching.changed() {
            continue;
        }
        // A save: load the program again, and keep the one running unless
        // the new one compiles.
        let loaded = match base::load(Some(&location), base::Build::Program, &mut answers) {
            Ok(loaded) => loaded,
            Err(report) => {
                eprint!("{}", crate::diagnostic::render(&report));
                crate::events::failed(&report);
                continue;
            }
        };
        let now = contents(&loaded.graph);
        if now == started_from {
            continue;
        }
        // Each change is acted on, or reported, once.
        started_from = now;
        if let Some(next) = Watcher::open(&loaded.graph) {
            // The program that runs on wakes the new watcher when it ends.
            if let Some(running) = &child {
                next.wake_on_exit(running);
            }
            watcher = Some(next);
        }
        if let Ok(Some(binary)) =
            crate::layer::claimed(&crate::layer::installed(), loaded.sheet.facts())
        {
            eprintln!(
                "rawr: {} now handles this program, restart `rawr run` to use it",
                binary.manifest.name
            );
            continue;
        }
        if let Err(report) = base::check(loaded) {
            eprint!("{}", crate::diagnostic::render(&report));
            crate::events::failed(&report);
            continue;
        }
        if let Some(mut running) = child.take() {
            eprintln!("rawr: restarting: the source changed");
            crate::events::restarting("the source changed");
            let _ = running.kill();
            let _ = running.wait();
        }
        child = match start(&location, &name, arguments) {
            Ok(child) => Some(child),
            Err(error) => {
                eprintln!(
                    "{}: cannot start the program: {error}",
                    color::label(color::Level::Error)
                );
                return ExitCode::FAILURE;
            }
        };
        if let (Some(watching), Some(running)) = (&watcher, &child) {
            watching.wake_on_exit(running);
        }
        crate::events::running();
    }
}

/// This executable again, running the program at `location` once, with
/// `name` and `arguments` as its arguments.
fn start(location: &Path, name: &OsStr, arguments: &[OsString]) -> std::io::Result<Child> {
    let mut command = Command::new(std::env::current_exe()?);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.arg0(name);
    }
    #[cfg(not(unix))]
    let _ = name;
    rawr_runtime::features::Selection::selected().hand(&mut command);
    crate::color::hand(&mut command);
    #[cfg(unix)]
    crate::events::session::prepare(&mut command);
    command
        .args(arguments)
        .env(PROGRAM, location)
        .env_remove(crate::events::EVENTS);
    #[cfg(unix)]
    if crate::events::session::takes_stderr() {
        let mut child = command.stderr(std::process::Stdio::piped()).spawn()?;
        if let Some(pipe) = child.stderr.take() {
            let _ = std::thread::Builder::new()
                .name("rawr-program-stderr".into())
                .spawn(move || copy_stderr(pipe));
        }
        return Ok(child);
    }
    command.spawn()
}

/// Copy the program's stderr from `pipe` to the session, which takes it in
/// place of this process's stderr (#2367); what it doesn't take goes to
/// this process's stderr.
#[cfg(unix)]
fn copy_stderr(mut pipe: impl std::io::Read) {
    use std::io::Write as _;
    let mut buffer = [0_u8; 8192];
    while let Ok(read) = pipe.read(&mut buffer) {
        if read == 0 {
            return;
        }
        if !crate::events::session::output(rawr_runtime::Output::Stderr, &buffer[..read]) {
            let _ = std::io::stderr().lock().write_all(&buffer[..read]);
        }
    }
}

/// The program's files, watched for saves.
pub struct Watcher(rawr_watch::Adapter);

impl Watcher {
    /// A watcher over `graph`'s files, or `None` when the platform's
    /// watcher can't start: the program then runs once.
    #[must_use]
    pub fn open(graph: &rawr_package::Graph) -> Option<Self> {
        let source = rawr_package::reload::source::Graph::from_package(graph);
        rawr_watch::Adapter::open(&source, DEBOUNCE)
            .map(Self)
            .map_err(|error| {
                eprintln!(
                    "{}: couldn't watch for changes: {error}",
                    crate::color::label(crate::color::Level::Warning)
                );
            })
            .ok()
    }

    /// Wait for a save, past its debounce.
    pub fn wait(&mut self) {
        while !self.changed() {}
    }

    /// Wait for the next wake, and say whether it brought a save past its
    /// debounce. The program's end wakes it too, and brings none.
    fn changed(&mut self) -> bool {
        // A watcher that failed reports no more saves; the program runs on.
        drop(self.0.wait());
        self.0.start(Instant::now()).is_some()
    }

    /// Wake this watcher's owner when `child` ends.
    fn wake_on_exit(&self, child: &Child) {
        #[cfg(unix)]
        self.0.waker().wake_on_exit(child.id());
        #[cfg(not(unix))]
        let _ = child;
    }
}
