//! Where a Cargo project's diagnostic `cargo check` builds (D1160).
//!
//! The check builds in a generation of its own in the project's env, which
//! every project in the env shares: a second project on the same crates
//! checks none of them again. Its generation is keyed by the project's
//! toolchain, its effective rustflags and the check's profile, under a
//! profile name the runner's builds never supersede, as the runner builds
//! with other flags and its own lock. The check's own outputs go to a
//! target directory under the project's Rawr directory, so neither
//! `target/debug` nor an editor's lock on it is touched. Each path package
//! is keyed by its manifest ([`super::keyed`]). The check's `rawr-units`
//! record keeps its generation alive until a build of the same profile
//! supersedes it or its workspace goes (D1153.6).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{units, BuildDir, Env, Generation};

/// One check's place in its env, held while it runs: retiring its
/// generation waits for no check, and leaves one a check holds.
#[derive(Debug)]
pub struct Check {
    build: BuildDir,
    target: PathBuf,
    keys: Vec<String>,
    workspace: PathBuf,
    record: String,
    /// The generation's lock, held shared, so a retirement that takes it
    /// alone leaves the generation in place.
    held: Option<fs::File>,
}

/// The directory under the project's Rawr directory that takes the check's
/// own outputs: a check uplifts nothing, and Cargo still locks it.
const TARGET: &str = "check";

/// The prefix of a check generation's profile name: the runner's builds
/// supersede only their own profile's generations.
const PROFILE: &str = "check";

/// Which of Cargo's profiles a check builds with.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Profile {
    /// A program's: `cargo check`'s own, `dev`.
    Program,
    /// Its tests': `cargo check --profile test`.
    Test,
}

impl Profile {
    /// The generation's profile name.
    const fn name(self) -> &'static str {
        match self {
            Self::Program => PROFILE,
            Self::Test => "check-test",
        }
    }
}

impl Check {
    /// The place of the check of the package whose manifest is `manifest`,
    /// with `profile`, and with the Cargo `cargo` makes for `cargo
    /// metadata`. `None` when Cargo's own settings place the project's env,
    /// whose check builds where Cargo is told (D1153.4), or when its rustc
    /// can't be asked.
    pub fn place(manifest: &Path, profile: Profile, cargo: impl Fn() -> Command) -> Option<Self> {
        let project = manifest.parent()?;
        let variables: Vec<(String, String)> = std::env::vars().collect();
        let variable = |name: &str| {
            variables
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let cargo_home = super::cargo_home();
        let env = Env::new(project, variable, Some(&cargo_home), &super::home());
        let version = rustc_version(project)?;
        let target =
            crate::build_target(project, variable, Some(&cargo_home)).or_else(|| host(&version))?;
        let flags = super::rustflags(project, variable, Some(&cargo_home), &target, &[]);
        let build = BuildDir::new(&env, &Generation::new(&version, &flags, profile.name()))?;
        let workspace = crate::workspace_root(project);
        Some(Self {
            build,
            target: crate::rawr_directory(project, variable, Some(&cargo_home)).join(TARGET),
            keys: metadata(manifest, &cargo)
                .map(|metadata| super::keyed::configs(&metadata))
                .unwrap_or_default(),
            record: format!(
                "check-{:016x}.json",
                crate::fnv(manifest.as_os_str().as_encoded_bytes())
            ),
            workspace,
            held: None,
        })
    }

    /// Cargo's arguments that build the check in its generation, with its
    /// own target directory and its path packages' keys.
    #[must_use]
    pub fn arguments(&self) -> Vec<OsString> {
        let mut arguments = vec!["--target-dir".into(), self.target.clone().into_os_string()];
        let mut build = OsString::from("build.build-dir=");
        build.push(quoted(&self.build.as_path().to_string_lossy()));
        arguments.extend(["--config".into(), build]);
        for key in &self.keys {
            arguments.extend(["--config".into(), key.into()]);
        }
        arguments
    }

    /// Hold the generation for the check about to run, and record the
    /// check's workspace there, so no retirement takes the generation while
    /// the check fills it. A retirement that removed it while this waited
    /// sends it to a new one. Best effort: a check that holds nothing still
    /// runs.
    pub fn hold(&mut self) {
        loop {
            let path = self.build.lock_path();
            let opened = fs::create_dir_all(self.build.as_path()).and_then(|()| {
                fs::OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(&path)
            });
            let Ok(file) = opened else {
                return;
            };
            if file.lock_shared().is_err() {
                return;
            }
            // A retirement renames the directory aside with its lock.
            if path.is_file() {
                self.held = Some(file);
                self.record(&[]);
                return;
            }
        }
    }

    /// Record the units the check's JSON `messages` name, supersede this
    /// check's records in the generations its new one replaces, and let
    /// the generation go.
    pub fn finish(self, messages: &str) {
        self.record(&self.named(messages));
        units::supersede(&self.build, &self.record);
    }

    fn record(&self, named: &[String]) {
        let record = units::Record::new(
            self.workspace.clone(),
            named.iter().cloned().collect(),
            std::collections::BTreeSet::new(),
        );
        let path = units::directory(self.build.as_path()).join(&self.record);
        drop(record.write(&path));
    }

    /// The units in the generation that Cargo's JSON `messages` name, by
    /// hash: each artifact's and each build script's output directory's.
    fn named(&self, messages: &str) -> Vec<String> {
        let mut named = Vec::new();
        for line in messages.lines() {
            let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let files = message["filenames"].as_array().into_iter().flatten();
            let paths = files.chain(Some(&message["out_dir"]));
            for path in paths.filter_map(serde_json::Value::as_str) {
                if let Some(unit) = unit(self.build.as_path(), Path::new(path)) {
                    named.push(unit);
                }
            }
        }
        named.sort_unstable();
        named.dedup();
        named
    }
}

/// The hash of the unit whose file `path` is in the build directory
/// `build`: `<profile>/deps/<file>-<hash>.<extension>` or
/// `<profile>/build/<name>-<hash>/...`.
fn unit(build: &Path, path: &Path) -> Option<String> {
    let mut components = path.strip_prefix(build).ok()?.components();
    let _profile = components.next()?;
    let kind = components.next()?.as_os_str().to_str()?;
    let entry = components.next()?.as_os_str().to_str()?;
    let named = match kind {
        "deps" => entry.split_once('.').map_or(entry, |(stem, _)| stem),
        "build" => entry,
        _ => return None,
    };
    let (_, hash) = named.rsplit_once('-')?;
    let shaped = hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit());
    shaped.then(|| hash.to_owned())
}

/// `value` as a TOML string.
fn quoted(value: &str) -> String {
    let mut quoted = String::from("\"");
    for character in value.chars() {
        if matches!(character, '"' | '\\') {
            quoted.push('\\');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

/// `rustc -vV` of the toolchain rustup picks in `directory`, as the check's
/// Cargo, run there, picks it: `$RUSTC` when set, else `rustc`.
fn rustc_version(directory: &Path) -> Option<String> {
    let rustc = std::env::var_os("RUSTC")
        .filter(|rustc| !rustc.is_empty())
        .unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc)
        .arg("-vV")
        .current_dir(directory)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    String::from_utf8(output.stdout).ok()
}

/// The host triple `rustc -vV` names.
fn host(version: &str) -> Option<String> {
    version
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_owned)
}

/// `cargo metadata` of the package whose manifest is `manifest`, from its
/// directory, as the check's Cargo resolves it.
fn metadata(manifest: &Path, cargo: &impl Fn() -> Command) -> Option<Vec<u8>> {
    let mut command = cargo();
    command
        .args(["metadata", "--format-version", "1", "--manifest-path"])
        .arg(manifest)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(directory) = manifest.parent() {
        command.current_dir(directory);
    }
    let output = command.output().ok()?;
    output.status.success().then_some(output.stdout)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    /// An artifact in `deps` and a build script's directory under `build`
    /// name their units; a path outside the build directory names none.
    #[test]
    fn a_unit_is_read_from_its_file_in_the_build_directory() {
        let build = Path::new("/env/build/check-0123456789abcdef");
        let unit = |path: &str| super::unit(build, Path::new(path));
        assert_eq!(
            unit("/env/build/check-0123456789abcdef/debug/deps/libitoa-cb260bbbd1083401.rmeta")
                .as_deref(),
            Some("cb260bbbd1083401")
        );
        assert_eq!(
            unit("/env/build/check-0123456789abcdef/debug/build/libc-7459ca06fc4c7563/out")
                .as_deref(),
            Some("7459ca06fc4c7563")
        );
        assert_eq!(
            unit("/elsewhere/debug/deps/libitoa-cb260bbbd1083401.rmeta"),
            None
        );
        assert_eq!(
            unit("/env/build/check-0123456789abcdef/debug/deps/libitoa.rmeta"),
            None
        );
    }
}
