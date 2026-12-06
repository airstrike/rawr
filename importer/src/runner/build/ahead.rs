//! The runner's build scripts, run before its first build (D609.4).
//!
//! The build whose code runs is the runner's, at the runner manifest's
//! profile: its dependencies build optimized (D1148.4), and a build script
//! that reads its opt-level, as libm's does, gives the runner other cfgs
//! than an unoptimized `cargo check` of the project. A project whose runner
//! was never built has no record of them, so its first extraction would
//! compile the nightly with other outputs, and the settlement would send
//! its tables to be extracted again.
//!
//! So a start whose runner has no build checks the project with the
//! runner's Cargo: its environment and floor flags, its build directory and
//! its dependencies' profile. Each build script's outputs are written as
//! Cargo reports them (`bindings::early`), and the extraction waits for
//! them. The units it builds are the runner build's own: its build
//! dependencies and its build-script runs. Once every build script of the
//! project's resolve has run, the check stops, before it checks the
//! libraries the runner builds anyway. The user's `target/debug` is not
//! touched. Each path package of the project is keyed by its manifest, as
//! the project's own check keys it, so a project whose root package shares
//! another's name and version reads none of that one's units as its own
//! (D1160.7, #2423).

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::BufRead as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use toml_edit::DocumentMut;

/// Where the check's own final outputs go, in the project's Rawr directory:
/// a check uplifts nothing, and Cargo still locks the directory.
const TARGET: &str = "runner-ahead";

/// Run the project's build scripts as its runner will, on a thread of its
/// own, unless its runner has a build or this process runs them already.
pub(crate) fn start(lane: &mut crate::cargo::Lane, context: &crate::context::Context) {
    let Some(observer) = crate::bindings::early::Observer::before_runner(context.rawr()) else {
        return;
    };
    let Ok(setup) = super::cached::Setup::of(lane, context) else {
        return;
    };
    let ahead = Ahead {
        project: context.project().to_path_buf(),
        target: context.target().to_owned(),
        rawr: context.rawr().to_path_buf(),
        environment: setup.environment,
        build: setup.build,
    };
    std::thread::spawn(move || ahead.run(observer));
}

/// One check of the project's build scripts, as its runner builds them.
struct Ahead {
    project: PathBuf,
    target: String,
    rawr: PathBuf,
    environment: Vec<(OsString, OsString)>,
    build: PathBuf,
}

impl Ahead {
    fn run(self, mut observer: crate::bindings::early::Observer) {
        let metadata = self.metadata();
        let scripts = metadata.as_deref().and_then(scripted);
        let keys = metadata
            .as_deref()
            .map(rawr_location::env::keyed::configs)
            .unwrap_or_default();
        let mut command = self.cargo();
        command
            .arg("check")
            .args(["--message-format", "json"])
            .arg("--manifest-path")
            .arg(self.project.join("Cargo.toml"))
            .arg("--target-dir")
            .arg(self.rawr.join(TARGET))
            .arg("--config")
            .arg(config("build.build-dir", &self.build.to_string_lossy()));
        for key in keys {
            command.arg("--config").arg(key);
        }
        if let Some(level) = resident_level(&self.project) {
            command
                .arg("--config")
                .arg(format!("profile.dev.package.\"*\".opt-level={level}"));
        }
        let Ok(mut child) = command.stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
            return;
        };
        crate::process::owned(child.id());
        let mut given = BTreeSet::new();
        if let Some(stdout) = child.stdout.take() {
            for line in std::io::BufReader::new(stdout).lines() {
                let Ok(line) = line else {
                    break;
                };
                for package in observer.line(&line) {
                    given.insert(package);
                }
                // Every script has run: what is left is the libraries'
                // checks, which the runner's build makes in its own mode.
                if scripts
                    .as_ref()
                    .is_some_and(|scripts| scripts.is_subset(&given))
                {
                    observer.complete();
                    let _ = child.kill();
                    break;
                }
            }
        }
        if child.wait().is_ok_and(|status| status.success()) {
            observer.complete();
        }
        crate::process::released(child.id());
        if crate::progress::verbose() {
            eprintln!(
                "rawr-import: the runner's build scripts ran ahead of its build: {} of them gave \
                 their outputs",
                given.len()
            );
        }
    }

    /// Cargo as the runner build runs it: the project's, from its root,
    /// with the runner's environment.
    fn cargo(&self) -> Command {
        let mut command = Command::new("cargo");
        command
            .current_dir(&self.project)
            .env_clear()
            .envs(self.environment.iter().cloned())
            .stdin(Stdio::null())
            .process_group(0);
        command
    }

    /// `cargo metadata` of the project's resolve for its target. `None`
    /// when Cargo doesn't say.
    fn metadata(&self) -> Option<Vec<u8>> {
        let output = self
            .cargo()
            .args(["metadata", "--format-version", "1", "--filter-platform"])
            .arg(&self.target)
            .arg("--manifest-path")
            .arg(self.project.join("Cargo.toml"))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        output.status.success().then_some(output.stdout)
    }
}

/// The packages a check of the workspace `metadata` resolves builds that
/// have a build script: those its members reach through normal and build
/// dependencies, never a member's dev-dependencies.
fn scripted(metadata: &[u8]) -> Option<BTreeSet<String>> {
    let metadata = serde_json::from_slice::<serde_json::Value>(metadata).ok()?;
    let nodes = metadata["resolve"]["nodes"].as_array()?;
    let mut pending = metadata["workspace_members"]
        .as_array()?
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect::<Vec<_>>();
    let mut resolved = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !resolved.insert(id) {
            continue;
        }
        let Some(node) = nodes.iter().find(|node| node["id"] == id) else {
            continue;
        };
        for dependency in node["deps"].as_array().into_iter().flatten() {
            let built = dependency["dep_kinds"]
                .as_array()
                .is_none_or(|kinds| kinds.iter().any(|kind| kind["kind"] != "dev"));
            if built && let Some(package) = dependency["pkg"].as_str() {
                pending.push(package);
            }
        }
    }
    let scripted = metadata["packages"]
        .as_array()?
        .iter()
        .filter(|package| {
            package["targets"].as_array().is_some_and(|targets| {
                targets.iter().any(|target| {
                    target["kind"]
                        .as_array()
                        .is_some_and(|kinds| kinds.iter().any(|kind| kind == "custom-build"))
                })
            })
        })
        .filter_map(|package| package["id"].as_str())
        .filter(|id| resolved.contains(id))
        .map(str::to_owned)
        .collect();
    Some(scripted)
}

/// The opt-level the runner gives the project's dependencies when the
/// project's workspace sets none (`member::resident_optimized`).
fn resident_level(project: &Path) -> Option<i64> {
    let manifest = rawr_location::workspace_root(project).join("Cargo.toml");
    let document = std::fs::read_to_string(manifest)
        .ok()?
        .parse::<DocumentMut>()
        .ok()?;
    resident_unset(&document).then_some(3)
}

/// Whether `document` leaves the dependencies' opt-level to the runner.
fn resident_unset(document: &DocumentMut) -> bool {
    let mut resolved = document.clone();
    crate::runner::workspace::member::resident_optimized(&mut resolved);
    let level = |document: &DocumentMut| {
        document
            .get("profile")
            .and_then(|profile| profile.get("dev"))
            .and_then(|dev| dev.get("package"))
            .and_then(|packages| packages.get("*"))
            .and_then(|every| every.get("opt-level"))
            .map(ToString::to_string)
    };
    level(document).is_none() && level(&resolved).is_some()
}

/// A `--config` assignment of `value`, quoted as TOML.
fn config(key: &str, value: &str) -> OsString {
    format!("{key}={}", toml_edit::Value::from(value)).into()
}

#[cfg(test)]
mod tests {
    /// The check takes the opt-level the runner gives the dependencies
    /// only when the project sets none of its own.
    #[test]
    fn the_runner_s_dependency_opt_level_applies_where_the_project_sets_none() {
        let unset = |text: &str| super::resident_unset(&text.parse().unwrap());
        assert!(unset("[package]\nname = \"app\"\n"));
        assert!(unset("[profile.dev]\nopt-level = 1\n"));
        assert!(!unset("[profile.dev.package.\"*\"]\nopt-level = 2\n"));
    }

    /// Only a resolved package with a build script is waited for.
    #[test]
    fn the_scripts_waited_for_are_the_resolved_packages_with_one() {
        let script =
            |id: &str| serde_json::json!({"id": id, "targets": [{"kind": ["custom-build"]}]});
        let dependency = |id: &str, kind: Option<&str>| serde_json::json!({"pkg": id, "dep_kinds": [{"kind": kind}]});
        let metadata = serde_json::json!({
            "workspace_members": ["app"],
            "packages": [
                {"id": "app", "targets": [{"kind": ["bin"]}]},
                script("built"),
                script("tool"),
                script("tested"),
                script("unresolved"),
                {"id": "plain", "targets": [{"kind": ["lib"]}]}
            ],
            "resolve": {"nodes": [
                {"id": "app", "deps": [
                    dependency("built", None),
                    dependency("plain", None),
                    dependency("tested", Some("dev"))
                ]},
                {"id": "built", "deps": [dependency("tool", Some("build"))]},
                {"id": "tool", "deps": []},
                {"id": "plain", "deps": []},
                {"id": "tested", "deps": []}
            ]}
        });
        let scripted = super::scripted(&serde_json::to_vec(&metadata).unwrap()).unwrap();
        assert_eq!(scripted.into_iter().collect::<Vec<_>>(), ["built", "tool"]);
    }
}
