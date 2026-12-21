//! Each crate's cell of the prepared walk's rows (D1129.1–2): what each
//! node of the crate writes, resolved where it is, kept under rawr's home
//! by the crate's Merkle key (D1126.2), so a configuration that shares the
//! crate reads its rows, never its text. A cell is immutable per key and
//! only grows, by the rows of the nodes a walk reads first: each row is a
//! function of the key alone.
//!
//! A row names nodes by canonical identity: the package's id and the
//! node's place in its package's index, which the package's key fixes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{ByName, Flags, Level, Node, Row};
use crate::crate_source::index::scope::{Crates, ImplId, ItemId, ModuleId};
use crate::crate_source::index::store;
use crate::crate_source::located;

/// The format of a cell, which each key covers.
/// Format 2 keeps each row's imports (`Row::imports`). Format 3 keys a cell
/// by the project's rustflags and profile flags (D1153.7). Format 4 keys
/// it by the target Cargo builds for, never the host, and by its package's
/// own profile flags, as its package overrides set them. Format 5 holds,
/// in a cell of calls, each touch of a type's structure (D1157.1). Format 8
/// holds the touches and literal calls of a concrete body no other crate reaches,
/// which runs from its source (D1197.2, #2810). Format 9 holds each field
/// a struct literal's `..base` reads, and 10 each call of a trait's
/// member at a concrete type (`trait`). Format 11 holds each call of a
/// concrete type's own member that takes no generic argument
/// (`inherent`), a concrete body's too. Format 12 holds each coercion of a
/// pointer to a type to a crate trait's object (`unsize`), and 13 one of a
/// std type or a primitive, as of a `String`.
pub(crate) const FORMAT: u32 = 13;

/// The name a cell's file of the package at `package` in `graph` starts
/// with: its package's name, in the characters a file name keeps.
pub(crate) fn name(graph: &located::Graph, package: usize) -> String {
    graph
        .package(package)
        .name
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
        .collect()
}

/// The cells of a walk's crates, each read once and written back when it
/// grew.
pub(crate) struct Cells {
    store: PathBuf,
    /// The packages whose bodies the program's runner links (D1126.2's
    /// linked status).
    linked: BTreeSet<usize>,
    /// The toolchain rustc names: its commit, target, flags and cfg.
    toolchain: std::sync::Arc<super::super::prepared::Toolchain>,
    keys: BTreeMap<usize, String>,
    cells: BTreeMap<usize, Cell>,
    grown: BTreeSet<usize>,
}

/// One crate's rows, by node.
#[derive(Default, Serialize, Deserialize)]
struct Cell {
    rows: BTreeMap<Local, Stored>,
}

/// A node by its place in its package.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
enum Local {
    Item(usize, usize),
    Impl(usize, usize),
    Header(usize, usize),
    Member(usize, usize, usize),
    Provided(usize, usize, usize),
}

/// A node by its canonical identity.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Target {
    package: String,
    node: Local,
}

/// A row as its cell keeps it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Stored {
    level: Level,
    edges: Vec<Target>,
    wants: Vec<(Target, String)>,
    calls: Vec<(String, ByName)>,
    flags: Flags,
    /// Each import by its module's package id and place, and its name.
    imports: Vec<(String, usize, String)>,
}

impl Cells {
    /// The cells of the walks whose linked packages are `linked`, kept in
    /// `store`, with the toolchain rustc names from `directory`.
    pub(crate) fn new(linked: BTreeSet<usize>, directory: &Path, store: PathBuf) -> Self {
        Self {
            store,
            linked,
            toolchain: super::super::prepared::toolchain(directory),
            keys: BTreeMap::new(),
            cells: BTreeMap::new(),
            grown: BTreeSet::new(),
        }
    }

    /// The row the cell of `node`'s crate keeps for it. The program's
    /// own nodes have none (D1129.2).
    pub(super) fn row(&mut self, crates: &Crates, node: Node) -> Option<Row> {
        let package = Super::package_of(node);
        if crates.is_program(package) {
            return None;
        }
        let stored = self.cell(crates, package).rows.get(&local(node))?.clone();
        let mut row = Row {
            level: stored.level,
            calls: stored.calls,
            flags: stored.flags,
            ..Row::default()
        };
        for target in &stored.edges {
            row.edges.push(resolved(crates, target)?);
        }
        for (target, member) in &stored.wants {
            let Node::Item(item) = resolved(crates, target)? else {
                return None;
            };
            row.wants.push((item, member.clone()));
        }
        for (package, module, name) in &stored.imports {
            let package = crates.graph().index_of(package)?;
            row.imports.push((
                ModuleId {
                    package,
                    module: *module,
                },
                name.clone(),
            ));
        }
        Some(row)
    }

    /// Keeps `row`, `node`'s, in its crate's cell.
    pub(super) fn keep(&mut self, crates: &Crates, node: Node, row: &Row) {
        let package = Super::package_of(node);
        if crates.is_program(package) {
            return;
        }
        let target = |node: Node| Target {
            package: crates.graph().package(Super::package_of(node)).id.clone(),
            node: local(node),
        };
        let stored = Stored {
            level: row.level,
            edges: row.edges.iter().map(|node| target(*node)).collect(),
            wants: row
                .wants
                .iter()
                .map(|(item, member)| (target(Node::Item(*item)), member.clone()))
                .collect(),
            calls: row.calls.clone(),
            flags: row.flags,
            imports: row
                .imports
                .iter()
                .map(|(module, name)| {
                    let package = crates.graph().package(module.package).id.clone();
                    (package, module.module, name.clone())
                })
                .collect(),
        };
        self.cell(crates, package).rows.insert(local(node), stored);
        self.grown.insert(package);
    }

    /// Writes back each cell that grew.
    pub(super) fn write(&mut self, crates: &Crates) {
        for package in std::mem::take(&mut self.grown) {
            let file = self.file(crates, package);
            if let Some(cell) = self.cells.get(&package)
                && let Ok(bytes) =
                    rawr_import_vocabulary::written::whole(|| rmp_serde::to_vec(cell))
            {
                store::keep(&file, &bytes);
            }
        }
    }

    fn cell(&mut self, crates: &Crates, package: usize) -> &mut Cell {
        if !self.cells.contains_key(&package) {
            let file = self.file(crates, package);
            let cell = std::fs::read(&file)
                .ok()
                .and_then(|bytes| rmp_serde::from_slice::<Cell>(&bytes).ok())
                .unwrap_or_default();
            self.cells.insert(package, cell);
        }
        self.cells.entry(package).or_default()
    }

    fn file(&mut self, crates: &Crates, package: usize) -> PathBuf {
        self.named(crates, package, &self.store.clone(), "edges")
    }

    /// The file under `store` that keeps what the package at `package`
    /// gives by the same Merkle key as its cell: its calls' rows
    /// (D1132.2), whose extension is `extension`.
    pub(crate) fn named(
        &mut self,
        crates: &Crates,
        package: usize,
        store: &Path,
        extension: &str,
    ) -> PathBuf {
        let key = self.key(crates.graph(), package, &mut BTreeSet::new());
        let name = name(crates.graph(), package);
        store.join(format!("{name}-{key}.{extension}"))
    }

    /// The wheel id of the package at `package` in `graph` (D1153.10): its
    /// Merkle key, the one its cell is kept by.
    pub(crate) fn wheel(&mut self, graph: &located::Graph, package: usize) -> String {
        self.key(graph, package, &mut BTreeSet::new())
    }

    /// The Merkle key of the package at `package` (D1126.2): its id, or
    /// its files' text for a path package, the features Cargo resolved for
    /// it, the toolchain and the profile flags it compiles with, rawr's
    /// formats, whether it is linked, and each dependency's alias and key.
    /// A dependency already on the way, as a dev-dependency's cycle, is
    /// named by its id alone.
    fn key(
        &mut self,
        graph: &located::Graph,
        package: usize,
        visiting: &mut BTreeSet<usize>,
    ) -> String {
        use sha2::Digest as _;
        if let Some(key) = self.keys.get(&package) {
            return key.clone();
        }
        visiting.insert(package);
        let entry = graph.package(package);
        let mut digest = sha2::Sha256::new();
        digest.update(FORMAT.to_le_bytes());
        digest.update(store::FORMAT.to_le_bytes());
        digest.update(self.toolchain.text().as_bytes());
        for flag in self.toolchain.profile_of(entry) {
            digest.update(flag.as_bytes());
            digest.update([4]);
        }
        digest.update(entry.id.as_bytes());
        digest.update([u8::from(self.linked.contains(&package))]);
        if entry.source.is_none() {
            super::super::prepared::sources(&entry.directory.join("src"), &mut digest);
        }
        for feature in graph.features_of(package) {
            digest.update(feature.as_bytes());
            digest.update([1]);
        }
        let dependencies = graph
            .dependencies_of(package)
            .map(|(alias, index)| (alias.to_owned(), index))
            .collect::<Vec<_>>();
        for (alias, dependency) in dependencies {
            digest.update(alias.as_bytes());
            digest.update([2]);
            let key = if visiting.contains(&dependency) {
                graph.package(dependency).id.clone()
            } else {
                self.key(graph, dependency, visiting)
            };
            digest.update(key.as_bytes());
            digest.update([3]);
        }
        visiting.remove(&package);
        let key = digest.finalize()[..16]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        self.keys.insert(package, key.clone());
        key
    }
}

type Super<'c> = super::Walk<'c>;

/// `node` by its place in its package.
fn local(node: Node) -> Local {
    match node {
        Node::Item(item) => Local::Item(item.module.module, item.item),
        Node::Impl(impl_) => Local::Impl(impl_.module.module, impl_.impl_),
        Node::Header(impl_) => Local::Header(impl_.module.module, impl_.impl_),
        Node::Member(impl_, index) => Local::Member(impl_.module.module, impl_.impl_, index),
        Node::Provided(item, index) => Local::Provided(item.module.module, item.item, index),
    }
}

/// The node `target` names in `crates`' graph, when its package is there.
fn resolved(crates: &Crates, target: &Target) -> Option<Node> {
    let package = crates.graph().index_of(&target.package)?;
    let module = |module: usize| ModuleId { package, module };
    let item = |at: usize, item: usize| ItemId {
        module: module(at),
        item,
    };
    let impl_ = |at: usize, impl_: usize| ImplId {
        module: module(at),
        impl_,
    };
    Some(match target.node {
        Local::Item(at, index) => Node::Item(item(at, index)),
        Local::Impl(at, index) => Node::Impl(impl_(at, index)),
        Local::Header(at, index) => Node::Header(impl_(at, index)),
        Local::Member(at, index, member) => Node::Member(impl_(at, index), member),
        Local::Provided(at, index, member) => Node::Provided(item(at, index), member),
    })
}
