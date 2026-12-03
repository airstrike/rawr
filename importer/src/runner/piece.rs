//! Grown pieces (D1149): the build a save needs, grown into the running
//! runner as one dylib against its floor, in place of a new runner.
//!
//! A runner's build is its floor, which links the resident crates and each
//! crate of adapters, and its binary, which holds the protocol and the
//! tables (`rawr_tables.rs`): the adapter table and the structural rows.
//! A save whose native uses the running build doesn't cover prepares a new
//! build. When that build differs from the running one only in its crates
//! of adapters' modules, its tables, its facade bindings and its surface
//! fingerprint, a piece holds all of those: the changed modules, compiled
//! against the floor's own crates of adapters for the rest, and the new
//! tables, whose lines for a changed module name the piece's. The runner
//! loads it and compiles the save against its surface (`rawr::piece`).
//! Any other difference, as a new dependency, new proxies or another
//! profile, needs a new runner.
//!
//! A piece builds with bare rustc against the exact files the floor's
//! build linked, which the build sealed beside the runner (D1155.2). Its
//! path is named by the hash of what it holds and is never reused for
//! other contents, as the dynamic loader answers a path it loaded once
//! with the image it loaded then (D1155.3).

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest as _, Sha256};

use super::build::floor::{DIGEST_FILE, UNITS_FILE};
use super::manifest::File;
use crate::bridge::generate::member::DIRECTORY;
use crate::bridge::generate::TABLES_PATH;

/// The runner's surface stamps, whose `COMPILED_SURFACE` a piece carries.
const SURFACE_PATH: &str = "src/rawr_surface.rs";
/// The facade bindings a runner installs, which a piece carries whole.
const BINDINGS_PATH: &str = "src/imported_bindings.bin";
/// The stamp of the surface fingerprint in [`SURFACE_PATH`].
const FINGERPRINT: &str = "pub(super) static COMPILED_SURFACE: [u8; 32] = ";
/// The stamp of the profile's owner in [`SURFACE_PATH`], which the runner
/// never reads.
const PROFILE: &str = "pub(super) static PROFILE_FINGERPRINT: [u8; 32] = ";
/// A crate of adapters' directory, under [`DIRECTORY`].
const ADAPTERS: &str = "adapters-";
/// A crate of adapters' module that declares its modules, which a piece
/// declares itself.
const DECLARATIONS: &str = "rawr_adapters.rs";
/// A crate of adapters' module of application helpers, private to it, which
/// a piece compiles again beside its modules.
const APPLICATIONS: &str = "rawr_applications.rs";
/// What a piece's hash covers.
const DOMAIN: &[u8] = b"rawr.piece/v1";

/// Why a save's build grows no piece, so a new runner builds instead.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The build differs from the running one in more than a piece holds.
    #[error("the new build changes {0}, which a piece doesn't hold")]
    Changes(Box<str>),
    /// The running runner stands on no floor.
    #[error("the running runner has no floor")]
    NoFloor,
    /// A crate a changed module names is one the floor linked more than
    /// once.
    #[error("the floor's build linked more than one `{0}`")]
    Unit(Box<str>),
    /// The piece's files could not be written or read.
    #[error("{operation} {}: {source}", path.display())]
    Io {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The piece defines a symbol of another crate than its own, as one
    /// the floor holds would be, which the loader could bind in place of
    /// the floor's (D1155.2).
    #[error("the piece defines `{0}`, which is not its own")]
    Foreign(Box<str>),
    /// rustc didn't build the piece.
    #[error("the piece didn't build: {0}")]
    Build(Box<str>),
}

/// Grow the runner whose bundle's executable is `executable`, built from
/// `running`, to the build `next`: the path of the piece that holds the
/// difference, built under `directory`.
pub(crate) fn grow(
    executable: &Path,
    running: &[File],
    next: &[File],
    carrier: &[u8],
    directory: &Path,
) -> Result<PathBuf, Error> {
    let bundle = executable.parent().ok_or(Error::NoFloor)?;
    let digest = fs::read_to_string(bundle.join(DIGEST_FILE))
        .map_err(|_| Error::NoFloor)?
        .trim()
        .to_owned();
    let units = fs::read_to_string(bundle.join(UNITS_FILE)).map_err(|_| Error::NoFloor)?;
    let units = Units::parse(&units);
    let changed = Changed::between(running, next)?;
    let sources = changed.sources(next, carrier)?;
    let mut hash = Sha256::new();
    hash.update(DOMAIN);
    hash.update(digest.as_bytes());
    for (path, bytes) in &sources {
        hash.update(path.as_bytes());
        hash.update([0]);
        hash.update(bytes);
        hash.update([0]);
    }
    let name = hash.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let crate_name = format!("rawr_piece_{name}");
    let home = directory.join(&name);
    let library = home.join(format!(
        "{}{crate_name}{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    // A piece of the same contents built before is the same piece.
    if library.exists() {
        return Ok(library);
    }
    let source = home.join("src");
    for (path, bytes) in &sources {
        let path = source.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|source| Error::Io {
                operation: "make the piece's directory",
                path: parent.to_path_buf(),
                source,
            })?;
        }
        fs::write(&path, bytes).map_err(|source| Error::Io {
            operation: "write the piece's source",
            path,
            source,
        })?;
    }
    let externs = changed.externs(next, &units)?;
    // Built at a path of its own, then moved to the one it is named by,
    // which no loader has seen.
    let building = home.join(format!("{crate_name}.building"));
    let mut command = Command::new(&units.rustc);
    command
        .arg("--edition=2024")
        .arg("--crate-type=dylib")
        .arg(format!("--crate-name={crate_name}"))
        .arg("-C")
        .arg(format!("metadata={name}"))
        .arg("--cap-lints=allow")
        .args(&units.flags)
        .env("RAWR_FLOOR_DIGEST", &digest)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS");
    for search in &units.search {
        command.arg("-L").arg(search);
    }
    for (name, path) in &externs {
        let mut argument = OsString::from(format!("{name}="));
        argument.push(path);
        command.arg("--extern").arg(argument);
    }
    command
        .arg("--extern")
        .arg(format!(
            "rawr_generated_runner_floor={}",
            units.floor.display()
        ))
        .arg(source.join("lib.rs"))
        .arg("-o")
        .arg(&building);
    let output = command.output().map_err(|source| Error::Io {
        operation: "run rustc for the piece",
        path: units.rustc.clone(),
        source,
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let first = stderr
            .lines()
            .find(|line| line.starts_with("error"))
            .unwrap_or("rustc failed");
        return Err(Error::Build(first.into()));
    }
    if let Some(symbol) = foreign_symbol(&building, &crate_name) {
        return Err(Error::Foreign(symbol.into()));
    }
    fs::rename(&building, &library).map_err(|source| Error::Io {
        operation: "name the piece",
        path: library.clone(),
        source,
    })?;
    Ok(library)
}

/// What the floor's build sealed beside the runner (`UNITS_FILE`).
struct Units {
    rustc: PathBuf,
    floor: PathBuf,
    flags: Vec<String>,
    search: Vec<String>,
    /// Each linked unit's metadata file, by its package's name.
    packages: BTreeMap<String, Vec<(String, PathBuf)>>,
}

impl Units {
    fn parse(text: &str) -> Self {
        let mut units = Self {
            rustc: PathBuf::from("rustc"),
            floor: PathBuf::new(),
            flags: Vec::new(),
            search: Vec::new(),
            packages: BTreeMap::new(),
        };
        for line in text.lines() {
            let fields = line.split('\t').collect::<Vec<_>>();
            match fields.as_slice() {
                ["rustc", path] => units.rustc = PathBuf::from(path),
                ["floor", path] => units.floor = PathBuf::from(path),
                ["flag", flag] => units.flags.push((*flag).to_owned()),
                ["search", search] => units.search.push((*search).to_owned()),
                ["extern", package, name, path] => units
                    .packages
                    .entry((*package).to_owned())
                    .or_default()
                    .push(((*name).to_owned(), PathBuf::from(path))),
                _ => {}
            }
        }
        units
    }
}

/// How the new build differs from the running one, when a piece holds it.
struct Changed {
    /// Each crate of adapters whose modules changed, by its directory's
    /// root, with the modules that changed or are new.
    members: BTreeMap<String, BTreeSet<String>>,
}

impl Changed {
    fn between(running: &[File], next: &[File]) -> Result<Self, Error> {
        let before = running
            .iter()
            .map(|file| (file.path(), file))
            .collect::<BTreeMap<_, _>>();
        let after = next
            .iter()
            .map(|file| (file.path(), file))
            .collect::<BTreeMap<_, _>>();
        let mut members = BTreeMap::<String, BTreeSet<String>>::new();
        let paths = before.keys().chain(after.keys()).collect::<BTreeSet<_>>();
        for path in paths {
            let (old, new) = (before.get(path), after.get(path));
            if old.map(|file| file.digest()) == new.map(|file| file.digest()) {
                continue;
            }
            match *path {
                TABLES_PATH | BINDINGS_PATH => {}
                SURFACE_PATH => {
                    let stamps = |file: Option<&&File>| {
                        file.map(|file| {
                            String::from_utf8_lossy(file.bytes())
                                .lines()
                                .filter(|line| {
                                    !line.starts_with(FINGERPRINT) && !line.starts_with(PROFILE)
                                })
                                .collect::<String>()
                        })
                    };
                    if stamps(old) != stamps(new) {
                        return Err(Error::Changes(SURFACE_PATH.into()));
                    }
                }
                path => {
                    let (root, file) =
                        adapter_module(path).ok_or_else(|| Error::Changes(path.into()))?;
                    let modules = members.entry(root.to_owned()).or_default();
                    // A module that's gone leaves the tables, and one that
                    // changed or is new is the piece's.
                    if new.is_some()
                        && let Some(module) = file.strip_suffix(".rs")
                        && file != DECLARATIONS
                        && file != APPLICATIONS
                    {
                        modules.insert(module.to_owned());
                    }
                }
            }
        }
        Ok(Self { members })
    }

    /// The piece's sources, by their paths under its `src`: its root, each
    /// crate of adapters' changed modules and application helpers, the new
    /// tables with the changed modules' lines naming the piece's, and the
    /// new build's facade bindings and carrier.
    fn sources(&self, next: &[File], carrier: &[u8]) -> Result<Vec<(String, Vec<u8>)>, Error> {
        let file = |path: &str| {
            next.iter()
                .find(|file| file.path() == path)
                .map(File::bytes)
                .ok_or_else(|| Error::Changes(path.into()))
        };
        let surface = String::from_utf8_lossy(file(SURFACE_PATH)?).into_owned();
        let fingerprint = surface
            .lines()
            .find_map(|line| line.strip_prefix(FINGERPRINT))
            .and_then(|line| line.strip_suffix(';'))
            .ok_or_else(|| Error::Changes(SURFACE_PATH.into()))?
            .to_owned();
        let mut tables = String::from_utf8_lossy(file(TABLES_PATH)?).into_owned();
        // An adapter module of the program's own crate is the runner
        // binary's, which no piece reaches.
        if tables.contains("crate::__rawr_adapters::") {
            return Err(Error::Changes(TABLES_PATH.into()));
        }
        let mut root = String::from(
            "#![forbid(unsafe_code)]\n\
             #![allow(dead_code, unused_imports, unused_extern_crates)]\n\
             // A grown piece (D1149): the modules of adapters the runner's\n\
             // floor lacks, and the tables of the build it grows to.\n\
             extern crate rawr as __rawr_internal;\n\
             extern crate rawr_generated_runner_floor as __rawr_floor;\n\
             use ::rawr_generated_runner_base::*;\n",
        );
        let mut sources = Vec::new();
        for (member, modules) in &self.members {
            let key = format!(
                "rawr_generated_runner_adapters_{}",
                member.replace('-', "_")
            );
            let module = format!("__rawr_piece_{}", member.replace('-', "_"));
            root.push_str(&format!(
                "pub mod {module} {{\n    \
                 use ::rawr_generated_runner_base::__rawr_runner::*;\n    \
                 pub use ::{key}::__rawr_adapters::*;\n    \
                 #[path = \"{APPLICATIONS}\"]\n    \
                 mod rawr_applications;\n"
            ));
            let directory = format!("{DIRECTORY}/{ADAPTERS}{member}/src");
            // An inline module's `#[path]` starts in its own directory.
            sources.push((
                format!("{module}/{APPLICATIONS}"),
                file(&format!("{directory}/{APPLICATIONS}"))?.to_vec(),
            ));
            for name in modules {
                root.push_str(&format!(
                    "    #[path = \"{name}.rs\"]\n    pub mod {name};\n"
                ));
                sources.push((
                    format!("{module}/{name}.rs"),
                    file(&format!("{directory}/{name}.rs"))?.to_vec(),
                ));
                tables = tables.replace(
                    &format!("::{key}::__rawr_adapters::{name}::ADAPTERS,"),
                    &format!("crate::{module}::{name}::ADAPTERS,"),
                );
            }
            root.push_str("}\n");
        }
        root.push_str(&format!(
            "use ::rawr_generated_runner_base::__rawr_runner::{{Adapter, Surface}};\n\
             include!(\"rawr_tables.rs\");\n\
             static GENERATED_MANIFEST: &[u8] = include_bytes!(\"carrier\");\n\
             static IMPORTED_BINDINGS: &[u8] = include_bytes!(\"imported_bindings.bin\");\n\
             static SURFACE: Surface = Surface::new(\n    \
                 ADAPTER_MODULES,\n    \
                 STRUCTURAL_ROWS,\n    \
                 GENERATED_MANIFEST,\n    \
                 IMPORTED_BINDINGS,\n    \
                 {fingerprint},\n\
             );\n\
             __rawr_floor::register_piece!(&SURFACE);\n"
        ));
        sources.push(("lib.rs".to_owned(), root.into_bytes()));
        sources.push(("rawr_tables.rs".to_owned(), tables.into_bytes()));
        sources.push(("carrier".to_owned(), carrier.to_vec()));
        sources.push((
            "imported_bindings.bin".to_owned(),
            file(BINDINGS_PATH)?.to_vec(),
        ));
        Ok(sources)
    }

    /// The crates the piece names, each by the name its modules give it,
    /// with the metadata file the floor's build linked: each changed crate
    /// of adapters' dependencies, as its manifest names them, and that
    /// crate itself.
    fn externs(&self, next: &[File], units: &Units) -> Result<Vec<(String, PathBuf)>, Error> {
        let mut externs = BTreeMap::new();
        let mut unit = |name: &str, package: &str| -> Result<(), Error> {
            match units.packages.get(package).map(Vec::as_slice) {
                Some([(_, path)]) => {
                    externs.insert(name.to_owned(), path.clone());
                    Ok(())
                }
                // One the floor's build didn't compile, as rawr's runtime,
                // compiled once per machine, is found on the link search.
                None => Ok(()),
                Some(_) => Err(Error::Unit(package.into())),
            }
        };
        // The tables name every crate of adapters, and the base.
        for package in units.packages.keys() {
            if package.starts_with("rawr-generated-runner-") {
                unit(&package.replace('-', "_"), package)?;
            }
        }
        for member in self.members.keys() {
            let manifest = format!("{DIRECTORY}/{ADAPTERS}{member}/Cargo.toml");
            let text = next
                .iter()
                .find(|file| file.path() == manifest)
                .map(|file| String::from_utf8_lossy(file.bytes()).into_owned())
                .ok_or_else(|| Error::Changes(manifest.clone().into()))?;
            let document = text
                .parse::<toml_edit::DocumentMut>()
                .map_err(|_| Error::Changes(manifest.clone().into()))?;
            if let Some(package) = document
                .get("package")
                .and_then(|package| package.get("name"))
                .and_then(toml_edit::Item::as_str)
            {
                unit(&package.replace('-', "_"), package)?;
            }
            let dependencies = document
                .get("dependencies")
                .and_then(toml_edit::Item::as_table_like);
            for (key, value) in dependencies.into_iter().flat_map(|table| table.iter()) {
                let package = value
                    .get("package")
                    .and_then(toml_edit::Item::as_str)
                    .unwrap_or(key);
                unit(&key.replace('-', "_"), package)?;
            }
        }
        Ok(externs.into_iter().collect())
    }
}

/// A symbol the library at `library`, the piece `crate_name`, defines and
/// exports that is not its own: neither its registration nor of its crate,
/// as every monomorphization it makes is named with it. Read with `nm`;
/// where `nm` isn't there, none is found.
fn foreign_symbol(library: &Path, crate_name: &str) -> Option<String> {
    let output = Command::new("nm")
        .args(["-g", "-U", "-j"])
        .arg(library)
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|symbol| {
            !symbol.is_empty()
                && !symbol.contains(crate_name)
                && symbol.trim_start_matches('_') != "rawr_piece_register"
        })
        .map(str::to_owned)
}

/// The root and file of an adapter module's path, as
/// `rawr-crates/adapters-iced/src/rawr_adapters_iced_3.rs`.
fn adapter_module(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix(DIRECTORY)?.strip_prefix('/')?;
    let rest = rest.strip_prefix(ADAPTERS)?;
    let (root, file) = rest.split_once("/src/")?;
    (!file.contains('/') && file != "lib.rs" && file.ends_with(".rs")).then_some((root, file))
}

#[cfg(test)]
mod tests;
