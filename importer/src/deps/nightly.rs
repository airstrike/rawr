//! What extraction builds leave in rawr home's nightly build directory.
//!
//! Every project's extraction builds there (D700), and only rawr builds
//! there, so every unit in it is rawr's. Each build records the units it
//! named under its key: the project, the target, the profile and which of
//! extraction's builds it is. After each build, a unit no live record names
//! goes. A record lives while its project's manifest is on disk, or the
//! project's directory for a project with no manifest, and its format is
//! this one. A start's rounds build one key several times, the first round
//! a plainer harness than the last, and every new project's start climbs
//! the same way: the record keeps what each round of one start named, and
//! the next start of the key replaces it (D986). Nothing goes by age.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::Serialize;

use super::named::Named;

/// One extraction build's key: what it builds, for which project, and the
/// start it is a round of ([`start`]).
pub(crate) struct Key<'build> {
    pub(crate) project: &'build Path,
    pub(crate) build: Build,
    pub(crate) target: &'build str,
    pub(crate) profile: &'build str,
    pub(crate) start: &'build str,
}

/// This process's start: every build it makes is a round of it.
pub(crate) fn start() -> &'static str {
    static START: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    START.get_or_init(|| {
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        format!("{}-{}", std::process::id(), since.as_nanos())
    })
}

/// Which of a project's builds in the nightly directory a build is. Each
/// one's manifest lives in a bundle of its own, so its path names no build.
#[derive(Clone, Copy)]
pub(crate) enum Build {
    /// The resolution's harness.
    Resolution,
    /// The extraction plan's build.
    Extraction,
}

/// What the last build of one key named.
#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    /// The project's manifest, or the project's directory when it has none.
    manifest: PathBuf,
    named: BTreeSet<String>,
    /// The start whose rounds named them; a record written before starts
    /// were kept has none and is replaced by the next build.
    #[serde(default)]
    start: Option<String>,
}

/// The records' format. A record of another is read as gone.
const VERSION: u32 = 1;

/// Where the records live in the nightly directory; Cargo writes no
/// dot-named entry there.
const RECORDS: &str = ".rawr-records";

/// After a successful build of `key` in `shared`, the nightly directory,
/// record what Cargo's `messages` (JSON) name and remove every unit no live
/// record names, and every incremental session but each directory's last.
/// The caller holds the directory's lock, so no other build runs there.
pub(crate) fn prune(shared: &Path, messages: &[u8], key: &Key<'_>) {
    let profiles = super::profiles(shared);
    let named = Named::read(
        &crate::cargo::messages::Messages::parse(messages),
        &profiles,
        None,
    );
    if named.is_empty() {
        return;
    }
    let records = shared.join(RECORDS);
    let manifest = key.project.join("Cargo.toml");
    let own = records.join(format!("{}.json", key.digest()));
    // An earlier round of this start named units a later round doesn't
    // build, and the next project's start builds them again.
    let mut named = named.hashes().map(str::to_owned).collect::<BTreeSet<_>>();
    if let Some(earlier) = fs::read(&own)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Record>(&bytes).ok())
        .filter(|record| record.version == VERSION)
        .filter(|record| record.start.as_deref() == Some(key.start))
    {
        named.extend(earlier.named);
    }
    let record = Record {
        version: VERSION,
        // A request may name a project directory with no manifest of its
        // own, its dependencies given one by one; the directory keeps it.
        manifest: if manifest.is_file() {
            manifest
        } else {
            key.project.to_path_buf()
        },
        named,
        start: Some(key.start.to_owned()),
    };
    let written = serde_json::to_vec(&record).is_ok_and(|bytes| {
        let staged = own.with_extension(format!("json.{}", std::process::id()));
        fs::create_dir_all(&records)
            .and_then(|()| fs::write(&staged, bytes))
            .and_then(|()| fs::rename(&staged, &own))
            .is_ok()
    });
    // Without its record this build's units would be another's to remove.
    if !written {
        return;
    }
    let mut live = BTreeSet::new();
    let (mut records_live, mut records_gone) = (0_usize, 0_usize);
    for entry in fs::read_dir(&records).into_iter().flatten().flatten() {
        let path = entry.path();
        let record = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Record>(&bytes).ok())
            .filter(|record| record.version == VERSION)
            .filter(|record| record.manifest.exists());
        match record {
            Some(record) => {
                records_live += 1;
                live.extend(record.named);
            }
            None => {
                records_gone += 1;
                let _ = fs::remove_file(&path);
            }
        }
    }
    // The crates whose units this prune removed, for a verbose run.
    let mut removed = Vec::new();
    for profile in &profiles {
        // Each live unit of a crate may have an incremental directory, which
        // no message names: a crate keeps that many, its newest.
        let mut crates = BTreeMap::<String, usize>::new();
        for directory in ["deps", ".fingerprint", "build"] {
            for entry in fs::read_dir(profile.join(directory))
                .into_iter()
                .flatten()
                .flatten()
            {
                let file = entry.file_name();
                let Some((krate, hash)) = file.to_str().and_then(super::unit_key) else {
                    continue;
                };
                if !live.contains(hash) {
                    if directory == ".fingerprint" {
                        removed.push(krate.clone());
                    }
                    remove(&entry.path());
                } else if directory == ".fingerprint" {
                    *crates.entry(krate).or_default() += 1;
                }
            }
        }
        let mut directories = BTreeMap::<String, Vec<(std::time::SystemTime, PathBuf)>>::new();
        for entry in fs::read_dir(profile.join("incremental"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            let name = entry.file_name();
            let Some((krate, _)) = name.to_str().and_then(|name| name.rsplit_once('-')) else {
                continue;
            };
            let time = fs::metadata(&path)
                .and_then(|metadata| metadata.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            directories
                .entry(krate.to_owned())
                .or_default()
                .push((time, path));
        }
        for (krate, mut found) in directories {
            found.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
            let kept = crates.get(&krate).copied().unwrap_or(0);
            for (_, path) in found.drain(kept.min(found.len())..) {
                remove(&path);
            }
            for (_, path) in &found {
                super::prune_sessions(path);
            }
        }
    }
    if crate::progress::verbose() {
        crate::progress::say(&format!(
            "rawr-import: the nightly prune after a {} build kept what {records_live} records \
             name, dropped {records_gone} records of projects that are gone, and removed \
             {} units: {}",
            key.build.name(),
            removed.len(),
            removed.join(", "),
        ));
    }
}

impl Build {
    /// How a verbose line names this build.
    const fn name(self) -> &'static str {
        match self {
            Self::Resolution => "resolution",
            Self::Extraction => "extraction",
        }
    }
}

impl Key<'_> {
    /// The record name of this key.
    fn digest(&self) -> String {
        use sha2::Digest as _;
        let mut digest = sha2::Sha256::new();
        for part in [
            self.project.as_os_str().as_encoded_bytes(),
            self.build.name().as_bytes(),
            self.target.as_bytes(),
            self.profile.as_bytes(),
        ] {
            digest.update((part.len() as u64).to_le_bytes());
            digest.update(part);
        }
        digest.finalize()[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

fn remove(path: &Path) {
    let _ = if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    /// A checked unit of `name`, its rmeta and fingerprint.
    fn unit(profile: &Path, name: &str, digit: char) -> [PathBuf; 2] {
        let hash: String = std::iter::repeat_n(digit, 16).collect();
        let rmeta = profile.join(format!("deps/lib{name}-{hash}.rmeta"));
        fs::write(&rmeta, b"").unwrap();
        let fingerprint = profile.join(format!(".fingerprint/{name}-{hash}"));
        fs::create_dir_all(&fingerprint).unwrap();
        [rmeta, fingerprint]
    }

    fn messages(units: &[&[PathBuf; 2]]) -> String {
        let lines: Vec<String> = units
            .iter()
            .map(|unit| {
                format!(
                    r#"{{"reason":"compiler-artifact","fresh":false,"filenames":["{}"]}}"#,
                    unit[0].display()
                )
            })
            .collect();
        lines.join("\n")
    }

    /// Two projects' extractions share the nightly directory. A unit goes
    /// once no live project's last build names it, and a project whose
    /// manifest is gone names nothing.
    #[test]
    fn the_nightly_directory_keeps_what_live_projects_last_named() {
        let root = crate::store::TestProject::new("rawr-deps-nightly");
        let shared = root.path().join("nightly");
        let profile = shared.join("aarch64-apple-darwin/debug");
        for directory in ["deps", ".fingerprint", "build", "incremental"] {
            fs::create_dir_all(profile.join(directory)).unwrap();
        }
        let (first, second) = (root.path().join("a"), root.path().join("b"));
        for project in [&first, &second] {
            fs::create_dir_all(project.join("target")).unwrap();
            fs::write(project.join("Cargo.toml"), b"").unwrap();
        }
        // Each build here is a start of its own.
        let starts = std::cell::Cell::new(0);
        let prune = |project: &Path, named: &[&[PathBuf; 2]]| {
            starts.set(starts.get() + 1);
            let start = format!("start-{}", starts.get());
            let key = super::Key {
                project,
                build: super::Build::Resolution,
                target: "aarch64-apple-darwin",
                profile: "dev",
                start: &start,
            };
            super::prune(&shared, messages(named).as_bytes(), &key);
        };
        let syn = unit(&profile, "syn", 'a');
        let serde = unit(&profile, "serde", 'b');
        let unrecorded = unit(&profile, "serde", 'c');
        let harness = unit(&profile, "harness", 'd');
        let incremental = |name: &str| {
            let path = profile.join(format!("incremental/harness-{name}"));
            fs::create_dir_all(&path).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
            path
        };
        let (old, new) = (incremental("old"), incremental("new"));
        let session = |name: &str| {
            let path = new.join(name);
            fs::create_dir_all(&path).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
            path
        };
        let (earlier, last) = (session("s-a-1-x"), session("s-b-2-y"));
        let exists = |unit: &[PathBuf; 2]| unit.iter().all(|path| path.exists());

        prune(&first, &[&syn, &serde, &harness]);
        assert!(exists(&syn) && exists(&serde) && exists(&harness));
        assert!(!exists(&unrecorded), "no record names it");
        assert!(
            new.exists() && !old.exists(),
            "one harness unit, its newest directory"
        );
        assert!(
            last.exists() && !earlier.exists(),
            "the directory's last session"
        );

        // The second project names serde alone; syn stays the first's.
        prune(&second, &[&serde]);
        assert!(exists(&syn) && exists(&serde));
        // The first project's next build supersedes syn.
        let syn_next = unit(&profile, "syn", 'e');
        prune(&first, &[&syn_next, &serde, &harness]);
        assert!(!exists(&syn) && exists(&syn_next));
        // Once the first project is gone, only the second's units stay.
        fs::remove_file(first.join("Cargo.toml")).unwrap();
        prune(&second, &[&serde]);
        assert!(!exists(&syn_next) && !exists(&harness) && exists(&serde));
        assert!(!new.exists(), "no harness unit is left");
        assert_eq!(
            fs::read_dir(shared.join(super::RECORDS)).unwrap().count(),
            1
        );
        // A project with no manifest keeps its units while its directory
        // is there.
        let unmanifested = root.path().join("c");
        fs::create_dir_all(&unmanifested).unwrap();
        let toml = unit(&profile, "toml", 'f');
        prune(&unmanifested, &[&toml]);
        prune(&second, &[&serde]);
        assert!(exists(&toml) && exists(&serde));
        fs::remove_dir_all(&unmanifested).unwrap();
        prune(&second, &[&serde]);
        assert!(!exists(&toml) && exists(&serde));
    }

    /// A start's first round builds a plainer harness than its last, and
    /// the next project's start builds that first round again: every
    /// round's units stay, and the project's next start supersedes them.
    #[test]
    fn a_start_keeps_what_each_of_its_rounds_named() {
        let root = crate::store::TestProject::new("rawr-deps-nightly-rounds");
        let shared = root.path().join("nightly");
        let profile = shared.join("aarch64-apple-darwin/debug");
        for directory in ["deps", ".fingerprint", "build", "incremental"] {
            fs::create_dir_all(profile.join(directory)).unwrap();
        }
        let project = root.path().join("a");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("Cargo.toml"), b"").unwrap();
        let prune = |start: &str, named: &[&[PathBuf; 2]]| {
            let key = super::Key {
                project: &project,
                build: super::Build::Resolution,
                target: "aarch64-apple-darwin",
                profile: "dev",
                start,
            };
            super::prune(&shared, messages(named).as_bytes(), &key);
        };
        let exists = |unit: &[PathBuf; 2]| unit.iter().all(|path| path.exists());
        let plain = unit(&profile, "cfg_if", 'a');
        prune("first", &[&plain]);
        let sourced = unit(&profile, "cfg_if", 'b');
        prune("first", &[&sourced]);
        assert!(exists(&plain) && exists(&sourced));
        // The next start's own rounds supersede both.
        let next = unit(&profile, "cfg_if", 'c');
        prune("second", &[&next]);
        assert!(!exists(&plain) && !exists(&sourced) && exists(&next));
    }
}
