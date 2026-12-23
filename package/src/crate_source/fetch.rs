//! The crate item a check meets, found by what it is rather than by the
//! path that spells it (D1120.4). The check meets a crate item at a path
//! the program or a crate body writes, as `events::tinted::shade` or
//! `Style::retinted`. Here that path resolves over the configuration's
//! crate index ([`Crates`]) to the item's canonical identity, whether it
//! runs from source (D1119.1: a generic item, a member of a generic impl
//! or of a generic type, a trait's provided member, or a macro) and where
//! its source is. The check makes the per-instance choice (D1120.2): only
//! an instance the runner holds no exact contract for has its body read,
//! once per source and configuration identity.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use super::index::package::{Kind, Namespace, Visibility};
use super::index::scope::{Canonical, Crates, ImplId, ItemId, ModuleId, Resolved};
use rawr_runtime::ImmutableString;

/// A crate item the check met.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fetched {
    pub(crate) canonical: Canonical,
    pub(crate) kind: Kind,
    /// Whether it runs from source where the runner holds no instance of
    /// it. A concrete item is native code's.
    pub(crate) from_source: bool,
    /// The module that defines it, whose scope its body is read in.
    pub(crate) module: ModuleId,
    /// The impl it is a member of, when it is one.
    pub(crate) impl_: Option<ImplId>,
    /// Its file and its bytes in the file's text, as its package's
    /// features select its items.
    pub(crate) file: PathBuf,
    pub(crate) bytes: Range<usize>,
}

/// What the impl a call of a trait's member selects gives it
/// ([`Configuration::impl_member`]).
#[derive(Clone, Debug)]
pub(crate) enum Selected {
    /// The impl writes the member.
    Written(Box<ImplMember>),
    /// The impl leaves the trait's provided member to it, which runs at
    /// the call's type (`naming::provided`).
    Default,
}

/// The member of a trait's impl that a call selects, written by the impl
/// ([`Configuration::impl_member`]).
#[derive(Clone, Debug)]
pub(crate) struct ImplMember {
    /// The member, named over `owner` in its impl's module.
    pub(crate) fetched: Fetched,
    /// The stand-in owner a piece declares it over
    /// (`rawr_runtime::naming::impl_owner`).
    pub(crate) owner: String,
    /// Its impl's bytes in the file's text.
    pub(crate) impl_bytes: Range<usize>,
    /// Whether a type parameter of its impl is one only the trait's
    /// arguments name, as `M` of `impl<S, M> Diffed<M> for Tallied<S>`:
    /// a call's receiver fixes no such parameter of the function a piece
    /// declares over the owner.
    pub(crate) trait_only: bool,
}

/// The program's path to the program module that holds a crate module's
/// items, the one path a load that opens the module, a piece of it, the
/// verdict's declarations and the running build's registry name it by
/// (`located::Located::program_path`, D1186.2): `__rawr_source_iced_core::
/// widget::tree` for iced_core's `widget::tree` behind `iced`, never the
/// crate's bare library name, which the program has no dependency on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProgramModule(Box<[ImmutableString]>);

impl ProgramModule {
    /// The program module's name (`naming::name`).
    pub(crate) fn name(&self) -> ImmutableString {
        rawr_runtime::naming::name(&self.0)
    }

    /// The path the running build binds the item `name` of the module at.
    pub(crate) fn item(&self, name: &str) -> String {
        let mut path = String::new();
        for segment in &self.0 {
            path.push_str(segment);
            path.push_str("::");
        }
        path.push_str(name);
        path
    }

    /// The program's path to the module.
    pub(crate) fn path(&self) -> &[ImmutableString] {
        &self.0
    }
}

/// What each path a check met names, by the path and its namespace.
type Found = BTreeMap<(Vec<String>, Namespace), Option<Rc<Fetched>>>;

/// The crate items of one configuration that its checks meet, each found
/// once.
pub(crate) struct Configuration {
    crates: Crates,
    found: RefCell<Found>,
    /// Each inline module's text, as [`Configuration::module_text`] makes it.
    inline: RefCell<BTreeMap<ModuleId, std::sync::Arc<str>>>,
}

impl Configuration {
    pub(crate) fn new(crates: Crates) -> Self {
        Self {
            crates,
            found: RefCell::new(BTreeMap::new()),
            inline: RefCell::new(BTreeMap::new()),
        }
    }

    /// The crate item `path` names in `namespace` from the program's root,
    /// or `None` when it names none of the graph's crates' items: a
    /// program item, a std item, or nothing. `Type::member` names the
    /// member an inherent impl of the type declares, or the provided
    /// member of a trait.
    pub(crate) fn item(&self, path: &[String], namespace: Namespace) -> Option<Rc<Fetched>> {
        let key = (path.to_vec(), namespace);
        if let Some(known) = self.found.borrow().get(&key) {
            return known.clone();
        }
        let found = self.find(path, namespace).map(Rc::new);
        self.found.borrow_mut().insert(key, found.clone());
        found
    }

    /// The text of `fetched`'s file, as its package's features select its
    /// items.
    pub(crate) fn text(&self, fetched: &Fetched) -> Option<std::sync::Arc<str>> {
        self.crates.text(fetched.module.package, &fetched.file)
    }

    /// The text of the module that defines `fetched`, at its file's
    /// positions: the file's text, with every byte outside an inline
    /// module's body blank but its line breaks. A piece or a closure of
    /// an inline module, as the crossing fixture's `events::widgets` in
    /// its crate's `lib.rs`, reads that module's items alone, never its
    /// parent's `use`s, which the parent's program module holds (D1187.3).
    pub(crate) fn module_text(&self, fetched: &Fetched) -> Option<std::sync::Arc<str>> {
        let text = self.text(fetched)?;
        let Some(inline) = self.crates.inline_bytes(fetched.module) else {
            return Some(text);
        };
        if let Some(known) = self.inline.borrow().get(&fetched.module) {
            return Some(std::sync::Arc::clone(known));
        }
        let blanked: std::sync::Arc<str> = blank_outside(&text, &inline).into();
        self.inline
            .borrow_mut()
            .insert(fetched.module, std::sync::Arc::clone(&blanked));
        Some(blanked)
    }

    /// The path the program reaches the module that defines `fetched` by,
    /// from `path`, the program's path to it: the module's own path in its
    /// crate, under `path`'s first segment, when that names the defining
    /// crate; else the module by its crate's library name when it is a
    /// module file of its own; else `path` with the item's own segments
    /// dropped, as a crate that re-exports another's module reaches it.
    pub(crate) fn module_path(&self, fetched: &Fetched, path: &[String]) -> Vec<String> {
        let Some(first) = path.first() else {
            return Vec::new();
        };
        if self.crates.program_dependency(first) == Some(fetched.module.package) {
            return std::iter::once(first.clone())
                .chain(fetched.canonical.module.iter().cloned())
                .collect();
        }
        // A module file of another crate is read in its own crate's scope
        // (D1120.4), by the name the runner links that crate by, never as
        // the module of a crate that re-exports it: a facade's inline
        // module names crates the program reaches nothing of.
        if let Some(own) = self.crates.own_file_path(fetched.module) {
            return own;
        }
        let own = if fetched.canonical.name.contains("::") {
            2
        } else {
            1
        };
        path[..path.len().saturating_sub(own)].to_vec()
    }

    /// The program module that holds the items of the module that defines
    /// `fetched`, from `path`, the program's path to it ([`ProgramModule`]).
    pub(crate) fn program_module(&self, fetched: &Fetched, path: &[String]) -> ProgramModule {
        let module = match self.crates.linked_path(fetched.module) {
            Some(linked) => linked,
            None => self
                .module_path(fetched, path)
                .into_iter()
                .map(ImmutableString::from)
                .collect::<Vec<_>>(),
        };
        let program = match self.crates.located(&module) {
            Some(located) => located.program_path(&module),
            None => module.into_boxed_slice(),
        };
        ProgramModule(program)
    }

    /// The program module that holds the items of the crate module
    /// `module`, when the program's build links its crate
    /// ([`ProgramModule`]): what a kept fact's canonical identity names
    /// at a save (D1188.1).
    pub(crate) fn program_module_of(&self, module: ModuleId) -> Option<ProgramModule> {
        let linked = self.crates.linked_path(module)?;
        Some(ProgramModule(match self.crates.located(&linked) {
            Some(located) => located.program_path(&linked),
            None => linked.into_boxed_slice(),
        }))
    }

    /// The program's path to the type `name` of the crate module of
    /// `fetched`, which the program names at `path`, at that module and at
    /// each of its ancestors that names the same type: each place a
    /// running build may hold it, as iced_core's root holds `Size` through
    /// `pub use size::Size;` where its own module `size` is private
    /// (D1156.1). An ancestor with no program module of its own, as a
    /// crate's root, is the module's program path with a segment left out
    /// for each step up.
    pub(crate) fn type_paths(&self, fetched: &Fetched, path: &[String], name: &str) -> Vec<String> {
        let name = [name.to_owned()];
        let module = fetched.module;
        let Some(Resolved::Item(ty)) = self.crates.resolve(module, &name, Namespace::Type) else {
            return Vec::new();
        };
        let own = self.program_module(fetched, path);
        let mut paths = Vec::new();
        let mut at = Some(module);
        let mut up = 0;
        while let Some(ancestor) = at {
            let same = matches!(
                self.crates.resolve(ancestor, &name, Namespace::Type),
                Some(Resolved::Item(item)) if item == ty
            );
            let program = self.program_module_of(ancestor).or_else(|| {
                let kept = own.path().len().checked_sub(up).filter(|kept| *kept > 0)?;
                Some(ProgramModule(own.path()[..kept].into()))
            });
            if same && let Some(program) = program {
                paths.push(program.item(&name[0]));
            }
            at = self.crates.parent(ancestor);
            up += 1;
        }
        paths
    }

    /// The index the items are found in.
    pub(crate) fn crates(&self) -> &Crates {
        &self.crates
    }

    /// The function `name` of the module at `module` of the package whose
    /// id is `package`, by its canonical identity (D1188.2).
    pub(crate) fn function_at(
        &self,
        package: &str,
        module: &[String],
        name: &str,
    ) -> Option<Fetched> {
        let module = self.module_at(package, module)?;
        let item = self.crates.package(module.package).modules[module.module]
            .items
            .iter()
            .position(|item| item.kind == Kind::Fn && item.name == name)?;
        self.of_item(ItemId { module, item })
    }

    /// The member `name` of an inherent impl of the type `owner` of the
    /// module at `module` of the package whose id is `package`, by the
    /// type's canonical identity (D1188.2).
    pub(crate) fn member_at(
        &self,
        package: &str,
        module: &[String],
        (owner, name): (&str, &str),
    ) -> Option<Fetched> {
        let module = self.module_at(package, module)?;
        let item = self.crates.package(module.package).modules[module.module]
            .items
            .iter()
            .position(|item| {
                matches!(item.kind, Kind::Struct | Kind::Enum | Kind::Union) && item.name == owner
            })?;
        self.of_member(ItemId { module, item }, name)
    }

    /// The names of `fetched`'s type and const parameters, as its instance
    /// lists its types: an impl member's impl's first, then its own.
    pub(crate) fn parameters(&self, fetched: &Fetched) -> Option<Vec<String>> {
        let package = self.crates.package(fetched.module.package);
        let module = &package.modules[fetched.module.module];
        match fetched.impl_ {
            Some(id) => {
                let block = package.modules[id.module.module].impls.get(id.impl_)?;
                let (_, name) = fetched.canonical.name.rsplit_once("::")?;
                let member = block.members.iter().find(|member| member.name == name)?;
                let mut parameters = block.parameters.clone();
                parameters.extend(member.parameters.iter().cloned());
                Some(parameters)
            }
            None => module
                .items
                .iter()
                .find(|item| item.bytes == fetched.bytes)
                .map(|item| item.parameters.clone()),
        }
    }

    /// The program module that holds the items of the module at `module`
    /// of the package whose id is `package`, when the program's build
    /// links its crate ([`Self::program_module_of`]).
    pub(crate) fn program_module_at(
        &self,
        package: &str,
        module: &[String],
    ) -> Option<ProgramModule> {
        self.program_module_of(self.module_at(package, module)?)
    }

    /// The module at `path` of the package whose id is `package`.
    fn module_at(&self, package: &str, path: &[String]) -> Option<ModuleId> {
        let package = self.crates.graph().index_of(package)?;
        let module = self
            .crates
            .package(package)
            .modules
            .iter()
            .position(|module| module.path == path)?;
        Some(ModuleId { package, module })
    }

    /// The crate type `path`, written in the module that defines `from`,
    /// names, or whose member it names: `Container` and `Container::new`
    /// in iced_widget's `helpers`, through its `use`s (D1187.5). `None`
    /// when it names no struct, enum or union.
    pub(crate) fn type_in(&self, from: &Fetched, path: &[String]) -> Option<Fetched> {
        let item = match self.crates.resolve(from.module, path, Namespace::Type)? {
            Resolved::Item(item) | Resolved::Member(item, _) => item,
            Resolved::Module(_) => return None,
        };
        self.of_item(item)
            .filter(|found| matches!(found.kind, Kind::Struct | Kind::Enum | Kind::Union))
    }

    /// The crate trait `path`, written in the module that defines `from`,
    /// names, as `hidden::Kv` of the crate module that declares the inline
    /// module `hidden`. `None` when it names no trait of a crate.
    pub(crate) fn trait_in(&self, from: &Fetched, path: &[String]) -> Option<Fetched> {
        let item = match self.crates.resolve(from.module, path, Namespace::Type)? {
            Resolved::Item(item) => item,
            Resolved::Module(_) | Resolved::Member(..) => return None,
        };
        self.of_item(item).filter(|found| found.kind == Kind::Trait)
    }

    /// The crate function `path`, written in the module that defines
    /// `from`, names, through its `use`s and its crate's paths, as a body
    /// of `from` calls `crate::boxes::wrap(..)` (D1187.5). `None` when it
    /// names no function of a crate.
    pub(crate) fn function_in(&self, from: &Fetched, path: &[String]) -> Option<Fetched> {
        let item = match self.crates.resolve(from.module, path, Namespace::Value)? {
            Resolved::Item(item) => item,
            Resolved::Module(_) | Resolved::Member(..) => return None,
        };
        self.of_item(item).filter(|found| found.kind == Kind::Fn)
    }

    /// Each member of an impl of the type `ty`, inherent or of a trait, by
    /// its name and its signature's bytes in `ty`'s module's file, as the
    /// one that declares it writes it: what a call of the type reaches.
    /// None for an impl in another module's file.
    pub(crate) fn members_of(&self, ty: &Fetched) -> Vec<(String, Range<usize>)> {
        let package = self.crates.package(ty.module.package);
        let declared = &package.modules[ty.module.module];
        let Some(item) = declared
            .items
            .iter()
            .position(|item| item.name == ty.canonical.name && item.bytes == ty.bytes)
        else {
            return Vec::new();
        };
        let owner = ItemId {
            module: ty.module,
            item,
        };
        self.crates
            .headers(ty.module.package)
            .iter()
            .filter(|header| header.self_type == Some(owner))
            .filter(|header| package.modules[header.id.module.module].file == ty.file)
            .flat_map(|header| {
                package.modules[header.id.module.module].impls[header.id.impl_]
                    .members
                    .iter()
                    .filter(|member| member.kind == Kind::Fn)
                    .map(|member| (member.name.clone(), member.bytes.start..member.signature))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Whether `ty` is declared `pub`, so a path from outside its crate
    /// may name it: a type of narrower visibility is its crate's own, as
    /// iced_widget's `combo_box::Internal`.
    pub(crate) fn public(&self, ty: &Fetched) -> bool {
        self.crates.package(ty.module.package).modules[ty.module.module]
            .items
            .iter()
            .find(|item| item.name == ty.canonical.name && item.bytes == ty.bytes)
            .is_some_and(|item| item.visibility == Visibility::Public)
    }

    /// The name of each function member of an impl of the type `ty`,
    /// inherent or of a trait, in whichever of its crate's files the impl
    /// is: every member a call of the type reaches, as `access.rs`'s impl
    /// of a type `cells.rs` defines gives it members too.
    pub(crate) fn member_names_of(&self, ty: &Fetched) -> Vec<String> {
        let package = self.crates.package(ty.module.package);
        let declared = &package.modules[ty.module.module];
        let Some(item) = declared
            .items
            .iter()
            .position(|item| item.name == ty.canonical.name && item.bytes == ty.bytes)
        else {
            return Vec::new();
        };
        let owner = ItemId {
            module: ty.module,
            item,
        };
        self.crates
            .headers(ty.module.package)
            .iter()
            .filter(|header| header.self_type == Some(owner))
            .flat_map(|header| {
                package.modules[header.id.module.module].impls[header.id.impl_]
                    .members
                    .iter()
                    .filter(|member| member.kind == Kind::Fn)
                    .map(|member| member.name.clone())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// What `path` names from the program's root, through a crate a macro
    /// or a hidden program module names, as `__rawr_source_iced_core::text`.
    fn resolve(&self, path: &[String], namespace: Namespace) -> Option<Resolved> {
        let through = self
            .crates
            .macro_crate(path)
            .or_else(|| self.crates.hidden_crate(path));
        let (from, path) = match through {
            Some(found) => found,
            None => (self.crates.program_root()?, path),
        };
        self.crates.resolve(from, path, namespace)
    }

    /// The type at `path` from the program's root, seen from the module
    /// that holds it, so a private type resolves as its own module's
    /// bodies name it: `__rawr_source_iced_widget::overlay::menu::List`.
    fn resolve_within(&self, path: &[String]) -> Option<Resolved> {
        let (name, module) = path.split_last()?;
        let Resolved::Module(module) = self.resolve(module, Namespace::Type)? else {
            return None;
        };
        self.crates
            .resolve(module, std::slice::from_ref(name), Namespace::Type)
    }

    /// The member `name` of the impl of the trait at `trait_path`, from
    /// the program's root, for `self_type`, the type a call fixes, as
    /// `&str` of iced_core's `impl<'a> IntoFragment<'a> for &'a str`, or
    /// `Theme` of iced_widget's `impl combo_box::Catalog for Theme`
    /// (D1197.2): the one impl of the trait's crate whose self type selects
    /// it ([`super::impl_member::Shape`]), a path by its type's name. Rust's
    /// orphan rule puts an impl for a foreign self type in the trait's
    /// crate. The impl writes the member, or leaves the trait's provided
    /// one to it ([`Selected`]).
    pub(crate) fn impl_member(
        &self,
        trait_path: &[String],
        self_type: &str,
        name: &str,
    ) -> Option<Selected> {
        use super::impl_member::{self_type_bytes, Shape};
        use rawr_resolve::project::polyglot::{placed, Token};
        let Some(Resolved::Item(trait_item)) = self.resolve(trait_path, Namespace::Type) else {
            return None;
        };
        if self.crates.item_kind(trait_item) != Kind::Trait
            || self.crates.is_program(trait_item.module.package)
        {
            return None;
        }
        let ty = Shape::of(self_type, &[])?;
        // Rust's orphan rule puts the impl in the trait's crate or in the
        // self type's, as iced_renderer's fallback `Renderer` implements
        // iced_core's `text::Renderer`.
        let own = self_type
            .split('<')
            .next()
            .map(|head| {
                head.trim()
                    .split("::")
                    .map(String::from)
                    .collect::<Vec<_>>()
            })
            .and_then(|path| {
                // From the program's root, or from the crate its first
                // segment names, as a type's path spells it from its own
                // crate: `iced_widget::renderer::fallback::Renderer`. A
                // private type is seen from its own module, as its crate's
                // bodies see it (D1197.2): iced_widget's
                // `overlay::menu::List`.
                let resolved = self
                    .resolve(&path, Namespace::Type)
                    .or_else(|| {
                        let (first, rest) = path.split_first()?;
                        let root = self.crates.library_root(first)?;
                        self.crates.resolve(root, rest, Namespace::Type)
                    })
                    .or_else(|| self.resolve_within(&path))?;
                match resolved {
                    Resolved::Item(item) => Some(item.module.package),
                    Resolved::Module(_) | Resolved::Member(..) => None,
                }
            })
            .filter(|package| *package != trait_item.module.package);
        let headers = std::iter::once(trait_item.module.package)
            .chain(own)
            .map(|package| self.crates.headers(package))
            .collect::<Vec<_>>();
        let mut found = headers
            .iter()
            .flat_map(|headers| headers.iter())
            .filter(|header| header.trait_item == Some(trait_item) && !header.blanket)
            .filter(|header| {
                let package = self.crates.package(header.id.module.package);
                let module = &package.modules[header.id.module.module];
                let block = &module.impls[header.id.impl_];
                let Some(text) = self.crates.text(header.id.module.package, &module.file) else {
                    return false;
                };
                let written = &text[block.header.clone()];
                self_type_bytes(written)
                    .and_then(|bytes| Shape::of(&written[bytes], &block.parameters))
                    .is_some_and(|written| written.selects(&ty))
            });
        let (Some(header), None) = (found.next(), found.next()) else {
            return None;
        };
        let package = self.crates.package(header.id.module.package);
        let module = &package.modules[header.id.module.module];
        let block = &module.impls[header.id.impl_];
        // A function, or an associated const, whose value the piece
        // writes as one (`Member::of_impl`).
        let Some(member) = block
            .members
            .iter()
            .find(|member| matches!(member.kind, Kind::Fn | Kind::Const) && member.name == name)
        else {
            return self
                .of_member(trait_item, name)
                .filter(|member| member.kind == Kind::Fn && member.from_source)
                .map(|_| Selected::Default);
        };
        let trait_only = self
            .crates
            .text(header.id.module.package, &module.file)
            .and_then(|text| {
                let written = &text[block.header.clone()];
                let bytes = self_type_bytes(written)?;
                let named = placed(&written[bytes])
                    .into_iter()
                    .filter_map(|(token, _)| match token {
                        Token::Ident(name, _) => Some(name),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                Some(
                    block
                        .parameters
                        .iter()
                        .filter(|parameter| !parameter.starts_with('\''))
                        .any(|parameter| !named.contains(&parameter.as_str())),
                )
            })
            .unwrap_or(false);
        let trait_name = self.crates.canonical(trait_item).name;
        let owner = rawr_runtime::naming::impl_owner(&trait_name, header.id.impl_);
        let mut canonical = self.crates.member_canonical(header.id, name);
        canonical.name = format!("{owner}::{name}");
        Some(Selected::Written(Box::new(ImplMember {
            fetched: Fetched {
                canonical,
                kind: Kind::Fn,
                from_source: true,
                module: header.id.module,
                impl_: Some(header.id),
                file: module.file.clone(),
                bytes: member.bytes.clone(),
            },
            owner,
            impl_bytes: block.bytes.clone(),
            trait_only,
        })))
    }

    fn find(&self, path: &[String], namespace: Namespace) -> Option<Fetched> {
        match self.resolve(path, namespace)? {
            Resolved::Module(_) => None,
            Resolved::Item(item) => self.of_item(item),
            Resolved::Member(owner, member) => self.of_member(owner, &member),
        }
    }

    /// The std path a crate module re-exports the macro `path` names from,
    /// as rustc resolves it: log's `__private_api` writes `pub use
    /// std::{format_args, module_path, stringify};`, so its rules'
    /// `$crate::__private_api::format_args!` is std's `format_args!`.
    /// `None` when `path`'s module imports no such name from std, core or
    /// alloc.
    pub(crate) fn std_macro(&self, path: &[String]) -> Option<Vec<String>> {
        let (name, module) = path.split_last()?;
        let through = self
            .crates
            .macro_crate(module)
            .or_else(|| self.crates.hidden_crate(module));
        let (from, module) = match through {
            Some(found) => found,
            None => (self.crates.program_root()?, module),
        };
        let module = if module.is_empty() {
            from
        } else {
            let Resolved::Module(module) = self.crates.resolve(from, module, Namespace::Type)?
            else {
                return None;
            };
            module
        };
        let package = self.crates.package(module.package);
        package.modules[module.module]
            .imports
            .iter()
            .filter(|import| import.bound.as_deref() == Some(name.as_str()))
            .find_map(|import| {
                let mut imported = import.path.clone();
                if imported.first().is_some_and(String::is_empty) {
                    imported.remove(0);
                }
                matches!(
                    imported.first().map(String::as_str),
                    Some("std" | "core" | "alloc")
                )
                .then_some(imported)
            })
    }

    fn of_item(&self, id: ItemId) -> Option<Fetched> {
        if self.crates.is_program(id.module.package) {
            return None;
        }
        let package = self.crates.package(id.module.package);
        let module = &package.modules[id.module.module];
        let item = &module.items[id.item];
        Some(Fetched {
            canonical: self.crates.canonical(id),
            kind: item.kind,
            from_source: self.crates.item_from_source(id),
            module: id.module,
            impl_: None,
            file: module.file.clone(),
            bytes: item.bytes.clone(),
        })
    }

    /// The member `name` of `owner`: one an inherent impl of the type
    /// `owner` declares, or a provided member of the trait `owner`.
    fn of_member(&self, owner: ItemId, name: &str) -> Option<Fetched> {
        if self.crates.is_program(owner.module.package) {
            return None;
        }
        if self.crates.item_kind(owner) == Kind::Trait {
            let package = self.crates.package(owner.module.package);
            let module = &package.modules[owner.module.module];
            let member = module.items[owner.item]
                .members
                .iter()
                .find(|member| member.name == name)?;
            let mut canonical = self.crates.canonical(owner);
            canonical.name = format!("{}::{name}", canonical.name);
            return Some(Fetched {
                canonical,
                kind: member.kind,
                from_source: member.provided,
                module: owner.module,
                impl_: None,
                file: module.file.clone(),
                bytes: member.bytes.clone(),
            });
        }
        let headers = self.crates.headers(owner.module.package);
        let package = self.crates.package(owner.module.package);
        headers
            .iter()
            .filter(|header| header.self_type == Some(owner))
            .find_map(|header| {
                let module = &package.modules[header.id.module.module];
                let block = &module.impls[header.id.impl_];
                if block.trait_path.is_some() {
                    return None;
                }
                let member = block.members.iter().find(|member| member.name == name)?;
                Some(Fetched {
                    canonical: self.crates.member_canonical(header.id, name),
                    kind: member.kind,
                    // A private member runs from source wherever its crate's
                    // body calls it: no other crate names it, so the build
                    // holds no native form of it, as iced_core's
                    // `Receipt::new` that `Bus::push` calls (D1197.2).
                    from_source: member.generic
                        || !member.public
                        || self.crates.impl_from_source(header.id),
                    module: header.id.module,
                    impl_: Some(header.id),
                    file: module.file.clone(),
                    bytes: member.bytes.clone(),
                })
            })
    }
}

/// `text` with each byte outside `kept` a space but its line breaks, so
/// every byte keeps its position.
fn blank_outside(text: &str, kept: &Range<usize>) -> String {
    let mut blanked = String::with_capacity(text.len());
    for (at, character) in text.char_indices() {
        if kept.contains(&at) || character == '\n' {
            blanked.push(character);
        } else {
            blanked.extend(std::iter::repeat_n(' ', character.len_utf8()));
        }
    }
    blanked
}

#[cfg(test)]
mod tests;
