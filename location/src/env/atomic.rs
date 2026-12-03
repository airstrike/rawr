use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use super::Error;

/// Write `text` to `path` through a temporary file beside it, so a reader
/// sees the old text or the new, never part of either. The temporary file
/// is this process's and this call's alone, so two writers never share
/// one.
pub(super) fn write(path: &Path, text: &str) -> Result<(), Error> {
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let write = WRITES.fetch_add(1, Ordering::Relaxed);
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}-{write}.tmp", std::process::id()));
    fs::write(&temporary, text).map_err(|error| Error::io("write", &temporary, error))?;
    fs::rename(&temporary, path).map_err(|error| {
        drop(fs::remove_file(&temporary));
        Error::io("replace", path, error)
    })
}
