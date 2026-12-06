//! What the suite's tests share: one native Cargo lane, one Cargo
//! build directory, and the builds of generated crates.
//!
//! The suite holds one Cargo lane, as a run owner does, and a test takes
//! [`lane`] around each call that runs Cargo (resolution, extraction, a
//! runner build) and lends it to that call. A test never holds the lane
//! while it asks for a shared fixture: the fixture takes the lane itself the
//! first time it is built.

#![cfg_attr(not(feature = "test-fixtures"), allow(unused_imports))]
// Two suites share this file: the importer's and the generator's, which
// alone builds generated crates.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{MutexGuard, OnceLock};

/// The importer's test fixtures, each a crate in its own directory.
pub fn fixtures() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let importer = if manifest.ends_with("importer") {
        manifest.to_path_buf()
    } else {
        manifest.join("..")
    };
    importer.join("tests/fixtures")
}

/// The suite's native Cargo lane, this test's while it holds the guard.
pub fn lane() -> MutexGuard<'static, rawr_import::cargo::Lane> {
    rawr_import::store::test_lane()
}

/// The Cargo build directory every runner and generated-crate build in the
/// suite shares, beside the test store in the workspace's `target`.
///
/// Cargo keys each unit in it as `cargo build` does (package, source,
/// features, profile and toolchain) and decides what is fresh, so `rawr` and
/// its dependencies compile once per configuration and stay compiled across
/// runs until their sources, the lockfile or the toolchain change. Only
/// builds under the default Cargo home share it: Cargo rebuilds a unit whose
/// registry sources it finds under another home's path.
#[cfg(feature = "test-fixtures")]
pub fn build_directory() -> &'static Path {
    static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
    DIRECTORY.get_or_init(|| {
        require_project_targets();
        let directory = rawr_import::store::isolate_for_tests()
            .parent()
            .expect("the test store has a parent")
            .join("build");
        fs::create_dir_all(&directory).expect("the shared build directory is created");
        rawr_import::runner::share_build_directory(directory.clone());
        directory
    })
}

/// Rawr puts a project's runner cache and store in `<target>/rawr`,
/// `CARGO_TARGET_DIR` first, as Cargo does. Inherited from the caller, it
/// would give every test project one cache and one store, so the suite runs
/// with `--target-dir` instead.
pub fn require_project_targets() {
    assert!(
        std::env::var_os("CARGO_TARGET_DIR").is_none(),
        "run this suite with `--target-dir`, not `CARGO_TARGET_DIR`: each test project keeps \
         its own `target/rawr`"
    );
}

/// `manifest`'s generated crate, written into a fresh project as a runner
/// build writes it.
#[cfg(feature = "test-fixtures")]
pub fn generated_crate(
    manifest: &rawr_import::runner::Manifest<rawr_import::runner::Generated, ()>,
    label: &str,
) -> rawr_import::store::TestProject {
    let project = rawr_import::store::TestProject::new(label);
    manifest
        .write_sources(project.path())
        .expect("the generated runner's sources are written");
    project
}

/// Run `cargo <arguments>` on the generated crate at `project` in the shared
/// build directory, its final artifacts in the project's own target
/// directory.
#[cfg(feature = "test-fixtures")]
pub fn cargo_on(project: &rawr_import::store::TestProject, arguments: &[&str]) -> Output {
    let root = project.path();
    let build = toml_string(build_directory());
    Command::new(cargo())
        .args(arguments)
        .args(["--offline", "--locked", "--config"])
        .arg(format!("build.build-dir={build}"))
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", root.join("target"))
        .output()
        .expect("Cargo launches on the generated crate")
}

/// Panic with Cargo's output unless it succeeded.
#[cfg(feature = "test-fixtures")]
pub fn assert_success(output: &Output, what: &str) {
    assert!(
        output.status.success(),
        "{what} failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(feature = "test-fixtures")]
fn toml_string(path: &Path) -> String {
    let text = path
        .to_str()
        .expect("the shared build directory is Unicode");
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(feature = "test-fixtures")]
fn cargo() -> PathBuf {
    std::env::var_os("CARGO")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("cargo"))
}
