//! `cargo check` beside Rawr, for a Cargo crate of marked `.rs` files.
//!
//! Rawr runs a subset of Rust and accepts some programs rustc rejects.
//! rustc stays the authority: `rawr check` runs `cargo check` too and
//! reports its errors after Rawr's, and `rawr run` keeps a `cargo check`
//! going in the background (see [`Background`]) without holding up a
//! reload. Cargo runs with the crate's own manifest, in a check generation
//! of its env that every project there shares, with a target directory of
//! its own under the project's Rawr directory (D1160, see
//! [`rawr_location::env::check`]). A local env that Cargo's settings place
//! checks where Cargo is told. A script is checked as a package rawr writes
//! from its frontmatter (see [`rawr::package::ScriptCheck`]).
//!
//! The command is `$CARGO` when set (Cargo sets it for `cargo rawr`), else
//! `cargo` on `PATH`. Without it Rawr says so once and goes on.
//!
//! When rawr's stderr takes colour ([`crate::color::stderr`]), cargo is
//! asked for rustc's coloured rendering (`json-diagnostic-rendered-ansi`),
//! so its errors print as `cargo check` prints them in a terminal.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{mpsc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use rawr_location::env::check;
use rawr_runtime::diagnostic::Color;

use crate::color;

/// How long `rawr run` waits after a save before it starts `cargo check`.
/// Another save in that time restarts the wait.
pub const DEBOUNCE: Duration = Duration::from_millis(300);

const POLL: Duration = Duration::from_millis(25);

/// The `Cargo.toml` of the crate `graph` loaded, when it is a Cargo crate
/// of marked `.rs` files, or a script's own file: its manifest is its
/// frontmatter, and each check reads it again (see
/// [`rawr::package::ScriptCheck`]).
#[must_use]
pub fn manifest(graph: &rawr::package::Graph) -> Option<PathBuf> {
    let package = graph.entry_package();
    if package.is_script() {
        return Some(graph.entry_source().path().to_path_buf());
    }
    let manifest = package.root().join("Cargo.toml");
    manifest.is_file().then_some(manifest)
}

/// The cargo command Rawr runs.
#[must_use]
pub fn program() -> OsString {
    std::env::var_os("CARGO")
        .filter(|cargo| !cargo.is_empty())
        .unwrap_or_else(|| "cargo".into())
}

/// What one `cargo check` said.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Outcome {
    /// Each error rustc reported, rendered as rustc renders it: in its
    /// colours when cargo was asked for them.
    pub errors: Vec<String>,
    /// How many warnings rustc reported.
    pub warnings: usize,
    /// Cargo's own failure, when it failed without a rustc error (a bad
    /// manifest or a dependency it cannot fetch).
    pub failure: Option<String>,
    /// Each error and warning as data (see [`crate::diagnostic`]).
    pub diagnostics: Vec<serde_json::Value>,
}

impl Outcome {
    /// Whether cargo found nothing wrong.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.errors.is_empty() && self.failure.is_none()
    }

    /// One line saying what cargo found.
    #[must_use]
    pub fn heading(&self) -> String {
        match self.errors.len() {
            0 if self.failure.is_some() => "cargo check failed".to_owned(),
            0 => "cargo check passed".to_owned(),
            1 => "cargo check found 1 error".to_owned(),
            count => format!("cargo check found {count} errors"),
        }
    }

    /// The errors as rustc rendered them, or cargo's own failure, in
    /// rustc's colours when `color` colours and plain otherwise.
    #[must_use]
    pub fn details(&self, color: Color) -> String {
        let painted = |text: &str| match color {
            Color::Always => text.trim_end().to_owned(),
            Color::Never => anstream::adapter::strip_str(text)
                .to_string()
                .trim_end()
                .to_owned(),
        };
        if self.errors.is_empty() {
            return self.failure.as_deref().map(painted).unwrap_or_default();
        }
        let errors = self.errors.iter().map(|error| painted(error));
        errors.collect::<Vec<_>>().join("\n\n")
    }

    /// The heading and the details: plain for a log or an agent, and in
    /// cargo's colours for a terminal that takes them.
    #[must_use]
    pub fn render(&self, color: Color) -> String {
        let heading = self.painted(color);
        let details = self.details(color);
        if details.is_empty() {
            format!("{heading}\n")
        } else {
            format!("{heading}:\n\n{details}\n")
        }
    }

    /// The heading with `cargo check` as cargo colours a status: green
    /// when it passed, and red as cargo's `error` when it did not.
    fn painted(&self, color: Color) -> String {
        let heading = self.heading();
        let Some(rest) = heading.strip_prefix("cargo check") else {
            return heading;
        };
        let style = if self.is_clean() {
            color::Style::Status
        } else {
            color::Style::Error
        };
        format!("{}{rest}", color::paint("cargo check", style, color))
    }

    /// Read cargo's `--message-format=json` output and its stderr.
    #[must_use]
    pub fn read(stdout: &str, stderr: &str, success: bool) -> Self {
        let mut outcome = Self::default();
        for line in stdout.lines() {
            let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if message["reason"] != "compiler-message" {
                continue;
            }
            let manifest = message["manifest_path"].as_str().map(Path::new);
            let message = &message["message"];
            outcome
                .diagnostics
                .extend(crate::diagnostic::from_rustc(message, manifest));
            let text = message["message"].as_str().unwrap_or_default();
            match message["level"].as_str() {
                Some("error" | "error: internal compiler error") => {
                    // rustc's closing summary repeats what the errors said.
                    if text.starts_with("aborting due to") {
                        continue;
                    }
                    let rendered = message["rendered"].as_str().unwrap_or(text);
                    outcome.errors.push(rendered.to_owned());
                }
                Some("warning")
                    if !text.contains("warning emitted") && !text.contains("warnings emitted") =>
                {
                    outcome.warnings += 1;
                }
                _ => {}
            }
        }
        if !success && outcome.errors.is_empty() {
            outcome.failure = Some(cargo_failure(stderr));
        }
        outcome
    }
}

/// Cargo's stderr from its first error on, without its progress lines.
fn cargo_failure(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().collect();
    let first = lines
        .iter()
        .position(|line| {
            anstream::adapter::strip_str(line)
                .to_string()
                .starts_with("error")
        })
        .unwrap_or(0);
    let text = lines[first..].join("\n");
    let text = text.trim();
    if text.is_empty() {
        "cargo check exited with an error and said nothing".to_owned()
    } else {
        text.to_owned()
    }
}

/// What a `cargo check` run came to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Status {
    /// Cargo could not be started. The text says why.
    Unavailable(String),
    /// Cargo ran to the end.
    Finished(Outcome),
}

/// Bring `Cargo.lock` up to date with `Cargo.toml` before `cargo check`
/// starts, when it is missing or older, unless `manifest` is a script's
/// file, whose check package has a lock of its own. Rawr reads the same
/// lock to build the crate's native part, and a lock that changes under
/// it fails that build. A missing lock starts from the env's installed
/// set, and an older one gains the set's packages for what the manifest
/// added; Cargo keeps every version it locks (D1153.2). Best effort:
/// `cargo check` reports any problem.
/// Bring the lock of the package whose manifest is `manifest` up to date
/// before anything else runs Cargo on it ([`settle_lock`]): a load asks
/// Cargo for the program's metadata and unit graph, and either writes a
/// missing lock with the newest versions, where the env's installed set
/// would have seeded it (D1153.2).
pub fn settle(manifest: &Path) {
    settle_lock(&program(), manifest);
}

fn settle_lock(program: &OsString, manifest: &Path) {
    if manifest
        .extension()
        .is_some_and(|extension| extension == "rs")
    {
        return;
    }
    let Some(directory) = manifest.parent() else {
        return;
    };
    // A workspace member's lock is the workspace root's.
    let lock = rawr_location::workspace_root(directory).join("Cargo.lock");
    let modified = |path: &Path| {
        fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok()
    };
    let current = match (modified(manifest), modified(&lock)) {
        (Some(manifest), Some(lock)) => lock >= manifest,
        (Some(_), None) => false,
        (None, _) => true,
    };
    if current {
        return;
    }
    let env = rawr_location::env::Env::with_home(directory, &rawr_location::env::home());
    drop(env.update(manifest, || {
        let mut command = Command::new(program);
        command.stdout(Stdio::null()).stderr(Stdio::null());
        command
    }));
}

/// Cargo's `--config` that builds in `directory`: every script's check
/// builds in the one build directory their runners share (D608 point 6).
fn build_dir_config(directory: &Path) -> OsString {
    let mut quoted = String::from("build.build-dir=\"");
    for character in directory.to_string_lossy().chars() {
        if matches!(character, '"' | '\\') {
            quoted.push('\\');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted.into()
}

/// How cargo is asked to write: JSON whose rendered errors are in rustc's
/// colours, and its own errors in its colours, when rawr's stderr takes
/// colour, and plain otherwise.
fn format() -> &'static [&'static str] {
    match color::stderr() {
        Color::Always => &[
            "--message-format=json-diagnostic-rendered-ansi",
            "--color=always",
        ],
        Color::Never => &["--message-format=json", "--color=never"],
    }
}

/// One `cargo check` running, in a process group of its own.
struct Running {
    child: Child,
    stdout: thread::JoinHandle<String>,
    stderr: thread::JoinHandle<String>,
    /// Its place in its env's check generation, held while it runs.
    placed: Option<check::Check>,
}

/// The process groups of the checks running in this process, which
/// [`retire`] ends.
static GROUPS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// End every `cargo check` this process runs, with each process its Cargo
/// started, as a command told to stop does before it exits: no rustc of
/// theirs goes on writing into the shared check generation.
pub fn retire() {
    let groups = GROUPS.lock().unwrap_or_else(PoisonError::into_inner);
    for group in groups.iter() {
        crate::mcp::process::kill_group(*group);
    }
}

impl Running {
    /// Start cargo on the package of `manifest`, or on its `target` when
    /// options select one, with the command's feature flags, in the
    /// `profile` it checks with (`check`, or `test` for `cfg(test)`), or
    /// say why it didn't start: cargo is unavailable, or a script's
    /// manifest failed as cargo's would. The caller settles the lock
    /// first ([`settle_lock`]).
    fn start(
        program: &OsString,
        manifest: &Path,
        target: &[OsString],
        profile: Profile,
    ) -> Result<Self, Status> {
        let mut command = Command::new(program);
        let mut placed = None;
        let selection = rawr_runtime::features::Selection::selected();
        if manifest
            .extension()
            .is_some_and(|extension| extension == "rs")
        {
            // A script: its check package, from the script as it is now.
            let check = rawr::package::script_check(manifest).map_err(|reason| {
                Status::Finished(Outcome {
                    failure: Some(reason),
                    ..Outcome::default()
                })
            })?;
            command
                .args(["rustc", "--profile", profile.script()])
                .args(format())
                .arg("--bin")
                .arg(&check.bin)
                .arg("--manifest-path")
                .arg(&check.manifest)
                .arg("--config")
                .arg(build_dir_config(&check.build))
                .args(selection.flags())
                .arg("--")
                .arg(&check.remap);
            if let Some(directory) = check.manifest.parent() {
                command.current_dir(directory);
            }
        } else {
            placed = check::Check::place(manifest, profile.placed(), || Command::new(program));
            command
                .arg("check")
                .args(format())
                .args(profile.package())
                .args(target)
                .args(selection.flags())
                .arg("--manifest-path")
                .arg(manifest);
            if let Some(placed) = placed.as_mut() {
                placed.hold();
                command.args(placed.arguments());
            }
            // From the crate's directory, as `cargo check` run there picks
            // its toolchain, the one its check generation is keyed by.
            if let Some(directory) = manifest.parent().filter(|_| manifest.is_absolute()) {
                command.current_dir(directory);
            }
        }
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                Status::Unavailable(if error.kind() == std::io::ErrorKind::NotFound {
                    "cargo is not on PATH. Rawr skipped `cargo check`.".to_owned()
                } else {
                    format!(
                        "cannot start `{}`: {error}. Rawr skipped `cargo check`.",
                        program.to_string_lossy()
                    )
                })
            })?;
        GROUPS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(child.id());
        let stdout = read_all(child.stdout.take());
        let stderr = read_all(child.stderr.take());
        Ok(Self {
            child,
            stdout,
            stderr,
            placed,
        })
    }

    fn finish(mut self, status: Option<ExitStatus>) -> Outcome {
        let status = status.or_else(|| self.child.wait().ok());
        self.released();
        let stdout = self.stdout.join().unwrap_or_default();
        let stderr = self.stderr.join().unwrap_or_default();
        if let Some(placed) = self.placed {
            placed.finish(&stdout);
        }
        Outcome::read(
            &stdout,
            &stderr,
            status.is_some_and(|status| status.success()),
        )
    }

    /// Stop this run with every process its Cargo started. Its output
    /// readers are left to end on their own.
    fn kill(mut self) {
        crate::mcp::process::kill_group(self.child.id());
        drop(self.child.wait());
        self.released();
    }

    /// Forget the run's group once its leader is reaped, before its id can
    /// be reused.
    fn released(&self) {
        let mut groups = GROUPS.lock().unwrap_or_else(PoisonError::into_inner);
        groups.retain(|group| *group != self.child.id());
    }
}

fn read_all(pipe: Option<impl std::io::Read + Send + 'static>) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut text = String::new();
        if let Some(mut pipe) = pipe {
            let mut bytes = Vec::new();
            drop(pipe.read_to_end(&mut bytes));
            text = String::from_utf8_lossy(&bytes).into_owned();
        }
        text
    })
}

/// A `cargo check` started now and read later, for `rawr check`: cargo
/// works while Rawr checks. It finds its place and runs on a thread of its
/// own, so no caller waits for it to start.
pub struct Pending(thread::JoinHandle<Status>);

impl Pending {
    /// Start `cargo check` on the crate of `manifest`.
    #[must_use]
    pub fn start(manifest: &Path) -> Self {
        Self::start_with(&program(), manifest)
    }

    /// [`Pending::start`] with an explicit cargo command.
    #[must_use]
    pub fn start_with(program: &OsString, manifest: &Path) -> Self {
        settle_lock(program, manifest);
        Self::spawn(
            program.clone(),
            manifest.to_path_buf(),
            Vec::new(),
            Profile::Check,
        )
    }

    fn spawn(
        program: OsString,
        manifest: PathBuf,
        target: Vec<OsString>,
        profile: Profile,
    ) -> Self {
        Self(thread::spawn(move || {
            match Running::start(&program, &manifest, &target, profile) {
                Ok(running) => Status::Finished(running.finish(None)),
                Err(status) => status,
            }
        }))
    }

    /// Wait for cargo and read what it said.
    #[must_use]
    pub fn finish(self) -> Status {
        self.0
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }
}

/// Print what a `cargo check` came to after Rawr's own output: errors and
/// unavailability to stderr, a clean check to stdout. Returns whether
/// cargo found errors.
pub fn print(status: &Status) -> bool {
    match status {
        Status::Unavailable(reason) => {
            eprintln!("{}: {reason}", color::label(color::Level::Warning));
            false
        }
        Status::Finished(outcome) if outcome.is_clean() => {
            println!("{}", outcome.heading());
            false
        }
        Status::Finished(outcome) => {
            eprint!("\n{}", outcome.render(color::stderr()));
            true
        }
    }
}

/// Start `cargo check` for the program `graph` loaded, when it is a Cargo
/// crate of marked files.
#[must_use]
pub fn begin(graph: &rawr::package::Graph) -> Option<Pending> {
    begin_in(graph, Profile::Check)
}

/// [`begin`] for `rawr test`: the check builds with `cfg(test)`, as
/// `cargo test` does, so test code rustc rejects is reported.
#[must_use]
pub fn begin_tests(graph: &rawr::package::Graph) -> Option<Pending> {
    begin_in(graph, Profile::Test)
}

fn begin_in(graph: &rawr::package::Graph, profile: Profile) -> Option<Pending> {
    defer_in(graph, profile).map(Deferred::start)
}

/// A `cargo check` whose lock is settled now and which starts later, for
/// `rawr run` and `rawr test`: it starts once the runner is built, so the
/// runner's build never waits behind it for the build directory's lock,
/// and a cold start doesn't build the dependency graph twice at once.
#[must_use = "a deferred check runs only once it is started"]
pub struct Deferred {
    program: OsString,
    manifest: PathBuf,
    target: Vec<OsString>,
    profile: Profile,
}

impl Deferred {
    /// Start `cargo check` now.
    #[must_use]
    pub fn start(self) -> Pending {
        Pending::spawn(self.program, self.manifest, self.target, self.profile)
    }
}

/// [`begin`], started later: the lock is settled now, so the program's
/// own load and build read the same lock the check does.
#[must_use]
pub fn defer(graph: &rawr::package::Graph) -> Option<Deferred> {
    defer_in(graph, Profile::Check)
}

/// [`begin_tests`], started later, as [`defer`] is.
#[must_use]
pub fn defer_tests(graph: &rawr::package::Graph) -> Option<Deferred> {
    defer_in(graph, Profile::Test)
}

fn defer_in(graph: &rawr::package::Graph, profile: Profile) -> Option<Deferred> {
    let manifest = manifest(graph)?;
    let program = program();
    settle_lock(&program, &manifest);
    Some(Deferred {
        program,
        manifest,
        target: selection(graph),
        profile,
    })
}

/// The profile a `cargo check` builds with.
#[derive(Clone, Copy)]
enum Profile {
    /// A program's: `cargo check`'s own.
    Check,
    /// Its tests': `cfg(test)` holds.
    Test,
}

impl Profile {
    /// The `--profile` of a script's `cargo rustc`.
    const fn script(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Test => "test",
        }
    }

    /// The options of a package's `cargo check`.
    const fn package(self) -> &'static [&'static str] {
        match self {
            Self::Check => &[],
            Self::Test => &["--profile", "test"],
        }
    }

    /// The profile of a package's check generation.
    const fn placed(self) -> check::Profile {
        match self {
            Self::Check => check::Profile::Program,
            Self::Test => check::Profile::Test,
        }
    }
}

/// The options that check only the binary Rawr runs, as `cargo check
/// --bin <name>` selects it, which checks the package's library too. A
/// program that runs from the library runs from its package's binary, and
/// a script, a file no package lists or a package without Cargo has no
/// target to select: theirs is the whole package's check.
fn selection(graph: &rawr::package::Graph) -> Vec<OsString> {
    match graph.entry_package().cargo_target() {
        Some(target) if target.kind() == rawr_resolve::project::cargo::Kind::Binary => {
            vec!["--bin".into(), target.name().into()]
        }
        _ => Vec::new(),
    }
}

/// End `rawr check`: Rawr's result first, then cargo's under its own
/// heading. Returns whether both passed.
pub fn conclude(
    checked: Result<&Path, &rawr_runtime::diagnostic::Report>,
    cargo: Option<Pending>,
) -> bool {
    concluded(checked.map_err(Some), cargo.map(Pending::finish))
}

/// [`conclude`] with cargo's status already read. A failed check with no
/// report is one cargo's report says all of.
pub fn concluded(
    checked: Result<&Path, Option<&rawr_runtime::diagnostic::Report>>,
    cargo: Option<Status>,
) -> bool {
    let checked = match checked {
        Ok(source) => {
            println!("Checked {}", source.display());
            true
        }
        Err(report) => {
            if let Some(report) = report {
                crate::diagnostic::emit(report);
            }
            false
        }
    };
    let cargo_failed = cargo.is_some_and(|status| {
        if let Status::Finished(outcome) = &status {
            crate::diagnostic::record(&outcome.diagnostics);
        }
        print(&status)
    });
    checked && !cargo_failed
}

/// End `rawr run` of a program that ran once: report cargo's errors, if
/// any, after the program's output. The program's exit code stands.
pub fn after_run(cargo: Option<Status>) {
    if let Some(cargo) = cargo {
        match cargo {
            Status::Finished(outcome) if outcome.is_clean() => {}
            status => {
                print(&status);
            }
        }
    }
}

enum Event {
    Saved,
    Stop,
}

/// `cargo check` in the background of `rawr run`. It starts on launch and
/// again after each save, once saves pause for the debounce. A save while
/// cargo runs stops that run: only a check of the newest files is
/// reported. Each finished run is handed to the report callback, on the
/// background thread.
pub struct Background {
    events: mpsc::Sender<Event>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Background {
    /// Start checking the crate of `manifest` now.
    #[must_use]
    pub fn start(manifest: PathBuf, report: impl FnMut(Status) + Send + 'static) -> Self {
        Self::start_with(program(), manifest, DEBOUNCE, report)
    }

    /// [`Background::start`] with an explicit cargo command and debounce.
    #[must_use]
    pub fn start_with(
        program: OsString,
        manifest: PathBuf,
        debounce: Duration,
        mut report: impl FnMut(Status) + Send + 'static,
    ) -> Self {
        let (events, received) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("rawr-cargo-check".into())
            .spawn(move || {
                let mut running: Option<Running> = None;
                // The first check starts at once.
                let mut due = Some(Instant::now());
                loop {
                    let wait =
                        due.map_or(POLL, |due| due.saturating_duration_since(Instant::now()));
                    match received.recv_timeout(wait.min(POLL)) {
                        Ok(Event::Saved) => {
                            if let Some(stale) = running.take() {
                                stale.kill();
                            }
                            due = Some(Instant::now() + debounce);
                        }
                        Ok(Event::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    if due.is_some_and(|due| Instant::now() >= due) {
                        due = None;
                        settle_lock(&program, &manifest);
                        match Running::start(&program, &manifest, &[], Profile::Check) {
                            Ok(started) => running = Some(started),
                            Err(status) => {
                                // Said once: a missing cargo stays missing.
                                let unavailable = matches!(status, Status::Unavailable(_));
                                report(status);
                                if unavailable {
                                    break;
                                }
                            }
                        }
                    }
                    if let Some(current) = running.as_mut()
                        && let Ok(Some(status)) = current.child.try_wait()
                        && let Some(done) = running.take()
                    {
                        report(Status::Finished(done.finish(Some(status))));
                    }
                }
                if let Some(stale) = running.take() {
                    stale.kill();
                }
            })
            .ok();
        Self { events, thread }
    }

    /// A source was saved: check again once saves pause.
    pub fn saved(&self) {
        drop(self.events.send(Event::Saved));
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        drop(self.events.send(Event::Stop));
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Color, Outcome};

    #[test]
    fn rustc_errors_are_read_from_cargo_json_and_the_summary_is_dropped() {
        let stdout = [
            r#"{"reason":"compiler-artifact","package_id":"x"}"#,
            r#"{"reason":"compiler-message","message":{"level":"warning","message":"unused variable: `a`","rendered":"warning: unused variable: `a`\n"}}"#,
            r#"{"reason":"compiler-message","message":{"level":"error","message":"mismatched types","rendered":"error[E0308]: mismatched types\n --> src/main.rs:3:22\n"}}"#,
            r#"{"reason":"compiler-message","message":{"level":"error","message":"aborting due to 1 previous error","rendered":"error: aborting due to 1 previous error\n"}}"#,
            r#"{"reason":"build-finished","success":false}"#,
        ]
        .join("\n");
        let outcome = Outcome::read(&stdout, "    Checking x v0.1.0\n", false);
        assert_eq!(outcome.errors.len(), 1);
        assert_eq!(outcome.warnings, 1);
        assert_eq!(outcome.failure, None);
        assert_eq!(outcome.heading(), "cargo check found 1 error");
        assert!(outcome
            .render(Color::Never)
            .contains("error[E0308]: mismatched types"));
    }

    #[test]
    fn a_cargo_failure_without_rustc_errors_keeps_cargo_s_own_error() {
        let stderr = "    Updating crates.io index\nerror: failed to parse manifest at `/x/Cargo.toml`\n\nCaused by:\n  oops\n";
        let outcome = Outcome::read("", stderr, false);
        assert!(!outcome.is_clean());
        assert_eq!(outcome.heading(), "cargo check failed");
        assert!(outcome
            .details(Color::Never)
            .starts_with("error: failed to parse manifest"));
        assert!(Outcome::read("", "", true).is_clean());
    }

    /// rustc's coloured rendering prints as cargo prints it in a terminal,
    /// under a heading in cargo's colours, and plain anywhere else.
    #[test]
    fn coloured_errors_keep_their_colours_for_a_terminal_only() {
        let stdout = r#"{"reason":"compiler-message","message":{"level":"error","message":"mismatched types","rendered":"\u001b[0m\u001b[1m\u001b[38;5;9merror[E0308]\u001b[0m\u001b[0m\u001b[1m: mismatched types\u001b[0m\n"}}"#;
        let outcome = Outcome::read(stdout, "", false);
        assert_eq!(
            outcome.render(Color::Never),
            "cargo check found 1 error:\n\nerror[E0308]: mismatched types\n"
        );
        let coloured = outcome.render(Color::Always);
        assert!(
            coloured.starts_with("\u{1b}[1m\u{1b}[91mcargo check\u{1b}[0m found 1 error:\n\n"),
            "{coloured:?}"
        );
        assert!(
            coloured.contains("\u{1b}[38;5;9merror[E0308]"),
            "{coloured:?}"
        );
    }
}
