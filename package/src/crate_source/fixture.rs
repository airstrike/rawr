//! The crossing fixture's workspace, copied for a test that reads it with
//! `cargo metadata`: its root manifest and every package its path
//! dependencies reach, read from their manifests.

use std::path::{Path, PathBuf};

use toml_edit::Document;

/// The crossing fixture's directory.
pub(crate) fn crossing() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("import-cli/tests/fixtures/crossing")
}

/// Copies the crossing fixture's root manifest to `root`, with each
/// package its path dependencies reach, at the same places.
pub(crate) fn copy_crossing(root: &Path) {
    let source = std::fs::canonicalize(crossing()).expect("the crossing fixture exists");
    copy(&source.join("Cargo.toml"), &root.join("Cargo.toml"));
    let mut pending = dependencies(&source);
    let mut copied = Vec::new();
    while let Some(package) = pending.pop() {
        if copied.contains(&package) {
            continue;
        }
        let relative = package
            .strip_prefix(&source)
            .expect("a crossing package lives in the fixture's directory");
        copy(&package, &root.join(relative));
        pending.extend(dependencies(&package));
        copied.push(package);
    }
}

/// The directories of the path dependencies `package`'s manifest names.
fn dependencies(package: &Path) -> Vec<PathBuf> {
    let text = std::fs::read_to_string(package.join("Cargo.toml")).unwrap();
    let manifest = Document::parse(text.as_str()).unwrap();
    let Some(table) = manifest
        .get("dependencies")
        .and_then(|item| item.as_table_like())
    else {
        return Vec::new();
    };
    table
        .iter()
        .filter_map(|(_, item)| item.get("path")?.as_str().map(str::to_owned))
        .map(|path| std::fs::canonicalize(package.join(path)).expect("a path dependency exists"))
        .collect()
}

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            copy(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        std::fs::copy(from, to).unwrap_or_else(|error| panic!("{}: {error}", from.display()));
    }
}
