//! Compiling and authorizing a program, and why that fails.

use crate::package::Compiler;
use crate::resolve::compile;
use rawr_runtime::program;
use rawr_runtime::{Engine, Shared};
use std::error::Error as StdError;
use std::fmt;

/// A program could not be compiled into an authorized executable.
#[derive(Debug)]
pub enum Error {
    /// Source parsing, resolution, or lowering failed.
    Compilation(compile::Error),
    /// The compiled executable could not be authorized by the host engine.
    Authorization(program::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Compilation(error) => error.fmt(formatter),
            Self::Authorization(error) => error.fmt(formatter),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Compilation(error) => Some(error),
            Self::Authorization(error) => Some(error),
        }
    }
}

impl From<compile::Error> for Error {
    fn from(error: compile::Error) -> Self {
        Self::Compilation(error)
    }
}

impl From<program::Error> for Error {
    fn from(error: program::Error) -> Self {
        Self::Authorization(error)
    }
}

/// Compile `script` and authorize it with `engine`, the shared host engine
/// that compiles it.
///
/// Each call issues a fresh opaque generation even when stable program
/// metadata is identical.
///
/// # Errors
///
/// Returns the compile's failure, or the authorization's.
pub fn authority(
    engine: &Shared<Engine>,
    script: impl AsRef<str>,
) -> Result<crate::program::Authority, Error> {
    let executable = Compiler::new(engine).compile_executable(script)?;
    crate::program::Authority::new(engine, executable).map_err(Into::into)
}
