//! rawr-import as the runner build's rustc wrapper: `rawr-import RUSTC
//! ARGUMENTS..`, as Cargo runs a `RUSTC_WRAPPER`. It caps the lints of
//! rawr's canonical copy of a registry or git package (D1126.1), as the
//! driver caps them in the nightly check, and runs every other unit, and
//! every query Cargo makes of rustc, as Cargo asked.
//!
//! Cargo caps the lints of every package that is not a path package, so a
//! lint a newer rustc denies never fails a dependency's build. A copy is a
//! path package to Cargo, so its lints stay uncapped unless the wrapper
//! caps them as Cargo caps the original's (allocator-api2 0.2.21's
//! `dangerous_implicit_autorefs`).
//!
//! Cargo keeps a wrapper out of its units' fingerprints, so the runner's
//! units stay the ones the project's own `cargo build` compiles (D609.1).
//! rawr refuses a project that sets a wrapper of its own
//! (`cargo::config`), so there is none to chain to.

use std::ffi::OsString;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::OnceLock;

/// The variable that tells rawr-import Cargo started it as the runner
/// build's wrapper. Its prefix is one rawr refuses from the shell, so only
/// the runner build sets it.
pub const VARIABLE: &str = "RAWR_IMPORT_RUSTC_WRAPPER";

/// The executable the runner build names as its wrapper: rawr-import's,
/// once its `main` installs it. A test binary installs none, so its runner
/// builds run rustc as Cargo runs it.
static EXECUTABLE: OnceLock<PathBuf> = OnceLock::new();

/// Name this process's executable as the runner build's rustc wrapper.
/// rawr-import's `main` calls it, after [`run`].
pub fn install() {
    if let Ok(executable) = std::env::current_exe() {
        let _ = EXECUTABLE.set(executable);
    }
}

/// Compile as the wrapper Cargo started, when it started this process as
/// one: `None` otherwise. On success this never returns, as the process
/// becomes rustc.
#[must_use]
pub fn run() -> Option<ExitCode> {
    std::env::var_os(VARIABLE)?;
    let mut arguments = std::env::args_os().skip(1);
    let Some(rustc) = arguments.next() else {
        eprintln!("error: rawr-import as a rustc wrapper was given no rustc");
        return Some(ExitCode::FAILURE);
    };
    let arguments = capped(arguments.collect(), std::env::var_os("CARGO_MANIFEST_DIR"));
    let error = Command::new(&rustc).args(arguments).exec();
    eprintln!(
        "error: rawr-import could not start `{}`: {error}",
        Path::new(&rustc).display()
    );
    Some(ExitCode::FAILURE)
}

/// Have the runner build's Cargo, with `environment`, run rustc through
/// this executable, once [`install`] named it.
pub(crate) fn configure(environment: &mut Vec<(OsString, OsString)>) {
    let Some(executable) = EXECUTABLE.get() else {
        return;
    };
    environment.retain(|(key, _)| key != "RUSTC_WRAPPER" && key != VARIABLE);
    environment.push(("RUSTC_WRAPPER".into(), executable.into()));
    environment.push((VARIABLE.into(), "1".into()));
}

/// `arguments` with `--cap-lints=allow` when they compile a crate of the
/// package in `directory` (Cargo's `CARGO_MANIFEST_DIR`) and that package
/// is a canonical copy, one whose directory holds its pin.
fn capped(mut arguments: Vec<OsString>, directory: Option<OsString>) -> Vec<OsString> {
    let copy = directory.is_some_and(|directory| {
        Path::new(&directory)
            .join(rawr_location::canonical::PIN_FILE)
            .is_file()
    });
    let given = arguments
        .iter()
        .any(|argument| argument.to_string_lossy().starts_with("--cap-lints"));
    if copy && !given && arguments.iter().any(|argument| argument == "--crate-name") {
        arguments.push("--cap-lints=allow".into());
    }
    arguments
}
