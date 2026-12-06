//! The failure of an operation that compiles source and runs it.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::resolve::compile;
use rawr_runtime::{diagnostic, EvalAltResult};

/// Why compiling source and running it failed: the compile's failure, the
/// run's, or the source's when it can't be read or named.
#[must_use]
pub enum Error {
    /// The source failed to compile.
    Compile(compile::Error),
    /// The compiled program failed as it ran.
    Evaluation(Box<EvalAltResult>),
    /// The source file at `path` couldn't be read.
    Read {
        /// The file.
        path: PathBuf,
        /// Why it couldn't be read.
        source: io::Error,
    },
    /// The source's name can't name it in a report.
    Source(diagnostic::Error),
}

impl From<compile::Error> for Error {
    fn from(error: compile::Error) -> Self {
        Self::Compile(error)
    }
}

impl From<Box<EvalAltResult>> for Error {
    fn from(error: Box<EvalAltResult>) -> Self {
        Self::Evaluation(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Compile(error) => fmt::Display::fmt(error, f),
            Self::Evaluation(error) => fmt::Display::fmt(error, f),
            Self::Read { path, source } => {
                write!(f, "Cannot read script file '{}': {source}", path.display())
            }
            Self::Source(error) => fmt::Display::fmt(error, f),
        }
    }
}

/// A compile failure prints as rustc prints it when the compiler kept its
/// source, so `fn main() -> Result<(), Error>` shows rustc's report.
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Compile(error) => fmt::Debug::fmt(error, f),
            Self::Evaluation(error) => fmt::Debug::fmt(error, f),
            Self::Read { path, source } => f
                .debug_struct("Read")
                .field("path", path)
                .field("source", source)
                .finish(),
            Self::Source(error) => fmt::Debug::fmt(error, f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Compile(error) => Some(error),
            Self::Evaluation(error) => Some(&**error),
            Self::Read { source, .. } => Some(source),
            Self::Source(error) => Some(error),
        }
    }
}

impl Error {
    /// The source file at `path` couldn't be read, for `source`.
    pub(crate) fn read(path: &Path, source: io::Error) -> Self {
        Self::Read {
            path: path.to_path_buf(),
            source,
        }
    }

    /// The compile's failure, when the source failed to compile.
    #[must_use]
    pub const fn compile(&self) -> Option<&compile::Error> {
        match self {
            Self::Compile(error) => Some(error),
            _ => None,
        }
    }

    /// The run's failure, when the compiled program failed as it ran.
    #[must_use]
    pub fn evaluation(&self) -> Option<&EvalAltResult> {
        match self {
            Self::Evaluation(error) => Some(error),
            _ => None,
        }
    }
}
