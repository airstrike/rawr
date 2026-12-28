//! Crate-specific input witnesses required before shared API replay (D640).
//!
//! These are projections of the completed input baseline, not another parser
//! for Cargo declarations or rustc dep-info. Generated products stay local;
//! their agreed outputs are retained separately by `bindings::Script`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::{build, proof, Allocation, Baseline};
use crate::cargo;

const SCHEMA: u32 = 3;

/// Current request authority, captured before any shared API is consumed.
#[derive(Clone, PartialEq)]
pub(crate) struct Current {
    project: PathBuf,
    compiler: String,
    config: [u8; 32],
    projection: Vec<(String, Option<String>)>,
    environment: BTreeMap<String, String>,
    limits: cargo::Limits,
}

impl Current {
    #[cfg(test)]
    pub(crate) fn fixture() -> Self {
        Self {
            project: PathBuf::from("/fixture-project"),
            compiler: "fixture compiler".to_owned(),
            config: [0; 32],
            projection: Vec::new(),
            environment: BTreeMap::new(),
            limits: cargo::Limits::standard(),
        }
    }

    pub(crate) fn capture(
        compilers: &mut crate::runner::runtime::Compilers,
        project: &Path,
        config: &cargo::config::Provenance,
        limits: &cargo::Limits,
    ) -> Option<Self> {
        config.revalidate(limits, "shared binding replay").ok()?;
        Some(Self {
            project: project.canonicalize().ok()?,
            compiler: crate::runner::runtime::compiler_identity(compilers, project, config).ok()?,
            config: *config.universe_context().as_bytes(),
            projection: config
                .projection()
                .build_entries()
                .map(|(key, value)| (key.to_owned(), value.map(ToOwned::to_owned)))
                .collect(),
            environment: {
                // A build script sees `[env]` over the process, as Cargo gives it.
                let mut environment = config
                    .environment()
                    .entries()
                    .map(|(key, value)| (key.to_owned(), value.to_owned()))
                    .collect();
                config.env().apply(&mut environment);
                environment
            },
            limits: *limits,
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Inputs {
    schema: u32,
    compiler: String,
    config: [u8; 32],
    projection: Vec<(String, Option<String>)>,
    paths: Vec<File>,
    environment: BTreeMap<String, Option<String>>,
    fingerprint: [u8; 32],
}

/// The source path and evaluation mode already established by a baseline.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct File {
    package: String,
    path: PathBuf,
    read: Read,
}

/// How a baseline read one input path.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum Read {
    /// One file's bytes.
    File,
    /// A declared path: a file, or every file of the directory it names.
    Tree,
    /// A package's source tree, walked as Cargo lists a package.
    Package,
}

/// Why a table's build inputs make no shared proof: its table stays with
/// the project.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Unshared {
    /// A source of its closure lies in the project, as the project's own
    /// crates do (D608.4).
    Project,
    /// This package of its closure comes from no registry, git or path
    /// source the build saw.
    Source(String),
    /// Its compile read this environment variable, which comes from no
    /// source another project can check.
    Environment(String),
    /// Its closure names no package.
    Unrecorded,
    /// One of its inputs could not be read.
    Unreadable,
}

impl std::fmt::Display for Unshared {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Project => formatter.write_str("it reaches a crate of this project"),
            Self::Source(package) => write!(
                formatter,
                "`{package}` comes from no registry, git or path source rawr's build saw"
            ),
            Self::Environment(key) => write!(
                formatter,
                "its compile read `{key}`, which neither Cargo nor this project's \
                 configuration sets as rawr's build saw it"
            ),
            Self::Unrecorded => formatter.write_str("its build inputs were not recorded"),
            Self::Unreadable => formatter.write_str("one of its build inputs could not be read"),
        }
    }
}

/// The generated files each package's compile read, by package id and path
/// under its build script's `OUT_DIR`. A package whose compile left no
/// dep-info naming that `OUT_DIR` is absent: every file it has counts.
#[cfg(feature = "rustc-driver")]
pub(crate) struct Reads(BTreeMap<String, BTreeSet<String>>);

#[cfg(feature = "rustc-driver")]
impl Reads {
    /// What `build`'s compiles read, by the recipes of its `baseline`: each
    /// file or path a recipe names under the `OUT_DIR` of a build script
    /// whose package's dep-info names that `OUT_DIR`.
    pub(crate) fn of(baseline: &Baseline, build: &build::Build) -> Self {
        let mut compiled = BTreeSet::<(&str, &Path)>::new();
        for recipe in &baseline.recipes {
            if let proof::Recipe::DepInfo {
                package_id,
                out_directories,
                ..
            } = recipe
            {
                for out_dir in out_directories {
                    compiled.insert((package_id, out_dir));
                }
            }
        }
        let mut reads = BTreeMap::<String, BTreeSet<String>>::new();
        let mut under = BTreeMap::<&Path, Vec<&str>>::new();
        for script in &build.evidence.scripts {
            if compiled.contains(&(script.package_id.as_ref(), script.out_dir.as_path())) {
                reads.entry(script.package_id.to_string()).or_default();
                under
                    .entry(script.out_dir.as_path())
                    .or_default()
                    .push(&script.package_id);
            }
        }
        if under.is_empty() {
            return Self(reads);
        }
        for recipe in &baseline.recipes {
            let (proof::Recipe::File { path, .. } | proof::Recipe::Path { path, .. }) = recipe
            else {
                continue;
            };
            for out_dir in path.ancestors().skip(1) {
                let Some(packages) = under.get(out_dir) else {
                    continue;
                };
                let Some(relative) = path
                    .strip_prefix(out_dir)
                    .ok()
                    .and_then(Path::to_str)
                    .filter(|relative| !relative.is_empty())
                else {
                    continue;
                };
                for package in packages {
                    if let Some(read) = reads.get_mut(*package) {
                        read.insert(relative.to_owned());
                    }
                }
            }
        }
        Self(reads)
    }

    /// Keep, in each package's outputs, only the files its compile read.
    pub(crate) fn restrict(&self, scripts: &mut BTreeMap<String, Vec<crate::bindings::Script>>) {
        for (package, outputs) in scripts {
            if let Some(read) = self.0.get(package) {
                for output in outputs.iter_mut() {
                    output.read(read);
                }
                outputs.sort_unstable();
            }
        }
    }
}

/// A historical witness whose current request and filesystem agree.
pub(crate) struct Validated<'inputs> {
    inputs: &'inputs Inputs,
    filesystem: proof::Proof,
}

impl Validated<'_> {
    pub(crate) fn inputs(&self) -> &Inputs {
        self.inputs
    }

    pub(crate) fn identity(&self) -> Option<[u8; 32]> {
        Some(Sha256::digest(serde_json::to_vec(self.inputs).ok()?).into())
    }

    /// Keep the same evaluated file and directory witnesses for live reload.
    pub(crate) fn into_filesystem(self) -> proof::Proof {
        self.filesystem
    }
}

/// One build's baseline indexed by package, built once for every table
/// the build extracted: each table's capture reads only its own packages'
/// recipes and entries, and each input path is observed once however many
/// tables' closures reach it (#1846).
pub(crate) struct Capture<'build> {
    baseline: &'build Baseline,
    build: &'build build::Build,
    current: &'build Current,
    /// The positions in the baseline of each package's file, path and
    /// environment recipes.
    recipes: BTreeMap<&'build str, Vec<usize>>,
    /// The positions in the baseline's proof of each package's registry
    /// marker and package-source tree.
    entries: BTreeMap<&'build str, Vec<usize>>,
    /// Each package's build-script executions.
    scripts: BTreeMap<&'build str, Vec<&'build build::Script>>,
    /// Every build script's `OUT_DIR`.
    out_directories: BTreeSet<&'build Path>,
    /// Each input path's entry as this capture observed it.
    observed: Observed,
}

impl<'build> Capture<'build> {
    pub(crate) fn new(
        baseline: &'build Baseline,
        build: &'build build::Build,
        current: &'build Current,
    ) -> Self {
        let mut recipes = BTreeMap::<&str, Vec<usize>>::new();
        for (index, recipe) in baseline.recipes.iter().enumerate() {
            let package = match recipe {
                proof::Recipe::File {
                    package_id: Some(package),
                    ..
                }
                | proof::Recipe::Path {
                    package_id: Some(package),
                    ..
                }
                | proof::Recipe::Environment {
                    package_id: package,
                    ..
                } => package,
                _ => continue,
            };
            recipes.entry(package).or_default().push(index);
        }
        let mut entries = BTreeMap::<&str, Vec<usize>>::new();
        for (index, entry) in baseline.proof.stored_parts().1.iter().enumerate() {
            let package = match entry {
                proof::Entry::Registry { package_id, .. }
                | proof::Entry::Directory {
                    role: proof::Role::DefaultPackageSource,
                    package_id: Some(package_id),
                    ..
                } => package_id,
                _ => continue,
            };
            entries.entry(package).or_default().push(index);
        }
        let mut scripts = BTreeMap::<&str, Vec<&build::Script>>::new();
        let mut out_directories = BTreeSet::new();
        for script in &build.evidence.scripts {
            scripts.entry(&script.package_id).or_default().push(script);
            out_directories.insert(script.out_dir.as_path());
        }
        Self {
            baseline,
            build,
            current,
            recipes,
            entries,
            scripts,
            out_directories,
            observed: Observed::default(),
        }
    }

    /// Retain only inputs belonging to the selected immutable crate closure.
    /// A project source or ambiguous generated environment cannot become a
    /// shared proof. Its table remains usable by the normal local owner.
    pub(crate) fn inputs(&mut self, packages: &[String]) -> Result<Inputs, Unshared> {
        self.within(packages, Sources::Shared)
    }

    /// The inputs of a table only this project replays (`bindings::stage`):
    /// its own sources may be among them, and their contents are checked
    /// before each replay as any input's are.
    pub(crate) fn staged(&mut self, packages: &[String]) -> Option<Inputs> {
        self.within(packages, Sources::Project).ok()
    }

    /// Whether `path` lies in some build script's `OUT_DIR`.
    fn generated(&self, path: &Path) -> bool {
        path.ancestors()
            .any(|ancestor| self.out_directories.contains(ancestor))
    }

    fn within(&mut self, packages: &[String], sources: Sources) -> Result<Inputs, Unshared> {
        let (baseline, build, current) = (self.baseline, self.build, self.current);
        let selected = packages.iter().map(String::as_str).collect::<BTreeSet<_>>();
        if selected.is_empty() {
            return Err(Unshared::Unrecorded);
        }
        if let Some(id) = selected.iter().find(|id| {
            // A path package's files are checked before its table's
            // replay; its table stays with the project (#398).
            !(id.starts_with("registry+") || id.starts_with("git+") || id.starts_with("path+"))
                || !build.evidence.packages.contains_key(id)
        }) {
            return Err(Unshared::Source((*id).to_owned()));
        }
        let shared = sources == Sources::Shared;
        let mut paths = BTreeSet::new();
        let mut environment = BTreeMap::new();
        for index in positions(&self.recipes, &selected) {
            let recipe = &baseline.recipes[index];
            match recipe {
                proof::Recipe::File {
                    package_id: Some(package),
                    path,
                    ..
                }
                | proof::Recipe::Path {
                    package_id: Some(package),
                    path,
                    ..
                } => {
                    if self.generated(path) {
                        continue;
                    }
                    if shared && path.starts_with(&current.project) {
                        return Err(Unshared::Project);
                    }
                    paths.insert(File {
                        package: package.to_string(),
                        path: path.clone(),
                        read: if matches!(recipe, proof::Recipe::Path { .. }) {
                            Read::Tree
                        } else {
                            Read::File
                        },
                    });
                }
                proof::Recipe::Environment {
                    package_id,
                    execution,
                    key,
                    value,
                } => {
                    let scripts = self
                        .scripts
                        .get(package_id.as_ref())
                        .map_or(&[][..], Vec::as_slice);
                    let declaration = scripts.iter().any(|script| {
                        script.out_dir.as_os_str() == Path::new(execution.as_ref()).as_os_str()
                    });
                    // Compiler environment supplied by Cargo or the package's
                    // build script is an output, bound by its immutable package
                    // and Script evidence. Explicit rerun-if-env-changed is
                    // always an input, even if it has the same variable name.
                    let generated = !declaration
                        && (cargo_environment(key)
                            || scripts.iter().any(|script| {
                                script.environment.iter().any(|(name, output)| {
                                    name == key && Some(output.as_ref()) == value.as_deref()
                                })
                            }));
                    // The roots rawr's wrapper records (D866) and each
                    // unit's own calls entry (D1132.3) are rawr's own
                    // variables, set for its checks: they decide where a
                    // record is written and are in the unit's fingerprint,
                    // but no compiled API reads them. A generated crate's
                    // table is bound by its files, and a crate's whose calls
                    // rawr records is shared as any other's.
                    if generated || rawr_import_model::record::is_tracked_by_wrapper(key) {
                        continue;
                    }
                    if current.environment.get(key.as_ref()).map(String::as_str) != value.as_deref()
                    {
                        // Unknown Cargo/config injection has no ambient input
                        // proof. Do not guess how another project obtains it.
                        return Err(Unshared::Environment(key.to_string()));
                    }
                    let value = value.as_deref().map(ToOwned::to_owned);
                    if let Some(previous) = environment.insert(key.to_string(), value.clone())
                        && previous != value
                    {
                        return Err(Unshared::Environment(key.to_string()));
                    }
                }
                _ => unreachable!("the index holds only file, path and environment recipes"),
            }
        }
        // A build script without `rerun-if` inputs reruns when its package
        // changes. Registry extraction is immutable and witnessed by its
        // marker; a path or Git package is walked again as a whole, so an
        // added file invalidates it as a changed one does.
        let stored = baseline.proof.stored_parts().1;
        for index in positions(&self.entries, &selected) {
            let (package, path, read) = match &stored[index] {
                proof::Entry::Registry {
                    package_id, root, ..
                } => (
                    package_id,
                    Path::new(root.as_ref()).join(".cargo-ok"),
                    Read::File,
                ),
                proof::Entry::Directory {
                    package_id: Some(package_id),
                    path,
                    ..
                } => (package_id, PathBuf::from(path.as_ref()), Read::Package),
                _ => unreachable!("the index holds only registry and package-source entries"),
            };
            if shared && path.starts_with(&current.project) {
                return Err(Unshared::Project);
            }
            paths.insert(File {
                package: package.to_string(),
                path,
                read,
            });
        }
        let paths = paths.into_iter().collect::<Vec<_>>();
        let fingerprint = self.fingerprint(&paths).ok_or(Unshared::Unreadable)?;
        Ok(Inputs {
            schema: SCHEMA,
            compiler: current.compiler.clone(),
            config: current.config,
            projection: current.projection.clone(),
            paths,
            environment,
            fingerprint,
        })
    }

    /// The fingerprint [`evaluate`] gives `paths`, from each path's entry
    /// as this capture first observed it.
    fn fingerprint(&mut self, paths: &[File]) -> Option<[u8; 32]> {
        let limits = &self.current.limits;
        let mut entries = self.observed.entries(paths, limits)?;
        let mut allocation = Allocation::for_replay(limits);
        let fingerprint = proof::fingerprint(&mut entries, &mut allocation).ok()?;
        Some(*fingerprint.as_bytes())
    }
}

/// Each input path's entry as one pass observed it, `None` when it could
/// not be. A pass over many tables, a build's captures or a round's checks,
/// observes a file their inputs share once, not once per table (#1846).
#[derive(Default)]
pub(crate) struct Observed(BTreeMap<File, Option<proof::Entry>>);

impl Observed {
    /// The entry of each of `paths`, observed now unless this pass already
    /// did; `None` when one could not be.
    fn entries(&mut self, paths: &[File], limits: &cargo::Limits) -> Option<Vec<&proof::Entry>> {
        for file in paths {
            if !self.0.contains_key(file) {
                let mut allocation = Allocation::for_replay(limits);
                let entry = proof::entry(&file.recipe(), limits, &mut allocation).ok();
                self.0.insert(file.clone(), entry);
            }
        }
        paths.iter().map(|file| self.0[file].as_ref()).collect()
    }

    /// How many paths this pass observed.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

/// Whether a capture's inputs may lie in the project.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Sources {
    /// A shared table's: none may.
    Shared,
    /// A staged table's, which only this project replays: they may.
    Project,
}

/// The positions of `selected`'s `indexed` items, in baseline order, so a
/// closure's capture meets them as a walk of the whole baseline would.
fn positions(indexed: &BTreeMap<&str, Vec<usize>>, selected: &BTreeSet<&str>) -> Vec<usize> {
    let mut positions: Vec<usize> = selected
        .iter()
        .filter_map(|package| indexed.get(package))
        .flatten()
        .copied()
        .collect();
    positions.sort_unstable();
    positions
}

impl File {
    /// The recipe that observes this path as its baseline read it.
    fn recipe(&self) -> proof::Recipe {
        let package_id = Some(self.package.as_str().into());
        let path = self.path.clone();
        match self.read {
            Read::File => proof::Recipe::File {
                role: proof::Role::DependencySource,
                package_id,
                path,
            },
            Read::Tree => proof::Recipe::Path {
                role: proof::Role::DeclaredInput,
                package_id,
                path,
            },
            Read::Package => proof::Recipe::Directory {
                role: proof::Role::DefaultPackageSource,
                package_id,
                path,
            },
        }
    }
}

impl Inputs {
    #[cfg(test)]
    pub(crate) fn validate<'inputs>(
        &'inputs self,
        current: &Current,
    ) -> Option<Validated<'inputs>> {
        self.validate_observed(current, &mut Observed::default())
    }

    /// [`Inputs::validate`], taking the entry of each path `observed`
    /// holds instead of observing it again.
    pub(crate) fn validate_observed<'inputs>(
        &'inputs self,
        current: &Current,
        observed: &mut Observed,
    ) -> Option<Validated<'inputs>> {
        if self.schema != SCHEMA
            || self.compiler != current.compiler
            || self.config != current.config
            || self.projection != current.projection
            || !self.environment.iter().all(|(key, expected)| {
                current.environment.get(key).map(String::as_str) == expected.as_deref()
            })
        {
            return None;
        }
        let limits = &current.limits;
        let entries = observed
            .entries(&self.paths, limits)?
            .into_iter()
            .cloned()
            .collect();
        let filesystem = proof::seal(entries, &mut Allocation::for_replay(limits)).ok()?;
        (*filesystem.fingerprint().as_bytes() == self.fingerprint).then_some(Validated {
            inputs: self,
            filesystem,
        })
    }

    #[cfg(test)]
    pub(crate) fn fixture() -> Self {
        Self {
            schema: SCHEMA,
            compiler: "fixture compiler".to_owned(),
            config: [0; 32],
            projection: Vec::new(),
            paths: Vec::new(),
            environment: BTreeMap::new(),
            fingerprint: fingerprint(&[], &cargo::Limits::standard()).expect("empty input proof"),
        }
    }

    #[cfg(test)]
    pub(crate) fn fixture_paths(files: &[PathBuf], trees: &[PathBuf]) -> Self {
        let mut inputs = Self::fixture();
        inputs.paths = files
            .iter()
            .map(|path| (path, Read::File))
            .chain(trees.iter().map(|path| (path, Read::Tree)))
            .map(|(path, read)| File {
                package: "registry+https://example.invalid/index#fixture@1.0.0".to_owned(),
                path: path.clone(),
                read,
            })
            .collect();
        inputs.fingerprint =
            fingerprint(&inputs.paths, &cargo::Limits::standard()).expect("fixture paths evaluate");
        inputs
    }
}

#[cfg(test)]
fn fingerprint(paths: &[File], limits: &cargo::Limits) -> Option<[u8; 32]> {
    Some(*evaluate(paths, limits)?.fingerprint().as_bytes())
}

#[cfg(test)]
fn evaluate(paths: &[File], limits: &cargo::Limits) -> Option<proof::Proof> {
    let recipes = paths.iter().map(File::recipe).collect::<Vec<_>>();
    let mut allocation = Allocation::for_replay(limits);
    proof::evaluate(&recipes, limits, &mut allocation).ok()
}

/// Cargo owns these compile-time variables for every invocation. Their value
/// is derived from the immutable package/target or the captured OUT_DIR; an
/// unrelated ambient variable with the same name cannot override them.
fn cargo_environment(key: &str) -> bool {
    matches!(
        key,
        "OUT_DIR"
            | "CARGO_CRATE_NAME"
            | "CARGO_BIN_NAME"
            | "CARGO_MANIFEST_DIR"
            | "CARGO_MANIFEST_PATH"
            | "CARGO_PKG_VERSION"
            | "CARGO_PKG_VERSION_MAJOR"
            | "CARGO_PKG_VERSION_MINOR"
            | "CARGO_PKG_VERSION_PATCH"
            | "CARGO_PKG_VERSION_PRE"
            | "CARGO_PKG_AUTHORS"
            | "CARGO_PKG_NAME"
            | "CARGO_PKG_DESCRIPTION"
            | "CARGO_PKG_HOMEPAGE"
            | "CARGO_PKG_REPOSITORY"
            | "CARGO_PKG_LICENSE"
            | "CARGO_PKG_LICENSE_FILE"
            | "CARGO_PKG_RUST_VERSION"
            | "CARGO_PKG_README"
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{build, proof, Allocation, Baseline, Capture, Current, Unshared};

    static NEXT: AtomicUsize = AtomicUsize::new(0);
    const PACKAGE: &str = "registry+https://example.invalid/index#demo@1.0.0";

    fn fixture() -> (PathBuf, Baseline, build::Build, Current) {
        let root = std::env::temp_dir().join(format!(
            "rawr-binding-inputs-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(root.join("source")).unwrap();
        fs::create_dir_all(root.join("project/generated")).unwrap();
        let root = root.canonicalize().unwrap();
        let package = root.join("source");
        let out_dir = root.join("project/generated");
        fs::write(
            package.join("lib.rs"),
            "pub type Width = [u8; env!(\"WIDTH\").len()];",
        )
        .unwrap();
        fs::write(root.join("declared.txt"), "original").unwrap();
        fs::write(out_dir.join("generated.rs"), "// generated").unwrap();
        let mut current = Current::fixture();
        current.project = root.join("project");
        current
            .environment
            .insert("DECLARED_WIDTH".to_owned(), "small".to_owned());
        let recipes = vec![
            proof::Recipe::File {
                role: proof::Role::DependencySource,
                package_id: Some(PACKAGE.into()),
                path: package.join("lib.rs"),
            },
            proof::Recipe::File {
                role: proof::Role::DependencySource,
                package_id: Some(PACKAGE.into()),
                path: out_dir.join("generated.rs"),
            },
            proof::Recipe::Path {
                role: proof::Role::DeclaredInput,
                package_id: Some(PACKAGE.into()),
                path: root.join("declared.txt"),
            },
            proof::Recipe::Environment {
                package_id: PACKAGE.into(),
                execution: out_dir.to_str().unwrap().into(),
                key: "DECLARED_WIDTH".into(),
                value: Some("small".into()),
            },
            proof::Recipe::Environment {
                package_id: PACKAGE.into(),
                execution: "library.d".into(),
                key: "WIDTH".into(),
                value: Some("generated width".into()),
            },
        ]
        .into_boxed_slice();
        let mut allocation = Allocation::for_replay(&current.limits);
        let proof = proof::evaluate(&recipes, &current.limits, &mut allocation).unwrap();
        let baseline = Baseline {
            #[cfg(feature = "rustc-driver")]
            partitions: None,
            proof,
            recipes,
            recipe_allocation: super::super::Usage { items: 0, bytes: 0 },
            allocation,
            universe_build: None,
        };
        let build = build::Build {
            evidence: build::Evidence {
                usage: super::super::Usage { items: 0, bytes: 0 },
                packages: [(
                    PACKAGE.into(),
                    build::Package {
                        manifest: package.join("Cargo.toml"),
                        root: package,
                        build_script: None,
                    },
                )]
                .into(),
                scripts: Box::from([build::Script {
                    compiler: None,
                    package_id: PACKAGE.into(),
                    out_dir,
                    cfg: Box::default(),
                    environment: Box::from([("WIDTH".into(), "generated width".into())]),
                }]),
                artifacts: Box::default(),
                environment: Box::default(),
            },
            package_files: BTreeMap::new(),
            #[cfg(feature = "rustc-driver")]
            closure: None,
        };
        (root, baseline, build, current)
    }

    /// A package's outputs keep the generated files its compile read, once
    /// its dep-info names its `OUT_DIR`; without that, every file counts.
    #[cfg(feature = "rustc-driver")]
    #[test]
    fn outputs_keep_the_generated_files_the_compile_read() {
        let (root, mut baseline, build, _) = fixture();
        let out_dir = build.evidence.scripts[0].out_dir.clone();
        fs::create_dir_all(out_dir.join("native")).unwrap();
        fs::write(out_dir.join("native/objects.o"), out_dir.to_str().unwrap()).unwrap();
        let observed = || {
            BTreeMap::from([(
                PACKAGE.to_owned(),
                vec![crate::bindings::Script::new([], [], &out_dir).unwrap()],
            )])
        };
        let files = |scripts: &BTreeMap<String, Vec<crate::bindings::Script>>| {
            scripts[PACKAGE][0]
                .files
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        };
        let mut unread = observed();
        super::Reads::of(&baseline, &build).restrict(&mut unread);
        assert_eq!(files(&unread), ["generated.rs", "native/objects.o"]);
        let mut recipes = std::mem::take(&mut baseline.recipes).into_vec();
        recipes.push(proof::Recipe::DepInfo {
            package_id: PACKAGE.into(),
            path: root.join("demo.d"),
            package_root: root.join("source"),
            out_directories: Box::from([out_dir.clone()]),
        });
        baseline.recipes = recipes.into_boxed_slice();
        let mut read = observed();
        super::Reads::of(&baseline, &build).restrict(&mut read);
        assert_eq!(files(&read), ["generated.rs"]);
        fs::remove_dir_all(root).unwrap();
    }

    /// One capture serves every table of a build, and one pass of checks
    /// every table of a round: a table captured or checked after another
    /// that shares its files gets what it would alone, its fingerprint
    /// the one its paths evaluate to (#1846).
    #[test]
    fn a_shared_capture_and_check_give_each_table_what_it_would_alone() {
        let (root, baseline, build, current) = fixture();
        let packages = [PACKAGE.to_owned()];
        let alone = Capture::new(&baseline, &build, &current)
            .inputs(&packages)
            .unwrap();
        let mut capture = Capture::new(&baseline, &build, &current);
        let first = capture.inputs(&packages).unwrap();
        let staged = capture.staged(&packages).unwrap();
        assert_eq!(first, alone);
        assert_eq!(staged, alone);
        assert_eq!(
            super::fingerprint(&alone.paths, &current.limits),
            Some(alone.fingerprint)
        );
        let mut observed = super::Observed::default();
        let checked = alone
            .validate_observed(&current, &mut observed)
            .unwrap()
            .into_filesystem();
        let again = first
            .validate_observed(&current, &mut observed)
            .unwrap()
            .into_filesystem();
        let fresh = alone.validate(&current).unwrap().into_filesystem();
        assert!(checked.fingerprint() == fresh.fingerprint());
        assert!(again.entries() == fresh.entries());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn declared_inputs_are_rechecked_before_api_replay_across_projects() {
        let (root, baseline, build, mut current) = fixture();
        let inputs = Capture::new(&baseline, &build, &current)
            .inputs(&[PACKAGE.to_owned()])
            .unwrap();
        assert!(inputs.validate(&current).is_some());
        // Relocating the consuming project or removing the publisher's build
        // products does not change the crate's input proof.
        current.project = root.join("second-project");
        fs::remove_dir_all(root.join("project/generated")).unwrap();
        assert!(inputs.validate(&current).is_some());
        current
            .environment
            .insert("DECLARED_WIDTH".to_owned(), "large".to_owned());
        assert!(inputs.validate(&current).is_none());
        current
            .environment
            .insert("DECLARED_WIDTH".to_owned(), "small".to_owned());
        fs::write(root.join("declared.txt"), "changed").unwrap();
        assert!(inputs.validate(&current).is_none());
        fs::write(root.join("declared.txt"), "original").unwrap();
        assert!(inputs.validate(&current).is_some());
        current.compiler.push_str(" changed");
        assert!(inputs.validate(&current).is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn project_sources_and_unknown_compiler_environment_cannot_publish() {
        let (root, mut baseline, build, mut current) = fixture();
        current.project = root.clone();
        assert_eq!(
            Capture::new(&baseline, &build, &current)
                .inputs(&[PACKAGE.to_owned()])
                .unwrap_err(),
            Unshared::Project
        );
        // A table only the project replays may name its sources: their
        // contents are checked before each replay.
        let staged = Capture::new(&baseline, &build, &current)
            .staged(&[PACKAGE.to_owned()])
            .unwrap();
        assert!(staged.validate(&current).is_some());
        current.project = root.join("project");
        let proof::Recipe::Environment { key, .. } = &mut baseline.recipes[4] else {
            panic!("fixture compiler environment");
        };
        *key = "UNEXPLAINED_OUTPUT".into();
        assert_eq!(
            Capture::new(&baseline, &build, &current)
                .inputs(&[PACKAGE.to_owned()])
                .unwrap_err(),
            Unshared::Environment("UNEXPLAINED_OUTPUT".to_owned())
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// A generated crate's unit reads the roots rawr's wrapper records
    /// (D866), which only rawr's own build sets: its table is staged for the
    /// next demand round as any project crate's is (#660), and replays with
    /// its files unchanged.
    #[test]
    fn the_record_roots_rawr_sets_are_no_input_of_a_staged_table() {
        let (root, mut baseline, build, current) = fixture();
        let mut recipes = std::mem::take(&mut baseline.recipes).into_vec();
        recipes.push(proof::Recipe::Environment {
            package_id: PACKAGE.into(),
            execution: "library.d".into(),
            key: rawr_import_model::record::ROOTS.into(),
            value: Some(root.join("project").to_str().unwrap().into()),
        });
        baseline.recipes = recipes.into_boxed_slice();
        assert!(!current
            .environment
            .contains_key(rawr_import_model::record::ROOTS));
        let staged = Capture::new(&baseline, &build, &current)
            .staged(&[PACKAGE.to_owned()])
            .unwrap();
        assert!(!staged
            .environment
            .contains_key(rawr_import_model::record::ROOTS));
        assert!(staged.validate(&current).is_some());
        fs::remove_dir_all(root).unwrap();
    }

    /// A crate whose calls rawr records (D1131.1) tracks the calls entry,
    /// which only rawr's build sets: its table is still shared.
    #[test]
    fn a_calls_entry_rawr_sets_is_no_input_of_a_shared_table() {
        let (root, mut baseline, build, current) = fixture();
        let entry = rawr_import_model::record::CALLS_ENTRY.to_owned();
        let mut recipes = std::mem::take(&mut baseline.recipes).into_vec();
        recipes.push(proof::Recipe::Environment {
            package_id: PACKAGE.into(),
            execution: "library.d".into(),
            key: entry.as_str().into(),
            value: Some("1".into()),
        });
        baseline.recipes = recipes.into_boxed_slice();
        let inputs = Capture::new(&baseline, &build, &current)
            .inputs(&[PACKAGE.to_owned()])
            .unwrap();
        assert!(!inputs.environment.contains_key(&entry));
        assert!(inputs.validate(&current).is_some());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn declared_directory_additions_and_absent_inputs_invalidate() {
        let (root, mut baseline, build, current) = fixture();
        let proof::Recipe::Path { path, .. } = &mut baseline.recipes[2] else {
            panic!("fixture declared path");
        };
        *path = root.join("missing");
        let inputs = Capture::new(&baseline, &build, &current)
            .inputs(&[PACKAGE.to_owned()])
            .unwrap();
        assert!(inputs.validate(&current).is_some());
        fs::create_dir(root.join("missing")).unwrap();
        assert!(inputs.validate(&current).is_none());
        let inputs = Capture::new(&baseline, &build, &current)
            .inputs(&[PACKAGE.to_owned()])
            .unwrap();
        fs::write(root.join("missing/new.txt"), "new").unwrap();
        assert!(inputs.validate(&current).is_none());
        fs::remove_dir_all(root).unwrap();
    }

    /// A build script without `rerun-if` inputs runs again when its package
    /// changes, so a table its package's tree fed replays only while that
    /// tree is unchanged: a file added to it invalidates the table too.
    #[test]
    fn a_package_tree_is_rechecked_before_api_replay() {
        let (root, mut baseline, build, current) = fixture();
        fs::write(
            root.join("source/Cargo.toml"),
            "[package]\nname = \"source\"\n",
        )
        .unwrap();
        let mut recipes = baseline.recipes.into_vec();
        recipes.push(proof::Recipe::Directory {
            role: proof::Role::DefaultPackageSource,
            package_id: Some(PACKAGE.into()),
            path: root.join("source"),
        });
        let mut allocation = Allocation::for_replay(&current.limits);
        baseline.proof = proof::evaluate(&recipes, &current.limits, &mut allocation).unwrap();
        baseline.recipes = recipes.into_boxed_slice();
        let inputs = Capture::new(&baseline, &build, &current)
            .inputs(&[PACKAGE.to_owned()])
            .unwrap();
        assert!(inputs.validate(&current).is_some());
        fs::write(root.join("source/added.rs"), "").unwrap();
        assert!(inputs.validate(&current).is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(feature = "rustc-driver")]
    #[test]
    fn shared_proof_keeps_exact_missing_and_tree_watches() {
        let (root, _, _, current) = fixture();
        let file = root.join("declared.txt");
        let missing = root.join("not-created");
        let tree = root.join("source");
        let inputs = super::Inputs::fixture_paths(
            std::slice::from_ref(&file),
            &[missing.clone(), tree.clone()],
        );
        let filesystem = inputs
            .validate(&Current::fixture())
            .unwrap()
            .into_filesystem();
        let shared = proof::Proof::shared(Box::default(), [9; 32], [&filesystem]);
        let watches = shared.watch().collect::<Vec<_>>();
        assert!(watches.contains(&rawr_import_model::input::proof::Watch::Exact(file)));
        assert!(watches.contains(&rawr_import_model::input::proof::Watch::Exact(missing)));
        assert!(watches.contains(&rawr_import_model::input::proof::Watch::Tree(tree)));
        assert!(!watches.iter().any(|watch| match watch {
            rawr_import_model::input::proof::Watch::Exact(path)
            | rawr_import_model::input::proof::Watch::Tree(path) =>
                path.starts_with(&current.project),
        }));
        fs::remove_dir_all(root).unwrap();
    }
}
