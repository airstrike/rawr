//! Structured importer failures.

use std::path::PathBuf;

use thiserror::Error;

/// A failure produced while transforming an import request.
#[derive(Debug, Error)]
pub enum Error {
    /// A content-addressed importer node failed inside the legacy product edge.
    #[cfg(not(target_arch = "wasm32"))]
    #[error("{source}")]
    Node {
        /// The product transformation being migrated.
        operation: &'static str,
        /// Exact typed-node failure.
        #[source]
        source: Box<crate::node::Error>,
    },

    /// The API graph's own transformations failed: sealing, framing or
    /// encoding a graph, or the account they charge refusing work.
    #[error(transparent)]
    Api(#[from] rawr_import_model::api::Error),

    /// Generic classification failed under its node.
    #[cfg(not(target_arch = "wasm32"))]
    #[error(transparent)]
    Classify(#[from] rawr_import_model::classify::Error),

    /// A framework profile failed under its node.
    #[cfg(not(target_arch = "wasm32"))]
    #[error(transparent)]
    Profile(#[from] rawr_import_model::profile::Error),

    /// Something in the user's Cargo setup or environment that rawr can't
    /// build with, said as Cargo or rustc would say it. A condition only a
    /// rawr bug could cause is a panic, never this.
    #[error("{reason}")]
    Request {
        /// The whole message, naming the dependency, file or variable.
        reason: Box<str>,
    },

    /// A path rawr can't build from, as Cargo names one: the path, then
    /// what is wrong with it.
    #[error("`{}` {reason}", path.display())]
    Path {
        /// Which path this is, for tests. Never shown.
        field: &'static str,
        /// The rejected path.
        path: PathBuf,
        /// What is wrong with the path, in words that follow it.
        reason: Box<str>,
    },

    /// A filesystem operation failed while producing importer evidence.
    #[error("failed to {operation} `{path}`: {source}")]
    Io {
        /// The attempted operation.
        operation: &'static str,
        /// The affected path.
        path: PathBuf,
        /// The operating-system failure.
        #[source]
        source: std::io::Error,
    },

    /// Owned replay or capture storage could not be allocated.
    #[error("failed to allocate {operation}: {source}")]
    Allocation {
        /// The owned value whose capacity could not be reserved.
        operation: &'static str,
        /// Original allocator or capacity-overflow failure.
        #[source]
        source: std::collections::TryReserveError,
    },

    /// A bounded importer resource exceeded its sealed limit.
    #[error("{resource} exceeded limit {limit} with observed size {actual}")]
    Limit {
        /// The bounded resource.
        resource: &'static str,
        /// The configured maximum.
        limit: usize,
        /// The observed size.
        actual: usize,
    },

    /// A Rust future a task runs is not `Send`, so the runner cannot run it.
    #[error(
        "rawr can't await the future returned by `{function}` ({location}): it isn't \
         `Send`, and rawr's futures may be polled on any thread. This is a limit of rawr's \
         runtime, which rustc doesn't have: hold `Send` values across each `.await`, such \
         as `Arc` in place of `Rc`"
    )]
    NonSendFuture {
        /// The Rust function whose future is not `Send`.
        function: Box<str>,
        /// Where its body is, as rustc reports it.
        location: Box<str>,
    },

    /// A generic Rust item bounds a type parameter that a script type fills
    /// by a trait `rawr::Value` lacks (D513.2).
    #[error(
        "the trait bound `rawr::Value: {bound}` is not satisfied ({location}); a script \
         type reaches generic Rust code as `rawr::Value`, which can't implement a trait \
         that works from the type alone, such as `Default`, `Copy` or `Deserialize`; \
         call it with a Rust type there"
    )]
    ErasedBound {
        /// The bound `rawr::Value` doesn't meet, as rustc wrote it.
        bound: Box<str>,
        /// Where the generated runner calls the item.
        location: Box<str>,
    },

    /// A child command failed without publishing resolution evidence.
    #[error("{program} command failed with {status}: {stderr}")]
    Process {
        /// The logical pinned program.
        program: &'static str,
        /// The exit status or launch failure classification.
        status: Box<str>,
        /// The bounded diagnostic tail.
        stderr: Box<str>,
    },

    /// The installed toolchain does not match the required pin.
    #[error("toolchain {field} mismatch: expected `{expected}`, found `{actual}`")]
    Toolchain {
        /// The mismatched fact.
        field: &'static str,
        /// The required value.
        expected: Box<str>,
        /// The observed value.
        actual: Box<str>,
    },

    /// rawr could not read what Cargo, rustup or its own cache wrote: a bug
    /// in rawr, never in the program, so it says so as rustc's ICEs do.
    #[error("internal error: rawr misread {document}: {reason}. This is a rawr bug")]
    Schema {
        /// The bounded document being decoded.
        document: &'static str,
        /// The structured decoding failure.
        reason: Box<str>,
    },

    /// The probe of the crates whose tables were missing left tables that
    /// don't answer the program's demand. The preparation starts again and
    /// probes every crate (D1153.1).
    #[error(
        "internal error: the dependencies' extracted tables don't answer the program's \
         demand; this is a rawr bug"
    )]
    Unanswered,

    /// A file the build read changed while it ran, named as Cargo names it.
    /// The preparation starts again and takes the edit, as `cargo watch`
    /// does (D1043).
    #[error("`{}` changed during the build; run it again", path.display())]
    Changed {
        /// The file whose bytes differ from the ones the build read.
        path: PathBuf,
    },

    /// Cargo answered other than the files rawr read say it would: one of
    /// them changed while Cargo ran, or rawr misread Cargo. The resolution
    /// reads its inputs again to tell which (`cargo::Request::settle`): the
    /// changed file is [`Error::Changed`], and with none changed this is a
    /// rawr bug.
    #[error("internal error: Cargo's {field} differs after {command}. This is a rawr bug")]
    ResolutionDrift {
        /// The command whose postcondition failed.
        command: &'static str,
        /// The exact equality field that changed.
        field: &'static str,
    },

    /// Evidence rawr derived itself disagrees with itself: its own
    /// identities, generated files or stored proofs. No edit of the
    /// program's files can cause it.
    #[error("internal error: rawr's {field} differs at {command}. This is a rawr bug")]
    Invariant {
        /// The step whose evidence disagrees.
        command: &'static str,
        /// The evidence that differs.
        field: &'static str,
    },

    /// A file the build read changed, or can't be read as Cargo wrote it.
    /// `code` names the condition for tests and is shown only for a bug.
    #[error("{}", input_message(code, reason))]
    Input {
        /// Stable machine-readable rejection code.
        code: &'static str,
        /// Path-, package-, or schema-bearing rejection detail.
        reason: Box<str>,
    },

    /// A previous resource refusal permanently closed the input allocation account.
    #[error("input allocation account has already refused work")]
    InputAccountRefused,

    /// rawr could not read what its rustc driver wrote: a bug in rawr,
    /// never in the program, so it says so as rustc's own ICEs do.
    #[error("internal error: rawr misread rustc's output (`{code}`): {reason}")]
    Extraction {
        /// Stable machine-readable rejection code.
        code: &'static str,
        /// Positioned or identity-bearing rejection detail.
        reason: Box<str>,
    },
}

impl Error {
    /// Whether a cache entry this run read went stale before it was used,
    /// or a file the build read changed while it ran. The run starts again,
    /// and its lookup rebuilds the entry or reads the edit (#609, D1043).
    #[must_use]
    pub fn is_stale(&self) -> bool {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Self::Node { source, .. } => source.is_stale(),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Profile(error) => error.is_stale(),
            Self::Changed { .. } | Self::Unanswered => true,
            Self::Input { code, .. } => changed(code),
            _ => false,
        }
    }

    /// Whether Cargo's answer drifted from the files rawr read, which only
    /// reading them again tells apart from a rawr bug (D1043.4).
    #[must_use]
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn drifted(&self) -> bool {
        match self {
            Self::ResolutionDrift { .. } => true,
            #[cfg(not(target_arch = "wasm32"))]
            Self::Node { source, .. } => source.drifted(),
            _ => false,
        }
    }

    /// The invariant this failure breaks, when only a rawr bug can cause it.
    /// The cache check reads these errors as an entry to rebuild; a fresh
    /// build panics with this as a [`Bug`] (`node::Error::fresh`, #522).
    #[must_use]
    pub fn invariant(&self) -> Option<String> {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Self::Node { source, .. } => source.invariant(),
            Self::Api(error) => error.invariant(),
            Self::Schema { document, reason } => Some(format!("rawr misread {document}: {reason}")),
            Self::Input { code, reason } if input_condition(code, reason).is_none() => Some(
                format!("rawr lost track of a build input (`{code}`): {reason}"),
            ),
            Self::Extraction { code, reason } => {
                Some(format!("rawr misread rustc's output (`{code}`): {reason}"))
            }
            Self::Invariant { command, field } => {
                Some(format!("rawr's {field} differs at {command}"))
            }
            _ => None,
        }
    }
}

/// The payload of a panic on an invariant only a bug in rawr breaks
/// (D664): what rawr misread or lost track of. rawr-import's panic hook
/// prints it as rustc prints an internal compiler error.
#[derive(Debug)]
pub struct Bug(String);

impl Bug {
    /// Panic with `invariant` as the payload, at the caller's place.
    #[track_caller]
    pub(crate) fn raise(invariant: String) -> ! {
        std::panic::panic_any(Self(invariant))
    }

    /// What rawr misread or lost track of.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Bug {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Whether an input failure is a file the build read that changed while it
/// ran: the preparation starts again and takes the edit (D1043).
fn changed(code: &str) -> bool {
    matches!(
        code,
        "input-changed"
            | "input-changed-during-read"
            | "package-file-set-changed"
            | "registry-marker-changed"
    )
}

/// An input failure in Cargo's words: a file that changed during the build,
/// a path or registry entry that can't be read, or else a rawr bug, said as
/// rustc's ICEs say one.
fn input_message(code: &str, reason: &str) -> String {
    input_condition(code, reason).unwrap_or_else(|| {
        format!(
            "internal error: rawr lost track of a build input (`{code}`): {reason}. \
             This is a rawr bug"
        )
    })
}

/// An input failure the program's files or setup can cause, in Cargo's
/// words. Any other code is a rawr bug.
fn input_condition(code: &str, reason: &str) -> Option<String> {
    Some(match code {
        "input-changed" => format!("{reason} changed during the build; run it again"),
        "input-changed-during-read" | "package-file-set-changed" | "registry-marker-changed" => {
            format!("`{reason}` changed during the build; run it again")
        }
        "package-file-set-utf8"
        | "workspace-path-utf8"
        | "dep-info-utf8"
        | "saved-output-utf8"
        | "toolchain-executable-path-encoding"
        | "protected-build-package-path-encoding"
        | "runner-harness-fixture-path"
        | "runner-harness-fixture-root" => format!("a path is not valid UTF-8: {reason}"),
        "cargo-commit-skew" => format!(
            "this Cargo (commit `{reason}`) is not the one rawr builds with; \
             install the toolchain rawr names"
        ),
        "registry-checksum-authority-absent" => {
            format!("`{reason}` has no checksum in Cargo.lock")
        }
        "registry-root-outside-cargo-home" => format!(
            "cannot build from `{reason}`: replaced or vendored registry sources outside \
             CARGO_HOME are not supported yet"
        ),
        "registry-marker-malformed" | "registry-marker-schema" => format!(
            "Cargo's registry copy of a package is damaged ({reason}); \
             delete it under CARGO_HOME/registry/src and run again"
        ),
        "missing-cargo-home-authority" => {
            format!("CARGO_HOME is unset and there is no home directory, so Cargo can't fetch `{reason}`")
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::Error;

    /// Each message names the user's files and setup in Cargo's words, and
    /// a condition only rawr can cause says it's a rawr bug (#483, D664).
    #[test]
    fn messages_name_the_project_in_cargos_words() {
        let cases = [
            (
                Error::Path {
                    field: "Cargo config candidate",
                    path: "/project/.cargo/config.toml".into(),
                    reason: "is reached through a symlink".into(),
                },
                "`/project/.cargo/config.toml` is reached through a symlink",
            ),
            (
                Error::Changed {
                    path: "/project/Cargo.toml".into(),
                },
                "`/project/Cargo.toml` changed during the build; run it again",
            ),
            (
                Error::Schema {
                    document: "Cargo unit graph",
                    reason: "missing field `units`".into(),
                },
                "internal error: rawr misread Cargo unit graph: missing field `units`. \
                 This is a rawr bug",
            ),
            (
                Error::Input {
                    code: "input-changed-during-read",
                    reason: "/project/src/main.rs".into(),
                },
                "`/project/src/main.rs` changed during the build; run it again",
            ),
            (
                Error::Input {
                    code: "registry-checksum-authority-absent",
                    reason: "crunchy 0.2.4".into(),
                },
                "`crunchy 0.2.4` has no checksum in Cargo.lock",
            ),
            (
                Error::Input {
                    code: "protected-build-package-owner-missing",
                    reason: "crunchy 0.2.4".into(),
                },
                "internal error: rawr lost track of a build input \
                 (`protected-build-package-owner-missing`): crunchy 0.2.4. This is a rawr bug",
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(error.to_string(), expected);
        }
    }
}
