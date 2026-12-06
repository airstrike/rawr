//! Where a caller takes each runner this process builds, as ?play's image
//! and the browser's universe do: a directory named in
//! `RAWR_UNIVERSE_OUT`. Each runner `rawr-import` builds or reuses is then
//! written there as `runner` (#1752). A project's runner is written there
//! too, as `rawr run --web` takes it. Where rawr keeps the runner itself is
//! rawr's own business.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static DESTINATION: OnceLock<PathBuf> = OnceLock::new();

/// The variable that names the directory a universe runner is written to.
pub const DIRECTORY: &str = "RAWR_UNIVERSE_OUT";

/// The runner's file name in that directory.
pub const RUNNER: &str = if cfg!(windows) {
    "runner.exe"
} else {
    "runner"
};

/// Write each universe runner this process builds to `directory`, made
/// absolute here. The first call wins.
pub fn deliver_into(directory: &Path) {
    let directory = std::path::absolute(directory).unwrap_or_else(|_| directory.to_path_buf());
    let _ = DESTINATION.set(directory);
}

/// Whether a caller takes this process's runners from a directory
/// [`deliver_into`] named.
#[must_use]
pub fn delivers() -> bool {
    DESTINATION.get().is_some()
}

/// Write `built`'s runner to the directory [`deliver_into`] named, as
/// [`RUNNER`], and give its path. A process that named none writes
/// nothing. The file is replaced whole, so a reader never sees part of it.
pub fn deliver<B>(
    built: &crate::runner::Manifest<crate::runner::Built, B>,
) -> Result<Option<PathBuf>, Error> {
    let Some(directory) = DESTINATION.get() else {
        return Ok(None);
    };
    let executable = built.artifact().executable();
    replace(directory, RUNNER, |partial| {
        std::fs::copy(executable, partial).map(drop)
    })
    .map(Some)
}

/// Write `directory`'s file `name` whole with `write`, which writes a
/// partial file it is renamed from, and give its path.
fn replace(
    directory: &Path,
    name: &str,
    write: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<PathBuf, Error> {
    let path = directory.join(name);
    let partial = directory.join(format!(".{name}.{}", std::process::id()));
    let written = std::fs::create_dir_all(directory)
        .and_then(|()| write(&partial))
        .and_then(|()| std::fs::rename(&partial, &path));
    match written {
        Ok(()) => Ok(path),
        Err(source) => {
            let _ = std::fs::remove_file(&partial);
            Err(Error { path, source })
        }
    }
}

/// A universe runner that could not be written where its caller asked.
#[derive(Debug, thiserror::Error)]
#[error("cannot write the universe runner to {}", path.display())]
pub struct Error {
    path: PathBuf,
    #[source]
    source: std::io::Error,
}
