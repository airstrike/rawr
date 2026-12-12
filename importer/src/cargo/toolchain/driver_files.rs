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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Component, Path, PathBuf};

    /// `path` with its `.` and `..` components folded, as the compiler reads it.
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

    /// Every file a driver source names through `#[path = "…"]` is one the
    /// carried package holds, so a driver built for another nightly from the
    /// carried files compiles as it does from the checkout.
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
            "not carried for other nightlies: {missing:?}"
        );
    }
}
