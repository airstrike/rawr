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
//!
//! The generator names the base's families, wrappers, place descriptors and
//! the like by what they are, so a build that needs one more adds items to
//! the base and leaves the rest as they were. A piece holds such new items
//! too, beside the modules that name them: nothing in the floor can name
//! an item the floor's base lacks. A statement the base's registration of
//! native sequences gains, the piece runs as it loads: each registers once,
//! whoever runs it first. Any other item of the base that changed, or a new
//! impl for a type the floor declares, which only the base may write, needs
//! a new runner. So does any other difference, as a new dependency,
//! new proxies or another profile.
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
use crate::runner::workspace::item;
use crate::runner::workspace::member::DIRECTORY;
use crate::runner::workspace::{DIGESTS_EXTENSION, TABLES_PATH, TABLE_DIGESTS_PATH};
use rawr_import_model::runner::manifest::File;

/// The runner binary's module, whose items under `#[cfg(test)]` no runner
/// builds.
const RUNNER_PATH: &str = "src/rawr_runner.rs";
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
/// The base crate's sources a piece may add items to: its families, its
/// impls and its trait imports, under [`DIRECTORY`].
const BASE_ITEMS: [&str; 3] = [
    "base/src/rawr_families.rs",
    "base/src/rawr_impls.rs",
    "base/src/rawr_traits.rs",
];
/// The base's function that registers each native sequence's type, whose
/// new statements a piece runs as it loads.
const REGISTRATIONS: &str = "register_native_sequences";
/// The piece's function of the registrations it adds, in [`BASE_MODULE`].
const PIECE_REGISTRATIONS: &str = "rawr_piece_registrations";
/// The base crate's manifest, under [`DIRECTORY`].
const BASE_MANIFEST: &str = "base/Cargo.toml";
/// The piece's module of the items it adds to the base.
const BASE_MODULE: &str = "__rawr_piece_base";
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
    /// The piece defines a symbol the floor defines too, as a copy of a
    /// crate the floor holds would, which the loader could bind in place
    /// of the floor's (D1155.2).
    #[error("the piece defines `{0}`, which the floor defines too")]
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
    let exports = directory.join(format!("floor-{digest}.exports"));
    if let Some(symbol) = foreign_symbol(&building, &units.floor, &exports) {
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
    /// The items the new build adds to the base, each whole.
    base: Vec<String>,
    /// The statements the new build adds to the base's registrations.
    registrations: Vec<String>,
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
        let mut base = Added::default();
        let paths = before.keys().chain(after.keys()).collect::<BTreeSet<_>>();
        for path in paths {
            let (old, new) = (before.get(path), after.get(path));
            if old.map(|file| file.digest()) == new.map(|file| file.digest()) {
                continue;
            }
            match *path {
                TABLES_PATH | TABLE_DIGESTS_PATH | BINDINGS_PATH => {}
                // Its tests, as the producers of each adapter's value, are
                // never built into a runner.
                RUNNER_PATH if built(old) == built(new) => {}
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
                path if under_base(path) => {
                    let text = |file: Option<&&File>| {
                        file.map_or_else(String::new, |file| {
                            String::from_utf8_lossy(file.bytes()).into_owned()
                        })
                    };
                    base.add(path, &text(old), &text(new));
                }
                path => {
                    let (root, file) =
                        adapter_module(path).ok_or_else(|| Error::Changes(path.into()))?;
                    let modules = members.entry(root.to_owned()).or_default();
                    // A module that's gone leaves the tables, and one that
                    // changed or is new is the piece's, as is one whose
                    // table's digests changed.
                    if new.is_some()
                        && let Some(module) =
                            file.strip_suffix(".rs").or_else(|| module_of_digests(file))
                        && file != DECLARATIONS
                        && file != APPLICATIONS
                    {
                        modules.insert(module.to_owned());
                    }
                }
            }
        }
        let registrations = std::mem::take(&mut base.registrations);
        Ok(Self {
            members,
            base: base.finish()?,
            registrations,
        })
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
             extern crate rawr_runtime as __rawr_runtime;\n\
             extern crate rawr_package as __rawr_package;\n\
             extern crate rawr_generated_runner_floor as __rawr_floor;\n\
             use ::rawr_generated_runner_base::*;\n",
        );
        for alias in self.aliases(next)? {
            root.push_str(&format!(
                "extern crate {} as {};\n",
                alias.source, alias.alias
            ));
        }
        let mut sources = Vec::new();
        // The base's new items, which the modules beside them name through
        // their `use super::*`.
        let added = if self.base.is_empty() && self.registrations.is_empty() {
            ""
        } else {
            root.push_str(&format!(
                "#[path = \"{BASE_MODULE}.rs\"]\npub mod {BASE_MODULE};\n"
            ));
            let mut module = String::from(
                "#[allow(unused_imports)]\n\
                 use ::rawr_generated_runner_base::__rawr_runner::*;\n\
                 #[allow(unused_imports)]\n\
                 use ::rawr_generated_runner_base::__rawr_runner::rawr_traits::*;\n",
            );
            for item in &self.base {
                module.push_str(item);
                module.push('\n');
            }
            if !self.registrations.is_empty() {
                module.push_str(&format!("pub fn {PIECE_REGISTRATIONS}() {{\n"));
                for statement in &self.registrations {
                    module.push_str(&format!("    {statement}\n"));
                }
                module.push_str("}\n");
            }
            sources.push((format!("{BASE_MODULE}.rs"), module.into_bytes()));
            "    pub use crate::__rawr_piece_base::*;\n"
        };
        for (member, modules) in &self.members {
            let key = format!(
                "rawr_generated_runner_adapters_{}",
                member.replace('-', "_")
            );
            let module = format!("__rawr_piece_{}", member.replace('-', "_"));
            root.push_str(&format!(
                "pub mod {module} {{\n    \
                 use ::rawr_generated_runner_base::__rawr_runner::*;\n    \
                 pub use ::{key}::__rawr_adapters::*;\n\
                 {added}    \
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
                sources.push((
                    format!("{module}/{name}.{DIGESTS_EXTENSION}"),
                    file(&format!("{directory}/{name}.{DIGESTS_EXTENSION}"))?.to_vec(),
                ));
                tables = tables.replace(
                    &format!("::{key}::__rawr_adapters::{name}::ADAPTERS,"),
                    &format!("crate::{module}::{name}::ADAPTERS,"),
                );
            }
            root.push_str("}\n");
        }
        let registration = if self.registrations.is_empty() {
            String::from("&SURFACE")
        } else {
            format!("&SURFACE, crate::{BASE_MODULE}::{PIECE_REGISTRATIONS}")
        };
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
             __rawr_floor::register_piece!({registration});\n"
        ));
        sources.push(("lib.rs".to_owned(), root.into_bytes()));
        sources.push(("rawr_tables.rs".to_owned(), tables.into_bytes()));
        sources.push((
            "rawr_tables.digests".to_owned(),
            file(TABLE_DIGESTS_PATH)?.to_vec(),
        ));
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
        // Each crate the base names that its new items and registrations
        // name too.
        if !self.base.is_empty() || !self.registrations.is_empty() {
            let base = package(next, &format!("{DIRECTORY}/{BASE_MANIFEST}"))?;
            for (name, package) in base.dependencies {
                if self
                    .base
                    .iter()
                    .chain(&self.registrations)
                    .any(|item| names_crate(item, &name))
                {
                    unit(&name, &package)?;
                }
            }
        }
        // Each crate the piece's sources name by an alias of a crate of
        // the runner.
        for alias in self.aliases(next)? {
            unit(&alias.source, &alias.package)?;
        }
        // Each crate of adapters with changed modules, and each crate it
        // depends on that those modules or its helpers name: the floor may
        // link two versions of one it never names, as two `read-fonts`.
        for (member, modules) in &self.members {
            let directory = format!("{DIRECTORY}/{ADAPTERS}{member}");
            let texts = modules
                .iter()
                .map(|module| format!("{directory}/src/{module}.rs"))
                .chain([format!("{directory}/src/{APPLICATIONS}")])
                .filter_map(|path| next.iter().find(|file| file.path() == path))
                .map(|file| String::from_utf8_lossy(file.bytes()).into_owned())
                .collect::<Vec<_>>();
            let member = package(next, &format!("{directory}/Cargo.toml"))?;
            if let Some(name) = member.name {
                unit(&name.replace('-', "_"), &name)?;
            }
            for (name, package) in member.dependencies {
                if texts.iter().any(|text| names_crate(text, &name)) {
                    unit(&name, &package)?;
                }
            }
        }
        Ok(externs.into_iter().collect())
    }

    /// Each alias a crate of the runner gives a crate it depends on, as
    /// `__rawr_crate_iced_widget_8f538ad1dcda7b09`, that the piece's
    /// sources name: the base's and each changed crate of adapters'.
    fn aliases(&self, next: &[File]) -> Result<Vec<Alias>, Error> {
        let text = |path: &str| {
            next.iter()
                .find(|file| file.path() == path)
                .map(|file| String::from_utf8_lossy(file.bytes()).into_owned())
        };
        let mut texts = self
            .base
            .iter()
            .chain(&self.registrations)
            .cloned()
            .collect::<Vec<_>>();
        let mut holders = vec![format!("{DIRECTORY}/base")];
        for (member, modules) in &self.members {
            let directory = format!("{DIRECTORY}/{ADAPTERS}{member}");
            texts.extend(
                modules
                    .iter()
                    .map(|module| format!("{directory}/src/{module}.rs"))
                    .chain([format!("{directory}/src/{APPLICATIONS}")])
                    .filter_map(|path| text(&path)),
            );
            holders.push(directory);
        }
        let mut aliases = BTreeMap::new();
        for holder in holders {
            let Some(library) = text(&format!("{holder}/src/lib.rs")) else {
                continue;
            };
            let declared = library
                .lines()
                .filter_map(|line| {
                    line.trim()
                        .strip_prefix("extern crate ")?
                        .strip_suffix(';')?
                        .split_once(" as ")
                })
                .filter(|(_, alias)| {
                    !aliases.contains_key(*alias)
                        && texts.iter().any(|text| names_crate(text, alias))
                })
                .map(|(source, alias)| (source.to_owned(), alias.to_owned()))
                .collect::<Vec<_>>();
            if declared.is_empty() {
                continue;
            }
            let manifest = package(next, &format!("{holder}/Cargo.toml"))?;
            for (source, alias) in declared {
                let package = manifest
                    .dependencies
                    .iter()
                    .find(|(name, _)| *name == source)
                    .map(|(_, package)| package.clone())
                    .ok_or_else(|| Error::Changes(format!("the crate `{source}`").into()))?;
                aliases.insert(
                    alias.clone(),
                    Alias {
                        alias,
                        source,
                        package,
                    },
                );
            }
        }
        Ok(aliases.into_values().collect())
    }
}

/// A crate a piece names by an alias a crate of the runner gives it.
struct Alias {
    /// The alias, as `__rawr_crate_iced_widget_8f538ad1dcda7b09`.
    alias: String,
    /// The crate's name in the manifest, as `__rawr_source_iced_widget`.
    source: String,
    /// Its package.
    package: String,
}

/// What a crate's manifest says a piece needs of it.
struct Package {
    /// Its package's name.
    name: Option<String>,
    /// Each crate it depends on, by the name its code gives it, with its
    /// package.
    dependencies: Vec<(String, String)>,
}

/// What the manifest at `path` of the build `next` says.
fn package(next: &[File], path: &str) -> Result<Package, Error> {
    let unreadable = || Error::Changes(path.into());
    let text = next
        .iter()
        .find(|file| file.path() == path)
        .map(|file| String::from_utf8_lossy(file.bytes()).into_owned())
        .ok_or_else(unreadable)?;
    let document = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| unreadable())?;
    let name = document
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml_edit::Item::as_str)
        .map(str::to_owned);
    let dependencies = document
        .get("dependencies")
        .and_then(toml_edit::Item::as_table_like)
        .into_iter()
        .flat_map(|table| table.iter())
        .map(|(key, value)| {
            let package = value
                .get("package")
                .and_then(toml_edit::Item::as_str)
                .unwrap_or(key);
            (key.replace('-', "_"), package.to_owned())
        })
        .collect();
    Ok(Package { name, dependencies })
}

/// Whether `text` names the crate `name` as a path's first segment.
fn names_crate(text: &str, name: &str) -> bool {
    let ident = |character: char| character.is_ascii_alphanumeric() || character == '_';
    text.match_indices(name)
        .any(|(at, _)| !text[..at].ends_with(ident) && text[at + name.len()..].starts_with("::"))
}

/// The items of `file` a runner builds: each but those under `#[cfg(test)]`.
fn built(file: Option<&&File>) -> Option<Vec<String>> {
    let text = String::from_utf8_lossy(file?.bytes()).into_owned();
    Some(
        item::split(&text)
            .iter()
            .map(|found| found.text.trim())
            .filter(|text| !text.starts_with("#[cfg(test)]"))
            .map(str::to_owned)
            .collect(),
    )
}

/// Whether `path` is a source of the base a piece may add items to.
fn under_base(path: &str) -> bool {
    path.strip_prefix(DIRECTORY)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|file| BASE_ITEMS.contains(&file))
}

/// The items a new build adds to the base's sources, as a piece holds them.
#[derive(Default)]
struct Added {
    /// Each new item's text, with the path of its source.
    items: Vec<(String, String)>,
    /// The names the running base's items declare.
    declared: BTreeSet<String>,
    /// The statements the base's registrations gain.
    registrations: Vec<String>,
}

impl Added {
    /// Add what the base's source `path` gains from `old` to `new`: each
    /// item `new` has that `old` lacks.
    fn add(&mut self, path: &str, old: &str, new: &str) {
        let old = item::split(old);
        let kept = old
            .iter()
            .map(|found| found.text.trim())
            .collect::<BTreeSet<_>>();
        self.declared.extend(
            old.iter()
                .filter(|found| found.declares)
                .filter_map(|found| found.name.clone()),
        );
        let registers =
            |found: &item::Item<'_>| found.declares && found.name.as_deref() == Some(REGISTRATIONS);
        let registered = old
            .iter()
            .find(|found| registers(found))
            .map(|found| statements(found.text));
        for found in item::split(new) {
            if kept.contains(found.text.trim()) {
                continue;
            }
            // A registration the running base made already is made again
            // by no one.
            if let Some(registered) = &registered
                && registers(&found)
            {
                self.registrations.extend(
                    statements(found.text)
                        .into_iter()
                        .filter(|statement| !registered.contains(statement))
                        .map(str::to_owned),
                );
                continue;
            }
            self.items
                .push((found.text.trim().to_owned(), path.to_owned()));
        }
    }

    /// The new items. One that declares a name the running base declares
    /// changed that item, which the base must hold. An impl among them must
    /// be for a type or of a trait a new item declares: one for the floor's
    /// type of its trait is the base's to write, as the orphan rule says.
    fn finish(self) -> Result<Vec<String>, Error> {
        let parsed = self
            .items
            .iter()
            .map(|(text, path)| (item::split(text), path))
            .collect::<Vec<_>>();
        let declared = parsed
            .iter()
            .flat_map(|(items, _)| items)
            .filter(|found| found.declares)
            .filter_map(|found| found.name.as_deref())
            .collect::<BTreeSet<_>>();
        for (items, path) in &parsed {
            if let Some(name) = items
                .iter()
                .filter(|found| found.declares)
                .filter_map(|found| found.name.as_deref())
                .find(|name| self.declared.contains(*name))
            {
                return Err(Error::Changes(format!("`{name}` in {path}").into()));
            }
            for found in items.iter().filter(|found| !found.declares) {
                let own = |name: &Option<String>| {
                    name.as_deref().is_some_and(|name| declared.contains(name))
                };
                if !own(&found.name) && !own(&found.implements) {
                    let name = found.name.as_deref().unwrap_or("a type");
                    return Err(Error::Changes(
                        format!("an impl for `{name}` in {path}").into(),
                    ));
                }
            }
        }
        Ok(self.items.into_iter().map(|(text, _)| text).collect())
    }
}

/// The statements of the function `text` declares, each trimmed.
fn statements(text: &str) -> Vec<&str> {
    let body = match (text.find('{'), text.rfind('}')) {
        (Some(open), Some(close)) if open < close => &text[open + 1..close],
        _ => "",
    };
    item::split(body)
        .iter()
        .map(|found| found.text.trim())
        .filter(|statement| !statement.is_empty())
        .collect()
}

/// A symbol the library at `library`, a piece, defines and exports that the
/// floor at `floor` exports too, other than its registration: an item of a
/// crate the piece holds a copy of. A generic instance the piece makes, as
/// `<Take<I> as Iterator>::for_each` at its own types, is named by a hash of
/// the crate that made it, so it never matches one of the floor's. Read
/// with `nm`, the floor's once into `exports`, as a floor never changes;
/// where `nm` isn't there, none is found.
fn foreign_symbol(library: &Path, floor: &Path, exports: &Path) -> Option<String> {
    let floor: BTreeSet<String> = match fs::read_to_string(exports) {
        Ok(text) => text.lines().map(str::to_owned).collect(),
        Err(_) => {
            let symbols = exported(floor)?;
            let text = symbols.iter().fold(String::new(), |mut text, symbol| {
                text.push_str(symbol);
                text.push('\n');
                text
            });
            // Written whole under another name, then named, so a reader
            // never sees part of it.
            let partial = exports.with_extension("partial");
            if fs::write(&partial, text).is_ok() {
                drop(fs::rename(&partial, exports));
            }
            symbols
        }
    };
    exported(library)?.into_iter().find(|symbol| {
        floor.contains(symbol) && symbol.trim_start_matches('_') != "rawr_piece_register"
    })
}

/// The symbols the library at `library` defines and exports.
fn exported(library: &Path) -> Option<BTreeSet<String>> {
    let output = Command::new("nm")
        .args(["-g", "-U", "-j"])
        .arg(library)
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    Some(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|symbol| !symbol.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

/// The root and file of an adapter module's path, as
/// `rawr-crates/adapters-iced/src/rawr_adapters_iced_3.rs`.
fn adapter_module(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix(DIRECTORY)?.strip_prefix('/')?;
    let rest = rest.strip_prefix(ADAPTERS)?;
    let (root, file) = rest.split_once("/src/")?;
    let module = file.ends_with(".rs") || module_of_digests(file).is_some();
    (!file.contains('/') && file != "lib.rs" && module).then_some((root, file))
}

/// The module whose table reads the blob of digests `file`.
fn module_of_digests(file: &str) -> Option<&str> {
    file.strip_suffix(DIGESTS_EXTENSION)?.strip_suffix('.')
}

#[cfg(test)]
mod tests;
