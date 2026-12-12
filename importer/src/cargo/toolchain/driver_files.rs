//! The files that `rawr-import-driver` is built from.
//!
//! An installed rawr-import has no checkout. Copies of these files are
//! embedded in it when `rawr-host-sources` is built. At startup the files are
//! digested from the embedded copies or from the checkout, and the digest is
//! part of each built driver's key in `toolchain/driver.rs`. The embedding and
//! the digest both use this list. A driver built from the embedded copies is
//! therefore stored under the key that the digest gives.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The driver's build script, its sources and the library files included in
/// it. Each path is relative to the importer's directory. The root lockfile
/// is in `LOCK`.
pub const SOURCES: [&str; 12] = [
    "driver/build.rs",
    "driver/src",
    "vocabulary/src/api/segment.rs",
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

/// The path of the root lockfile relative to the importer's directory.
pub const LOCK: &str = "../Cargo.lock";

/// Returns each driver file under `importer` with its path in the embedded
/// copy. The root lockfile is included, and the entries are sorted by that
/// path.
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

/// Returns `path` relative to `root` as UTF-8. Fails when `path` is not below
/// `root` or is not valid UTF-8.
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

/// Adds every file below `directory` to `files`. Hidden files and directories
/// are skipped.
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Component, Path, PathBuf};

    /// Returns `path` with its `.` and `..` components removed.
    fn normal(path: &Path) -> PathBuf {
        let mut folded = PathBuf::new();
        for component in path.components() {
            match component {
                Component::ParentDir => {
                    folded.pop();
                }
                Component::CurDir => {}
                other => folded.push(other),
            }
        }
        folded
    }

    /// Every file that a `#[path = "…"]` attribute in the driver's sources
    /// refers to must be in the embedded copy. Otherwise the driver for
    /// another nightly can't be built from that copy.
    #[test]
    fn every_file_a_driver_source_names_by_path_is_carried() {
        let importer = Path::new(env!("CARGO_MANIFEST_DIR"));
        let carried = super::entries(importer)
            .expect("the driver's files are listed")
            .into_iter()
            .map(|(_, path)| normal(&path))
            .collect::<BTreeSet<_>>();
        let mut sources = Vec::new();
        super::collect(&importer.join("driver/src"), &mut sources)
            .expect("the driver's sources are read");
        let mut missing = Vec::new();
        for source in sources
            .iter()
            .filter(|path| path.extension().is_some_and(|e| e == "rs"))
        {
            let text = std::fs::read_to_string(source).expect("a driver source reads");
            for line in text.lines() {
                let Some(rest) = line.trim().strip_prefix("#[path = \"") else {
                    continue;
                };
                let Some((named, _)) = rest.split_once('"') else {
                    continue;
                };
                let directory = source.parent().expect("a source has a directory");
                let target = normal(&directory.join(named));
                if !carried.contains(&target) {
                    missing.push(target);
                }
            }
        }
        assert!(
            missing.is_empty(),
            "missing from the embedded copy: {missing:?}"
        );
    }
}
