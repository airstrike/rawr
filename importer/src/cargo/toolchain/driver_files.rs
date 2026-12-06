//! The files a `rawr-import-driver` is built from.
//!
//! `rawr-host-sources` carries them for an installed binary, which has no
//! checkout to read them from, and the library digests them when it starts
//! (`toolchain/driver.rs`), from the carried files or from its checkout,
//! which keys the drivers it builds. Both read this one list, so a driver
//! built from the carried files is the one its key names.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The files the driver compiles, relative to the importer's directory: its
/// package's build script and sources, and the library's files it shares.
/// The root lockfile, which pins its dependencies, comes with them.
pub const SOURCES: [&str; 11] = [
    "driver/build.rs",
    "driver/src",
    "vocabulary/src/expand/request.rs",
    "model/src/record.rs",
    "model/src/uses.rs",
    "src/extract/engine.rs",
    "src/extract/engine",
    "src/extract/protocol/attempt.rs",
    "src/extract/sidecar.rs",
    "src/cargo/toolchain/host.rs",
    "src/cargo/toolchain/window.rs",
];

/// The root lockfile, relative to the importer's directory.
pub const LOCK: &str = "../Cargo.lock";

/// Each driver file under the importer at `importer`, named as the carried
/// package holds it, in name order, with the root lockfile.
pub fn entries(importer: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    for source in SOURCES {
        let path = importer.join(source);
        if path.is_dir() {
            collect(&path, &mut files)?;
        } else {
            files.push(path);
        }
    }
    let mut entries = files
        .iter()
        .map(|path| {
            Ok((
                format!("importer/{}", relative(importer, path)?),
                path.clone(),
            ))
        })
        .collect::<io::Result<Vec<_>>>()?;
    entries.push(("Cargo.lock".to_owned(), importer.join(LOCK)));
    entries.sort();
    Ok(entries)
}

/// `path` below `root`, as UTF-8.
pub fn relative(root: &Path, path: &Path) -> io::Result<String> {
    path.strip_prefix(root)
        .ok()
        .and_then(Path::to_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{} is not a UTF-8 path below {}",
                    path.display(),
                    root.display()
                ),
            )
        })
}

/// Every file below `directory` into `files`, leaving out hidden ones.
pub fn collect(directory: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            collect(&path, files)?;
        } else if path.is_file() {
            files.push(path);
        }
    }
    Ok(())
}
