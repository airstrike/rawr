//! The `rawr-units` records of a build directory rawr builds in: one per
//! workspace whose builds use it, naming the units its last build used and
//! the units rawr's builds made there. A build directory in an env is
//! rawr's alone, and it lives while a live record names it (D1153.6). A
//! record whose workspace is gone names nothing. Nothing goes by age
//! (D986).

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::BuildDir;

/// What one workspace's last build in a build directory named, and the
/// units rawr's builds made there that are still on disk.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Record {
    version: u32,
    workspace: PathBuf,
    named: BTreeSet<String>,
    made: BTreeSet<String>,
}

/// The records' format. A record of another is read as gone. Version 1
/// counted a project's path package reached through the runner's links
/// among what rawr made (#1777).
const VERSION: u32 = 2;

/// Where the records live in a build directory.
const DIRECTORY: &str = "rawr-units";

impl Record {
    /// The record of a build of the workspace `workspace`, whose manifest
    /// keeps it live, that named the units `named`, and of the units
    /// rawr's builds made, `made`, each by its hash.
    #[must_use]
    pub const fn new(workspace: PathBuf, named: BTreeSet<String>, made: BTreeSet<String>) -> Self {
        Self {
            version: VERSION,
            workspace,
            named,
            made,
        }
    }

    /// The record at `path`. `None` when it is absent, unreadable or of
    /// another format.
    #[must_use]
    pub fn read(path: &Path) -> Option<Self> {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .filter(|record| record.version == VERSION)
    }

    /// Keep the record at `path`, in place of what was there, through a
    /// file of this process's beside it.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec(self).map_err(io::Error::other)?;
        let staged = path.with_extension(format!("json.{}", std::process::id()));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&staged, bytes)?;
        fs::rename(&staged, path).inspect_err(|_| drop(fs::remove_file(&staged)))
    }

    /// The workspace whose build the record is.
    #[must_use]
    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    /// The units the build named.
    #[must_use]
    pub const fn named(&self) -> &BTreeSet<String> {
        &self.named
    }

    /// The units rawr's builds made.
    #[must_use]
    pub const fn made(&self) -> &BTreeSet<String> {
        &self.made
    }

    /// Whether the record's workspace is still there.
    #[must_use]
    pub fn is_live(&self) -> bool {
        self.workspace.join("Cargo.toml").is_file()
    }
}

/// The directory of the records in the build directory `build`.
#[must_use]
pub fn directory(build: &Path) -> PathBuf {
    build.join(DIRECTORY)
}

/// The records in the build directory `build` of this format whose
/// workspaces are still there, with their file names.
pub fn live(build: &Path) -> impl Iterator<Item = (String, Record)> {
    fs::read_dir(directory(build))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let record = Record::read(&entry.path()).filter(Record::is_live)?;
            Some((entry.file_name().to_str()?.to_owned(), record))
        })
}

/// Whether a live record in the build directory `build` names any unit
/// there.
#[must_use]
pub fn named_any(build: &Path) -> bool {
    live(build).next().is_some()
}

/// Remove the record `file` from every other generation of `build`'s env
/// with `build`'s profile: they differ from it only in the compiler or the
/// rustflags, and the build that wrote `file` in `build` supersedes them. A
/// generation of another profile keeps it.
pub fn supersede(build: &BuildDir, file: &str) {
    let Some(generation) = build.generation() else {
        return;
    };
    for other in build.siblings() {
        let superseded = other
            .generation()
            .is_some_and(|other| other.profile() == generation.profile());
        if other != *build && superseded {
            drop(fs::remove_file(directory(other.as_path()).join(file)));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;

    use super::Record;
    use crate::env::{BuildDir, Env, Generation};

    /// A record round-trips through its file and is live while its
    /// workspace's manifest is there; a generation of the same profile
    /// loses it to a newer one, and one of another profile keeps it.
    #[test]
    fn a_record_is_live_with_its_workspace_and_superseded_within_its_profile() {
        let root = std::env::temp_dir().join(format!("rawr-env-units-{}", std::process::id()));
        drop(fs::remove_dir_all(&root));
        let workspace = root.join("app");
        fs::create_dir_all(&workspace).unwrap();
        let env = Env::global(&root);
        let build = |commit: &str, profile: &str| {
            BuildDir::new(&env, &Generation::new(commit, &[], profile)).unwrap()
        };
        let (old, new, other) = (build("a", "check"), build("b", "check"), build("a", "dev"));
        let record = Record::new(
            workspace.clone(),
            BTreeSet::from(["0123456789abcdef".to_owned()]),
            BTreeSet::new(),
        );
        for build in [&old, &new, &other] {
            record
                .write(&super::directory(build.as_path()).join("app.json"))
                .unwrap();
        }
        assert!(
            !super::named_any(new.as_path()),
            "no manifest, no live record"
        );
        fs::write(workspace.join("Cargo.toml"), "[package]\n").unwrap();
        let live: Vec<_> = super::live(new.as_path()).collect();
        assert_eq!(live, [("app.json".to_owned(), record)]);
        super::supersede(&new, "app.json");
        assert!(!super::named_any(old.as_path()));
        assert!(super::named_any(new.as_path()) && super::named_any(other.as_path()));
        fs::remove_dir_all(root).unwrap();
    }
}
