//! Recorded unit tables, one per selected crate (`engine::Table`). A table's
//! key is the crate alone: its package, its unit's key (which covers its
//! features, profile, target and its dependencies' keys), the compiler and
//! the extraction's formats. Never the demand or the probe's aliases, so
//! any program that reaches the crate reads it. A crate from a registry or
//! a git commit cannot change under its key; any other crate's key takes
//! its crate hash too, which an edit to it or to its dependencies changes.
//!
//! The importer names the key of each crate it shares per machine
//! (`extract::shared`) in `keys.json`, by unit correlation; such a crate's
//! table is kept under that key, which the importer publishes, and a
//! settled one is read where the importer names it, with no copy here.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::engine::{self, Memo, Root, Table};
use super::{Invocation, PROTOCOL_SCHEMA};

pub(super) struct Tables {
    directory: PathBuf,
    /// Shared keys by unit correlation, as the importer named them.
    shared: BTreeMap<String, Shared>,
    /// Whether the probe extracts every crate of its plan, rather than the
    /// few the importer narrowed it to: only then does it retire the
    /// tables it did not ask for ([`Self::prune`]).
    whole: bool,
}

/// A crate's key as the importer named it (`extract::shared`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shared {
    key: String,
    /// The crate's closure reaches a path package: its key leaves its
    /// sources out, so its crate hash still says which build its table
    /// came from.
    local: bool,
    /// Where the crate's settled table is, read in place when this
    /// directory holds none of its own.
    #[serde(default)]
    table: Option<PathBuf>,
}

/// What a table holds, beside it in `<key>.served`: the demands of one
/// session it was made from alone. A table with no such record, as one
/// read from rawr's home, holds units of demands nobody here knows.
#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Served {
    session: String,
    demand: BTreeSet<engine::Demanded>,
    whole: bool,
}

impl Served {
    pub(super) fn new(session: &str, demand: &[engine::Demanded], memo: &Memo) -> Self {
        Self {
            session: session.to_owned(),
            demand: demand.iter().cloned().collect(),
            whole: memo.whole,
        }
    }

    /// This record with `other`'s demands too, when both are of one
    /// session.
    pub(super) fn merged(mut self, other: &Self) -> Option<Self> {
        (self.session == other.session).then(|| {
            self.demand.extend(other.demand.iter().cloned());
            self.whole |= other.whole;
            self
        })
    }
}

/// Beside a table, what it holds.
const SERVED: &str = "served";

/// The importer's shared keys, beside the tables.
const KEYS: &str = "keys.json";

impl Tables {
    /// The tables in `directory`, for a probe of the whole plan when
    /// `whole`, else of some of its crates.
    pub(super) fn open(directory: &Path, whole: bool) -> Result<Self, String> {
        fs::create_dir_all(directory)
            .map_err(|error| format!("failed to create the extraction table directory: {error}"))?;
        let shared = fs::read(directory.join(KEYS))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Ok(Self {
            directory: directory.to_path_buf(),
            shared,
            whole,
        })
    }

    /// What `key`'s table holds, when it was made from known demands alone.
    pub(super) fn served(&self, key: &str) -> Option<Served> {
        let bytes = fs::read(self.directory.join(format!("{key}.{SERVED}"))).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Whether `demand` in `session` strictly grows every demand `key`'s
    /// own table was made from: the table cannot answer it, and a live walk
    /// of it records every unit the table holds, so the table is neither
    /// read nor merged. A settled table the importer names is still merged
    /// ([`Tables::settled`]): another project's demand may have grown it.
    pub(super) fn outgrown(
        &self,
        key: &str,
        session: &str,
        demand: &[engine::Demanded],
        used: &mut Vec<String>,
    ) -> bool {
        let Some(served) = self.served(key) else {
            return false;
        };
        let demand = demand.iter().collect::<BTreeSet<_>>();
        let outgrown = served.session == session
            && !served.whole
            && served.demand.len() < demand.len()
            && served.demand.iter().all(|path| demand.contains(path));
        if outgrown {
            used.push(key.to_owned());
        }
        outgrown
    }

    /// The key of `invocation`'s table: the importer's shared key, or this
    /// crate's own.
    pub(super) fn key_for(&self, invocation: &Invocation, crate_hash: &str) -> String {
        match self.shared.get(&invocation.unit_correlation) {
            Some(shared) => shared.key.clone(),
            None => Self::key(invocation, crate_hash),
        }
    }

    pub(super) fn key(invocation: &Invocation, crate_hash: &str) -> String {
        let mut digest = Sha256::new();
        let mut frame = |bytes: &[u8]| {
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
        };
        frame(b"rawr.extract.table/v1");
        frame(&engine::TABLE_SCHEMA.to_le_bytes());
        frame(&PROTOCOL_SCHEMA.to_le_bytes());
        let package = &invocation.package;
        for value in [
            &invocation.compiler_commit,
            &invocation.host,
            &invocation.selected_target,
            &package.cargo_id,
            &package.name,
            &package.version,
            &package.source,
            &invocation.unit_key,
            &invocation.target,
            &invocation.target_kind,
            &invocation.crate_name,
            &invocation.edition,
            &invocation.profile,
            &invocation.artifact.profile,
        ] {
            frame(value.as_bytes());
        }
        for list in [
            &invocation.dependencies,
            &invocation.target_kinds,
            &invocation.crate_types,
            &invocation.features,
        ] {
            frame(&(list.len() as u64).to_le_bytes());
            for value in list {
                frame(value.as_bytes());
            }
        }
        if !immutable(&invocation.package.source) {
            frame(crate_hash.as_bytes());
        }
        engine::hex(&digest.finalize())
    }

    /// The crate's recorded units, when a table of this format for this very
    /// crate is kept: the driver's own, with the settled one the importer
    /// names, which another project's demand may have grown since (#1665).
    /// A table that fails to read is extracted again. The key of a crate
    /// from registries and commits alone names the crate
    /// (`extract::shared`), so its table holds whichever nightly artifact
    /// it came from: another project's build of the same crate gives
    /// another crate hash (#672).
    pub(super) fn load(
        &self,
        key: &str,
        root: &Root,
        crate_hash: &str,
        used: &mut Vec<String>,
    ) -> Option<Memo> {
        used.push(key.to_owned());
        let own = self.read(&self.directory.join(key), key, root, crate_hash);
        match (own, self.settled(key, root, crate_hash)) {
            (Some(mut own), Some(settled)) => {
                own.absorb(&settled);
                Some(own)
            }
            (own, settled) => own.or(settled),
        }
    }

    /// The settled table the importer names for `key`, read in place.
    pub(super) fn settled(&self, key: &str, root: &Root, crate_hash: &str) -> Option<Memo> {
        let shared = self.shared.values().find(|shared| shared.key == key)?;
        self.read(shared.table.as_ref()?, key, root, crate_hash)
    }

    fn read(&self, path: &Path, key: &str, root: &Root, crate_hash: &str) -> Option<Memo> {
        let table: Table = super::sidecar::read(&fs::read(path).ok()?).ok()?;
        let shared = self
            .shared
            .values()
            .any(|shared| shared.key == key && !shared.local);
        (table.schema == engine::TABLE_SCHEMA
            && table.root == *root
            && (shared || table.crate_hash == crate_hash))
            .then(|| Memo::from_table(table))
            .flatten()
    }

    /// Keep a crate's table, replacing the one kept before, with what it
    /// was made from when that is known. Failure only costs a later
    /// extraction.
    pub(super) fn store(
        &self,
        key: &str,
        root: &Root,
        crate_hash: &str,
        memo: &Memo,
        served: Option<Served>,
    ) {
        let served_path = self.directory.join(format!("{key}.{SERVED}"));
        // The record goes first, so a table never outlives one that says
        // less than it holds.
        let _ = fs::remove_file(&served_path);
        let Ok(mut table) = memo.to_table(root.clone()) else {
            return;
        };
        table.crate_hash = crate_hash.to_owned();
        let temporary = self
            .directory
            .join(format!(".{key}.tmp-{}", std::process::id()));
        let written = (|| -> std::io::Result<()> {
            let mut file = std::io::BufWriter::new(fs::File::create(&temporary)?);
            serde_json::to_writer(&mut file, &table)?;
            file.flush()?;
            fs::rename(&temporary, self.directory.join(key))
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
            return;
        }
        if let Some(served) = served
            && let Ok(bytes) = serde_json::to_vec(&served)
        {
            let _ = fs::write(&served_path, bytes);
        }
    }

    /// Retire tables this run did not ask for, so the directory holds one
    /// probe's worth. A probe narrowed to some of its plan's crates retires
    /// none: the others' tables are the ones the importer's staged entries
    /// name, and retiring them left those crates with no table, probed
    /// again on their own, which retired the first ones' in turn.
    pub(super) fn prune(&self, used: &[String]) {
        if !self.whole {
            return;
        }
        let Ok(entries) = fs::read_dir(&self.directory) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let key = name
                .strip_suffix(&format!(".{SERVED}"))
                .or_else(|| name.strip_suffix(".scripts"))
                .unwrap_or(name);
            if key.len() == 64
                && key
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                && !used.iter().any(|used| used == key)
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// A source whose contents its name fixes: a registry's package, or a git
/// dependency at its commit.
fn immutable(source: &str) -> bool {
    source.starts_with("registry+")
        || source.starts_with("sparse+")
        || (source.starts_with("git+")
            && source.rsplit_once('#').is_some_and(|(_, commit)| {
                commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
            }))
}

#[cfg(test)]
mod tests {
    use super::super::engine::{self, Memo, Root};
    use super::{Served, Tables, SERVED};

    fn path(segments: &[&str]) -> engine::Demanded {
        engine::Demanded {
            path: segments
                .iter()
                .map(|segment| (*segment).to_owned())
                .collect(),
            level: engine::Level::Selected,
        }
    }

    /// A probe narrowed to some of its plan's crates keeps every other
    /// crate's table in the reuse directory, as the importer's staged
    /// entries name them; a probe of the whole plan retires each table it
    /// did not ask for, with what it records beside it.
    #[test]
    fn a_narrowed_probe_keeps_other_crates_tables_and_a_whole_one_retires_them() {
        let directory = std::env::temp_dir().join(format!("rawr-pruned-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let used = "a".repeat(64);
        let other = "b".repeat(64);
        let files = [
            used.clone(),
            other.clone(),
            format!("{other}.{SERVED}"),
            format!("{other}.scripts"),
        ];
        let narrowed = Tables::open(&directory, false).unwrap();
        for file in &files {
            std::fs::write(directory.join(file), "{}").unwrap();
        }
        narrowed.prune(std::slice::from_ref(&used));
        for file in &files {
            assert!(directory.join(file).exists(), "{file} is kept");
        }
        Tables::open(&directory, true)
            .unwrap()
            .prune(std::slice::from_ref(&used));
        assert!(directory.join(&used).exists());
        for file in &files[1..] {
            assert!(!directory.join(file).exists(), "{file} is retired");
        }
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn a_grown_demand_of_one_session_outgrows_its_table_and_nothing_else_does() {
        let directory = std::env::temp_dir().join(format!("rawr-served-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let tables = Tables::open(&directory, true).unwrap();
        let key = "a".repeat(64);
        let root = Root {
            module: [0; 16],
            krate: "0".to_owned(),
        };
        let first = [path(&["iced", "run"])];
        let grown = [path(&["iced", "run"]), path(&["iced", "widget", "text"])];
        let memo = Memo::default();
        tables.store(
            &key,
            &root,
            "hash",
            &memo,
            Some(Served::new("s", &first, &memo)),
        );
        drop(tables);
        let tables = Tables::open(&directory, true).unwrap();
        let mut used = Vec::new();
        assert!(tables.outgrown(&key, "s", &grown, &mut used));
        assert_eq!(used, std::slice::from_ref(&key));
        // The same demand replays, another session's may need what the
        // table holds, and so may a demand that drops a path.
        assert!(!tables.outgrown(&key, "s", &first, &mut used));
        assert!(!tables.outgrown(&key, "t", &grown, &mut used));
        assert!(!tables.outgrown(&key, "s", &grown[1..], &mut used));
        // A table with no record, as one read from rawr's home, is read.
        tables.store(&key, &root, "hash", &memo, None);
        drop(tables);
        let tables = Tables::open(&directory, true).unwrap();
        assert!(!directory.join(format!("{key}.{SERVED}")).exists());
        assert!(!tables.outgrown(&key, "s", &grown, &mut used));
        // Records of two sessions do not merge.
        let other = Served::new("t", &first, &memo);
        assert!(Served::new("s", &grown, &memo).merged(&other).is_none());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn the_same_crate_key_does_not_replay_answers_from_another_nightly_artifact() {
        let directory =
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tests"))
                .join(format!("rawr-artifact-table-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let tables = Tables::open(&directory, true).unwrap();
        let root = Root {
            module: [1; 16],
            krate: "same-crate".to_owned(),
        };
        let first = Memo {
            whole: true,
            ..Memo::default()
        };
        tables.store("same-key", &root, "first-build", &first, None);
        let mut used = Vec::new();
        assert!(
            tables
                .load("same-key", &root, "first-build", &mut used)
                .unwrap()
                .whole
        );
        assert!(tables
            .load(
                "same-key",
                &root,
                "changed-cfg-or-generated-source",
                &mut used
            )
            .is_none());
        // Newly extracted answers replace the old artifact; they cannot
        // merge its previous whole-crate inventory into the new one.
        tables.store(
            "same-key",
            &root,
            "changed-cfg-or-generated-source",
            &Memo::default(),
            None,
        );
        assert!(
            !tables
                .load(
                    "same-key",
                    &root,
                    "changed-cfg-or-generated-source",
                    &mut used
                )
                .unwrap()
                .whole
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// The key of a crate from registries and git commits names the crate,
    /// so its table replays whichever project's nightly build of the crate
    /// it came from; a path closure's still needs its own build (#672).
    #[test]
    fn a_shared_crate_table_replays_another_projects_nightly_artifact() {
        let directory =
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tests"))
                .join(format!("rawr-shared-table-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let shared = "a".repeat(64);
        let local = "b".repeat(64);
        std::fs::write(
            directory.join(super::KEYS),
            serde_json::json!({
                "shared": { "key": shared, "local": false },
                "local": { "key": local, "local": true },
            })
            .to_string(),
        )
        .unwrap();
        let tables = Tables::open(&directory, true).unwrap();
        let root = Root {
            module: [2; 16],
            krate: "crate".to_owned(),
        };
        let memo = Memo {
            whole: true,
            ..Memo::default()
        };
        let mut used = Vec::new();
        for key in [&shared, &local] {
            tables.store(key, &root, "first-project", &memo, None);
        }
        assert!(tables
            .load(&shared, &root, "second-project", &mut used)
            .is_some_and(|memo| memo.whole));
        assert!(tables
            .load(&local, &root, "second-project", &mut used)
            .is_none());
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// A settled table the importer names is read where it settled, with
    /// no copy beside the driver's own. One the driver wrote comes first,
    /// and the settled one's answers join it: another project's demand may
    /// have grown it (#1665).
    #[test]
    fn a_named_settled_table_is_read_in_place_and_joins_the_drivers_own() {
        let directory =
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tests"))
                .join(format!("rawr-named-table-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let extraction = directory.join("extraction");
        let settled = directory.join("settled");
        let key = "c".repeat(64);
        let root = Root {
            module: [3; 16],
            krate: "crate".to_owned(),
        };
        let answered = |segment: &str| {
            let mut memo = Memo::default();
            memo.segments.insert(segment.to_owned(), None);
            memo
        };
        Tables::open(&settled, true).unwrap().store(
            &key,
            &root,
            "hash",
            &answered("settled"),
            None,
        );
        std::fs::create_dir_all(&extraction).unwrap();
        std::fs::write(
            extraction.join(super::KEYS),
            serde_json::json!({
                "shared": { "key": key, "local": false, "table": settled.join(&key) },
            })
            .to_string(),
        )
        .unwrap();
        let tables = Tables::open(&extraction, true).unwrap();
        let mut used = Vec::new();
        let segments = |memo: Memo| memo.segments.into_keys().collect::<Vec<_>>();
        assert_eq!(
            segments(tables.load(&key, &root, "hash", &mut used).unwrap()),
            ["settled"]
        );
        assert!(!extraction.join(&key).exists());
        tables.store(&key, &root, "hash", &answered("own"), None);
        assert_eq!(
            segments(tables.load(&key, &root, "hash", &mut used).unwrap()),
            ["own", "settled"]
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
}
