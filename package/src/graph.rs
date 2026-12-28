//! Canonical static source/package graph construction.

#[cfg(feature = "rust-import")]
mod item_macro;
#[cfg(feature = "rust-import")]
pub(crate) mod kept;
mod listed;
pub(crate) mod made;
pub(crate) mod roots;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::{error, manifest, source, Error};
use rawr_resolve::project;
use rawr_runtime::item;
use rawr_runtime::{diagnostic, parse, Engine, ImmutableString, Position, Span};

type Parts = (
    Box<[Package]>,
    Box<[source::Source]>,
    Box<[Unit]>,
    Id,
    source::Id,
);

/// An opaque package identity local to one source graph.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Id(usize);

/// One canonical package inside a static graph: the crate being run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Package {
    id: Id,
    name: ImmutableString,
    root: PathBuf,
    source: source::Id,
    rust_modules: Vec<RustModule>,
    /// The crate root, when it is native Rust that declares marked modules.
    native_root: Option<NativeRoot>,
    /// The package's native binary, when the program runs from its library.
    bin: Option<Bin>,
    /// A marked root's `#[X::main]` above its `async fn main`, as written:
    /// the shadow crate's native entry carries it (D513.4).
    entry: Option<Box<str>>,
    cargo: Option<manifest::cargo::Cargo>,
    pub(crate) rust: Option<manifest::rust::Config>,
    /// The profile's panic strategy, as Cargo builds the target.
    panic: project::cargo::Panic,
    /// The features Cargo enables for the target: its `cfg(feature)`s.
    features: rawr_runtime::features::Enabled,
    /// The crate is the package's library, not a binary.
    library: bool,
    /// The package's target the crate is, as Cargo lists it.
    target: Option<project::cargo::Target>,
    /// The entry package's workspace, as Cargo described it while the
    /// graph loaded: what the lowering's `env!("CARGO_CRATE_NAME")` and
    /// `module_path!()` read the entry target's names from.
    workspace: Option<std::sync::Arc<project::cargo::Workspace>>,
    /// The crate root has a frontmatter block: a cargo script.
    script: bool,
    /// The `use` declarations of marked modules that native modules'
    /// paths go through, as `crate::wgpu` goes through the marked root's
    /// `use iced::wgpu;` (#1932): the app crate declares them where the
    /// marked modules stand.
    re_exports: Vec<ReExport>,
    /// The crate root is marked and a native module's path lands in
    /// marked code: the shadow crate stands trampolines for the marked
    /// modules, the root among them, as a native root's does (D510).
    marked_uses: bool,
    /// What native modules below each marked module name of its private
    /// items, which Rust lets a child module see of its ancestors': the
    /// shadow crate stands those items too.
    below: super::island::Below,
    /// The files of crate modules whose generic items the package holds
    /// (`crate_source`), each with its whole text: native inputs, whose
    /// sources hold only those items.
    crate_sources: Vec<(PathBuf, String)>,
    /// Each program module of a crate module's generic items, with the
    /// program's path to the root module of the crate that defines it and
    /// the module's path from that root, which its `crate::` and
    /// `super::` go through.
    crate_source_roots: roots::Roots,
    /// The program's paths to the generic items its linked crates' generic
    /// bodies reach (`crate_source::Prepared::paths`), which the crates'
    /// API is resolved for from the first start (D1120.5).
    crate_source_demand: Vec<Box<str>>,
    /// Each linked crate whose cell of calls was missing at load: its
    /// manifest directory and the cell's file (D1132.2).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    crate_source_called: Vec<(PathBuf, PathBuf)>,
    /// Each callee of an included from-source item that stays native
    /// (`crate_source::Inclusions::natives`, D1137.2).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    crate_source_natives: Vec<super::crate_source::Native>,
    /// The seed of each from-source item no seed included, by its
    /// module's program path and its name
    /// (`crate_source::Inclusions::unincluded`, D1137.2).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    crate_source_unincluded: BTreeMap<(Box<[ImmutableString]>, String), String>,
    /// The names a seed includes of each crate module run from source, by
    /// the program's path to it: a failure to resolve at any other of its
    /// items is that item's own, which the module's next text leaves out
    /// (`crate_source::failed_in`, D1152.4).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    crate_source_reached: BTreeMap<Box<[ImmutableString]>, std::collections::BTreeSet<String>>,
    /// The records of what runs from source the load read, each seed with
    /// its module (`crate_source::seeds_in`, D1140), with the program
    /// items and Rawr directory they were read for.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    crate_source_seeds: Option<CrateSourceSeeds>,
    /// The file of the records of what runs from source, by its canonical
    /// path, with the text the check read, which a runner reads instead
    /// (D1140).
    crate_source_records: Option<(PathBuf, String)>,
    /// The file that keeps the configuration's refused prepared items
    /// (`crate_source::Prepared::refusals`, D1120.4).
    crate_source_refusals: Option<PathBuf>,
    /// That file and the text the prepared set was made without
    /// (`crate_source::Prepared::refused_text`), which the program's
    /// snapshot names by digest.
    crate_source_refused: Option<(PathBuf, String)>,
    /// Each other path the program names a prepared module by, with the
    /// path its items are bound at (`crate_source::Prepared::spellings`).
    crate_source_spellings: Vec<(Box<str>, Box<str>)>,
    /// The same, by the other path: the first of each, as a lookup reads
    /// it (#2698).
    crate_source_respellings: BTreeMap<Box<str>, Box<str>>,
    /// Each program path to a crate item through another module's
    /// re-export, with the path it is bound at in the module that declares
    /// it (`crate_source::Prepared::routes`).
    crate_source_routes: BTreeMap<Box<str>, Box<str>>,
    /// Each recorded call of a trait impl's body the program's adapters
    /// hold at each instance of the trait the start holds
    /// (`crate_source::Prepared::held_calls`, D1157.2, D1159.1).
    crate_source_held_calls: Vec<HeldCall>,
    /// Each type a crate's body coerces a borrow of to a crate trait's
    /// object, by its path, with the trait's
    /// (`crate_source::Prepared::objected`, D1157.2).
    crate_source_objected: Vec<(Box<str>, Box<str>)>,
    /// Each crate type this compile runs from source in place of the
    /// native type the build holds, by that native type's identity, with
    /// the program's path to the from-source item
    /// (`crate_source::interpreted::Sourced`).
    crate_source_sourced: BTreeMap<rawr_runtime::host::type_def::Identity, Box<str>>,
}

/// A recorded call of a trait impl's body that the program's adapters
/// hold at each instance of the trait the start holds: the trait's and
/// the callee's type's paths, the callee's name and the trait's argument
/// each of its type arguments is (D1157.2, D1159.1).
type HeldCall = (Box<str>, Box<str>, Box<str>, Box<[usize]>);

/// The file of a crate module a program names (`crate_source`).
#[derive(Clone)]
struct CrateModule {
    file: PathBuf,
    /// The program's path to the root module of the crate that defines it.
    root: Box<[ImmutableString]>,
    /// The module's path from that root.
    module: Box<[ImmutableString]>,
    /// The features Cargo resolved for that crate, or `None` for a path
    /// dependency's, which the program's stand for.
    features: Option<Vec<String>>,
    /// The program's hidden dependency on that crate, which `root` names,
    /// when the program names it by no dependency of its own.
    dependency: Option<manifest::rust::Dependency>,
    /// The derives of the types the module names from elsewhere
    /// (`crate_source::located::imported`).
    imported: std::sync::Arc<[super::crate_source::bound::Derived]>,
    /// The program's path to the module whose items the module's are
    /// (`crate_source::located::Located::mount`).
    mount: Option<Box<[ImmutableString]>>,
    /// The program's path to the module when it names its crate by no
    /// dependency of its own: through its hidden dependency, `root`.
    hidden: Option<Box<[ImmutableString]>>,
    /// The program's path to the module through a public glob of a
    /// privately declared ancestor, where alone the program names it
    /// (`crate_source::located::Located::route`).
    route: Option<Box<[ImmutableString]>>,
    /// The path the module is named by through re-exports
    /// ([`CrateSourceRoot::spelled`]).
    spelled: Option<Box<[ImmutableString]>>,
    /// Each crate the defining crate names by a dependency of its own,
    /// with the program's name for it (`crate_source::located::externs`).
    externs: Vec<(ImmutableString, ImmutableString)>,
    /// The program's hidden dependencies on those crates.
    extern_dependencies: Vec<manifest::rust::Dependency>,
    /// The bytes of an inline module's items in the file it shares with
    /// its parent (`crate_source::located::Located::inline`).
    inline: Option<std::ops::Range<usize>>,
    /// Whether the program can name the module
    /// (`crate_source::located::Located::nameable`).
    nameable: bool,
    /// Each module the module declares, with the path from its crate's
    /// root to its items (`crate_source::located::Located::children`).
    children: Vec<(ImmutableString, Box<[ImmutableString]>)>,
    /// Those of each of its ancestors, from its crate's root down
    /// (`crate_source::located::Located::ancestors`).
    ancestors: Vec<ChildRoutes>,
    /// Each type it declares that an ancestor the program can name
    /// re-exports (`crate_source::located::Located::reexported`).
    reexported: Vec<super::crate_source::generic::Reexported>,
}

/// Each module a crate module declares, by name, sorted, with the path
/// from its crate's root another crate reaches its items by
/// (`crate_source::located::Located::children`).
type ChildRoutes = Vec<(ImmutableString, Box<[ImmutableString]>)>;

/// Where a program module of a crate module's generic items
/// (`crate_source`) reads its `crate::` and `super::` paths from.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CrateSourceRoot {
    /// The program module ([`rawr_runtime::naming::name`]).
    module: ImmutableString,
    /// The program's path to the root module of the crate that defines it.
    root: Box<[ImmutableString]>,
    /// The crate module's path from that root.
    path: Box<[ImmutableString]>,
    /// Whether the program module stands for the module its crate module
    /// is globbed into (`crate_source::located::Located::mount`), whose
    /// other items stay native.
    mounted: bool,
    /// The path the crate module's opener names it by, through re-exports,
    /// when that is another: `events::tally` of `parts`' `tally`, or
    /// `iced_widget`'s `crate::core::widget::tree` of `iced_core`'s, which
    /// another program module of a crate module spells so.
    spelled: Option<Box<[ImmutableString]>>,
    /// Whether the program module holds only bindings of the crate
    /// module's concrete items, prepared ahead of time (D1120.5), and
    /// none of its generic items: every program path into the crate
    /// module stays native.
    prepared: bool,
    /// The program's path to the crate module, as a check's records name
    /// it (`crate_source::seeds_in`).
    kept: Box<[ImmutableString]>,
    /// Whether the program module binds a prepared item of the module.
    binds: bool,
    /// The crate module's path in the prepared set
    /// (`crate_source::Prepared::modules`), when the program module binds
    /// any of its items, else a kept module's own path: the module whose
    /// refusals a failure in it keeps (D1120.4).
    bound: Option<Box<[ImmutableString]>>,
    /// What the program module demands below its globs, read from its
    /// prepared form, whether it is prepared or runs from source.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    demand: super::rust::CrateModuleDemand,
    /// Each crate the defining crate names by a dependency of its own,
    /// with the program's name for it, sorted.
    externs: Box<[(ImmutableString, ImmutableString)]>,
    /// Each module the crate module declares, by name, sorted, with the
    /// path from the crate's root to its items
    /// (`crate_source::located::Located::children`).
    children: Box<[(ImmutableString, Box<[ImmutableString]>)]>,
    /// Those of each of the crate module's ancestors, from the crate's
    /// root down (`crate_source::located::Located::ancestors`).
    ancestors: Box<[ChildRoutes]>,
}

/// One `use` declaration of a marked module that a native module's path
/// goes through to an item outside marked code.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReExport {
    modules: Box<[ImmutableString]>,
    declaration: String,
}

impl ReExport {
    /// The marked module that declares it, by its path from the root.
    #[must_use]
    pub fn modules(&self) -> &[ImmutableString] {
        &self.modules
    }

    /// The declaration as the app crate writes it.
    #[must_use]
    pub fn declaration(&self) -> &str {
        &self.declaration
    }
}

/// One native module of a marked crate: an unmarked `.rs` file in the
/// crate's module tree, compiled by Rust, never by Rawr.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RustModule {
    modules: Box<[ImmutableString]>,
    path: PathBuf,
    text: String,
    /// The program's `macro_rules!` definitions in the module's textual
    /// scope, as written: those its marked ancestors define before the
    /// `mod` items on the way to it.
    macros: Box<[ImmutableString]>,
}

/// A native crate root (D501) and the marked modules of its tree. Every
/// other name at the root is native: a native module or one of the root's
/// own items, which marked code reaches through the app crate (#1185).
#[derive(Clone, Debug, Eq, PartialEq)]
struct NativeRoot {
    module: RustModule,
    /// Each marked module's path from the crate root, at any depth.
    marked: Box<[Box<[ImmutableString]>]>,
    /// The native modules on the way from the root to a marked module
    /// (#1467), as `["app", "screen"]` for a marked
    /// `app::screen::home`: native, and also Rawr sources of their
    /// `mod` declarations alone, as the root is ([`island::module_text`]).
    ///
    /// [`island::module_text`]: super::island::module_text
    bridges: Vec<Box<[ImmutableString]>>,
    /// The root's top-level `use` declarations, parsed: what a marked
    /// module's path through `crate` stands for, as `pub use
    /// theme::Theme;` makes `crate::Theme` the marked `theme::Theme`.
    uses: Box<[rawr_runtime::item::Parsed]>,
}

/// A package's binary crate when the program runs from its library: an
/// unmarked `src/main.rs` whose tree has no marked module, beside a native
/// `src/lib.rs` that declares one. It is native, its own crate, and it
/// reaches the library as Cargo builds it, by the library's crate name. Its
/// `main` is the program's.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bin {
    root: RustModule,
    modules: Vec<RustModule>,
}

/// The module tree a native module is recorded in.
#[derive(Clone, Copy)]
enum Tree {
    /// The tree of the crate Rawr runs.
    Crate,
    /// The tree of a native binary beside it ([`Bin`]).
    Bin,
}

/// Which `mod` declarations of a native module Rust's rules are followed
/// for.
#[derive(Clone, Copy)]
enum Declared {
    /// Every one.
    All,
    /// Those inside its inline modules: a bridge's own are a Rawr source's
    /// (#1467).
    Inline,
}

/// The file a `mod name;` declaration resolves to under Rust's rules.
enum ModuleFile {
    /// No file: the path reported missing.
    Missing(PathBuf),
    /// A `.rs` file marked `// rawr`, with the text read to see the marker.
    Marked(PathBuf, String),
    /// An unmarked `.rs` file.
    Rust(PathBuf),
}

/// A parsed source paired with its opaque graph identity.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct Unit {
    pub(crate) source: source::Id,
    pub(crate) parsed: parse::Unit,
}

/// The program as the crate index reads it, once asked: `None` for one that
/// is no Cargo package's.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
type CrateProgram =
    std::cell::OnceCell<Option<std::rc::Rc<super::crate_source::interpreted::Program>>>;

/// A canonical, fully parsed static package and file-module graph.
#[derive(Debug)]
pub struct Graph {
    packages: Box<[Package]>,
    /// Each source, as many as loading read and as the graph's expansions
    /// add (`item_macro`).
    sources: Vec<source::Source>,
    units: Vec<Unit>,
    entry_package: Id,
    entry_source: source::Id,
    /// Each crate derive whose expansion was loaded beside its item, by the
    /// derive's source and span: the macro the expansion came from (#593)
    /// and the helper attributes it declares (#2516).
    expanded: BTreeMap<(source::Id, Span), rawr_resolve::derive::Loaded>,
    /// Each item whose kept expansion is of its text before an edit
    /// (#1040), with the derives that are due again.
    #[cfg(feature = "rust-import")]
    stale: Vec<rawr_import_vocabulary::expand::Item>,
    /// The encoded calls of dependencies' proc macros among the modules'
    /// items with no expansion yet (`item_macro`), which rustc expands in
    /// one run.
    #[cfg(feature = "rust-import")]
    unexpanded: Vec<Box<[u8]>>,
    /// The kept expansion sources loading and expanding the graph read,
    /// which the check that loaded it hands its owner ([`Self::take_named`]).
    #[cfg(feature = "rust-import")]
    named: rawr_import_vocabulary::expand::kept::Named,
    /// A host's one in-memory file ([`Graph::load_parsed`]), whose paths
    /// may start at any crate the host registered, as no manifest names
    /// its dependencies.
    hosted: bool,
    /// The project's Rawr directory, when the program's owner resolved it
    /// ([`Graph::keep_rawr_directory`]).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    rawr: Option<PathBuf>,
    /// The program as the crate index reads it ([`Graph::crate_program`]).
    /// An expansion, which may add a source, drops it.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    crate_program: CrateProgram,
}

impl Id {
    fn from_index(index: usize) -> Self {
        Self(index)
    }

    pub(crate) const fn index(self) -> usize {
        self.0
    }
}

/// The records of what runs from source a load read (`seeds_in`), and
/// what it read them for.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[derive(Clone, Debug, Eq, PartialEq)]
struct CrateSourceSeeds {
    rawr: PathBuf,
    items: std::collections::BTreeSet<String>,
    /// What the runner carried into the load (D1165.1).
    carried: super::crate_source::Carried,
    seeds: Vec<(String, Box<[ImmutableString]>)>,
}

impl Package {
    pub(crate) const fn id(&self) -> Id {
        self.id
    }
    /// Return the name Rawr gives the crate's items (`main`).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Return the canonical package root: where Cargo builds the package
    /// and Rawr keeps what it builds for it. A script's is its directory in
    /// rawr's area for scripts, which holds its manifest and lockfile.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Whether the package is a cargo script: a crate root with a
    /// frontmatter block, its own package wherever it sits.
    #[must_use]
    pub const fn is_script(&self) -> bool {
        self.script
    }

    /// The names its manifest gives its Rust dependencies, as written.
    pub(crate) fn dependency_aliases(
        &self,
    ) -> impl ExactSizeIterator<Item = &ImmutableString> + Clone {
        self.rust
            .as_ref()
            .map_or(&[][..], |config| config.dependencies.as_ref())
            .iter()
            .map(|dependency| &dependency.alias)
    }

    /// Return the crate root source (`src/main.rs`, `src/lib.rs` or the
    /// explicit file).
    #[must_use]
    pub const fn source(&self) -> source::Id {
        self.source
    }

    /// Return the native `.rs` modules of this package's module tree, in discovery order.
    #[must_use]
    pub fn rust_modules(&self) -> &[RustModule] {
        &self.rust_modules
    }

    /// The files of crate modules whose generic items the package holds
    /// (`crate_source`), each with its whole text.
    #[must_use]
    pub fn crate_sources(&self) -> &[(PathBuf, String)] {
        &self.crate_sources
    }

    /// Each linked crate whose cell of calls was missing at load, by its
    /// manifest directory, with the cell's file (D1132.2).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_called(&self) -> &[(PathBuf, PathBuf)] {
        &self.crate_source_called
    }

    /// The native callees of the included from-source items whose bodies
    /// `sources[index]` holds, by `index` (D1137.2): a crate module's file,
    /// whose program module is named by the module's program path even
    /// where it is mounted in its parent's. A file holds a source of each
    /// inline module in it, so the source's own program module tells them
    /// apart.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_natives(
        &self,
        sources: &[super::source::Source],
    ) -> Vec<(usize, Vec<super::crate_source::Native>)> {
        sources
            .iter()
            .enumerate()
            .filter_map(|(index, source)| {
                let at = self
                    .crate_sources
                    .iter()
                    .zip(self.crate_source_roots.iter())
                    .position(|((file, _), root)| {
                        file == source.path() && source.modules().contains(&root.module)
                    })?;
                let root = self.crate_source_roots.get(at)?;
                let frame = rawr_runtime::naming::name(
                    &root.root.iter().chain(&root.path).collect::<Vec<_>>(),
                );
                let natives = self
                    .crate_source_natives
                    .iter()
                    .filter(|native| native.frame == frame)
                    .cloned()
                    .collect::<Vec<_>>();
                (!natives.is_empty()).then_some((index, natives))
            })
            .collect()
    }

    /// The seed and module of each from-source item no seed included, by
    /// the program module of a crate module's generic items that would
    /// hold it and its name: a from-source body's `window::Manager` takes
    /// the path `crate::__rawr_crate__..__window::Manager` into its
    /// child's program module, which holds only what seeds included
    /// (D1137.2).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_unincluded(&self) -> super::crate_source::Unincluded {
        let mut seeds = BTreeMap::new();
        for root in self.crate_source_roots.iter() {
            let module = (root.kept.clone(), String::new());
            for ((_, name), seed) in self
                .crate_source_unincluded
                .range(module..)
                .take_while(|((kept, _), _)| *kept == root.kept)
            {
                seeds.insert(
                    (root.module.clone(), name.clone()),
                    (root.kept.clone(), seed.clone()),
                );
            }
        }
        super::crate_source::Unincluded { seeds }
    }

    /// The names a seed includes of each crate module run from source, by
    /// the program's path to it ([`Package::crate_source_reached`]).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_reached(
        &self,
    ) -> &BTreeMap<Box<[ImmutableString]>, std::collections::BTreeSet<String>> {
        &self.crate_source_reached
    }

    /// What a check's failure in each of `sources` is kept by (D1140): a
    /// program source's items, or the crate module a source runs from
    /// source.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_origins(
        &self,
        sources: &[super::source::Source],
    ) -> Vec<super::crate_source::Origin> {
        sources
            .iter()
            .map(|source| {
                if source.package() != self.name {
                    return super::crate_source::Origin::Other;
                }
                match source.modules().first() {
                    Some(module) if rawr_runtime::naming::is_name(module) => self
                        .crate_source_roots
                        .iter()
                        .find(|root| source.modules().contains(&root.module))
                        .map_or(super::crate_source::Origin::Other, |root| {
                            super::crate_source::Origin::Module(root.kept.clone())
                        }),
                    _ => super::crate_source::Origin::Program(
                        source.path().to_path_buf(),
                        source.text().len(),
                    ),
                }
            })
            .collect()
    }

    /// Each recorded call of a trait impl's body the program's adapters
    /// hold at each instance of the trait the start holds ([`HeldCall`]).
    #[cfg(feature = "rust-import")]
    pub(crate) fn crate_source_held_calls(&self) -> &[HeldCall] {
        &self.crate_source_held_calls
    }

    /// Each type a crate's body coerces a borrow of to a crate trait's
    /// object, by its path, with the trait's (D1157.2).
    #[cfg(feature = "rust-import")]
    pub(crate) fn crate_source_objected(&self) -> &[(Box<str>, Box<str>)] {
        &self.crate_source_objected
    }

    /// The program's paths to the generic items its linked crates'
    /// generic bodies reach, which the crates' API is resolved for from
    /// the first start (D1120.5).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_demand(&self) -> &[Box<str>] {
        &self.crate_source_demand
    }

    /// The file that keeps the configuration's refused prepared items, there
    /// or not yet.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_refusals(&self) -> Option<&std::path::Path> {
        self.crate_source_refusals.as_deref()
    }

    /// The file that keeps the configuration's refused prepared items, with
    /// the text the prepared set was made without (D1120.4).
    pub(crate) fn crate_source_refused(&self) -> Option<&(PathBuf, String)> {
        self.crate_source_refused.as_ref()
    }

    /// The file of the records of what runs from source, with the text the
    /// check read (D1140).
    pub(crate) fn crate_source_records(&self) -> Option<&(PathBuf, String)> {
        self.crate_source_records.as_ref()
    }

    /// The program's path that a program module of a crate module's
    /// generic items (`crate_source`) names by `crate`, or by `super`
    /// `supers` times, with `rest` after it.
    pub(crate) fn crate_source_path(
        &self,
        module: &str,
        supers: usize,
        rest: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let found = self.crate_source_roots.module(module)?;
        let kept = if supers == 0 {
            0
        } else {
            found.path.len().checked_sub(supers)?
        };
        let path: Vec<ImmutableString> = found
            .root
            .iter()
            .chain(&found.path[..kept])
            .chain(rest)
            .cloned()
            .collect();
        Some(path)
    }

    /// Give the program module `module` of the crate module at `path`, the
    /// program's path to it, the root its pieces read their `crate::`,
    /// `super::`, child and extern paths by, as a load that opens it gives
    /// it, when no load opened it (D1186.2, D1186.3): the crate's index
    /// scope, found through Cargo's package graph. Whether the module has
    /// a root now.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_piece(
        &mut self,
        module: &ImmutableString,
        path: &[ImmutableString],
    ) -> bool {
        if let Some(known) = self.crate_source_roots.module(module) {
            // A piece of a module the load opened with its prepared
            // bindings alone, as iced_widget's `container` whose piece
            // declares `Container`, is that module's root for the paths
            // a later piece writes into it (D1187.4).
            if known.prepared {
                let joined = CrateSourceRoot {
                    prepared: false,
                    ..known.clone()
                };
                self.crate_source_roots.piece(joined);
            }
            return true;
        }
        let Some(manifest) = self.cargo.as_ref().map(|cargo| cargo.path.clone()) else {
            return false;
        };
        let Some(located) = super::crate_source::located::locate(&manifest, path) else {
            return false;
        };
        let (Some(alias), Some((first, rest))) = (located.alias(), path.split_first()) else {
            return false;
        };
        // As a load names the module it opens (`located_module`).
        let first = located.linked(first);
        let mounted = located.mount.is_some();
        let named = rawr_runtime::naming::name(&located.program_path(path));
        if named != *module {
            return false;
        }
        let (externs, _) = super::crate_source::located::externs(&manifest, &located.package.id);
        self.crate_source_roots.piece(CrateSourceRoot {
            module: named,
            root: Box::new([alias]),
            path: located.module.clone(),
            mounted,
            spelled: Some(std::iter::once(first).chain(rest.iter().cloned()).collect()),
            prepared: false,
            kept: path.into(),
            binds: false,
            bound: None,
            demand: super::rust::CrateModuleDemand::default(),
            externs: externs.into_boxed_slice(),
            children: located.children.clone().into_boxed_slice(),
            ancestors: located.ancestors.clone().into_boxed_slice(),
        });
        true
    }

    /// What `look` gives, with what it asked of the crate modules the
    /// package runs from source (`roots::Roots::asking`).
    pub(crate) fn crate_source_asking<T>(&self, look: impl FnOnce() -> T) -> (T, roots::Asked) {
        self.crate_source_roots.asking(look)
    }

    /// Whether each lookup of `asked` finds what it found, whatever pieces
    /// joined since ([`Self::crate_source_piece`]).
    pub(crate) fn crate_source_answers(&self, asked: &roots::Asked) -> bool {
        self.crate_source_roots.answers(asked)
    }

    /// `spelled`, the program's path into a crate from the crate's root
    /// ([`Package::crate_source_path`]), through the route by which the
    /// program reaches the items of a module on it no other crate can
    /// name, as rustc resolves futures-util's `crate::abortable::Abortable`
    /// in `stream` to the root's private `mod abortable;`: the deepest
    /// module on the path, a program module of the crate or one of its
    /// ancestors, that declares the next segment as a module gives that
    /// child's route (`crate_source::located::Located::children` and
    /// `ancestors`). A path into a module
    /// with a program module of its own, or one that names a module alone,
    /// stays as it is, and a public child's route is its own path.
    pub(crate) fn crate_source_routed(
        &self,
        spelled: Vec<ImmutableString>,
    ) -> Vec<ImmutableString> {
        if self.crate_source_module(&spelled).is_some() {
            return spelled;
        }
        // Each program module of the path's crate, at itself and each of
        // its ancestors the path goes through, with the declared child the
        // path names next.
        let deepest = self
            .crate_source_roots
            .iter()
            .filter(|root| spelled.starts_with(&root.root))
            .flat_map(|root| {
                let below = &spelled[root.root.len()..];
                root.ancestors
                    .iter()
                    .enumerate()
                    .map(move |(depth, children)| (root, depth, &children[..]))
                    .chain(std::iter::once((root, root.path.len(), &root.children[..])))
                    .filter_map(move |(root, depth, children)| {
                        let at = root.root.len() + depth;
                        if depth + 1 >= below.len() || !below.starts_with(&root.path[..depth]) {
                            return None;
                        }
                        let child = children
                            .binary_search_by(|(child, _)| {
                                child.as_str().cmp(below[depth].as_str())
                            })
                            .ok()?;
                        Some((root, at, &children[child].1))
                    })
            })
            .max_by_key(|(_, at, _)| *at);
        match deepest {
            Some((root, at, route)) => root
                .root
                .iter()
                .chain(route.iter())
                .chain(&spelled[at + 1..])
                .cloned()
                .collect(),
            None => spelled,
        }
    }

    /// The program's name for the crate that the crate module whose
    /// program module is `module` names `name` by a dependency of its own
    /// (`crate_source::located::externs`).
    pub(crate) fn crate_source_extern(&self, module: &str, name: &str) -> Option<&ImmutableString> {
        let found = self.crate_source_roots.module(module)?;
        let at = found
            .externs
            .binary_search_by(|(written, _)| written.as_str().cmp(name))
            .ok()?;
        Some(&found.externs[at].1)
    }

    /// Where a path that starts at the module `name` goes, with `rest`
    /// after it, when the crate module whose program module is `module`
    /// declares a module `name`: rustc's uniform paths read softbuffer's
    /// `use backend_dispatch::*;` after `mod backend_dispatch;` as the
    /// root's own child. The first is the crate's path to it from `crate`
    /// (`crate::backend_dispatch::*`), the second the program's path to
    /// its items, none when no other crate can name the child.
    pub(crate) fn crate_source_child(
        &self,
        module: &str,
        name: &str,
        rest: &[ImmutableString],
    ) -> Option<(Vec<ImmutableString>, Vec<ImmutableString>)> {
        let found = self.crate_source_roots.module(module)?;
        let declared = std::iter::once(ImmutableString::from("crate"))
            .chain(found.path.iter().cloned())
            .chain([ImmutableString::from(name)])
            .chain(rest.iter().cloned())
            .collect();
        let Ok(at) = found
            .children
            .binary_search_by(|(child, _)| child.as_str().cmp(name))
        else {
            // A child no other crate reaches whose items run from source,
            // as iced_core's `overlay::element`, which a save first opens
            // for `Element`: a path into it is its program module's, which
            // `declared` names (D1186.2).
            let own = found
                .root
                .iter()
                .chain(&found.path)
                .chain([&ImmutableString::from(name)])
                .cloned()
                .collect::<Vec<_>>();
            if rest.is_empty() || !self.crate_source_roots.runs_from_source(&own) {
                return None;
            }
            let routed = own.into_iter().chain(rest.iter().cloned()).collect();
            return Some((declared, routed));
        };
        let route = &found.children[at].1;
        let routed = found
            .root
            .iter()
            .chain(route.iter())
            .chain(rest)
            .cloned()
            .collect();
        Some((declared, routed))
    }

    /// The program's path to `rest`, an item the crate module whose program
    /// module is `module` declares, and what follows it: `Style::from` of
    /// `container`'s own `Style`.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_own(
        &self,
        module: &str,
        rest: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let found = self.crate_source_roots.module(module)?;
        Some(
            found
                .root
                .iter()
                .chain(&found.path)
                .chain(rest)
                .cloned()
                .collect(),
        )
    }

    /// Whether the program module `module` stands for a descendant of the
    /// crate module `ancestor`'s program module stands for, or for that
    /// module itself: the two are one crate's, and the first's path from
    /// the crate's root starts with the second's, as rustc lets a module
    /// see its ancestors' private items.
    pub(crate) fn crate_source_descends(&self, module: &str, ancestor: &str) -> bool {
        let found = |name: &str| self.crate_source_roots.module(name);
        match (found(module), found(ancestor)) {
            (Some(module), Some(ancestor)) => {
                module.root == ancestor.root && module.path.starts_with(&ancestor.path)
            }
            _ => false,
        }
    }

    /// Whether the program module `module` stands for the module its crate
    /// module is globbed into, whose other items stay native.
    pub(crate) fn crate_source_mounted(&self, module: &str) -> bool {
        self.crate_source_roots
            .module(module)
            .is_some_and(|root| root.mounted)
    }

    /// Each source of a program module of a crate module that binds
    /// prepared items, by its index among the graph's sources, with the
    /// crate module's path in the prepared set, and the file that keeps
    /// the configuration's refused items (D1120.4).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_bindings(
        &self,
        sources: &[super::source::Source],
    ) -> Option<super::crate_source::Bindings> {
        let file = self.crate_source_refusals.clone()?;
        let mut unbound = Vec::new();
        let modules = sources
            .iter()
            .enumerate()
            .filter_map(|(index, source)| {
                let [module] = source.modules() else {
                    return None;
                };
                let root = self.crate_source_roots.module(module)?;
                if !root.binds {
                    unbound.push(index);
                }
                Some((index, root.bound.clone()?))
            })
            .collect();
        Some(super::crate_source::Bindings {
            file,
            modules,
            unbound,
        })
    }

    /// Each program module of a crate module, with what it demands below
    /// its globs (`rust::CrateModuleDemand`).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_demands(
        &self,
    ) -> impl Iterator<Item = (&str, &super::rust::CrateModuleDemand)> {
        self.crate_source_roots
            .iter()
            .map(|root| (root.module.as_str(), &root.demand))
    }

    /// Whether the program module `module` holds only prepared bindings,
    /// so no program path into its crate module goes through it.
    pub(crate) fn crate_source_prepared(&self, module: &str) -> bool {
        self.crate_source_roots
            .module(module)
            .is_some_and(|root| root.prepared)
    }

    /// The path from the package's root through the program module of a
    /// crate module's generic items that `spelled`, a program's path into
    /// a crate ([`Package::crate_source_path`]), goes through, when it
    /// goes through such a module: `crate::container::Container` in
    /// `iced_widget`'s `helpers` is the program's `Container` when
    /// `container` is opened too.
    pub(crate) fn crate_source_module(
        &self,
        spelled: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        // A path through another crate's re-export of the module, as
        // iced_widget's `core::layout` is iced_core's `layout`, goes through
        // the path its items are bound at (D1123.1). Each spelling's bound
        // path is a first path, so a few steps reach one no spelling
        // starts.
        let mut spelled = std::borrow::Cow::Borrowed(spelled);
        for _ in 0..=self.crate_source_spellings.len() {
            if let Some(found) = self.crate_source_module_spelled(&spelled) {
                return Some(found);
            }
            spelled = std::borrow::Cow::Owned(respelled(&self.crate_source_respellings, &spelled)?);
        }
        None
    }

    /// The program's path to the item the compile runs from source in
    /// place of the native type whose identity is `native`
    /// (`crate_source::interpreted::Sourced`).
    pub(crate) fn crate_source_sourced(
        &self,
        native: &rawr_runtime::host::type_def::Identity,
    ) -> Option<&str> {
        self.crate_source_sourced.get(native).map(AsRef::as_ref)
    }

    /// The program module path of the item a program path names through
    /// another module's re-export, as `iced::widget::container` names
    /// iced_widget's `helpers::container`, when a module on the path it is
    /// bound at runs from source (D1152.5): one item, whichever path the
    /// program writes.
    pub(crate) fn crate_source_route(
        &self,
        path: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let joined = path
            .iter()
            .map(ImmutableString::as_str)
            .collect::<Vec<_>>()
            .join("::");
        let bound = self.crate_source_routes.get(joined.as_str())?;
        let bound = bound
            .split("::")
            .map(ImmutableString::from)
            .collect::<Vec<_>>();
        self.crate_source_module(&bound)
    }

    /// The first program path, by its order, that names the item bound at
    /// `bound` through a re-export ([`Package::crate_source_route`]), as
    /// `__rawr_source_iced_core::Pixels` names iced_core's
    /// `pixels::Pixels`, whose private module no path of the program
    /// reaches.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_spelling(&self, bound: &str) -> Option<&str> {
        self.crate_source_routes
            .iter()
            .find(|(_, routed)| routed.as_ref() == bound)
            .map(|(spelled, _)| spelled.as_ref())
    }

    /// [`Package::crate_source_module`] by `spelled` as written.
    fn crate_source_module_spelled(
        &self,
        spelled: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        // By the crate's own path to it, or the one its opener names it by.
        let (found, taken) = self.crate_source_roots.through(spelled)?;
        let rest = &spelled[taken..];
        Some(
            [ImmutableString::from("crate"), found.module.clone()]
                .into_iter()
                .chain(rest.iter().cloned())
                .collect(),
        )
    }

    /// The marked modules' `use` declarations native paths go through.
    #[must_use]
    pub fn re_exports(&self) -> &[ReExport] {
        &self.re_exports
    }

    /// The crate root when it is native Rust: an unmarked `src/main.rs` (or
    /// `src/lib.rs`) that declares marked modules. Rawr reads only its `mod`
    /// declarations; the native build compiles it, and it calls the marked
    /// modules through the trampolines Rawr generates for them.
    #[must_use]
    pub fn native_root(&self) -> Option<&RustModule> {
        self.native_root.as_ref().map(|root| &root.module)
    }

    /// Whether the shadow crate stands trampolines for the marked modules,
    /// which native code calls into the interpreter through: the crate
    /// root is native, or it is marked and native code uses marked code.
    #[must_use]
    pub const fn has_trampolines(&self) -> bool {
        self.native_root.is_some() || self.marked_uses
    }

    /// The package's native binary, when the program runs from its native
    /// library root: its `main` is the program's, and it reaches the
    /// library's marked modules through their trampolines.
    #[must_use]
    pub const fn bin(&self) -> Option<&Bin> {
        self.bin.as_ref()
    }

    /// The package's target the crate is, as Cargo lists it: `None` for a
    /// file no package lists, or when Cargo is not installed.
    #[must_use]
    pub const fn cargo_target(&self) -> Option<&project::cargo::Target> {
        self.target.as_ref()
    }

    /// Whether the crate is the package's library, not one of its binaries.
    #[must_use]
    pub const fn is_library(&self) -> bool {
        self.library
    }

    /// The profile's panic strategy, as Cargo builds the package's target:
    /// with `panic = "abort"` a panic aborts the process.
    #[must_use]
    pub const fn panic(&self) -> project::cargo::Panic {
        self.panic
    }

    /// The features Cargo enables for the package's target, under which
    /// its `cfg(feature = "..")`s hold: none for a file outside a package,
    /// and for a runner's snapshot, which does not ask Cargo, the ones its
    /// parent's Cargo enabled for the entry package.
    #[must_use]
    pub const fn features(&self) -> &rawr_runtime::features::Enabled {
        &self.features
    }

    /// The workspace Cargo described for the entry package while the graph
    /// loaded: none for another package, or without Cargo.
    pub(crate) const fn workspace(&self) -> Option<&std::sync::Arc<project::cargo::Workspace>> {
        self.workspace.as_ref()
    }

    /// The crate name the native modules are imported under, when the
    /// crate has native code and its root `Cargo.toml` is a package.
    #[must_use]
    pub fn rust_crate(&self) -> Option<&str> {
        self.cargo
            .as_ref()
            .filter(|_| {
                !self.rust_modules.is_empty() || self.native_root.is_some() || self.entry.is_some()
            })
            .map(|cargo| cargo.crate_name.as_str())
    }

    /// The attribute of a marked root's `async fn main`, as written, such
    /// as `#[tokio::main]`: its runtime's entry, which the shadow crate's
    /// native entry carries (D513.4).
    #[must_use]
    pub fn entry(&self) -> Option<&str> {
        self.entry.as_deref()
    }

    /// Whether `path`, from the crate root, lands in native code: its
    /// innermost module is native. That is a native module it is below, or
    /// a native root for any name there but the `main` Rawr gives it and the
    /// island module its shadow crate adds (`__rawr_island`), whose items
    /// are native, unless a marked module holds the path more closely: a
    /// marked module's items are Rawr's at any depth, below a native module
    /// too (#1467), and those of the native modules it declares are native.
    /// A crate module's program module (`rawr_runtime::naming::name`) is
    /// Rawr's too, as `main` is: the native build has no module of its
    /// name (#2904).
    pub(crate) fn is_native_path<S: AsRef<str>>(&self, path: &[S]) -> bool {
        let starts = |modules: &[ImmutableString]| {
            path.len() >= modules.len()
                && modules
                    .iter()
                    .zip(path)
                    .all(|(module, segment)| module.as_str() == segment.as_ref())
        };
        let root = self.native_root.as_ref().and_then(|_| {
            let first = path.first()?.as_ref();
            let rawr = first == "main"
                || (first == super::island::MODULE && path.len() == 1)
                || rawr_runtime::naming::is_name(first);
            (!rawr).then_some(0)
        });
        let native = self
            .rust_modules
            .iter()
            .filter(|module| path.len() > module.modules.len() && starts(&module.modules))
            .map(|module| module.modules.len())
            .chain(root)
            .max();
        let marked = self.native_root.as_ref().and_then(|root| {
            root.marked
                .iter()
                .filter(|modules| starts(modules))
                .map(|modules| modules.len())
                .max()
        });
        native.is_some_and(|native| marked.is_none_or(|marked| native > marked))
            || (self.entry.is_some()
                && path.len() > 1
                && path[0].as_ref() == rawr_lower::ENTRY_MODULE)
    }

    /// Whether `path`, from the crate root, names native code: a native
    /// module itself (`["units"]`, which `use crate::units;` binds) or a
    /// path below one. A native module on the way to a marked one is Rawr's
    /// module too, whose `mod` declarations lead Rawr to the marked one.
    pub(crate) fn names_native<S: AsRef<str>>(&self, path: &[S]) -> bool {
        self.is_native_path(path)
            || self.rust_modules.iter().any(|module| {
                module.modules.len() == path.len()
                    && module
                        .modules
                        .iter()
                        .zip(path)
                        .all(|(module, segment)| module.as_str() == segment.as_ref())
                    && !self.is_bridge(&module.modules)
            })
    }

    /// Whether the native module `modules` is on the way from a native
    /// root to a marked module (#1467).
    pub(crate) fn is_bridge(&self, modules: &[ImmutableString]) -> bool {
        self.native_root
            .as_ref()
            .is_some_and(|root| root.bridges.iter().any(|bridge| **bridge == *modules))
    }

    /// The root `Cargo.toml` path and exact text, when it declares a `[package]`.
    #[must_use]
    pub fn cargo_manifest(&self) -> Option<(&Path, &str)> {
        self.cargo
            .as_ref()
            .map(|cargo| (cargo.path.as_path(), cargo.text.as_str()))
    }

    /// The edition the package's source is written in: its Cargo
    /// manifest's, else rawr's own for a package no manifest declares.
    pub(crate) fn edition(&self) -> rawr_runtime::edition::Edition {
        self.cargo.as_ref().map_or_else(Default::default, |cargo| {
            rawr_runtime::edition::Edition::from_cargo(cargo.edition.as_deref())
        })
    }

    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) const fn cargo(&self) -> Option<&manifest::cargo::Cargo> {
        self.cargo.as_ref()
    }
}

impl RustModule {
    /// Return the module path from the crate root (`["view", "widgets"]`).
    #[must_use]
    pub fn modules(&self) -> &[ImmutableString] {
        &self.modules
    }

    /// Return the canonical `.rs` file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Return the exact Rust source read while loading this graph.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The program's `macro_rules!` definitions in the module's textual
    /// scope that its marked ancestors define, as written, in order.
    #[must_use]
    pub fn macros(&self) -> &[ImmutableString] {
        &self.macros
    }
}

impl Bin {
    /// The binary's crate root, `src/main.rs`.
    #[must_use]
    pub const fn root(&self) -> &RustModule {
        &self.root
    }

    /// The native modules of the binary's own tree, in discovery order.
    #[must_use]
    pub fn modules(&self) -> &[RustModule] {
        &self.modules
    }
}

/// How many times this process loaded a program's graph from its files.
static LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Graph {
    /// How many times this process loaded a program's graph from its
    /// files, for `RAWR_VERBOSE`'s account of a save.
    #[doc(hidden)]
    #[must_use]
    pub fn loads() -> usize {
        LOADS.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Load and parse one complete target graph through the supplied Engine.
    ///
    /// Every source path is canonicalized before it enters this proof
    /// bundle. Only declared `mod` edges are traversed. What Cargo answers
    /// is kept in `answers`.
    pub fn load(
        engine: &Engine,
        target: &project::Target,
        answers: &mut project::cargo::Answers,
    ) -> Result<Self, Error> {
        Builder::new(engine, answers).load(target)
    }

    /// The program as the crate index reads it, which the resolver's index
    /// and a compile's reveal share, so a compile reads its modules once.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_program(
        &self,
    ) -> Option<std::rc::Rc<super::crate_source::interpreted::Program>> {
        use super::crate_source::interpreted::Program;
        self.crate_program
            .get_or_init(|| Program::of(self).map(std::rc::Rc::new))
            .clone()
    }

    /// Keep `directory` as the project's Rawr directory, which its owner
    /// resolved once, so reading the records kept there resolves it no
    /// more (#1849).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[doc(hidden)]
    pub fn keep_rawr_directory(&mut self, directory: PathBuf) {
        self.rawr = Some(directory);
    }

    /// The key of the program's own sources (`crate_source::program_key`),
    /// which a program with no configuration key keeps its linked crates by.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_key(&self) -> String {
        program_key(&self.sources, self.entry_package().name())
    }

    /// The keys of the program's own items, whose records keep what its
    /// checks found runs from source (`crate_source::program_items`,
    /// D1140).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn crate_source_items(&self) -> std::collections::BTreeSet<String> {
        program_items(&self.sources, self.entry_package().name())
    }

    /// The project's Rawr directory: the one kept, or resolved now.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn rawr_directory(&self) -> PathBuf {
        self.rawr
            .clone()
            .unwrap_or_else(|| rawr_location::rawr_directory_here(self.entry_package().root()))
    }

    /// The root of the package `target` selects: the project's root, or for
    /// one file, its directory (the crate's root for a `src/` file beside a
    /// `Cargo.toml`). A script's is its directory in rawr's area for
    /// scripts, as [`Package::root`] has it.
    #[must_use]
    pub fn root_of(target: &project::Target) -> PathBuf {
        match target {
            project::Target::File(source)
                if rawr_runtime::frontmatter::is_script(source.text()) =>
            {
                manifest::script::directory(source.path())
            }
            project::Target::File(source) => {
                file_root(source.path(), source.text(), |manifest| manifest.is_file())
            }
            project::Target::Project(project) => project.root().as_path().to_path_buf(),
        }
    }

    /// [`Graph::load`], reading each source's parse from its cell in
    /// `cells` when one holds exactly its text, and parsing the rest.
    pub fn load_with_cells(
        engine: &Engine,
        target: &project::Target,
        cells: &super::Cells,
        answers: &mut project::cargo::Answers,
    ) -> Result<Self, Error> {
        let mut builder = Builder::new(engine, answers);
        builder.cells = Some(cells);
        builder.load(target)
    }

    /// [`Graph::load_with_cells`] without the crate sources a dependency
    /// runs from: the program's own sources alone, which say who serves
    /// it (its facts) before the binary that serves it loads it whole.
    pub fn load_own_with_cells(
        engine: &Engine,
        target: &project::Target,
        cells: &super::Cells,
        answers: &mut project::cargo::Answers,
    ) -> Result<Self, Error> {
        let mut builder = Builder::new(engine, answers);
        builder.cells = Some(cells);
        builder.reads_crate_sources = false;
        builder.load(target)
    }

    /// Parse one immutable in-memory snapshot through the package graph
    /// loader: a runner's, or one file whose inline modules make a crate.
    #[doc(hidden)]
    pub fn load_snapshot(
        engine: &Engine,
        snapshot: &super::snapshot::Snapshot,
        answers: &mut project::cargo::Answers,
    ) -> Result<Self, Error> {
        Builder::from_snapshot(engine, snapshot, answers).load_snapshot()
    }

    /// [`Graph::load_snapshot`], reading each source whose text `parses`
    /// holds the parse of from it, and parsing the rest, which it keeps
    /// nowhere: what code a debugger evaluates in a generation loads.
    pub(crate) fn load_snapshot_reading(
        engine: &Engine,
        snapshot: &super::snapshot::Snapshot,
        parses: &super::Parses,
        answers: &mut project::cargo::Answers,
    ) -> Result<Self, Error> {
        let mut builder = Builder::from_snapshot(engine, snapshot, answers);
        builder.parses = Some(parses);
        builder.load_snapshot()
    }

    /// [`Graph::load_snapshot`] of one file the engine already parsed as
    /// `entry` with the snapshot's features, which the graph keeps rather
    /// than parsing its text again while it compiles the entry with them.
    pub(crate) fn load_parsed(
        engine: &Engine,
        snapshot: &super::snapshot::Snapshot,
        entry: rawr_runtime::parse::Unit,
        answers: &mut project::cargo::Answers,
    ) -> Result<Self, Error> {
        let mut builder = Builder::from_snapshot(engine, snapshot, answers);
        builder.entry = Some((entry, snapshot.features().clone()));
        builder.hosted = true;
        builder.load_snapshot()
    }

    /// Return all packages in deterministic dependency-discovery order.
    #[must_use]
    pub fn packages(&self) -> &[Package] {
        &self.packages
    }

    /// Return all declared Rawr source snapshots.
    #[must_use]
    pub fn sources(&self) -> &[source::Source] {
        &self.sources
    }

    /// Whether the records of what runs from source are those the load
    /// read (D1140): a runner's round that grew them since leaves this
    /// graph's crate modules behind its check's, which loads them again.
    #[must_use]
    pub fn crate_source_records_current(&self) -> bool {
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        if let Some(read) = &self.entry_package().crate_source_seeds {
            return super::crate_source::seeds_carrying(
                &super::crate_source::records_read(&read.rawr),
                &read.items,
                &read.carried,
            ) == read.seeds;
        }
        true
    }

    /// What the load ran from source (D1165.1): its seeds, the program's
    /// records' joined with those it carried, which a runner whose compile
    /// of it succeeds carries on to its next save.
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub(crate) fn crate_source_used(&self) -> super::crate_source::Carried {
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        if let Some(read) = &self.entry_package().crate_source_seeds {
            return super::crate_source::Carried::default().joined(&read.seeds);
        }
        super::crate_source::Carried::default()
    }

    /// Return the application package.
    #[must_use]
    pub fn entry_package(&self) -> &Package {
        &self.packages[self.entry_package.0]
    }

    /// Return the application entry source.
    #[must_use]
    pub fn entry_source(&self) -> &source::Source {
        &self.sources[self.entry_source.index()]
    }

    /// The capture of a compile of this graph's misses against native
    /// code, which names the crates its entry package's manifest names,
    /// charged to `allocation`.
    #[cfg(feature = "rust-import")]
    pub(crate) fn native_capture(
        &self,
        allocation: &mut impl rawr_runtime::host::ImportAllocation,
    ) -> Result<std::sync::Arc<rawr_resolve::native::Capture>, rawr_import_vocabulary::Error> {
        rawr_resolve::native::Capture::new(self.entry_package().dependency_aliases(), allocation)
    }

    /// Return whether the application package declares native Rust imports.
    #[must_use]
    pub fn declares_rust_import(&self) -> bool {
        self.entry_package().rust.is_some()
    }

    /// The features Cargo enables for the entry crate and the options
    /// rustc sets for it when Cargo builds it for `platform`, as `cargo
    /// build --target <platform>` builds it, inherited workspace settings
    /// included: what its `cfg(..)`s read there. A source of no package
    /// Cargo describes has no features, and `platform`'s options.
    ///
    /// # Errors
    ///
    /// Cargo's error when it can't resolve the package's unit.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub fn entry_features_on(
        &self,
        platform: &str,
        answers: &mut project::cargo::Answers,
    ) -> Result<rawr_runtime::features::Enabled, project::cargo::Error> {
        let entry = self.entry_source().path();
        let described = self.entry_package().cargo().and_then(|cargo| {
            project::cargo::Workspace::of(&cargo.path, answers)
                .ok()?
                .package(&cargo.path)
                .cloned()
        });
        let Some(package) = described else {
            let directory = entry.parent().unwrap_or(entry);
            return Ok(project::cargo::platform(directory, platform));
        };
        let target = package
            .target_at(entry)
            .or_else(|| package.run_binary())
            .or_else(|| package.library());
        match target {
            Some(target) => project::cargo::Unit::on(
                &package,
                target,
                project::cargo::Mode::Build,
                Some(platform),
                answers,
            )
            .map(|unit| unit.features().clone()),
            None => Ok(project::cargo::platform(package.directory(), platform)),
        }
    }

    /// The features the application package's Cargo.toml names for its
    /// dependency `alias`; empty when it has no such dependency.
    #[must_use]
    pub fn dependency_features(&self, alias: &str) -> Vec<String> {
        self.entry_package()
            .rust
            .iter()
            .flat_map(|config| config.dependencies.iter())
            .filter(|dependency| dependency.alias.as_str() == alias)
            .flat_map(|dependency| dependency.features.iter().cloned())
            .collect()
    }

    /// What native code sees of the marked modules, when the crate root is
    /// native Rust (D501): a save that changes it needs a new native build.
    /// A marked root's `main` is the program's, so a save that changes what
    /// its native modules see restarts it as any new native build does.
    #[must_use]
    pub fn island_shape(&self) -> Option<super::island::Shape> {
        self.entry_package().native_root()?;
        self.island_shadow_for(None).map(|shadow| shadow.shape)
    }

    /// The generated files that stand for the marked modules in a shadow
    /// crate with trampolines, each trampoline's body only for a function the
    /// last check recorded native code naming (`package::called`, #1807).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn island_shadow(&self) -> Option<super::island::Shadow> {
        let called = super::called::kept_in(&self.rawr_directory());
        self.island_shadow_for(called.as_ref())
    }

    /// The marked functions native code can see and can't call through
    /// rawr yet, as rustc reports the errors of one check: what stops a
    /// shadow crate's build before anything is built.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[must_use]
    pub fn island_refusal(&self) -> Option<super::Error> {
        let shadow = self.island_shadow()?;
        super::island::refusal(shadow.refused).map(super::Error::import_diagnostic)
    }

    /// The shadow files with the bodies of the functions in `called`, or of
    /// all of them. A type the last check found native code holding but
    /// never opening is the handle of the program value (D961), in the
    /// shape too.
    fn island_shadow_for(
        &self,
        called: Option<&std::collections::BTreeSet<String>>,
    ) -> Option<super::island::Shadow> {
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        let opaque = super::called::opaque_in(&self.rawr_directory());
        #[cfg(not(all(feature = "rust-import", not(target_arch = "wasm32"))))]
        let opaque = None;
        let (module_root, sources) = self.island_sources()?;
        Some(super::island::shadow(
            module_root,
            sources.map(|(source, unit)| {
                (source.modules(), source.path(), source.text(), unit.items())
            }),
            self.native_root_items(),
            &self.entry_package().below,
            called,
            opaque.as_ref(),
        ))
    }

    /// The directory of the crate root, and the marked sources the shadow
    /// crate stands trampolines for, when it stands any
    /// ([`Package::has_trampolines`]): every marked source of the entry
    /// package but a native root's and its bridges' Rawr texts, which hold
    /// only their `mod` declarations.
    fn island_sources(
        &self,
    ) -> Option<(&Path, impl Iterator<Item = (&source::Source, &parse::Unit)>)> {
        let entry = self.entry_package();
        if !entry.has_trampolines() {
            return None;
        }
        let root = entry.native_root().map(RustModule::path);
        let module_root = root.unwrap_or(self.entry_source().path()).parent()?;
        let sources = self.parsed_units().filter(move |(source, _)| {
            source.package() == entry.name()
                && !(source.modules().is_empty() && Some(source.path()) == root)
                && !entry.is_bridge(source.modules())
        });
        Some((module_root, sources))
    }

    /// The `use` declarations of the native crate root, which name marked
    /// types by other paths, as `pub use theme::Theme;` does.
    fn native_root_items(&self) -> &[rawr_runtime::item::Parsed] {
        self.entry_package()
            .native_root
            .as_ref()
            .map_or(&[], |root| &root.uses)
    }

    /// Each other path the program names a module whose items its runner
    /// binds by, with the path they are bound at (D1123.1): the entry
    /// package's prepared modules' spellings through its dependencies'
    /// re-exports.
    #[cfg(feature = "rust-import")]
    pub(crate) fn crate_source_spellings(&self) -> &[(Box<str>, Box<str>)] {
        &self.entry_package().crate_source_spellings
    }

    /// The marked statics that marked code reads as native code's items, by
    /// their paths from the crate root (`island::native_statics`); none
    /// when the shadow crate stands no trampolines.
    #[cfg(feature = "rust-import")]
    pub(crate) fn native_statics(&self) -> Vec<Vec<ImmutableString>> {
        let Some((_, sources)) = self.island_sources() else {
            return Vec::new();
        };
        super::island::native_statics(
            sources.map(|(source, unit)| (source.modules(), source.text(), unit.items())),
            self.native_root_items(),
            &self.entry_package().below,
        )
    }

    /// Whether the crate root is native Rust whose marked modules rawr
    /// interprets (D501): only then does rawr's copy of the crate declare a
    /// stand-in for a marked type native code holds as a trait object.
    #[cfg(feature = "rust-import")]
    pub(crate) fn native_root(&self) -> bool {
        self.entry_package().native_root().is_some()
    }

    /// The marked types the runner holds as their mirrors in rawr's copy
    /// of the crate where a crate's generic takes one (`island::mirrors`,
    /// #1249); none when the shadow crate stands no trampolines.
    #[cfg(feature = "rust-import")]
    pub(crate) fn island_mirrors(&self) -> Vec<Vec<ImmutableString>> {
        let Some((_, sources)) = self.island_sources() else {
            return Vec::new();
        };
        super::island::mirrors(
            sources.map(|(source, unit)| (source.modules(), source.text(), unit.items())),
            self.native_root_items(),
            &self.entry_package().below,
        )
    }

    /// Every source with its parse.
    pub(crate) fn parsed_units(&self) -> impl Iterator<Item = (&source::Source, &parse::Unit)> {
        self.units
            .iter()
            .map(|unit| (&self.sources[unit.source.index()], &unit.parsed))
    }

    /// This graph as a layer reads its facts: each source loading parsed,
    /// and what the entry package's manifest declares.
    #[must_use]
    pub fn loaded(&self) -> rawr_resolve::layer::Loaded<'_> {
        let sources = self
            .parsed_sources()
            .map(|(source, items)| rawr_resolve::layer::Source {
                path: source.path(),
                modules: source.modules(),
                text: source.text(),
                diagnostic: source.diagnostic(),
                items,
            })
            .collect();
        rawr_resolve::layer::Loaded::new(
            sources,
            self.declares_rust_import(),
            self.entry_package().is_script(),
        )
    }

    /// Every source with its items, as loading parsed them.
    pub(crate) fn parsed_sources(
        &self,
    ) -> impl Iterator<Item = (&source::Source, &[rawr_runtime::item::Parsed])> {
        self.units
            .iter()
            .map(|unit| (&self.sources[unit.source.index()], unit.parsed.items()))
    }

    /// Each item whose kept expansion is of its text before an edit: rustc
    /// expands it again, and the expansion's source changes in place, so an
    /// edit that changes only the expansion's bodies is a body edit (#1040).
    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    #[must_use]
    pub fn stale_expansions(&self) -> &[rawr_import_vocabulary::expand::Item] {
        &self.stale
    }

    /// The kept expansion sources loading and expanding the graph read so
    /// far, which the graph then names none of.
    #[cfg(feature = "rust-import")]
    pub(crate) fn take_named(&mut self) -> rawr_import_vocabulary::expand::kept::Named {
        std::mem::take(&mut self.named)
    }

    /// Each crate derive whose expansion was loaded beside its item, by the
    /// derive's source and span as written: the macro it came from and the
    /// helper attributes it declares.
    pub(crate) fn expanded(&self) -> rawr_resolve::derive::Expanded {
        self.expanded
            .iter()
            .map(|(&(source, span), loaded)| {
                (
                    (
                        rawr_runtime::program::source::Id::from_index(source.index()),
                        span,
                    ),
                    loaded.clone(),
                )
            })
            .collect()
    }

    /// Whether this is a host's one in-memory file, which no manifest's
    /// extern prelude bounds.
    pub(crate) const fn hosted(&self) -> bool {
        self.hosted
    }

    #[allow(dead_code)]
    pub(crate) fn into_parts(self) -> Parts {
        (
            self.packages,
            self.sources.into_boxed_slice(),
            self.units.into_boxed_slice(),
            self.entry_package,
            self.entry_source,
        )
    }

    pub(crate) fn diagnostic_sources(&self) -> Box<[diagnostic::Source]> {
        self.sources
            .iter()
            .map(|source| source.diagnostic().clone())
            .collect()
    }
}

/// The package root of a source file target: its directory, or for
/// `src/<file>.rs` of a Cargo package, the directory holding
/// `Cargo.toml`, as project discovery chooses. A file with a frontmatter
/// block is a script wherever it sits, as cargo reads it (D608 point 6),
/// so its root is its directory.
fn file_root(source: &Path, text: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let parent = source
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    if rawr_runtime::frontmatter::is_script(text) {
        return parent;
    }
    parent
        .parent()
        .filter(|root| {
            parent.file_name() == Some(std::ffi::OsStr::new("src"))
                && exists(&root.join("Cargo.toml"))
        })
        .map_or(parent.clone(), Path::to_path_buf)
}

/// The package root of a runner snapshot's `entry`: the nearest directory
/// above it whose `Cargo.toml` the snapshot holds, as its parent's graph
/// read that package, else [`file_root`]'s.
fn snapshot_root(entry: &Path, snapshot: &super::snapshot::Snapshot) -> PathBuf {
    let text = snapshot.read(entry).unwrap_or_default();
    if !rawr_runtime::frontmatter::is_script(text)
        && let Some(root) = entry
            .ancestors()
            .skip(1)
            .find(|directory| snapshot.read(&directory.join("Cargo.toml")).is_some())
    {
        return root.to_path_buf();
    }
    file_root(entry, text, |manifest| snapshot.read(manifest).is_some())
}

struct Builder<'a> {
    engine: &'a Engine,
    /// What Cargo answered, lent by the load's caller.
    answers: &'a mut project::cargo::Answers,
    cells: Option<&'a super::Cells>,
    /// Whether the load reads the crate sources a dependency runs from.
    reads_crate_sources: bool,
    /// A generation's parses, read and never written (`load_snapshot_reading`).
    parses: Option<&'a super::Parses>,
    snapshot: Option<&'a super::snapshot::Snapshot>,
    /// The entry source's parse, when the caller already has it, with the
    /// configuration it was parsed with.
    entry: Option<(rawr_runtime::parse::Unit, rawr_runtime::features::Enabled)>,
    evidence: Vec<diagnostic::Source>,
    sources: Vec<source::Source>,
    units: Vec<Unit>,
    packages: Vec<Package>,
    module_targets: BTreeMap<PathBuf, error::Label>,
    /// The directory whose files a module's `mod name;` items name, where
    /// it is not the one its path gives: a module `#[path]` puts in a file
    /// owns that file's directory, as a `mod.rs` does (#605). Keyed by the
    /// directory the module's path gives.
    module_directories: BTreeMap<PathBuf, PathBuf>,
    active_modules: Vec<PathBuf>,
    /// The program's own macros of the modules around the one being
    /// loaded that are in its textual scope: those defined before its
    /// `mod` item, which a call where an item goes may name.
    inherited: Vec<rawr_runtime::Shared<rawr_runtime::macro_rules::Rules>>,
    /// Those macros' definitions as written, which a native module's
    /// copy is built with.
    inherited_text: Vec<ImmutableString>,
    expanded: BTreeMap<(source::Id, Span), rawr_resolve::derive::Loaded>,
    #[cfg(feature = "rust-import")]
    stale: Vec<rawr_import_vocabulary::expand::Item>,
    /// The kept expansion sources the load read (`load_expansion`).
    #[cfg(feature = "rust-import")]
    named: rawr_import_vocabulary::expand::kept::Named,
    /// What a runner's earlier compiles ran from source, which its load
    /// runs from source too (D1165.1).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    carried: Option<&'a super::crate_source::Carried>,
    /// The carrier of the running build a runner's load is for, which a
    /// crate type's first use is read against (D1187.5).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    carrier: Option<&'a rawr_import_model::runner::manifest::Carrier>,
    /// How each module source was loaded, which a kept load patches its
    /// text by (`kept`).
    modules: BTreeMap<source::Id, Loaded>,
    /// The load is of a host's one in-memory file ([`Graph::load_parsed`]).
    hosted: bool,
}

/// How the load read one module source: the key its module is told apart
/// by (an inline module shares its file's path), its evidence's place in
/// the load's evidence, and the macros around it it was parsed with. A
/// runner's kept load reads it (`kept`).
#[derive(Clone)]
#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
struct Loaded {
    key: PathBuf,
    evidence: usize,
    inherited: Vec<rawr_runtime::Shared<rawr_runtime::macro_rules::Rules>>,
    inherited_text: Vec<ImmutableString>,
}

impl Loaded {
    const fn new(
        key: PathBuf,
        evidence: usize,
        inherited: Vec<rawr_runtime::Shared<rawr_runtime::macro_rules::Rules>>,
        inherited_text: Vec<ImmutableString>,
    ) -> Self {
        Self {
            key,
            evidence,
            inherited,
            inherited_text,
        }
    }
}

struct Request {
    root: PathBuf,
    source: PathBuf,
    /// The package, as Cargo describes it, when discovery asked.
    package: Option<project::cargo::Package>,
}

impl<'a> Builder<'a> {
    fn new(engine: &'a Engine, answers: &'a mut project::cargo::Answers) -> Self {
        Self {
            engine,
            answers,
            cells: None,
            reads_crate_sources: true,
            parses: None,
            snapshot: None,
            entry: None,
            evidence: Vec::new(),
            sources: Vec::new(),
            units: Vec::new(),
            packages: Vec::new(),
            module_targets: BTreeMap::new(),
            module_directories: BTreeMap::new(),
            active_modules: Vec::new(),
            inherited: Vec::new(),
            inherited_text: Vec::new(),
            expanded: BTreeMap::new(),
            #[cfg(feature = "rust-import")]
            stale: Vec::new(),
            #[cfg(feature = "rust-import")]
            named: rawr_import_vocabulary::expand::kept::Named::default(),
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            carried: None,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            carrier: None,
            modules: BTreeMap::new(),
            hosted: false,
        }
    }

    fn from_snapshot(
        engine: &'a Engine,
        snapshot: &'a super::snapshot::Snapshot,
        answers: &'a mut project::cargo::Answers,
    ) -> Self {
        let mut builder = Self::new(engine, answers);
        builder.snapshot = Some(snapshot);
        builder
    }

    fn load(mut self, target: &project::Target) -> Result<Graph, Error> {
        LOADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let request = match target {
            project::Target::File(source) => Request {
                root: file_root(source.path(), source.text(), |manifest| manifest.is_file()),
                source: source.path().to_path_buf(),
                package: None,
            },
            project::Target::Project(project) => Request {
                root: project.root().as_path().to_path_buf(),
                source: project.source().path().to_path_buf(),
                package: project.package().cloned(),
            },
        };
        let entry_package = self.load_package(request)?;
        if self.reads_crate_sources {
            self.load_crate_sources(entry_package, None)?;
        }
        let entry_source = self.packages[entry_package.0].source;
        Ok(Graph {
            packages: self.packages.into_boxed_slice(),
            sources: self.sources,
            units: self.units,
            entry_package,
            entry_source,
            expanded: self.expanded,
            #[cfg(feature = "rust-import")]
            stale: self.stale,
            #[cfg(feature = "rust-import")]
            unexpanded: Vec::new(),
            #[cfg(feature = "rust-import")]
            named: self.named,
            hosted: false,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            rawr: None,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            crate_program: CrateProgram::default(),
        })
    }

    fn load_snapshot(mut self) -> Result<Graph, Error> {
        let entry_package = self.load_snapshot_program()?;
        self.finish(entry_package)
    }

    /// The snapshot's entry package, its program's own sources loaded and
    /// no crate module run from source yet.
    fn load_snapshot_program(&mut self) -> Result<Id, Error> {
        let snapshot = self
            .snapshot
            .expect("snapshot builder retains its immutable input");
        let entry = snapshot.entry().to_path_buf();
        let request = Request {
            root: snapshot_root(&entry, snapshot),
            source: entry,
            package: None,
        };
        self.load_package(request)
    }

    /// The graph of the entry package its program's sources were loaded
    /// for, with the crate modules it runs from source.
    fn finish(self, entry_package: Id) -> Result<Graph, Error> {
        self.finish_listed(entry_package, None)
            .map(|(graph, _)| graph)
    }

    /// [`Self::finish`], the crate modules `previous`'s when what it found
    /// them from holds, with the list of them for the next load.
    fn finish_listed(
        mut self,
        entry_package: Id,
        previous: Option<&listed::Listed>,
    ) -> Result<(Graph, Option<listed::Listed>), Error> {
        let listed = self.load_crate_sources(entry_package, previous)?;
        let entry_source = self.packages[entry_package.0].source;
        let hosted = self.hosted;
        let graph = Graph {
            packages: self.packages.into_boxed_slice(),
            sources: self.sources,
            units: self.units,
            entry_package,
            entry_source,
            expanded: self.expanded,
            #[cfg(feature = "rust-import")]
            stale: self.stale,
            #[cfg(feature = "rust-import")]
            unexpanded: Vec::new(),
            #[cfg(feature = "rust-import")]
            named: self.named,
            hosted,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            rawr: None,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            crate_program: CrateProgram::default(),
        };
        Ok((graph, listed))
    }

    fn load_package(&mut self, request: Request) -> Result<Id, Error> {
        let root = self.canonical_directory(request.root)?;
        let canonical = self.canonical_source(request.source.clone(), &root, None)?;
        let text = self.read_to_string(&canonical).map_err(|source| {
            Error::resource(
                self.evidence.clone(),
                error::resource_message("read Rawr source", canonical.clone(), &source),
                source,
                None,
            )
        })?;
        // A script's manifest is its frontmatter, wherever it sits, and its
        // package lives in rawr's area for scripts (D608 point 6).
        let script = rawr_runtime::frontmatter::is_script(&text);
        let cargo = if script {
            self.script_cargo(&canonical, &text)?
        } else {
            self.load_cargo(&root)?
        };
        let package_root = if script {
            manifest::script::directory(&canonical)
        } else {
            root.clone()
        };
        // The package and the target it runs, as Cargo describes them. A
        // script's package is its expanded manifest in rawr's area, which
        // Cargo reads when there are tables to decide.
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        if let Some((cargo, _)) = &cargo
            && request.package.is_none()
            && script
            && self.snapshot.is_none()
            && !cargo.targets.is_empty()
        {
            manifest::script::materialize(cargo)
                .map_err(|reason| Error::import(super::import::Error::Lock(reason.into())))?;
        }
        // The entry's workspace is kept for the lowering; another package's
        // is asked only when discovery did not describe it.
        let workspace = match (&request.package, &cargo) {
            (_, Some((cargo, _))) if self.packages.is_empty() => self.workspace(&cargo.path),
            (None, Some((cargo, _))) => self.workspace(&cargo.path),
            _ => None,
        };
        let described = match (request.package, &cargo) {
            (Some(package), _) => Some(package),
            (None, Some((cargo, _))) => workspace
                .as_ref()
                .and_then(|workspace| workspace.package(&cargo.path).cloned()),
            (None, None) => None,
        };
        let workspace = workspace.filter(|_| self.packages.is_empty());
        let target = described
            .as_ref()
            .and_then(|package| package.target_at(&canonical).cloned());
        let library = target.as_ref().map_or_else(
            || {
                request
                    .source
                    .file_name()
                    .is_some_and(|name| name == "lib.rs")
            },
            |target| target.kind() == project::cargo::Kind::Library,
        );
        // The entry crate of a test build is the test harness `cargo test`
        // builds; its dependencies build as they always do.
        let mode = if self.packages.is_empty()
            && (self.engine.test()
                || self
                    .snapshot
                    .is_some_and(|snapshot| snapshot.features().test()))
        {
            project::cargo::Mode::Test
        } else {
            project::cargo::Mode::Build
        };
        let (cargo, unit) = match cargo {
            Some((cargo, evidence)) => {
                let (cargo, unit) =
                    self.on_host(cargo, &evidence, described.as_ref(), target.as_ref(), mode)?;
                (Some((cargo, evidence)), unit)
            }
            None => (None, None),
        };
        let panic = unit
            .as_ref()
            .map_or_else(project::cargo::Panic::default, project::cargo::Unit::panic);
        // A runner's snapshot asks no Cargo: its entry package has the
        // features the parent's Cargo enabled, which the snapshot carries.
        let features = match (unit, self.snapshot) {
            (Some(unit), _) => unit.features().clone(),
            (None, Some(snapshot)) if self.packages.is_empty() => snapshot.features().clone(),
            (None, _) => project::cargo::outside_package(),
        };
        // An engine set to build tests builds the entry crate as `rustc
        // --test` builds the crate `cargo test` tests; its dependencies
        // build as they always do.
        let features = if self.engine.test() && self.packages.is_empty() {
            features.tested()
        } else {
            features
        };
        // The crate name rustc gives this target, so item paths read as
        // Rust's do. A file outside a Cargo package is `main`.
        let name: ImmutableString = match (&target, &cargo) {
            (Some(target), _) => target.crate_name().into(),
            (None, Some((cargo, _))) if library => cargo.crate_name.as_str().into(),
            (None, Some((cargo, _))) => cargo.package.replace('-', "_").into(),
            (None, None) => "main".into(),
        };
        let package = Id::from_index(self.packages.len());
        self.packages.push(Package {
            id: package,
            name: name.clone(),
            root: package_root,
            source: source::Id::from_index(0),
            rust_modules: Vec::new(),
            native_root: None,
            bin: None,
            entry: None,
            cargo: None,
            rust: None,
            panic,
            features,
            library,
            target: target.clone(),
            workspace,
            script,
            re_exports: Vec::new(),
            marked_uses: false,
            below: super::island::Below::new(),
            crate_sources: Vec::new(),
            crate_source_roots: roots::Roots::default(),
            crate_source_demand: Vec::new(),
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            crate_source_called: Vec::new(),
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            crate_source_natives: Vec::new(),
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            crate_source_unincluded: BTreeMap::new(),
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            crate_source_reached: BTreeMap::new(),
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            crate_source_seeds: None,
            crate_source_records: None,
            crate_source_refusals: None,
            crate_source_refused: None,
            crate_source_spellings: Vec::new(),
            crate_source_respellings: BTreeMap::new(),
            crate_source_routes: BTreeMap::new(),
            crate_source_held_calls: Vec::new(),
            crate_source_objected: Vec::new(),
            crate_source_sourced: BTreeMap::new(),
        });

        let module_root = request
            .source
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| root.clone());
        // A library beside a binary whose tree has no marked module runs
        // from that binary, as `cargo run` does: its `main` is the program's.
        let bin = if library && !script && cargo.is_some() {
            let path = match &described {
                Some(package) => package
                    .run_binary()
                    .map(|binary| binary.path().to_path_buf()),
                None => Some(module_root.join("main.rs")),
            };
            match path {
                Some(path) => self.bin_root(package, &root, &module_root, path)?,
                None => None,
            }
        } else {
            None
        };
        let has_bin = bin.is_some();
        self.packages[package.0].bin = bin.map(|root| Bin {
            root,
            modules: Vec::new(),
        });
        // An unmarked root that declares a marked module is native Rust
        // (D501): Rawr reads only its `mod` declarations, as the root of the
        // marked modules, and the native build compiles the rest.
        let marked = rawr_resolve::project::is_marked(&text);
        let read = if !marked && self.reaches_marked(package, &module_root, &text).is_some() {
            let declarations =
                super::island::root_text(&text, has_bin, &self.packages[package.0].features);
            // A `use` Rawr can't parse names nothing marked: the native
            // build reads it.
            let uses = self
                .engine
                .parse_unit_with(
                    &rawr_resolve::project::polyglot::uses_text(&text),
                    &self.packages[package.0].features,
                )
                .map(|unit| unit.items().into())
                .unwrap_or_default();
            self.packages[package.0].native_root = Some(NativeRoot {
                module: RustModule {
                    modules: Box::default(),
                    path: canonical,
                    text,
                    macros: Box::default(),
                },
                marked: Box::default(),
                bridges: Vec::new(),
                uses,
            });
            declarations
        } else {
            self.packages[package.0].entry =
                super::entry::attribute(&text).map(String::into_boxed_str);
            text
        };
        let root_source = self.load_module(
            package,
            &name,
            &root,
            &module_root,
            Box::default(),
            request.source,
            None,
            Some(read),
        )?;
        self.packages[package.0].source = root_source;
        if let Some(root) = &self.packages[package.0].native_root {
            let marked = self.sources[root_source.index()..]
                .iter()
                .filter(|source| {
                    source.package() == name.as_str()
                        && !source.modules().is_empty()
                        && !root
                            .bridges
                            .iter()
                            .any(|bridge| **bridge == *source.modules())
                })
                .map(|source| Box::from(source.modules()))
                .collect();
            if let Some(root) = &mut self.packages[package.0].native_root {
                root.marked = marked;
            }
        }
        if !library && !script && cargo.is_some() {
            let library = match &described {
                Some(package) => package
                    .library()
                    .map(|library| library.path().to_path_buf()),
                None => Some(module_root.join("lib.rs")),
            };
            if let Some(library) = library {
                self.check_one_marked_tree(package, &root, &module_root, library)?;
            }
        }
        if has_bin && marked {
            return Err(self.marked_library_root(package));
        }
        if let Some(bin) = &self.packages[package.0].bin {
            let (path, text) = (bin.root.path.clone(), bin.root.text.clone());
            // A binary's modules are beside its root, as `src/bin/` holds
            // a binary's there.
            let bin_root = path.parent().unwrap_or(&module_root).to_path_buf();
            self.load_rust_children(
                package,
                Tree::Bin,
                &root,
                &bin_root,
                &[],
                &path,
                &text,
                Declared::All,
            )?;
        }
        if let Some(cargo) = cargo {
            // A binary reaches its package's library by the library's crate
            // name, as a dependency Cargo builds before it (#1164).
            let own_library = !library
                && !script
                && match &described {
                    Some(package) => package.library().is_some(),
                    None => cargo
                        .0
                        .library
                        .as_deref()
                        .is_some_and(|path| self.is_file(path)),
                };
            self.attach_cargo(package, cargo, own_library);
        }
        self.find_marked_uses(package);
        Ok(package)
    }

    /// Each crate module whose generic items rawr reads from the crate's
    /// source (`crate_source`), as a module of `package`'s: the crate's file
    /// with only those items, at their places. A module of a crate that is
    /// no path dependency of the package, or whose file is missing, is left
    /// to the crate's native build. The modules are `previous`'s when what
    /// it found them from holds (`listed`), and the result lists them for
    /// the next load.
    fn load_crate_sources(
        &mut self,
        package: Id,
        previous: Option<&listed::Listed>,
    ) -> Result<Option<listed::Listed>, Error> {
        made::begin();
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        let _load = super::crate_source::located::Load::begin();
        let finding = rawr_runtime::Instant::now();
        // The items of crate modules run from source that failed where no
        // seed included them, which their modules' texts leave out.
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        let mut failed = BTreeMap::new();
        // Those its checks found too (D1120.2), kept in a Cargo package's
        // Rawr directory.
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        let (modules, prepared, included, seeds) = match &self.packages[package.0].cargo {
            Some(cargo) => {
                let rawr = rawr_location::rawr_directory_here(&self.packages[package.0].root);
                let name = &self.packages[package.0].name;
                let key = program_key(&self.sources, name);
                rawr_import_model::progress::hook::phase("reading crate sources");
                // The concrete items the linked crates' generic bodies
                // name, which the runner is prepared with from the first
                // start (D1120.5).
                let program = super::crate_source::interpreted::Program::own(
                    &cargo.path,
                    &self.sources,
                    name,
                );
                let dependencies = self.packages[package.0]
                    .rust
                    .as_ref()
                    .map(|config| config.dependencies.as_ref())
                    .unwrap_or_default();
                let path_dependencies = dependencies
                    .iter()
                    .filter(|dependency| {
                        matches!(dependency.source, manifest::rust::Source::Path(_))
                    })
                    .map(|dependency| dependency.alias.clone())
                    .collect::<Vec<_>>();
                let linked = super::crate_source::linked::linked_in(
                    &rawr,
                    &key,
                    Some(&program),
                    !dependencies.is_empty(),
                    &path_dependencies,
                );
                rawr_import_model::progress::hook::phase("computing reachable items");
                let prepared = super::crate_source::prepared::prepared(&program, &linked);
                // A runner binds the program its check bound, with that
                // check's refusals, which its snapshot holds.
                let prepared = match self.snapshot {
                    Some(snapshot) => {
                        super::crate_source::prepared::refused_as_checked(prepared, |directory| {
                            snapshot.files_in(
                                &std::fs::canonicalize(directory)
                                    .unwrap_or_else(|_| directory.to_path_buf()),
                            )
                        })
                    }
                    None => prepared,
                };
                // Those its checks found, with what the instances they
                // found include from source (D1130.1).
                let items = program_items(&self.sources, name);
                // A runner reads the records its check read, which its
                // snapshot carries, as a prebuilt rawr of a digest of its
                // own; a check reads its own build's (D1140).
                let records_file = super::crate_source::records_path(&rawr);
                let records = match self.snapshot {
                    Some(snapshot) => snapshot.read(&records_file).unwrap_or_default().to_owned(),
                    None => super::crate_source::records_read(&rawr),
                };
                // With what the runner's earlier compiles ran from source,
                // so a crate type a live value holds stays in the
                // generation when the program stops naming it (D1165.1).
                let carried = self.carried.cloned().unwrap_or_default();
                let mut seeds = super::crate_source::seeds_carrying(&records, &items, &carried);
                // A runner's compile opens each crate type its program's
                // calls first use, which its build holds no native type
                // for, as it loads, from what the calls read rather than by
                // a round that fails at them (D1187.5). A check, which has
                // no running build to be resident in, finds them by its
                // rounds.
                let mut sourced = BTreeMap::new();
                if self.snapshot.is_some() {
                    let called = program_sources(&self.sources, name)
                        .flat_map(|source| {
                            super::rust::called_crate_paths(source.text(), |first| {
                                dependencies
                                    .iter()
                                    .any(|dependency| dependency.alias.as_str() == first)
                            })
                        })
                        .collect::<Vec<_>>();
                    let (first, found) = super::crate_source::interpreted::first_used_types_sourced(
                        &program,
                        &called,
                        self.engine.host_registry(),
                        self.carrier,
                        super::crate_source::interpreted::indexes,
                    );
                    sourced = found.into_iter().collect();
                    for seed in first {
                        if !seeds.contains(&seed) {
                            seeds.push(seed);
                        }
                    }
                }
                failed = super::crate_source::failed_in(&records);
                let modules = super::crate_source::modules_of(&seeds);
                self.packages[package.0].crate_source_records =
                    (!records.is_empty()).then_some((records_file, records));
                self.packages[package.0].crate_source_sourced = sourced;
                let super::crate_source::Inclusions {
                    names: included,
                    natives,
                    unincluded,
                } = prepared.included_for(
                    seeds
                        .iter()
                        .map(|(seed, module)| (seed.as_str(), &module[..])),
                );
                self.packages[package.0].crate_source_natives = natives;
                self.packages[package.0].crate_source_unincluded = unincluded;
                self.packages[package.0].crate_source_reached.clear();
                if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
                    eprintln!(
                        "rawr: {} seeds include {} names in {} modules",
                        seeds.len(),
                        included
                            .values()
                            .map(std::collections::BTreeSet::len)
                            .sum::<usize>(),
                        included.len()
                    );
                }
                self.packages[package.0].crate_source_seeds = Some(CrateSourceSeeds {
                    rawr: rawr.clone(),
                    items,
                    carried,
                    seeds: seeds.clone(),
                });
                (modules, prepared, included, seeds)
            }
            None => (Vec::new(), Default::default(), BTreeMap::new(), Vec::new()),
        };
        #[cfg(not(all(feature = "rust-import", not(target_arch = "wasm32"))))]
        let (modules, prepared, included, seeds) = (
            Vec::<Box<[ImmutableString]>>::new(),
            std::sync::Arc::<super::crate_source::Prepared>::default(),
            BTreeMap::<Box<[ImmutableString]>, std::collections::BTreeSet<String>>::new(),
            Vec::<listed::Seed>::new(),
        );
        self.packages[package.0].crate_source_demand = prepared
            .paths
            .iter()
            .map(|path| Box::from(path.as_str()))
            .collect();
        self.packages[package.0]
            .crate_source_refusals
            .clone_from(&prepared.refusals);
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        self.packages[package.0]
            .crate_source_called
            .clone_from(&prepared.called);
        // By its canonical path, as a snapshot names a file (D1120.4).
        self.packages[package.0].crate_source_refused = prepared
            .refusals
            .clone()
            .zip(prepared.refused_text.clone())
            .map(|(path, text)| (std::fs::canonicalize(&path).unwrap_or(path), text));
        self.packages[package.0].crate_source_spellings = prepared
            .spellings
            .iter()
            .map(|(spelled, bound)| (Box::from(spelled.as_str()), Box::from(bound.as_str())))
            .collect();
        let respellings = &mut self.packages[package.0].crate_source_respellings;
        respellings.clear();
        for (spelled, bound) in &prepared.spellings {
            respellings
                .entry(Box::from(spelled.as_str()))
                .or_insert_with(|| Box::from(bound.as_str()));
        }
        self.packages[package.0].crate_source_held_calls = prepared
            .held_calls
            .iter()
            .map(|(trait_, owner, member, positions)| {
                (
                    Box::from(trait_.as_str()),
                    Box::from(owner.as_str()),
                    Box::from(member.as_str()),
                    positions.clone().into_boxed_slice(),
                )
            })
            .collect();
        self.packages[package.0].crate_source_objected = prepared
            .objected
            .iter()
            .map(|(owner, trait_)| (Box::from(owner.as_str()), Box::from(trait_.as_str())))
            .collect();
        self.packages[package.0].crate_source_routes = prepared
            .routes
            .iter()
            .map(|(spelled, bound)| (Box::from(spelled.as_str()), Box::from(bound.as_str())))
            .collect();
        // Each opened module's `use`s of functions the build binds only once
        // a seed includes them, none of which does, by the program's path to
        // the module: no check can bind them, so its text leaves them out
        // (#2698).
        let mut unheld_at = BTreeMap::<String, std::collections::BTreeSet<String>>::new();
        for (spelled, (module, name)) in &prepared.sourced {
            if included
                .get(module)
                .is_some_and(|names| names.contains(name))
            {
                continue;
            }
            if let Some((owner, reexported)) = spelled.rsplit_once("::") {
                unheld_at
                    .entry(owner.to_owned())
                    .or_default()
                    .insert(reexported.to_owned());
            }
        }
        let listing = listed::Listing {
            seeds,
            prepared: std::sync::Arc::clone(&prepared),
            dependencies: self.packages[package.0]
                .rust
                .as_ref()
                .map(|config| config.dependencies.clone())
                .unwrap_or_default(),
        };
        let derived = listed::Derived {
            modules,
            prepared: &prepared,
            included,
        };
        let listed = self.list(package, listing, derived, previous);
        let opened = std::sync::Arc::clone(&listed.opened);
        if !opened.is_empty()
            && std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1")
        {
            eprintln!(
                "rawr: the opened modules were {} in {:.1} s",
                if listed.reused {
                    "kept from the last load"
                } else {
                    "found"
                },
                finding.elapsed().as_secs_f64()
            );
        }
        let bindings_before = super::crate_source::bound::written();
        if opened.is_empty() {
            return Ok(Some(listed));
        }
        // Each opened module's parse cell, read ahead of the loads below,
        // which read them in this order.
        if let Some(cells) = self.cells {
            cells.read_ahead(opened.iter().map(|opening| opening.found.file.clone()));
        }
        let (name, root) = {
            let package = &self.packages[package.0];
            (package.name.clone(), package.root.clone())
        };
        // The impls of the types the opened modules bind that have no
        // binding, by the crate that defines each type and the rule.
        let mut unbound = std::collections::BTreeMap::<_, (usize, String)>::new();
        // What every module's text reads of the refusals: an import any
        // module refused is gone from each.
        let refused = made::Key::new("refused").debug(&prepared.refused).finish();
        // A type's derives and concrete trait impls bind once, in the
        // module that defines them (D1158.1): an importing module binds
        // them only when that module isn't opened, the first of them to
        // import it, and only for a type the direct dependencies make
        // nameable (D1158.2).
        let defining = opened
            .iter()
            .filter_map(|opening| opening.at.clone())
            .collect::<std::collections::BTreeSet<_>>();
        let mut claimed = std::collections::BTreeSet::new();
        // By each opened crate module, each module it declares that no
        // other crate names, with the names that one's program module
        // declares: what an instance includes, or its crate module's own
        // items no other path names, of its items that run from source.
        // A prepared one declares none of its items.
        // Each is keyed by its crate's root and its crate module's path,
        // which one crate module has whatever path the program opens it by.
        let mut children_of = BTreeMap::<
            (&[ImmutableString], &[ImmutableString]),
            BTreeMap<String, std::collections::BTreeSet<String>>,
        >::new();
        for child in opened.iter().filter(|child| !child.found.nameable) {
            let Some((name, parent)) = child.found.module.split_last() else {
                continue;
            };
            let declared = if child.from_source {
                let sourced = made::sourced(child.selecting, &child.selected);
                crate::crate_source::generic::from_source_items(&child.selected)
                    .into_iter()
                    .filter(|item| child.reached.contains(item) || sourced.contains(item))
                    .collect()
            } else {
                std::collections::BTreeSet::new()
            };
            children_of
                .entry((&child.found.root, parent))
                .or_default()
                .insert(name.to_string(), declared);
        }
        for opening in opened.iter() {
            let listed::Opening {
                path,
                found,
                text,
                selecting,
                selected,
                from_source: kept,
                bound,
                at,
                refusing,
                reached: included,
                ..
            } = opening;
            let kept = *kept;
            let imported = found
                .imported
                .iter()
                .filter(|derived| {
                    !at.as_ref()
                        .is_some_and(|at| prepared.refused(at, derived.name()))
                })
                .filter(|derived| prepared.imports_derived(derived, &defining, &mut claimed))
                .cloned()
                .collect::<Vec<_>>();
            for derived in &imported {
                let krate = derived
                    .defined()
                    .and_then(|(module, _)| module.first().cloned())
                    .unwrap_or_default();
                for (header, rule) in derived.excluded() {
                    let (count, first) = unbound.entry((krate.clone(), *rule)).or_default();
                    if *count == 0 {
                        *first = format!("`impl {header}` in `{}`", path.join("::"));
                    }
                    *count += 1;
                }
            }
            // The module's generic impls at the instances the
            // configuration fixes (D1130.2).
            let mut instances = at
                .as_ref()
                .and_then(|at| prepared.instances.get(at))
                .cloned()
                .unwrap_or_default();
            // The structural bindings of a type's members its check refused,
            // each keyed by the type, a `.` and the member (D1157.2).
            for refused in refusing
                .as_ref()
                .and_then(|module| prepared.refused.get(module))
                .into_iter()
                .flatten()
            {
                if let Some((ty, member)) = refused.split_once('.') {
                    instances
                        .entry(format!("{}{ty}", super::crate_source::bound::REFUSED))
                        .or_default()
                        .insert(vec![(member.to_owned(), String::new())]);
                }
            }
            let file = found.file.clone();
            let bindings = if self.snapshot.is_some() {
                super::crate_source::generic::Bindings::Left
            } else {
                super::crate_source::generic::Bindings::Written
            };
            // A module whose items the program names at its parent's path
            // stands for that path.
            let mounted = found.mount.is_some();
            let nameable = found.nameable;
            let kept_path = path.clone();
            let mut children = children_of
                .get(&(&*found.root, &*found.module))
                .cloned()
                .unwrap_or_default();
            // A module it declares that no load opened and no route reaches,
            // as iced_core's `widget::element` on a save's first opening of
            // `widget`, declares nothing the program holds.
            // A child a route reaches is that route's, whatever it opened as.
            let routed = |child: &str| {
                found
                    .children
                    .iter()
                    .any(|(routed, _)| routed.as_str() == child)
            };
            children.retain(|child, _| !routed(child));
            if kept {
                for child in crate::crate_source::generic::declared_modules(selected) {
                    if !routed(&child) {
                        children.entry(child).or_default();
                    }
                }
            }
            // The items of a module run from source that failed where no
            // seed included them: its text leaves them out, so a module
            // whose every reached item resolves loads (D1152.4, #2698).
            // One a seed includes now is the program's again, and its
            // failure is the use's that reaches it.
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            let left_out = if kept {
                self.packages[package.0]
                    .crate_source_reached
                    .insert(kept_path.clone(), included.clone());
                failed
                    .get(&kept_path)
                    .map(|names: &std::collections::BTreeSet<String>| {
                        names.difference(included).cloned().collect()
                    })
                    .unwrap_or_default()
            } else {
                std::collections::BTreeSet::new()
            };
            #[cfg(not(all(feature = "rust-import", not(target_arch = "wasm32"))))]
            let left_out = std::collections::BTreeSet::new();
            let path = found
                .mount
                .clone()
                .or_else(|| found.hidden.clone())
                .unwrap_or_else(|| path.clone());
            let joined = |path: &[ImmutableString]| {
                path.iter()
                    .map(ImmutableString::as_str)
                    .collect::<Vec<_>>()
                    .join("::")
            };
            let unheld = [joined(&path), joined(&kept_path)]
                .iter()
                .filter_map(|spelled| unheld_at.get(spelled))
                .flatten()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>();
            // The module's own items no path outside it names, which run
            // from source once it opens (D1152.4); every public one stays
            // native while no instance includes it (D1156.1). It reads the
            // module's text alone, so a check and the runner it builds make
            // one text.
            let sourced = if kept {
                made::sourced(*selecting, selected)
            } else {
                std::collections::BTreeSet::new()
            };
            let inputs = made::ModuleText {
                selected,
                kept,
                included,
                sourced: &sourced,
                failed: &left_out,
                unheld: &unheld,
                bound,
                refusing: refusing.as_deref(),
                prepared: &prepared,
                imported: &imported,
                instances: &instances,
                bindings,
                // A module the program names through a glob of a private
                // ancestor is globbed there (#2904).
                path: nameable.then(|| found.route.as_deref().unwrap_or(&path)),
                reexported: &found.reexported,
                children: &children,
                own: &path,
                root: found.module.is_empty(),
            };
            let making = made::Key::new("made")
                .digest(selecting)
                .digest(&refused)
                .debug(&inputs)
                .finish();
            let made = match made::made(making, || inputs.make()) {
                Ok(made) => made,
                Err(refusal) => return Err(self.held_private_type(&file, selected, &refusal)),
            };
            // Each binding the module's bindings leave out is kept with the
            // configuration's refusals, with why, as a dropped one is: its
            // item binds no more, and a later miss of it can say why.
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            if let (Some(refusals), Some(module)) =
                (&self.packages[package.0].crate_source_refusals, &refusing)
            {
                for (item, reason) in &made.left_out {
                    super::crate_source::prepared::refuse_dropped(refusals, module, item, reason);
                }
            }
            self.packages[package.0]
                .crate_sources
                .push((file.clone(), text.clone()));
            self.packages[package.0]
                .crate_source_roots
                .push(CrateSourceRoot {
                    module: rawr_runtime::naming::name(&path),
                    root: found.root.clone(),
                    path: found.module.clone(),
                    mounted,
                    spelled: found.spelled.clone(),
                    prepared: !kept,
                    kept: kept_path,
                    binds: at.is_some(),
                    bound: refusing.clone(),
                    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
                    demand: made.demand.clone(),
                    externs: found.externs.clone().into_boxed_slice(),
                    children: found.children.clone().into_boxed_slice(),
                    ancestors: found.ancestors.clone().into_boxed_slice(),
                });
            let module_root = file.parent().unwrap_or(&root).to_path_buf();
            self.load_module_text(
                package,
                &name,
                &root,
                &module_root,
                Box::new([rawr_runtime::naming::name(&path)]),
                file.clone(),
                file,
                made.generic.clone(),
                None,
            )?;
        }
        if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
            let written = super::crate_source::bound::written().since(&bindings_before);
            eprintln!(
                "rawr: {} opened modules wrote {} binding functions: {} concrete items named by \
                 path alone, {} trait impl members, {} calls at written types, {} opaque plan \
                 calls and {} structural rows (D1157.2)",
                opened.len(),
                written.all,
                written.concrete(),
                written.trait_members,
                written.instances,
                written.opaque_calls,
                written.structural,
            );
        }
        // One line per crate and rule, in verbose mode, once a process: a
        // crate's types are imported by many of its modules, each of which
        // would name the same impls again, and every load of the program
        // finds them again.
        static REPORTED: std::sync::Mutex<std::collections::BTreeSet<(ImmutableString, &str)>> =
            std::sync::Mutex::new(std::collections::BTreeSet::new());
        if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
            let mut reported = REPORTED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for ((krate, rule), (count, first)) in &unbound {
                if !reported.insert((krate.clone(), *rule)) {
                    continue;
                }
                eprintln!(
                    "rawr: {count} impls of `{krate}`'s types have no binding where a module \
                     imports them, as {first}: {rule}"
                );
            }
        }
        Ok(Some(listed))
    }

    /// The file of the module at `path` of a crate `package` names, the
    /// crate's name first, and the package's path to the root module of
    /// the crate that defines it: `src/a/b.rs` or `src/a/b/mod.rs` under a
    /// path dependency's directory, or the module Cargo's package graph
    /// and the crates' re-exports reach (`crate_source::located`), whose
    /// crate the package reaches by a hidden dependency.
    fn crate_module_file(&self, package: Id, path: &[ImmutableString]) -> Option<CrateModule> {
        let (alias, modules) = path.split_first()?;
        let config = self.packages[package.0].rust.as_ref()?;
        let directory =
            config
                .dependencies
                .iter()
                .find_map(|dependency| match &dependency.source {
                    manifest::rust::Source::Path(directory) if dependency.alias == *alias => {
                        Some(directory.clone())
                    }
                    _ => None,
                });
        let Some(directory) = directory else {
            return self.located_module(package, path);
        };
        let mut file = directory.join("src");
        file.extend(modules.iter().map(ImmutableString::as_str));
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        let imported = self.packages[package.0]
            .cargo
            .as_ref()
            .map(|cargo| super::crate_source::located::imported(&cargo.path, path))
            .unwrap_or_default();
        #[cfg(not(all(feature = "rust-import", not(target_arch = "wasm32"))))]
        let imported = std::sync::Arc::<[super::crate_source::bound::Derived]>::default();
        // A crate the path dependency names by a dependency of its own is
        // in its extern prelude too, as `events` names `parts`.
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        let (
            (mount, route),
            nameable,
            children,
            ancestors,
            (externs, extern_dependencies),
            reexported,
        ) = self.packages[package.0]
            .cargo
            .as_ref()
            .and_then(|cargo| {
                let located = super::crate_source::located::locate(&cargo.path, path)?;
                let externs =
                    super::crate_source::located::externs(&cargo.path, &located.package.id);
                Some((located, externs))
            })
            .map_or(
                (
                    (None, None),
                    true,
                    Vec::new(),
                    Vec::new(),
                    Default::default(),
                    Vec::new(),
                ),
                |(located, externs)| {
                    (
                        (located.mount.clone(), located.route.clone()),
                        located.nameable,
                        located.children.clone(),
                        located.ancestors.clone(),
                        externs,
                        located.reexported.clone(),
                    )
                },
            );
        #[cfg(not(all(feature = "rust-import", not(target_arch = "wasm32"))))]
        let (
            (mount, route),
            nameable,
            children,
            ancestors,
            (externs, extern_dependencies),
            reexported,
        ) = (
            (None, None),
            true,
            Vec::new(),
            Vec::new(),
            (Vec::new(), Vec::new()),
            Vec::new(),
        );
        let found = |file| CrateModule {
            file,
            root: Box::new([alias.clone()]),
            module: modules.into(),
            features: None,
            dependency: None,
            imported: imported.clone(),
            externs: externs.clone(),
            extern_dependencies: extern_dependencies.clone(),
            mount: mount.clone(),
            hidden: None,
            route: route.clone(),
            inline: None,
            spelled: None,
            nameable,
            children: children.clone(),
            ancestors: ancestors.clone(),
            reexported: reexported.clone(),
        };
        let flat = file.with_extension("rs");
        if self.is_file(&flat) {
            return Some(found(flat));
        }
        let nested = file.join("mod.rs");
        // A module the dependency re-exports from a crate of its own, as
        // the fixture's `events::tally` is `parts`' (`located`).
        self.is_file(&nested)
            .then(|| found(nested))
            .or_else(|| self.located_module(package, path))
    }

    /// The module at `path` of a crate `package` names, as Cargo's package
    /// graph and the crates' re-exports reach it (`crate_source::located`),
    /// whose crate the package reaches by a hidden dependency when it has
    /// none of its own.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    fn located_module(&self, package: Id, path: &[ImmutableString]) -> Option<CrateModule> {
        let manifest = self.packages[package.0].cargo.as_ref()?.path.clone();
        let located = super::crate_source::located::locate(&manifest, path)?;
        let alias = located.alias()?;
        let hidden = located.hidden_path();
        // As the crate `path` starts at names it, which is the program's
        // dependency on it, or its hidden one.
        let (first, rest) = path.split_first()?;
        // A module mounted at its parent's path is named as `path` is, as
        // `__rawr_source_iced_widget` for `iced_widget::helpers` where the
        // program has no dependency of its own on `iced_widget`.
        let mount = located.mounted(first);
        let route = located.routed(first);
        let spelled = Some(
            std::iter::once(located.linked(first))
                .chain(rest.iter().cloned())
                .collect(),
        );
        let (externs, extern_dependencies) =
            super::crate_source::located::externs(&manifest, &located.package.id);
        Some(CrateModule {
            dependency: located.dependency(),
            file: located.file.clone(),
            root: Box::new([alias]),
            module: located.module.clone(),
            features: Some(located.features.clone()),
            imported: super::crate_source::located::imported(&manifest, path),
            externs,
            extern_dependencies,
            mount,
            hidden,
            route,
            spelled,
            inline: located.inline.clone(),
            nameable: located.nameable,
            children: located.children.clone(),
            ancestors: located.ancestors.clone(),
            reexported: located.reexported.clone(),
        })
    }

    #[cfg(not(all(feature = "rust-import", not(target_arch = "wasm32"))))]
    #[allow(clippy::unused_self)]
    fn located_module(&self, _package: Id, _path: &[ImmutableString]) -> Option<CrateModule> {
        None
    }

    /// A binary whose tree is marked runs, so a marked module in the tree
    /// of the library beside it would not: an error that names both.
    fn check_one_marked_tree(
        &mut self,
        package: Id,
        root: &Path,
        module_root: &Path,
        library: PathBuf,
    ) -> Result<(), Error> {
        if !self.is_file(&library) {
            return Ok(());
        }
        let Ok(library) = self.canonical_source(library, root, None) else {
            return Ok(());
        };
        let Ok(text) = self.read_to_string(&library) else {
            return Ok(());
        };
        let marked = if rawr_resolve::project::is_marked(&text) {
            Some(library.clone())
        } else {
            self.reaches_marked(package, module_root, &text)
        };
        let Some(marked) = marked else {
            return Ok(());
        };
        let binary = self.sources[self.packages[package.0].source.index()]
            .path()
            .to_path_buf();
        Err(Error::module(
            self.evidence.clone(),
            format!(
                "the binary `{}` has marked modules, and so does the library `{}`: `{}` starts with `// rawr`. \
                 Rawr runs the marked modules of one crate of a package, \
                 the binary's when its tree has one, else the library's. \
                 Remove `// rawr` from the marked files of one of the two trees.",
                binary.display(),
                library.display(),
                marked.display(),
            )
            .into(),
            self.start_label(),
            None,
        ))
    }

    /// The refusal of a from-source item of the crate module in `file`,
    /// whose text is `text`, that uses a private type native code holds
    /// (D1143.1), labelled
    /// at that use in the crate's file.
    fn held_private_type(
        &mut self,
        file: &Path,
        text: &str,
        refusal: &super::crate_source::private::Refusal,
    ) -> Error {
        let named = refusal.ty.rsplit("::").next().unwrap_or(&refusal.ty);
        let end = if text[refusal.at..].starts_with(named) {
            refusal.at + named.len()
        } else {
            refusal.at
        };
        let label = match diagnostic::Source::new(file.to_string_lossy().into_owned(), text) {
            Ok(source) => error::Label {
                source: self.push_evidence(source),
                span: manifest::byte_span(text, refusal.at..end),
            },
            Err(_) => self.start_label(),
        };
        Error::module(
            self.evidence.clone(),
            format!(
                "can't run `{}` from source: the crate's private type `{}` is also used in \
                 compiled code, in {}",
                refusal.item, refusal.ty, refusal.holder,
            )
            .into(),
            label,
            None,
        )
        .noted(
            "only values and references of a private type can pass between compiled code and \
             code run from source",
        )
    }

    /// A marked library root beside a native binary: the binary runs the
    /// program through a native library root only, whose Rawr text holds
    /// the `main` that starts it.
    fn marked_library_root(&self, package: Id) -> Error {
        let package = &self.packages[package.0];
        let library = self.sources[package.source.index()].path();
        let binary = package.bin.as_ref().map_or(library, |bin| bin.root.path());
        Error::module(
            self.evidence.clone(),
            format!(
                "`{}` starts with `// rawr`, and the package's binary `{}` is native. \
                 A native binary runs the marked modules of a native library root, \
                 not yet a marked library root. \
                 Remove `// rawr` from `{}` and mark the modules it declares.",
                library.display(),
                binary.display(),
                library.display(),
            )
            .into(),
            self.start_label(),
            None,
        )
    }

    /// The package's binary root at `path`, the binary `cargo run` runs,
    /// when it is native and its tree reaches no marked module: then the
    /// binary runs the program from the library whose root is in
    /// `module_root`.
    fn bin_root(
        &self,
        package: Id,
        root: &Path,
        module_root: &Path,
        path: PathBuf,
    ) -> Result<Option<RustModule>, Error> {
        if !self.is_file(&path) {
            return Ok(None);
        }
        let canonical = self.canonical_source(path, root, None)?;
        let text = self.read_to_string(&canonical).map_err(|source| {
            Error::resource(
                self.evidence.clone(),
                error::resource_message("read Rust module", canonical.clone(), &source),
                source,
                None,
            )
        })?;
        if rawr_resolve::project::is_marked(&text)
            || self.reaches_marked(package, module_root, &text).is_some()
        {
            return Ok(None);
        }
        Ok(Some(RustModule {
            modules: Box::default(),
            path: canonical,
            text,
            macros: Box::default(),
        }))
    }

    /// The first marked module the native crate root `text` reaches
    /// through its `mod` declarations and those of the native modules it
    /// declares, as project discovery decides, its `cfg`s read under the
    /// features and target options of `package`.
    fn reaches_marked(&self, package: Id, module_root: &Path, text: &str) -> Option<PathBuf> {
        self.reaches_marked_from(package, module_root, &[], text)
    }

    /// The first marked module the native module `modules`, whose text is
    /// `text`, reaches as [`Builder::reaches_marked`] has the root reach one.
    fn reaches_marked_from(
        &self,
        package: Id,
        module_root: &Path,
        modules: &[ImmutableString],
        text: &str,
    ) -> Option<PathBuf> {
        let mut pending = vec![(modules.to_vec(), text.to_owned())];
        let mut seen = std::collections::BTreeSet::new();
        while let Some((modules, text)) = pending.pop() {
            for declaration in rawr_resolve::project::polyglot::declarations(
                &text,
                &self.packages[package.0].features,
            ) {
                if declaration.explicit_path || declaration.disabled {
                    continue;
                }
                let mut child = modules.clone();
                child.extend(declaration.path.iter().map(|name| name.as_str().into()));
                let mut base = module_root.to_path_buf();
                for segment in &child {
                    base.push(segment.as_str());
                }
                let found = [base.with_extension("rs"), base.join("mod.rs")]
                    .into_iter()
                    .filter(|path| self.is_file(path))
                    .collect::<Vec<_>>();
                let [path] = found.as_slice() else {
                    continue;
                };
                if !seen.insert(path.clone()) {
                    continue;
                }
                let Ok(text) = self.read_to_string(path) else {
                    continue;
                };
                if rawr_resolve::project::is_marked(&text) {
                    return Some(path.clone());
                }
                pending.push((child, text));
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn load_module(
        &mut self,
        package: Id,
        package_name: &str,
        package_root: &Path,
        module_root: &Path,
        modules: Box<[ImmutableString]>,
        path: PathBuf,
        declaration: Option<error::Label>,
        read: Option<String>,
    ) -> Result<source::Id, Error> {
        let canonical = self.canonical_source(path, package_root, declaration)?;
        if let Some(position) = self
            .active_modules
            .iter()
            .position(|path| path == &canonical)
        {
            let primary = declaration.unwrap_or_else(|| self.start_label());
            let secondary = self.module_targets.get(&canonical).copied();
            let chain = self.active_modules[position..]
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(" -> ");
            return Err(Error::module(
                self.evidence.clone(),
                format!("file-module cycle: {chain} -> {}", canonical.display()).into(),
                primary,
                secondary,
            ));
        }
        if let Some(previous) = self.module_targets.get(&canonical).copied() {
            let primary = declaration.unwrap_or_else(|| self.start_label());
            return Err(Error::module(
                self.evidence.clone(),
                format!(
                    "more than one module declaration resolves to `{}`",
                    canonical.display()
                )
                .into(),
                primary,
                Some(previous),
            ));
        }

        let text = match read {
            Some(text) => text,
            None => self.read_to_string(&canonical).map_err(|source| {
                Error::resource(
                    self.evidence.clone(),
                    error::resource_message("read Rawr source", canonical.clone(), &source),
                    source,
                    declaration,
                )
            })?,
        };
        self.load_module_text(
            package,
            package_name,
            package_root,
            module_root,
            modules,
            canonical.clone(),
            canonical,
            text,
            declaration,
        )
    }

    /// One module's source `text`, read from `canonical` (`key` tells the
    /// module apart: an inline module shares its file's path), and the
    /// modules it declares.
    #[allow(clippy::too_many_arguments)]
    fn load_module_text(
        &mut self,
        package: Id,
        package_name: &str,
        package_root: &Path,
        module_root: &Path,
        modules: Box<[ImmutableString]>,
        canonical: PathBuf,
        key: PathBuf,
        text: String,
        declaration: Option<error::Label>,
    ) -> Result<source::Id, Error> {
        let id = source::Id::from_index(self.sources.len());
        let mut source = source::Source::new(
            id,
            canonical.clone(),
            package_name.into(),
            modules.clone(),
            text,
        )
        .map_err(Error::diagnostic)?;
        let evidence = self.push_evidence(source.diagnostic().clone());
        let features = &self.packages[package.0].features;
        let entry = self
            .entry
            .take()
            .filter(|(_, parsed)| parsed == features)
            .map(|(unit, _)| unit);
        // A module that may call the macros of the modules around it is
        // parsed with them, and its cell is kept by their texts with its
        // own (D1152.2).
        let inherited = &self.inherited_text;
        let cells = self.cells;
        let place = super::cell::Place::new(&canonical, package_name, &modules);
        let read = || {
            self.parses
                .and_then(|parses| parses.get(&place, source.text(), features, inherited))
        };
        let parse = || {
            rawr_runtime::parser::item::inheriting(&self.inherited, || {
                self.engine.parse_unit_with(source.text(), features)
            })
            .map_err(|error| Error::parse(self.evidence.clone(), evidence, error))
        };
        let parsed = match (entry.or_else(read), cells) {
            (Some(parsed), _) => parsed,
            (None, Some(cells)) => match cells.get(&place, source.text(), features, inherited) {
                Some(parsed) => parsed,
                None => {
                    let parsed = parse()?;
                    cells.parsed(&place, source.text(), features, inherited, &parsed);
                    parsed
                }
            },
            (None, None) => parse()?,
        };
        // The items of the macro calls among the items are on lines laid
        // out after the file's, which the source holds for its reports.
        if !parsed.expansions().is_empty() {
            source.expand(parsed.source().text(), parsed.expansions().into());
            self.evidence[evidence] = source.diagnostic().clone();
        }
        // A block's module is named by its segment
        // (`resolve::block::module_segment`), so that each block's module
        // of a name is a module of its own.
        let ordinals = rawr_resolve::block::ordinals(parsed.items());
        let declarations = parsed
            .items()
            .iter()
            .zip(ordinals)
            .filter_map(|(item, ordinal)| match item {
                item::Parsed::Module(module) => {
                    let segment = rawr_resolve::block::module_segment(&module.name.text, ordinal);
                    Some((module.clone(), segment))
                }
                item::Parsed::Use(_)
                | item::Parsed::Struct(_)
                | item::Parsed::Enum(_)
                | item::Parsed::Impl(_)
                | item::Parsed::Trait(_)
                | item::Parsed::Function(_)
                | item::Parsed::TypeAlias(_) => None,
            })
            .collect::<Vec<_>>();
        let file_text = source.expanded_text().to_string();
        // The module's own macros, where each definition ends, for the
        // modules it declares after them.
        let defined = parsed
            .macros()
            .iter()
            .filter_map(|definition| {
                let rules =
                    rawr_runtime::macro_rules::Rules::parse(definition.span.text(&file_text))
                        .ok()?;
                let written = ImmutableString::from(definition.span.text(&file_text));
                Some((
                    definition.span.end(),
                    rawr_runtime::Shared::new(rules),
                    written,
                ))
            })
            .collect::<Vec<_>>();
        #[cfg(feature = "rust-import")]
        let derived = derived_items(&file_text, parsed.items());
        #[cfg(feature = "rust-import")]
        let item_source = source.diagnostic().clone();
        self.modules.insert(
            id,
            Loaded::new(
                key.clone(),
                evidence,
                self.inherited.clone(),
                self.inherited_text.clone(),
            ),
        );
        self.sources.push(source);
        self.units.push(Unit { source: id, parsed });
        #[cfg(feature = "rust-import")]
        for derived in derived {
            self.load_expansion(package_name, &modules, id, &item_source, derived)?;
        }
        self.active_modules.push(key.clone());
        self.module_targets.insert(
            key.clone(),
            declaration.unwrap_or(error::Label {
                source: evidence,
                span: Span::new(Position::START, Position::START),
            }),
        );

        let around = self.inherited.clone();
        let around_text = self.inherited_text.clone();
        for (module, segment) in declarations {
            let mut child_modules = modules.to_vec();
            child_modules.push(segment.clone());
            self.inherited = around.clone();
            self.inherited_text = around_text.clone();
            for (_, rules, written) in defined
                .iter()
                .filter(|(end, ..)| *end <= module.span.start())
            {
                self.inherited.push(rules.clone());
                self.inherited_text.push(written.clone());
            }
            let label = error::Label {
                source: evidence,
                span: module.span,
            };
            // `mod name { .. }`: the text inside its braces, where it is in
            // the file, so its positions stay the file's.
            if let Some(inline) = module.inline {
                let child_key = key.join(format!("#{segment}"));
                self.load_module_text(
                    package,
                    package_name,
                    package_root,
                    module_root,
                    child_modules.into_boxed_slice(),
                    canonical.clone(),
                    child_key,
                    keep_span(&file_text, inline),
                    Some(label),
                )?;
                continue;
            }
            // `#[path = "x.rs"] mod name;`: the file it names, whose
            // directory the module owns (#605).
            let attributed =
                self.path_attribute(&module, module_root, &modules, &canonical, key != canonical);
            let file = match attributed {
                Some(path) => {
                    if let Some(directory) = path.parent() {
                        let mut given = module_root.to_path_buf();
                        for segment in &child_modules {
                            given.push(segment.as_str());
                        }
                        self.module_directories
                            .insert(given, directory.to_path_buf());
                    }
                    if self.is_file(&path) {
                        self.module_at(path)
                    } else {
                        ModuleFile::Missing(path)
                    }
                }
                None => self.module_file(module_root, &child_modules, label)?,
            };
            match file {
                ModuleFile::Missing(child_path) => {
                    self.load_module(
                        package,
                        package_name,
                        package_root,
                        module_root,
                        child_modules.into_boxed_slice(),
                        child_path,
                        Some(label),
                        None,
                    )?;
                }
                ModuleFile::Marked(child_path, text) => {
                    self.load_module(
                        package,
                        package_name,
                        package_root,
                        module_root,
                        child_modules.into_boxed_slice(),
                        child_path,
                        Some(label),
                        Some(text),
                    )?;
                }
                ModuleFile::Rust(child_path) => self.load_declared_rust_module(
                    package,
                    package_name,
                    package_root,
                    module_root,
                    child_modules.into_boxed_slice(),
                    child_path,
                    label,
                )?,
            }
        }

        self.inherited = around;
        self.inherited_text = around_text;
        self.active_modules.pop();
        Ok(id)
    }

    /// The expansion kept for one crate derive of an item in the module
    /// `modules`, when the program has one: a source of its own, whose
    /// positions are reported at the derive (#593). Its items are in a
    /// module of their own below the item's, whose `use super::*;` sees
    /// every name the item's module binds, as the block of rustc's
    /// `const _: () = { .. }` does: two derives' `__Field` types are two
    /// items.
    #[cfg(feature = "rust-import")]
    fn load_expansion(
        &mut self,
        package_name: &str,
        modules: &[ImmutableString],
        item_source: source::Id,
        item_evidence: &diagnostic::Source,
        derived: Derived,
    ) -> Result<(), Error> {
        // Expansions are kept with the project: the entry package.
        let Some(project) = self.packages.first().map(|package| package.root.clone()) else {
            return Ok(());
        };
        let item_path = rawr_resolve::derive::expansion_path(modules, &derived.item).to_string();
        let path =
            rawr_import_vocabulary::expand::source_path(&project, &item_path, &derived.written);
        if !self.is_file(&path) {
            return Ok(());
        }
        let Ok(text) = self.read_to_string(&path) else {
            return Ok(());
        };
        // The check that loads it names it, so a passing one keeps it, as
        // it does a stale one, which is expanded again in its place.
        self.named.name(&path);
        let resolved = match rawr_import_vocabulary::expand::kept(&text, &derived.text) {
            Some(rawr_import_vocabulary::expand::Kept::Current(resolved)) => {
                ImmutableString::from(resolved)
            }
            // The item changed since it was expanded: the derive is a
            // crate's, and its expansion is due again.
            Some(rawr_import_vocabulary::expand::Kept::Stale(resolved)) => {
                let derive = (derived.written, resolved.to_owned());
                match self.stale.iter_mut().find(|stale| stale.path == item_path) {
                    Some(stale) => stale.derives.push(derive),
                    None => self.stale.push(rawr_import_vocabulary::expand::Item {
                        path: item_path,
                        text: derived.text,
                        derives: vec![derive],
                    }),
                }
                return Ok(());
            }
            None => return Ok(()),
        };
        let helpers = rawr_import_vocabulary::expand::helpers(&text)
            .map(Into::into)
            .collect();
        let name: ImmutableString = derived
            .written
            .rsplit("::")
            .next()
            .unwrap_or_default()
            .into();
        let block = expansion_module(&derived.item, &name);
        let id = source::Id::from_index(self.sources.len());
        let source = source::Source::expansion(
            id,
            path,
            package_name.into(),
            modules.iter().cloned().chain([block]).collect(),
            text,
            diagnostic::source::Origin::new(item_evidence.clone(), derived.attribute, name),
        )
        .map_err(Error::diagnostic)?;
        let evidence = self.push_evidence(source.diagnostic().clone());
        let parse = |text: &str| {
            self.engine
                .parse_unit(text)
                .map_err(|error| Error::parse(self.evidence.clone(), evidence, error))
        };
        let parent = parse("use super::*;")?;
        let parsed = parse(source.text())?.with_items(parent.items());
        self.sources.push(source);
        self.units.push(Unit { source: id, parsed });
        self.expanded.insert(
            (item_source, derived.attribute),
            rawr_resolve::derive::Loaded { resolved, helpers },
        );
        Ok(())
    }

    /// Find where native code uses marked code: a native module's
    /// `crate::…` or `super::…` path lands in a marked module (the crate
    /// root included). Each path from a module below the marked one names
    /// a private item it sees there ([`super::island::Seen`]). In a crate
    /// whose root is marked, a path that is no re-export makes its shadow
    /// crate stand trampolines for the marked modules, as a native root's
    /// does (D510), and native code calls into the interpreter through
    /// them. Without one it holds the native modules alone, and records the
    /// marked modules' `use` declarations their paths go through.
    fn find_marked_uses(&mut self, package: Id) {
        let name = self.packages[package.0].name.clone();
        let features = &self.packages[package.0].features;
        let marked = self
            .sources
            .iter()
            .filter(|source| source.package() == name.as_str())
            .map(|source| Marked {
                modules: source.modules().to_vec(),
                bindings: rawr_resolve::project::polyglot::bindings(source.text(), features),
            })
            .collect::<Vec<_>>();
        let native = self.packages[package.0]
            .rust_modules
            .iter()
            .map(|module| module.modules.to_vec())
            .collect::<Vec<_>>();
        // The names a path may start at outside the crate: std's crates and
        // the package's dependencies.
        let externs = ["std", "core", "alloc"]
            .into_iter()
            .map(ImmutableString::from)
            .chain(
                self.packages[package.0]
                    .rust
                    .iter()
                    .flat_map(|rust| rust.dependencies.iter())
                    .map(|dependency| dependency.alias.clone()),
            )
            .collect::<Vec<_>>();
        let tree = Direction {
            marked: &marked,
            native: &native,
            externs: &externs,
        };
        let mut uses = false;
        let mut re_exports = Vec::new();
        let mut below = super::island::Below::new();
        for module in &self.packages[package.0].rust_modules {
            for reference in rawr_resolve::project::polyglot::references(&module.text, features) {
                if reference.disabled {
                    continue;
                }
                let mut base = module
                    .modules
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>();
                base.extend(reference.inline.iter().cloned());
                let supers = reference
                    .segments
                    .iter()
                    .take_while(|segment| *segment == "super")
                    .count();
                let absolute = if reference.segments[0] == "crate" {
                    reference.segments[1..].to_vec()
                } else {
                    let Some(kept) = base.len().checked_sub(supers) else {
                        continue;
                    };
                    let mut absolute = base[..kept].to_vec();
                    absolute.extend(reference.segments[supers..].iter().cloned());
                    absolute
                };
                let Some((owner, length)) = tree.landing(&absolute) else {
                    continue;
                };
                // A module below the marked one sees its private items, by
                // the name after the module's path, or all of them when
                // the path names the module itself (`use super::*;`).
                let ancestor = base.len() > length
                    && base
                        .iter()
                        .zip(&absolute[..length])
                        .all(|(left, right)| left == right);
                if ancestor {
                    below
                        .entry(marked[owner].modules.clone().into_boxed_slice())
                        .or_default()
                        .name(absolute.get(length).map(String::as_str));
                }
                if uses {
                    continue;
                }
                let mut chain = Vec::new();
                if tree.re_exported(&absolute, &mut chain) {
                    re_exports.extend(chain);
                    continue;
                }
                uses = true;
            }
        }
        self.packages[package.0].below = below;
        // A native root's shadow crate stands trampolines whatever its
        // native modules use.
        if self.packages[package.0].native_root.is_some() {
            return;
        }
        re_exports.sort_unstable_by(|left: &ReExport, right| {
            (&left.modules, &left.declaration).cmp(&(&right.modules, &right.declaration))
        });
        re_exports.dedup();
        self.packages[package.0].re_exports = re_exports;
        self.packages[package.0].marked_uses = uses;
    }

    /// Rust's file rules for `mod name;`: `name.rs` or `name/mod.rs`,
    /// exactly one of them. With none, `name.rs` is reported missing. A
    /// `.rs` file is Rawr when its first line is `// rawr`.
    fn module_file(
        &self,
        module_root: &Path,
        modules: &[ImmutableString],
        declaration: error::Label,
    ) -> Result<ModuleFile, Error> {
        let (parent, name) = modules.split_at(modules.len().saturating_sub(1));
        let mut base = self.module_directory(module_root, parent);
        for segment in name {
            base.push(segment.as_str());
        }
        let found = [base.with_extension("rs"), base.join("mod.rs")]
            .into_iter()
            .filter(|path| self.is_file(path))
            .collect::<Vec<_>>();
        match found.as_slice() {
            [] => Ok(ModuleFile::Missing(base.with_extension("rs"))),
            [path] => Ok(self.module_at(path.clone())),
            [first, second, ..] => Err(Error::module(
                self.evidence.clone(),
                format!(
                    "file for module `{}` found at both `{}` and `{}`; delete or rename one of them",
                    modules.join("::"),
                    first.display(),
                    second.display()
                )
                .into(),
                declaration,
                None,
            )),
        }
    }

    /// The file at `path`, which a module's declaration names: marked, or
    /// Rust's.
    fn module_at(&self, path: PathBuf) -> ModuleFile {
        match self.read_to_string(&path) {
            Ok(text) if rawr_resolve::project::is_marked(&text) => ModuleFile::Marked(path, text),
            _ => ModuleFile::Rust(path),
        }
    }

    /// The directory whose files the `mod name;` items of the module
    /// `modules` name: the one its path gives below `module_root`, unless a
    /// module on the way is in a file `#[path]` names, whose directory it
    /// owns (`module_directories`).
    fn module_directory(&self, module_root: &Path, modules: &[ImmutableString]) -> PathBuf {
        let given = |count: usize| {
            let mut directory = module_root.to_path_buf();
            for segment in &modules[..count] {
                directory.push(segment.as_str());
            }
            directory
        };
        for owned in (1..=modules.len()).rev() {
            if let Some(directory) = self.module_directories.get(&given(owned)) {
                let mut directory = directory.clone();
                for segment in &modules[owned..] {
                    directory.push(segment.as_str());
                }
                return directory;
            }
        }
        given(modules.len())
    }

    /// The file a `#[path = ".."]` on the module `module` names, as rustc
    /// reads it, in the module `modules` that `canonical` holds, whose own
    /// text it is unless `inline`: from the directory of `canonical`, or,
    /// inside an inline module, from the directory that module's files are
    /// in. `None` for a module with no `#[path]`.
    fn path_attribute(
        &self,
        module: &item::Module,
        module_root: &Path,
        modules: &[ImmutableString],
        canonical: &Path,
        inline: bool,
    ) -> Option<PathBuf> {
        let written = module.header.attributes.iter().find_map(|attribute| {
            let value = attribute.text.strip_prefix("path")?.trim_start();
            let value = value.strip_prefix('=')?.trim();
            value
                .strip_prefix('"')?
                .strip_suffix('"')
                .map(str::to_owned)
        })?;
        let directory = if inline {
            self.module_directory(module_root, modules)
        } else {
            canonical.parent()?.to_path_buf()
        };
        Some(directory.join(written))
    }

    /// A native module that the crate root or a marked module declares. In
    /// a native root's crate, one whose tree reaches a marked module is a
    /// bridge (#1467): native, as any other, and a Rawr source of its own
    /// `mod` declarations alone, as the root is, so Rawr reaches the marked
    /// modules below it through the modules rustc does, and the paths of
    /// marked code into and out of them resolve as rustc resolves them.
    /// Its declarations inside inline modules are Rust's to follow.
    #[allow(clippy::too_many_arguments)]
    fn load_declared_rust_module(
        &mut self,
        package: Id,
        package_name: &str,
        package_root: &Path,
        module_root: &Path,
        modules: Box<[ImmutableString]>,
        path: PathBuf,
        declaration: error::Label,
    ) -> Result<(), Error> {
        let canonical = self.canonical_source(path, package_root, Some(declaration))?;
        let text = self.read_rust_module(&canonical, declaration)?;
        if self.packages[package.0].native_root.is_none()
            || self
                .reaches_marked_from(package, module_root, &modules, &text)
                .is_none()
        {
            return self.record_rust_module(
                package,
                Tree::Crate,
                package_root,
                module_root,
                modules,
                canonical,
                text,
                declaration,
                Declared::All,
            );
        }
        let rawr = super::island::module_text(&text, &self.packages[package.0].features);
        if let Some(root) = &mut self.packages[package.0].native_root {
            root.bridges.push(modules.clone());
        }
        self.load_module(
            package,
            package_name,
            package_root,
            module_root,
            modules.clone(),
            canonical.clone(),
            Some(declaration),
            Some(rawr),
        )?;
        self.load_rust_children(
            package,
            Tree::Crate,
            package_root,
            module_root,
            &modules,
            &canonical,
            &text,
            Declared::Inline,
        )?;
        self.packages[package.0].rust_modules.push(RustModule {
            modules,
            path: canonical,
            text,
            macros: self.inherited_text.clone().into(),
        });
        Ok(())
    }

    /// The text of the native module at `canonical`, which `declaration`
    /// declares.
    fn read_rust_module(
        &self,
        canonical: &Path,
        declaration: error::Label,
    ) -> Result<String, Error> {
        self.read_to_string(canonical).map_err(|source| {
            Error::resource(
                self.evidence.clone(),
                error::resource_message("read Rust module", canonical.to_path_buf(), &source),
                source,
                Some(declaration),
            )
        })
    }

    /// Record one native module of `tree` and, under Rust's rules, the
    /// modules it declares. A binary's tree is a crate of its own, which
    /// may declare a file the library's tree declares too.
    #[allow(clippy::too_many_arguments)]
    fn load_rust_module(
        &mut self,
        package: Id,
        tree: Tree,
        package_root: &Path,
        module_root: &Path,
        modules: Box<[ImmutableString]>,
        path: PathBuf,
        declaration: error::Label,
    ) -> Result<(), Error> {
        let canonical = self.canonical_source(path, package_root, Some(declaration))?;
        let text = self.read_rust_module(&canonical, declaration)?;
        self.record_rust_module(
            package,
            tree,
            package_root,
            module_root,
            modules,
            canonical,
            text,
            declaration,
            Declared::All,
        )
    }

    /// Record the native module `modules` of `tree`, read from `canonical`
    /// as `text`, and the modules it declares that `declared` names.
    #[allow(clippy::too_many_arguments)]
    fn record_rust_module(
        &mut self,
        package: Id,
        tree: Tree,
        package_root: &Path,
        module_root: &Path,
        modules: Box<[ImmutableString]>,
        canonical: PathBuf,
        text: String,
        declaration: error::Label,
        declared: Declared,
    ) -> Result<(), Error> {
        if let Tree::Crate = tree
            && let Some(previous) = self.module_targets.get(&canonical).copied()
        {
            return Err(Error::module(
                self.evidence.clone(),
                format!(
                    "more than one module declaration resolves to `{}`",
                    canonical.display()
                )
                .into(),
                declaration,
                Some(previous),
            ));
        }
        if let Tree::Crate = tree {
            self.module_targets.insert(canonical.clone(), declaration);
        }
        self.load_rust_children(
            package,
            tree,
            package_root,
            module_root,
            &modules,
            &canonical,
            &text,
            declared,
        )?;
        let module = RustModule {
            modules,
            path: canonical,
            text,
            macros: self.inherited_text.clone().into(),
        };
        let package = &mut self.packages[package.0];
        match (tree, package.bin.as_mut()) {
            (Tree::Bin, Some(bin)) => bin.modules.push(module),
            _ => package.rust_modules.push(module),
        }
        Ok(())
    }

    /// Record the native modules that the native module `modules` of
    /// `tree`, read from `canonical` as `text`, declares, those `declared`
    /// names. A marked one is an error at load: Rawr reaches a marked
    /// module through the crate root's, a marked module's or a bridge's own
    /// `mod` declarations ([`Builder::load_declared_rust_module`]).
    #[allow(clippy::too_many_arguments)]
    fn load_rust_children(
        &mut self,
        package: Id,
        tree: Tree,
        package_root: &Path,
        module_root: &Path,
        modules: &[ImmutableString],
        canonical: &Path,
        text: &str,
        declared: Declared,
    ) -> Result<(), Error> {
        let declarations =
            rawr_resolve::project::polyglot::declarations(text, &self.packages[package.0].features);
        let mut evidence = None;
        for child in declarations {
            // `#[path]` is Rust's choice; a `#[cfg]`-disabled one is
            // never loaded by Rust.
            if child.explicit_path
                || child.disabled
                || matches!(declared, Declared::Inline) && child.path.len() == 1
            {
                continue;
            }
            let mut child_modules = modules.to_vec();
            child_modules.extend(child.path.iter().map(|segment| segment.as_str().into()));
            let index = match evidence {
                Some(index) => index,
                None => {
                    let source = diagnostic::Source::new(
                        canonical.to_string_lossy().into_owned(),
                        text.to_owned(),
                    )
                    .map_err(Error::diagnostic)?;
                    let index = self.push_evidence(source);
                    evidence = Some(index);
                    index
                }
            };
            let label = error::Label {
                source: index,
                span: manifest::byte_span(text, child.range.clone()),
            };
            match self.module_file(module_root, &child_modules, label)? {
                ModuleFile::Rust(child_path) => self.load_rust_module(
                    package,
                    tree,
                    package_root,
                    module_root,
                    child_modules.into_boxed_slice(),
                    child_path,
                    label,
                )?,
                ModuleFile::Marked(child_path, _) => {
                    return Err(Error::module(
                        self.evidence.clone(),
                        format!(
                            "native module `crate::{}` cannot declare the marked module `mod {};` (`{}`) yet. \
                             Declare it from the crate root or a marked module, or remove `// rawr` from its first line.",
                            modules.join("::"),
                            child.path.last().map_or("", String::as_str),
                            child_path.display()
                        )
                        .into(),
                        label,
                        None,
                    ));
                }
                // A missing file is Rust's own error to report when it builds.
                ModuleFile::Missing(_) => {}
            }
        }
        Ok(())
    }

    /// The workspace of `manifest`, as Cargo describes it. A manifest Cargo
    /// can't read has none; its own errors are reported as Rawr reads it.
    fn workspace(&mut self, manifest: &Path) -> Option<std::sync::Arc<project::cargo::Workspace>> {
        project::cargo::Workspace::of(manifest, self.answers).ok()
    }

    /// `cargo` as Cargo builds `target` of `package` on the host: its
    /// `[target.'<platform>']` dependencies Cargo links there joined, and
    /// Cargo's unit for it (its profile's panic strategy and its features),
    /// from Cargo's unit graph, built in `mode`. A runner's snapshot does
    /// not ask Cargo ([`manifest::cargo::Host::Unasked`]), and a file that
    /// is no target of its package builds as the binary `cargo run` runs,
    /// else the library.
    fn on_host(
        &mut self,
        cargo: manifest::cargo::Cargo,
        evidence: &diagnostic::Source,
        package: Option<&project::cargo::Package>,
        target: Option<&project::cargo::Target>,
        mode: project::cargo::Mode,
    ) -> Result<(manifest::cargo::Cargo, Option<project::cargo::Unit>), Error> {
        let built = match package.filter(|_| self.snapshot.is_none()) {
            Some(package) => target
                .or_else(|| package.run_binary())
                .or_else(|| package.library())
                .map(|target| project::cargo::Unit::of(package, target, mode, self.answers)),
            None => None,
        };
        match built {
            Some(Ok(unit)) => Ok((
                cargo.on_host(manifest::cargo::Host::Built(&unit)),
                Some(unit),
            )),
            Some(Err(error)) => {
                let evidence = self.push_evidence(evidence.clone());
                Err(Error::manifest(
                    self.evidence.clone(),
                    evidence,
                    error.to_string().into(),
                    Span::new(Position::START, Position::START),
                ))
            }
            None => Ok((cargo.on_host(manifest::cargo::Host::Unasked(mode)), None)),
        }
    }

    /// The crate's root `Cargo.toml`, when it is a package. Its
    /// `[dependencies]` are the Rust dependencies, and its native modules
    /// import under its crate name.
    fn load_cargo(
        &mut self,
        root: &Path,
    ) -> Result<Option<(manifest::cargo::Cargo, diagnostic::Source)>, Error> {
        let path = root.join("Cargo.toml");
        let text = match self.read_to_string(&path) {
            Ok(text) => text,
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(Error::resource(
                    self.evidence.clone(),
                    error::resource_message("read Cargo manifest", path, &source),
                    source,
                    None,
                ));
            }
        };
        let source = diagnostic::Source::new(path.to_string_lossy().into_owned(), text.clone())
            .map_err(Error::diagnostic)?;
        let answers = self.snapshot.is_none().then_some(&mut *self.answers);
        match manifest::cargo::Cargo::parse(path, text, root, answers) {
            Ok(cargo) => Ok(cargo.map(|cargo| (cargo, source))),
            Err(error) => {
                let evidence = self.push_evidence(source);
                Err(Error::manifest(
                    self.evidence.clone(),
                    evidence,
                    error.message,
                    error.span,
                ))
            }
        }
    }

    /// A script's manifest, expanded from its frontmatter, with the
    /// expansion as its evidence. Its errors point into the script.
    fn script_cargo(
        &mut self,
        script: &Path,
        text: &str,
    ) -> Result<Option<(manifest::cargo::Cargo, diagnostic::Source)>, Error> {
        match manifest::script::cargo(script, text) {
            Ok(None) => Ok(None),
            Ok(Some(cargo)) => {
                let source = diagnostic::Source::new(
                    cargo.path.to_string_lossy().into_owned(),
                    cargo.text.clone(),
                )
                .map_err(Error::diagnostic)?;
                Ok(Some((cargo, source)))
            }
            Err(error) => {
                let source =
                    diagnostic::Source::new(script.to_string_lossy().into_owned(), text.to_owned())
                        .map_err(Error::diagnostic)?;
                let evidence = self.push_evidence(source);
                Err(Error::manifest(
                    self.evidence.clone(),
                    evidence,
                    error.message,
                    error.span,
                ))
            }
        }
    }

    /// Attach the crate's parsed `Cargo.toml` once its module tree is read,
    /// since its native modules decide whether the crate imports Rust. Its
    /// evidence follows the module sources'.
    fn attach_cargo(
        &mut self,
        package: Id,
        (cargo, source): (manifest::cargo::Cargo, diagnostic::Source),
        own_library: bool,
    ) {
        self.push_evidence(source);
        {
            let package = &mut self.packages[package.0];
            // A marked crate with any Cargo dependency imports Rust: its
            // runner builds each dependency as its own `cargo build` builds
            // it, never one built into an installed binary. Its
            // dependencies are those its default features build, and a
            // binary's include its package's library (`own_library`).
            let mut dependencies = cargo.enabled_dependencies().into_vec();
            if own_library && let Some(root) = cargo.path.parent() {
                dependencies.push(manifest::rust::Dependency::library(&cargo, root));
                dependencies.sort_unstable_by(|left, right| left.alias.cmp(&right.alias));
            }
            let dependencies = dependencies.into_boxed_slice();
            let imports = !package.rust_modules.is_empty()
                || package.native_root.is_some()
                || !dependencies.is_empty();
            if imports {
                package.rust = Some(manifest::rust::Config::from_cargo(
                    &cargo.path,
                    dependencies,
                ));
            }
        }
        self.packages[package.0].cargo = Some(cargo);
    }

    fn is_file(&self, path: &Path) -> bool {
        if let Some(snapshot) = self.snapshot {
            return snapshot.read(path).is_some();
        }
        path.is_file()
    }

    fn canonical_directory(&self, path: PathBuf) -> Result<PathBuf, Error> {
        let primary = None;
        if let Some(snapshot) = self.snapshot {
            let canonical = super::snapshot::normalize(path.clone()).map_err(|_| {
                self.input_error(
                    "open crate directory",
                    path.clone(),
                    io::ErrorKind::InvalidInput,
                )
            })?;
            if !snapshot.contains_directory(&canonical) {
                return Err(self.input_error(
                    "open crate directory",
                    canonical,
                    io::ErrorKind::NotFound,
                ));
            }
            return Ok(canonical);
        }
        let canonical = fs::canonicalize(&path).map_err(|source| {
            Error::resource(
                self.evidence.clone(),
                error::resource_message("open crate directory", path.clone(), &source),
                source,
                primary,
            )
        })?;
        let metadata = fs::metadata(&canonical).map_err(|source| {
            Error::resource(
                self.evidence.clone(),
                error::resource_message("inspect crate directory", canonical.clone(), &source),
                source,
                primary,
            )
        })?;
        if !metadata.is_dir() {
            let source = std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "crate path is not a directory",
            );
            return Err(Error::resource(
                self.evidence.clone(),
                error::resource_message("open crate directory", canonical, &source),
                source,
                primary,
            ));
        }
        Ok(canonical)
    }

    fn canonical_source(
        &self,
        path: PathBuf,
        root: &Path,
        primary: Option<error::Label>,
    ) -> Result<PathBuf, Error> {
        if let Some(snapshot) = self.snapshot {
            let canonical = super::snapshot::normalize(path.clone()).map_err(|_| {
                self.input_error(
                    "open declared Rawr module",
                    path.clone(),
                    io::ErrorKind::InvalidInput,
                )
            })?;
            if !canonical.starts_with(root) {
                let source = io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("source resolves outside package root `{}`", root.display()),
                );
                return Err(Error::resource(
                    self.evidence.clone(),
                    error::resource_message("open declared Rawr module", canonical, &source),
                    source,
                    primary,
                ));
            }
            if snapshot.read(&canonical).is_none() {
                return Err(self.input_error(
                    "open declared Rawr module",
                    canonical,
                    io::ErrorKind::NotFound,
                ));
            }
            return Ok(canonical);
        }
        let canonical = fs::canonicalize(&path).map_err(|source| {
            Error::resource(
                self.evidence.clone(),
                error::resource_message("open declared Rawr module", path.clone(), &source),
                source,
                primary,
            )
        })?;
        if !canonical.starts_with(root) {
            let source = std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("source resolves outside package root `{}`", root.display()),
            );
            return Err(Error::resource(
                self.evidence.clone(),
                error::resource_message("open declared Rawr module", canonical, &source),
                source,
                primary,
            ));
        }
        Ok(canonical)
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        if let Some(snapshot) = self.snapshot {
            return snapshot
                .read(path)
                .map(str::to_owned)
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound));
        }
        fs::read_to_string(path)
    }

    fn input_error(&self, action: &str, path: PathBuf, kind: io::ErrorKind) -> Error {
        let source = io::Error::new(kind, super::snapshot::Absent);
        Error::resource(
            self.evidence.clone(),
            error::resource_message(action, path, &source),
            source,
            None,
        )
    }

    fn push_evidence(&mut self, source: diagnostic::Source) -> usize {
        let index = self.evidence.len();
        self.evidence.push(source);
        index
    }

    fn start_label(&self) -> error::Label {
        error::Label {
            source: 0,
            span: Span::new(Position::START, Position::START),
        }
    }
}

/// One derive of a program item that a crate's macro may expand.
#[cfg(feature = "rust-import")]
struct Derived {
    /// The item as written, its attributes first.
    text: String,
    /// The item's name.
    item: ImmutableString,
    /// The derive as written, as `Serialize`.
    written: String,
    /// Where the derive is written.
    attribute: Span,
}

/// The module below an item's that the expansion of its derive `derive`
/// declares its items in, named so that no program item names it.
#[cfg(feature = "rust-import")]
fn expansion_module(item: &str, derive: &str) -> ImmutableString {
    format!("__rawr_derive_{item}_{derive}").into()
}

/// Each derive of `items` (written in `text`) that isn't one of std's by
/// name: what a crate's macro may have expanded.
#[cfg(feature = "rust-import")]
fn derived_items(text: &str, items: &[item::Parsed]) -> Vec<Derived> {
    let mut derived = Vec::new();
    for parsed in items {
        let (header, span, name) = match parsed {
            item::Parsed::Struct(declared) => (&declared.header, declared.span, &declared.name),
            item::Parsed::Enum(declared) => (&declared.header, declared.span, &declared.name),
            _ => continue,
        };
        let mut arguments = header
            .derives()
            .filter(|path| {
                !matches!(path.segments.as_ref(), [only]
                    if !path.global && rawr_runtime::capability::Kind::from_derive(&only.name.text).is_some())
            })
            .peekable();
        if arguments.peek().is_none() {
            continue;
        }
        let written = header.written_span(span).text(text);
        for argument in arguments {
            derived.push(Derived {
                text: written.to_owned(),
                item: name.text.clone(),
                written: item::written_path(argument),
                attribute: argument.span,
            });
        }
    }
    derived
}

/// `text` with everything outside `span` blanked, line breaks kept, so the
/// text inside keeps its lines and columns.
fn keep_span(text: &str, span: Span) -> String {
    let point = |position: Position| {
        (
            position.line().unwrap_or(0),
            position.position().unwrap_or(0),
        )
    };
    let (start, end) = (point(span.start()), point(span.end()));
    let (mut line, mut column) = (1usize, 1usize);
    let mut kept = String::with_capacity(text.len());
    for character in text.chars() {
        if character == '\n' {
            kept.push('\n');
            line += 1;
            column = 1;
            continue;
        }
        let inside = start <= (line, column) && (line, column) < end;
        if inside || character == '\r' {
            kept.push(character);
        } else {
            kept.push(' ');
        }
        column += 1;
    }
    kept
}

/// A marked module of a crate whose root is marked, as the native
/// direction check reads it: its path, its file and the names its own
/// `use` declarations bind.
struct Marked {
    modules: Vec<ImmutableString>,
    bindings: Vec<rawr_resolve::project::polyglot::Binding>,
}

/// A marked root's module tree as native paths see it: where a path from
/// the root lands, and the `use` declarations of marked modules it goes
/// through on the way.
struct Direction<'a> {
    marked: &'a [Marked],
    native: &'a [Vec<ImmutableString>],
    /// The names a path may start at outside the crate.
    externs: &'a [ImmutableString],
}

impl Direction<'_> {
    /// The marked module a path from the root lands in, innermost first,
    /// as an index of `marked` and how many of the path's segments name
    /// it: `None` when it lands in a native module first.
    fn landing(&self, absolute: &[String]) -> Option<(usize, usize)> {
        let is = |modules: &[ImmutableString], length: usize| {
            modules.len() == length
                && modules
                    .iter()
                    .zip(absolute)
                    .all(|(left, right)| left.as_str() == right)
        };
        for length in (0..=absolute.len()).rev() {
            if self.native.iter().any(|modules| is(modules, length)) {
                return None;
            }
            if let Some(owner) = self
                .marked
                .iter()
                .position(|marked| is(&marked.modules, length))
            {
                return Some((owner, length));
            }
        }
        None
    }

    /// Whether a path from the root reaches native code or an extern crate
    /// through the `use` declarations of the marked modules it lands in,
    /// as rustc resolves `crate::wgpu` through the root's `use
    /// iced::wgpu;`. `chain` gets each declaration it goes through.
    fn re_exported(&self, absolute: &[String], chain: &mut Vec<ReExport>) -> bool {
        let Some((owner, length)) = self.landing(absolute) else {
            return true;
        };
        let marked = &self.marked[owner];
        let Some(name) = absolute.get(length) else {
            return false;
        };
        let Some(binding) = marked.bindings.iter().find(|binding| binding.name == *name) else {
            return false;
        };
        let Some(first) = binding.path.first() else {
            return false;
        };
        let re_export = ReExport {
            modules: marked.modules.clone().into_boxed_slice(),
            declaration: binding.declaration(),
        };
        // A cycle of `use`s resolves to nothing.
        if chain.contains(&re_export) {
            return false;
        }
        chain.push(re_export);
        let child = self.native.iter().any(|modules| {
            modules.len() == marked.modules.len() + 1
                && modules.starts_with(&marked.modules)
                && modules.last().is_some_and(|last| last.as_str() == first)
        });
        if binding.global || (!child && self.externs.iter().any(|name| name.as_str() == first)) {
            return true;
        }
        let here = || marked.modules.iter().map(ToString::to_string);
        let mut target = match first.as_str() {
            "crate" => binding.path[1..].to_vec(),
            "self" => here().chain(binding.path[1..].iter().cloned()).collect(),
            "super" => {
                let supers = binding
                    .path
                    .iter()
                    .take_while(|segment| *segment == "super")
                    .count();
                let Some(kept) = marked.modules.len().checked_sub(supers) else {
                    return false;
                };
                here()
                    .take(kept)
                    .chain(binding.path[supers..].iter().cloned())
                    .collect()
            }
            _ => here().chain(binding.path.iter().cloned()).collect(),
        };
        target.extend(absolute[length + 1..].iter().cloned());
        self.re_exported(&target, chain)
    }
}

/// `spelled` through the path its longest prefix that is another spelling
/// of a crate module is bound at, by `spellings` (`Prepared::spellings`),
/// when one is.
fn respelled(
    spellings: &BTreeMap<Box<str>, Box<str>>,
    spelled: &[ImmutableString],
) -> Option<Vec<ImmutableString>> {
    (1..=spelled.len()).rev().find_map(|split| {
        let prefix = spelled[..split].join("::");
        let bound = spellings.get(prefix.as_str())?;
        Some(
            bound
                .split("::")
                .map(ImmutableString::from)
                .chain(spelled[split..].iter().cloned())
                .collect(),
        )
    })
}

/// The sources of the program `package` names among `sources`: its own,
/// not the crate modules mounted beside them.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn program_sources<'s>(
    sources: &'s [source::Source],
    package: &'s str,
) -> impl Iterator<Item = &'s source::Source> {
    sources.iter().filter(move |source| {
        source.package() == package
            && !source
                .modules()
                .first()
                .is_some_and(|module| rawr_runtime::naming::is_name(module))
    })
}

/// The key of the program `package` names among `sources`: its own
/// sources, not the crate modules mounted beside them
/// (`crate_source::program_key`).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn program_key(sources: &[source::Source], package: &str) -> String {
    super::crate_source::program_key(
        program_sources(sources, package).map(|source| (source.path(), source.text())),
    )
}

/// The keys of the items of the program `package` names among `sources`
/// (`crate_source::program_items`).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn program_items(sources: &[source::Source], package: &str) -> std::collections::BTreeSet<String> {
    super::crate_source::program_items(
        program_sources(sources, package).map(|source| (source.path(), source.text())),
    )
}

/// Whether `text` starts a path at `name`: `name::` where no `::` or
/// identifier comes just before it.
fn starts_path(text: &str, name: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(name).any(|(at, _)| {
        text[at + name.len()..].starts_with("::")
            && !text[..at].ends_with("::")
            && !text[..at].chars().next_back().is_some_and(word)
    })
}
