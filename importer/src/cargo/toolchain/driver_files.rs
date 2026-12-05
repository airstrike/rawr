//! The files a `rawr-import-driver` is built from, for build scripts only.
//!
//! `importer/build.rs` digests them, which keys the drivers rawr-import
//! builds (`toolchain/driver.rs`), and `rawr-host-sources` carries them for
//! an installed binary, which has no checkout to read them from. Both read
//! this one list, so a driver built from the carried files is the one its
//! key names.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

/// The files the driver compiles, relative to the importer's directory.
/// The root lockfile, which pins its dependencies, comes with them.
pub const SOURCES: [&str; 12] = [
    "build.rs",
    "src/driver.rs",
    "src/driver",
    "src/expand/request.rs",
    "src/record.rs",
    "src/extract/engine.rs",
    "src/extract/engine",
    "src/extract/protocol/attempt.rs",
    "src/extract/sidecar.rs",
    "src/cargo/toolchain/driver_files.rs",
    "src/cargo/toolchain/host.rs",
    "src/cargo/toolchain/window.rs",
];

/// Each driver file under the importer at `importer`, named as the driver's
/// package holds it, in name order, with the root lockfile. Cargo reruns
/// the calling build script when any of them changes.
pub fn entries(importer: &Path) -> Result<Vec<(String, PathBuf)>, Box<dyn Error>> {
    let mut files = Vec::new();
    for source in SOURCES {
        let path = importer.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        if path.is_dir() {
            collect(&path, &mut files)?;
        } else {
            files.push(path);
        }
    }
    let lock = importer.join("../Cargo.lock").canonicalize()?;
    println!("cargo:rerun-if-changed={}", lock.display());
    let mut entries = files
        .iter()
        .map(|path| {
            Ok((
                format!("importer/{}", relative(importer, path)?),
                path.clone(),
            ))
        })
        .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
    entries.push(("Cargo.lock".to_owned(), lock));
    entries.sort();
    Ok(entries)
}

/// `path` below `root`, as UTF-8.
pub fn relative(root: &Path, path: &Path) -> Result<String, Box<dyn Error>> {
    Ok(path
        .strip_prefix(root)?
        .to_str()
        .ok_or("non-UTF-8 host path")?
        .to_owned())
}

/// Every file below `directory` into `files`, leaving out hidden ones.
pub fn collect(directory: &Path, files: &mut Vec<PathBuf>) -> Result<(), Box<dyn Error>> {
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
