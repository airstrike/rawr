//! The rustflags Cargo passes rustc for a project's units, which change
//! what a crate's source means through `--cfg` and `-C` (D1153.7).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use super::Provenance;

impl Provenance {
    /// The project's effective rustflags for `target`, as Cargo chooses
    /// them from this configuration's environment and config files, one
    /// per line ([`rawr_location::env::rustflags`]). `rustc` prints the
    /// target's cfgs that `target.'cfg(..)'.rustflags` tables match.
    pub(crate) fn rustflags(&self, project: &Path, rustc: &Path, target: &str) -> Box<str> {
        let environment = self.environment();
        let cfgs = cfgs(rustc, target);
        let cfgs: Vec<&str> = cfgs.lines().collect();
        rawr_location::env::rustflags(
            project,
            |key| environment.value_of(key),
            environment.cargo_home().ok().flatten().as_deref(),
            target,
            &cfgs,
        )
        .join("\n")
        .into_boxed_str()
    }

    /// The flags the project's units built for `target` with the profile
    /// `profile` compile with that change what a crate's source means:
    /// its [`rustflags`](Self::rustflags), then the profile's debug
    /// assertions, overflow checks and panic strategy, one per line.
    pub(crate) fn compile_flags(
        &self,
        project: &Path,
        rustc: &Path,
        target: &str,
        profile: &str,
    ) -> Box<str> {
        let environment = self.environment();
        let profile = rawr_location::env::Profile::new(
            project,
            |key| environment.value_of(key),
            environment.cargo_home().ok().flatten().as_deref(),
            profile,
        );
        let mut flags = String::from(self.rustflags(project, rustc, target));
        for flag in profile.flags() {
            if !flags.is_empty() {
                flags.push('\n');
            }
            flags.push_str(&flag);
        }
        flags.into_boxed_str()
    }
}

/// `rustc --print cfg` for `target`, asked once per compiler, target and
/// process. Empty when rustc can't be asked: then only the triple's own
/// tables match.
fn cfgs(rustc: &Path, target: &str) -> String {
    static KNOWN: OnceLock<Mutex<HashMap<(PathBuf, String), String>>> = OnceLock::new();
    let known = KNOWN.get_or_init(Mutex::default);
    let key = (rustc.to_path_buf(), target.to_owned());
    if let Some(cfgs) = known.lock().ok().and_then(|known| known.get(&key).cloned()) {
        return cfgs;
    }
    let cfgs = Command::new(rustc)
        .args(["--print", "cfg", "--target", target])
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default();
    if let Ok(mut known) = known.lock() {
        known.insert(key, cfgs.clone());
    }
    cfgs
}
