//! rawr's own runtime, compiled once per machine (D620).
//!
//! A runner needs the `rawr` crate and its dependencies. Compiled in each
//! project's build directory, they cost about 85 s on every project's first
//! `rawr run` (T280). Instead, the user's cargo compiles them once into
//! `runtime/<key>` in rawr's home, on the project's toolchain, and each
//! runner links that copy: `extern crate rawr as __rawr_internal;`,
//! `extern crate rawr_runtime as __rawr_runtime;` and
//! `extern crate rawr_package as __rawr_package;` in each crate root, and
//! link search paths from its build script (D614, D1168.3).
//!
//! The key covers everything that changes the compiled runtime: rawr's
//! version and sources (which carry the lockfile its dependencies resolve
//! from), the full `rustc -vV` of the project's compiler, which names its
//! commit and host target, the runtime's manifest with its features and
//! profile, the `[profile.dev]` tables of the Cargo config files the build
//! reads (the user's Cargo home among them), the opt-level setting, the
//! flags of a runner's floor, which the runtime compiles with too so a
//! canonical copy's rawr-field is the runtime's (D1195.1), and the
//! hashing seed rawr's build script reads. A key that misses compiles a new entry, so a runner never links a
//! copy compiled for another key. An entry holds only copies of the
//! libraries a runner links: every entry whose key agrees but for rawr's
//! sources compiles in one shared cargo build directory (`build`), so a new
//! build of rawr recompiles only the crates whose sources changed (#1983).
//!
//! An entry records its compiler's lineage (`toolchain`, a digest of its
//! `rustc -vV`). Compiling a new entry replaces the entries of its lineage:
//! each one that no build leases and no installed rawr links goes then,
//! with the build directory only it named (#2046). Entries of other
//! compilers stay for the projects that pin them.
//!
//! A project that can't link the shared copy compiles rawr in its own build
//! directory, as before, and says why:
//! - a runner that links rawr-iced, which depends on the project's iced and
//!   so on rawr from the project's build (D601);
//! - a crate both the project and rawr name whose types cross between them,
//!   such as `futures_core::Stream`, which rustc reports as two versions of
//!   one crate (D613.3);
//! - a native static library that both link from different packages, or
//!   from one package at versions Cargo keeps apart (`native`);
//! - the project's own rustflags, `CARGO_INCREMENTAL`, or a profile setting
//!   no package table takes (`panic`, `lto`, `rpath`), which compile the
//!   rawr-field its canonical copies depend on apart from the runtime's
//!   (D1195.1). Both sides write rawr-field's own table (`field_profile`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use sha2::{Digest as _, Sha256};
use toml_edit::{DocumentMut, Item, Table};

use crate::cargo::config::{
    COMPILER_PACKAGES, INTERNAL_ALIAS, PACKAGE_ALIAS, PACKAGE_TIER, RUNTIME_ALIAS, RUNTIME_PACKAGE,
};
use crate::node;

mod build;
mod native;
mod source;
pub(crate) mod users;

/// What an entry's key covers: its build's base key and the host's digest.
const DOMAIN: &[u8] = b"rawr.runtime/v7";
/// The shared runtime's wrapper package, which only depends on `rawr`.
const PACKAGE: &str = "rawr-shared-runtime";
/// The generated runner's package in its lockfile.
const RUNNER: &str = "rawr-generated-runner";
/// rawr's field crate, which each canonical copy depends on and the runtime
/// re-exports (D1194.1).
const FIELD: &str = "rawr-field";
/// The profile the runner builds with: `cargo build`'s.
const PROFILE: &str = "dev";
/// The user setting that lowers the runtime's opt-level (T302).
pub const OPT_LEVEL: &str = "RAWR_RUNTIME_OPT_LEVEL";
/// The opt-level of the runtime (`rawr` and its dependencies) when
/// [`OPT_LEVEL`] is unset.
const DEFAULT_OPT_LEVEL: &str = "3";
/// In `<target>/rawr`: the runner this project could not link to the
/// shared runtime, and why.
const LOCAL: &str = "runtime-local";
/// In an entry: the digest of the compiler that compiled it, the lineage a
/// new entry replaces.
const LINEAGE: &str = "toolchain";
/// In the runner's directory: the pruned lockfile's digest, then the lock
/// cargo settled it to.
const SETTLED: &str = "rawr-settled-lock";

/// One compiled runtime, leased for as long as a runner build links it.
pub(crate) struct Runtime {
    lib: PathBuf,
    stamp: PathBuf,
    key: String,
    native: BTreeSet<native::Link>,
    /// The project's cargo, which settles the runner's lockfile.
    cargo: PathBuf,
    /// The path the runtime compiled rawr-field from, which the runner
    /// patches it in at (D1195.1).
    field: PathBuf,
    /// The opt-level setting the runtime compiled at.
    level: Item,
    /// A shared lock on the entry: cleanup never removes it while held.
    _lease: File,
}

/// The opt-level the runtime's `rawr` crate compiles at: [`OPT_LEVEL`] when
/// it is set, else 3. `Err` names a value cargo does not take.
pub(crate) fn opt_level(environment: &crate::cargo::config::Environment) -> Result<Item, String> {
    let value = environment
        .entries()
        .find_map(|(key, value)| (key == OPT_LEVEL).then_some(value))
        .unwrap_or(DEFAULT_OPT_LEVEL)
        .trim();
    match value {
        "0" | "1" | "2" | "3" => Ok(toml_edit::value(i64::from(
            value.as_bytes()[0].saturating_sub(b'0'),
        ))),
        "s" | "z" => Ok(toml_edit::value(value)),
        _ => Err(format!(
            "{OPT_LEVEL} is `{value}`, and it takes 0, 1, 2, 3, s or z"
        )),
    }
}

/// Use the shared runtime for the runner whose generated `manifest` and
/// `lock` are given, compiling it first on a miss. `None` when this runner
/// links rawr from the project's build instead, which has said why.
pub(crate) fn prepare(
    compilers: &mut Compilers,
    context: &crate::context::Context,
    manifest: &[u8],
    lock: &[u8],
) -> Result<Option<Runtime>, node::Error> {
    // The compile a start began ahead ends first, so this finds it built.
    let ahead = AHEAD.lock().ok().and_then(|mut ahead| ahead.take());
    if let Some(ahead) = ahead {
        let _ = ahead.join();
    }
    let transform = |reason: String| node::Error::Transform(reason.into_boxed_str());
    let text = std::str::from_utf8(manifest).map_err(|error| transform(error.to_string()))?;
    let document = text
        .parse::<DocumentMut>()
        .map_err(|error| transform(error.to_string()))?;
    let Some((root, dependency)) = internal(&document) else {
        return Ok(None);
    };
    // The shared runtime is compiled for the host. A runner Cargo builds
    // for another target, such as a browser's wasm32 (#1395), compiles
    // rawr for that target with its own dependencies.
    if context.target() != crate::cargo::toolchain::HOST {
        crate::progress::note(
            "runtime-local",
            &format!(
                "rawr: building rawr's runtime in this project for `{}`",
                context.target()
            ),
        );
        return Ok(None);
    }
    let lock_text = std::str::from_utf8(lock).map_err(|error| transform(error.to_string()))?;
    if let Some(dependent) = rawr_dependent(lock_text) {
        crate::progress::note(
            "runtime-local",
            &format!(
                "rawr: building rawr's runtime in this project: `{dependent}` depends on rawr"
            ),
        );
        return Ok(None);
    }
    let marker = context.rawr().join(LOCAL);
    let runner = runner_digest(manifest, lock);
    if let Ok(recorded) = fs::read_to_string(&marker)
        && let Some((digest, reason)) = recorded.split_once('\n')
    {
        if digest == runner {
            crate::progress::note(
                "runtime-local",
                &format!(
                    "rawr: building rawr's runtime in this project: {}",
                    reason.trim()
                ),
            );
            return Ok(None);
        }
        let _ = fs::remove_file(&marker);
    }
    let Some(toolchain) = Toolchain::for_context(compilers, context)? else {
        crate::progress::note(
            "runtime-local",
            "rawr: building rawr's runtime in this project: the project's compiler is unknown",
        );
        return Ok(None);
    };
    shared(&root, dependency, &toolchain, context.environment()).map(|(runtime, _)| Some(runtime))
}

/// What a launch's block calls compiling the runtime.
const COMPILING: &str = "compiling the runtime";

/// The compile of the runtime a start began ahead ([`warm_ahead`]).
static AHEAD: std::sync::Mutex<Option<std::thread::JoinHandle<()>>> = std::sync::Mutex::new(None);

/// Compile the shared runtime the project in `directory` links on a thread
/// of its own, from the start of a launch: nothing the launch prepares
/// before its runner's build reads it, so it compiles alongside the
/// dependencies' build and the program's check, and the runner's build
/// waits for it only if it is still going. It compiles under the key a
/// runner's build asks for, as `rawr cache warm` does. A runner that can't
/// link the shared runtime never asks for it, and a compile that fails is
/// the runner's to say, as it compiles again.
pub fn warm_ahead(directory: &Path) {
    let Ok(mut ahead) = AHEAD.lock() else {
        return;
    };
    if ahead.as_ref().is_some_and(|ahead| !ahead.is_finished()) {
        return;
    }
    let directory = directory.to_path_buf();
    *ahead = std::thread::Builder::new()
        .name("rawr-runtime".into())
        .spawn(move || {
            crate::progress::lane(COMPILING, || drop(warm(&directory)));
        })
        .ok();
}

/// Compile the shared runtime the project in `directory` links, as its
/// first `rawr run` would: rawr's crate as a runner names it, on the
/// compiler and with the environment the project's `cargo build` uses. In a
/// directory outside any project, that is the compiler rustup picks there.
/// `Ok(true)` when this call compiled it, `Ok(false)` when it was built.
pub fn warm(directory: &Path) -> Result<bool, node::Error> {
    let limits = crate::cargo::Limits::standard();
    let provenance = crate::cargo::config::Provenance::discover(
        directory,
        None,
        crate::cargo::config::Environment::capture()?,
        Some(crate::cargo::toolchain::HOST),
        "dev",
        crate::process::parallelism::Proof::discover()?,
        &limits,
    )?;
    let toolchain = Compilers::default().query(
        directory,
        provenance.environment(),
        provenance
            .compiler(directory)
            .configured()
            .map(Path::to_path_buf),
    )?;
    let manifest = crate::cargo::internal_manifest()?;
    let document = manifest
        .parse::<DocumentMut>()
        .map_err(|error| node::Error::Transform(error.to_string().into_boxed_str()))?;
    let (root, dependency) = internal(&document).ok_or(node::Error::State(
        "the manifest of rawr's own crate names no rawr dependency",
    ))?;
    shared(&root, dependency, &toolchain, provenance.environment()).map(|(_, compiled)| compiled)
}

/// The runner's dependency on rawr's crate in its manifest `document`, with
/// the path of rawr's sources.
fn internal(document: &DocumentMut) -> Option<(PathBuf, &dyn toml_edit::TableLike)> {
    let dependency = document
        .get("dependencies")
        .and_then(|table| table.get(INTERNAL_ALIAS))
        .and_then(Item::as_table_like)?;
    let root = dependency
        .get("path")
        .and_then(Item::as_str)
        .map(PathBuf::from)?;
    Some((root, dependency))
}

/// The shared runtime of rawr at `root`, as `dependency` names it, for
/// `toolchain` in `environment`, compiled first on a miss, with whether
/// this call compiled it.
fn shared(
    root: &Path,
    dependency: &dyn toml_edit::TableLike,
    toolchain: &Toolchain,
    environment: &crate::cargo::config::Environment,
) -> Result<(Runtime, bool), node::Error> {
    let host = rawr_import_model::host::carried_digest();
    let build = build::Build::plan(root, dependency, toolchain, environment, &host)?;
    let key = build.entry_key(&host);
    let runtimes = runtimes()?;
    let entry = runtimes.join(&key[..16]);
    let (runtime, compiled) = ensure(&entry, &key, &build, toolchain, environment)?;
    // A new entry is what replaces older ones, so they go when one is
    // compiled, never on a build that reuses one.
    if compiled {
        replace(&runtimes, &entry, &lineage(toolchain));
        build::prune(&runtimes, &[build.directory()]);
    }
    Ok((runtime, compiled))
}

/// Record that the runner of `manifest` and `lock` could not link the shared
/// runtime, and why, so its next build goes straight to the project's own.
/// A changed runner tries the shared runtime again.
pub(crate) fn record_local(rawr: &Path, manifest: &[u8], lock: &[u8], reason: &str) {
    crate::progress::note(
        "runtime-local",
        &format!("rawr: building rawr's runtime in this project: {reason}"),
    );
    let _ = fs::create_dir_all(rawr);
    let _ = fs::write(
        rawr.join(LOCAL),
        format!("{}\n{reason}\n", runner_digest(manifest, lock)),
    );
}

fn runner_digest(manifest: &[u8], lock: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update((manifest.len() as u64).to_le_bytes());
    digest.update(manifest);
    digest.update(lock);
    hex(&digest.finalize())
}

/// Why a failed runner build could not link the shared runtime, from rustc's
/// and the linker's messages: a crate both name whose types cross, or a
/// symbol both define.
pub(crate) fn link_failure(stderr: &str) -> Option<String> {
    // A crate compiled with other settings than the runtime's copy has the
    // same crate id and another hash, as rawr-field does under a project's
    // own rustflags (D1195.1).
    for marker in [
        "multiple different versions of crate `",
        "two different versions of crate `",
        "found crates (`",
    ] {
        if let Some(at) = stderr.find(marker) {
            let name = stderr[at + marker.len()..].split('`').next().unwrap_or("?");
            return Some(format!(
                "`{name}` crosses between this project and rawr's shared runtime, which each \
                 compile their own"
            ));
        }
    }
    stderr.contains("duplicate symbol").then(|| {
        "a native symbol is defined both by this project and by rawr's shared runtime".to_owned()
    })
}

impl Runtime {
    /// The runner's manifest `document` without its `rawr` dependency and
    /// that crate's profile. `None`, with `document` as it was, when it
    /// names no `rawr` dependency.
    pub(crate) fn manifest(&self, document: &mut DocumentMut) -> Option<()> {
        let dependency = document
            .get_mut("dependencies")?
            .as_table_like_mut()?
            .remove(INTERNAL_ALIAS)?;
        if let Some(dependencies) = document
            .get_mut("dependencies")
            .and_then(Item::as_table_like_mut)
        {
            dependencies.remove(RUNTIME_ALIAS);
            dependencies.remove(PACKAGE_ALIAS);
        }
        let root = dependency
            .as_table_like()
            .and_then(|table| table.get("path"))
            .and_then(Item::as_str)
            .map(str::to_owned);
        self.field(document);
        if let Some(profiles) = document
            .get_mut("profile")
            .and_then(Item::as_table_like_mut)
        {
            for (_, profile) in profiles.iter_mut() {
                let Some(packages) = profile.get_mut("package").and_then(Item::as_table_like_mut)
                else {
                    continue;
                };
                let names = packages
                    .iter()
                    .map(|(name, _)| name.to_owned())
                    .filter(|name| names_rawr(name, root.as_deref()))
                    .collect::<Vec<_>>();
                for name in names {
                    packages.remove(&name);
                }
            }
        }
        Some(())
    }

    /// The runner's manifest `document` with its `[patch]` of rawr-field at
    /// the path the runtime compiled it from, and the crate at the profile
    /// the runtime compiled it at, so the canonical copies' rawr-field and
    /// the runtime's are one crate (D1195.1). rustc takes them as one only
    /// from one source path with one set of settings. A manifest with no
    /// such patch holds no copy, and is left as it is.
    fn field(&self, document: &mut DocumentMut) {
        let mut patched = false;
        let path = toml_edit::Value::from(self.field.to_string_lossy().as_ref());
        let registries = document
            .get_mut("patch")
            .and_then(Item::as_table_like_mut)
            .into_iter()
            .flat_map(|patch| patch.iter_mut())
            .filter_map(|(_, registry)| registry.as_table_like_mut());
        for registry in registries {
            for (name, entry) in registry.iter_mut() {
                let Some(entry) = entry.as_table_like_mut() else {
                    continue;
                };
                let package = entry
                    .get("package")
                    .and_then(Item::as_str)
                    .unwrap_or(name.get());
                if package == FIELD {
                    entry.insert("path", Item::Value(path.clone()));
                    patched = true;
                }
            }
        }
        if !patched {
            return;
        }
        let packages = implicit(document.as_table_mut(), "profile")
            .and_then(|profiles| implicit(profiles, PROFILE))
            .and_then(|profile| implicit(profile, "package"));
        if let Some(packages) = packages {
            packages.insert(FIELD, Item::Table(field_profile(&self.level)));
        }
    }

    /// The runner's lockfile `document` without `rawr` and what only it
    /// needs. Cargo settles it before the `--locked` build (`settle_lock`).
    /// `None`, with `document` as it was, when it has no runner.
    pub(crate) fn lock(&self, document: &mut DocumentMut) -> Option<()> {
        prune_lock(document)
    }

    /// The lock cargo settled the runner's `pruned` lock to at an earlier
    /// build, for the same `manifest`, the runner workspace's manifests: the
    /// lock this build writes instead.
    pub(crate) fn settled_lock(work: &Path, manifest: &[u8], pruned: &[u8]) -> Option<String> {
        let recorded = fs::read_to_string(work.join(SETTLED)).ok()?;
        let (digest, settled) = recorded.split_once('\n')?;
        (digest == runner_digest(manifest, pruned)).then(|| settled.to_owned())
    }

    /// The project's cargo, which settles the runner's lockfile.
    pub(crate) fn cargo(&self) -> &Path {
        &self.cargo
    }

    /// The runner's build script, which also points rustc at the runtime.
    pub(crate) fn build_script(&self, text: &str) -> Option<String> {
        let end = text.rfind('}')?;
        let lib = self.lib.to_str()?;
        let stamp = self.stamp.to_str()?;
        Some(format!(
            "{}    // rawr's runtime, compiled once in rawr's home ({key}).\n    \
             println!(\"cargo:rustc-link-search=crate={{}}\", {lib:?});\n    \
             println!(\"cargo:rustc-link-search=dependency={{}}\", {lib:?});\n    \
             println!(\"cargo:rerun-if-changed={{}}\", {stamp:?});\n{}",
            &text[..end],
            &text[end..],
            key = &self.key[..16],
        ))
    }

    /// The runner's `main.rs`, which links the runtime under the name the
    /// generated code uses.
    pub(crate) fn main(&self, text: &str) -> String {
        let mut at = 0;
        for line in text.split_inclusive('\n') {
            if !line.starts_with("#![") {
                break;
            }
            at += line.len();
        }
        format!(
            "{}extern crate rawr as {INTERNAL_ALIAS};\nextern crate rawr_runtime as {RUNTIME_ALIAS};\nextern crate rawr_package as {PACKAGE_ALIAS};\n{}",
            &text[..at],
            &text[at..]
        )
    }

    /// Why a successful runner build still can't keep the shared runtime:
    /// a static library that a build script of the project's links too,
    /// from a copy that may disagree with the runtime's (`native`).
    /// `messages` is the runner build's cargo JSON.
    pub(crate) fn native_clash(
        &self,
        messages: &crate::cargo::messages::Messages<'_>,
    ) -> Option<String> {
        native::Link::all_in(messages).iter().find_map(|project| {
            self.native
                .iter()
                .find_map(|runtime| project.conflict(runtime))
        })
    }
}

/// The table at `key` in `parent`, made implicit when it is not there, so
/// only the tables below it are written. `None` when `key` holds a value.
fn implicit<'a>(parent: &'a mut dyn toml_edit::TableLike, key: &str) -> Option<&'a mut Table> {
    parent
        .entry(key)
        .or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            Item::Table(table)
        })
        .as_table_mut()
}

/// Settle the runner's lockfile in `work`, written from the `pruned` lock
/// and `manifest`, the runner workspace's manifests, with the project's `cargo`, for a build that found no
/// lock an earlier build settled ([`Runtime::settled_lock`]). The runner
/// starts from the project's own lock when it has one (#1912): cargo adds
/// what the runner adds and keeps every version and git revision the
/// project pins, so the runner's units are the ones the project's `cargo
/// build` made. Linked to the shared runtime, that lock is pruned of rawr;
/// compiling rawr in the project, cargo adds rawr's graph to it, which the
/// harness locked rawr's crate without (#1914). Cargo re-resolves a git
/// source whose package the lock lacks at the branch head in its git
/// database, so the lock must be the whole project's, never a part (#2142).
pub(crate) fn settle_lock(
    cargo: &Path,
    work: &Path,
    project: &Path,
    environment: &crate::cargo::config::Environment,
    manifest: &[u8],
    pruned: &[u8],
) -> Result<(), node::Error> {
    let output = Command::new(cargo)
        .args(["update", "--workspace", "--offline", "--quiet"])
        .arg("--manifest-path")
        .arg(work.join("Cargo.toml"))
        .current_dir(project)
        .env_clear()
        .envs(environment.entries())
        .stdin(Stdio::null())
        .output()
        .map_err(|source| node::Error::Io {
            operation: "settle the runner's lockfile",
            path: cargo.to_path_buf(),
            source,
        })?;
    if !output.status.success() {
        return Err(node::Error::Transform(
            format!(
                "cargo could not settle the runner's lockfile in {}: {}",
                work.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            )
            .into_boxed_str(),
        ));
    }
    let lock = work.join("Cargo.lock");
    let settled = fs::read_to_string(&lock).map_err(|source| node::Error::Io {
        operation: "read the runner's settled lockfile",
        path: lock,
        source,
    })?;
    let record = format!("{}\n{settled}", runner_digest(manifest, pruned));
    write_changed(&work.join(SETTLED), record.as_bytes())
}

/// The cargo the project's `cargo build` runs, which settles a runner's
/// lockfile that compiles rawr in the project.
pub(crate) fn project_cargo(
    compilers: &mut Compilers,
    context: &crate::context::Context,
) -> Result<PathBuf, node::Error> {
    Ok(Toolchain::for_context(compilers, context)?
        .map_or_else(|| PathBuf::from("cargo"), |toolchain| toolchain.cargo))
}

/// Where a runner that compiled rawr in the project took rawr's sources
/// from: the hosts in rawr's home and this rawr's own. Their units in the
/// project's build directory are stale once its runner links the shared
/// runtime.
pub(crate) fn host_sources() -> Vec<PathBuf> {
    let mut sources = Vec::new();
    if let Ok(runtimes) = runtimes()
        && let Some(home) = runtimes.parent()
    {
        sources.push(home.join("hosts"));
    }
    if let Ok(root) = crate::host::root() {
        sources.push(fs::canonicalize(&root).unwrap_or(root));
    }
    sources
}

/// A runner manifest `document` that compiles rawr in the project, with the
/// `rawr` crate at the opt-level setting. `None`, with `document` as it was,
/// when it already is.
pub(crate) fn with_opt_level(document: &mut DocumentMut, level: &Item) -> Option<()> {
    let root = document
        .get("dependencies")?
        .get(INTERNAL_ALIAS)?
        .get("path")?
        .as_str()?
        .to_owned();
    let mut changed = false;
    for (_, profile) in document.get_mut("profile")?.as_table_like_mut()?.iter_mut() {
        let Some(packages) = profile.get_mut("package").and_then(Item::as_table_like_mut) else {
            continue;
        };
        for (name, table) in packages.iter_mut() {
            if !names_rawr(&name, Some(&root)) {
                continue;
            }
            if let Some(table) = table.as_table_like_mut()
                && !table.get("opt-level").is_some_and(|current| {
                    current.as_integer() == level.as_integer() && current.as_str() == level.as_str()
                })
            {
                table.insert("opt-level", level.clone());
                changed = true;
            }
        }
    }
    changed.then_some(())
}

/// Whether a `[profile.*.package]` key names the `rawr` package at `root`,
/// or rawr's runtime or compiler crates, which a runner names by their
/// package alone.
fn names_rawr(name: &str, root: Option<&str>) -> bool {
    if name == RUNTIME_PACKAGE || COMPILER_PACKAGES.contains(&name) {
        return true;
    }
    let Some((source, package)) = name.split_once('#') else {
        return false;
    };
    let package = package.split_once('@').map_or(package, |(name, _)| name);
    package == "rawr"
        && root.is_some_and(|root| {
            source
                .strip_prefix("path+file://")
                .is_some_and(|path| Path::new(path) == Path::new(root))
        })
}

/// Whether a lock entry is the runner's own package or one of its members'
/// (`runner::workspace::member`).
fn is_runner(package: &Table) -> bool {
    package
        .get("name")
        .and_then(Item::as_str)
        .is_some_and(crate::runner::workspace::member::is_runner_package)
        && !package.contains_key("source")
}

/// A package in the runner's lockfile, other than the runner and its
/// members, that depends on `rawr`, such as rawr-iced, or on rawr's runtime
/// or its package tier, other than `rawr` itself and its compiler crates.
fn rawr_dependent(lock: &str) -> Option<String> {
    let document = lock.parse::<DocumentMut>().ok()?;
    let packages = document.get("package")?.as_array_of_tables()?;
    packages
        .iter()
        .filter(|package| !is_runner(package))
        .filter(|package| {
            package
                .get("name")
                .and_then(Item::as_str)
                .is_none_or(|name| name != "rawr" && !COMPILER_PACKAGES.contains(&name))
        })
        .find(|package| {
            package
                .get("dependencies")
                .and_then(Item::as_array)
                .is_some_and(|dependencies| {
                    dependencies.iter().any(|dependency| {
                        let name = dependency
                            .as_str()
                            .and_then(|text| text.split_whitespace().next());
                        name == Some("rawr")
                            || name == Some(RUNTIME_PACKAGE)
                            || name == Some(PACKAGE_TIER)
                    })
                })
        })
        .and_then(|package| package.get("name").and_then(Item::as_str))
        .map(str::to_owned)
}

/// The lock `document` without the `rawr`, `rawr-runtime` and
/// `rawr-package` dependencies of the runner and its members, and every
/// package that only they reached. `None`, with `document` as it was, when
/// it has no runner.
fn prune_lock(document: &mut DocumentMut) -> Option<()> {
    let packages = document.get_mut("package")?.as_array_of_tables_mut()?;
    let root = packages.iter().position(|package| {
        package.get("name").and_then(Item::as_str) == Some(RUNNER)
            && !package.contains_key("source")
    })?;
    for package in packages.iter_mut().filter(|package| is_runner(package)) {
        if let Some(dependencies) = package.get_mut("dependencies").and_then(Item::as_array_mut) {
            dependencies.retain(|dependency| {
                let name = dependency
                    .as_str()
                    .and_then(|text| text.split_whitespace().next());
                name != Some("rawr") && name != Some(RUNTIME_PACKAGE) && name != Some(PACKAGE_TIER)
            });
        }
    }
    let reached = {
        let tables = packages.iter().collect::<Vec<&Table>>();
        fn text<'a>(table: &'a Table, key: &str) -> Option<&'a str> {
            table.get(key).and_then(Item::as_str)
        }
        // Each package's index by its name, in lock order.
        let mut named = BTreeMap::<&str, Vec<usize>>::new();
        for (index, table) in tables.iter().enumerate() {
            named
                .entry(text(table, "name").unwrap_or_default())
                .or_default()
                .push(index);
        }
        // A dependency is `name`, `name version` or `name version (source)`:
        // the first package of that name at that version and source.
        let find = |dependency: &str| {
            let mut parts = dependency.splitn(3, ' ');
            let name = parts.next().unwrap_or_default();
            let version = parts.next();
            let source = parts
                .next()
                .map(|source| source.trim_start_matches('(').trim_end_matches(')'));
            named.get(name)?.iter().copied().find(|&index| {
                version.is_none_or(|version| {
                    version == text(tables[index], "version").unwrap_or_default()
                }) && source.is_none_or(|source| text(tables[index], "source") == Some(source))
            })
        };
        let mut reached = vec![false; tables.len()];
        let mut queue = VecDeque::from([root]);
        reached[root] = true;
        while let Some(index) = queue.pop_front() {
            let dependencies = tables[index]
                .get("dependencies")
                .and_then(Item::as_array)
                .into_iter()
                .flatten()
                .filter_map(toml_edit::Value::as_str);
            for dependency in dependencies {
                if let Some(next) = find(dependency)
                    && !reached[next]
                {
                    reached[next] = true;
                    queue.push_back(next);
                }
            }
        }
        reached
    };
    let mut index = 0;
    packages.retain(|_| {
        index += 1;
        reached[index - 1]
    });
    Some(())
}

/// Why the runner's settled `runner` lock can't build the bindings the
/// harness generated from its `harness` lock: a package both resolve, from
/// one source and in one semver series, at two versions. The harness locks
/// rawr's crate without its dependencies (#1914) and starts from the
/// project's lock, so it keeps every version the project pins, as the
/// runner linked to the shared runtime does (#1912). A binding naming an
/// item only a raised version has would not compile. `None` when they
/// agree.
pub(crate) fn disagreement(harness: &[u8], runner: &str) -> Option<String> {
    let versions = |lock: &str| -> BTreeMap<(String, String, Series), String> {
        let Ok(document) = lock.parse::<DocumentMut>() else {
            return BTreeMap::new();
        };
        let text =
            |table: &Table, key: &str| table.get(key).and_then(Item::as_str).map(str::to_owned);
        document
            .get("package")
            .and_then(Item::as_array_of_tables)
            .into_iter()
            .flatten()
            .filter_map(|package| {
                let version = text(package, "version")?;
                let series = Series::of(&version)?;
                Some((
                    (text(package, "name")?, text(package, "source")?, series),
                    version,
                ))
            })
            .collect()
    };
    let harness = versions(std::str::from_utf8(harness).ok()?);
    versions(runner).into_iter().find_map(|(key, pinned)| {
        let raised = harness.get(&key).filter(|raised| **raised != pinned)?;
        let name = key.0;
        Some(format!(
            "the bindings rawr generated name `{name}` {raised}, and this project's \
                 Cargo.lock pins `{name}` {pinned}, so the runner would not build them"
        ))
    })
}

/// The versions Cargo keeps as one in a lock: those of one major version,
/// or for 0.x those of one minor, or for 0.0.x one patch.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Series([u64; 3]);

impl Series {
    fn of(version: &str) -> Option<Self> {
        let version = semver::Version::parse(version).ok()?;
        Some(Self(match (version.major, version.minor) {
            (0, 0) => [0, 0, version.patch],
            (0, minor) => [0, minor, 0],
            (major, _) => [major, 0, 0],
        }))
    }
}

/// The project's compiler, as its `cargo build` finds it.
#[derive(Clone)]
pub(crate) struct Toolchain {
    /// `rustc -vV`: its release, commit, host target and LLVM.
    version: String,
    rustc: PathBuf,
    cargo: PathBuf,
    /// Its sysroot, which holds std's dylib.
    sysroot: PathBuf,
}

impl Toolchain {
    /// The first line of `rustc -vV`, as `rustc 1.96.0 (…)`.
    pub(crate) fn release(&self) -> &str {
        self.version.lines().next().unwrap_or(&self.version)
    }
}

/// The compiler the project's `cargo build` selects in `context`. `None`
/// when the project's compiler was not recorded.
pub(crate) fn project_toolchain(
    compilers: &mut Compilers,
    context: &crate::context::Context,
) -> Result<Option<Toolchain>, node::Error> {
    Toolchain::for_context(compilers, context)
}

/// The compiler the project's own Cargo build selects, including rustup's
/// directory override. Shared binding replay binds this before using an API.
pub(crate) fn compiler_identity(
    compilers: &mut Compilers,
    project: &Path,
    config: &crate::cargo::config::Provenance,
) -> Result<String, node::Error> {
    compilers
        .query(
            project,
            config.environment(),
            config.compiler(project).configured().map(Path::to_path_buf),
        )
        .map(|toolchain| toolchain.version)
}

/// What a project's compiler, as the project and environment select it,
/// was asked to be.
type Asked = (PathBuf, Vec<(String, String)>, Option<PathBuf>);

/// The compiler each project and environment a run owner's work asked about
/// selects. The owner's Cargo lane holds it and lends it to each
/// preparation and runner build: a run's demand rounds and its runner
/// build all ask, and the answer can't change while the run lasts (#663).
#[derive(Default)]
pub(crate) struct Compilers(Vec<(Asked, Toolchain)>);

impl Compilers {
    /// Nothing asked yet.
    pub(crate) const fn new() -> Self {
        Self(Vec::new())
    }

    /// The compiler `project`'s build selects with `environment`, asked
    /// only the first time.
    fn query(
        &mut self,
        project: &Path,
        environment: &crate::cargo::config::Environment,
        configured: Option<PathBuf>,
    ) -> Result<Toolchain, node::Error> {
        let asked: Asked = (
            project.to_path_buf(),
            environment
                .entries()
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect(),
            configured.clone(),
        );
        if let Some((_, toolchain)) = self.0.iter().find(|(known, _)| *known == asked) {
            return Ok(toolchain.clone());
        }
        let toolchain = Toolchain::ask(project, environment, configured)?;
        self.0.push((asked, toolchain.clone()));
        Ok(toolchain)
    }
}

impl Toolchain {
    /// `rustc -vV`.
    pub(crate) fn version(&self) -> &str {
        &self.version
    }

    /// The `rustc` it runs.
    pub(crate) fn rustc(&self) -> &Path {
        &self.rustc
    }

    /// The directory of std's libraries for `target`, its dylib among them.
    pub(crate) fn std_libraries(&self, target: &str) -> PathBuf {
        self.sysroot.join("lib/rustlib").join(target).join("lib")
    }

    fn for_context(
        compilers: &mut Compilers,
        context: &crate::context::Context,
    ) -> Result<Option<Self>, node::Error> {
        context
            .compiler()
            .map(|compiler| {
                compilers.query(
                    context.project(),
                    context.environment(),
                    compiler.configured().map(Path::to_path_buf),
                )
            })
            .transpose()
    }

    fn ask(
        project: &Path,
        environment: &crate::cargo::config::Environment,
        configured: Option<PathBuf>,
    ) -> Result<Self, node::Error> {
        let rustc = configured.clone().unwrap_or_else(|| PathBuf::from("rustc"));
        let run = |arguments: &[&str]| -> Result<String, node::Error> {
            let output = Command::new(&rustc)
                .args(arguments)
                .current_dir(project)
                .env_clear()
                .envs(environment.entries())
                .stdin(Stdio::null())
                .output()
                .map_err(|source| node::Error::Io {
                    operation: "ask the project's rustc for its version",
                    path: rustc.clone(),
                    source,
                })?;
            if !output.status.success() {
                return Err(node::Error::Transform(
                    format!(
                        "`rustc {}` failed in {}: {}",
                        arguments.join(" "),
                        project.display(),
                        String::from_utf8_lossy(&output.stderr).trim()
                    )
                    .into_boxed_str(),
                ));
            }
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        };
        let version = run(&["-vV"])?;
        let sysroot = PathBuf::from(run(&["--print", "sysroot"])?.trim());
        let suffix = std::env::consts::EXE_SUFFIX;
        let exact = sysroot.join("bin").join(format!("rustc{suffix}"));
        let rustc = configured.unwrap_or_else(|| {
            if exact.is_file() {
                exact
            } else {
                PathBuf::from("rustc")
            }
        });
        let cargo = sysroot.join("bin").join(format!("cargo{suffix}"));
        let cargo = if cargo.is_file() {
            cargo
        } else {
            PathBuf::from("cargo")
        };
        Ok(Self {
            version,
            rustc,
            cargo,
            sysroot,
        })
    }
}

/// The profile rawr-field compiles at, in the runtime's manifest and in each
/// runner's that holds a canonical copy, so the two are one crate (D1195.1).
/// Every setting Cargo hashes into the crate's id is written, at `level`:
/// a profile root's value, such as the `incremental = true` an installed
/// rawr's `runtime-builds/.cargo/config.toml` gives the runtime or a
/// project's `codegen-units`, never reaches a package's own table, so
/// neither side's root splits the crate (#2794). Cargo's `CARGO_INCREMENTAL`
/// still overrides it, and the runtime's build drops that variable.
fn field_profile(level: &Item) -> Table {
    let mut settings = Table::new();
    settings.insert("opt-level", level.clone());
    settings.insert("debug", toml_edit::value(0));
    settings.insert("split-debuginfo", toml_edit::value("off"));
    settings.insert("strip", toml_edit::value(false));
    settings.insert("debug-assertions", toml_edit::value(true));
    settings.insert("overflow-checks", toml_edit::value(true));
    settings.insert("incremental", toml_edit::value(false));
    settings.insert("codegen-units", toml_edit::value(16));
    settings
}

/// The runtime's manifest: `rawr` as the runner names it, at a fixed profile
/// with the opt-level setting for `rawr` and its dependencies.
fn wrapper_manifest(root: &Path, dependency: &dyn toml_edit::TableLike, level: &Item) -> String {
    let mut rawr = toml_edit::InlineTable::new();
    rawr.insert("path", root.to_string_lossy().as_ref().into());
    for key in ["default-features", "features"] {
        if let Some(value) = dependency.get(key).and_then(Item::as_value) {
            rawr.insert(key, value.clone());
        }
    }
    let mut document = DocumentMut::new();
    let mut package = Table::new();
    package.insert("name", toml_edit::value(PACKAGE));
    package.insert("version", toml_edit::value("0.0.0"));
    package.insert("edition", toml_edit::value("2024"));
    package.insert("publish", toml_edit::value(false));
    document.insert("package", Item::Table(package));
    let mut lib = Table::new();
    lib.insert("path", toml_edit::value("lib.rs"));
    document.insert("lib", Item::Table(lib));
    let mut dependencies = Table::new();
    dependencies.insert("rawr", toml_edit::value(rawr));
    document.insert("dependencies", Item::Table(dependencies));
    // One fixed profile for every project: nothing a project sets reaches
    // the runtime. Cargo config files above the build directory still merge
    // over it, and the key takes their tables. Nothing is stripped, so
    // cargo never runs `rust-objcopy`, which some toolchains ship broken.
    let mut dev = Table::new();
    dev.insert("debug", toml_edit::value(0));
    dev.insert("incremental", toml_edit::value(false));
    dev.insert("strip", toml_edit::value(false));
    // The setting covers rawr's dependencies too: the runner decodes its
    // bindings plan (serde_json) and manifest carrier (rawr-import, sha2)
    // through them at every start, and they are rawr's own code path, never
    // a crate the project compiles.
    let mut own = Table::new();
    own.insert("opt-level", level.clone());
    let mut packages = Table::new();
    packages.insert("*", Item::Table(own));
    packages.insert(FIELD, Item::Table(field_profile(level)));
    dev.insert("package", Item::Table(packages));
    let mut profile = Table::new();
    profile.insert("dev", Item::Table(dev));
    document.insert("profile", Item::Table(profile));
    document.insert("workspace", Item::Table(Table::new()));
    document.to_string()
}

/// `runtime` in rawr's home.
fn runtimes() -> Result<PathBuf, node::Error> {
    let cargo_home = match std::env::var_os("CARGO_HOME") {
        Some(home) => PathBuf::from(home),
        None => PathBuf::from(std::env::var_os("HOME").ok_or(node::Error::State(
            "rawr's runtime needs CARGO_HOME or HOME",
        ))?)
        .join(".cargo"),
    };
    Ok(crate::store::runtime_home(&cargo_home).join("runtime"))
}

/// The entry for `key`, compiled by `build` first when it has none, and
/// leased, with whether this call compiled it new.
fn ensure(
    entry: &Path,
    key: &str,
    build: &build::Build,
    toolchain: &Toolchain,
    environment: &crate::cargo::config::Environment,
) -> Result<(Runtime, bool), node::Error> {
    let io = |operation: &'static str, path: &Path| {
        let path = path.to_path_buf();
        move |source| node::Error::Io {
            operation,
            path,
            source,
        }
    };
    let lock_path = entry.join(".lock");
    // Cleanup may rename an idle entry away between these steps; a second
    // attempt finds no entry and compiles one.
    let lock = (0..2)
        .find_map(|_| {
            fs::create_dir_all(entry).ok()?;
            fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&lock_path)
                .ok()
        })
        .ok_or_else(|| node::Error::Io {
            operation: "open the lock of rawr's runtime",
            path: lock_path.clone(),
            source: std::io::Error::from(std::io::ErrorKind::NotFound),
        })?;
    let stamp = entry.join("built");
    let lib = entry.join("lib");
    let built = || {
        fs::read_to_string(&stamp).is_ok_and(|text| text.trim() == key)
            && fs::read_to_string(entry.join("native")).is_ok()
    };
    let executable = std::env::current_exe().ok();
    let current = || {
        !build.reads_checkout()
            && built()
            && executable
                .as_deref()
                .is_none_or(|executable| users::Users::of(entry).holds(executable))
    };
    let compiled = lease(&lock, &lock_path, current, || {
        let compiled = !built();
        if build.reads_checkout() || compiled {
            crate::progress::task(COMPILING, || {
                build.compile(entry, key, toolchain, environment)
            })?;
        }
        if let Some(executable) = &executable {
            users::Users::of(entry).enroll(executable);
        }
        Ok(compiled)
    })?;
    let native = fs::read_to_string(entry.join("native"))
        .map_err(io("read the native libraries of rawr's runtime", entry))?
        .lines()
        .filter_map(native::Link::from_record)
        .collect();
    Ok((
        Runtime {
            lib,
            stamp,
            key: key.to_owned(),
            native,
            cargo: toolchain.cargo.clone(),
            field: build.field().to_path_buf(),
            level: build.level().clone(),
            _lease: lock,
        },
        compiled,
    ))
}

/// Lease the entry whose lock `lock` opens at `path`, shared. While
/// `current` holds once the shared lock is taken, the entry needs no write
/// and the lease is all this does: the exclusive lock would wait for every
/// runner build that holds a lease, and for those that start meanwhile.
/// Otherwise `refresh` runs under the exclusive lock first and says whether
/// it compiled the entry new. A wait for the lock says so, naming the
/// build that holds it.
fn lease(
    lock: &File,
    path: &Path,
    current: impl FnOnce() -> bool,
    refresh: impl FnOnce() -> Result<bool, node::Error>,
) -> Result<bool, node::Error> {
    use crate::blocking::Mode;
    let io = |operation: &'static str| {
        move |source| node::Error::Io {
            operation,
            path: path.to_path_buf(),
            source,
        }
    };
    let wait = |mode| crate::blocking::wait(lock, path, RUNTIME, mode, crate::progress::blocked);
    wait(Mode::Shared).map_err(io("lease rawr's runtime"))?;
    if current() {
        return Ok(false);
    }
    crate::blocking::release(lock, Mode::Shared).map_err(io("unlock rawr's runtime"))?;
    wait(Mode::Exclusive).map_err(io("lock rawr's runtime"))?;
    let refreshed = refresh();
    crate::blocking::release(lock, Mode::Exclusive).map_err(io("unlock rawr's runtime"))?;
    let compiled = refreshed?;
    wait(Mode::Shared).map_err(io("lease rawr's runtime"))?;
    Ok(compiled)
}

/// What a wait for an entry's lock names.
const RUNTIME: &str = "rawr's runtime";

fn write_changed(path: &Path, bytes: &[u8]) -> Result<(), node::Error> {
    if fs::read(path).ok().as_deref() == Some(bytes) {
        return Ok(());
    }
    fs::write(path, bytes).map_err(|source| node::Error::Io {
        operation: "write rawr's runtime manifest",
        path: path.to_path_buf(),
        source,
    })
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// The lineage `toolchain` compiles: a digest of its `rustc -vV`.
fn lineage(toolchain: &Toolchain) -> String {
    hex(&Sha256::digest(toolchain.version.as_bytes()))
}

/// Best effort: remove the entries `current` replaces, those of `lineage`
/// that no installed rawr links (the entry's [`users`]). An entry that
/// records no lineage was compiled before entries recorded one, and goes
/// too. A leased entry is skipped, and nothing here waits for a lock.
fn replace(runtimes: &Path, current: &Path, lineage: &str) {
    let Ok(entries) = fs::read_dir(runtimes) else {
        return;
    };
    let unreached = |path: &Path| {
        fs::read_to_string(path.join(LINEAGE)).map_or(true, |recorded| recorded == lineage)
            && !users::Users::of(path).any_installed()
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if name.starts_with(".retired-") {
            let _ = fs::remove_dir_all(&path);
            continue;
        }
        if name.starts_with('.')
            || !entry.file_type().is_ok_and(|kind| kind.is_dir())
            || path == current
            || !unreached(&path)
        {
            continue;
        }
        retire(runtimes, &path, &name, unreached);
    }
}

/// Remove the entry at `path` if `unreached` still holds once its lock is
/// taken. It goes by being renamed aside first, so a partial removal is
/// never taken for an entry and is finished by a later cleanup. A held lock
/// skips it.
fn retire(runtimes: &Path, path: &Path, name: &str, unreached: impl Fn(&Path) -> bool) {
    let Ok(lock) = File::open(path.join(".lock")) else {
        return;
    };
    // A use that finished between the first look and the lock shows now.
    if lock.try_lock().is_err() || !unreached(path) {
        return;
    }
    let retired = runtimes.join(format!(".retired-{name}-{}", std::process::id()));
    let renamed = fs::rename(path, &retired).is_ok();
    drop(lock);
    if renamed {
        let _ = fs::remove_dir_all(&retired);
    }
}

/// `rawr cache clean`: remove the runtimes no installed rawr links.
pub fn clean(cargo_home: &Path) {
    let runtimes = crate::store::runtime_home(cargo_home).join("runtime");
    prune(&runtimes, &[], Duration::ZERO);
    build::prune(&runtimes, &[]);
}

/// Best effort: remove entries other than `keep` that nothing used within
/// `recent` and that no installed rawr links or uses (the entry's [`users`],
/// which runtimes and shared formats record). A leased entry is skipped,
/// and nothing here waits for a lock or reads free disk. Each goes by being
/// renamed aside first, so a partial removal is never taken for an entry and
/// is finished by a later cleanup.
pub(crate) fn prune(runtimes: &Path, keep: &[&Path], recent: Duration) {
    let Ok(entries) = fs::read_dir(runtimes) else {
        return;
    };
    // Every use stamps the entry's time, then its users, under its lock.
    let unreached = |path: &Path| {
        let idle = fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|used| used.elapsed().is_ok_and(|age| age >= recent));
        idle && !users::Users::of(path).any_installed()
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if name.starts_with(".retired-") {
            let _ = fs::remove_dir_all(&path);
            continue;
        }
        if name.starts_with('.')
            || !entry.file_type().is_ok_and(|kind| kind.is_dir())
            || keep.contains(&path.as_path())
        {
            continue;
        }
        if !unreached(&path) {
            continue;
        }
        retire(runtimes, &path, &name, unreached);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;
    use std::path::PathBuf;

    const LOCK: &str = r#"version = 4

[[package]]
name = "itoa"
version = "1.0.15"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "rawr"
version = "0.3.3"
dependencies = [
 "itoa",
 "smartstring",
]

[[package]]
name = "rawr-generated-runner"
version = "0.0.0"
dependencies = [
 "itoa",
 "rawr",
]

[[package]]
name = "smartstring"
version = "1.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;

    pub(crate) fn runtime() -> super::Runtime {
        let root = scratch("lease");
        fs::create_dir_all(&root).unwrap();
        super::Runtime {
            lib: PathBuf::from("/home/rawr/runtime/0123/lib"),
            stamp: PathBuf::from("/home/rawr/runtime/0123/built"),
            key: "0123456789abcdef0123".into(),
            native: super::native::Link::from_record(
                "sha2-asm\tregistry+https://github.com/rust-lang/crates.io-index#sha2-asm@0.6.4",
            )
            .into_iter()
            .collect(),
            cargo: PathBuf::from("cargo"),
            field: PathBuf::from("/home/rawr/runtime-builds/4567/source/field"),
            level: toml_edit::value(3),
            _lease: fs::File::create(root.join("lock")).unwrap(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
            .join(format!("rawr-runtime-{name}-{}", std::process::id()))
    }

    #[test]
    fn default_compiler_keeps_the_project_toolchain_after_changing_directory() {
        use std::process::Command;

        use crate::cargo::config;

        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("rawr-runtime-toolchain-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let project = root.join("project");
        let runtime = root.join("runtime");
        let home = root.join("cargo-home");
        for directory in [&project, &runtime, &home] {
            fs::create_dir_all(directory).unwrap();
        }
        fs::write(
            project.join("rust-toolchain.toml"),
            "[toolchain]\nchannel='stable'\n",
        )
        .unwrap();
        fs::write(
            runtime.join("rust-toolchain.toml"),
            format!(
                "[toolchain]\nchannel='{}'\n",
                crate::cargo::toolchain::CHANNEL
            ),
        )
        .unwrap();
        let captured = config::Environment::capture().unwrap();
        let proxy_directory = captured.cargo_home().unwrap().unwrap().join("bin");
        let captured_path = captured
            .entries()
            .find_map(|(key, value)| (key == "PATH").then_some(value))
            .unwrap();
        let path = std::env::join_paths(
            std::iter::once(proxy_directory).chain(std::env::split_paths(captured_path)),
        )
        .unwrap();
        let environment = config::Environment::from_pairs(captured.entries().filter(|(key, _)| {
            !matches!(*key, "RUSTUP_TOOLCHAIN" | "RUSTC" | "CARGO_BUILD_RUSTC")
        }))
        .unwrap()
        .setting("CARGO_HOME", home.to_str().unwrap())
        .unwrap()
        .setting("PATH", path.to_str().unwrap())
        .unwrap();
        let limits = crate::cargo::Limits::standard();
        let provenance = config::Provenance::discover(
            &project,
            None,
            environment.clone(),
            Some(crate::cargo::toolchain::HOST),
            "dev",
            crate::process::parallelism::Proof::discover().unwrap(),
            &limits,
        )
        .unwrap();
        let context = crate::context::Context::capture_config(
            &project,
            &provenance,
            crate::cargo::toolchain::HOST,
            &limits,
        )
        .unwrap();
        assert!(context.compiler().unwrap().configured().is_none());
        let mut compilers = super::Compilers::new();
        let toolchain = super::Toolchain::for_context(&mut compilers, &context)
            .unwrap()
            .unwrap();
        assert!(toolchain.rustc.is_absolute(), "{:?}", toolchain.rustc);
        assert_eq!(
            toolchain.version,
            super::compiler_identity(&mut compilers, &project, &provenance).unwrap()
        );
        let run = |program: &std::path::Path| {
            let output = Command::new(program)
                .arg("-vV")
                .current_dir(&runtime)
                .env_clear()
                .envs(environment.entries())
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap()
        };
        assert_eq!(run(&toolchain.rustc), toolchain.version);
        assert_ne!(
            run(std::path::Path::new("rustc")),
            toolchain.version,
            "the proxy follows the runtime directory's different toolchain"
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// A current entry is leased beside a runner build that holds its
    /// lease, and one that needs a write is refreshed under the exclusive
    /// lock, then leased.
    #[test]
    fn a_current_runtime_is_leased_beside_a_held_lease() {
        let root = scratch("beside");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join(".lock");
        let open = || {
            fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)
                .unwrap()
        };
        let building = open();
        building.lock_shared().unwrap();
        let lock = open();
        let compiled = super::lease(&lock, &path, || true, || unreachable!()).unwrap();
        assert!(!compiled);
        drop((building, lock));

        let lock = open();
        let compiled = super::lease(
            &lock,
            &path,
            || false,
            || {
                let other = open();
                assert!(
                    other.try_lock_shared().is_err(),
                    "the refresh holds it alone"
                );
                Ok(true)
            },
        )
        .unwrap();
        assert!(compiled);
        let other = open();
        assert!(other.try_lock().is_err(), "the lease is held");
        assert!(other.try_lock_shared().is_ok(), "the lease is shared");
        drop((lock, other));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_runner_lock_keeps_only_what_the_runner_reaches_without_rawr() {
        let mut document = LOCK.parse::<super::DocumentMut>().unwrap();
        super::prune_lock(&mut document).unwrap();
        let pruned = document.to_string();
        assert!(pruned.contains("name = \"itoa\""), "{pruned}");
        assert!(!pruned.contains("name = \"rawr\""), "{pruned}");
        assert!(!pruned.contains("smartstring"), "{pruned}");
        assert!(!pruned.contains(" \"rawr\","), "{pruned}");
        assert_eq!(super::rawr_dependent(LOCK), None);
        let iced = LOCK.replace(
            "[[package]]\nname = \"smartstring\"",
            "[[package]]\nname = \"rawr-iced\"\nversion = \"0.3.3\"\ndependencies = [\n \"rawr\",\n]\n\n[[package]]\nname = \"smartstring\"",
        );
        assert_eq!(super::rawr_dependent(&iced).as_deref(), Some("rawr-iced"));
    }

    #[test]
    fn the_runner_links_the_runtime_in_place_of_its_rawr_dependency() {
        let runtime = runtime();
        let manifest = "[package]\nname = \"rawr-generated-runner\"\n\n[dependencies]\n\
            __rawr_internal = { package = \"rawr\", path = \"/hosts/a\", default-features = false, features = [\"std\"] }\n\
            itoa = \"1\"\n\n\
            [profile.dev.package.\"path+file:///hosts/a#rawr@0.3.3\"]\nopt-level = 3\n\n\
            [profile.dev.package.itoa]\nopt-level = 1\n";
        let mut document = manifest.parse::<super::DocumentMut>().unwrap();
        runtime.manifest(&mut document).unwrap();
        let rewired = document.to_string();
        assert!(!rewired.contains("__rawr_internal"), "{rewired}");
        assert!(!rewired.contains("#rawr@"), "{rewired}");
        assert!(rewired.contains("[profile.dev.package.itoa]"), "{rewired}");
        assert!(rewired.contains("itoa = \"1\""), "{rewired}");

        let main = runtime.main("#![forbid(unsafe_code)]\nstatic A: u8 = 0;\n");
        assert_eq!(
            main,
            "#![forbid(unsafe_code)]\nextern crate rawr as __rawr_internal;\nextern crate rawr_runtime as __rawr_runtime;\nextern crate rawr_package as __rawr_package;\nstatic A: u8 = 0;\n"
        );
        let script = runtime
            .build_script("fn main() {\n    println!(\"cargo:rerun-if-changed=x\");\n}\n")
            .unwrap();
        assert!(
            script.contains(
                "println!(\"cargo:rustc-link-search=crate={}\", \"/home/rawr/runtime/0123/lib\");"
            ),
            "{script}"
        );
        assert!(script.ends_with("}\n"), "{script}");
    }

    /// A runner whose build holds a canonical copy takes rawr-field from
    /// where the runtime compiled it, at the runtime's settings (D1195.1).
    #[test]
    fn the_runner_takes_rawr_field_from_the_runtime_s_source() {
        let runtime = runtime();
        let manifest = "[package]\nname = \"rawr-generated-runner\"\n\n[dependencies]\n\
            __rawr_internal = { package = \"rawr\", path = \"/hosts/a\" }\n\n\
            [profile.dev]\nopt-level = 1\n\n\
            [patch.crates-io]\nrawr-field = { path = \"/hosts/a/field\" }\n";
        let mut document = manifest.parse::<super::DocumentMut>().unwrap();
        runtime.manifest(&mut document).unwrap();
        assert_eq!(
            document["patch"]["crates-io"]["rawr-field"]["path"].as_str(),
            Some("/home/rawr/runtime-builds/4567/source/field")
        );
        let settings = &document["profile"]["dev"]["package"]["rawr-field"];
        assert_eq!(settings["opt-level"].as_integer(), Some(3));
        assert_eq!(settings["debug"].as_integer(), Some(0));
        assert_eq!(settings["incremental"].as_bool(), Some(false));
        // The runtime's manifest writes the same table, so no profile root
        // on either side reaches it (#2794).
        let wrapper = super::wrapper_manifest(
            std::path::Path::new("/hosts/a"),
            &toml_edit::Table::new(),
            &toml_edit::value(3),
        )
        .parse::<super::DocumentMut>()
        .unwrap();
        assert_eq!(
            wrapper["profile"]["dev"]["package"]["rawr-field"].to_string(),
            settings.to_string()
        );
        assert_eq!(
            document["profile"]["dev"]["opt-level"].as_integer(),
            Some(1),
            "the project's own profile stays"
        );

        let manifest = "[package]\nname = \"rawr-generated-runner\"\n\n[dependencies]\n\
            __rawr_internal = { package = \"rawr\", path = \"/hosts/a\" }\n";
        let mut document = manifest.parse::<super::DocumentMut>().unwrap();
        runtime.manifest(&mut document).unwrap();
        assert!(
            document.get("profile").is_none(),
            "a runner with no copy names no rawr-field: {document}"
        );
    }

    /// Each file below `from` in `to`, but a build's `target`.
    fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let (from, to) = (entry.path(), to.join(entry.file_name()));
            if entry.file_type().unwrap().is_dir() {
                if entry.file_name() != "target" {
                    copy_tree(&from, &to);
                }
            } else {
                fs::copy(&from, &to).unwrap();
            }
        }
    }

    /// A shared runtime compiled from a written host, as an installed rawr
    /// compiles it, and a runner linked to it whose canonical copy mints a
    /// field token: the runner passes the token to `scope::field` and
    /// `scope::keyed_field`, and it type-checks, as rawr-field is one crate
    /// between the copy and the runtime (D1195.1). The host is the runtime
    /// crate and its field crate under a stand-in `rawr` and package tier,
    /// so the runtime compiles without the compiler above it. The runtime
    /// home has the incremental config an installed rawr writes and the
    /// project its own profile roots, neither of which splits the crate
    /// (#2794). With a project rustflag that
    /// enters the crate's hash, the two copies split and the failure names
    /// rawr-field, which sends the runner to the project's own runtime.
    #[test]
    fn a_runner_on_the_shared_runtime_passes_a_copy_s_token_to_scope_field() {
        use std::process::{Command, Stdio};

        let root = scratch("field");
        let _ = fs::remove_dir_all(&root);
        let sources = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
        let host = root.join("host");
        for crate_directory in ["field", "runtime", "codegen", "std-table"] {
            copy_tree(&sources.join(crate_directory), &host.join(crate_directory));
        }
        fs::copy(sources.join("Cargo.lock"), host.join("Cargo.lock")).unwrap();
        fs::write(host.join("README.md"), "").unwrap();
        fs::write(
            host.join("Cargo.toml"),
            "[package]\nname = \"rawr\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
             [lib]\npath = \"lib.rs\"\n\n[dependencies]\n\
             rawr-runtime = { path = \"runtime\", default-features = false, features = [\"std\"] }\n\
             rawr-package = { path = \"package\" }\n",
        )
        .unwrap();
        fs::write(host.join("lib.rs"), "pub use rawr_runtime;\n").unwrap();
        // The package tier a runner links by name too (D1168.3), empty.
        fs::create_dir_all(host.join("package")).unwrap();
        fs::write(
            host.join("package/Cargo.toml"),
            "[package]\nname = \"rawr-package\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
             [lib]\npath = \"lib.rs\"\n",
        )
        .unwrap();
        fs::write(host.join("package/lib.rs"), "").unwrap();

        // An installed rawr's runtime builds incrementally: its install
        // writes this config over the runtime's profile (D1184.1). The
        // runner's rawr-field takes none of it, so the runtime's must not
        // either (#2794).
        let builds = root.join("runtime-builds");
        fs::create_dir_all(builds.join(".cargo")).unwrap();
        fs::write(
            builds.join(".cargo/config.toml"),
            "[profile.dev]\nincremental = true\ncodegen-units = 64\n",
        )
        .unwrap();
        let environment = crate::cargo::config::Environment::capture()
            .and_then(|environment| environment.setting(super::OPT_LEVEL, "0"))
            .and_then(|environment| environment.setting("CARGO_NET_OFFLINE", "true"))
            .unwrap();
        let toolchain = super::Toolchain::ask(&root, &environment, None).unwrap();
        let internal = format!(
            "{{ package = \"rawr\", path = {:?} }}",
            host.display().to_string()
        );
        let declared = format!("rawr = {internal}")
            .parse::<super::DocumentMut>()
            .unwrap();
        let dependency = declared["rawr"].as_table_like().unwrap();
        // A digest that is not zero: the host is written, not a checkout,
        // so the runtime compiles from its own copy of it.
        let digest = [7; 32];
        let build = super::build::Build::plan_in(
            &builds,
            &host,
            dependency,
            &toolchain,
            &environment,
            &digest,
        )
        .unwrap();
        assert_ne!(build.field(), host.join("field"));
        let key = build.entry_key(&digest);
        let entry = root.join("runtime").join(&key[..16]);
        let (runtime, _) = super::ensure(&entry, &key, &build, &toolchain, &environment).unwrap();

        let runner = root.join("runner");
        fs::create_dir_all(runner.join("src")).unwrap();
        fs::create_dir_all(runner.join("copy/src")).unwrap();
        let manifest = format!(
            "[package]\nname = \"rawr-generated-runner\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
             [dependencies]\n__rawr_internal = {internal}\ncopy = {{ path = \"copy\" }}\n\n\
             [profile.dev]\nopt-level = 1\ncodegen-units = 4\nsplit-debuginfo = \"unpacked\"\n\n\
             [patch.crates-io]\nrawr-field = {{ path = {:?} }}\n\n[workspace]\n",
            host.join("field").display().to_string(),
        );
        let mut document = manifest.parse::<super::DocumentMut>().unwrap();
        runtime.manifest(&mut document).unwrap();
        fs::write(runner.join("Cargo.toml"), document.to_string()).unwrap();
        fs::write(
            runner.join("build.rs"),
            runtime.build_script("fn main() {\n}\n").unwrap(),
        )
        .unwrap();
        fs::write(
            runner.join("src/main.rs"),
            "extern crate rawr_runtime;\n\n\
             fn frames<N: Into<rawr_runtime::scope::Nonce>>(typed: N, keyed: N) {\n    \
                 let _ = rawr_runtime::scope::field(typed, copy::token());\n    \
                 let _ = rawr_runtime::scope::keyed_field(keyed, copy::keyed());\n\
             }\n\n\
             fn main() {\n    let _ = frames::<rawr_runtime::scope::Nonce>;\n}\n",
        )
        .unwrap();
        fs::write(
            runner.join("copy/Cargo.toml"),
            "[package]\nname = \"copy\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\n__rawr_field = { package = \"rawr-field\", version = \"*\" }\n",
        )
        .unwrap();
        fs::write(
            runner.join("copy/src/lib.rs"),
            "pub struct Point {\n    pub x: u32,\n    y: u8,\n}\n\n\
             pub fn token() -> __rawr_field::Field<Point, u32> {\n    \
                 __rawr_field::field!(Point, x)\n}\n\n\
             pub fn keyed() -> __rawr_field::Keyed {\n    \
                 __rawr_field::field!(Point, y).keyed()\n}\n",
        )
        .unwrap();

        // The runner's units take the floor's flags after the project's
        // own, as its build gives them (`build::floor`).
        let floor =
            crate::runner::build::floor::Floor::new(&toolchain, crate::cargo::toolchain::HOST)
                .map(|floor| floor.flags().to_vec())
                .unwrap_or_default();
        let compile = |project: &[&str]| {
            let flags = project
                .iter()
                .map(|flag| (*flag).to_owned())
                .chain(floor.iter().cloned())
                .collect::<Vec<_>>();
            Command::new(&toolchain.cargo)
                .args(["build", "--quiet", "--offline", "--manifest-path"])
                .arg(runner.join("Cargo.toml"))
                .arg("--target-dir")
                .arg(runner.join("target"))
                .env_clear()
                .envs(environment.entries())
                .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\u{1f}"))
                .env("RUSTC", &toolchain.rustc)
                .stdin(Stdio::null())
                .output()
                .unwrap()
        };
        let output = compile(&[]);
        assert!(
            output.status.success(),
            "the copy's token reaches the runtime's `scope::field`:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = compile(&["-C", "overflow-checks=off"]);
        assert!(
            !output.status.success(),
            "a flag in rawr-field's hash splits it"
        );
        let reason = super::link_failure(&String::from_utf8_lossy(&output.stderr));
        assert!(
            reason
                .as_deref()
                .is_some_and(|reason| reason.contains("`rawr_field`")),
            "{reason:?}:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        drop(runtime);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn crossing_types_and_shared_native_libraries_are_named() {
        let stderr = "error[E0277]: the trait bound `Ticks: Stream` is not satisfied\n\
            note: there are multiple different versions of crate `futures_core` in the dependency graph\n";
        let reason = super::link_failure(stderr).unwrap();
        assert!(reason.contains("`futures_core`"), "{reason}");
        assert_eq!(super::link_failure("error[E0308]: mismatched types"), None);
        let colliding =
            "error: found crates (`rawr_field` and `rawr_field`) with colliding StableCrateId values\n";
        let reason = super::link_failure(colliding).unwrap();
        assert!(reason.contains("`rawr_field`"), "{reason}");
        let messages = br#"{"reason":"build-script-executed","package_id":"path+file:///work/asm#sha2-asm@0.6.4","linked_libs":["static=sha2-asm","dylib=System"],"linked_paths":[],"cfgs":[],"env":[],"out_dir":"/o"}
"#;
        let parsed = crate::cargo::messages::Messages::parse(messages);
        let clash = runtime().native_clash(&parsed).unwrap();
        assert!(clash.contains("`sha2-asm`"), "{clash}");
        let empty = crate::cargo::messages::Messages::parse(b"{}\n");
        assert_eq!(runtime().native_clash(&empty), None);
    }

    /// A package the harness resolved above the version the runner builds
    /// is named; one series apart, or one only rawr's crates reach, is not
    /// a disagreement (#1912).
    #[test]
    fn a_package_the_harness_raised_above_the_runner_s_is_named() {
        let package = |name: &str, version: &str| {
            format!(
                "[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n\
                 source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n"
            )
        };
        let harness = [
            package("libc", "0.2.191"),
            package("getrandom", "0.3.4"),
            package("itoa", "1.0.15"),
        ]
        .concat();
        let runner = [
            package("libc", "0.2.183"),
            package("getrandom", "0.2.17"),
            package("itoa", "1.0.15"),
        ]
        .concat();
        let reason = super::disagreement(harness.as_bytes(), &runner).unwrap();
        assert!(
            reason.contains("`libc` 0.2.191") && reason.contains("`libc` 0.2.183"),
            "{reason}"
        );
        let kept = [package("libc", "0.2.183"), package("itoa", "1.0.15")].concat();
        assert_eq!(super::disagreement(kept.as_bytes(), &runner), None);
    }

    #[test]
    fn the_opt_level_setting_takes_cargo_s_values() {
        let environment = |value: &str| {
            crate::cargo::config::Environment::from_pairs([(super::OPT_LEVEL, value)]).unwrap()
        };
        let none = crate::cargo::config::Environment::from_pairs::<_, &str, &str>([]).unwrap();
        assert_eq!(
            super::opt_level(&none).unwrap().as_integer(),
            Some(3),
            "the default stays 3"
        );
        assert_eq!(
            super::opt_level(&environment("1")).unwrap().as_integer(),
            Some(1)
        );
        assert_eq!(
            super::opt_level(&environment("s")).unwrap().as_str(),
            Some("s")
        );
        assert!(super::opt_level(&environment("fast")).is_err());
    }

    /// The entries under `runtimes`, sorted.
    fn entries(runtimes: &std::path::Path) -> Vec<String> {
        let mut left = fs::read_dir(runtimes)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        left.sort();
        left
    }

    /// Compiling a new entry replaces the entries of its compiler's lineage
    /// that no build leases and no installed rawr links, and an entry that
    /// records no lineage. Another compiler's entries stay, and a build that
    /// reuses the new entry removes nothing (#2046).
    #[test]
    fn a_new_entry_replaces_its_lineage_and_keeps_what_is_held() {
        let root = scratch("replace");
        let _ = fs::remove_dir_all(&root);
        let runtimes = root.join("runtime");
        let installed = root.join("bin/rawr");
        let replaced = root.join("old/rawr");
        fs::create_dir_all(installed.parent().unwrap()).unwrap();
        fs::create_dir_all(replaced.parent().unwrap()).unwrap();
        fs::write(&installed, b"installed").unwrap();
        fs::write(&replaced, b"old").unwrap();
        let lineage = "1".repeat(64);
        let other = "2".repeat(64);
        // Each entry's lineage and users.
        let fixtures = [
            ("current", Some(&lineage), None),
            ("superseded", Some(&lineage), None),
            ("installed", Some(&lineage), Some(&installed)),
            ("replaced", Some(&lineage), Some(&replaced)),
            ("unrecorded", None, None),
            ("other", Some(&other), None),
            ("leased", Some(&lineage), None),
        ];
        for (name, recorded, user) in fixtures {
            let entry = runtimes.join(name);
            fs::create_dir_all(entry.join("lib")).unwrap();
            fs::write(entry.join("lib/librawr-0.rlib"), [0; 4096]).unwrap();
            fs::write(entry.join(".lock"), b"").unwrap();
            if let Some(recorded) = recorded {
                fs::write(entry.join(super::LINEAGE), recorded).unwrap();
            }
            if let Some(user) = user {
                super::users::Users::of(&entry).enroll(user);
            }
        }
        // A reinstall replaces the old executable.
        fs::remove_file(&replaced).unwrap();
        fs::write(&replaced, b"reinstalled from other sources").unwrap();
        let leased = fs::File::open(runtimes.join("leased/.lock")).unwrap();
        leased.lock_shared().unwrap();
        let current = runtimes.join("current");
        super::replace(&runtimes, &current, &lineage);
        let kept = ["current", "installed", "leased", "other"];
        assert_eq!(entries(&runtimes), kept);
        // A build that reuses the current entry compiles nothing, and an
        // identical replacement finds nothing more to remove.
        super::replace(&runtimes, &current, &lineage);
        assert_eq!(entries(&runtimes), kept);
        drop(leased);
        // `rawr cache clean` keeps only what an installed rawr links.
        super::prune(&runtimes, &[], std::time::Duration::ZERO);
        assert_eq!(entries(&runtimes), ["installed"]);
        fs::remove_dir_all(root).unwrap();
    }
}
