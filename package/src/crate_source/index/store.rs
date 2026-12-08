//! Each package's index, kept under rawr's home for its configuration
//! (D1120.4 and .5): a registry or git package's source never changes, so
//! its index is read once per id, features, target and index format, and
//! every program on the machine shares it. A path package's source is
//! the one being edited, so its index is read again each time.

use std::path::{Path, PathBuf};

use super::package::Package;
use crate::crate_source::located;

/// The index's format: a change to what [`Package`] holds or how it is
/// read takes a new one, so an index of an older format is never read.
/// Format 2 reads a function that only returns `impl Trait` as concrete.
/// Format 3 records whether a member is written `pub`. Format 4 records
/// whether a concrete private type is interpreted (D1143.1). Format 6
/// records whether a member takes a `self` (#2698).
pub(crate) const FORMAT: u32 = 6;

/// The index of the package at `index` of `graph`: the one `store` keeps
/// for its configuration, else read from its source and kept there. A
/// package with no library has no modules.
pub(crate) fn indexed(graph: &located::Graph, index: usize, store: Option<&Path>) -> Package {
    let Some((_, root)) = graph.library(index) else {
        return Package::default();
    };
    let read = || Package::read(root, &|file| graph.text_of(index, file));
    let package = graph.package(index);
    let (Some(store), Some(_)) = (store, package.source.as_deref()) else {
        return read();
    };
    let file = store.join(key(graph, index));
    if let Ok(bytes) = std::fs::read(&file)
        && let Ok(kept) = rmp_serde::from_slice::<Package>(&bytes)
    {
        return kept;
    }
    let package = read();
    if let Ok(bytes) = rmp_serde::to_vec(&package) {
        keep(&file, &bytes);
    }
    package
}

/// The file name of the index of the package at `index` of `graph`: its
/// name, version and a digest of its id, features, target and this
/// format.
pub(crate) fn key(graph: &located::Graph, index: usize) -> String {
    let package = graph.package(index);
    let mut features = graph.features_of(index).to_vec();
    features.sort();
    let identity = format!(
        "{FORMAT}\n{}\n{}\n{}-{}\n{}",
        package.id,
        features.join(","),
        std::env::consts::ARCH,
        std::env::consts::OS,
        super::super::built_for().unwrap_or_default(),
    );
    let digest = ahash::RandomState::with_seeds(0x7261_7772, 0x696e_6478, 0x6372_6174, 0x6573)
        .hash_one(identity);
    let name = package
        .name
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
        .collect::<String>();
    format!("{name}-{digest:016x}.index")
}

/// Writes `bytes` to `file` whole: through a file of its own beside it,
/// renamed into place, so a reader never sees a part of it. A write that
/// fails leaves the index to be read again.
pub(crate) fn keep(file: &Path, bytes: &[u8]) {
    let Some(directory) = file.parent() else {
        return;
    };
    if std::fs::create_dir_all(directory).is_err() {
        return;
    }
    let partial: PathBuf = file.with_extension(format!("{}.partial", std::process::id()));
    if std::fs::write(&partial, bytes).is_ok() && std::fs::rename(&partial, file).is_err() {
        let _ = std::fs::remove_file(&partial);
    }
}
