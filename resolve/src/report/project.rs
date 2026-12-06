//! A project or environment discovery failure as a report.

use crate::project;
use rawr_runtime::diagnostic::{code, Report};

/// Transform a project/environment discovery failure.
#[must_use]
pub fn from_project(error: &project::Error) -> Report {
    let (stable_code, help) = match error {
        project::Error::CurrentDirectory(..) => (
            code::ENVIRONMENT_CURRENT_DIRECTORY,
            "pass an explicit `.rs` file or crate directory",
        ),
        project::Error::InputNotFound { .. } => (
            code::ENVIRONMENT_INPUT_NOT_FOUND,
            "check the path, or create a starter with `rawr new <path>`",
        ),
        project::Error::NotFound { .. } => (
            code::ENVIRONMENT_PROJECT_NOT_FOUND,
            "pass a `.rs` file or a marked crate directory, or run `rawr new <path>`",
        ),
        project::Error::Ambiguous { .. } => (
            code::ENVIRONMENT_PROJECT_AMBIGUOUS,
            "pass one exact candidate directory or `.rs` file",
        ),
        project::Error::Unreadable { .. } => (
            code::ENVIRONMENT_UNREADABLE,
            "check resource permissions and ensure Rawr source is valid UTF-8",
        ),
        project::Error::UnsupportedInput { .. } => (
            code::ENVIRONMENT_UNSUPPORTED_INPUT,
            "pass a directory, a `.rs` file or a `Cargo.toml`",
        ),
        project::Error::Legacy { .. } => (
            code::ENVIRONMENT_UNSUPPORTED_INPUT,
            "run `rawr new <path>` to see the layout of a Rawr crate",
        ),
        project::Error::MissingSource { .. } => (
            code::ENVIRONMENT_MISSING_SOURCE,
            "create `src/main.rs` with `// rawr` as its first line, or pass a `.rs` file",
        ),
        project::Error::Unmarked { .. } => (
            code::ENVIRONMENT_MISSING_SOURCE,
            "add `// rawr` as the first line of the crate root, or of a module it declares, to run it with Rawr",
        ),
        project::Error::Cargo { .. } => (
            code::ENVIRONMENT_UNREADABLE,
            "fix what Cargo reports; `cargo metadata` and `cargo build` read the package as Rawr does",
        ),
        project::Error::AmbiguousBinary { .. } | project::Error::NoBinary { .. } => (
            code::ENVIRONMENT_MISSING_SOURCE,
            "pass `--bin <name>` or the binary's `.rs` file",
        ),
        project::Error::EscapesRoot { .. } => (
            code::ENVIRONMENT_ESCAPES_ROOT,
            "move the resource inside the project root or replace the escaping symlink",
        ),
    };
    Report::error(stable_code, error.to_string())
        .help(help)
        .finish()
}
