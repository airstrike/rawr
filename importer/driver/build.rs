use std::env;
use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[path = "../src/cargo/toolchain/host.rs"]
#[allow(dead_code)]
mod host;

#[path = "../src/cargo/toolchain/window.rs"]
#[allow(dead_code)]
mod window;

fn main() -> Result<(), Box<dyn Error>> {
    // Naming any path stops Cargo rerunning this script when it changes
    // itself, so it names itself too.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../src/cargo/toolchain/host.rs");
    println!("cargo:rerun-if-changed=../src/cargo/toolchain/window.rs");
    println!("cargo:rerun-if-env-changed=RUSTC");

    // The driver reads metadata for the host of the toolchain that builds
    // it, and refuses a plan for another (`main.rs`).
    let rustc = env::var_os("RUSTC").ok_or("Cargo did not provide RUSTC")?;
    let version = Command::new(&rustc).arg("-vV").output()?;
    if !version.status.success() {
        return Err("the rustc version query failed".into());
    }
    let version = String::from_utf8(version.stdout)?;
    let host = host::parse(&version).ok_or("rustc -vV printed no host triple")?;
    let output = PathBuf::from(env::var_os("OUT_DIR").ok_or("no OUT_DIR")?);
    fs::write(output.join("toolchain-host"), host)?;
    compiler_cfgs(&version);

    // The driver links the toolchain's `librustc_driver`, and finds it
    // through these rpaths when it runs.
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
