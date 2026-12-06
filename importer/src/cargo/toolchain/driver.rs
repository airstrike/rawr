//! A `rawr-import-driver` for each nightly a project imports with.
//!
//! The driver links the compiler it reads metadata with, so one build serves
//! one toolchain. The pinned nightly's is the one beside `rawr-import`, built
//! or installed with it. Any other's is built from rawr's own driver sources
//! the first time a project names that toolchain, into rawr's home under
//! `drivers/<rustc commit>-<sources>`, and used from there on: a toolchain is
//! never built for twice, and a driver whose sources or toolchain changed is
//! a new directory. The same build writes that toolchain's std table beside
//! it, which rawr checks programs against.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use sha2::{Digest as _, Sha256};

use super::driver_files;
use super::identity::Identity;
use crate::{Error, Result};

const BINARY: &str = "rawr-import-driver";
const STD_TABLE: &str = "std-table";

/// The built driver this process imports with, if it isn't the pinned
/// nightly's.
static IN_USE: OnceLock<PathBuf> = OnceLock::new();

/// The std table of the toolchain this process imports with, when that
/// isn't the pinned nightly, whose table rawr embeds.
pub(crate) fn std_table() -> Option<PathBuf> {
    IN_USE.get().map(|directory| directory.join(STD_TABLE))
}

/// A driver built for one toolchain, with its std table.
#[derive(Debug)]
pub(crate) struct Built {
    directory: PathBuf,
}

impl Built {
    /// The driver for `identity`, the toolchain this process adopted,
    /// installed at `root`, under rawr's `home`, built first if there is
    /// none. `environment` is the import's.
    pub(crate) fn ensure(
        home: &Path,
        identity: &Identity,
        root: &Path,
        environment: &[(OsString, OsString)],
    ) -> Result<Self> {
        let drivers = home.join("drivers");
        let directory = drivers.join(key(identity)?);
        let _ = IN_USE.set(directory.clone());
        let built = Self { directory };
        if built.driver().is_file() {
            return Ok(built);
        }
        fs::create_dir_all(&drivers).map_err(|source| io("create", &drivers, source))?;
        // A wait for another process's driver build says so, naming it.
        let path = drivers.join(".lock");
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|source| io("lock", &drivers, source))?;
        let _guard = crate::blocking::Exclusive::new(lock, &path, "rawr-import-driver builds")
            .map_err(|source| io("lock", &drivers, source))?;
        if built.driver().is_file() {
            return Ok(built);
        }
        crate::progress::say(&format!(
            "Building rawr-import-driver for {} (once per toolchain)",
            identity.name()
        ));
        let staging = drivers.join(format!(".staging-{}", std::process::id()));
        let _ = fs::remove_dir_all(&staging);
        let result = build(&staging, identity, root, environment).and_then(|()| {
            // A directory without its driver is a partial one: replace it.
            let _ = fs::remove_dir_all(&built.directory);
            fs::rename(&staging, &built.directory)
                .map_err(|source| io("install", &built.directory, source))
        });
        let _ = fs::remove_dir_all(&staging);
        result.map(|()| built)
    }

    /// The driver executable.
    pub(crate) fn driver(&self) -> PathBuf {
        self.directory.join(BINARY)
    }
}

/// `rawr cache clean`: remove the drivers built from other sources than
/// this `rawr-import`'s, which it never uses.
pub(crate) fn clean(home: &Path) {
    // Sources it can't read name no driver it would use: it keeps them all.
    let Ok(sources) = sources() else {
        return;
    };
    let Ok(entries) = fs::read_dir(home.join("drivers")) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with('.') && !name.ends_with(&sources) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// The directory name: the toolchain's rustc commit and the driver sources'
/// digest, each shortened.
fn key(identity: &Identity) -> Result<String> {
    let commit = identity.rustc_commit();
    Ok(format!(
        "{}{}",
        commit.get(..16).unwrap_or(commit),
        sources()?
    ))
}

/// The driver sources' part of a directory name.
fn sources() -> Result<String> {
    use std::fmt::Write as _;
    let mut text = String::from("-");
    for byte in &digest()?[..8] {
        let _ = write!(text, "{byte:02x}");
    }
    Ok(text)
}

/// The digest of the driver's sources, which keys the drivers built from
/// them, read once per process from the files [`each_source`] hands over.
fn digest() -> Result<[u8; 32]> {
    static DIGEST: OnceLock<std::result::Result<[u8; 32], Box<str>>> = OnceLock::new();
    let digest = DIGEST.get_or_init(|| {
        let mut digest = Sha256::new();
        each_source(|relative, bytes| {
            digest.update((relative.len() as u64).to_le_bytes());
            digest.update(relative.as_bytes());
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
            Ok(())
        })
        .map(|()| digest.finalize().into())
        .map_err(|error| error.to_string().into_boxed_str())
    });
    digest.clone().map_err(|reason| Error::Request { reason })
}

/// Hand `visit` each of the driver's files, by its path in the driver's
/// package, with its bytes, in name order: the files this process carries,
/// or without them, the same files from the checkout this crate was built
/// in.
fn each_source(mut visit: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<()> {
    if let Some(files) = rawr_import_model::host::driver_files() {
        return files
            .iter()
            .try_for_each(|(relative, bytes)| visit(relative, bytes));
    }
    let importer = Path::new(env!("CARGO_MANIFEST_DIR"));
    let entries = driver_files::entries(importer).map_err(|source| io("list", importer, source))?;
    for (relative, path) in entries {
        let bytes = fs::read(&path).map_err(|source| io("read", &path, source))?;
        visit(&relative, &bytes)?;
    }
    Ok(())
}

/// The manifest of the package the driver is built from: the driver's own
/// package, at the root of the carried files, with its feature on.
const MANIFEST: &str = r#"[package]
name = "rawr-import-driver"
version = "0.0.0"
edition = "2024"
publish = false
build = "importer/driver/build.rs"

[features]
default = ["rustc-driver"]
rustc-driver = []

[[bin]]
name = "rawr-import-driver"
path = "importer/driver/src/main.rs"
test = false

[dependencies]
libc = "0.2"
rmp-serde = "1.3.1"
serde = { version = "1", features = ["derive"] }
serde_json = { version = "1", features = ["raw_value", "unbounded_depth"] }
serde_stacker = "0.1"
sha2 = "0.10"

[workspace]
"#;

/// Build the driver into `staging` with the toolchain's own Cargo and rustc,
/// then write its std table beside it.
fn build(
    staging: &Path,
    identity: &Identity,
    root: &Path,
    environment: &[(OsString, OsString)],
) -> Result<()> {
    let source = staging.join("source");
    write_sources(&source)?;
    let target = staging.join("target");
    let rustc = root.join("bin/rustc");
    let mut command = Command::new(root.join("bin/cargo"));
    command
        .args(["build", "--release", "--quiet", "--manifest-path"])
        .arg(source.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .current_dir(&source)
        .env_clear()
        .envs(
            environment
                .iter()
                .filter(|(key, _)| {
                    !matches!(
                        key.to_str(),
                        Some("CARGO_BUILD_TARGET" | "CARGO_TARGET_DIR" | "CARGO_BUILD_TARGET_DIR")
                    )
                })
                .cloned(),
        )
        .env("RUSTC", &rustc)
        .env("RUSTUP_TOOLCHAIN", identity.name())
        .env("CARGO_INCREMENTAL", "0");
    run(&mut command, "cargo build")?;
    let driver = staging.join(BINARY);
    fs::rename(target.join("release").join(BINARY), &driver)
        .map_err(|source| io("install", &driver, source))?;
    let _ = fs::remove_dir_all(&target);
    let _ = fs::remove_dir_all(&source);

    let table = staging.join(STD_TABLE);
    fs::create_dir_all(&table).map_err(|source| io("create", &table, source))?;
    let mut command = Command::new(&driver);
    command
        .arg("--std-table")
        .arg(&rustc)
        .arg(&table)
        .arg(super::HOST)
        .env_clear()
        .envs(environment.iter().cloned());
    if let Some((key, value)) = crate::process::driver_library(&rustc, environment) {
        command.env(key, value);
    }
    run(&mut command, "rawr-import-driver --std-table")
}

/// Write the driver's package: the sources this process carries, or
/// without them, the same files from this checkout.
fn write_sources(source: &Path) -> Result<()> {
    let write = |relative: &str, bytes: &[u8]| {
        let path = source.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| io("create", parent, error))?;
        }
        fs::write(&path, bytes).map_err(|error| io("write", &path, error))
    };
    write("Cargo.toml", MANIFEST.as_bytes())?;
    each_source(write)
}

fn run(command: &mut Command, program: &'static str) -> Result<()> {
    let output = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()
        .map_err(|source| Error::Process {
            program,
            status: "failed to spawn".into(),
            stderr: source.to_string().into_boxed_str(),
        })?;
    if output.status.success() {
        Ok(())
    } else {
        Err(Error::Process {
            program,
            status: output.status.to_string().into_boxed_str(),
            stderr: String::from_utf8_lossy(&output.stderr)
                .into_owned()
                .into_boxed_str(),
        })
    }
}

fn io(operation: &'static str, path: &Path, source: std::io::Error) -> Error {
    Error::Io {
        operation,
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use toml_edit::{DocumentMut, Item};

    use super::{key, MANIFEST};
    use crate::cargo::toolchain::Identity;

    /// The carried manifest is the driver's package with its feature on: it
    /// names the package's build script and binary where the carried files
    /// hold them, under `importer/driver/`, and asks for each crate what the
    /// package does, so the lockfile pins the same versions.
    #[test]
    fn the_carried_manifest_asks_what_the_driver_package_does() {
        let package = include_str!("../../../driver/Cargo.toml")
            .parse::<DocumentMut>()
            .unwrap();
        let carried = MANIFEST.parse::<DocumentMut>().unwrap();
        let path = |item: &Item| item.as_str().map(str::to_owned);
        let carried_path =
            |item: &Item| item.as_str().map(|path| format!("importer/driver/{path}"));
        assert_eq!(
            path(&carried["package"]["build"]),
            carried_path(&package["package"]["build"])
        );
        assert_eq!(
            path(&carried["bin"][0]["path"]),
            carried_path(&package["bin"][0]["path"])
        );
        let dependencies = |document: &DocumentMut| {
            document["dependencies"]
                .as_table()
                .unwrap()
                .iter()
                .map(|(name, item)| (name.to_owned(), item.to_string().trim().to_owned()))
                .collect::<Vec<_>>()
        };
        assert_eq!(dependencies(&carried), dependencies(&package));
    }

    #[test]
    fn a_driver_is_keyed_by_its_toolchain_and_sources() {
        let pinned = key(Identity::pinned()).unwrap();
        assert!(pinned.starts_with("375b1431b7d89d1c-"), "{pinned}");
        assert!(pinned.ends_with(&super::sources().unwrap()), "{pinned}");
        assert_eq!(pinned.len(), 33);
    }
}
