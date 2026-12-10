use std::env;
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

#[path = "../src/cargo/toolchain/driver_files.rs"]
mod driver_files;

/// The Rawr packages a generated harness builds against.
const HOST_PACKAGES: [&str; 18] = [
    ".",
    "canonical",
    "codegen",
    "directory",
    "field",
    "identity",
    "importer/model",
    "importer/vocabulary",
    "location",
    "lower",
    "package",
    "resolve",
    "runtime",
    "std-table",
    "toml",
    "toml/edit",
    "watch",
    "watch/notify",
];

fn main() -> Result<(), Box<dyn Error>> {
    // Naming any path stops Cargo rerunning this script when it changes
    // itself, so it names itself too.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../src/cargo/toolchain/driver_files.rs");
    let importer = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").ok_or("no manifest dir")?)
        .join("..")
        .canonicalize()?;
    let repository = importer.join("..").canonicalize()?;
    let mut text = String::new();
    host(&repository, &mut text)?;
    driver(&importer, &mut text)?;
    let output = PathBuf::from(env::var_os("OUT_DIR").ok_or("no OUT_DIR")?);
    fs::write(output.join("sources.rs"), text)?;
    Ok(())
}

/// Write `DIGEST` and `FILES`: the host sources a generated harness compiles
/// (every package's library: its manifest, build script, a `manifest.toml`
/// its library includes and `src`, less `#[cfg(test)]` module files and
/// binary sources, with the root's lockfile) and their digest, which is
/// also this Rawr's source identity. Tests, benches, examples and binaries
/// are never built for a dependency, so editing them keeps the host.
fn host(repository: &Path, text: &mut String) -> Result<(), Box<dyn Error>> {
    let output = PathBuf::from(env::var_os("OUT_DIR").ok_or("no OUT_DIR")?);
    let mut entries = Vec::new();
    for package in HOST_PACKAGES {
        let root = repository.join(package);
        let mut files = Vec::new();
        // The root's lockfile is the one rawr's runtime resolves from, so a
        // release's runtime has the dependencies it was tested with (D620).
        let lock = if package == "." { "Cargo.lock" } else { "" };
        for name in ["build.rs", "build.template", "manifest.toml", lock] {
            if name.is_empty() {
                continue;
            }
            let path = root.join(name);
            if path.is_file() {
                println!("cargo:rerun-if-changed={}", path.display());
                files.push(path);
            }
        }
        let source = root.join("src");
        println!("cargo:rerun-if-changed={}", source.display());
        driver_files::collect(&source, &mut files)?;
        let manifest = root.join("Cargo.toml");
        println!("cargo:rerun-if-changed={}", manifest.display());
        let (manifest_bytes, binaries) = library_manifest(&fs::read_to_string(&manifest)?);
        let mut excluded = vec![source.join("bin")];
        for binary in binaries {
            let binary = root.join(binary);
            excluded.push(binary.with_extension(""));
            excluded.push(binary);
        }
        for path in &files {
            if path.extension().is_some_and(|extension| extension == "rs") {
                test_modules(&source, path, &fs::read_to_string(path)?, &mut excluded);
            }
        }
        let manifest_copy = output.join(format!("{}.Cargo.toml", package.replace('/', "-")));
        if fs::read(&manifest_copy).ok().as_deref() != Some(manifest_bytes.as_slice()) {
            fs::write(&manifest_copy, &manifest_bytes)?;
        }
        entries.push((
            driver_files::relative(repository, &manifest)?,
            manifest_copy,
        ));
        for path in files {
            if !excluded.iter().any(|excluded| path.starts_with(excluded)) {
                entries.push((driver_files::relative(repository, &path)?, path));
            }
        }
    }
    entries.sort();
    let mut digest = Sha256::new();
    let mut table = String::from(
        "/// The host's files, each by its path under the host.\n\
         pub static FILES: &[(&str, &[u8])] = &[\n",
    );
    for (relative, path) in &entries {
        let bytes = fs::read(path)?;
        digest.update((relative.len() as u64).to_le_bytes());
        digest.update(relative.as_bytes());
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(&bytes);
        writeln!(
            table,
            "    ({relative:?}, include_bytes!({:?})),",
            path.display().to_string()
        )?;
    }
    table.push_str("];\n");
    let digest: [u8; 32] = digest.finalize().into();
    write!(
        text,
        "/// The identity of the host's files.\npub const DIGEST: [u8; 32] = {digest:?};\n{table}"
    )?;
    Ok(())
}

/// Write `DRIVER`: the files `rawr-import-driver` is built from, which the
/// importer digests from the same list when it starts.
fn driver(importer: &Path, text: &mut String) -> Result<(), Box<dyn Error>> {
    for source in driver_files::SOURCES
        .into_iter()
        .chain([driver_files::LOCK])
    {
        println!("cargo:rerun-if-changed={}", importer.join(source).display());
    }
    text.push_str(
        "/// The files of `rawr-import-driver`'s package, each by its path there.\n\
         pub static DRIVER: &[(&str, &[u8])] = &[\n",
    );
    for (relative, path) in driver_files::entries(importer)? {
        writeln!(
            text,
            "    ({relative:?}, include_bytes!({:?})),",
            path.display().to_string()
        )?;
    }
    text.push_str("];\n");
    Ok(())
}

/// The manifest without its `[[bin]]`, `[[bench]]`, `[[example]]` and
/// `[[test]]` targets, whose files the host leaves out, and the binaries'
/// declared paths.
fn library_manifest(text: &str) -> (Vec<u8>, Vec<String>) {
    let mut kept = String::with_capacity(text.len());
    let mut binaries = Vec::new();
    let mut target = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            target = ["[[bin]]", "[[bench]]", "[[example]]", "[[test]]"]
                .into_iter()
                .find(|header| trimmed == *header);
        }
        match target {
            None => kept.push_str(line),
            Some("[[bin]]") => {
                if let Some(path) = trimmed
                    .strip_prefix("path")
                    .and_then(|rest| rest.trim_start().strip_prefix('='))
                {
                    binaries.push(path.trim().trim_matches('"').to_owned());
                }
            }
            Some(_) => {}
        }
    }
    (kept.into_bytes(), binaries)
}

/// The file and directory of each `#[cfg(test)] mod name;` that `file`
/// declares (one with a `#[path]` attribute is kept).
fn test_modules(source: &Path, file: &Path, text: &str, excluded: &mut Vec<PathBuf>) {
    let directory = if file.ends_with("mod.rs")
        || file == source.join("lib.rs")
        || file == source.join("main.rs")
    {
        file.parent().unwrap_or(source).to_path_buf()
    } else {
        file.with_extension("")
    };
    let mut test = false;
    for line in text.lines().map(str::trim) {
        if line == "#[cfg(test)]" {
            test = true;
            continue;
        }
        if test && line.starts_with("#[") && !line.starts_with("#[path") {
            continue;
        }
        if test {
            let declaration = line
                .strip_prefix("pub(crate) ")
                .or_else(|| line.strip_prefix("pub(super) "))
                .or_else(|| line.strip_prefix("pub "))
                .unwrap_or(line);
            if let Some(name) = declaration
                .strip_prefix("mod ")
                .and_then(|name| name.strip_suffix(';'))
            {
                excluded.push(directory.join(format!("{name}.rs")));
                excluded.push(directory.join(name));
            }
        }
        test = false;
    }
}
