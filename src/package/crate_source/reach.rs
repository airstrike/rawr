//! The crate items a program reaches, followed through what they mean,
//! never through their names (D1120.4): from the program's paths, through
//! the crate index (`index`), to the items they name, and through the
//! bodies of the generic ones, each read in its own module's scope, to the
//! items those name in turn.
//!
//! A crate's concrete items stay native, so reach records them and reads
//! only their signatures, which give the program its values: their bodies
//! are native code's. Its generic items run from source at the program's
//! types, so reach goes through them:
//! - a generic function or type, through its whole text;
//! - a type's inherent members, each one a path names (`Container::new`)
//!   or a method call names (`.padding(..)`) once the type is reached;
//! - a trait impl, whole, once every type its header names is reached:
//!   native code may call any member of it, as through a vtable or a
//!   bound, and its trait's provided members that it leaves to the trait;
//! - a trait's provided member, where a call names it;
//! - a macro, through its body, with `$crate` its own crate.
//!
//! What a body writes is read from its tokens (`written`), so reach visits
//! at least every item the program runs, and maybe more.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::PathBuf;

use super::index::package::{Kind, Namespace};
use super::index::scope::{Canonical, Crates, Header, ImplId, ItemId, ModuleId, Resolved};
use super::written::{Use, Written};

/// The crate items a program reaches.
#[derive(Debug, Default)]
pub(crate) struct Reach {
    pub(crate) items: Vec<Reached>,
}

/// One crate item a program reaches.
#[derive(Clone, Debug)]
pub(crate) struct Reached {
    pub(crate) canonical: Canonical,
    pub(crate) kind: Kind,
    /// Whether it runs from source: a generic item, a member of a generic
    /// impl or of a generic type, a trait's provided member or a macro.
    /// The others stay native.
    pub(crate) generic: bool,
    /// Its file and its bytes in the file's text, as its package's
    /// features select its items.
    pub(crate) file: PathBuf,
    pub(crate) bytes: Range<usize>,
    /// The trait of the impl it is a member of, when that is a trait
    /// impl, which reach reaches whole once its types are, though no body
    /// names the member.
    pub(crate) trait_impl: Option<TraitImpl>,
}

/// The trait of a trait impl a [`Reached`] member is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TraitImpl {
    /// The prelude's `Drop`, whose `drop` no code calls (E0040).
    Destructor,
    Other,
}

impl TraitImpl {
    /// The trait `impl_` implements, by its written path where no crate
    /// of the graph defines it: a `Drop` the graph doesn't define is the
    /// prelude's, as rustc resolves it.
    fn of(crates: &Crates, impl_: ImplId, written: Option<&[String]>) -> Option<Self> {
        let written = written?;
        let defined = crates
            .header(impl_)
            .is_some_and(|header| header.trait_item.is_some());
        let destructor = !defined
            && matches!(
                written.iter().map(String::as_str).collect::<Vec<_>>()[..],
                ["Drop"] | ["std" | "core", "ops", "Drop"]
            );
        Some(if destructor {
            Self::Destructor
        } else {
            Self::Other
        })
    }
}

/// One thing reach visits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Node {
    Item(ItemId),
    /// A trait impl, whole: its header and every member.
    Impl(ImplId),
    /// An impl's header alone, which an inherent member's reach reads.
    Header(ImplId),
    /// One member of an inherent impl, by its index.
    Member(ImplId, usize),
    /// A trait's provided member, by its index.
    Provided(ItemId, usize),
}

impl Reach {
    /// What the program of `crates` reaches, through every body that may
    /// run from source.
    pub(crate) fn of(crates: &Crates) -> Self {
        Self::walked(crates, Follow::Generic)
    }

    /// What the program of `crates` reaches through its own text and the
    /// macros it expands, reading only the signatures of the crate items
    /// it names (D1120.3, the linked set): a crate generic the program
    /// calls at its own types is held native at their stand-ins (rule C),
    /// so its body is native code's, as `iced::run`'s is. Its items are
    /// the crate generics the program's own paths name, after
    /// re-exports, and the members their values give it.
    pub(crate) fn linked(crates: &Crates) -> Self {
        Self::walked(crates, Follow::Program)
    }

    /// What every generic body of the packages `within` names, by their
    /// indexes in `crates`' graph, read in its own module's scope (D1120.5):
    /// the concrete items a body may call natively whatever instance runs
    /// it from source, which the runner is prepared with. No body of
    /// another package is read.
    pub(crate) fn prepared(crates: &Crates, within: &BTreeSet<usize>) -> Self {
        let mut walk = Walk::new(crates, Follow::Generic);
        walk.within = Some(within.clone());
        for &package_index in within {
            walk.seed_generic(package_index);
        }
        // D1123.3's measurement seeds every nameable item too, by hand.
        if std::env::var_os("RAWR_PREPARED_NAMEABLE").is_some_and(|on| on == "1") {
            for item in crates.nameable().1 {
                walk.visit(Node::Item(item));
            }
        }
        walk.run();
        walk.into_reach()
    }

    /// What the generic items of the packages the program's direct
    /// dependencies make nameable reach through every body that may run
    /// from source, in any package: D1121.5's linked set, a function of
    /// the configuration alone. On iced it is 67 packages and 13k items,
    /// so the runner links the program's own set (`linked`) and rebuilds
    /// an owning crate a later save first needs; this walk measures it.
    pub(crate) fn configured(crates: &Crates) -> Self {
        let mut walk = Walk::new(crates, Follow::Generic);
        for package_index in crates.nameable_packages() {
            walk.seed_generic(package_index);
        }
        walk.run();
        walk.into_reach()
    }

    /// What every item the program's direct dependencies make nameable
    /// reaches (D1123.1): each nameable item, concrete or generic, by its
    /// canonical identity, then every body that may run from source, in
    /// any package, unioned with the program's own reach. This walk
    /// measures D1123.3's seeds.
    #[cfg(test)]
    pub(crate) fn nameable(crates: &Crates) -> Self {
        let mut walk = Walk::new(crates, Follow::Generic);
        walk.seed();
        for item in crates.nameable().1 {
            walk.visit(Node::Item(item));
        }
        walk.run();
        walk.into_reach()
    }

    fn walked(crates: &Crates, follow: Follow) -> Self {
        let mut walk = Walk::new(crates, follow);
        walk.seed();
        walk.run();
        walk.into_reach()
    }
}

impl<'c> Walk<'c> {
    fn new(crates: &'c Crates, follow: Follow) -> Self {
        Walk {
            crates,
            follow,
            within: None,
            reached: BTreeSet::new(),
            pending: Vec::new(),
            types: BTreeSet::new(),
            traits: BTreeSet::new(),
            called: BTreeSet::new(),
            wanted: BTreeSet::new(),
            touched: BTreeSet::new(),
            inherent: BTreeMap::new(),
            waiting: BTreeMap::new(),
            missing: BTreeMap::new(),
        }
    }
}

/// Which crate bodies a walk reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Follow {
    /// Each body that may run from source.
    Generic,
    /// None but macros': a crate item's signature alone.
    Program,
}

struct Walk<'c> {
    crates: &'c Crates,
    follow: Follow,
    /// The packages whose bodies and impls the walk reads, when not all.
    within: Option<BTreeSet<usize>>,
    reached: BTreeSet<Node>,
    pending: Vec<Node>,
    /// The types and traits reached so far.
    types: BTreeSet<ItemId>,
    traits: BTreeSet<ItemId>,
    /// Each method name a call names.
    called: BTreeSet<String>,
    /// Each associated item a path names, by its type or trait.
    wanted: BTreeSet<(ItemId, String)>,
    /// The packages a reached item is in, whose impls reach reads.
    touched: BTreeSet<usize>,
    /// The inherent impls of each type of a touched package.
    inherent: BTreeMap<ItemId, Vec<ImplId>>,
    /// The trait impls of touched packages not reached yet, by each type
    /// or trait one waits for.
    waiting: BTreeMap<ItemId, Vec<ImplId>>,
    /// How many types and traits each waiting trait impl waits for.
    missing: BTreeMap<ImplId, usize>,
}

impl Walk<'_> {
    /// Every item and impl of the program's own modules, which run from
    /// source whole.
    fn seed(&mut self) {
        let Some(root) = self.crates.program_root() else {
            return;
        };
        let package = self.crates.package(root.package);
        for (module_index, module) in package.modules.iter().enumerate() {
            let module_id = ModuleId {
                package: root.package,
                module: module_index,
            };
            for item in 0..module.items.len() {
                self.visit(Node::Item(ItemId {
                    module: module_id,
                    item,
                }));
            }
            for impl_ in 0..module.impls.len() {
                self.visit(Node::Impl(ImplId {
                    module: module_id,
                    impl_,
                }));
            }
        }
    }

    /// Every generic item, generic impl, generic member of a concrete impl
    /// and trait's provided member of the package at `index`.
    fn seed_generic(&mut self, index: usize) {
        let package = self.crates.package(index);
        for (module_index, module) in package.modules.iter().enumerate() {
            let module_id = ModuleId {
                package: index,
                module: module_index,
            };
            for (item_index, item) in module.items.iter().enumerate() {
                let id = ItemId {
                    module: module_id,
                    item: item_index,
                };
                if self.crates.item_from_source(id) {
                    self.visit(Node::Item(id));
                }
                if item.kind == Kind::Trait {
                    for (member, declared) in item.members.iter().enumerate() {
                        if declared.provided {
                            self.visit(Node::Provided(id, member));
                        }
                    }
                }
            }
            for (impl_index, block) in module.impls.iter().enumerate() {
                let id = ImplId {
                    module: module_id,
                    impl_: impl_index,
                };
                if self.impl_from_source(id) {
                    self.visit(Node::Impl(id));
                    continue;
                }
                for (member, declared) in block.members.iter().enumerate() {
                    if declared.generic {
                        self.visit(Node::Member(id, member));
                    }
                }
            }
        }
    }

    /// Whether the walk reads the bodies and impls of the package at
    /// `index`.
    fn reads(&self, index: usize) -> bool {
        self.within
            .as_ref()
            .is_none_or(|within| within.contains(&index))
    }

    fn visit(&mut self, node: Node) {
        if self.reached.insert(node) {
            self.pending.push(node);
        }
    }

    fn run(&mut self) {
        while let Some(node) = self.pending.pop() {
            match node {
                Node::Item(item) => self.item(item),
                Node::Impl(impl_) => self.whole_impl(impl_),
                Node::Header(impl_) => self.header(impl_),
                Node::Member(impl_, member) => self.member(impl_, member),
                Node::Provided(trait_item, member) => self.provided(trait_item, member),
            }
        }
    }

    fn item(&mut self, id: ItemId) {
        let reads = self.reads(id.module.package);
        if reads {
            self.touch(id.module.package);
        }
        let package = self.crates.package(id.module.package);
        let module = &package.modules[id.module.module];
        let item = &module.items[id.item];
        let program = self.crates.is_program(id.module.package);
        if item.kind.is_type() {
            self.types.insert(id);
            self.reach_type(id);
        }
        if item.kind == Kind::Trait {
            self.traits.insert(id);
            for (index, member) in item.members.iter().enumerate() {
                if member.provided
                    && (self.called.contains(&member.name)
                        || self.wanted.contains(&(id, member.name.clone())))
                {
                    self.visit(Node::Provided(id, index));
                }
            }
            self.unblock(id);
        }
        if !reads {
            return;
        }
        // A concrete function's body is native code's; its signature
        // gives the program its values, whose members it may call.
        let signature_only = !program && (self.follow == Follow::Program || !item.generic);
        let bytes = match item.kind {
            Kind::Module | Kind::Trait => None,
            Kind::Fn if signature_only => Some(item.bytes.start..item.signature),
            Kind::Macro => Some(item.bytes.clone()),
            _ if !program && self.follow == Follow::Program => None,
            _ => Some(item.bytes.clone()),
        };
        if let Some(bytes) = bytes {
            let parameters = item.parameters.clone();
            self.walk(id.module, &module.file, bytes, &parameters, None);
        }
    }

    /// Reads the impls of the package at `index` once a reached item is
    /// in it.
    fn touch(&mut self, index: usize) {
        if !self.touched.insert(index) {
            return;
        }
        let headers = self.crates.headers(index);
        let package = self.crates.package(index);
        for header in headers.iter() {
            let impl_ = &package.modules[header.id.module.module].impls[header.id.impl_];
            match (impl_.trait_path.is_some(), header.self_type) {
                (false, Some(self_type)) => {
                    self.inherent.entry(self_type).or_default().push(header.id);
                    if self.types.contains(&self_type) {
                        self.reach_inherent(self_type, header.id);
                    }
                }
                (false, None) => {}
                (true, _) => self.wait(header),
            }
        }
    }

    /// A type just reached: the inherent members calls and paths name,
    /// and the trait impls it was the last type of.
    fn reach_type(&mut self, id: ItemId) {
        for impl_ in self.inherent.get(&id).cloned().unwrap_or_default() {
            self.reach_inherent(id, impl_);
        }
        self.unblock(id);
    }

    /// The members of `impl_`, an inherent impl of the reached `type_`,
    /// that a call or a path names.
    fn reach_inherent(&mut self, type_: ItemId, impl_: ImplId) {
        let package = self.crates.package(impl_.module.package);
        let members = &package.modules[impl_.module.module].impls[impl_.impl_].members;
        for (index, member) in members.iter().enumerate() {
            if self.called.contains(&member.name)
                || self.wanted.contains(&(type_, member.name.clone()))
            {
                self.visit(Node::Member(impl_, index));
            }
        }
    }

    /// A trait impl of a touched package, reached once its trait, if the
    /// graph has it, and every type its header names are. A blanket impl
    /// of a trait outside the graph names nothing of the program's, and
    /// an impl for a type outside the graph is no program's to run.
    fn wait(&mut self, header: &Header) {
        let applies = if header.blanket {
            header.trait_item.is_some()
        } else {
            header.self_type.is_some()
        };
        if !applies {
            return;
        }
        let mut needed = header.types.clone();
        needed.extend(header.self_type);
        needed.extend(header.trait_item);
        needed.sort();
        needed.dedup();
        needed.retain(|item| !self.types.contains(item) && !self.traits.contains(item));
        if needed.is_empty() {
            self.visit(Node::Impl(header.id));
            return;
        }
        self.missing.insert(header.id, needed.len());
        for item in needed {
            self.waiting.entry(item).or_default().push(header.id);
        }
    }

    /// The trait impls that waited for `item`, just reached, alone.
    fn unblock(&mut self, item: ItemId) {
        for impl_ in self.waiting.remove(&item).unwrap_or_default() {
            let Some(missing) = self.missing.get_mut(&impl_) else {
                continue;
            };
            *missing -= 1;
            if *missing == 0 {
                self.missing.remove(&impl_);
                self.visit(Node::Impl(impl_));
            }
        }
    }

    fn impl_from_source(&self, impl_: ImplId) -> bool {
        self.crates.impl_from_source(impl_)
    }

    /// The type `impl_` is for, when it is one of the graph's.
    fn self_type(&self, impl_: ImplId) -> Option<ItemId> {
        self.crates.header(impl_)?.self_type
    }

    fn whole_impl(&mut self, impl_: ImplId) {
        self.visit(Node::Header(impl_));
        let package = self.crates.package(impl_.module.package);
        let block = &package.modules[impl_.module.module].impls[impl_.impl_];
        for index in 0..block.members.len() {
            self.visit(Node::Member(impl_, index));
        }
        // The trait's provided members the impl leaves to it.
        let trait_item = self
            .crates
            .header(impl_)
            .and_then(|header| header.trait_item);
        if let Some(trait_item) = trait_item {
            let trait_package = self.crates.package(trait_item.module.package);
            let declared =
                &trait_package.modules[trait_item.module.module].items[trait_item.item].members;
            for (index, member) in declared.iter().enumerate() {
                let overridden = block.members.iter().any(|own| own.name == member.name);
                if member.provided && !overridden {
                    self.visit(Node::Provided(trait_item, index));
                }
            }
        }
    }

    fn header(&mut self, impl_: ImplId) {
        if !self.impl_from_source(impl_) || !self.reads(impl_.module.package) {
            return;
        }
        let package = self.crates.package(impl_.module.package);
        let module = &package.modules[impl_.module.module];
        let block = &module.impls[impl_.impl_];
        let self_type = self.self_type(impl_);
        let parameters = block.parameters.clone();
        self.walk(
            impl_.module,
            &module.file,
            block.header.clone(),
            &parameters,
            self_type,
        );
    }

    fn member(&mut self, impl_: ImplId, index: usize) {
        self.visit(Node::Header(impl_));
        if !self.reads(impl_.module.package) {
            return;
        }
        let package = self.crates.package(impl_.module.package);
        let module = &package.modules[impl_.module.module];
        let block = &module.impls[impl_.impl_];
        let member = &block.members[index];
        // A native member's signature alone, as a concrete function's.
        let bytes =
            if self.follow == Follow::Generic && (member.generic || self.impl_from_source(impl_)) {
                member.bytes.clone()
            } else {
                member.bytes.start..member.signature
            };
        let mut parameters = block.parameters.clone();
        parameters.extend(member.parameters.iter().cloned());
        let self_type = self.self_type(impl_);
        self.walk(impl_.module, &module.file, bytes, &parameters, self_type);
    }

    fn provided(&mut self, trait_item: ItemId, index: usize) {
        if !self.reads(trait_item.module.package) {
            return;
        }
        let package = self.crates.package(trait_item.module.package);
        let module = &package.modules[trait_item.module.module];
        let item = &module.items[trait_item.item];
        let member = &item.members[index];
        let mut parameters = item.parameters.clone();
        parameters.extend(member.parameters.iter().cloned());
        let bytes = match self.follow {
            Follow::Generic => member.bytes.clone(),
            Follow::Program => member.bytes.start..member.signature,
        };
        self.walk(trait_item.module, &module.file, bytes, &parameters, None);
    }

    /// Follows what the bytes `bytes` of `file` write, read in the scope of
    /// `module`, in an impl for `self_type` when there is one.
    fn walk(
        &mut self,
        module: ModuleId,
        file: &std::path::Path,
        bytes: Range<usize>,
        parameters: &[String],
        self_type: Option<ItemId>,
    ) {
        let Some(text) = self.crates.text(module.package, file) else {
            return;
        };
        let Some(written) = text.get(bytes.clone()) else {
            return;
        };
        let tokens = crate::package::polyglot::placed(written);
        let written = Written::of(written, &tokens, parameters);
        for path in &written.paths {
            if path.segments.first().is_some_and(|first| first == "Self") {
                match (self_type, path.segments.get(1)) {
                    (Some(self_type), Some(member)) => self.want(self_type, member),
                    (None, Some(member)) => self.call(member),
                    _ => {}
                }
                continue;
            }
            let namespaces: &[Namespace] = match path.used {
                Use::Macro => &[Namespace::Macro],
                Use::Call => &[Namespace::Value, Namespace::Type],
                Use::Other => &[Namespace::Type, Namespace::Value],
            };
            for namespace in namespaces {
                match self.crates.resolve(module, &path.segments, *namespace) {
                    Some(Resolved::Item(item)) => self.visit(Node::Item(item)),
                    Some(Resolved::Member(item, member)) => {
                        self.visit(Node::Item(item));
                        self.want(item, &member);
                    }
                    Some(Resolved::Module(_)) | None => {}
                }
            }
        }
        for method in &written.methods {
            self.call(method);
        }
        for (trait_path, member) in &written.qualified {
            if let Some(Resolved::Item(item)) =
                self.crates.resolve(module, trait_path, Namespace::Type)
            {
                self.visit(Node::Item(item));
                self.want(item, member);
            }
        }
    }

    /// A path names the associated item `member` of the type or trait `item`.
    fn want(&mut self, item: ItemId, member: &str) {
        if !self.wanted.insert((item, member.to_owned())) {
            return;
        }
        if self.types.contains(&item) {
            for impl_ in self.inherent.get(&item).cloned().unwrap_or_default() {
                self.reach_inherent(item, impl_);
            }
        }
        if self.traits.contains(&item) {
            self.reach_provided(item, member);
        }
    }

    /// A call names the method `name`, on a receiver reach can't type: each
    /// reached type's inherent member of the name, and each reached trait's
    /// provided one.
    fn call(&mut self, name: &str) {
        if !self.called.insert(name.to_owned()) {
            return;
        }
        let types = self.types.iter().copied().collect::<Vec<_>>();
        for type_ in types {
            for impl_ in self.inherent.get(&type_).cloned().unwrap_or_default() {
                self.reach_inherent(type_, impl_);
            }
        }
        let traits = self.traits.iter().copied().collect::<Vec<_>>();
        for trait_item in traits {
            self.reach_provided(trait_item, name);
        }
    }

    /// The provided member `name` of the reached trait `trait_item`.
    fn reach_provided(&mut self, trait_item: ItemId, name: &str) {
        let package = self.crates.package(trait_item.module.package);
        let members = &package.modules[trait_item.module.module].items[trait_item.item].members;
        for (index, member) in members.iter().enumerate() {
            if member.provided && member.name == name {
                self.visit(Node::Provided(trait_item, index));
            }
        }
    }

    /// The crate items reached, each once.
    fn into_reach(self) -> Reach {
        let mut items = Vec::new();
        for node in &self.reached {
            let package_index = match node {
                Node::Item(item) | Node::Provided(item, _) => item.module.package,
                Node::Impl(impl_) | Node::Header(impl_) | Node::Member(impl_, _) => {
                    impl_.module.package
                }
            };
            if self.crates.is_program(package_index) {
                continue;
            }
            let package = self.crates.package(package_index);
            match *node {
                Node::Item(id) => {
                    let module = &package.modules[id.module.module];
                    let item = &module.items[id.item];
                    if item.kind == Kind::Module {
                        continue;
                    }
                    items.push(Reached {
                        canonical: self.crates.canonical(id),
                        kind: item.kind,
                        generic: self.crates.item_from_source(id),
                        file: module.file.clone(),
                        bytes: item.bytes.clone(),
                        trait_impl: None,
                    });
                }
                Node::Member(impl_, index) => {
                    let module = &package.modules[impl_.module.module];
                    let member = &module.impls[impl_.impl_].members[index];
                    items.push(Reached {
                        canonical: self.crates.member_canonical(impl_, &member.name),
                        kind: member.kind,
                        generic: member.generic || self.impl_from_source(impl_),
                        file: module.file.clone(),
                        bytes: member.bytes.clone(),
                        trait_impl: TraitImpl::of(
                            self.crates,
                            impl_,
                            module.impls[impl_.impl_].trait_path.as_deref(),
                        ),
                    });
                }
                Node::Provided(trait_item, index) => {
                    let module = &package.modules[trait_item.module.module];
                    let item = &module.items[trait_item.item];
                    let mut canonical = self.crates.canonical(trait_item);
                    canonical.name = format!("{}::{}", canonical.name, item.members[index].name);
                    items.push(Reached {
                        canonical,
                        kind: item.members[index].kind,
                        generic: true,
                        file: module.file.clone(),
                        bytes: item.members[index].bytes.clone(),
                        trait_impl: None,
                    });
                }
                Node::Impl(_) | Node::Header(_) => {}
            }
        }
        Reach { items }
    }
}

#[cfg(test)]
mod tests;
