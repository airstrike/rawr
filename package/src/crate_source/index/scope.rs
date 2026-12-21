//! Names resolved over the index of every package of a program's graph, as
//! rustc resolves them: a path from a module's scope, through its items,
//! its named imports and its globs, each seen only where its visibility
//! lets the module that names it see it, then the extern prelude of the
//! module's crate (D1120.4). Every item resolves to its canonical identity:
//! its package and its place there, whatever path spells it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::package::{Kind, Namespace, Package, Visibility};
use crate::crate_source::located;
use rawr_runtime::ImmutableString;

/// A module of a package of the graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ModuleId {
    pub(crate) package: usize,
    pub(crate) module: usize,
}

/// An item a module declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ItemId {
    pub(crate) module: ModuleId,
    pub(crate) item: usize,
}

/// An impl block of a module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ImplId {
    pub(crate) module: ModuleId,
    pub(crate) impl_: usize,
}

/// What a path names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Resolved {
    Module(ModuleId),
    Item(ItemId),
    /// An associated item or a variant of a type or trait, by its name.
    Member(ItemId, String),
}

/// An impl's header, resolved where the impl is.
#[derive(Clone, Debug)]
pub(crate) struct Header {
    pub(crate) id: ImplId,
    /// The type it is for, when a path names one of the graph's.
    pub(crate) self_type: Option<ItemId>,
    /// Whether it is for one of its own parameters, as `impl<T: A> B for T`.
    pub(crate) blanket: bool,
    /// The trait it implements, when it is one of the graph's.
    pub(crate) trait_item: Option<ItemId>,
    /// The graph's types its header names, its self type's and its
    /// trait's arguments among them.
    pub(crate) types: Vec<ItemId>,
}

/// The canonical identity of an item: its package's id and its place in
/// the package, whatever path names it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Canonical {
    pub(crate) package: String,
    pub(crate) module: Vec<String>,
    pub(crate) name: String,
}

/// A name looked up in a module, from a module ([`Crates::lookup`]).
type Lookup = (ModuleId, String, Namespace, ModuleId);

/// The index of a program's graph, each package's read once.
pub(crate) struct Crates {
    graph: Rc<located::Graph>,
    /// The graph's root package, which the program's own index stands for.
    root: usize,
    program: Rc<Package>,
    /// The program's texts, by file.
    program_texts: BTreeMap<PathBuf, std::sync::Arc<str>>,
    /// Where each package's index is kept, under rawr's home.
    store: Option<PathBuf>,
    packages: RefCell<BTreeMap<usize, Rc<Package>>>,
    lookups: RefCell<BTreeMap<Lookup, Option<Resolved>>>,
    headers: RefCell<BTreeMap<usize, Rc<Vec<Header>>>>,
}

/// Each module of a program, by its path and its file.
type ModuleFiles = Vec<(Vec<String>, PathBuf)>;

/// The index of the program whose modules are `modules`, by path, file and
/// text. Each stage of a compile asks for its program's, and a save's
/// program is the last one's but for the module it edits, so a thread keeps
/// the index it last read of each list of modules, with their texts: one
/// whose texts are as they were is that index.
fn program_package(modules: &[(Vec<String>, PathBuf, &str)]) -> Rc<Package> {
    type Read = (Vec<Box<str>>, Rc<Package>);
    thread_local! {
        static READ: RefCell<BTreeMap<ModuleFiles, Read>> = const { RefCell::new(BTreeMap::new()) };
    }
    let files = modules
        .iter()
        .map(|(path, file, _)| (path.clone(), file.clone()))
        .collect::<ModuleFiles>();
    READ.with_borrow_mut(|read| {
        if let Some((texts, package)) = read.get(&files)
            && texts
                .iter()
                .map(AsRef::as_ref)
                .eq(modules.iter().map(|(.., text)| *text))
        {
            return Rc::clone(package);
        }
        let package = Rc::new(Package::of_program(modules));
        let texts = modules.iter().map(|(.., text)| Box::from(*text)).collect();
        read.insert(files, (texts, Rc::clone(&package)));
        package
    })
}

impl Crates {
    /// The index of the graph `graph` whose root is the program whose
    /// modules are `program` (each by its path, file and text), each
    /// package's kept in `store` when there is one.
    pub(crate) fn new(
        graph: Rc<located::Graph>,
        program: &[(Vec<String>, PathBuf, &str)],
        store: Option<PathBuf>,
    ) -> Option<Self> {
        let root = graph.root_package()?;
        Some(Self {
            root,
            program: program_package(program),
            program_texts: program
                .iter()
                .map(|(_, file, text)| (file.clone(), std::sync::Arc::from(*text)))
                .collect(),
            graph,
            store,
            packages: RefCell::new(BTreeMap::new()),
            lookups: RefCell::new(BTreeMap::new()),
            headers: RefCell::new(BTreeMap::new()),
        })
    }

    /// The graph the index is of.
    pub(crate) fn graph(&self) -> &located::Graph {
        &self.graph
    }

    /// The program's root module.
    pub(crate) fn program_root(&self) -> Option<ModuleId> {
        let module = self.program.module_at(&[])?;
        Some(ModuleId {
            package: self.root,
            module,
        })
    }

    /// The packages whose items the program's direct dependencies make
    /// nameable, by their indexes in the graph: each direct dependency, and
    /// each package a public module of one reaches by a public `use`, in
    /// turn, as iced's `pub use iced_widget::*` makes iced_widget's
    /// nameable (D1121.5).
    pub(crate) fn nameable_packages(&self) -> std::collections::BTreeSet<usize> {
        self.nameable().0
    }

    /// What the program's direct dependencies make nameable (D1123.1):
    /// the packages of [`Crates::nameable_packages`], and each item by its
    /// canonical identity, once: every public item of a public module the
    /// walk reaches from a direct dependency's root, and every item a
    /// public `use` of one names, whichever crate defines it.
    pub(crate) fn nameable(&self) -> (std::collections::BTreeSet<usize>, Vec<ItemId>) {
        let mut packages = std::collections::BTreeSet::new();
        let mut modules = std::collections::BTreeSet::new();
        let mut items = std::collections::BTreeSet::new();
        let mut pending = self
            .graph
            .dependencies_of(self.root)
            .map(|(_, index)| self.root_of(index))
            .collect::<Vec<_>>();
        while let Some(module) = pending.pop() {
            if !modules.insert(module) {
                continue;
            }
            packages.insert(module.package);
            let package = self.package(module.package);
            let declared = &package.modules[module.module];
            for (index, item) in declared.items.iter().enumerate() {
                if item.visibility != Visibility::Public {
                    continue;
                }
                if item.kind == Kind::Module {
                    if let Some(child) = item.module {
                        pending.push(ModuleId {
                            package: module.package,
                            module: child,
                        });
                    }
                } else {
                    items.insert(ItemId {
                        module,
                        item: index,
                    });
                }
            }
            for import in &declared.imports {
                if import.visibility != Visibility::Public {
                    continue;
                }
                for namespace in [Namespace::Type, Namespace::Value] {
                    match self.resolve(module, &import.path, namespace) {
                        Some(Resolved::Module(target)) => pending.push(target),
                        Some(Resolved::Item(item) | Resolved::Member(item, _)) => {
                            packages.insert(item.module.package);
                            items.insert(item);
                        }
                        None => {}
                    }
                }
            }
        }
        (packages, items.into_iter().collect())
    }

    /// Each module the program can name from the roots of `named`, each a
    /// package's index with the name the program gives its root, with every
    /// path it names it by, shortest first (D1123.1): a root by its name,
    /// and below each such module every public module a `mod`, a public
    /// `use` or a public glob binds there, as rustc resolves the name.
    /// iced's `widget::container` is iced_widget's `container` through
    /// iced's `pub use iced_widget::*`.
    pub(crate) fn spellings(
        &self,
        named: impl IntoIterator<Item = (String, usize)>,
    ) -> BTreeMap<ModuleId, Vec<Vec<String>>> {
        let mut spelled = BTreeMap::<ModuleId, Vec<Vec<String>>>::new();
        let mut pending = named
            .into_iter()
            .map(|(name, index)| (self.root_of(index), vec![name]))
            .collect::<std::collections::VecDeque<_>>();
        while let Some((module, path)) = pending.pop_front() {
            let paths = spelled.entry(module).or_default();
            paths.push(path.clone());
            // Its modules are spelled below its first path alone: below
            // another, each is that path's module too.
            if paths.len() > 1 {
                continue;
            }
            let mut names = std::collections::BTreeSet::new();
            self.public_module_names(module, &mut std::collections::BTreeSet::new(), &mut names);
            for name in names {
                if let Some(Resolved::Module(child)) =
                    self.resolve(module, std::slice::from_ref(&name), Namespace::Type)
                {
                    let mut below = path.clone();
                    below.push(name);
                    pending.push_back((child, below));
                }
            }
        }
        spelled
    }

    /// Each struct, enum or generic function another crate names in
    /// `module` that `module` doesn't declare itself, with the item it
    /// names: what a public `use` or glob there re-exports, as rustc
    /// resolves it. iced's `widget::container` is iced_widget's
    /// `helpers::container` through `pub use iced_widget::*;` and
    /// iced_widget's `pub use helpers::*;` (D1152.5).
    pub(crate) fn reexported_items(&self, module: ModuleId) -> Vec<(String, ItemId)> {
        let mut names = std::collections::BTreeSet::new();
        self.public_names(module, &mut std::collections::BTreeSet::new(), &mut names);
        let mut found = Vec::new();
        for name in names {
            for namespace in [Namespace::Type, Namespace::Value] {
                let Some(Resolved::Item(item)) =
                    self.resolve(module, std::slice::from_ref(&name), namespace)
                else {
                    continue;
                };
                let declared =
                    &self.package(item.module.package).modules[item.module.module].items[item.item];
                let opened = matches!(declared.kind, Kind::Struct | Kind::Enum)
                    || declared.kind == Kind::Fn && declared.generic;
                if item.module != module && opened {
                    found.push((name.clone(), item));
                    break;
                }
            }
        }
        found
    }

    /// Into `names`, each name of `module` another crate may name: a public
    /// item's, a public `use`'s, and through each public glob its module's.
    /// `seen` ends a cycle of globs.
    fn public_names(
        &self,
        module: ModuleId,
        seen: &mut std::collections::BTreeSet<ModuleId>,
        names: &mut std::collections::BTreeSet<String>,
    ) {
        if !seen.insert(module) {
            return;
        }
        let package = self.package(module.package);
        let declared = &package.modules[module.module];
        for item in &declared.items {
            if item.visibility == Visibility::Public && item.kind != Kind::Module {
                names.insert(item.name.clone());
            }
        }
        for import in &declared.imports {
            if import.visibility != Visibility::Public {
                continue;
            }
            match &import.bound {
                Some(bound) => {
                    names.insert(bound.clone());
                }
                None => {
                    if let Some(Resolved::Module(target)) =
                        self.resolve(module, &import.path, Namespace::Type)
                    {
                        self.public_names(target, seen, names);
                    }
                }
            }
        }
    }

    /// Into `names`, each name of `module` another crate may name a module
    /// by: a public `mod`, a public `use`'s, and through each public glob
    /// the names of its module, which the module's own `mod`s and `use`s
    /// shadow, as rustc's globs are. `seen` ends a cycle of globs.
    fn public_module_names(
        &self,
        module: ModuleId,
        seen: &mut std::collections::BTreeSet<ModuleId>,
        names: &mut std::collections::BTreeSet<String>,
    ) {
        if !seen.insert(module) {
            return;
        }
        let package = self.package(module.package);
        let declared = &package.modules[module.module];
        let mut shadowing = std::collections::BTreeSet::new();
        for item in &declared.items {
            if item.kind == Kind::Module {
                shadowing.insert(item.name.clone());
                if item.visibility == Visibility::Public {
                    names.insert(item.name.clone());
                }
            }
        }
        for import in &declared.imports {
            if let Some(bound) = &import.bound {
                shadowing.insert(bound.clone());
                if import.visibility == Visibility::Public {
                    names.insert(bound.clone());
                }
            }
        }
        for import in &declared.imports {
            if import.bound.is_some() || import.visibility != Visibility::Public {
                continue;
            }
            if let Some(Resolved::Module(target)) =
                self.resolve(module, &import.path, Namespace::Type)
            {
                let mut globbed = std::collections::BTreeSet::new();
                self.public_module_names(target, seen, &mut globbed);
                names.extend(globbed.into_iter().filter(|name| !shadowing.contains(name)));
            }
        }
    }

    /// The package the program names `name` by, of its own dependencies.
    pub(crate) fn program_dependency(&self, name: &str) -> Option<usize> {
        self.graph.dependency_named(self.root, name)
    }

    /// Where a path through a macro's `$crate` starts, and the rest of it:
    /// `iced::__rawr_crate_iced_widget_<id>::core::Widget` is
    /// `core::Widget` from the root of `iced_widget`, the crate the macro
    /// came from, which the dependency the path starts at depends on, as
    /// rustc resolves `$crate`. `None` for any other path.
    pub(crate) fn macro_crate<'p>(&self, path: &'p [String]) -> Option<(ModuleId, &'p [String])> {
        let [through, segment, rest @ ..] = path else {
            return None;
        };
        // The segment names its crate before its package's version,
        // `__rawr_crate_iced_widget__0_15_0_dev_<id>` (4c28a234e).
        let name = rawr_import_vocabulary::api::segment::named(segment)?.name;
        let dependency = self.program_dependency(through)?;
        let package = if through == name {
            dependency
        } else {
            self.graph.dependency_named(dependency, name)?
        };
        Some((self.root_of(package), rest))
    }

    /// Where a path through the program's hidden dependency on a crate
    /// starts, and the rest of it: `__rawr_source_iced_widget::Container`
    /// is `Container` from the root of `iced_widget`, the same item its
    /// `$crate` alias reaches ([`Self::macro_crate`]). `None` for any other
    /// path.
    pub(crate) fn hidden_crate<'p>(&self, path: &'p [String]) -> Option<(ModuleId, &'p [String])> {
        let [segment, rest @ ..] = path else {
            return None;
        };
        let library = located::Graph::hidden_library(segment)?;
        Some((self.root_of(self.graph.library_named(library)?), rest))
    }

    /// The root module of the crate whose library is named `name`, as a
    /// type's path spells it from its own crate, `iced_widget::renderer`,
    /// though the program names no such crate.
    pub(crate) fn library_root(&self, name: &str) -> Option<ModuleId> {
        Some(self.root_of(self.graph.library_named(name)?))
    }

    /// Whether `package` is the program's own.
    pub(crate) fn is_program(&self, package: usize) -> bool {
        package == self.root
    }

    /// The index of the package at `index`.
    pub(crate) fn package(&self, index: usize) -> Rc<Package> {
        if index == self.root {
            return Rc::clone(&self.program);
        }
        if let Some(package) = self.packages.borrow().get(&index) {
            return Rc::clone(package);
        }
        let package = Rc::new(super::store::indexed(
            &self.graph,
            index,
            self.store.as_deref(),
        ));
        self.packages
            .borrow_mut()
            .insert(index, Rc::clone(&package));
        package
    }

    /// The text of `file` of the package at `index`, as its features select
    /// its items.
    pub(crate) fn text(&self, index: usize, file: &Path) -> Option<std::sync::Arc<str>> {
        if index == self.root {
            return self.program_texts.get(file).cloned();
        }
        self.graph.text_of(index, file)
    }

    /// The bytes of `module`'s items in the file it shares with its
    /// parent when it is an inline module: the body of its parent's `mod`
    /// item, between its braces. `None` for a crate's root and a module
    /// file of its own.
    pub(crate) fn inline_bytes(&self, module: ModuleId) -> Option<std::ops::Range<usize>> {
        let package = self.package(module.package);
        let own = &package.modules[module.module];
        let parent = &package.modules[own.parent?];
        if own.file != parent.file {
            return None;
        }
        let declared = parent
            .items
            .iter()
            .find(|item| item.kind == Kind::Module && item.module == Some(module.module))?;
        Some(declared.signature + 1..declared.bytes.end.checked_sub(1)?)
    }

    /// The canonical identity of `item`.
    pub(crate) fn canonical(&self, item: ItemId) -> Canonical {
        let package = self.package(item.module.package);
        let module = &package.modules[item.module.module];
        Canonical {
            package: self.graph.package(item.module.package).id.clone(),
            module: module.path.clone(),
            name: module.items[item.item].name.clone(),
        }
    }

    /// The canonical identity of the member `name` of the impl `impl_`.
    pub(crate) fn member_canonical(&self, impl_: ImplId, name: &str) -> Canonical {
        let package = self.package(impl_.module.package);
        Canonical {
            package: self.graph.package(impl_.module.package).id.clone(),
            module: package.modules[impl_.module.module].path.clone(),
            name: format!("impl#{}::{name}", impl_.impl_),
        }
    }

    /// The root module of the package at `index`.
    pub(crate) fn root_of(&self, index: usize) -> ModuleId {
        ModuleId {
            package: index,
            module: 0,
        }
    }

    /// The path a runner names `module` by when it is a module file of its
    /// own, a crate's root among them: its crate's library name, then its
    /// path in the crate. `None` for an inline module, whose file holds its
    /// parent's imports too, and for the program's own modules.
    pub(crate) fn own_file_path(&self, module: ModuleId) -> Option<Vec<String>> {
        if self.is_program(module.package) {
            return None;
        }
        let package = self.package(module.package);
        let own = &package.modules[module.module];
        if let Some(parent) = own.parent
            && own.file == package.modules[parent].file
        {
            return None;
        }
        let (library, _) = self.graph.library(module.package)?;
        Some(
            std::iter::once(library.to_owned())
                .chain(own.path.iter().cloned())
                .collect(),
        )
    }

    /// The path the program's build links `module` by when it is a module
    /// file of its own ([`Self::own_file_path`]): its crate's linked name,
    /// then its path in the crate. The linked name comes from the defining
    /// package, never from its library's name: the program's own
    /// dependency on the package by the name it gives it, as a renamed
    /// dependency's alias, else the program's hidden dependency on it
    /// (`located::hidden_name`), as `located::Located::alias` gives it.
    pub(crate) fn linked_path(&self, module: ModuleId) -> Option<Vec<ImmutableString>> {
        let own = self.own_file_path(module)?;
        let direct = self
            .graph
            .dependencies_of(self.root)
            .find(|(_, package)| *package == module.package)
            .map(|(name, _)| ImmutableString::from(name));
        let linked = match direct {
            Some(name) => name,
            None => located::hidden_name(self.graph.library(module.package)?.0),
        };
        Some(
            std::iter::once(linked)
                .chain(own.into_iter().skip(1).map(ImmutableString::from))
                .collect(),
        )
    }

    /// The crate module at `path`, the program's path to it from a crate's
    /// name, as Cargo's package graph locates it.
    pub(crate) fn located(
        &self,
        path: &[ImmutableString],
    ) -> Option<std::sync::Arc<located::Located>> {
        self.graph.located(path)
    }

    /// The module that declares `module`.
    pub(crate) fn parent(&self, module: ModuleId) -> Option<ModuleId> {
        let parent = self.package(module.package).modules[module.module].parent?;
        Some(ModuleId {
            package: module.package,
            module: parent,
        })
    }

    /// Each import another module than `from` binds a segment of `path`,
    /// written in `from`, by: `(widget, Operation)` of `widget::Operation`
    /// where `widget` says `pub use operation::Operation;`. A module that
    /// keeps the path's item from source keeps these too, so the path
    /// resolves there as rustc resolves it.
    pub(crate) fn imports_on(&self, from: ModuleId, path: &[String]) -> Vec<(ModuleId, String)> {
        let mut found = Vec::new();
        for end in 1..path.len() {
            let Some(Resolved::Module(module)) = self.resolve(from, &path[..end], Namespace::Type)
            else {
                break;
            };
            let segment = &path[end];
            if module == from {
                continue;
            }
            let package = self.package(module.package);
            let declared = &package.modules[module.module];
            if !declared.items.iter().any(|item| item.name == *segment)
                && declared
                    .imports
                    .iter()
                    .any(|import| import.bound.as_ref() == Some(segment))
            {
                found.push((module, segment.clone()));
            }
        }
        found
    }

    /// What `path`, written in `from`, names in `namespace` (its last
    /// segment's; the others are modules or types). `Self` names nothing
    /// here: its impl knows what it is.
    pub(crate) fn resolve(
        &self,
        from: ModuleId,
        path: &[String],
        namespace: Namespace,
    ) -> Option<Resolved> {
        let (first, rest) = path.split_first()?;
        let first_namespace = if rest.is_empty() {
            namespace
        } else {
            Namespace::Type
        };
        let (mut current, rest) = match first.as_str() {
            "crate" | "$crate" => (Resolved::Module(self.root_of(from.package)), rest),
            "self" => (Resolved::Module(from), rest),
            "super" => (Resolved::Module(self.parent(from)?), rest),
            "" => {
                let (name, rest) = rest.split_first()?;
                let package = self.graph.dependency_named(from.package, name)?;
                (Resolved::Module(self.root_of(package)), rest)
            }
            "Self" => return None,
            name => {
                let found = self
                    .lookup(from, name, first_namespace, from)
                    .or_else(|| {
                        let package = self.graph.dependency_named(from.package, name)?;
                        Some(Resolved::Module(self.root_of(package)))
                    })
                    .or_else(|| {
                        (namespace == Namespace::Macro && rest.is_empty())
                            .then(|| self.textual_macro(from, name))?
                    })?;
                (found, rest)
            }
        };
        for (index, segment) in rest.iter().enumerate() {
            let last = index + 1 == rest.len();
            let segment_namespace = if last { namespace } else { Namespace::Type };
            current = match current {
                Resolved::Module(module) => match segment.as_str() {
                    "super" => Resolved::Module(self.parent(module)?),
                    "self" => Resolved::Module(module),
                    _ => self.lookup(module, segment, segment_namespace, from)?,
                },
                Resolved::Item(item) => return Some(Resolved::Member(item, segment.clone())),
                Resolved::Member(..) => return Some(current),
            };
        }
        Some(current)
    }

    /// What `name` names in `module` in `namespace`, seen from `from`: an
    /// item it declares, a name one of its imports binds, or one of its
    /// globs brings in.
    fn lookup(
        &self,
        module: ModuleId,
        name: &str,
        namespace: Namespace,
        from: ModuleId,
    ) -> Option<Resolved> {
        let key = (module, name.to_owned(), namespace, from);
        if let Some(known) = self.lookups.borrow().get(&key) {
            return known.clone();
        }
        // A cycle of globs ends here.
        self.lookups.borrow_mut().insert(key.clone(), None);
        let found = self.look_up(module, name, namespace, from);
        self.lookups.borrow_mut().insert(key, found.clone());
        found
    }

    /// How many lookups are remembered, and how many of them have
    /// another module than the one they look in as the module they are
    /// made from: a measurement of where a walk's memory goes.
    #[cfg(test)]
    pub(crate) fn lookups_kept(&self) -> (usize, usize) {
        let lookups = self.lookups.borrow();
        let foreign = lookups
            .keys()
            .filter(|(module, _, _, from)| module != from)
            .count();
        (lookups.len(), foreign)
    }

    /// [`Crates::lookup`], before it is remembered.
    fn look_up(
        &self,
        module: ModuleId,
        name: &str,
        namespace: Namespace,
        from: ModuleId,
    ) -> Option<Resolved> {
        let package = self.package(module.package);
        let declared = &package.modules[module.module];
        for (index, item) in declared.items.iter().enumerate() {
            if item.name != name
                || !item.kind.named_in(namespace, item.valued)
                || !self.visible(&item.visibility, module, from)
            {
                continue;
            }
            let item_id = ItemId {
                module,
                item: index,
            };
            return Some(match (item.kind, item.module) {
                (Kind::Module, Some(child)) => Resolved::Module(ModuleId {
                    package: module.package,
                    module: child,
                }),
                (Kind::Module, None) => continue,
                _ => Resolved::Item(item_id),
            });
        }
        // `#[macro_export]` puts a macro at its crate's root.
        if namespace == Namespace::Macro && module.module == 0 {
            for (index, inner) in package.modules.iter().enumerate() {
                if let Some(item) = inner
                    .items
                    .iter()
                    .position(|item| item.kind == Kind::Macro && item.exported && item.name == name)
                {
                    return Some(Resolved::Item(ItemId {
                        module: ModuleId {
                            package: module.package,
                            module: index,
                        },
                        item,
                    }));
                }
            }
        }
        for import in &declared.imports {
            if import.bound.as_deref() != Some(name)
                || !self.visible(&import.visibility, module, from)
            {
                continue;
            }
            if let Some(found) = self.resolve(module, &import.path, namespace) {
                return Some(found);
            }
        }
        for import in &declared.imports {
            if import.bound.is_some() || !self.visible(&import.visibility, module, from) {
                continue;
            }
            let Some(Resolved::Module(globbed)) =
                self.resolve(module, &import.path, Namespace::Type)
            else {
                continue;
            };
            // A glob brings in what the importing module may see.
            if let Some(found) = self.lookup(globbed, name, namespace, module) {
                return Some(found);
            }
        }
        None
    }

    /// A `macro_rules!` that rustc's textual scope may give `from`: one of
    /// its own crate's of that name, in `from` or a module above it, or
    /// anywhere in the crate when none is.
    fn textual_macro(&self, from: ModuleId, name: &str) -> Option<Resolved> {
        let package = self.package(from.package);
        let mut module = Some(from);
        while let Some(current) = module {
            let items = &package.modules[current.module].items;
            if let Some(item) = items
                .iter()
                .position(|item| item.kind == Kind::Macro && item.name == name)
            {
                return Some(Resolved::Item(ItemId {
                    module: current,
                    item,
                }));
            }
            module = self.parent(current);
        }
        package
            .modules
            .iter()
            .enumerate()
            .find_map(|(index, inner)| {
                let item = inner
                    .items
                    .iter()
                    .position(|item| item.kind == Kind::Macro && item.name == name)?;
                Some(Resolved::Item(ItemId {
                    module: ModuleId {
                        package: from.package,
                        module: index,
                    },
                    item,
                }))
            })
    }

    /// Whether `from` may name what `owner` declares with `visibility`.
    fn visible(&self, visibility: &Visibility, owner: ModuleId, from: ModuleId) -> bool {
        if *visibility == Visibility::Public {
            return true;
        }
        if owner.package != from.package {
            return false;
        }
        let package = self.package(from.package);
        let inside = |path: &[String]| package.modules[from.module].path.starts_with(path);
        match visibility {
            Visibility::Public | Visibility::Crate => true,
            Visibility::Private => inside(&package.modules[owner.module].path),
            Visibility::Within(path) => inside(path),
        }
    }

    /// The headers of the impls of the package at `index`, each resolved
    /// where it is, read once, in the order of their modules and their
    /// places there.
    pub(crate) fn headers(&self, index: usize) -> Rc<Vec<Header>> {
        if let Some(headers) = self.headers.borrow().get(&index) {
            return Rc::clone(headers);
        }
        let package = self.package(index);
        let mut headers = Vec::new();
        for (module_index, module) in package.modules.iter().enumerate() {
            let module_id = ModuleId {
                package: index,
                module: module_index,
            };
            let text = self.text(index, &module.file);
            for (impl_index, impl_) in module.impls.iter().enumerate() {
                let blanket = impl_
                    .self_path
                    .as_ref()
                    .is_some_and(|path| path.len() == 1 && impl_.parameters.contains(&path[0]));
                let item = |path: &Option<Vec<String>>| match self.resolve(
                    module_id,
                    path.as_ref()?,
                    Namespace::Type,
                )? {
                    Resolved::Item(item) => Some(item),
                    _ => None,
                };
                let self_type = if blanket {
                    None
                } else {
                    item(&impl_.self_path)
                };
                let trait_item = item(&impl_.trait_path);
                let mut types = Vec::new();
                if let Some(text) = &text {
                    let header = &text[impl_.header.clone()];
                    let tokens = rawr_resolve::project::polyglot::placed(header);
                    let written =
                        super::super::written::Written::of(header, &tokens, &impl_.parameters);
                    for path in written.paths {
                        if let Some(Resolved::Item(found)) =
                            self.resolve(module_id, &path.segments, Namespace::Type)
                            && self.item_kind(found).is_type()
                            && !types.contains(&found)
                        {
                            types.push(found);
                        }
                    }
                }
                headers.push(Header {
                    id: ImplId {
                        module: module_id,
                        impl_: impl_index,
                    },
                    self_type,
                    blanket,
                    trait_item,
                    types,
                });
            }
        }
        let headers = Rc::new(headers);
        self.headers.borrow_mut().insert(index, Rc::clone(&headers));
        headers
    }

    /// The header of `impl_`, resolved where it is.
    pub(crate) fn header(&self, impl_: ImplId) -> Option<Header> {
        let headers = self.headers(impl_.module.package);
        // [`Crates::headers`] lists them in order.
        let at = headers
            .binary_search_by_key(&impl_, |header| header.id)
            .ok()?;
        Some(headers[at].clone())
    }

    /// What `item` is.
    pub(crate) fn item_kind(&self, item: ItemId) -> Kind {
        self.package(item.module.package).modules[item.module.module].items[item.item].kind
    }

    /// Whether `item` runs from source: it has a type or const parameter,
    /// it is a macro, which expands where it is called, or it is a
    /// private type only from-source code holds (D1143.1).
    pub(crate) fn item_from_source(&self, item: ItemId) -> bool {
        let package = self.package(item.module.package);
        let item = &package.modules[item.module.module].items[item.item];
        item.generic || item.interpreted || item.kind == Kind::Macro
    }

    /// Whether the members of `impl_` run from source: it has a type
    /// parameter, it is for a type that runs from source, or it is the
    /// program's.
    pub(crate) fn impl_from_source(&self, impl_: ImplId) -> bool {
        if self.is_program(impl_.module.package) {
            return true;
        }
        let package = self.package(impl_.module.package);
        if package.modules[impl_.module.module].impls[impl_.impl_].generic {
            return true;
        }
        self.header(impl_)
            .and_then(|header| header.self_type)
            .is_some_and(|self_type| self.item_from_source(self_type))
    }
}
