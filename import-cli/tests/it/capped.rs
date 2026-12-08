//! The driver as rustc wrapper caps the lints of rawr's canonical copies of
//! registry and git packages, as Cargo caps the originals'
//! (`importer/driver/src/wrapper.rs`).

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use crate::support::{driver, fresh};

/// A dependency with a deny-by-default lint (`dangerous_implicit_autorefs`,
/// as allocator-api2 0.2.21 meets on newer nightlies) fails
/// a check as a path package, as Cargo checks it, and passes once its
/// directory holds a canonical copy's pin: Cargo would cap the lints of
/// the registry package it copies.
#[test]
fn a_canonical_copy_s_deny_by_default_lint_never_fails_a_check() {
    let root = fresh("capped-lints");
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
    let check = |root: &Path| -> Output {
        Command::new("cargo")
            .args(["check", "--quiet"])
            .current_dir(root)
            .env("RUSTC_WRAPPER", driver())
            .env("CARGO_TARGET_DIR", root.join("target"))
            .output()
            .unwrap()
    };
    let path = check(&root);
    assert!(
        !path.status.success()
            && String::from_utf8_lossy(&path.stderr).contains("dangerous_implicit_autorefs"),
        "a path package's lints stay uncapped: {}",
        String::from_utf8_lossy(&path.stderr)
    );
    fs::write(
        root.join("copy").join(rawr_location::canonical::PIN_FILE),
        "canonical 0 copy 0.1.0 (registry+https://github.com/rust-lang/crates.io-index) checksum 00\n",
    )
    .unwrap();
    let copy = check(&root);
    assert!(
        copy.status.success(),
        "{}",
        String::from_utf8_lossy(&copy.stderr)
    );
}
