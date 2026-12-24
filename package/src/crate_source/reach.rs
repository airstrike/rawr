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

use super::index::package::{Kind, Namespace, Visibility};
use super::index::scope::{Canonical, Crates, Header, ImplId, ItemId, ModuleId, Resolved};
use super::written::{Receiver, Use, Written};

/// The crate items a program reaches.
#[derive(Debug, Default)]
pub(crate) struct Reach {
    pub(crate) items: Vec<Reached>,
    /// Each from-source node a check may include from source, by its
    /// canonical identity (D1130.1): filled by [`Reach::prepared`] alone.
    pub(crate) included: BTreeMap<Canonical, Included>,
    /// Each impl at each instance of its type the configuration fixes,
    /// with the members it reaches there (D1130.2): filled by
    /// [`Reach::prepared`] alone.
    pub(crate) instances: Vec<fixed::Instanced>,
    /// Each generic struct or enum at each instance the configuration
    /// fixes, where a seed's derives bind (D1158.2): filled by
    /// [`Reach::prepared`] alone.
    pub(crate) fixed_types: Vec<fixed::FixedType>,
    /// Each free generic function at each set of its own arguments a
    /// recorded call fixes (D1157.2): filled by [`Reach::prepared`] alone.
    pub(crate) functions: Vec<fixed::CalledFunction>,
    /// The shape closure (D1130.3), measured by the prepared walk of a
    /// test.
    #[cfg(test)]
    pub(crate) shapes: Vec<shape::Shaped>,
}

/// A name a module's program module keeps an item by: its package, its
/// module's path in the package and the name.
pub(crate) type Named = (usize, Vec<String>, String);

/// What a check includes from source with one from-source node, when an
/// instance needs it (D1130.1): the names its module's program module
/// keeps for it (`polyglot::generic_items`), by package index and module
/// path, the nodes its typed edges reach, and the impls of a type, which
/// run from source with it. A call by name never feeds it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Included {
    pub(crate) names: BTreeSet<Named>,
    pub(crate) follows: BTreeSet<Canonical>,
    pub(crate) parts: BTreeSet<Canonical>,
    /// Whether its use has no native form, as a generic item other crates
    /// can't name has no native path (D1137.1): a from-source body's use of
    /// it fails wherever it is, so the body includes it.
    pub(crate) private: bool,
    /// Whether it is a type alias, which rustc expands where it is named,
    /// so it has no native form of its own to hold (D1152.5).
    pub(crate) alias: bool,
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
    /// The type of the graph the impl it is a member of is for.
    pub(crate) self_type: Option<ItemId>,
    /// Whether it is reached only with its whole impl, which joined once
    /// the types in its header were reached: no text, record or seed
    /// names it (D1158.2).
    pub(crate) joined: bool,
    /// Whether the impl it is a member of writes its trait through a
    /// path, as `impl core::Renderer for Renderer<A, B>` does, which a
    /// binding of a method calls through that path (#2698).
    pub(crate) pathed_trait: bool,
    /// Whether it is a method, whose signature's first input is a `self`.
    pub(crate) receiver: bool,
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
    /// another package is read. With `cells`, each crate's rows are read
    /// from its cell and kept there.
    pub(crate) fn prepared(
        crates: &Crates,
        within: &BTreeSet<usize>,
        cells: Option<cell::Cells>,
        typed: Option<fixed::Typed>,
    ) -> Self {
        let mut walk = Walk::new(crates, Follow::Generic);
        walk.within = Some(within.clone());
        walk.cells = cells;
        walk.typed = typed;
        for &package_index in within {
            walk.seed_generic(package_index);
        }
        // Every item the direct dependencies make nameable, concrete or
        // generic, seeds it too (D1123.1, D1127.5).
        for item in crates.nameable().1 {
            walk.visit(Node::Item(item));
        }
        walk.run();
        if let Some(cells) = walk.cells.as_mut() {
            cells.write(crates);
        }
        let included = walk.included();
        let instances = walk.instanced();
        let fixed_types = walk.fixed_types();
        let functions = walk.called_functions();
        #[cfg(test)]
        let shapes = walk.shapes();
        let mut reach = walk.into_reach();
        reach.included = included;
        reach.instances = instances;
        reach.fixed_types = fixed_types;
        reach.functions = functions;
        #[cfg(test)]
        {
            reach.shapes = shapes;
        }
        reach
    }

    /// Each of `touches`, a touch a generic body of a package of `within`
    /// makes (D1157.1), at the fixed instance of its type it names.
    pub(crate) fn touched(
        crates: &Crates,
        within: &BTreeSet<usize>,
        touches: &[(usize, fixed::Touch)],
    ) -> BTreeSet<fixed::Touched> {
        Walk::new(crates, Follow::Generic).touched(within, touches)
    }

    /// Each of `touches` an inherent method of the type it touches makes
    /// at its impl's parameters, at each instance of the impl `instances`
    /// holds ([`Walk::touched_where_held`]).
    pub(crate) fn touched_where_held(
        crates: &Crates,
        within: &BTreeSet<usize>,
        touches: &[(usize, fixed::Touch)],
        instances: &[fixed::Instanced],
    ) -> BTreeSet<fixed::Touched> {
        Walk::new(crates, Follow::Generic).touched_where_held(within, touches, instances)
    }

    /// Each of `touches` a type's own methods make at its impl's parameters,
    /// at each instance of the type `fixed` touches
    /// ([`Walk::touched_where_built`]).
    pub(crate) fn touched_where_built(
        crates: &Crates,
        within: &BTreeSet<usize>,
        touches: &[(usize, fixed::Touch)],
        fixed: &BTreeSet<fixed::Touched>,
    ) -> BTreeSet<fixed::Touched> {
        Walk::new(crates, Follow::Generic).touched_where_built(within, touches, fixed)
    }

    /// Each `trait` touch of `touches` at a type no item of the crate index
    /// declares ([`fixed::Traited`]).
    pub(crate) fn traited(
        crates: &Crates,
        within: &BTreeSet<usize>,
        touches: &[(usize, fixed::Touch)],
    ) -> BTreeSet<fixed::Traited> {
        Walk::new(crates, Follow::Generic).traited(within, touches)
    }

    /// Each of `called`, a recorded call of a package of `within`, that
    /// the program's adapters hold at each instance of its caller's trait
    /// the start holds ([`fixed::HeldCall`], D1157.2, D1159.1).
    pub(crate) fn held_calls(
        crates: &Crates,
        within: &BTreeSet<usize>,
        called: &[fixed::CalledBy],
    ) -> BTreeSet<fixed::HeldCall> {
        Walk::new(crates, Follow::Generic).held_calls(within, called)
    }

    /// Each type of `within` a borrow of which `touches` coerce to a crate
    /// trait's object ([`fixed::Objected`], D1157.2).
    pub(crate) fn unsized_to_objects(
        crates: &Crates,
        within: &BTreeSet<usize>,
        touches: &[(usize, fixed::Touch)],
    ) -> BTreeSet<fixed::Objected> {
        Walk::new(crates, Follow::Generic).unsized_to_objects(within, touches)
    }

    /// Each field a method of an inherent impl touches whose member a call
    /// of `called` the program's adapters hold is ([`fixed::HeldField`],
    /// D1159.3).
    pub(crate) fn held_fields(
        crates: &Crates,
        within: &BTreeSet<usize>,
        called: &[fixed::CalledBy],
        touches: &[(usize, fixed::Touch)],
    ) -> BTreeSet<fixed::HeldField> {
        Walk::new(crates, Follow::Generic).held_fields(within, called, touches)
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

    /// Each crate item the program of `crates` uses directly whose body
    /// runs from source, with what rule C's tests read in it and in each
    /// body it reaches in turn (D1125.2–3, measured as D1125.8 asks): the
    /// walk's edges, and each method name a body calls to every reached
    /// member of the name.
    pub(crate) fn rule_c(crates: &Crates) -> Vec<(Canonical, Flags)> {
        let mut walk = Walk::new(crates, Follow::Generic);
        walk.seed();
        walk.run();
        walk.rule_c()
    }

    /// Each crate use of the program of `crates` whose body runs from
    /// source, with the members its recorded edges close over
    /// ([`Closures`]).
    #[cfg(test)]
    pub(crate) fn closures(crates: &Crates) -> Vec<(Canonical, Vec<Canonical>)> {
        let mut walk = Walk::new(crates, Follow::Generic);
        walk.seed();
        walk.run();
        let closures = Closures::of(&walk);
        closures
            .uses()
            .into_iter()
            .map(|start| {
                let reached = closures
                    .closure(start)
                    .into_iter()
                    .filter(|node| matches!(node, Node::Member(..) | Node::Provided(..)))
                    .map(|node| walk.node_canonical(node))
                    .collect();
                (walk.node_canonical(start), reached)
            })
            .collect()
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
            touched_inherent: BTreeSet::new(),
            inherent: BTreeMap::new(),
            by_name: BTreeMap::new(),
            waiting: BTreeMap::new(),
            missing: BTreeMap::new(),
            from: None,
            level: Level::Headers,
            edges: BTreeMap::new(),
            wants: BTreeMap::new(),
            calls: BTreeMap::new(),
            joins: BTreeMap::new(),
            flags: BTreeMap::new(),
            imports: BTreeMap::new(),
            cells: None,
            typed: None,
            named: BTreeSet::new(),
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
    /// The packages whose inherent impls reach reads: the touched ones,
    /// and each one a reached type is in.
    touched_inherent: BTreeSet<usize>,
    /// The inherent impls of each type of a touched package.
    inherent: BTreeMap<ItemId, Vec<ImplId>>,
    /// The members of reached types' inherent impls and of reached traits'
    /// provided members, by name: what a method name called for the first
    /// time reaches.
    by_name: BTreeMap<String, Vec<Node>>,
    /// The trait impls of touched packages not reached yet, by each type
    /// or trait one waits for.
    waiting: BTreeMap<ItemId, Vec<ImplId>>,
    /// How many types and traits each waiting trait impl waits for.
    missing: BTreeMap<ImplId, usize>,
    /// The node whose text the walk reads now, which each node its text
    /// names is an edge from (D1129.1), and the level it reads it at.
    from: Option<Node>,
    level: Level,
    /// Each node's edges: what its text, its header or its impl reaches,
    /// at the level its demand reads it.
    edges: BTreeMap<Node, BTreeSet<(Node, Level)>>,
    /// Each associated item a node's text names by its type or trait
    /// (`Type::new`), which reaches the members of the name.
    wants: BTreeMap<Node, BTreeSet<(ItemId, String)>>,
    /// Each method name a node's text calls on a receiver its type isn't
    /// known for: an upper bound, which reaches members by the name.
    calls: BTreeMap<Node, BTreeSet<(String, ByName)>>,
    /// Each trait impl's and-join: the types and traits its header needs,
    /// every one reached, before it is.
    joins: BTreeMap<ImplId, Vec<ItemId>>,
    /// What rule C's tests read in a node's own text (D1125.2).
    flags: BTreeMap<Node, Flags>,
    /// The imports each node's paths pass through (`Row::imports`).
    imports: BTreeMap<Node, BTreeSet<(ModuleId, String)>>,
    /// The crates' cells the walk reads its rows from and keeps them in,
    /// when it keeps them.
    cells: Option<cell::Cells>,
    /// The calls rustc's check recorded in the linked crates' generic
    /// bodies, which fix a generic member at an instance (D1131.2).
    typed: Option<fixed::Typed>,
    /// Each impl member something other than its whole impl reaches: a
    /// text, a record or a seed (D1158.2).
    named: BTreeSet<Node>,
}

/// What one node's text writes, resolved where it is (D1129.1): a row of
/// its crate's cell (`cell`), a function of the crate's key alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Row {
    /// The level the text is read at, which each of its edges is.
    level: Level,
    edges: Vec<Node>,
    wants: Vec<(ItemId, String)>,
    calls: Vec<(String, ByName)>,
    flags: Flags,
    /// Each import another module binds a segment of a path the text
    /// writes by (`Crates::imports_on`), which keeping the node from
    /// source keeps too.
    imports: Vec<(ModuleId, String)>,
}

/// How much of an item a demand edge reads (D1127.1), joined by max: a
/// signature's types at their shapes, a crate body's names at the middle
/// level (shapes and trait impl headers), and the program's at
/// `Selected`.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub(crate) enum Level {
    Shape,
    #[default]
    Headers,
    Selected,
}

/// What a method call by name reaches, an upper bound of what rustc
/// selects (D1129.1).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub(crate) enum ByName {
    /// Each reached type's inherent member of the name and each reached
    /// trait's provided one: the receiver's type isn't known.
    Every,
    /// Each reached trait's provided member of the name alone: the
    /// receiver's type is known and its inherent members of the name are
    /// edges, but a trait method by value may still be selected first.
    Provided,
}

/// What rule C's tests read in one body's text (D1125.2–3), by its tokens:
/// at least what rustc's instance observes there, and maybe more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Flags {
    /// A type parameter's value is made with no value of it to read the
    /// type from: `T::default()`, `T::from(..)`, `T::CONST` (test a).
    pub(crate) valueless: bool,
    /// `TypeId`, `Any` or `Tag::of` is named: an identity observation.
    pub(crate) identity: bool,
    /// A `const { .. }` block, which the prepared walk never instantiates
    /// at a stand-in (D1125.3).
    pub(crate) const_block: bool,
}

impl Flags {
    fn join(self, other: Self) -> Self {
        Self {
            valueless: self.valueless || other.valueless,
            identity: self.identity || other.identity,
            const_block: self.const_block || other.const_block,
        }
    }

    /// What `tokens`, a body's that declares `parameters`, flags.
    fn of(
        tokens: &[(rawr_resolve::project::polyglot::Token<'_>, usize)],
        parameters: &[String],
    ) -> Self {
        use rawr_resolve::project::polyglot::Token;
        let mut flags = Self::default();
        for (at, (token, _)) in tokens.iter().enumerate() {
            let Token::Ident(name, _) = token else {
                continue;
            };
            let next = |offset: usize| tokens.get(at + offset).map(|(token, _)| *token);
            match *name {
                "TypeId" | "type_id" | "Any" => flags.identity = true,
                "Tag"
                    if next(1) == Some(Token::Punct(b':'))
                        && matches!(next(3), Some(Token::Ident("of", _))) =>
                {
                    flags.identity = true;
                }
                "const" if next(1) == Some(Token::Punct(b'{')) => flags.const_block = true,
                _ if parameters.iter().any(|parameter| parameter == name)
                    && next(1) == Some(Token::Punct(b':'))
                    && next(2) == Some(Token::Punct(b':')) =>
                {
                    if let Some(Token::Ident(member, _)) = next(3) {
                        let constant = member.chars().all(|c| c.is_ascii_uppercase() || c == '_');
                        if constant
                            || matches!(
                                member,
                                "default" | "from" | "from_iter" | "from_str" | "sum" | "product"
                            )
                        {
                            flags.valueless = true;
                        }
                    }
                }
                _ => {}
            }
        }
        flags
    }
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

    /// An edge from the node the walk reads now to `node`, at the level
    /// it reads it, and `node` visited.
    fn edge(&mut self, node: Node) {
        if let Some(from) = self.from
            && from != node
        {
            self.edges
                .entry(from)
                .or_default()
                .insert((node, self.level));
        }
        self.visit(node);
    }

    fn visit(&mut self, node: Node) {
        if matches!(node, Node::Member(..)) && !matches!(self.from, Some(Node::Impl(_))) {
            self.named.insert(node);
        }
        if self.reached.insert(node) {
            self.pending.push(node);
        }
    }

    fn run(&mut self) {
        while let Some(node) = self.pending.pop() {
            self.from = Some(node);
            self.level = if self.crates.is_program(Self::package_of(node)) {
                Level::Selected
            } else {
                Level::Headers
            };
            match node {
                Node::Item(item) => self.item(item),
                Node::Impl(impl_) => self.whole_impl(impl_),
                Node::Header(impl_) => self.header(impl_),
                Node::Member(impl_, member) => self.member(impl_, member),
                Node::Provided(trait_item, member) => self.provided(trait_item, member),
            }
        }
        self.from = None;
    }

    fn item(&mut self, id: ItemId) {
        let reads = self.reads(id.module.package);
        let package = self.crates.package(id.module.package);
        let module = &package.modules[id.module.module];
        let item = &module.items[id.item];
        if reads {
            self.touch(id.module.package);
        } else if item.kind.is_type() {
            // A type of a crate the walk doesn't read still has the
            // inherent members a body calls natively, as a from-source
            // body's `note.value()` of `parts`' `Noted`: P binds them
            // (D1130.1), its signature alone (`member`).
            self.touch_inherent(id.module.package);
        }
        let program = self.crates.is_program(id.module.package);
        if item.kind.is_type() {
            self.types.insert(id);
            self.reach_type(id);
        }
        if item.kind == Kind::Trait {
            self.traits.insert(id);
            for (index, member) in item.members.iter().enumerate() {
                if !member.provided {
                    continue;
                }
                self.by_name
                    .entry(member.name.clone())
                    .or_default()
                    .push(Node::Provided(id, index));
                if self.called.contains(&member.name)
                    || self.wanted.contains(&(id, member.name.clone()))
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
            if signature_only && item.kind == Kind::Fn {
                self.level = self.level.min(Level::Shape);
            }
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
        let inherent = self.touched_inherent.insert(index);
        for header in headers.iter() {
            let impl_ = &package.modules[header.id.module.module].impls[header.id.impl_];
            match (impl_.trait_path.is_some(), header.self_type) {
                (false, Some(self_type)) if inherent => self.inherent_impl(self_type, header.id),
                (false, _) => {}
                (true, _) => self.wait(header),
            }
        }
    }

    /// Reads the inherent impls of the package at `index`, whose bodies
    /// and trait impls the walk doesn't read, once a type of it is
    /// reached.
    fn touch_inherent(&mut self, index: usize) {
        if !self.touched_inherent.insert(index) {
            return;
        }
        let headers = self.crates.headers(index);
        let package = self.crates.package(index);
        for header in headers.iter() {
            let impl_ = &package.modules[header.id.module.module].impls[header.id.impl_];
            if let (false, Some(self_type)) = (impl_.trait_path.is_some(), header.self_type) {
                self.inherent_impl(self_type, header.id);
            }
        }
    }

    /// The inherent impl `impl_` of `self_type`, whose members calls and
    /// paths name once the type is reached.
    fn inherent_impl(&mut self, self_type: ItemId, impl_: ImplId) {
        self.inherent.entry(self_type).or_default().push(impl_);
        if self.types.contains(&self_type) {
            self.name_inherent(impl_);
            self.reach_inherent(self_type, impl_);
        }
    }

    /// A type just reached: the inherent members calls and paths name,
    /// and the trait impls it was the last type of.
    fn reach_type(&mut self, id: ItemId) {
        for impl_ in self.inherent.get(&id).cloned().unwrap_or_default() {
            self.name_inherent(impl_);
            self.reach_inherent(id, impl_);
        }
        self.unblock(id);
    }

    /// The members of `impl_`, an inherent impl of the reached `type_`,
    /// that a call or a path names.
    /// Index the members of `impl_`, an inherent impl of a type just
    /// reached, by name.
    fn name_inherent(&mut self, impl_: ImplId) {
        let package = self.crates.package(impl_.module.package);
        let members = &package.modules[impl_.module.module].impls[impl_.impl_].members;
        for (index, member) in members.iter().enumerate() {
            self.by_name
                .entry(member.name.clone())
                .or_default()
                .push(Node::Member(impl_, index));
        }
    }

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
        self.joins.insert(header.id, needed.clone());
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
        self.edge(Node::Header(impl_));
        let package = self.crates.package(impl_.module.package);
        let block = &package.modules[impl_.module.module].impls[impl_.impl_];
        for index in 0..block.members.len() {
            self.edge(Node::Member(impl_, index));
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
                    self.edge(Node::Provided(trait_item, index));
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
        self.edge(Node::Header(impl_));
        if !self.reads(impl_.module.package) {
            return;
        }
        let package = self.crates.package(impl_.module.package);
        let module = &package.modules[impl_.module.module];
        let block = &module.impls[impl_.impl_];
        let member = &block.members[index];
        // A native member's signature alone, as a concrete function's.
        let whole =
            self.follow == Follow::Generic && (member.generic || self.impl_from_source(impl_));
        let bytes = if whole {
            member.bytes.clone()
        } else {
            self.level = self.level.min(Level::Shape);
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
    /// `module`, in an impl for `self_type` when there is one: the row its
    /// crate's cell keeps for the node, else the row read now.
    fn walk(
        &mut self,
        module: ModuleId,
        file: &std::path::Path,
        bytes: Range<usize>,
        parameters: &[String],
        self_type: Option<ItemId>,
    ) {
        let Some(from) = self.from else {
            return;
        };
        let kept = self
            .cells
            .as_mut()
            .and_then(|cells| cells.row(self.crates, from));
        let row = match kept {
            Some(row) => row,
            None => {
                let Some(row) = self.read(module, file, bytes, parameters, self_type) else {
                    return;
                };
                if let Some(cells) = self.cells.as_mut() {
                    cells.keep(self.crates, from, &row);
                }
                row
            }
        };
        self.apply(from, &row);
    }

    /// What `row`, the node `from`'s, reaches.
    fn apply(&mut self, from: Node, row: &Row) {
        let known = self.flags.entry(from).or_default();
        *known = known.join(row.flags);
        if !row.imports.is_empty() {
            self.imports
                .entry(from)
                .or_default()
                .extend(row.imports.iter().cloned());
        }
        self.level = row.level;
        for &node in &row.edges {
            self.edge(node);
        }
        for (item, member) in &row.wants {
            self.want(*item, member);
        }
        for (name, by_name) in &row.calls {
            self.call(name, *by_name);
        }
    }

    /// The row of what the bytes `bytes` of `file` write, read in the
    /// scope of `module` at the walk's level, in an impl for `self_type`
    /// when there is one.
    fn read(
        &self,
        module: ModuleId,
        file: &std::path::Path,
        bytes: Range<usize>,
        parameters: &[String],
        self_type: Option<ItemId>,
    ) -> Option<Row> {
        let text = self.crates.text(module.package, file)?;
        let written = text.get(bytes)?;
        let tokens = rawr_resolve::project::polyglot::placed(written);
        let mut row = Row {
            level: self.level,
            flags: Flags::of(&tokens, parameters),
            ..Row::default()
        };
        let written = Written::of(written, &tokens, parameters);
        for path in &written.paths {
            if path.segments.first().is_some_and(|first| first == "Self") {
                match (self_type, path.segments.get(1)) {
                    (Some(self_type), Some(member)) => row.wants.push((self_type, member.clone())),
                    (None, Some(member)) => row.calls.push((member.clone(), ByName::Every)),
                    _ => {}
                }
                continue;
            }
            let namespaces: &[Namespace] = match path.used {
                Use::Macro => &[Namespace::Macro],
                Use::Call => &[Namespace::Value, Namespace::Type],
                Use::Other => &[Namespace::Type, Namespace::Value],
            };
            row.imports
                .extend(self.crates.imports_on(module, &path.segments));
            for namespace in namespaces {
                match self.crates.resolve(module, &path.segments, *namespace) {
                    Some(Resolved::Item(item)) => row.edges.push(Node::Item(item)),
                    Some(Resolved::Member(item, member)) => {
                        row.edges.push(Node::Item(item));
                        row.wants.push((item, member));
                    }
                    Some(Resolved::Module(_)) | None => {}
                }
            }
        }
        for method in &written.methods {
            let typed = method
                .receiver
                .as_ref()
                .and_then(|receiver| self.receiver_type(module, receiver, parameters, self_type))
                .map(|type_| self.inherent_named(type_, &method.name))
                .filter(|members| !members.is_empty());
            match typed {
                Some(members) => {
                    row.edges.extend(
                        members
                            .into_iter()
                            .map(|(impl_, index)| Node::Member(impl_, index)),
                    );
                    row.calls.push((method.name.clone(), ByName::Provided));
                }
                None => row.calls.push((method.name.clone(), ByName::Every)),
            }
        }
        for (trait_path, member) in &written.qualified {
            row.imports
                .extend(self.crates.imports_on(module, trait_path));
            if let Some(Resolved::Item(item)) =
                self.crates.resolve(module, trait_path, Namespace::Type)
            {
                row.edges.push(Node::Item(item));
                row.wants.push((item, member.clone()));
            }
        }
        Some(row)
    }

    /// The type `receiver` is a value of, read in `module` in a body that
    /// declares `parameters`, in an impl for `self_type` when there is
    /// one: a struct, enum or union of the graph, never a parameter.
    fn receiver_type(
        &self,
        module: ModuleId,
        receiver: &Receiver,
        parameters: &[String],
        self_type: Option<ItemId>,
    ) -> Option<ItemId> {
        match receiver {
            Receiver::SelfValue => self_type,
            Receiver::Typed(path) => self.named_type(module, path, parameters, self_type),
            Receiver::Returned(path) => {
                if let [first, member] = &path[..]
                    && first == "Self"
                {
                    return self.returned_by_member(self_type?, member);
                }
                if parameters.contains(path.first()?) {
                    return None;
                }
                match self.crates.resolve(module, path, Namespace::Value)? {
                    Resolved::Item(item) => {
                        let package = self.crates.package(item.module.package);
                        let module = &package.modules[item.module.module];
                        let declared = &module.items[item.item];
                        match declared.kind {
                            Kind::Fn => self.returned(
                                item.module,
                                &module.file,
                                declared.bytes.start..declared.signature,
                                &declared.parameters,
                                None,
                            ),
                            Kind::Struct if declared.valued => Some(item),
                            _ => None,
                        }
                    }
                    Resolved::Member(type_, member) => self.returned_by_member(type_, &member),
                    Resolved::Module(_) => None,
                }
            }
            Receiver::Method(inner, name) => {
                let type_ = self.receiver_type(module, inner, parameters, self_type)?;
                self.returned_by_member(type_, name)
            }
        }
    }

    /// The struct, enum or union `path` names in `module`, where `Self`
    /// is `self_type` and a parameter names none.
    fn named_type(
        &self,
        module: ModuleId,
        path: &[String],
        parameters: &[String],
        self_type: Option<ItemId>,
    ) -> Option<ItemId> {
        if path == ["Self"] {
            return self_type;
        }
        if parameters.contains(path.first()?) {
            return None;
        }
        match self.crates.resolve(module, path, Namespace::Type)? {
            Resolved::Item(item)
                if matches!(
                    self.crates.item_kind(item),
                    Kind::Struct | Kind::Enum | Kind::Union
                ) =>
            {
                Some(item)
            }
            _ => None,
        }
    }

    /// The type each inherent member `name` of `type_` returns, when they
    /// all agree on one.
    fn returned_by_member(&self, type_: ItemId, name: &str) -> Option<ItemId> {
        let members = self.inherent_named(type_, name);
        let mut found = None;
        for (impl_, index) in members {
            let package = self.crates.package(impl_.module.package);
            let module = &package.modules[impl_.module.module];
            let block = &module.impls[impl_.impl_];
            let member = &block.members[index];
            let mut parameters = block.parameters.clone();
            parameters.extend(member.parameters.iter().cloned());
            let returned = self.returned(
                impl_.module,
                &module.file,
                member.bytes.start..member.signature,
                &parameters,
                Some(type_),
            )?;
            if found.is_some_and(|known| known != returned) {
                return None;
            }
            found = Some(returned);
        }
        found
    }

    /// The type the function whose signature is `bytes` of `file`
    /// returns, read in `module`.
    fn returned(
        &self,
        module: ModuleId,
        file: &std::path::Path,
        bytes: Range<usize>,
        parameters: &[String],
        self_type: Option<ItemId>,
    ) -> Option<ItemId> {
        let text = self.crates.text(module.package, file)?;
        let signature = text.get(bytes)?;
        let path = super::written::returned(signature)?;
        self.named_type(module, &path, parameters, self_type)
    }

    /// Each inherent member `name` of `type_`, by its impl and its index:
    /// an inherent impl is in its type's own crate.
    fn inherent_named(&self, type_: ItemId, name: &str) -> Vec<(ImplId, usize)> {
        let package = self.crates.package(type_.module.package);
        let mut found = Vec::new();
        for header in self.crates.headers(type_.module.package).iter() {
            let block = &package.modules[header.id.module.module].impls[header.id.impl_];
            if block.trait_path.is_some() || header.self_type != Some(type_) {
                continue;
            }
            for (index, member) in block.members.iter().enumerate() {
                if member.name == name {
                    found.push((header.id, index));
                }
            }
        }
        found
    }

    /// A path names the associated item `member` of the type or trait `item`.
    fn want(&mut self, item: ItemId, member: &str) {
        if let Some(from) = self.from {
            self.wants
                .entry(from)
                .or_default()
                .insert((item, member.to_owned()));
        }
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
    /// The prepared set stays an upper bound (D1130.1): reach goes by the
    /// name whatever `by_name` says, which only the recorded edge keeps.
    fn call(&mut self, name: &str, by_name: ByName) {
        if let Some(from) = self.from {
            self.calls
                .entry(from)
                .or_default()
                .insert((name.to_owned(), by_name));
        }
        if !self.called.insert(name.to_owned()) {
            return;
        }
        // Only the members named `name` are new: each other member of a
        // reached type or trait was visited when its own name was.
        for node in self.by_name.get(name).cloned().unwrap_or_default() {
            self.visit(node);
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

    /// The package `node` is of.
    fn package_of(node: Node) -> usize {
        match node {
            Node::Item(item) | Node::Provided(item, _) => item.module.package,
            Node::Impl(impl_) | Node::Header(impl_) | Node::Member(impl_, _) => {
                impl_.module.package
            }
        }
    }

    /// Whether `node`'s body runs from source.
    fn runs_from_source(&self, node: Node) -> bool {
        match node {
            Node::Item(item) => self.crates.item_from_source(item),
            Node::Provided(..) => true,
            Node::Impl(impl_) | Node::Header(impl_) => self.impl_from_source(impl_),
            Node::Member(impl_, index) => {
                self.impl_from_source(impl_)
                    || self.crates.package(impl_.module.package).modules[impl_.module.module].impls
                        [impl_.impl_]
                        .members[index]
                        .generic
            }
        }
    }

    /// The name of the member `node` is, when it is one.
    fn member_name(&self, node: Node) -> Option<String> {
        match node {
            Node::Member(impl_, index) => Some(
                self.crates.package(impl_.module.package).modules[impl_.module.module].impls
                    [impl_.impl_]
                    .members[index]
                    .name
                    .clone(),
            ),
            Node::Provided(item, index) => Some(
                self.crates.package(item.module.package).modules[item.module.module].items
                    [item.item]
                    .members[index]
                    .name
                    .clone(),
            ),
            _ => None,
        }
    }

    /// Each from-source crate node a program node's edge reaches, with
    /// the flags of its closure ([`Reach::rule_c`]).
    fn rule_c(&self) -> Vec<(Canonical, Flags)> {
        let closures = Closures::of(self);
        let mut found = Vec::new();
        for start in closures.uses() {
            let flags = closures
                .closure(start)
                .iter()
                .filter_map(|node| self.flags.get(node))
                .fold(Flags::default(), |flags, own| flags.join(*own));
            found.push((self.node_canonical(start), flags));
        }
        found
    }

    /// The canonical identity of `node`, a member's by its impl or trait.
    fn node_canonical(&self, node: Node) -> Canonical {
        match node {
            Node::Item(item) => self.crates.canonical(item),
            Node::Member(impl_, _) | Node::Impl(impl_) | Node::Header(impl_) => {
                let name = self.member_name(node).unwrap_or_else(|| "impl".to_owned());
                self.crates.member_canonical(impl_, &name)
            }
            Node::Provided(item, _) => {
                let mut canonical = self.crates.canonical(item);
                canonical.name = format!(
                    "{}::{}",
                    canonical.name,
                    self.member_name(node).unwrap_or_default()
                );
                canonical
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
                        self_type: None,
                        joined: false,
                        pathed_trait: false,
                        receiver: false,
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
                        self_type: self.self_type(impl_),
                        joined: !self.named.contains(node),
                        pathed_trait: module.impls[impl_.impl_]
                            .trait_path
                            .as_deref()
                            .is_some_and(|path| path.len() > 1),
                        receiver: member.receiver,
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
                        self_type: None,
                        joined: false,
                        pathed_trait: false,
                        receiver: item.members[index].receiver,
                    });
                }
                Node::Impl(_) | Node::Header(_) => {}
            }
        }
        Reach {
            items,
            included: BTreeMap::new(),
            instances: Vec::new(),
            fixed_types: Vec::new(),
            functions: Vec::new(),
            #[cfg(test)]
            shapes: Vec::new(),
        }
    }

    /// Each from-source crate node reached, with what a check includes
    /// with it ([`Included`]).
    fn included(&self) -> BTreeMap<Canonical, Included> {
        let closures = Closures::of(self);
        // A type's program module keeps its impls with it, so each impl
        // node reached is a typed edge of its type's.
        let mut impls = BTreeMap::<ItemId, Vec<Node>>::new();
        for &node in &self.reached {
            if let Node::Impl(impl_) | Node::Member(impl_, _) = node
                && let Some(owner) = self.self_type(impl_)
            {
                impls.entry(owner).or_default().push(node);
            }
        }
        let mut included = BTreeMap::<Canonical, Included>::new();
        for &node in &self.reached {
            if !closures.followed(node) {
                continue;
            }
            let entry = included.entry(self.node_canonical(node)).or_default();
            entry.names.extend(self.included_names(node));
            entry.private |= !self.nameable(node);
            entry.alias |= matches!(node, Node::Item(item)
                if self.crates.package(item.module.package).modules[item.module.module].items
                    [item.item]
                    .kind
                    == Kind::Type);
            entry.follows.extend(
                closures
                    .typed(node)
                    .into_iter()
                    .filter(|next| closures.followed(*next))
                    .map(|next| self.node_canonical(next)),
            );
            if let Node::Item(item) = node {
                entry.parts.extend(
                    impls
                        .get(&item)
                        .into_iter()
                        .flatten()
                        .filter(|next| closures.followed(**next))
                        .map(|next| self.node_canonical(*next)),
                );
            }
        }
        included
    }

    /// Whether other crates name `node`, so its use has a native form
    /// where its arguments do (D1137.1): an item written `pub`, a member
    /// written `pub` of an impl whose type is, a trait's provided member
    /// of a `pub` trait, and a trait impl, which is selected wherever its
    /// trait and type are named.
    fn nameable(&self, node: Node) -> bool {
        let public = |item: ItemId| {
            self.crates.package(item.module.package).modules[item.module.module].items[item.item]
                .visibility
                == Visibility::Public
        };
        match node {
            Node::Item(item) | Node::Provided(item, _) => public(item),
            Node::Impl(_) | Node::Header(_) => true,
            Node::Member(impl_, index) => {
                let block = &self.crates.package(impl_.module.package).modules[impl_.module.module]
                    .impls[impl_.impl_];
                block.trait_path.is_some()
                    || block.members[index].public && self.self_type(impl_).is_none_or(public)
            }
        }
    }

    /// The names `node`'s module's program module keeps it by: an item by
    /// its name; an impl and its members by their type's, in the impl's
    /// module and the type's; a concrete impl's generic method by its own
    /// name too; and a trait's provided member by its name and the
    /// trait's.
    fn included_names(&self, node: Node) -> Vec<Named> {
        let named = |module: ModuleId, name: &str| {
            (
                module.package,
                self.crates.package(module.package).modules[module.module]
                    .path
                    .clone(),
                name.to_owned(),
            )
        };
        let imports = self
            .imports
            .get(&node)
            .into_iter()
            .flatten()
            .map(|(module, name)| named(*module, name));
        let mut names = self.own_names(node, &named);
        names.extend(imports);
        names
    }

    /// The names `node` itself is kept by (`included_names`).
    fn own_names(&self, node: Node, named: &dyn Fn(ModuleId, &str) -> Named) -> Vec<Named> {
        match node {
            Node::Item(item) => {
                let package = self.crates.package(item.module.package);
                vec![named(
                    item.module,
                    &package.modules[item.module.module].items[item.item].name,
                )]
            }
            Node::Impl(impl_) | Node::Header(impl_) | Node::Member(impl_, _) => {
                let mut names = Vec::new();
                if let Some(owner) = self.self_type(impl_) {
                    let name = self.crates.canonical(owner).name;
                    names.push(named(impl_.module, &name));
                    names.push(named(owner.module, &name));
                }
                if let Node::Member(..) = node
                    && let Some(member) = self.member_name(node)
                {
                    names.push(named(impl_.module, &member));
                }
                names
            }
            Node::Provided(item, _) => {
                let mut names = vec![named(item.module, &self.crates.canonical(item).name)];
                if let Some(member) = self.member_name(node) {
                    names.push(named(item.module, &member));
                }
                names
            }
        }
    }
}

/// The closures of a walk's recorded edges (D1129.1): from a node, over
/// its edges, the members its wants name, its calls by name as an upper
/// bound, and each trait impl whose join it completes, with the program's
/// own types and traits given.
struct Closures<'w, 'c> {
    walk: &'w Walk<'c>,
    /// Each reached member, by its name.
    named: BTreeMap<String, Vec<Node>>,
    /// The program's own types and traits, which every instance has.
    given: BTreeSet<ItemId>,
}

impl<'w, 'c> Closures<'w, 'c> {
    fn of(walk: &'w Walk<'c>) -> Self {
        let mut named = BTreeMap::<String, Vec<Node>>::new();
        let mut given = BTreeSet::new();
        for &node in &walk.reached {
            if let Some(name) = walk.member_name(node) {
                named.entry(name).or_default().push(node);
            }
            if let Node::Item(item) = node
                && walk.crates.is_program(item.module.package)
            {
                given.insert(item);
            }
        }
        Self { walk, named, given }
    }

    /// Each from-source crate node a program node's text reaches: by an
    /// edge, a want, or a call by name, an upper bound.
    fn uses(&self) -> BTreeSet<Node> {
        let walk = self.walk;
        walk.reached
            .iter()
            .filter(|node| walk.crates.is_program(Walk::package_of(**node)))
            .flat_map(|node| self.step(*node))
            .filter(|node| self.followed(*node))
            .collect()
    }

    /// Whether a closure goes on through `node`: a crate node whose body
    /// runs from source.
    fn followed(&self, node: Node) -> bool {
        !self.walk.crates.is_program(Walk::package_of(node)) && self.walk.runs_from_source(node)
    }

    /// What `start` reaches: each from-source node, and each item named
    /// on the way, which a trait impl's join may wait for.
    fn closure(&self, start: Node) -> BTreeSet<Node> {
        let walk = self.walk;
        let mut seen = BTreeSet::from([start]);
        let mut pending = vec![start];
        // Each trait impl's join that the closure hasn't completed.
        let mut joins = walk
            .joins
            .iter()
            .map(|(impl_, needed)| {
                let missing = needed
                    .iter()
                    .filter(|item| !self.given.contains(item))
                    .copied()
                    .collect::<BTreeSet<_>>();
                (*impl_, missing)
            })
            .collect::<BTreeMap<_, _>>();
        while let Some(node) = pending.pop() {
            let mut next = self.step(node);
            if let Node::Item(item) = node {
                for (impl_, missing) in &mut joins {
                    if missing.remove(&item) && missing.is_empty() {
                        next.push(Node::Impl(*impl_));
                    }
                }
            }
            for next in next {
                let item = matches!(next, Node::Item(_));
                if (item || self.followed(next)) && seen.insert(next) {
                    pending.push(next);
                }
            }
        }
        seen
    }

    /// What `node`'s own text reaches: its edges, the members its wants
    /// name and the members its calls name by name.
    fn step(&self, node: Node) -> Vec<Node> {
        let walk = self.walk;
        let mut next = self.typed(node);
        for (name, by_name) in walk.calls.get(&node).into_iter().flatten() {
            let members = self.named.get(name).into_iter().flatten();
            next.extend(members.filter(|member| {
                *by_name == ByName::Every || matches!(member, Node::Provided(..))
            }));
        }
        next
    }

    /// What `node`'s own text reaches by its typed edges alone: its edges
    /// and the members its wants name, never its calls by name (D1130.1).
    fn typed(&self, node: Node) -> Vec<Node> {
        let walk = self.walk;
        let mut next = walk
            .edges
            .get(&node)
            .into_iter()
            .flatten()
            .map(|(node, _)| *node)
            .collect::<Vec<_>>();
        for (item, member) in walk.wants.get(&node).into_iter().flatten() {
            next.extend(
                walk.inherent_named(*item, member)
                    .into_iter()
                    .map(|(impl_, index)| Node::Member(impl_, index)),
            );
            next.extend(self.provided(*item, member));
        }
        next
    }

    /// The provided member `name` of `item` when it is a trait.
    fn provided(&self, item: ItemId, name: &str) -> Vec<Node> {
        let package = self.walk.crates.package(item.module.package);
        let declared = &package.modules[item.module.module].items[item.item];
        if declared.kind != Kind::Trait {
            return Vec::new();
        }
        declared
            .members
            .iter()
            .enumerate()
            .filter(|(_, member)| member.provided && member.name == name)
            .map(|(index, _)| Node::Provided(item, index))
            .collect()
    }
}

pub(crate) mod cell;
pub(crate) mod fixed;
mod shape;
#[cfg(test)]
mod tests;
