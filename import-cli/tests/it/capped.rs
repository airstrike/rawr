//! rawr caps the lints of its canonical copies of registry and git
//! packages, as Cargo caps the originals': the driver as rustc wrapper in
//! the nightly check (`importer/driver/src/wrapper.rs`), and rawr-import as
//! the runner build's (`importer/src/runner/wrapper.rs`).

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use crate::support::{driver, fresh};

/// A program with a path dependency, `copy`, whose library meets a
/// deny-by-default lint (`dangerous_implicit_autorefs`, as allocator-api2
/// 0.2.21 meets on newer nightlies).
fn program(root: &Path) {
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("copy/src")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"program\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\ncopy = { path = \"copy\" }\n\n[workspace]\n",
    )
    .unwrap();
    fs::write(
        root.join("copy/Cargo.toml"),
        "[package]\nname = \"copy\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    fs::write(
        root.join("copy/src/lib.rs"),
        "/// # Safety\n/// `p` points to a live slice.\n\
         pub unsafe fn len(p: *const [u8]) -> usize {\n    unsafe { (*p).len() }\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/main.rs"),
        "fn main() {\n    let _ = unsafe { copy::len(&[0_u8][..]) };\n}\n",
    )
    .unwrap();
}

/// Make `root`'s `copy` a canonical copy: its directory holds its pin.
fn pin(root: &Path) {
    fs::write(
        root.join("copy").join(rawr_location::canonical::PIN_FILE),
        "canonical 0 copy 0.1.0 (registry+https://github.com/rust-lang/crates.io-index) checksum 00\n",
    )
    .unwrap();
}

/// Cargo's `subcommand` of `root`, with `wrapper` as its rustc wrapper.
fn cargo(root: &Path, subcommand: &str, wrapper: Option<&[(&str, &Path)]>) -> Output {
    let mut command = Command::new("cargo");
    command
        .args([subcommand, "--quiet"])
        .current_dir(root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .env_remove("RUSTC_WRAPPER")
        .env_remove(rawr_import::runner::wrapper::VARIABLE);
    for (key, value) in wrapper.unwrap_or_default() {
        command.env(key, value);
    }
    command.output().unwrap()
}

fn failed_on_the_lint(output: &Output) -> bool {
    !output.status.success()
        && String::from_utf8_lossy(&output.stderr).contains("dangerous_implicit_autorefs")
}

/// The dependency fails a check as a path package, as Cargo checks it,
/// and passes once its directory holds a canonical copy's pin: Cargo
/// would cap the lints of the registry package it copies.
#[test]
fn a_canonical_copy_s_deny_by_default_lint_never_fails_a_check() {
    let root = fresh("capped-lints");
    program(&root);
    let wrapper = [("RUSTC_WRAPPER", driver())];
    let path = cargo(&root, "check", Some(&wrapper));
    assert!(
        failed_on_the_lint(&path),
        "a path package's lints stay uncapped: {}",
        String::from_utf8_lossy(&path.stderr)
    );
    pin(&root);
    let copy = cargo(&root, "check", Some(&wrapper));
    assert!(
        copy.status.success(),
        "{}",
        String::from_utf8_lossy(&copy.stderr)
    );
}

/// The runner build, which runs rustc through rawr-import, builds a
/// canonical copy whose lint fails a plain `cargo build`, and the units
/// it compiles are the ones the project's own `cargo build` finds fresh:
/// the wrapper is no part of their fingerprints (D609.1).
#[test]
fn the_runner_build_caps_a_canonical_copy_s_lints_and_shares_its_units() {
    let root = fresh("capped-runner-lints");
    program(&root);
    pin(&root);
    let plain = cargo(&root, "build", None);
    assert!(
        failed_on_the_lint(&plain),
        "Cargo leaves a path package's lints uncapped: {}",
        String::from_utf8_lossy(&plain.stderr)
    );
    let import = Path::new(env!("CARGO_BIN_EXE_rawr-import"));
    let wrapper = [
        ("RUSTC_WRAPPER", import),
        (rawr_import::runner::wrapper::VARIABLE, Path::new("1")),
    ];
    let runner = cargo(&root, "build", Some(&wrapper));
    assert!(
        runner.status.success(),
        "{}",
        String::from_utf8_lossy(&runner.stderr)
    );
    let own = Command::new("cargo")
        .args(["build", "--verbose"])
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .env_remove("RUSTC_WRAPPER")
        .env_remove(rawr_import::runner::wrapper::VARIABLE)
        .output()
        .unwrap();
    let report = String::from_utf8_lossy(&own.stderr);
    assert!(
        own.status.success() && !report.contains("Compiling") && report.contains("Fresh copy"),
        "the project's own build reuses the runner build's units: {report}"
    );
}
