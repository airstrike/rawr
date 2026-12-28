//! Where a crate module a program names is defined: the program's path to
//! it read through the crates' modules and re-exports, as rustc reads it.
//! `iced::widget::container` is `iced_widget`'s `container` through iced's
//! `pub mod widget { pub use iced_widget::*; }`, and `iced::border` is
//! `iced_core`'s `border` through iced's `pub use crate::core::border` and
//! the `core` each crate on the way names by a `use`. Cargo says where each
//! package of the program's graph is, what each package names its
//! dependencies, and which features each has.
//!
//! The program reaches the defining crate's root, which the module's
//! `crate::` names, by a dependency of its own on that crate under a hidden
//! name ([`Located::dependency`]), as the runner reaches each crate of its
//! closure. A crate may hide its root from the program's paths, as iced's
//! `widget` hides `iced_widget`'s `core` by a private `mod core {}`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;

use crate::manifest::rust::{Dependency, GitReference, Source};
use rawr_resolve::project::polyglot::{self, Token};
use rawr_runtime::features::Enabled;
use rawr_runtime::ImmutableString;

/// How many re-exports a path may go through: a guard against a cycle of
/// globs, which rustc rejects.
const HOPS: usize = 32;

/// The prefix of the name of the program's dependency on a crate-source
/// module's defining crate ([`Located::alias`]).
const HIDDEN: &str = "__rawr_source_";

/// A crate module the program names, found.
#[derive(Clone, Debug)]
pub(crate) struct Located {
    /// The module's file.
    pub(crate) file: PathBuf,
    /// The package that defines it.
    pub(crate) package: Package,
    /// The module's path from its crate's root.
    pub(crate) module: Box<[ImmutableString]>,
    /// The features Cargo resolved for the defining package, which its
    /// `cfg`s read.
    pub(crate) features: Vec<String>,
    /// The bytes of an inline module's items in the file it shares with
    /// its parent, of which a program module of it holds only these.
    pub(crate) inline: Option<std::ops::Range<usize>>,
    /// The program's path to the module whose items its own are, when its
    /// parent declares it privately and re-exports it by a public glob:
    /// `iced::widget` for `iced::widget::helpers`, which `iced_widget`
    /// declares as `mod helpers; pub use helpers::*;`. The program names
    /// its items only there.
    pub(crate) mount: Option<Box<[ImmutableString]>>,
    /// The program's path to the module through a public glob of a
    /// privately declared ancestor, when the program can name it there
    /// alone ([`Graph::route`]): `generated::org::flatbuf` for
    /// `generated::root::org::flatbuf`, where a public `generated`
    /// declares `mod root { pub mod org { .. } }` and re-exports it by
    /// `pub use root::*;`, as planus's generated code does. Its program
    /// module globs the native module there.
    pub(crate) route: Option<Box<[ImmutableString]>>,
    /// Whether the program can name the module, as rustc lets another
    /// crate: at its path, each segment a `pub` module or a public
    /// re-export of one, or at its [`Located::route`]. iced's `mod error;`
    /// it can't, so a program module of it has no glob of the native
    /// module's items.
    pub(crate) nameable: bool,
    /// Whether the program names the module's crate by a dependency of its
    /// own. One it reaches only through others, as `iced_core` behind
    /// `iced`, it names by its hidden dependency on it ([`Located::alias`]).
    pub(crate) named: bool,
    /// The name the program's own dependency on the defining crate binds,
    /// when it has one: the program then links the crate under that name
    /// alone, never beside a hidden dependency (D1120.4).
    direct: Option<ImmutableString>,
    /// Each module the module declares, by name, sorted, with the path
    /// from its crate's root another crate reaches its items by: rustc's
    /// uniform paths read softbuffer's `use backend_dispatch::*;` after
    /// `mod backend_dispatch;` as the child's.
    pub(crate) children: Vec<(ImmutableString, Box<[ImmutableString]>)>,
    /// The [`Located::children`] of each of the module's ancestors, from
    /// its crate's root down: a `crate::` or `super::` path through a
    /// child of one that no other crate can name, as futures-util's
    /// `stream` writes `crate::abortable::Abortable`, takes the child's
    /// route.
    pub(crate) ancestors: Vec<ChildRoutes>,
    /// Each type the module declares that an ancestor another crate can
    /// name re-exports, by its name and the program's path to it, when
    /// the module itself is not nameable: iced_core's `mouse::button`
    /// declares `Button`, which `mouse` re-exports. Its program module,
    /// which has no glob of the native module, imports each by that path.
    pub(crate) reexported: Vec<super::generic::Reexported>,
}

/// Each module a module declares, by name, sorted, with the path from its
/// crate's root another crate reaches its items by ([`Located::children`]).
type ChildRoutes = Vec<(ImmutableString, Box<[ImmutableString]>)>;

/// A package of the program's graph, as `cargo metadata` describes it.
#[derive(Clone, Debug)]
pub(crate) struct Package {
    /// Its package id, which names its source and version.
    pub(crate) id: String,
    /// Its name.
    pub(crate) name: String,
    /// Its manifest's directory.
    pub(crate) directory: PathBuf,
    /// Its source, `registry+..` or `git+..`, or none for a path package.
    pub(crate) source: Option<String>,
    version: String,
    /// Its library, which a binary-only package lacks.
    library: Option<Library>,
}

/// A package's library target.
#[derive(Clone, Debug)]
struct Library {
    /// Its crate name, as code writes it.
    name: String,
    /// Its root module's file.
    root: PathBuf,
    /// Whether it is a proc-macro crate, which gives another crate its
    /// macros and no module.
    proc_macro: bool,
}

/// The program's package graph.
pub(crate) struct Graph {
    packages: Vec<Package>,
    nodes: Vec<Node>,
    /// The program's own package id.
    root: String,
    /// Each file read so far, as its package's features select its items,
    /// with its stamp when it was read.
    texts: RefCell<BTreeMap<PathBuf, Read>>,
    /// The files of [`Graph::texts`] a path package holds, each with its
    /// package: a registry or git package's files are its pinned source
    /// and never change, so only these are stamped again
    /// ([`Graph::keep_current_texts`]).
    changing: RefCell<Vec<(PathBuf, usize)>>,
    /// The load its files were last stamped in (`Load`).
    stamped: std::cell::Cell<Option<u64>>,
    /// Each name looked up in a module so far: what it names, `None` while
    /// the lookup is under way, so a cycle of globs ends.
    children: RefCell<BTreeMap<Lookup, Option<Module>>>,
    /// What each module's text declares, read once ([`Graph::parsed`]).
    parsed: RefCell<BTreeMap<Place, Arc<Parsed>>>,
    /// The module that defines each name looked up so far
    /// ([`Graph::definition`]), `None` while the lookup is under way.
    definitions: RefCell<BTreeMap<Lookup, Option<Module>>>,
    /// The home of each name looked up so far ([`Graph::home`]), `None`
    /// while the lookup is under way.
    homes: RefCell<BTreeMap<Lookup, Option<Place>>>,
    /// What each crate module a program names brings into scope
    /// ([`imported`]), by the program's path to it.
    imported: RefCell<BTreeMap<Vec<ImmutableString>, Arc<[super::bound::Derived]>>>,
    /// Each crate module a program names, found ([`locate`]), by the
    /// program's path to it, as `imported` is.
    located: RefCell<BTreeMap<Vec<ImmutableString>, Option<Arc<Located>>>>,
    /// The crates each package names by a dependency of its own, with the
    /// program's names for them ([`externs`]), by the package's id: Cargo's
    /// view of the graph alone, which a new graph reads again.
    externs: RefCell<BTreeMap<String, Externs>>,
    /// What each type a crate module imports gives, in its defining
    /// module's words, by that module and the type's name: read once
    /// however many modules import it (`bound::written_derived`).
    written: RefCell<BTreeMap<(Place, String), Written>>,
    /// Each package's index read so far ([`Graph::indexed`]), by its
    /// index: a function of its own files' texts alone.
    indexes: RefCell<BTreeMap<usize, Arc<super::index::package::Package>>>,
    /// The files whose state this graph was read from: Cargo's view of the
    /// graph and the texts both follow them ([`Graph::current`]).
    stamps: Vec<(PathBuf, Option<Stamp>)>,
}

/// When a file was last changed and how long it is: a file whose stamp
/// is the same holds what it held.
type Stamp = (std::time::SystemTime, u64);

/// A file's text as its package's features select its items, with its
/// stamp when it was read.
type Read = (Option<Stamp>, Arc<str>);

/// A module by its package's index and its path from the package's root.
type Place = (usize, Vec<ImmutableString>);

/// What a type a crate module imports gives, in its defining module's
/// words (`bound::written_derived`), or `None` when it gives nothing.
type Written = Arc<Option<super::bound::WrittenDerived>>;

/// The stamp of `file`, `None` when it can't be read.
fn stamp(file: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(file).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

thread_local! {
    /// The graph of each program read so far on this thread, by its
    /// manifest: one `cargo metadata` and one read of each module for as
    /// long as the files they come from hold what they held.
    static GRAPHS: RefCell<BTreeMap<PathBuf, Rc<Graph>>> = const { RefCell::new(BTreeMap::new()) };

    /// The load of crate modules under way on this thread, by its number,
    /// during which a graph whose files were stamped is current (`Load`).
    static LOAD: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// The graphs this thread read, taken off it for another thread's loads
/// ([`Graphs::give`]): a runner's save thread reads what its start read on
/// the owner thread, rather than asking Cargo and reading each module
/// again (#2698). One a caller still holds stays on this thread.
pub(crate) struct Graphs(BTreeMap<PathBuf, Graph>);

/// Take this thread's graphs off it.
pub(crate) fn take() -> Graphs {
    GRAPHS.with_borrow_mut(|graphs| {
        let mut taken = BTreeMap::new();
        for (manifest, graph) in std::mem::take(graphs) {
            match Rc::try_unwrap(graph) {
                Ok(graph) => {
                    taken.insert(manifest, graph);
                }
                Err(held) => {
                    graphs.insert(manifest, held);
                }
            }
        }
        Graphs(taken)
    })
}

impl Graphs {
    /// Give them to this thread's loads, beside the graphs they read: each
    /// is read as a graph read here is, current while its files hold
    /// what they held.
    pub(crate) fn give(self) {
        GRAPHS.with_borrow_mut(|graphs| {
            for (manifest, graph) in self.0 {
                graphs.entry(manifest).or_insert_with(|| Rc::new(graph));
            }
        });
    }
}

/// A load of crate modules under way: each graph's files are stamped once
/// in it, not on each module it locates (D1152.2). Outside one, each call
/// stamps them.
#[must_use = "a load lasts while its guard is held"]
pub(crate) struct Load(Option<u64>);

impl Load {
    /// A load begins.
    pub(crate) fn begin() -> Self {
        static LOADS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let load = LOADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self(LOAD.replace(Some(load)))
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        LOAD.set(self.0);
    }
}

/// What a module's text declares: its items' names, its `mod` items and
/// its imports, read from its tokens once.
struct Parsed {
    /// Its `struct`, `enum`, `union`, `trait` and `type` items, each by
    /// its keyword and name.
    declared: Vec<(String, String)>,
    /// Its `mod` items.
    modules: Vec<Declared>,
    /// Every import its `use` declarations make.
    imports: Vec<Import>,
    /// The imports of its `use` declarations that are `pub` with no
    /// restriction, which another crate can name.
    public_imports: Vec<Import>,
}

/// A `mod` item of a module.
struct Declared {
    name: String,
    /// Whether it is `pub` with no restriction, so another crate can name it.
    exported: bool,
    /// An inline module's text, by its bytes in its parent's text.
    inline: Option<std::ops::Range<usize>>,
}

impl Parsed {
    fn of(text: &str) -> Self {
        let tokens = polyglot::placed(text);
        let items = polyglot::module_items(text, &tokens);
        let declared = items
            .iter()
            .filter(|item| matches!(item.keyword, "struct" | "enum" | "union" | "trait" | "type"))
            .filter_map(|item| Some((item.keyword.to_owned(), item.name?.to_owned())))
            .collect();
        let modules = items
            .iter()
            .filter(|item| item.keyword == "mod")
            .filter_map(|item| {
                Some(Declared {
                    name: item.name?.to_owned(),
                    exported: super::bound::public(&tokens, item),
                    inline: (tokens[item.end].0 == Token::Punct(b'}'))
                        .then(|| tokens[item.header.end].1 + 1..tokens[item.end].1),
                })
            })
            .collect();
        let public_imports = items
            .iter()
            .filter(|item| item.keyword == "use" && super::bound::public(&tokens, item))
            .flat_map(|item| imports(&tokens, std::slice::from_ref(item)))
            .collect();
        Self {
            declared,
            modules,
            imports: imports(&tokens, &items),
            public_imports,
        }
    }

    /// The import that binds `name`, when one does.
    fn named(&self, name: &str) -> Option<&Import> {
        self.imports
            .iter()
            .find(|import| matches!(&import.bound, Bound::Name(bound) if bound == name))
    }

    /// The paths its globs import.
    fn globs(&self) -> impl Iterator<Item = &Import> {
        self.imports
            .iter()
            .filter(|import| matches!(import.bound, Bound::Glob))
    }

    /// Whether it declares `name` by one of `keywords`.
    fn declares(&self, keywords: &[&str], name: &str) -> bool {
        self.declared
            .iter()
            .any(|(keyword, declared)| keywords.contains(&keyword.as_str()) && declared == name)
    }
}

/// One package of Cargo's resolved graph.
struct Node {
    id: String,
    /// Its dependencies, each by the name its code writes it by.
    dependencies: Vec<Edge>,
    /// Its features, as Cargo resolved them.
    features: Vec<String>,
}

/// A dependency of a [`Node`].
struct Edge {
    /// The name the dependent's code writes it by.
    name: String,
    /// Its package id.
    package: String,
}

/// A name looked up in a module ([`Graph::child`]).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Lookup {
    package: usize,
    path: Vec<ImmutableString>,
    name: String,
}

/// A module of a package of the graph.
#[derive(Clone)]
struct Module {
    /// The package, by its index in [`Graph::packages`].
    package: usize,
    /// Its path from the package's root module.
    path: Vec<ImmutableString>,
    /// The file it is in, which an inline module shares with its parent.
    file: PathBuf,
    /// Its text: its file's, or the inside of its braces.
    text: Arc<str>,
    /// Where its text starts in its file: past its braces for an inline
    /// module, else 0.
    offset: usize,
    /// The directory its `mod name;` children's files are in.
    directory: PathBuf,
}

/// A name a `use` declaration binds, or its glob.
enum Bound {
    Name(String),
    Glob,
}

/// One import a `use` declaration makes: the path it imports and what it
/// binds that to.
struct Import {
    path: Vec<String>,
    bound: Bound,
}

/// The crate module at `path`, the program's path to it from a dependency's
/// name, in the program whose manifest is `manifest`. `None` when Cargo
/// can't describe the graph offline or the path names no module.
pub(crate) fn locate(manifest: &Path, path: &[ImmutableString]) -> Option<Arc<Located>> {
    Graph::current(manifest)?.located(path)
}

impl Graph {
    /// [`locate`] in this graph: the crate module at `path`, found once.
    pub(crate) fn located(&self, path: &[ImmutableString]) -> Option<Arc<Located>> {
        if let Some(found) = self.located.borrow().get(path) {
            return found.clone();
        }
        let found = self.locate(path).map(Arc::new);
        self.located
            .borrow_mut()
            .insert(path.to_vec(), found.clone());
        found
    }

    /// [`locate`] of the module at `path`, before it is remembered.
    fn locate(&self, path: &[ImmutableString]) -> Option<Located> {
        let named = self
            .index(&self.root)
            .zip(path.first())
            .is_some_and(|(root, first)| self.dependency(root, first).is_some());
        let module = self.module(path)?;
        let direct = self
            .index(&self.root)
            .and_then(|root| self.node(root))
            .and_then(|node| {
                node.dependencies
                    .iter()
                    .find(|edge| self.index(&edge.package) == Some(module.package))
            })
            .map(|edge| ImmutableString::from(edge.name.as_str()));
        let package = self.packages[module.package].clone();
        let mount: Option<Box<[ImmutableString]>> = self
            .globbed_privately(&module)
            .then(|| path[..path.len() - 1].into());
        // A module globbed into its parent is named where the parent is, which
        // may be private too, as arboard's `mod platform;` holding `mod osx;
        // pub use osx::*;` is.
        let nameable = self.nameable(mount.as_deref().unwrap_or(path));
        // A module below a privately declared module that an ancestor
        // globs publicly is named through that glob, as rustc lets
        // another crate (#2904).
        let route = (!nameable && mount.is_none())
            .then(|| self.route(&module))
            .flatten()
            .and_then(|route| {
                let first = path.first()?;
                Some(std::iter::once(first.clone()).chain(route).collect())
            });
        let nameable = nameable || route.is_some();
        let reexported = if nameable {
            Vec::new()
        } else {
            self.reexported(&module)
        };
        let mut located = Located {
            children: self.child_routes(&module),
            ancestors: self.ancestor_routes(&module),
            features: self.features(module.package).to_vec(),
            nameable,
            mount,
            route,
            named,
            direct,
            // Only an inline module's text starts past its file's start.
            inline: (module.offset > 0).then(|| module.offset..module.offset + module.text.len()),
            file: module.file,
            package,
            module: module.path.into_boxed_slice(),
            reexported: Vec::new(),
        };
        if let Some(alias) = located.alias() {
            located.reexported = reexported
                .into_iter()
                .map(|(name, route)| {
                    let path = std::iter::once(alias.clone())
                        .chain(route)
                        .chain(std::iter::once(ImmutableString::from(name.as_str())))
                        .collect();
                    (name, path)
                })
                .collect();
        }
        Some(located)
    }

    /// Each type `module` declares that one of its ancestors another crate
    /// can name re-exports under its own name, by a public `use` of it or
    /// a public glob of the module, with that ancestor's route from the
    /// crate's root ([`Graph::route`]), nearest ancestor first.
    fn reexported(&self, module: &Module) -> Vec<(String, Vec<ImmutableString>)> {
        let mut left = self
            .parsed(module)
            .declared
            .iter()
            .map(|(_, name)| name.clone())
            .collect::<std::collections::BTreeSet<_>>();
        let same = |other: &Module| other.package == module.package && other.path == module.path;
        let mut found = Vec::new();
        let mut at = self.parent(module);
        while let Some(ancestor) = at {
            if left.is_empty() {
                break;
            }
            if let Some(route) = self.route(&ancestor) {
                let parsed = self.parsed(&ancestor);
                for import in &parsed.public_imports {
                    let named = match &import.bound {
                        Bound::Glob => self
                            .resolve(&ancestor, &import.path, HOPS)
                            .filter(|globbed| same(globbed))
                            .map(|_| left.iter().cloned().collect::<Vec<_>>()),
                        Bound::Name(name) => import
                            .path
                            .split_last()
                            .filter(|(last, _)| *last == name && left.contains(name))
                            .and_then(|(_, parent)| self.resolve(&ancestor, parent, HOPS))
                            .filter(|parent| same(parent))
                            .map(|_| vec![name.clone()]),
                    };
                    for name in named.into_iter().flatten() {
                        left.remove(&name);
                        found.push((name, route.clone()));
                    }
                }
            }
            at = self.parent(&ancestor);
        }
        found
    }
}

/// The program's package graph whose manifest is `manifest`, as Cargo
/// resolves it offline (the crate index reads it, `crate_source::index`).
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the check reads the crate index from D1120's next step on"
    )
)]
pub(crate) fn graph(manifest: &Path) -> Option<Rc<Graph>> {
    Graph::current(manifest)
}

#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the check reads the crate index from D1120's next step on"
    )
)]
impl Graph {
    /// The program's own package, by its index.
    pub(crate) fn root_package(&self) -> Option<usize> {
        self.index(&self.root)
    }

    /// The id of each package of the graph.
    pub(crate) fn package_ids(&self) -> impl Iterator<Item = &str> {
        self.packages.iter().map(|package| package.id.as_str())
    }

    /// The package whose id is `id`, by its index.
    pub(crate) fn index_of(&self, id: &str) -> Option<usize> {
        self.index(id)
    }

    /// The package at `index`.
    pub(crate) fn package(&self, index: usize) -> &Package {
        &self.packages[index]
    }

    /// The crate name and root file of the library of the package at
    /// `index`, which a binary-only package lacks.
    pub(crate) fn library(&self, index: usize) -> Option<(&str, &Path)> {
        let library = self.packages[index].library.as_ref()?;
        Some((&library.name, &library.root))
    }

    /// The package whose library is named `name`, as the program's hidden
    /// dependency on it names it ([`hidden_name`]).
    pub(crate) fn library_named(&self, name: &str) -> Option<usize> {
        self.packages.iter().position(|package| {
            package
                .library
                .as_ref()
                .is_some_and(|library| *library.name == *name)
        })
    }

    /// The crate the program's hidden dependency `segment` names, by its
    /// library's name: `iced_widget` of `__rawr_source_iced_widget`.
    pub(crate) fn hidden_library(segment: &str) -> Option<&str> {
        segment.strip_prefix(HIDDEN)
    }

    /// The package the package `from` names `name` by.
    pub(crate) fn dependency_named(&self, from: usize, name: &str) -> Option<usize> {
        self.dependency(from, name)
    }

    /// Each package the package `from` depends on, by the name its code
    /// writes it by and its index.
    pub(crate) fn dependencies_of(&self, from: usize) -> impl Iterator<Item = (&str, usize)> {
        self.node(from).into_iter().flat_map(move |node| {
            node.dependencies
                .iter()
                .filter_map(move |edge| Some((edge.name.as_str(), self.index(&edge.package)?)))
        })
    }

    /// The features Cargo resolved for the package at `index`.
    pub(crate) fn features_of(&self, index: usize) -> &[String] {
        self.features(index)
    }

    /// The text of `file` of the package at `index`, as its features select
    /// its items, read once while the file holds what it held.
    pub(crate) fn text_of(&self, index: usize, file: &Path) -> Option<Arc<str>> {
        self.text(index, file)
    }

    /// The index of the package at `index`, read once while its files
    /// hold what they held, whichever crate index asks: a load's linked
    /// walk and its prepared walk read each package once between them,
    /// as each round after them does. `store` keeps a registry or git
    /// package's (`index::store::indexed`).
    pub(crate) fn indexed(
        &self,
        index: usize,
        store: Option<&Path>,
    ) -> Arc<super::index::package::Package> {
        if let Some(package) = self.indexes.borrow().get(&index) {
            return Arc::clone(package);
        }
        let package = Arc::new(super::index::store::indexed(self, index, store));
        self.indexes
            .borrow_mut()
            .insert(index, Arc::clone(&package));
        package
    }
}

/// The types the crate module at `path` (as [`locate`] takes it) brings
/// into scope by its `use` declarations, each by the name it binds and
/// with the traits its definition derives, wherever that definition is:
/// `iced_widget`'s `container` names `iced_core`'s `Border` through
/// `use crate::core::border::{self, Border}`, which derives `Default`.
/// The crate compiles those derives once, so the runner binds them as it
/// binds the module's own concrete items (`bound`). Empty when Cargo can't
/// describe the graph offline.
pub(crate) fn imported(manifest: &Path, path: &[ImmutableString]) -> Arc<[super::bound::Derived]> {
    let Some(graph) = Graph::current(manifest) else {
        return Arc::default();
    };
    if let Some(found) = graph.imported.borrow().get(path) {
        return Arc::clone(found);
    }
    let found = Arc::<[_]>::from(graph.imports_of(path));
    graph
        .imported
        .borrow_mut()
        .insert(path.to_vec(), Arc::clone(&found));
    found
}

impl Graph {
    /// [`imported`] of the module at `path`, before it is remembered.
    fn imports_of(&self, path: &[ImmutableString]) -> Vec<super::bound::Derived> {
        let Some(module) = self.module(path) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for import in &self.parsed(&module).imports {
            let Bound::Name(name) = &import.bound else {
                continue;
            };
            let Some((last, parent)) = import.path.split_last() else {
                continue;
            };
            if parent.is_empty() {
                continue;
            }
            let Some(defined) = self
                .resolve(&module, parent, HOPS)
                .and_then(|parent| self.definition(&parent, last, HOPS))
            else {
                continue;
            };
            let spell = |word: &str| {
                if word == last.as_str() {
                    return Some(name.clone());
                }
                self.spelling(&module, &defined, word)
            };
            let key = ((defined.package, defined.path.clone()), last.clone());
            let known = self.written.borrow().get(&key).cloned();
            let written = known.unwrap_or_else(|| {
                let written = Arc::new(super::bound::written_derived(&defined.text, last));
                self.written.borrow_mut().insert(key, Arc::clone(&written));
                written
            });
            if let Some(derived) = written
                .as_ref()
                .as_ref()
                .and_then(|written| written.spelled(last, &spell))
            {
                found.push(derived.defined_at(self.prepared_path(&defined), last));
            }
        }
        found
    }

    /// The path of `module` in the prepared set: its crate by the name the
    /// program's package writes it by, else by its library's, then its
    /// modules (`prepared::linked_roots`).
    fn prepared_path(&self, module: &Module) -> Box<[ImmutableString]> {
        let root = self
            .root_package()
            .and_then(|root| {
                self.dependencies_of(root)
                    .find(|(_, index)| *index == module.package)
                    .map(|(name, _)| ImmutableString::from(name.replace('-', "_")))
            })
            .or_else(|| {
                self.library(module.package)
                    .map(|(library, _)| ImmutableString::from(library))
            })
            .unwrap_or_default();
        std::iter::once(root)
            .chain(module.path.iter().cloned())
            .collect()
    }
}

/// Each crate the package `id` of the program's graph at `manifest` names
/// by a dependency of its own, as rustc's extern prelude has it, with the
/// program's name for that crate: its own dependency's, else its hidden
/// one's (`hidden_name`), sorted; and the hidden dependencies those take.
/// harfrust's `use read_fonts::tables::aat::*;` is
/// `__rawr_source_read_fonts::tables::aat` to a program that names
/// read-fonts by no dependency of its own.
pub(crate) fn externs(manifest: &Path, id: &str) -> Externs {
    let Some(graph) = Graph::current(manifest) else {
        return Default::default();
    };
    if let Some(found) = graph.externs.borrow().get(id) {
        return found.clone();
    }
    let found = graph.externs_of(id);
    graph
        .externs
        .borrow_mut()
        .insert(id.to_owned(), found.clone());
    found
}

/// The crates a package names by a dependency of its own, each with the
/// program's name for it, and the program's hidden dependencies on those
/// it has none of its own on ([`externs`]).
pub(crate) type Externs = (Vec<(ImmutableString, ImmutableString)>, Vec<Dependency>);

impl Graph {
    /// [`externs`] of the package `id`, before it is remembered.
    fn externs_of(&self, id: &str) -> Externs {
        let (Some(root), Some(package)) = (self.root_package(), self.index_of(id)) else {
            return Default::default();
        };
        let direct = self
            .dependencies_of(root)
            .map(|(name, index)| (index, ImmutableString::from(name)))
            .collect::<BTreeMap<_, _>>();
        let mut externs = Vec::new();
        let mut hidden = Vec::new();
        for (name, index) in self.dependencies_of(package) {
            let alias = match direct.get(&index) {
                Some(alias) => alias.clone(),
                None => {
                    let Some((library, _)) = self.library(index) else {
                        continue;
                    };
                    let alias = hidden_name(library);
                    hidden.extend(hidden_dependency(self.package(index), alias.clone()));
                    alias
                }
            };
            externs.push((ImmutableString::from(name), alias));
        }
        externs.sort();
        externs.dedup();
        (externs, hidden)
    }
}

/// The program's dependency `alias` on `package`, at its source and
/// version, with none of its own features: the source Cargo resolved.
fn hidden_dependency(package: &Package, alias: ImmutableString) -> Option<Dependency> {
    let source = match package.source.as_deref() {
        None => Source::Path(package.directory.clone()),
        Some(source) if source.starts_with("registry+") => Source::Registry {
            version: format!("={}", package.version),
        },
        Some(source) => {
            let (url, reference) = GitReference::parse_source(source)?;
            Source::Git {
                url: url.to_owned(),
                reference,
                version: None,
            }
        }
    };
    Some(Dependency {
        key: alias.to_string(),
        alias,
        package: Some(package.name.clone()),
        source,
        features: Box::default(),
        default_features: false,
        optional: false,
        span: rawr_runtime::Span::NONE,
    })
}

/// The name of the program's hidden dependency on the crate `name`.
pub(crate) fn hidden_name(name: &str) -> ImmutableString {
    format!("{HIDDEN}{name}").into()
}

impl Located {
    /// The program's path to the program module that holds the items of
    /// this module, which `path`, the program's path to it from a crate's
    /// name, locates: the one path a load that opens it, a piece of it and
    /// the running build's registry all name it by (D1186.2). A module
    /// globbed into its parent is its parent's ([`Located::mount`]); one of
    /// a crate the program reaches only through others is under the
    /// program's hidden dependency on that crate, as
    /// `__rawr_source_iced_core::widget::tree` for
    /// `iced_core::widget::tree` behind `iced`; any other is `path`.
    pub(crate) fn program_path(&self, path: &[ImmutableString]) -> Box<[ImmutableString]> {
        let Some((first, _)) = path.split_first() else {
            return Box::default();
        };
        if let Some(mount) = self.mounted(first) {
            return mount;
        }
        match self.hidden_path() {
            Some(hidden) => hidden,
            None => path.into(),
        }
    }

    /// The name the program's build links the crate `first`, a path's
    /// first segment, by: `first` when the program names the crate by it,
    /// else the program's own dependency on the crate, else its hidden one.
    pub(crate) fn linked(&self, first: &ImmutableString) -> ImmutableString {
        if self.named || Graph::hidden_library(first).is_some() {
            first.clone()
        } else if let Some(direct) = &self.direct {
            direct.clone()
        } else {
            hidden_name(first)
        }
    }

    /// The program's path to the module whose items a module globbed into
    /// its parent are ([`Located::mount`]), from `first`, the first segment
    /// of the program's path to it, as the program's build links it.
    pub(crate) fn mounted(&self, first: &ImmutableString) -> Option<Box<[ImmutableString]>> {
        let mount = self.mount.as_deref()?;
        Some(
            std::iter::once(self.linked(first))
                .chain(mount.iter().skip(1).cloned())
                .collect(),
        )
    }

    /// The program's path to a module the program names through a public
    /// glob of a privately declared ancestor ([`Located::route`]), from
    /// `first`, the first segment of the program's path to it, as the
    /// program's build links it.
    pub(crate) fn routed(&self, first: &ImmutableString) -> Option<Box<[ImmutableString]>> {
        let route = self.route.as_deref()?;
        Some(
            std::iter::once(self.linked(first))
                .chain(route.iter().skip(1).cloned())
                .collect(),
        )
    }

    /// The program's path to the module under its crate's linked name, when
    /// the program names the crate by no dependency of its own.
    pub(crate) fn hidden_path(&self) -> Option<Box<[ImmutableString]>> {
        if self.named {
            return None;
        }
        let alias = self.alias()?;
        Some(
            std::iter::once(alias)
                .chain(self.module.iter().cloned())
                .collect(),
        )
    }

    /// The name of the program's dependency on the defining crate, which
    /// the module's `crate::` names: `__rawr_source_iced_widget`.
    /// A crate the program depends on itself is named by that dependency.
    pub(crate) fn alias(&self) -> Option<ImmutableString> {
        if let Some(direct) = &self.direct {
            return Some(direct.clone());
        }
        let library = self.package.library.as_ref()?;
        Some(hidden_name(&library.name))
    }

    /// The program's dependency on the defining crate, by [`Located::alias`]:
    /// the version or commit Cargo resolved, with no features of its own,
    /// so the graph Cargo resolves stays the program's, or the path of a
    /// path package the program reaches only through another crate. `None`
    /// for a path package the program names itself.
    pub(crate) fn dependency(&self) -> Option<Dependency> {
        // A crate the program depends on itself is linked by that
        // dependency (D1120.4).
        if self.direct.is_some() {
            return None;
        }
        let source = match self.package.source.as_deref() {
            Some(source) => source,
            // A path package the program reaches only through another
            // crate, as the fixture's `parts` behind `events`, by its path.
            None => return self.hidden(Source::Path(self.package.directory.clone())),
        };
        let source = if source.starts_with("registry+") {
            Source::Registry {
                version: format!("={}", self.package.version),
            }
        } else {
            let (url, reference) = GitReference::parse_source(source)?;
            Source::Git {
                url: url.to_owned(),
                reference,
                version: None,
            }
        };
        self.hidden(source)
    }

    /// The program's hidden dependency on the defining crate at `source`.
    fn hidden(&self, source: Source) -> Option<Dependency> {
        let alias = self.alias()?;
        Some(Dependency {
            key: alias.to_string(),
            alias,
            package: Some(self.package.name.clone()),
            source,
            features: Box::default(),
            default_features: false,
            optional: false,
            span: rawr_runtime::Span::NONE,
        })
    }
}

impl Package {
    /// A package named `name` in `directory`, from `source` (none for a
    /// path package), with no library.
    #[cfg(test)]
    pub(crate) fn fixture(name: &str, directory: PathBuf, source: Option<&str>) -> Self {
        Self {
            id: format!("{name} 0.1.0"),
            name: name.to_owned(),
            directory,
            source: source.map(str::to_owned),
            version: "0.1.0".to_owned(),
            library: None,
        }
    }
}

impl Graph {
    /// `cargo metadata` of the program whose manifest is `manifest`, read
    /// offline for the platform its build targets. Unfiltered, Cargo needs
    /// every platform's packages on disk, and a lock that names one no build
    /// here downloaded (an Android-only crate on a Mac) fails the read.
    fn read(manifest: &Path) -> Option<Self> {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut command = Command::new(cargo);
        command
            .args(["metadata", "--format-version", "1", "--offline"])
            .arg("--manifest-path")
            .arg(manifest);
        if let Some(platform) = platform(manifest) {
            command.arg("--filter-platform").arg(platform);
        }
        let output = command.output().ok()?;
        if !output.status.success() {
            // A program whose crate graph can't be read keeps every crate
            // use native, so say why rather than fail later in rustc.
            let reason = String::from_utf8_lossy(&output.stderr);
            let reason = reason
                .lines()
                .find(|line| line.starts_with("error"))
                .unwrap_or("cargo metadata failed");
            eprintln!(
                "warning: couldn't read the crate graph of {}: {reason}",
                manifest.display()
            );
            return None;
        }
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
        let packages: Vec<Package> = json["packages"]
            .as_array()?
            .iter()
            .filter_map(package)
            .collect();
        let mut nodes: Vec<Node> = json["resolve"]["nodes"]
            .as_array()?
            .iter()
            .filter_map(node)
            .collect();
        // `cargo metadata` unifies each package's features over every
        // platform and enables a weak `dep?/feature` of a dependency that
        // isn't on: euclid's `std` through kurbo's `euclid?/std` where
        // kurbo's `euclid` is off, and it keeps that dependency as a node
        // and an edge, as palette is ratatui-core's through
        // `palette?/std`. The build's unit graph says which packages Cargo
        // builds and what rustc compiles each with: a package it never
        // builds is no part of the program.
        if let Some(built) = built_features(manifest) {
            let root = json["resolve"]["root"].as_str();
            nodes
                .retain(|node| Some(node.id.as_str()) == root || built.packages.contains(&node.id));
            for node in &mut nodes {
                node.dependencies
                    .retain(|edge| built.packages.contains(&edge.package));
                if let Some(features) = built.features.get(&node.id) {
                    node.features.clone_from(features);
                }
            }
        }
        // Cargo's view follows the manifest, the lock and each manifest of
        // a package with no registry or git source; the others never change.
        let lock = json["workspace_root"]
            .as_str()
            .map(|root| Path::new(root).join("Cargo.lock"));
        let stamps = std::iter::once(manifest.to_path_buf())
            .chain(lock)
            .chain(
                packages
                    .iter()
                    .filter(|package| package.source.is_none())
                    .map(|package| package.directory.join("Cargo.toml")),
            )
            .map(|file| {
                let stamp = stamp(&file);
                (file, stamp)
            })
            .collect();
        Some(Self {
            packages,
            nodes,
            root: json["resolve"]["root"].as_str()?.to_owned(),
            texts: RefCell::new(BTreeMap::new()),
            changing: RefCell::new(Vec::new()),
            stamped: std::cell::Cell::new(LOAD.get()),
            children: RefCell::new(BTreeMap::new()),
            parsed: RefCell::new(BTreeMap::new()),
            definitions: RefCell::new(BTreeMap::new()),
            homes: RefCell::new(BTreeMap::new()),
            imported: RefCell::new(BTreeMap::new()),
            located: RefCell::new(BTreeMap::new()),
            externs: RefCell::new(BTreeMap::new()),
            written: RefCell::new(BTreeMap::new()),
            indexes: RefCell::new(BTreeMap::new()),
            stamps,
        })
    }

    /// The program's graph whose manifest is `manifest`: the one read
    /// before while the files it was read from hold what they held, its
    /// module texts and what was found in them kept unless one of those
    /// files changed; else read anew.
    fn current(manifest: &Path) -> Option<Rc<Self>> {
        let kept = GRAPHS.with_borrow(|graphs| graphs.get(manifest).cloned());
        let load = LOAD.get();
        if let Some(graph) = &kept
            && load.is_some()
            && graph.stamped.get() == load
        {
            return kept;
        }
        if let Some(graph) = kept
            && graph.stamps.iter().all(|(file, was)| stamp(file) == *was)
        {
            graph.keep_current_texts();
            graph.stamped.set(load);
            return Some(graph);
        }
        let graph = Rc::new(Self::read(manifest)?);
        GRAPHS.with_borrow_mut(|graphs| graphs.insert(manifest.to_path_buf(), Rc::clone(&graph)));
        Some(graph)
    }

    /// Forgets the texts of files that changed since they were read, and
    /// with them what was found in a module of a package that holds one or
    /// depends on one, which may follow them. A package's modules read
    /// only its own and its dependencies' texts, so an edit to the
    /// program's own sources keeps what was found in every crate's
    /// (D1152.2).
    fn keep_current_texts(&self) {
        let texts = self.texts.borrow();
        let changed = self
            .changing
            .borrow()
            .iter()
            .filter(|(file, _)| texts.get(file).is_none_or(|(was, _)| stamp(file) != *was))
            .map(|(_, package)| *package)
            .collect::<BTreeSet<_>>();
        drop(texts);
        if changed.is_empty() {
            return;
        }
        self.indexes
            .borrow_mut()
            .retain(|package, _| !changed.contains(package));
        let stale = self.dependents(changed);
        let fresh = |package: &usize| !stale.contains(package);
        let forgotten = self
            .changing
            .borrow()
            .iter()
            .filter(|(_, package)| !fresh(package))
            .map(|(file, _)| file.clone())
            .collect::<BTreeSet<_>>();
        self.changing
            .borrow_mut()
            .retain(|(file, _)| !forgotten.contains(file));
        self.texts
            .borrow_mut()
            .retain(|file, _| !forgotten.contains(file));
        self.children
            .borrow_mut()
            .retain(|lookup, _| fresh(&lookup.package));
        self.parsed
            .borrow_mut()
            .retain(|(package, _), _| fresh(package));
        self.definitions
            .borrow_mut()
            .retain(|lookup, _| fresh(&lookup.package));
        self.homes
            .borrow_mut()
            .retain(|lookup, _| fresh(&lookup.package));
        self.written
            .borrow_mut()
            .retain(|((package, _), _), _| fresh(package));
        // What a crate module imports is kept by the program's path to it,
        // which names no package: it reads the program's own package only
        // where no other package was stale.
        if stale
            .iter()
            .any(|package| Some(*package) != self.root_package())
        {
            self.imported.borrow_mut().clear();
            self.located.borrow_mut().clear();
        }
    }

    /// `changed` and each package that depends on one of them, directly or
    /// through another.
    fn dependents(&self, changed: BTreeSet<usize>) -> BTreeSet<usize> {
        let mut stale = changed;
        loop {
            let more = (0..self.packages.len())
                .filter(|package| !stale.contains(package))
                .filter(|package| {
                    self.dependencies_of(*package)
                        .any(|(_, dependency)| stale.contains(&dependency))
                })
                .collect::<Vec<_>>();
            if more.is_empty() {
                return stale;
            }
            stale.extend(more);
        }
    }

    /// What `module`'s text declares, read once.
    fn parsed(&self, module: &Module) -> Arc<Parsed> {
        let key = (module.package, module.path.clone());
        if let Some(parsed) = self.parsed.borrow().get(&key) {
            return Arc::clone(parsed);
        }
        let parsed = Arc::new(Parsed::of(&module.text));
        self.parsed.borrow_mut().insert(key, Arc::clone(&parsed));
        parsed
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.packages.iter().position(|package| package.id == id)
    }

    fn node(&self, package: usize) -> Option<&Node> {
        let id = &self.packages[package].id;
        self.nodes.iter().find(|node| node.id == *id)
    }

    /// The package `from` names `name`.
    fn dependency(&self, from: usize, name: &str) -> Option<usize> {
        let edge = self
            .node(from)?
            .dependencies
            .iter()
            .find(|edge| edge.name == name)?;
        self.index(&edge.package)
    }

    /// The one package the program's graph holds whose library code names
    /// `name`, as `iced_core` behind `iced`'s re-exports, which hide its
    /// `widget::tree` from the program: where a crate module the program
    /// can't name is (#2698).
    fn reached(&self, name: &str) -> Option<usize> {
        let mut named = self.packages.iter().enumerate().filter(|(_, package)| {
            package
                .library
                .as_ref()
                .is_some_and(|library| library.name == name)
        });
        let (index, _) = named.next()?;
        named.next().is_none().then_some(index)
    }

    /// The features Cargo resolved for `package`.
    fn features(&self, package: usize) -> &[String] {
        self.node(package).map_or(&[], |node| &node.features)
    }

    /// The text of `file` of `package`, as its features select its items.
    fn text(&self, package: usize, file: &Path) -> Option<Arc<str>> {
        if let Some((_, text)) = self.texts.borrow().get(file) {
            return Some(Arc::clone(text));
        }
        let features = Enabled::of_names(self.features(package).iter().map(String::as_str))
            .with_target(super::built_target());
        let read = stamp(file);
        let text: Arc<str> =
            polyglot::cfg_resolved(&std::fs::read_to_string(file).ok()?, &features).into();
        if self.packages[package].source.is_none() {
            self.changing
                .borrow_mut()
                .push((file.to_path_buf(), package));
        }
        self.texts
            .borrow_mut()
            .insert(file.to_path_buf(), (read, Arc::clone(&text)));
        Some(text)
    }

    /// The root module of `package`'s library. A proc-macro crate has
    /// none another crate reaches: rustc gives a crate that depends on it
    /// only its macros, which run where that crate is compiled, so
    /// instability's `lib.rs` is no module of a ratatui program.
    fn root_module(&self, package: usize) -> Option<Module> {
        let library = self.packages[package].library.as_ref()?;
        if library.proc_macro {
            return None;
        }
        let file = library.root.clone();
        Some(Module {
            package,
            path: Vec::new(),
            text: self.text(package, &file)?,
            offset: 0,
            directory: file.parent()?.to_path_buf(),
            file,
        })
    }

    /// The module `name` names in `module`: a child it declares, a module
    /// one of its `use` declarations binds to `name`, or one its globs
    /// bring in. `hops` bounds the re-exports followed.
    fn child(&self, module: &Module, name: &str, hops: usize) -> Option<Module> {
        let lookup = Lookup {
            package: module.package,
            path: module.path.clone(),
            name: name.to_owned(),
        };
        if let Some(known) = self.children.borrow().get(&lookup) {
            return known.clone();
        }
        self.children.borrow_mut().insert(lookup.clone(), None);
        let found = self.look_up(module, name, hops);
        self.children.borrow_mut().insert(lookup, found.clone());
        found
    }

    /// [`Graph::child`], before it is remembered.
    fn look_up(&self, module: &Module, name: &str, hops: usize) -> Option<Module> {
        let hops = hops.checked_sub(1)?;
        let parsed = self.parsed(module);
        let declared = parsed.modules.iter().find(|item| item.name == name);
        if let Some(item) = declared {
            let mut path = module.path.clone();
            path.push(name.into());
            let directory = module.directory.join(name);
            if let Some(inline) = &item.inline {
                return Some(Module {
                    package: module.package,
                    path,
                    file: module.file.clone(),
                    text: module.text[inline.clone()].into(),
                    offset: module.offset + inline.start,
                    directory,
                });
            }
            let flat = module.directory.join(format!("{name}.rs"));
            let file = if flat.is_file() {
                flat
            } else {
                directory.join("mod.rs")
            };
            return Some(Module {
                package: module.package,
                path,
                text: self.text(module.package, &file)?,
                offset: 0,
                file,
                directory,
            });
        }
        if let Some(import) = parsed.named(name) {
            return self.resolve(module, &import.path, hops);
        }
        parsed
            .globs()
            .filter_map(|import| self.resolve(module, &import.path, hops))
            .find_map(|globbed| self.child(&globbed, name, hops))
    }

    /// The module `path` names, written in `module`: from its crate's
    /// root (`crate`), from itself or its parents (`self`, `super`), from
    /// a dependency's root, or from a name it binds.
    fn resolve(&self, module: &Module, path: &[String], hops: usize) -> Option<Module> {
        let (first, rest) = path.split_first()?;
        let mut current = match first.as_str() {
            "crate" => self.root_module(module.package)?,
            "self" => module.clone(),
            "super" => self.parent(module)?,
            // Rust 2018 rejects a name that is both a dependency and an
            // item of the module, so the dependency is the one.
            _ => match self.dependency(module.package, first) {
                Some(package) => self.root_module(package)?,
                None => self.child(module, first, hops)?,
            },
        };
        for segment in rest {
            current = match segment.as_str() {
                "super" => self.parent(&current)?,
                "self" => current,
                _ => self.child(&current, segment, hops)?,
            };
        }
        Some(current)
    }

    /// The module at `path`, the program's path to it from a dependency's
    /// name ([`locate`]).
    fn module(&self, path: &[ImmutableString]) -> Option<Module> {
        let (first, rest) = path.split_first()?;
        let root = self.index(&self.root)?;
        // A path from the program's hidden dependency on a crate starts at
        // that crate's library, as the build binds it there.
        let mut module = self.root_module(
            self.dependency(root, first)
                .or_else(|| self.reached(first))
                .or_else(|| self.library_named(Self::hidden_library(first)?))?,
        )?;
        for segment in rest {
            module = self.child(&module, segment, HOPS)?;
        }
        Some(module)
    }

    /// The module that defines the type `name` names in `module`: itself,
    /// or the one a `use` of `module` binding `name`, or one of its globs,
    /// reaches.
    fn definition(&self, module: &Module, name: &str, hops: usize) -> Option<Module> {
        let lookup = Lookup {
            package: module.package,
            path: module.path.clone(),
            name: name.to_owned(),
        };
        if let Some(known) = self.definitions.borrow().get(&lookup) {
            return known.clone();
        }
        self.definitions.borrow_mut().insert(lookup.clone(), None);
        let found = self.define(module, name, hops);
        self.definitions.borrow_mut().insert(lookup, found.clone());
        found
    }

    /// [`Graph::definition`], before it is remembered.
    fn define(&self, module: &Module, name: &str, hops: usize) -> Option<Module> {
        let hops = hops.checked_sub(1)?;
        let parsed = self.parsed(module);
        if parsed.declares(&["struct", "enum"], name) {
            return Some(module.clone());
        }
        if let Some(import) = parsed.named(name) {
            let (last, parent) = import.path.split_last()?;
            let parent = self.resolve(module, parent, hops)?;
            return self.definition(&parent, last, hops);
        }
        parsed
            .globs()
            .filter_map(|import| self.resolve(module, &import.path, hops))
            .find_map(|globbed| self.definition(&globbed, name, hops))
    }

    /// The path by which `opening` writes `word`, a name the text of
    /// `defining` starts a path with, so both name one item: `word` itself
    /// where `opening` binds it to the item `defining` does, else a path
    /// through the crate that defines it (`crate_path`) or std's own.
    /// `None` when `opening` has no such path, as for a private item of
    /// another crate or a name only a glob brings in.
    fn spelling(&self, opening: &Module, defining: &Module, word: &str) -> Option<String> {
        match word {
            "crate" => return self.crate_path(opening, defining.package),
            "self" => return self.module_path(opening, defining),
            "super" => return self.module_path(opening, &self.parent(defining)?),
            _ => {}
        }
        let home = self.home(defining, word, HOPS);
        if home.is_some() && self.home(opening, word, HOPS) == home {
            return Some(word.to_owned());
        }
        let parsed = self.parsed(defining);
        let Some(import) = parsed.named(word) else {
            // A path from std's crates, which every module names alike
            // unless it binds the name to an item of its own.
            if home.is_none() && matches!(word, "std" | "core" | "alloc") {
                return Some(word.to_owned());
            }
            // A name no item, import or crate glob of the module binds
            // comes from a glob of std's crates, as glam's `Shl` from `use
            // core::ops::*;`: one such glob is the name's path, as rustc
            // resolves it. Several leave which one open. `Self` is no
            // glob's.
            if home.is_none() && word != "Self" {
                let mut globs = parsed.globs().filter(|import| {
                    import
                        .path
                        .first()
                        .is_some_and(|first| matches!(first.as_str(), "std" | "core" | "alloc"))
                });
                if let (Some(glob), None) = (globs.next(), globs.next()) {
                    return Some(format!("{}::{word}", glob.path.join("::")));
                }
            }
            // The defining module's own item.
            home.filter(|(package, path)| *package == defining.package && *path == defining.path)?;
            let module = self.module_path(opening, defining)?;
            return Some(format!("{module}::{word}"));
        };
        let (first, rest) = import.path.split_first()?;
        if matches!(first.as_str(), "std" | "core" | "alloc") {
            return Some(import.path.join("::"));
        }
        let start = match first.as_str() {
            "crate" => self.crate_path(opening, defining.package)?,
            "self" => self.module_path(opening, defining)?,
            "super" => self.module_path(opening, &self.parent(defining)?)?,
            _ => match self.dependency(defining.package, first) {
                Some(package) => self.crate_path(opening, package)?,
                None => format!("{}::{first}", self.module_path(opening, defining)?),
            },
        };
        Some(
            std::iter::once(start)
                .chain(rest.iter().cloned())
                .collect::<Vec<_>>()
                .join("::"),
        )
    }

    /// The path by which `opening` writes the module `module`, which
    /// another crate names. One its parent globs publicly is written as its
    /// parent. A module no other crate can name, as iced_core's `mod
    /// angle;`, has none: its crate is compiled unchanged (D1197.1).
    fn module_path(&self, opening: &Module, module: &Module) -> Option<String> {
        let root = self.crate_path(opening, module.package)?;
        let written = std::iter::once(root)
            .chain(self.route(module)?.iter().map(ToString::to_string))
            .collect::<Vec<_>>();
        Some(written.join("::"))
    }

    /// The path from its crate's root by which another crate reaches the
    /// items of `module`: its own when it can name it, its parent's route
    /// when the parent globs it publicly, and its parent's route and its
    /// name when the parent declares it `pub` and is reached so, else
    /// none.
    fn route(&self, module: &Module) -> Option<Vec<ImmutableString>> {
        if self.named(module) {
            return Some(module.path.clone());
        }
        let (name, parent) = (module.path.last()?, self.parent(module)?);
        if self.globbed_privately(module) {
            // Its items are its parent's, as `mod helpers; pub use
            // helpers::*;` gives them.
            return self.route(&parent);
        }
        // A `pub mod` of a module reached through a glob is reached there,
        // as `mod root { pub mod org { .. } }` beside `pub use root::*;`
        // gives `org` (#2904).
        let exported = self
            .parsed(&parent)
            .modules
            .iter()
            .any(|item| item.name == name.as_str() && item.exported);
        if !exported {
            return None;
        }
        let mut route = self.route(&parent)?;
        route.push(name.clone());
        Some(route)
    }

    /// Each module `module` declares, by name, sorted, with the path from
    /// its crate's root another crate reaches its items by
    /// ([`Graph::route`]).
    fn child_routes(&self, module: &Module) -> Vec<(ImmutableString, Box<[ImmutableString]>)> {
        let mut routes: Vec<_> = self
            .parsed(module)
            .modules
            .iter()
            .filter_map(|item| {
                let child = self.child(module, &item.name, HOPS)?;
                Some((
                    ImmutableString::from(item.name.as_str()),
                    self.route(&child)?.into(),
                ))
            })
            .collect();
        routes.sort();
        routes.dedup_by(|a, b| a.0 == b.0);
        routes
    }

    /// The [`Graph::child_routes`] of each of `module`'s ancestors, from
    /// its crate's root down.
    fn ancestor_routes(&self, module: &Module) -> Vec<ChildRoutes> {
        let mut routes = Vec::new();
        let Some(mut at) = self.root_module(module.package) else {
            return routes;
        };
        for segment in &module.path {
            routes.push(self.child_routes(&at));
            let Some(child) = self.child(&at, segment, HOPS) else {
                break;
            };
            at = child;
        }
        routes
    }

    /// Whether another crate can name `module` from its crate's root
    /// ([`Graph::exports`] at each segment).
    fn named(&self, module: &Module) -> bool {
        let Some(mut at) = self.root_module(module.package) else {
            return false;
        };
        for segment in &module.path {
            if !self.exports(&at, segment, HOPS) {
                return false;
            }
            let Some(child) = self.child(&at, segment, HOPS) else {
                return false;
            };
            at = child;
        }
        true
    }

    /// The path by which `opening` writes the root of the package
    /// `package`: `crate` for its own, or `crate::alias` where its crate's
    /// root binds the package's root, as `iced_widget`'s `pub use
    /// iced_renderer::core` binds iced_core's through iced_renderer's own
    /// re-export, since an opened module reaches another crate only
    /// through its own crate's paths.
    fn crate_path(&self, opening: &Module, package: usize) -> Option<String> {
        if opening.package == package {
            return Some("crate".to_owned());
        }
        let root = self.root_module(opening.package)?;
        self.parsed(&root).imports.iter().find_map(|import| {
            let Bound::Name(alias) = &import.bound else {
                return None;
            };
            self.resolve(&root, &import.path, HOPS)
                .filter(|module| module.package == package && module.path.is_empty())
                .map(|_| format!("crate::{alias}"))
        })
    }

    /// The package and module path of the module that defines the type
    /// or trait `name` names in `module` (as [`Graph::definition`]).
    fn home(&self, module: &Module, name: &str, hops: usize) -> Option<Place> {
        let lookup = Lookup {
            package: module.package,
            path: module.path.clone(),
            name: name.to_owned(),
        };
        if let Some(known) = self.homes.borrow().get(&lookup) {
            return known.clone();
        }
        self.homes.borrow_mut().insert(lookup.clone(), None);
        let found = self.find_home(module, name, hops);
        self.homes.borrow_mut().insert(lookup, found.clone());
        found
    }

    /// [`Graph::home`], before it is remembered.
    fn find_home(&self, module: &Module, name: &str, hops: usize) -> Option<Place> {
        let hops = hops.checked_sub(1)?;
        let parsed = self.parsed(module);
        if parsed.declares(&["struct", "enum", "union", "trait", "type"], name) {
            return Some((module.package, module.path.clone()));
        }
        if let Some(import) = parsed.named(name) {
            let (last, parent) = import.path.split_last()?;
            let parent = self.resolve(module, parent, hops)?;
            return self.home(&parent, last, hops);
        }
        parsed
            .globs()
            .filter_map(|import| self.resolve(module, &import.path, hops))
            .find_map(|globbed| self.home(&globbed, name, hops))
    }

    /// Whether the module that declares `module` declares it with no
    /// reach past its crate and re-exports its items by a public glob, `mod helpers; pub use
    /// helpers::*;`, so its items are its parent's to every other crate.
    fn globbed_privately(&self, module: &Module) -> bool {
        let (Some(name), Some(parent)) = (module.path.last(), self.parent(module)) else {
            return false;
        };
        let parsed = self.parsed(&parent);
        let private = parsed
            .modules
            .iter()
            .any(|item| item.name == name.as_str() && !item.exported);
        if !private {
            return false;
        }
        parsed.public_imports.iter().any(|import| {
            matches!(import.bound, Bound::Glob)
                && self
                    .resolve(&parent, &import.path, HOPS)
                    .is_some_and(|globbed| {
                        globbed.package == module.package && globbed.path == module.path
                    })
        })
    }

    /// Whether another crate can name the module the program's `path`
    /// names, as rustc resolves it: each segment past the crate's is a
    /// `pub` module, or a name a public `use` binds or globs.
    pub(super) fn nameable(&self, path: &[ImmutableString]) -> bool {
        let Some((first, rest)) = path.split_first() else {
            return false;
        };
        let Some(mut module) = self.index(&self.root).and_then(|root| {
            self.root_module(
                self.dependency(root, first)
                    .or_else(|| self.reached(first))?,
            )
        }) else {
            return false;
        };
        for segment in rest {
            if !self.exports(&module, segment, HOPS) {
                return false;
            }
            let Some(child) = self.child(&module, segment, HOPS) else {
                return false;
            };
            module = child;
        }
        true
    }

    /// The path from its crate's root by which another crate reaches the
    /// items of the module at `path`, which starts at a crate's name as
    /// [`Graph::nameable`]'s does ([`Graph::route`]): none for a module no
    /// other crate can name, as iced_core's `overlay::group`.
    pub(super) fn routed(&self, path: &[ImmutableString]) -> Option<Vec<ImmutableString>> {
        let (first, rest) = path.split_first()?;
        let mut module = self.index(&self.root).and_then(|root| {
            self.root_module(
                self.dependency(root, first)
                    .or_else(|| self.reached(first))?,
            )
        })?;
        for segment in rest {
            module = self.child(&module, segment, HOPS)?;
        }
        self.route(&module)
    }

    /// Whether `module` gives another crate its child module `name`: a
    /// `pub` declaration of it, a public `use` that binds it, or a public
    /// glob of a module that gives it.
    fn exports(&self, module: &Module, name: &str, hops: usize) -> bool {
        let Some(hops) = hops.checked_sub(1) else {
            return false;
        };
        let parsed = self.parsed(module);
        if let Some(declared) = parsed.modules.iter().find(|item| item.name == name) {
            return declared.exported;
        }
        let bound = |import: &&Import| matches!(&import.bound, Bound::Name(bound) if bound == name);
        if parsed.public_imports.iter().any(|import| bound(&import)) {
            return true;
        }
        if parsed.imports.iter().any(|import| bound(&import)) {
            return false;
        }
        parsed
            .public_imports
            .iter()
            .filter(|import| matches!(import.bound, Bound::Glob))
            .filter_map(|import| self.resolve(module, &import.path, hops))
            .any(|globbed| self.exports(&globbed, name, hops))
    }

    /// The module that declares `module`.
    fn parent(&self, module: &Module) -> Option<Module> {
        let (_, path) = module.path.split_last()?;
        let mut current = self.root_module(module.package)?;
        for segment in path {
            current = self.child(&current, segment, HOPS)?;
        }
        Some(current)
    }
}

/// A package of `cargo metadata`'s `packages`.
fn package(package: &serde_json::Value) -> Option<Package> {
    let manifest = PathBuf::from(package["manifest_path"].as_str()?);
    let library = package["targets"].as_array()?.iter().find_map(|target| {
        let kinds = target["kind"].as_array()?;
        let kind = |name: &str| kinds.iter().any(|kind| kind.as_str() == Some(name));
        let proc_macro = kind("proc-macro");
        if !(kind("lib") || kind("rlib") || proc_macro) {
            return None;
        }
        Some(Library {
            name: target["name"].as_str()?.replace('-', "_"),
            root: PathBuf::from(target["src_path"].as_str()?),
            proc_macro,
        })
    });
    Some(Package {
        id: package["id"].as_str()?.to_owned(),
        name: package["name"].as_str()?.to_owned(),
        directory: manifest.parent()?.to_path_buf(),
        source: package["source"].as_str().map(str::to_owned),
        version: package["version"].as_str()?.to_owned(),
        library,
    })
}

/// The features each package of the program's build is compiled with
/// for the program's target, by its package id, from Cargo's unit graph:
/// each library unit the program's units reach through their
/// dependencies, never through a build script or a proc macro, whose
/// dependencies Cargo resolves for the host apart. `None` when Cargo
/// can't say offline.
/// The target triple the build of `manifest`'s project targets: Cargo's
/// configured `build.target`, else the host `rustc` reports there.
fn platform(manifest: &Path) -> Option<String> {
    let project = manifest.parent()?;
    let cargo_home = rawr_location::env::cargo_home();
    let configured = std::env::var("CARGO_BUILD_TARGET").ok();
    if let Some(target) = rawr_location::build_target(
        project,
        |name| {
            (name == "CARGO_BUILD_TARGET")
                .then_some(configured.as_deref())
                .flatten()
        },
        Some(&cargo_home),
    ) {
        return Some(target);
    }
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc)
        .arg("-vV")
        .current_dir(project)
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_owned)
}

/// What the build's unit graph builds: every package it builds a unit
/// of, a build script's and a proc macro's too, and the features each
/// package's library is compiled with.
struct Built {
    packages: std::collections::BTreeSet<String>,
    features: BTreeMap<String, Vec<String>>,
}

fn built_features(manifest: &Path) -> Option<Built> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        // The unit graph is a nightly feature of any Cargo.
        .env("RUSTC_BOOTSTRAP", "1")
        .args([
            "build",
            "--unit-graph",
            "-Z",
            "unstable-options",
            "--offline",
        ])
        .arg("--manifest-path")
        .arg(manifest)
        .args(rawr_runtime::features::Selection::selected().flags())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let units = json["units"].as_array()?;
    let mut built = Built {
        packages: std::collections::BTreeSet::new(),
        features: BTreeMap::new(),
    };
    let mut seen = vec![false; units.len()];
    let mut pending = json["roots"]
        .as_array()?
        .iter()
        .filter_map(|index| usize::try_from(index.as_u64()?).ok())
        .collect::<Vec<_>>();
    while let Some(index) = pending.pop() {
        let Some(unit) = units.get(index) else {
            continue;
        };
        if std::mem::replace(&mut seen[index], true) {
            continue;
        }
        if let Some(id) = unit["pkg_id"].as_str() {
            built.packages.insert(id.to_owned());
        }
        let kinds = unit["target"]["kind"].as_array();
        let kind = |name: &str| kinds.is_some_and(|kinds| kinds.iter().any(|kind| kind == name));
        if unit["mode"].as_str() != Some("build") || kind("custom-build") || kind("proc-macro") {
            continue;
        }
        if let Some(id) = unit["pkg_id"].as_str() {
            let features = built.features.entry(id.to_owned()).or_default();
            features.extend(
                unit["features"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|feature| Some(feature.as_str()?.to_owned())),
            );
            features.sort_unstable();
            features.dedup();
        }
        pending.extend(
            unit["dependencies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|edge| usize::try_from(edge["index"].as_u64()?).ok()),
        );
    }
    Some(built)
}

/// A node of `cargo metadata`'s resolved graph, with the dependencies
/// Cargo links into the package's library and binaries: a dev-dependency
/// links only into its tests, examples and benches, and a build-dependency
/// only into its build script, so a program's crate names neither, as
/// Veere's binary doesn't name its dev-dependency `iced_winit` (#2904).
fn node(node: &serde_json::Value) -> Option<Node> {
    let dependencies: Vec<Edge> = node["deps"]
        .as_array()?
        .iter()
        .filter(|edge| linked(edge))
        .filter_map(|edge| {
            Some(Edge {
                name: edge["name"].as_str()?.to_owned(),
                package: edge["pkg"].as_str()?.to_owned(),
            })
        })
        .collect();
    let features: Vec<String> = node["features"]
        .as_array()?
        .iter()
        .filter_map(|feature| Some(feature.as_str()?.to_owned()))
        .collect();
    Some(Node {
        id: node["id"].as_str()?.to_owned(),
        dependencies,
        features,
    })
}

/// Whether Cargo links the resolved dependency `edge` into its dependent's
/// library and binaries: one of its kinds is a normal dependency's, or
/// metadata that names no kinds says nothing to the contrary.
fn linked(edge: &serde_json::Value) -> bool {
    edge["dep_kinds"]
        .as_array()
        .is_none_or(|kinds| kinds.iter().any(|kind| kind["kind"].is_null()))
}

/// Every import the `use` declarations of `items` make.
fn imports(tokens: &[(Token<'_>, usize)], items: &[polyglot::ModuleItem<'_>]) -> Vec<Import> {
    let mut imports = Vec::new();
    for item in items.iter().filter(|item| item.keyword == "use") {
        let tree: Vec<Token<'_>> = tokens[item.header.start..item.end]
            .iter()
            .map(|(token, _)| *token)
            .collect();
        let mut cursor = 0;
        tree_imports(&tree, &mut cursor, &[], &mut imports);
    }
    imports
}

/// The imports of the use tree at `cursor` of `tree`, under `prefix`, past
/// it: `a::b`, `a::b as c`, `a::*` and `a::{..}`.
fn tree_imports(
    tree: &[Token<'_>],
    cursor: &mut usize,
    prefix: &[String],
    imports: &mut Vec<Import>,
) {
    let mut path = prefix.to_vec();
    loop {
        match tree.get(*cursor) {
            Some(Token::Punct(b':')) => *cursor += 1,
            Some(Token::Ident("as", _)) => {
                if let Some(Token::Ident(name, _)) = tree.get(*cursor + 1) {
                    imports.push(Import {
                        path,
                        bound: Bound::Name((*name).to_owned()),
                    });
                }
                *cursor += 2;
                return;
            }
            Some(Token::Ident(segment, _)) => {
                path.push((*segment).to_owned());
                *cursor += 1;
            }
            Some(Token::Punct(b'*')) => {
                *cursor += 1;
                imports.push(Import {
                    path,
                    bound: Bound::Glob,
                });
                return;
            }
            Some(Token::Punct(b'{')) => {
                *cursor += 1;
                loop {
                    match tree.get(*cursor) {
                        Some(Token::Punct(b'}')) | None => {
                            *cursor += 1;
                            return;
                        }
                        Some(Token::Punct(b',')) => *cursor += 1,
                        _ => tree_imports(tree, cursor, &path, imports),
                    }
                }
            }
            _ => {
                // `a::{self}` binds `a`.
                if path.last().is_some_and(|last| last == "self") {
                    path.pop();
                }
                if let Some(name) = path.last().cloned() {
                    imports.push(Import {
                        path,
                        bound: Bound::Name(name),
                    });
                }
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    /// A dependency Cargo links only into tests, examples and benches, or
    /// only into a build script, is no name of the program's library or
    /// binary; one that is also a normal dependency is (#2904).
    #[test]
    fn only_a_normal_dependency_is_linked_by_name() {
        let edge = |kinds: &str| {
            serde_json::from_str::<serde_json::Value>(&format!(
                r#"{{"name":"widgets","pkg":"widgets 0.1.0","dep_kinds":{kinds}}}"#
            ))
            .unwrap()
        };
        assert!(super::linked(&edge(r#"[{"kind":null,"target":null}]"#)));
        assert!(!super::linked(&edge(r#"[{"kind":"dev","target":null}]"#)));
        assert!(!super::linked(&edge(r#"[{"kind":"build","target":null}]"#)));
        assert!(super::linked(&edge(
            r#"[{"kind":"dev","target":null},{"kind":null,"target":null}]"#
        )));
        assert!(super::linked(
            &serde_json::from_str(r#"{"name":"widgets","pkg":"widgets 0.1.0"}"#).unwrap()
        ));
    }

    /// A `mod` item is another crate's to name only when it is `pub` with
    /// no restriction, and so is a `use` item's import, as rustc reads
    /// their visibility from each item's own first tokens.
    #[test]
    fn a_mod_or_use_items_reach_is_read_from_its_own_visibility() {
        let parsed = super::Parsed::of(
            "pub mod shown;\nmod kept;\npub(crate) mod near;\n#[doc(hidden)]\npub mod hidden {}\n\
             pub use kept::*;\npub(crate) use near::*;\nuse shown::Shown;\n",
        );
        let exported = parsed
            .modules
            .iter()
            .map(|module| (module.name.as_str(), module.exported))
            .collect::<Vec<_>>();
        assert_eq!(
            exported,
            [
                ("shown", true),
                ("kept", false),
                ("near", false),
                ("hidden", true)
            ]
        );
        let public = parsed
            .public_imports
            .iter()
            .map(|import| import.path.join("::"))
            .collect::<Vec<_>>();
        assert_eq!(public, ["kept"]);
        assert_eq!(parsed.imports.len(), 3);
    }

    /// A type of a module no other crate names, which an ancestor
    /// re-exports by name, is reached at that ancestor's path,
    /// as iced_core's `Size` of `mod size;` is at its root and its
    /// `mouse::Button` of `mouse`'s `mod button;`.
    #[test]
    fn a_private_modules_type_is_reached_where_an_ancestor_reexports_it() {
        let root = std::env::temp_dir().join(format!("rawr-reexported-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let package = |name: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n")
        };
        write(
            "Cargo.toml",
            &format!(
                "{}[dependencies]\nouter = {{ path = \"outer\" }}\n[workspace]\n",
                package("program")
            ),
        );
        write("src/main.rs", "fn main() {}\n");
        write("outer/Cargo.toml", &package("outer"));
        write(
            "outer/src/lib.rs",
            "mod size;\npub use size::Size;\npub mod mouse;\n",
        );
        write(
            "outer/src/size.rs",
            "pub struct Size<T> { pub width: T }\npub struct Hidden;\n",
        );
        write(
            "outer/src/mouse.rs",
            "mod button;\npub use button::Button;\n",
        );
        write("outer/src/mouse/button.rs", "pub enum Button { Left }\n");
        let graph = super::Graph::read(&root.join("Cargo.toml")).unwrap();
        let reexported = |path: &[&str]| {
            let path = path
                .iter()
                .map(|segment| super::ImmutableString::from(*segment))
                .collect::<Vec<_>>();
            let located = graph.located(&path).unwrap();
            assert!(!located.nameable);
            located
                .reexported
                .iter()
                .map(|(name, path)| (name.clone(), path.join("::")))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            reexported(&["outer", "size"]),
            [("Size".to_owned(), "outer::Size".to_owned())]
        );
        assert_eq!(
            reexported(&["outer", "mouse", "button"]),
            [("Button".to_owned(), "outer::mouse::Button".to_owned())]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A module below a privately declared module its parent globs
    /// publicly is named through the glob, as rustc lets another crate:
    /// planus's generated `root::org::apache::arrow::flatbuf` beside `pub
    /// use root::*;` is `org::apache::arrow::flatbuf`, and its program
    /// module globs the native module there, where its bindings name its
    /// types (#2904).
    #[test]
    fn a_module_below_a_privately_globbed_module_is_named_through_the_glob() {
        let root = std::env::temp_dir().join(format!("rawr-routed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let package = |name: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n")
        };
        write(
            "Cargo.toml",
            &format!(
                "{}[dependencies]\ndeep = {{ path = \"deep\" }}\n[workspace]\n",
                package("program")
            ),
        );
        write("src/main.rs", "fn main() {}\n");
        write("deep/Cargo.toml", &package("deep"));
        write(
            "deep/src/lib.rs",
            "pub use root::*;\nmod root {\n    pub mod outer {\n        pub mod inner {\n            \
             pub struct Thing;\n        }\n    }\n    mod hidden {\n        pub struct Kept;\n    \
             }\n}\n",
        );
        let graph = super::Graph::read(&root.join("Cargo.toml")).unwrap();
        let located = |path: &[&str]| {
            let path = path
                .iter()
                .map(|segment| super::ImmutableString::from(*segment))
                .collect::<Vec<_>>();
            graph.located(&path).unwrap()
        };
        let route =
            |located: &super::Located| located.route.as_deref().map(|route| route.join("::"));
        let inner = located(&["deep", "root", "outer", "inner"]);
        assert!(inner.nameable);
        assert_eq!(route(&inner).as_deref(), Some("deep::outer::inner"));
        let hidden = located(&["deep", "root", "hidden"]);
        assert!(!hidden.nameable);
        assert_eq!(route(&hidden), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A package's features are the ones rustc compiles it with: a weak
    /// `inner?/std` of a dependency whose own `inner` is off leaves
    /// `inner`'s `std` off, as euclid's is under kurbo's `euclid?/std`,
    /// though `cargo metadata` lists it on.
    #[test]
    fn a_weak_dependency_feature_of_an_unused_dependency_is_off() {
        let root = std::env::temp_dir().join(format!("rawr-weak-feature-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let package = |name: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n")
        };
        write(
            "Cargo.toml",
            &format!(
                "{}[dependencies]\nouter = {{ path = \"outer\" }}\ninner = {{ path = \"inner\", default-features = false }}\n[workspace]\n",
                package("program")
            ),
        );
        write("src/main.rs", "fn main() {}\n");
        write(
            "outer/Cargo.toml",
            &format!(
                "{}[dependencies]\ninner = {{ path = \"../inner\", optional = true, default-features = false }}\n[features]\ndefault = [\"std\"]\nstd = [\"inner?/std\"]\n",
                package("outer")
            ),
        );
        write("outer/src/lib.rs", "");
        write(
            "inner/Cargo.toml",
            &format!(
                "{}[features]\ndefault = [\"std\"]\nstd = []\n",
                package("inner")
            ),
        );
        write("inner/src/lib.rs", "");
        let graph = super::Graph::read(&root.join("Cargo.toml")).unwrap();
        let features = |name: &str| {
            let index = graph
                .packages
                .iter()
                .position(|package| package.name == name)
                .unwrap();
            graph.features_of(index).to_vec()
        };
        assert_eq!(features("inner"), Vec::<String>::new());
        assert_eq!(features("outer"), ["default", "std"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A dependency Cargo never builds, as an optional one only a weak
    /// `dep?/feature` names (ratatui-core's `palette?/std`), is no node or
    /// edge of the program's graph, though `cargo metadata` keeps both, so
    /// the program takes no hidden dependency on it.
    #[test]
    fn an_optional_dependency_only_a_weak_feature_names_is_not_in_the_graph() {
        let root = std::env::temp_dir().join(format!("rawr-weak-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let package = |name: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n")
        };
        write(
            "Cargo.toml",
            &format!(
                "{}[dependencies]\nouter = {{ path = \"outer\" }}\n[workspace]\n",
                package("program")
            ),
        );
        write("src/main.rs", "fn main() {}\n");
        write(
            "outer/Cargo.toml",
            &format!(
                "{}[dependencies]\nextra = {{ path = \"../extra\", optional = true }}\n\
                 [features]\ndefault = [\"std\"]\nstd = [\"extra?/std\"]\n",
                package("outer")
            ),
        );
        write("outer/src/lib.rs", "");
        write(
            "extra/Cargo.toml",
            &format!("{}[features]\nstd = []\n", package("extra")),
        );
        write("extra/src/lib.rs", "");
        let graph = super::Graph::read(&root.join("Cargo.toml")).unwrap();
        let index = |name: &str| {
            graph
                .packages
                .iter()
                .position(|package| package.name == name)
                .unwrap()
        };
        let outer = index("outer");
        assert_eq!(graph.dependencies_of(outer).count(), 0);
        assert!(graph.node(index("extra")).is_none());
        assert!(graph.node(outer).is_some());
        let (_, hidden) = graph.externs_of(&graph.packages[outer].id);
        assert!(hidden.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A built crate keeps its hidden dependency on a crate a dropped one
    /// names too: outer names `shared` itself, and so does `extra`, which
    /// only a weak feature names, as ratatui and ratatui-termina both name
    /// instability.
    #[test]
    fn a_built_crate_keeps_its_hidden_dependency_a_dropped_crate_shares() {
        let root = std::env::temp_dir().join(format!("rawr-weak-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let package = |name: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n")
        };
        write(
            "Cargo.toml",
            &format!(
                "{}[dependencies]\nouter = {{ path = \"outer\" }}\n[workspace]\n",
                package("program")
            ),
        );
        write("src/main.rs", "fn main() {}\n");
        write(
            "outer/Cargo.toml",
            &format!(
                "{}[dependencies]\nshared = {{ path = \"../shared\" }}\n\
                 extra = {{ path = \"../extra\", optional = true }}\n\
                 [features]\ndefault = [\"std\"]\nstd = [\"extra?/std\"]\n",
                package("outer")
            ),
        );
        write("outer/src/lib.rs", "");
        write(
            "extra/Cargo.toml",
            &format!(
                "{}[dependencies]\nshared = {{ path = \"../shared\" }}\n[features]\nstd = []\n",
                package("extra")
            ),
        );
        write("extra/src/lib.rs", "");
        write("shared/Cargo.toml", &package("shared"));
        write("shared/src/lib.rs", "");
        let graph = super::Graph::read(&root.join("Cargo.toml")).unwrap();
        let outer = graph
            .packages
            .iter()
            .position(|package| package.name == "outer")
            .unwrap();
        let (externs, hidden) = graph.externs_of(&graph.packages[outer].id);
        let named = externs
            .iter()
            .map(|(name, alias)| (name.as_str(), alias.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(named, [("shared", "__rawr_source_shared")]);
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].alias.as_str(), "__rawr_source_shared");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A proc-macro crate gives the crates that depend on it its macros and
    /// no module: `outer`'s `#[marks::tag]` names `marks`, as ratatui's
    /// `#[instability::unstable(..)]` names instability, and the program
    /// opens no module of it, while `shared`'s root stays one.
    #[test]
    fn a_proc_macro_crate_is_no_module_of_the_program() {
        let root = std::env::temp_dir().join(format!("rawr-proc-macro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let package = |name: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n")
        };
        write(
            "Cargo.toml",
            &format!(
                "{}[dependencies]\nouter = {{ path = \"outer\" }}\n[workspace]\n",
                package("program")
            ),
        );
        write("src/main.rs", "fn main() {}\n");
        write(
            "outer/Cargo.toml",
            &format!(
                "{}[dependencies]\nmarks = {{ path = \"../marks\" }}\n\
                 shared = {{ path = \"../shared\" }}\n",
                package("outer")
            ),
        );
        write("outer/src/lib.rs", "#[marks::tag]\npub fn tagged() {}\n");
        write(
            "marks/Cargo.toml",
            &format!("{}[lib]\nproc-macro = true\n", package("marks")),
        );
        write(
            "marks/src/lib.rs",
            "extern crate proc_macro;\nuse proc_macro::TokenStream;\n\
             #[proc_macro_attribute]\n\
             pub fn tag(_: TokenStream, item: TokenStream) -> TokenStream { item }\n",
        );
        write("shared/Cargo.toml", &package("shared"));
        write("shared/src/lib.rs", "pub mod deep {}\n");
        let graph = super::Graph::read(&root.join("Cargo.toml")).unwrap();
        assert!(graph.locate(&["marks".into()]).is_none());
        assert!(graph.locate(&["shared".into(), "deep".into()]).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A crate module's own dependency is named in it by the program's
    /// hidden name for that crate, which the program then depends on.
    #[test]
    fn a_crate_modules_dependency_is_the_programs_hidden_one() {
        let root = std::env::temp_dir().join(format!("rawr-externs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let package = |name: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n")
        };
        write(
            "Cargo.toml",
            &format!(
                "{}[dependencies]\nouter = {{ path = \"outer\" }}\n[workspace]\n",
                package("program")
            ),
        );
        write("src/main.rs", "fn main() {}\n");
        write(
            "outer/Cargo.toml",
            &format!(
                "{}[dependencies]\ninner-part = {{ path = \"../inner\" }}\n",
                package("outer")
            ),
        );
        write("outer/src/lib.rs", "");
        write("inner/Cargo.toml", &package("inner-part"));
        write("inner/src/lib.rs", "");
        let manifest = root.join("Cargo.toml");
        let graph = super::Graph::current(&manifest).unwrap();
        let outer = graph
            .packages
            .iter()
            .find(|package| package.name == "outer")
            .unwrap()
            .id
            .clone();
        let (externs, hidden) = super::externs(&manifest, &outer);
        assert_eq!(
            externs,
            [("inner_part".into(), "__rawr_source_inner_part".into())]
        );
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].alias.as_str(), "__rawr_source_inner_part");
        let _ = std::fs::remove_dir_all(&root);
    }
    /// A type's trait impl that names its trait through a glob of std's
    /// crates, as glam's `impl Shl<u8> for UVec3` under `use core::ops::*;`,
    /// is bound in a module that imports the type: the trait's path is the
    /// glob's, as rustc resolves it, and `Self` in an impl of the type as
    /// written, as glam's `impl Add<&Self> for DMat3`, is the type.
    #[test]
    fn an_impls_trait_from_a_std_glob_is_spelled_through_the_glob() {
        let root = std::env::temp_dir().join(format!("rawr-std-glob-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let package = |name: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n")
        };
        write(
            "Cargo.toml",
            &format!(
                "{}[dependencies]\nouter = {{ path = \"outer\" }}\n[workspace]\n",
                package("program")
            ),
        );
        write("src/main.rs", "fn main() {}\n");
        write("outer/Cargo.toml", &package("outer"));
        write("outer/src/lib.rs", "pub mod vector;\npub mod user;\n");
        write(
            "outer/src/vector.rs",
            "use core::ops::*;\n\n#[derive(Clone, Copy)]\npub struct V(pub u32);\n\n\
             impl Shl<u8> for V {\n    type Output = Self;\n    \
             fn shl(self, rhs: u8) -> Self {\n        V(self.0 << rhs)\n    }\n}\n\n\
             impl Add<&Self> for V {\n    type Output = Self;\n    \
             fn add(self, rhs: &Self) -> Self {\n        V(self.0 + rhs.0)\n    }\n}\n",
        );
        write(
            "outer/src/user.rs",
            "use crate::vector::V;\n\npub fn one() -> V {\n    V(1)\n}\n",
        );
        let manifest = root.join("Cargo.toml");
        let path = ["outer", "user"].map(rawr_runtime::ImmutableString::from);
        let imported = super::imported(&manifest, &path);
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].excluded(), []);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Each crate index over the graph reads a package's index once, as
    /// a load's linked walk and its prepared walk both ask for it, and an
    /// edit to one of the package's files reads it again.
    #[test]
    fn a_packages_index_is_read_once_while_its_files_hold() {
        use super::super::index::scope::Crates;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/tmp")
            .join(format!("rawr-located-{}-indexed", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        crate::crate_source::fixture::copy_crossing(&root);
        let main = root.join("src/main.rs");
        std::fs::write(&main, "fn main() {}\n").unwrap();
        let manifest = root.join("Cargo.toml");
        let index = |graph: &std::rc::Rc<super::Graph>| {
            let root = graph.root_package().unwrap();
            graph.dependency_named(root, "events").unwrap()
        };
        let read = || {
            let graph = super::graph(&manifest).expect("cargo metadata");
            let crates =
                Crates::new(graph.clone(), &[(Vec::new(), main.clone(), "")], None).unwrap();
            crates.package(index(&graph))
        };
        let first = read();
        assert!(std::sync::Arc::ptr_eq(&first, &read()));
        let library = root.join("events/src/lib.rs");
        let text = std::fs::read_to_string(&library).unwrap();
        std::fs::write(&library, format!("{text}\npub fn added() {{}}\n")).unwrap();
        let edited = read();
        assert!(!std::sync::Arc::ptr_eq(&first, &edited));
        assert!(std::sync::Arc::ptr_eq(&edited, &read()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
