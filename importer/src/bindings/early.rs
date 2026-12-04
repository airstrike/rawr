//! The project's build-script outputs before its runner is first built
//! (D609.4).
//!
//! A project with no runner build yet has no record of what its toolchain
//! gives its build scripts, so a first extraction would compile on the
//! nightly's own outputs, and the settlement after the runner build would
//! send its tables to be extracted again. The project's `cargo check` then
//! starts with the run, and an [`Observer`] writes each build script's
//! outputs to the project's Rawr directory as cargo reports them.
//! [`super::replays`] reads that file while the runner's record is absent,
//! and first [`wait`]s until the check has given every script the
//! extraction compiles with, or has ended.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};

use super::Script;

/// Where an [`Observer`] keeps the outputs its check gave, in the project's
/// Rawr directory.
const CHECK_SCRIPTS: &str = "check-scripts.json";

/// The checks running in this process, by the project's Rawr directory, and
/// the packages whose scripts each has given so far.
static RUNNING: Mutex<BTreeMap<PathBuf, BTreeSet<String>>> = Mutex::new(BTreeMap::new());
/// Told whenever a running check gives a script or ends.
static GAVE: Condvar = Condvar::new();

/// The project's `cargo check` as it runs, read line by line: each build
/// script's outputs are written as cargo reports them. Dropping it ends the
/// check's part, and an extraction waiting on it goes on.
pub struct Observer {
    rawr: PathBuf,
    scripts: BTreeMap<String, Vec<Script>>,
}

impl Observer {
    /// Observe a check of the project whose Rawr directory is `rawr`, when
    /// its runner has no build whose outputs an extraction would take
    /// instead. What an earlier check wrote goes: this check reports every
    /// script again, fresh or not.
    #[must_use]
    pub fn before_runner(rawr: &Path) -> Option<Self> {
        let recorded = rawr.join("runner").join(super::RUNNER_SCRIPTS);
        (!recorded.is_file()).then(|| Self::open(rawr))
    }

    fn open(rawr: &Path) -> Self {
        let rawr = directory(rawr);
        let _ = fs::remove_file(rawr.join(CHECK_SCRIPTS));
        RUNNING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(rawr.clone(), BTreeSet::new());
        Self {
            rawr,
            scripts: BTreeMap::new(),
        }
    }

    /// Read one line of cargo's JSON output. A build script's outputs are
    /// kept, with the files its `OUT_DIR` holds now.
    pub fn line(&mut self, line: &str) {
        if !line.contains("\"build-script-executed\"") {
            return;
        }
        let Some(scripts) = super::scripts_from_messages(line.as_bytes()) else {
            return;
        };
        for (package, runs) in scripts {
            let kept = self.scripts.entry(package).or_default();
            for run in runs {
                if !kept.contains(&run) {
                    kept.push(run);
                    kept.sort_unstable();
                }
            }
        }
        if let Ok(bytes) = serde_json::to_vec(&self.scripts) {
            let path = self.rawr.join(CHECK_SCRIPTS);
            let temporary = path.with_extension(format!("json.{}", std::process::id()));
            if fs::write(&temporary, bytes)
                .and_then(|()| fs::rename(&temporary, &path))
                .is_err()
            {
                let _ = fs::remove_file(temporary);
            }
        }
        let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(given) = running.get_mut(&self.rawr) {
            given.extend(self.scripts.keys().cloned());
        }
        GAVE.notify_all();
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        RUNNING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.rawr);
        GAVE.notify_all();
    }
}

/// The outputs the project's check gave its build scripts, by package id,
/// as far as it has run.
pub(super) fn scripts(rawr: &Path) -> Option<BTreeMap<String, Vec<Script>>> {
    let bytes = fs::read(directory(rawr).join(CHECK_SCRIPTS)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Wait until the check of the project whose Rawr directory is `rawr` has
/// given the scripts of every package of `packages`, or has ended. No wait
/// when none runs in this process. Returns how many of `packages` it waited
/// for.
pub(super) fn wait(rawr: &Path, packages: &BTreeSet<&str>) -> usize {
    let rawr = directory(rawr);
    let missing = |given: &BTreeSet<String>| {
        packages
            .iter()
            .filter(|package| !given.contains(**package))
            .count()
    };
    let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
    let waited = running.get(&rawr).map_or(0, missing);
    while running.get(&rawr).is_some_and(|given| missing(given) > 0) {
        running = GAVE.wait(running).unwrap_or_else(PoisonError::into_inner);
    }
    waited
}

/// `rawr` as one spelling, so a check and an extraction that name it apart
/// meet. It is made when missing.
fn directory(rawr: &Path) -> PathBuf {
    let _ = fs::create_dir_all(rawr);
    fs::canonicalize(rawr).unwrap_or_else(|_| rawr.to_path_buf())
}
