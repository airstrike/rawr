use std::io;
use std::path::PathBuf;

/// What keeps an env's files or Cargo from doing what was asked.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A file of the env or the project could not be read or written.
    #[error("cannot {operation} `{}`: {source}", path.display())]
    Io {
        operation: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    /// Cargo could not be started.
    #[error("cannot run cargo to lock the dependencies: {0}")]
    Spawn(#[source] io::Error),
    /// Cargo ran and could not lock the dependencies. The text is its own.
    #[error("cargo could not lock the dependencies:\n{0}")]
    Update(Box<str>),
}

impl Error {
    pub(super) fn io(operation: &'static str, path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            operation,
            path: path.into(),
            source,
        }
    }
}
