use std::env;
use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[path = "src/cargo/toolchain/host.rs"]
#[allow(dead_code)]
mod host;

fn main() -> Result<(), Box<dyn Error>> {
    // Naming any path stops Cargo rerunning this script when it changes
    // itself, so it names itself too.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/cargo/toolchain/host.rs");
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
    Ok(())
}
