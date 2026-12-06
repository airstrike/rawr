use std::env;
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest as _, Sha256};

#[path = "src/cargo/toolchain/host.rs"]
#[allow(dead_code)]
mod host;

#[path = "src/cargo/toolchain/window.rs"]
#[allow(dead_code)]
mod window;

#[path = "src/cargo/toolchain/driver_files.rs"]
mod driver_files;

fn main() -> Result<(), Box<dyn Error>> {
    // Naming any path stops Cargo rerunning this script when it changes
    // itself, so it names itself too.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/cargo/toolchain/host.rs");
    println!("cargo:rerun-if-changed=src/cargo/toolchain/window.rs");
    println!("cargo:rerun-if-changed=src/cargo/toolchain/driver_files.rs");
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_RUSTC_DRIVER");
    println!("cargo:rerun-if-env-changed=RUSTC");

    // The importer builds for the host of the toolchain that builds it.
    let rustc = env::var_os("RUSTC").ok_or("Cargo did not provide RUSTC")?;
    let version = Command::new(&rustc).arg("-vV").output()?;
    if !version.status.success() {
        return Err("the rustc version query failed".into());
    }
    let version = String::from_utf8(version.stdout)?;
    let host = host::parse(&version).ok_or("rustc -vV printed no host triple")?;
    // A file rather than `cargo:rustc-env`, because Cargo also sets such a
    // variable for test runs, where the importer reads the environment.
    let output = PathBuf::from(env::var_os("OUT_DIR").ok_or("no OUT_DIR")?);
    fs::write(output.join("toolchain-host"), host)?;
    compiler_cfgs(&version);
    if env::var_os("CARGO_FEATURE_RUSTC_DRIVER").is_none() {
        return Ok(());
    }
    // A driver built from rawr's own sources (`toolchain/driver.rs`) has no
    // `driver/src/main.rs` beside its manifest, and no sources to carry.
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").ok_or("no manifest dir")?);
    if manifest.join("driver/src/main.rs").is_file() {
        driver_sources(&manifest, &output)?;
    }

    let sysroot = Command::new(&rustc).args(["--print", "sysroot"]).output()?;
    if !sysroot.status.success() {
        return Err("the rustc sysroot query failed".into());
    }
    let sysroot = PathBuf::from(String::from_utf8(sysroot.stdout)?.trim());
    let library = sysroot.join("lib").canonicalize()?;
    let target_library = sysroot
        .join("lib/rustlib")
        .join(host)
        .join("lib")
        .canonicalize()?;
    for path in [&library, &target_library] {
        let path = path
            .to_str()
            .ok_or("the sysroot library path is not UTF-8")?;
        println!("cargo:rustc-link-search=native={path}");
        println!("cargo:rustc-link-arg-bin=rawr-import-driver=-Wl,-rpath,{path}");
    }
    Ok(())
}

/// The driver's sources, so `rawr-import` can build a driver for a nightly it
/// has none for (`toolchain/driver.rs`): their digest, which keys the built
/// drivers, and their names, which a build with no carried sources reads
/// from this checkout. An installed binary carries the files themselves
/// (`rawr-host-sources`), since it has no checkout.
fn driver_sources(importer: &Path, output: &Path) -> Result<(), Box<dyn Error>> {
    let entries = driver_files::entries(importer)?;
    let mut digest = Sha256::new();
    let mut names = String::from("pub(crate) static NAMES: &[&str] = &[\n");
    for (relative, path) in &entries {
        let bytes = fs::read(path)?;
        digest.update((relative.len() as u64).to_le_bytes());
        digest.update(relative.as_bytes());
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(&bytes);
        writeln!(names, "    {relative:?},")?;
    }
    names.push_str("];\n");
    let digest: [u8; 32] = digest.finalize().into();
    let checkout = importer.join("..").canonicalize()?;
    fs::write(
        output.join("driver_source.rs"),
        format!(
            "pub(crate) const DIGEST: [u8; 32] = {digest:?};\n\
             pub(crate) const CHECKOUT: &str = {:?};\n{names}",
            checkout.display().to_string()
        ),
    )?;
    Ok(())
}

/// The cfgs for the compiler APIs the building nightly has (`window.rs`),
/// and the commit the driver names in its version. A toolchain without a
/// commit date (a local build) gets the window's oldest APIs; one outside
/// the window gets `rawr_rustc_outside_window`, which the driver refuses.
fn compiler_cfgs(version: &str) {
    let value = |prefix: &str| {
        version
            .lines()
            .find_map(|line| line.strip_prefix(prefix))
            .map(str::trim)
            .unwrap_or_default()
    };
    let date = value("commit-date:");
    println!("cargo::rustc-check-cfg=cfg(rawr_rustc_outside_window)");
    for (cfg, _) in window::CHANGES {
        println!("cargo::rustc-check-cfg=cfg({cfg})");
    }
    // CI's nightly-window workflow sets RAWR_NIGHTLY_PROBE to learn whether
    // the window can move to a newer nightly: that nightly then builds with
    // every change's cfg instead of being refused.
    println!("cargo:rerun-if-env-changed=RAWR_NIGHTLY_PROBE");
    let probe = env::var_os("RAWR_NIGHTLY_PROBE").is_some() && date > window::NEWEST;
    if !date.is_empty() && !window::contains(date) && !probe {
        println!("cargo::rustc-cfg=rawr_rustc_outside_window");
    }
    println!("cargo::rustc-env=RAWR_RUSTC_WINDOW={}", window::RANGE);
    for (cfg, since) in window::CHANGES {
        if !date.is_empty() && date >= since {
            println!("cargo::rustc-cfg={cfg}");
        }
    }
    println!(
        "cargo::rustc-env=RAWR_RUSTC_COMMIT={}",
        value("commit-hash:")
    );
}
