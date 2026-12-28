//! Canonical source/package evidence and exact live-reload inputs.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rawr_runtime::{diagnostic, ImmutableString};

/// Bounded filesystem observation transport; never a current membership proof.
#[cfg(all(feature = "rust-import", unix))]
pub mod observation;

/// One canonical package in the resolved source graph.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Package {
    name: ImmutableString,
    root: PathBuf,
    source: PathBuf,
    /// Native modules of a marked crate: Rust inputs, never Rawr sources.
    rust_modules: Box<[(PathBuf, String)]>,
    /// Which of `rust_modules` are crate module files the program mounts,
    /// which a snapshot names by digest instead of carrying their text. A
    /// set: a snapshot asks it of each of thousands of modules.
    crate_modules: BTreeSet<PathBuf>,
    /// The root `Cargo.toml` of a package app: a Rust input.
    cargo: Option<(PathBuf, String)>,
    /// The file that keeps the prepared items the configuration's check
    /// refused, with the text the check read (D1120.4): an input of the
    /// check, which a snapshot names by digest.
    refused: Option<(PathBuf, String)>,
    /// The file that keeps the records of what runs from source, with the
    /// text the check read (D1140): the runner reads that text, whatever
    /// rawr it is.
    records: Option<(PathBuf, String)>,
    /// The features Cargo enables for the package's target.
    features: rawr_runtime::features::Enabled,
}

/// One exact Rawr source snapshot in the resolved graph.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Source {
    path: PathBuf,
    package: ImmutableString,
    modules: Box<[ImmutableString]>,
    evidence: diagnostic::Source,
    /// How long the file's own text is, which the evidence holds first,
    /// before the expansions of macro calls laid out after it.
    file: usize,
}

/// The immutable canonical package/source graph used to compile a generation.
///
/// This graph is created from the same parsed package graph consumed to make
/// the generation's executable. It retains canonical filesystem identities and
/// exact source snapshots without retaining a second parsed program.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Graph {
    packages: Box<[Package]>,
    sources: Box<[Source]>,
    entry_package: usize,
    entry_source: usize,
}

/// Canonical filesystem identities whose changes can affect one generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Inputs {
    paths: Box<[PathBuf]>,
    directories: Box<[PathBuf]>,
    trees: Box<[PathBuf]>,
    sources: Box<[PathBuf]>,
    /// Directories the OS watches nothing under, and no watched tree holds:
    /// what builds write, and Cargo's registry and git checkouts.
    unwatched: Box<[PathBuf]>,
}

/// Exact source and manifest contents consumed by one compiled candidate.
/// A clone shares its files.
#[derive(Clone, Debug)]
pub struct Snapshot {
    inputs: Arc<Inputs>,
    files: Arc<[File]>,
    #[cfg(feature = "rust-import")]
    entry: PathBuf,
    /// The entry package's features, which a runner's compile of the
    /// snapshot holds its `cfg(feature = "..")`s under.
    #[cfg(feature = "rust-import")]
    features: rawr_runtime::features::Enabled,
    /// The source graph the snapshot was taken of, when it was kept with
    /// it ([`Self::of`]): a load of the same program is compared with it
    /// in place, never snapshotted again ([`Self::is_of`]).
    #[cfg(feature = "rust-import")]
    source: Option<Arc<Graph>>,
    /// The expansions' basis among the files, when there was one.
    #[cfg(feature = "rust-import")]
    basis: Option<PathBuf>,
}

/// Failure to revalidate one compiled source snapshot.
#[derive(Debug)]
pub enum Error {
    /// An exact input could not be read.
    Read {
        /// Canonical input path.
        path: PathBuf,
        /// Filesystem failure.
        source: io::Error,
    },
    /// An input no longer contains the bytes compiled into the candidate.
    Changed {
        /// Canonical input path.
        path: PathBuf,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct File {
    path: PathBuf,
    /// What the snapshot carries of the file: none of a named one.
    contents: Box<[u8]>,
    held: Held,
}

/// How a snapshot holds a file.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Held {
    /// Its contents, which a save changes: the file must still hold them
    /// when the generation is admitted.
    Read,
    /// Its contents' SHA-256 and length, instead of carrying them: a crate
    /// module file, which is on disk where its readers read it and check
    /// it against the digest.
    Named { digest: [u8; 32], length: usize },
    /// Its contents as an input no save changes: the records of what runs
    /// from source the check read (D1140), which a runner's round may grow
    /// while a save is prepared. The generation is of these contents,
    /// whatever the file holds later.
    Carried,
}

impl File {
    /// `text` at `path`, named by its digest and length and not carried.
    fn named_by_digest(path: &Path, text: &str) -> Self {
        use sha2::Digest as _;
        Self {
            path: path.to_path_buf(),
            contents: Box::default(),
            held: Held::Named {
                digest: sha2::Sha256::digest(text.as_bytes()).into(),
                length: text.len(),
            },
        }
    }

    /// The digest and length of a file the snapshot names.
    #[cfg(feature = "rust-import")]
    const fn named(&self) -> Option<(&[u8; 32], usize)> {
        match &self.held {
            Held::Named { digest, length } => Some((digest, *length)),
            Held::Read | Held::Carried => None,
        }
    }
}

impl Graph {
    /// Retain the canonical exact source graph from a parsed package graph.
    #[must_use]
    pub fn from_package(graph: &crate::Graph) -> Self {
        let packages = graph
            .packages()
            .iter()
            .map(|package| Package {
                name: package.name().into(),
                root: package.root().to_path_buf(),
                source: graph.sources()[package.source().index()]
                    .path()
                    .to_path_buf(),
                rust_modules: native_modules(package)
                    .map(|(path, text)| (path.to_path_buf(), text.to_owned()))
                    .collect(),
                crate_modules: package
                    .crate_sources()
                    .iter()
                    .map(|(path, _)| path.clone())
                    .collect(),
                cargo: package
                    .cargo_manifest()
                    .map(|(path, text)| (path.to_path_buf(), text.to_owned())),
                refused: package.crate_source_refused().cloned(),
                records: package.crate_source_records().cloned(),
                features: package.features().clone(),
            })
            .collect();
        let sources = graph
            .sources()
            .iter()
            .map(|source| Source {
                path: source.path().to_path_buf(),
                package: source.package().into(),
                modules: source.modules().into(),
                evidence: source.diagnostic().clone(),
                file: source.text().len(),
            })
            .collect();
        let entry_package = graph.entry_package().id().index();
        let entry_source = graph.entry_source().id().index();
        Self {
            packages,
            sources,
            entry_package,
            entry_source,
        }
    }

    /// Whether `graph` is the parsed graph this one was retained from, or
    /// one of the same packages and sources with the same texts: what a
    /// snapshot of it holds, compared where it is without copying it.
    #[must_use]
    pub fn is_of(&self, graph: &crate::Graph) -> bool {
        self.entry_package == graph.entry_package().id().index()
            && self.entry_source == graph.entry_source().id().index()
            && self.packages.len() == graph.packages().len()
            && self.sources.len() == graph.sources().len()
            && self
                .packages
                .iter()
                .zip(graph.packages())
                .all(|(held, package)| {
                    let crate_modules = package
                        .crate_sources()
                        .iter()
                        .map(|(path, _)| path)
                        .collect::<BTreeSet<_>>();
                    *held.name == *package.name()
                        && held.root == package.root()
                        && held.source == graph.sources()[package.source().index()].path()
                        && held
                            .rust_modules
                            .iter()
                            .map(|(path, text)| (path.as_path(), text.as_str()))
                            .eq(native_modules(package))
                        && held.crate_modules.iter().eq(crate_modules)
                        && held
                            .cargo
                            .as_ref()
                            .map(|(path, text)| (path.as_path(), text.as_str()))
                            == package.cargo_manifest()
                        && held.refused.as_ref() == package.crate_source_refused()
                        && held.records.as_ref() == package.crate_source_records()
                        && held.features == *package.features()
                })
            && self
                .sources
                .iter()
                .zip(graph.sources())
                .all(|(held, source)| {
                    held.path == source.path()
                        && *held.package == *source.package()
                        && *held.modules == *source.modules()
                        && held.file == source.text().len()
                        && held.evidence == *source.diagnostic()
                })
    }

    /// Return packages in deterministic dependency-discovery order.
    #[must_use]
    pub const fn packages(&self) -> &[Package] {
        &self.packages
    }

    /// Return sources in deterministic module-discovery order.
    #[must_use]
    pub const fn sources(&self) -> &[Source] {
        &self.sources
    }

    /// Return the application package.
    #[must_use]
    pub fn entry_package(&self) -> &Package {
        &self.packages[self.entry_package]
    }

    /// Return the application entry source.
    #[must_use]
    pub fn entry_source(&self) -> &Source {
        &self.sources[self.entry_source]
    }
}

/// The Rust inputs of `package`, each with its whole text. A native root
/// is one, though its Rawr source holds only its `mod` declarations; so is
/// a native binary that runs the program, with its tree, and a crate module
/// whose generic items rawr runs, though its source holds only those items.
fn native_modules(package: &crate::graph::Package) -> impl Iterator<Item = (&Path, &str)> {
    package
        .native_root()
        .into_iter()
        .chain(package.rust_modules())
        .chain(
            package
                .bin()
                .into_iter()
                .flat_map(|bin| std::iter::once(bin.root()).chain(bin.modules())),
        )
        .map(|module| (module.path(), module.text()))
        .chain(
            package
                .crate_sources()
                .iter()
                .map(|(path, text)| (path.as_path(), text.as_str())),
        )
}

impl Inputs {
    /// Derive the exact canonical source and manifest identities in a graph.
    #[must_use]
    pub fn from_graph(graph: &Graph) -> Self {
        let sources = graph
            .sources
            .iter()
            .map(|source| source.path.clone())
            .collect::<BTreeSet<_>>();
        let mut paths = sources.clone();
        let mut native = BTreeSet::new();
        // A `.rs` module edit takes the Rust-change path, never hot reload.
        for (path, _) in graph
            .packages
            .iter()
            .flat_map(|package| package.rust_modules.iter().chain(&package.cargo))
        {
            paths.insert(path.clone());
            native.insert(path.clone());
        }
        let mut inputs = Self::from_paths(paths, BTreeSet::new());
        // A native root is both: its edits are native.
        inputs.sources = sources.difference(&native).cloned().collect();
        inputs
    }

    /// Extend Rawr inputs with exact files and recursively observed native
    /// source roots retained by an imported generation proof.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[doc(hidden)]
    #[must_use]
    pub fn with_imported(
        self,
        imported: impl IntoIterator<Item = rawr_import_model::input::proof::Watch>,
    ) -> Self {
        self.with_native(&Self::imported(imported))
    }

    /// The exact files and recursive roots of an imported generation proof
    /// alone, so one native generation derives its directories once.
    ///
    /// A proof keeps each path as Cargo spelled it, which may hold `..`
    /// (a relative target directory, a `package.workspace` redirect). Each
    /// is watched where that spelling reaches, the one identity a change to
    /// it has ([`rawr_location::resolved`]).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[doc(hidden)]
    #[must_use]
    pub fn imported(
        imported: impl IntoIterator<Item = rawr_import_model::input::proof::Watch>,
    ) -> Self {
        use rawr_location::resolved;
        let mut paths = BTreeSet::new();
        let mut trees = BTreeSet::new();
        for input in imported {
            match input {
                rawr_import_model::input::proof::Watch::Exact(path) => {
                    paths.insert(resolved(&path))
                }
                rawr_import_model::input::proof::Watch::Tree(path) => trees.insert(resolved(&path)),
            };
        }
        Self::from_paths(paths, trees)
    }

    /// These inputs less what lies under `outputs`, the directories builds
    /// write ([`rawr_location::outputs_here`]): a change there is a
    /// build's own write, rawr's copies of the marked files among them,
    /// never a save. A tree that holds an output is watched as its entries
    /// beside the path down to it, so the watcher never covers the output.
    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    #[must_use]
    pub fn outside(self, outputs: &[PathBuf]) -> Self {
        let output = |path: &Path| outputs.iter().any(|output| path.starts_with(output));
        let mut paths = self
            .paths
            .into_vec()
            .into_iter()
            .filter(|path| !output(path))
            .collect::<BTreeSet<_>>();
        let mut trees = BTreeSet::new();
        let mut pending = self.trees.into_vec();
        while let Some(tree) = pending.pop() {
            if output(&tree) {
                continue;
            }
            if !outputs.iter().any(|output| output.starts_with(&tree)) {
                trees.insert(tree);
                continue;
            }
            // A tree that cannot be read is watched whole.
            let Ok(entries) = fs::read_dir(&tree) else {
                trees.insert(tree);
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    paths.insert(path);
                }
            }
        }
        let sources = self
            .sources
            .into_vec()
            .into_iter()
            .filter(|source| !output(source))
            .collect();
        Self {
            sources,
            unwatched: union(self.unwatched, &sorted(outputs)),
            ..Self::from_paths(paths, trees)
        }
    }

    /// These inputs with Cargo's registry and git `checkouts`
    /// ([`rawr_location::checkouts_here`]) left unwatched. Their
    /// sources never change while a program runs: a changed dependency is
    /// a new checkout, which a changed `Cargo.lock` names. The files under
    /// them stay inputs.
    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    #[must_use]
    pub fn with_checkouts(self, checkouts: &[PathBuf]) -> Self {
        Self {
            unwatched: union(self.unwatched, &sorted(checkouts)),
            ..self
        }
    }

    /// Extend Rawr inputs with [`Self::imported`] native inputs. Each parent
    /// derives its directory alone, so the union's directories are the union
    /// of both; a native identity takes the Rawr source role away.
    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    #[must_use]
    pub fn with_native(self, native: &Self) -> Self {
        let sources = self
            .sources
            .into_vec()
            .into_iter()
            .filter(|source| {
                native.paths.binary_search(source).is_err()
                    && !native.trees.iter().any(|tree| source.starts_with(tree))
            })
            .collect();
        Self {
            paths: union(self.paths, &native.paths),
            directories: union(self.directories, &native.directories),
            trees: union(self.trees, &native.trees),
            sources,
            unwatched: union(self.unwatched, &native.unwatched),
        }
    }

    /// Return all exact canonical input paths in stable order.
    #[must_use]
    pub const fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    /// Return exact graph source identities with no manifest or native role.
    /// Transported identities are metadata, never current admission authority.
    #[must_use]
    pub const fn source_paths(&self) -> &[PathBuf] {
        &self.sources
    }

    /// Return whether one exact identity has only a Rawr source role.
    #[must_use]
    pub fn is_source_only(&self, path: &Path) -> bool {
        self.sources
            .binary_search_by(|source| source.as_path().cmp(path))
            .is_ok()
    }

    /// Return the nearest existing canonical ancestor directories required by
    /// a watcher.
    #[must_use]
    pub const fn directories(&self) -> &[PathBuf] {
        &self.directories
    }

    /// Return recursively observed native source roots in stable order.
    #[must_use]
    pub const fn trees(&self) -> &[PathBuf] {
        &self.trees
    }

    /// Return the directories the OS watches nothing under, in stable order.
    #[must_use]
    pub const fn unwatched(&self) -> &[PathBuf] {
        &self.unwatched
    }

    /// Return whether this exact input set contains one canonical path.
    #[must_use]
    pub fn contains(&self, path: &Path) -> bool {
        self.paths
            .binary_search_by(|candidate| candidate.as_path().cmp(path))
            .is_ok()
            || self.trees.iter().any(|tree| path.starts_with(tree))
    }

    fn from_paths(paths: BTreeSet<PathBuf>, trees: BTreeSet<PathBuf>) -> Self {
        // Sibling files share one parent; canonicalize each parent once.
        let directories = paths
            .iter()
            .filter_map(|path| path.parent())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|parent| {
                parent.ancestors().find_map(|candidate| {
                    fs::canonicalize(candidate)
                        .ok()
                        .filter(|canonical| canonical == candidate && canonical.is_dir())
                })
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        Self {
            paths: paths.into_iter().collect(),
            directories,
            trees: trees.into_iter().collect(),
            sources: Box::default(),
            unwatched: Box::default(),
        }
    }
}

/// `paths` sorted and without duplicates.
#[cfg(feature = "rust-import")]
fn sorted(paths: &[PathBuf]) -> Box<[PathBuf]> {
    paths
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Merge two sorted, duplicate-free path lists.
#[cfg(feature = "rust-import")]
fn union(left: Box<[PathBuf]>, right: &[PathBuf]) -> Box<[PathBuf]> {
    let mut merged = Vec::with_capacity(left.len() + right.len());
    let mut right = right.iter().peekable();
    for path in left {
        while let Some(next) = right.next_if(|next| **next < path) {
            merged.push(next.clone());
        }
        right.next_if(|next| **next == path);
        merged.push(path);
    }
    merged.extend(right.cloned());
    merged.into_boxed_slice()
}

impl Snapshot {
    /// Capture the exact bytes already retained by one compiled source graph.
    #[must_use]
    pub fn from_graph(graph: &Graph) -> Self {
        // Native files first: a native root's whole text is kept over its
        // Rawr source, which holds only its `mod` declarations.
        let mut files = graph
            .packages
            .iter()
            .flat_map(|package| {
                package
                    .rust_modules
                    .iter()
                    .chain(&package.cargo)
                    .map(|(path, text)| {
                        if package.crate_modules.contains(path) {
                            File::named_by_digest(path, text)
                        } else {
                            File {
                                path: path.clone(),
                                contents: text.as_bytes().into(),
                                held: Held::Read,
                            }
                        }
                    })
                    // The check's refusals decide which crate items it binds
                    // (D1120.4), so a check of other refusals is another
                    // check: the store replays one only at the same text.
                    .chain(
                        package
                            .refused
                            .iter()
                            .map(|(path, text)| File::named_by_digest(path, text)),
                    )
                    // The records the check read decide what runs from
                    // source, and a later round may change the file.
                    .chain(package.records.iter().map(|(path, text)| File {
                        path: path.clone(),
                        contents: text.as_bytes().into(),
                        held: Held::Carried,
                    }))
            })
            .collect::<Vec<_>>();
        // A source's file as it is on disk, without the expansions of its
        // macro calls laid out after it, which no file holds.
        files.extend(graph.sources.iter().map(|source| File {
            path: source.path.clone(),
            contents: source.file_text().as_bytes().into(),
            held: Held::Read,
        }));
        // What rustc's kept expansions of the program's crate macro calls
        // were expanded against (#2156): a call's expansion is program code
        // no source holds, as one holds a derive's, but it is the call's
        // text, which a source holds, expanded against the basis.
        #[cfg(feature = "rust-import")]
        let basis = rawr_import_vocabulary::expand::kept::basis(graph.entry_package().root());
        #[cfg(feature = "rust-import")]
        let basis_path = basis.as_ref().map(|(path, _)| path.clone());
        #[cfg(feature = "rust-import")]
        files.extend(basis.map(|(path, contents)| File {
            path,
            contents: contents.into(),
            held: Held::Read,
        }));
        // The imported snapshot is keyed by path bytes, not path components:
        // `src/theme.rs` sorts after `src/theme/button.rs`.
        files.sort_by(|left, right| left.path.as_os_str().cmp(right.path.as_os_str()));
        // An inline `mod name { .. }` is a source of its own with its file's
        // path and only its braces' text. Its file comes first in source
        // order, and the stable sort keeps it first, so the file's whole text
        // is the one kept.
        files.dedup_by(|later, first| later.path == first.path);
        Self {
            inputs: Arc::new(Inputs::from_graph(graph)),
            files: files.into(),
            #[cfg(feature = "rust-import")]
            entry: graph.entry_source().path().to_path_buf(),
            #[cfg(feature = "rust-import")]
            features: graph.entry_package().features.clone(),
            #[cfg(feature = "rust-import")]
            source: None,
            #[cfg(feature = "rust-import")]
            basis: basis_path,
        }
    }

    /// [`Self::from_graph`], keeping `source` with the snapshot, so a load
    /// of the same program is found to be of it by comparing the two
    /// where they are ([`Self::is_of`]).
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub fn of(source: Arc<Graph>) -> Self {
        Self {
            source: Some(Arc::clone(&source)),
            ..Self::from_graph(&source)
        }
    }

    /// This snapshot without the source graph kept with it, for one that
    /// outlives the load: the graph holds every module's text again.
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub fn without_source(self) -> Self {
        Self {
            source: None,
            ..self
        }
    }

    /// The source graph kept with the snapshot ([`Self::of`]).
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub fn source(&self) -> Option<&Arc<Graph>> {
        self.source.as_ref()
    }

    /// Whether `graph`, a load of the program, is what this snapshot holds:
    /// it is of the source graph kept with the snapshot, and the
    /// expansions' basis is as the snapshot read it. `false` for a
    /// snapshot kept without its source graph.
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub fn is_of(&self, graph: &crate::Graph) -> bool {
        let Some(source) = &self.source else {
            return false;
        };
        if !source.is_of(graph) {
            return false;
        }
        match (
            rawr_import_vocabulary::expand::kept::basis(graph.entry_package().root()),
            &self.basis,
        ) {
            (None, None) => true,
            (Some((path, contents)), Some(held)) => {
                path == *held
                    && self
                        .files
                        .binary_search_by(|file| file.path.as_os_str().cmp(path.as_os_str()))
                        .is_ok_and(|at| *self.files[at].contents == *contents)
            }
            _ => false,
        }
    }

    /// This snapshot as its files are on disk now, when a save changed
    /// only the texts of files `editable` takes: what a save sends that
    /// loads no program (D1152.1). `None` when another file it reads
    /// changed, the records it carries among them, or one can't be read,
    /// so the save loads the program. So does an edit to what a load
    /// decides from a source's text alone: whether a file is marked, and
    /// `main`'s async entry (D513.4). A program whose crate root is native
    /// always loads, since what its native code sees of the marked modules
    /// is a load's (D501). A file it names by digest is the running
    /// build's, which a save never writes.
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub fn reread(&self, editable: impl Fn(&Path) -> bool) -> Option<Self> {
        let decided = |text: &str| {
            (
                rawr_resolve::project::marker::is_marked(text),
                crate::entry::attribute(text),
            )
        };
        let mut files = Vec::with_capacity(self.files.len());
        for file in self.files.iter() {
            if matches!(file.held, Held::Named { .. }) {
                files.push(file.clone());
                continue;
            }
            let contents = fs::read(&file.path).ok()?;
            if file.path == self.entry
                && !std::str::from_utf8(&contents)
                    .is_ok_and(rawr_resolve::project::marker::is_marked)
            {
                return None;
            }
            if *contents == *file.contents {
                files.push(file.clone());
            } else if file.held == Held::Read
                && editable(&file.path)
                && decided(std::str::from_utf8(&file.contents).ok()?)
                    == decided(std::str::from_utf8(&contents).ok()?)
            {
                files.push(File {
                    path: file.path.clone(),
                    contents: contents.into(),
                    held: Held::Read,
                });
            } else {
                return None;
            }
        }
        Some(Self {
            inputs: Arc::clone(&self.inputs),
            files: files.into(),
            entry: self.entry.clone(),
            features: self.features.clone(),
            // The files as they are now, which no load was taken of.
            source: None,
            basis: self.basis.clone(),
        })
    }

    /// Borrow the exact canonical identities covered by this snapshot.
    #[must_use]
    pub fn inputs(&self) -> &Inputs {
        &self.inputs
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn entry(&self) -> &Path {
        &self.entry
    }

    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    pub fn imported(
        &self,
        limits: &rawr_import_vocabulary::limits::Limits,
    ) -> Result<rawr_import_model::surface::Snapshot, rawr_import_model::surface::Error> {
        let mut builder = rawr_import_model::surface::Snapshot::builder(limits);
        builder.entry(
            self.entry
                .to_str()
                .ok_or(rawr_import_model::surface::Error::NonUtf8Path)?,
        )?;
        let cfg = self.features.lines().collect::<Vec<_>>();
        builder.features(cfg.iter().map(String::as_str))?;
        builder.named(
            self.named()
                .map(|named| named.ok_or(rawr_import_model::surface::Error::NonUtf8Path))
                .collect::<Result<Vec<_>, _>>()?,
        )?;
        builder.carried(
            self.carried()
                .map(|carried| carried.ok_or(rawr_import_model::surface::Error::NonUtf8Path))
                .collect::<Result<Vec<_>, _>>()?,
        )?;
        for file in self.files.iter().filter(|file| file.held == Held::Read) {
            builder.file(
                file.path
                    .to_str()
                    .ok_or(rawr_import_model::surface::Error::NonUtf8Path)?,
                &file.contents,
            )?;
        }
        builder.seal()
    }

    /// Encode the exact retained Rawr files for one generated runner handoff.
    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    pub fn imported_transport(
        &self,
        expected: rawr_import_model::surface::Snapshot,
        limits: &rawr_import_vocabulary::limits::Limits,
    ) -> Result<
        rawr_import_model::supervisor::snapshot::Bytes,
        rawr_import_model::supervisor::snapshot::Error,
    > {
        let mut capture = rawr_import_model::supervisor::snapshot::Bytes::capture(limits);
        capture.entry(
            self.entry
                .to_str()
                .ok_or(rawr_import_model::supervisor::snapshot::Error::Malformed)?,
        )?;
        let cfg = self.features.lines().collect::<Vec<_>>();
        capture.features(cfg.iter().map(String::as_str))?;
        capture.named(
            self.named()
                .map(|named| named.ok_or(rawr_import_model::supervisor::snapshot::Error::Malformed))
                .collect::<Result<Vec<_>, _>>()?,
        )?;
        capture.carried(
            self.carried()
                .map(|carried| {
                    carried.ok_or(rawr_import_model::supervisor::snapshot::Error::Malformed)
                })
                .collect::<Result<Vec<_>, _>>()?,
        )?;
        for file in self.files.iter().filter(|file| file.held == Held::Read) {
            capture.file(
                file.path
                    .to_str()
                    .ok_or(rawr_import_model::supervisor::snapshot::Error::Malformed)?,
                &file.contents,
            )?;
        }
        capture.bind(expected)
    }

    /// The files the snapshot names by digest, in path order, each `None`
    /// when its path isn't UTF-8.
    #[cfg(feature = "rust-import")]
    fn named(&self) -> impl Iterator<Item = Option<rawr_import_model::surface::Named<'_>>> {
        self.files.iter().filter_map(|file| {
            let (digest, length) = file.named()?;
            Some(
                file.path
                    .to_str()
                    .map(|path| rawr_import_model::surface::Named {
                        path,
                        length,
                        digest,
                    }),
            )
        })
    }

    /// The files the snapshot carries as inputs no save changes, with
    /// their contents, in path order, each `None` when its path isn't
    /// UTF-8.
    #[cfg(feature = "rust-import")]
    fn carried(&self) -> impl Iterator<Item = Option<(&str, &[u8])>> {
        self.files
            .iter()
            .filter(|file| file.held == Held::Carried)
            .map(|file| file.path.to_str().map(|path| (path, &*file.contents)))
    }

    /// The file `current`, the program as it is on disk now, holds
    /// otherwise than this snapshot: the first one edited, added or
    /// removed, or the entry when only it or the features moved. `None`
    /// when the two match exactly. A carried file is no save's
    /// ([`Self::carried_changed_in`]).
    #[cfg(feature = "rust-import")]
    pub(crate) fn changed_in(&self, current: &Self) -> Option<PathBuf> {
        if self.entry != current.entry || self.features != current.features {
            return Some(current.entry.clone());
        }
        let saved = |file: &&File| file.held != Held::Carried;
        let mut snapshotted = self.files.iter().filter(saved);
        let mut now = current.files.iter().filter(saved);
        loop {
            match (snapshotted.next(), now.next()) {
                (None, None) => return None,
                (Some(snapshotted), Some(now)) if snapshotted == now => {}
                (_, Some(file)) | (Some(file), None) => return Some(file.path.clone()),
            }
        }
    }

    /// Whether `current` carries other files than this snapshot does: a
    /// round grew the records of what runs from source since this
    /// snapshot was read, which a check of this snapshot doesn't read.
    #[cfg(feature = "rust-import")]
    pub(crate) fn carried_changed_in(&self, current: &Self) -> bool {
        let carried = |file: &&File| file.held == Held::Carried;
        self.files
            .iter()
            .filter(carried)
            .ne(current.files.iter().filter(carried))
    }

    /// Re-read every exact source and manifest and reject any content
    /// drift. A carried file is the snapshot's whatever it holds now, and
    /// a named one is read by its readers, who check it against its
    /// digest, so neither is read here.
    ///
    /// This authority-free check is also used by initial native bootstrap
    /// after its watcher has registered the compiled graph.
    pub fn revalidate(&self) -> Result<(), Error> {
        for file in self.files.iter().filter(|file| file.held == Held::Read) {
            let contents = fs::read(&file.path).map_err(|source| Error::Read {
                path: file.path.clone(),
                source,
            })?;
            if contents.as_slice() != file.contents.as_ref() {
                return Err(Error::Changed {
                    path: file.path.clone(),
                });
            }
        }
        Ok(())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, source } => write!(
                formatter,
                "cannot revalidate reload input `{}`: {source}",
                path.display()
            ),
            Self::Changed { path } => write!(
                formatter,
                "reload input `{}` changed after compilation",
                path.display()
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read { source, .. } => Some(source),
            Self::Changed { .. } => None,
        }
    }
}

impl Package {
    /// Return the stable manifest-declared package name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Return the canonical package root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Return the canonical package root source path.
    #[must_use]
    pub fn source(&self) -> &Path {
        &self.source
    }
}

impl Source {
    /// Return the canonical Rawr source path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Return the stable package containing this source.
    #[must_use]
    pub fn package(&self) -> &str {
        &self.package
    }

    /// Return the lexical module path from the package root.
    #[must_use]
    pub const fn modules(&self) -> &[ImmutableString] {
        &self.modules
    }

    /// Return the exact source text compiled into this generation.
    #[must_use]
    pub fn text(&self) -> &str {
        self.evidence.text()
    }

    /// The file's own text, without the expansions laid out after it.
    #[must_use]
    pub fn file_text(&self) -> &str {
        &self.evidence.text()[..self.file]
    }

    /// Return the exact diagnostic source evidence compiled into this generation.
    #[must_use]
    pub const fn diagnostic(&self) -> &diagnostic::Source {
        &self.evidence
    }
}

#[cfg(all(test, feature = "rust-import", unix))]
mod tests {
    use super::{File, Held, Inputs, Snapshot};
    use std::ffi::OsString;
    use std::fs;
    use std::os::unix::ffi::OsStringExt as _;
    use std::path::PathBuf;
    use std::sync::Arc;

    #[test]
    fn graph_source_roles_exclude_manifests_and_native_overlaps() {
        use rawr_import_model::input::proof::Watch;
        let root = std::env::temp_dir().join(format!(
            "rawr-source-roles-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"roles\"\n").unwrap();
        fs::write(root.join("src/main.rs"), "// rawr\npub fn main() {}\n").unwrap();
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
        let graph =
            crate::Graph::load(&rawr_runtime::Engine::new(), &target, &mut answers).unwrap();
        let graph = super::Graph::from_package(&graph);
        let inputs = Inputs::from_graph(&graph);
        let source = graph.entry_source().path();
        let manifest = graph.entry_package().root().join("Cargo.toml");
        assert!(inputs.contains(&manifest));
        assert_eq!(inputs.source_paths(), &[source.to_path_buf()]);
        assert!(!inputs.is_source_only(&manifest));
        let exact = inputs
            .clone()
            .with_imported([Watch::Exact(source.to_path_buf())]);
        assert!(exact.contains(source));
        assert!(!exact.is_source_only(source));
        assert!(!exact.with_imported([]).is_source_only(source));
        let tree = inputs.with_imported([Watch::Tree(source.parent().unwrap().to_path_buf())]);
        assert!(tree.contains(source));
        assert!(!tree.is_source_only(source));
    }

    /// #959: a crate in a git worktree inside another workspace, and an
    /// ordinary crate, each with a relative and an absolute target directory.
    /// Cargo spells the shared harness and the ancestor manifests through
    /// `..`; the watcher gets the paths they reach and its encoder takes them.
    #[test]
    fn spelled_native_inputs_encode_where_they_reach_from_every_crate_location() {
        use rawr_import_model::input::proof::Watch;
        use std::path::Path;
        let root = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "rawr-source-spelled-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let write = |path: PathBuf, text: &str| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let workspace = "[workspace]\nmembers = [\"member\"]\n";
        write(root.join("outer/Cargo.toml"), workspace);
        write(
            root.join("outer/.claude/worktrees/wt/Cargo.toml"),
            workspace,
        );
        let layouts = [
            root.join("outer/.claude/worktrees/wt/target/scratch/iced-examples/app"),
            root.join("examples/app"),
        ];
        for project in layouts {
            write(
                project.join("Cargo.toml"),
                "[package]\nname = \"app\"\n[workspace]\n",
            );
            write(project.join("src/main.rs"), "// rawr\npub fn main() {}\n");
            let mut answers = rawr_resolve::project::cargo::Answers::new();
            let target = rawr_resolve::project::Target::discover(&project, &mut answers).unwrap();
            let graph =
                crate::Graph::load(&rawr_runtime::Engine::new(), &target, &mut answers).unwrap();
            let graph = super::Graph::from_package(&graph);
            let source = graph.entry_source().path().to_path_buf();
            let shared = project.parent().unwrap().join("_target/rawr/shared");
            let observed = |target: &Path| {
                let mut watches = vec![
                    Watch::Exact(target.join("rawr/shared/Cargo.toml")),
                    Watch::Exact(target.join("rawr/shared/Cargo.lock")),
                    Watch::Tree(target.join("rawr/runner")),
                ];
                // The workspace scan's ancestor manifests, as spelled.
                watches.extend(
                    project
                        .ancestors()
                        .skip(1)
                        .map(|directory| Watch::Exact(directory.join("./Cargo.toml"))),
                );
                Inputs::from_graph(&graph).with_imported(watches)
            };
            let relative = observed(&project.join("../_target"));
            let absolute = observed(&project.parent().unwrap().join("_target"));
            assert_eq!(relative, absolute, "{}", project.display());
            let decoded = super::observation::decode(&relative.encode_observation().unwrap())
                .unwrap()
                .into_inputs();
            assert_eq!(decoded, relative);
            assert!(relative.contains(&shared.join("Cargo.toml")));
            assert!(relative.contains(&shared.parent().unwrap().join("runner/build.rs")));
            assert!(project
                .ancestors()
                .skip(1)
                .all(|directory| relative.contains(&directory.join("Cargo.toml"))));
            assert_eq!(relative.source_paths(), &[source]);
        }
    }

    #[test]
    fn native_inputs_derived_once_merge_as_one_derivation_of_the_union() {
        use rawr_import_model::input::proof::Watch;
        use std::collections::BTreeSet;
        let root = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("rawr-source-native-{}", std::process::id()));
        fs::create_dir_all(root.join("src/nested")).unwrap();
        fs::create_dir_all(root.join("crate/src")).unwrap();
        let rawr = [
            root.join("src/main.rs"),
            root.join("src/nested/a.rs"),
            root.join("Cargo.toml"),
        ];
        let native = [
            Watch::Exact(root.join("crate/src/lib.rs")),
            Watch::Exact(root.join("crate/Cargo.toml")),
            Watch::Exact(root.join("src/main.rs")),
            Watch::Exact(root.join("absent/build.rs")),
            Watch::Tree(root.join("src/nested")),
        ];
        let mut own = Inputs::from_paths(rawr.iter().cloned().collect(), BTreeSet::new());
        own.sources = rawr[..2].to_vec().into_boxed_slice();
        let merged = own.with_native(&Inputs::imported(native.clone()));
        let paths = rawr
            .iter()
            .cloned()
            .chain(native.iter().filter_map(|watch| match watch {
                Watch::Exact(path) => Some(path.clone()),
                Watch::Tree(_) => None,
            }))
            .collect();
        let whole = Inputs::from_paths(paths, [root.join("src/nested")].into());
        assert_eq!(merged.paths(), whole.paths());
        assert_eq!(merged.directories(), whole.directories());
        assert_eq!(merged.trees(), whole.trees());
        assert!(merged.source_paths().is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn imported_snapshot_accepts_a_module_file_beside_its_directory() {
        let root = std::env::temp_dir().join(format!(
            "rawr-nested-modules-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(root.join("src/theme")).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"nested\"\n").unwrap();
        fs::write(
            root.join("src/main.rs"),
            "// rawr\nmod theme;\npub fn main() {}\n",
        )
        .unwrap();
        fs::write(root.join("src/theme.rs"), "// rawr\npub mod button;\n").unwrap();
        fs::write(
            root.join("src/theme/button.rs"),
            "// rawr\npub fn edge() -> i64 { 1 }\n",
        )
        .unwrap();
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
        let graph =
            crate::Graph::load(&rawr_runtime::Engine::new(), &target, &mut answers).unwrap();
        let snapshot = Snapshot::from_graph(&super::Graph::from_package(&graph));
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        snapshot.imported(&limits).unwrap();
    }

    #[test]
    fn imported_snapshot_keeps_one_whole_file_for_an_inline_module() {
        let root = std::env::temp_dir().join(format!(
            "rawr-inline-module-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"inline\"\n").unwrap();
        let main = "// rawr\nmod toast {\n    pub fn edge() -> i64 { 1 }\n}\npub fn main() {}\n";
        fs::write(root.join("src/main.rs"), main).unwrap();
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
        let graph =
            crate::Graph::load(&rawr_runtime::Engine::new(), &target, &mut answers).unwrap();
        let snapshot = Snapshot::from_graph(&super::Graph::from_package(&graph));
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        snapshot.imported(&limits).unwrap();
        let mains = snapshot
            .files
            .iter()
            .filter(|file| file.path.ends_with("src/main.rs"))
            .collect::<Vec<_>>();
        assert_eq!(mains.len(), 1);
        assert_eq!(mains[0].contents.as_ref(), main.as_bytes());
        snapshot.revalidate().unwrap();
    }

    /// The prepared items a configuration's check refused decide what a
    /// check binds (D1120.4), so a snapshot of other refusals is another
    /// snapshot: the store never replays a check made without them.
    #[test]
    fn a_snapshot_names_the_refusals_its_check_reads() {
        let root = std::env::temp_dir().join(format!(
            "rawr-refused-snapshot-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"refused\"\n").unwrap();
        fs::write(root.join("src/main.rs"), "// rawr\npub fn main() {}\n").unwrap();
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
        let graph =
            crate::Graph::load(&rawr_runtime::Engine::new(), &target, &mut answers).unwrap();
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let mut source = super::Graph::from_package(&graph);
        let without = Snapshot::from_graph(&source).imported(&limits).unwrap();
        let refusals = fs::canonicalize(&root).unwrap().join("set.refused");
        let mut digests = Vec::new();
        for text in [
            "neon\tfloat32x4_t\n",
            "neon\tfloat32x4_t\nneon\tvaddq_f32\n",
        ] {
            fs::write(&refusals, text).unwrap();
            source.packages[0].refused = Some((refusals.clone(), text.to_owned()));
            let snapshot = Snapshot::from_graph(&source);
            snapshot.revalidate().unwrap();
            digests.push(snapshot.imported(&limits).unwrap());
        }
        assert_ne!(without, digests[0]);
        assert_ne!(digests[0], digests[1]);
    }

    /// A snapshot names by digest each crate module file the program
    /// mounts, found in the package's set of them, and carries the text of
    /// every other native module.
    #[test]
    fn a_snapshot_names_the_crate_modules_in_its_set_and_reads_the_rest() {
        let root = std::env::temp_dir().join(format!(
            "rawr-crate-modules-snapshot-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"mounted\"\n").unwrap();
        fs::write(root.join("src/main.rs"), "// rawr\npub fn main() {}\n").unwrap();
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
        let graph =
            crate::Graph::load(&rawr_runtime::Engine::new(), &target, &mut answers).unwrap();
        let mut source = super::Graph::from_package(&graph);
        let crates = (0..3)
            .map(|index| PathBuf::from(format!("/crate/src/m{index}.rs")))
            .collect::<Vec<_>>();
        let native = PathBuf::from("/crate/src/native.rs");
        let package = &mut source.packages[0];
        package.rust_modules = crates
            .iter()
            .chain([&native])
            .map(|path| (path.clone(), format!("// {}\n", path.display())))
            .collect();
        package.crate_modules = crates.iter().cloned().collect();
        let snapshot = Snapshot::from_graph(&source);
        for path in &crates {
            let file = snapshot
                .files
                .iter()
                .find(|file| file.path == *path)
                .unwrap();
            assert!(file.named().is_some(), "{}", path.display());
        }
        let file = snapshot
            .files
            .iter()
            .find(|file| file.path == native)
            .unwrap();
        assert_eq!(file.held, Held::Read);
    }

    /// A snapshot that keeps its source graph is of a later load of the
    /// same program, compared in place, and of no load after a source or
    /// the expansions' basis changed; one kept without it is of none.
    #[test]
    fn a_snapshot_is_of_a_load_of_the_program_it_kept_the_graph_of() {
        let root = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "rawr-snapshot-is-of-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
        fs::create_dir_all(root.join("src")).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"same\"\n").unwrap();
        let main = root.join("src/main.rs");
        let text = "// rawr\nmod child;\npub fn main() {}\n";
        fs::write(&main, text).unwrap();
        fs::write(
            root.join("src/child.rs"),
            "// rawr\npub fn one() -> i64 { 1 }\n",
        )
        .unwrap();
        let load = || {
            let mut answers = rawr_resolve::project::cargo::Answers::new();
            let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
            crate::Graph::load(&rawr_runtime::Engine::new(), &target, &mut answers).unwrap()
        };
        let snapshot = Snapshot::of(Arc::new(super::Graph::from_package(&load())));
        assert!(snapshot.is_of(&load()));
        assert!(!snapshot.clone().without_source().is_of(&load()));

        fs::write(&main, "// rawr\nmod child;\npub fn main() { }\n").unwrap();
        assert!(!snapshot.is_of(&load()));
        fs::write(&main, text).unwrap();
        assert!(snapshot.is_of(&load()));

        assert!(rawr_import_vocabulary::expand::kept::basis(&root).is_none());
        let directory = rawr_import_vocabulary::expand::directory(&root);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("basis.identity"), "another build").unwrap();
        assert!(rawr_import_vocabulary::expand::kept::basis(&root).is_some());
        assert!(!snapshot.is_of(&load()));
    }

    /// A crate module file the snapshot names is held by its digest and
    /// length alone, and a revalidation never reads it again: its readers
    /// read it and check the digest. The program's own file is still read.
    #[test]
    fn a_named_file_is_held_by_its_digest_and_never_read_again() {
        let root = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "rawr-named-by-digest-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
        fs::create_dir_all(root.join("src")).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"digest\"\n").unwrap();
        fs::write(root.join("src/main.rs"), "// rawr\npub fn main() {}\n").unwrap();
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
        let graph =
            crate::Graph::load(&rawr_runtime::Engine::new(), &target, &mut answers).unwrap();
        let mut source = super::Graph::from_package(&graph);
        let module = root.join("crate.rs");
        let text = "pub fn mounted() {}\n";
        fs::write(&module, text).unwrap();
        source.packages[0].rust_modules = Box::from([(module.clone(), text.to_owned())]);
        source.packages[0].crate_modules = [module.clone()].into();
        let snapshot = Snapshot::from_graph(&source);
        let file = snapshot
            .files
            .iter()
            .find(|file| file.path == module)
            .unwrap();
        assert!(file.contents.is_empty());
        let (digest, length) = file.named().unwrap();
        use sha2::Digest as _;
        assert_eq!(*digest, <[u8; 32]>::from(sha2::Sha256::digest(text)));
        assert_eq!(length, text.len());
        fs::remove_file(&module).unwrap();
        snapshot.revalidate().unwrap();
        fs::write(root.join("src/main.rs"), "// rawr\npub fn main() { }\n").unwrap();
        assert!(snapshot.revalidate().is_err());
    }

    /// A save that changes a source's text alone is the last snapshot with
    /// that text, read with no load of the program; a save to the manifest
    /// is not (D1152.1).
    #[test]
    fn a_reread_takes_a_source_edit_and_leaves_a_manifest_edit_to_a_load() {
        let root = std::env::temp_dir().join(format!(
            "rawr-reread-snapshot-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"reread\"\n").unwrap();
        fs::write(root.join("src/main.rs"), "// rawr\npub fn main() {}\n").unwrap();
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
        let graph =
            crate::Graph::load(&rawr_runtime::Engine::new(), &target, &mut answers).unwrap();
        let source = super::Graph::from_package(&graph);
        let snapshot = Snapshot::from_graph(&source);
        let main = fs::canonicalize(root.join("src/main.rs")).unwrap();
        let editable = |path: &std::path::Path| path == main;

        let unchanged = snapshot.reread(editable).unwrap();
        assert_eq!(unchanged.files, snapshot.files);

        let edited = "// rawr\npub fn main() { let _ = 1; }\n";
        fs::write(&main, edited).unwrap();
        let reread = snapshot.reread(editable).unwrap();
        reread.revalidate().unwrap();
        let file = reread.files.iter().find(|file| file.path == main).unwrap();
        assert_eq!(&*file.contents, edited.as_bytes());

        fs::write(root.join("Cargo.toml"), "[package]\nname = \"reread\"\n\n").unwrap();
        assert!(snapshot.reread(editable).is_none());
    }

    #[test]
    fn imported_snapshot_rejects_non_utf8_entry_and_file_paths() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let invalid = PathBuf::from(OsString::from_vec(vec![b'/', 0xff]));
        let snapshot = |entry, files: Box<[File]>| Snapshot {
            inputs: Arc::new(Inputs {
                paths: Box::default(),
                directories: Box::default(),
                trees: Box::default(),
                sources: Box::default(),
                unwatched: Box::default(),
            }),
            files: files.into(),
            entry,
            features: rawr_runtime::features::Enabled::default(),
            source: None,
            basis: None,
        };

        assert!(matches!(
            snapshot(invalid.clone(), Box::default()).imported(&limits),
            Err(rawr_import_model::surface::Error::NonUtf8Path)
        ));
        assert!(matches!(
            snapshot(
                "/entry.rs".into(),
                Box::from([File {
                    path: invalid,
                    contents: Box::default(),
                    held: Held::Read,
                }]),
            )
            .imported(&limits),
            Err(rawr_import_model::surface::Error::NonUtf8Path)
        ));
    }

    #[test]
    fn missing_imported_path_uses_its_nearest_existing_transport_directory() {
        let root = std::env::temp_dir().join(format!(
            "rawr-imported-watch-root-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).expect("watch root can be created");
        let root = fs::canonicalize(root).expect("watch root canonicalizes");
        let missing = root.join("absent/config.toml");
        let inputs = Inputs {
            paths: Box::default(),
            directories: Box::default(),
            trees: Box::default(),
            sources: Box::default(),
            unwatched: Box::default(),
        }
        .with_imported([rawr_import_model::input::proof::Watch::Exact(
            missing.clone(),
        )]);

        assert_eq!(inputs.paths(), &[missing]);
        assert_eq!(inputs.directories(), std::slice::from_ref(&root));
        assert!(!root.join("absent").exists());
        fs::remove_dir(root).expect("watch root can be removed");
    }
}
