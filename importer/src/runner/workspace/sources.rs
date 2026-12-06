//! Where the generated runner's files are in its workspace, and how they
//! are written there.

use super::member;

/// The runner's manifest, and each member's under its directory.
pub const MANIFEST_PATH: &str = "Cargo.toml";
/// The runner's lock.
pub const LOCK_PATH: &str = "Cargo.lock";
/// The runner's build script, and the base's under its directory.
pub const BUILD_PATH: &str = "build.rs";
/// The runner's crate root.
pub const SOURCE_PATH: &str = "src/main.rs";
/// A member's crate root, under its directory.
pub const LIBRARY_PATH: &str = "src/lib.rs";
/// The runner's adapter table and structural rows, which its module
/// includes, and a grown piece takes whole with its own modules' lines
/// (D1149).
pub const TABLES_PATH: &str = "src/rawr_tables.rs";
/// The digests the structural rows name, which the tables read beside them
/// and a grown piece takes with them.
pub const TABLE_DIGESTS_PATH: &str = "src/rawr_tables.digests";
/// The extension of the blob of digests beside a generated file.
pub const DIGESTS_EXTENSION: &str = "digests";
/// The directory of the runner's own files that name the program (#1793),
/// as its module, whose name no program spells.
pub const PROGRAM_DIRECTORY: &str = "src/__rawr_program";
/// The facade plan the runner's module includes as bytes.
pub const BINDINGS_PATH: &str = "src/imported_bindings.bin";

/// Whether `name` is one path segment: no separator and no dot.
fn plain_segment(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', '.'])
}

/// Whether `path` is where a generated source may be: the facade plan, a
/// `.rs` file or a blob of a table's digests in the runner's `src` or its
/// program's directory, or a member's manifest, build script, `.rs` file or
/// blob of digests in its `src` (`member`).
pub fn is_generated_source(path: &str) -> bool {
    let file = |name: &str| {
        name.strip_suffix(".rs")
            .or_else(|| name.strip_suffix(DIGESTS_EXTENSION)?.strip_suffix('.'))
            .is_some_and(plain_segment)
    };
    let source = |path: &str| path.strip_prefix("src/").is_some_and(file);
    let program = path
        .strip_prefix(PROGRAM_DIRECTORY)
        .and_then(|path| path.strip_prefix('/'))
        .is_some_and(file);
    if path == BINDINGS_PATH || source(path) || program {
        return true;
    }
    path.strip_prefix(member::DIRECTORY)
        .and_then(|path| path.strip_prefix('/'))
        .and_then(|path| path.split_once('/'))
        .is_some_and(|(directory, file)| {
            !directory.contains(['/', '\\', '.'])
                && !directory.is_empty()
                && (file == MANIFEST_PATH || file == BUILD_PATH || source(file))
        })
}

/// Whether `path`, a generated source, is a crate's root: the runner's or a
/// member's.
pub fn is_crate_root(path: &str) -> bool {
    path == SOURCE_PATH || member::file(path) == Some(LIBRARY_PATH)
}

/// Whether `path`, a generated file, is a crate's build script: the
/// runner's or a member's.
pub fn is_build_script(path: &str) -> bool {
    path == BUILD_PATH || member::file(path) == Some(BUILD_PATH)
}

/// Whether `path`, a generated file, is a member's manifest.
pub fn is_member_manifest(path: &str) -> bool {
    member::file(path) == Some(MANIFEST_PATH)
}

/// Make `root` hold exactly `files`, writing a file only when its bytes
/// changed (an unchanged file keeps its mtime and Cargo sees it unchanged) and
/// removing generated sources no longer produced: a source of the runner's
/// or of a member's, and a member or the program's directory no longer
/// produced, whole. Returns the paths written.
pub fn sync_sources<'a>(
    root: &std::path::Path,
    files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
) -> std::io::Result<Vec<std::path::PathBuf>> {
    let mut written = Vec::new();
    let mut kept = std::collections::BTreeSet::new();
    for (path, bytes) in files {
        let target = root.join(path);
        let unchanged = std::fs::metadata(&target)
            .is_ok_and(|metadata| metadata.len() == bytes.len() as u64)
            && std::fs::read(&target).is_ok_and(|current| current == bytes);
        if !unchanged {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&target, bytes)?;
            written.push(std::path::PathBuf::from(path));
        }
        kept.insert(target);
    }
    let mut sources = vec![root.join("src")];
    let program = root.join(PROGRAM_DIRECTORY);
    if kept.iter().any(|path| path.starts_with(&program)) {
        sources.push(program);
    } else if program.is_dir() {
        std::fs::remove_dir_all(&program)?;
    }
    for entry in std::fs::read_dir(root.join(member::DIRECTORY))
        .into_iter()
        .flatten()
        .flatten()
    {
        let directory = entry.path();
        if kept.iter().any(|path| path.starts_with(&directory)) {
            sources.push(directory.join("src"));
        } else {
            std::fs::remove_dir_all(&directory)?;
        }
    }
    for directory in sources {
        for entry in std::fs::read_dir(directory)?.flatten() {
            let path = entry.path();
            if !kept.contains(&path) && path.extension().is_some_and(|extension| extension == "rs")
            {
                std::fs::remove_file(&path)?;
            }
        }
    }
    Ok(written)
}
