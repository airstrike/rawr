//! Aggregate semantic resolution for a validated static package graph.

mod declared;
mod kept;
pub(crate) mod pieced;
mod rebase;
mod scope;
mod tables;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) use kept::Resolutions;
use tables::Tables;

use rawr_resolve::signature_path::{
    collect_item_type_paths, each_signature_path, write_renamed_modules, Place,
};

use crate::{graph, source, Graph};
use rawr_resolve::{
    item, type_ref, Error, LocatedError, Namespace, Private, Program, Script, Unresolved,
};
use rawr_runtime::resolved;
use rawr_runtime::{host, parse, program, type_def, ImmutableString, Span};

type UnitBindings = (
    Vec<Option<item::Use>>,
    BTreeMap<ImmutableString, resolved::Target>,
    BTreeMap<ImmutableString, (source::Id, Span)>,
);

/// A name a `use` binds, and the path it names.
type UsePath = (rawr_runtime::item::Name, Box<[ImmutableString]>);

/// The type each pattern names through a module, by where its path is.
type PatternOwners = BTreeMap<(program::source::Id, Span), type_def::Identity>;

/// The items each block of a unit declares, by name, with the spans of
/// their names: no path names them, and only their block sees them
/// (`rawr_resolve::block`).
type BlockItems = BTreeMap<Span, BTreeMap<ImmutableString, (Span, Target)>>;

/// The modules each block of a unit declares, by block, each name with
/// where it is declared and its module's segment
/// (`rawr_resolve::block::module_segment`).
type BlockModules = BTreeMap<Span, BTreeMap<ImmutableString, (Span, ImmutableString)>>;

/// The qualified paths of items' headers one pass resolves: those that
/// start at a module's own names, which the module's names hold, or those
/// through a block's module (`Resolver::in_blocks`), which that block's
/// names hold.
#[derive(Clone, Copy, PartialEq)]
enum HeaderPaths {
    Module,
    Block,
}

/// Each name of Rust's namespaces a scope binds, with where, and whether an
/// import bound it: two imports are rustc's E0252.
type Bound =
    BTreeMap<(ImmutableString, item::Namespace), (source::Id, Span, Option<rawr_resolve::Import>)>;

#[derive(Debug)]
pub(crate) struct Failure {
    pub(crate) primary: source::Id,
    pub(crate) secondary: Option<source::Id>,
    pub(crate) error: Error,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
struct Address {
    package: ImmutableString,
    modules: Box<[ImmutableString]>,
    name: ImmutableString,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
struct Declaration {
    source: source::Id,
    span: Span,
    reach: rawr_resolve::Reach,
    target: Target,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
enum Target {
    Module,
    /// A crate trait at its address, known by its name, or by its path
    /// when another module's trait or a std trait has that name
    /// ([`Resolver::trait_names`]). A signature names it through its
    /// module's scope ([`Resolver::write_trait_names`]).
    Trait(Address),
    HostModuleItem {
        definitions: Box<[host::item::Definition]>,
        owner: Option<host::facade::Dependency>,
    },
    Type(resolved::Target),
    Item(rawr_runtime::item::Key),
    HostItem {
        definitions: Box<[host::item::Definition]>,
        owner: Option<host::facade::Dependency>,
    },
}

impl Target {
    /// The namespace an import of the target binds its name in: a crate's
    /// macro binds in the macro namespace, as `pub use crate::m as column;`
    /// does, so a glob's `column` macro beside it is shadowed.
    fn namespace(&self) -> item::Namespace {
        match self {
            Self::Module | Self::Trait(_) | Self::Type(_) => item::Namespace::Type,
            Self::HostItem { definitions, .. }
                if !definitions.is_empty()
                    && definitions
                        .iter()
                        .all(|definition| definition.kind().is_macro()) =>
            {
                item::Namespace::Macro
            }
            Self::Item(_) | Self::HostItem { .. } => item::Namespace::Value,
            Self::HostModuleItem { .. } => item::Namespace::Both,
        }
    }
}

#[derive(Clone, Default)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
struct ResolvedQualifiedCalls {
    functions: BTreeMap<(program::source::Id, Span), rawr_runtime::item::Key>,
    owners: BTreeMap<(program::source::Id, Span), type_def::Identity>,
    aliases: BTreeMap<(program::source::Id, Span), resolved::Alias>,
    rust: BTreeMap<(program::source::Id, Span), Box<[ImmutableString]>>,
    traits: BTreeMap<(program::source::Id, Span), ImmutableString>,
}

struct QualifiedCall {
    path: Box<[ImmutableString]>,
    path_span: Span,
    owner_span: Span,
    /// The last segment, the item the path names in its owner.
    name_span: Span,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
struct Export {
    source: source::Id,
    context: Context,
    path: Box<[ImmutableString]>,
    span: Span,
    /// Where the binding is written, its path and its `as` name: what
    /// rustc shows of an import.
    written: Span,
    /// Where the binding is visible, as its `use`'s `pub` marker says.
    reach: rawr_resolve::Reach,
    /// Whether a glob binds it, as `pub use inner::*;` binds each of
    /// `inner`'s names.
    glob: bool,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
struct Context {
    source: source::Id,
    package: graph::Id,
    namespace: Namespace,
}

struct Unit {
    context: Context,
    parsed: parse::Unit,
    slots: Vec<Option<Slot>>,
    blocks: BlockItems,
}

#[derive(Clone)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
struct Slot {
    id: rawr_runtime::item::Id,
    key: Option<rawr_runtime::item::Key>,
}

/// The function `parsed` at `slot`, when it binds a crate-source module's
/// concrete item (`crate_source::bound`).
#[cfg(feature = "rust-import")]
fn binding_of<'a>(
    slot: &Slot,
    parsed: &'a rawr_runtime::item::Parsed,
) -> Option<&'a rawr_runtime::item::Function> {
    let key = slot.key.as_ref()?;
    match parsed {
        rawr_runtime::item::Parsed::Function(function)
            if rawr_runtime::naming::is_binding(key.modules(), key.name()) =>
        {
            Some(function)
        }
        _ => None,
    }
}

/// Whether `item`, of the unit `context`, is a function that binds a
/// crate-source module's concrete item (`crate_source::bound`).
fn binds(context: &Context, item: &rawr_runtime::item::Parsed) -> bool {
    #[cfg(feature = "rust-import")]
    if let rawr_runtime::item::Parsed::Function(function) = item {
        return rawr_runtime::naming::is_binding(context.namespace.modules(), &function.name.text);
    }
    let _ = (context, item);
    false
}

/// `binding` with no receiver, parameters or output: a binding that takes
/// and gives nothing, whose body no longer lowers, so it binds nothing.
#[cfg(feature = "rust-import")]
fn unbound(binding: &rawr_runtime::item::Function) -> rawr_runtime::item::Parsed {
    rawr_runtime::item::Parsed::Function(rawr_runtime::item::Function {
        receiver: None,
        receiver_lifetime: None,
        parameters: Box::default(),
        output: None,
        ..binding.clone()
    })
}

struct Resolver<'a> {
    #[cfg(feature = "rust-import")]
    native: Option<std::sync::Arc<rawr_resolve::native::Capture>>,
    host: &'a host::Registry,
    package: ImmutableString,
    evidence: Box<[rawr_runtime::diagnostic::Source]>,
    /// The edition each source's package is written in, by the source's
    /// index.
    editions: Box<[rawr_runtime::edition::Edition]>,
    units: Vec<Unit>,
    entry_source: source::Id,
    /// The entry package, whose program modules hold crate modules'
    /// items.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    entry_package: graph::Id,
    /// A host's one in-memory file, which has no extern prelude to bound
    /// its paths ([`Graph::hosted`]).
    hosted: bool,
    /// The names the crate's modules bind, and its packages.
    tables: Tables,
    /// What the compiler keeps of its resolutions, when it keeps them
    /// (#1876).
    kept: Option<&'a RefCell<Resolutions>>,
    type_declarations: Vec<type_def::Declaration>,
    /// The modules the blocks of each unit that has one declare: a
    /// block's module is named in its block only.
    block_modules: BTreeMap<source::Id, BlockModules>,
    /// The expansions each source lays out past its file's lines, whose
    /// paths are read in the blocks around their calls (`macros::sites`).
    expansions: BTreeMap<source::Id, Box<[rawr_runtime::diagnostic::source::Expansion]>>,
    /// The ids `type_declarations` hold (`type_def::Id::keyed`).
    type_ids: BTreeSet<type_def::Id>,
    /// Each crate trait whose name another module's trait or a std trait
    /// has too, by its address, with the path it is known by, as rustc
    /// names it then: `home::IntoView` beside `panel::IntoView`, and
    /// `m::Display` beside std's. A trait whose name is the crate's only
    /// one is known by its name, and a block's trait by its path through
    /// the items around it (`first::Shape`).
    trait_names: BTreeMap<Address, ImmutableString>,
    /// Each name a signature may write a crate trait by: every crate
    /// trait's own name, and each name a `use` binds with `as`
    /// ([`Resolver::write_trait_names`]).
    trait_spellings: BTreeSet<ImmutableString>,
    /// Each crate derive whose expansion the graph loaded (#593).
    expanded: rawr_resolve::derive::Expanded,
    /// The marked types of a native root that rawr's copy of the crate
    /// mirrors, by their package and path, each with its Rust path from
    /// the crate's name (`Graph::island_mirrors`, #1249).
    #[cfg(feature = "rust-import")]
    mirrors: BTreeMap<Box<[ImmutableString]>, Box<[ImmutableString]>>,
    /// Whether the crate root is native Rust (`Graph::native_root`).
    #[cfg(feature = "rust-import")]
    native_root: bool,
    /// The roots of the facades of the program's own crate and its
    /// binary's (`Program::own`).
    #[cfg(feature = "rust-import")]
    own: Box<[ImmutableString]>,
    /// The instances native code calls marked generic functions at
    /// (`Graph::native_instances`, D869).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    natives: Vec<rawr_import_model::record::Instance>,
    /// The crates' index, which an import no facade holds an item at
    /// asks whether it names a crate's generic function (D1186.2).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    index: Option<crate::crate_source::interpreted::Index>,
    /// The unit failures the pass goes on past, and where it keeps them
    /// ([`resolve_tolerating`]).
    tolerated: Option<Tolerated<'a>>,
    /// Where a pass that went past a unit's failure leaves the program
    /// of what resolved, which a check lowers only for its misses
    /// (D1189.1).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    gathering: Option<&'a RefCell<Option<rawr_resolve::partial::Partial>>>,
    /// What declaring the unit being declared did, which a compile that
    /// keeps its resolutions keeps.
    recording: declared::Recording,
    /// Each crate module's `use`s as its last piece bound them.
    pieced: RefCell<BTreeMap<Box<[ImmutableString]>, pieced::Shared>>,
    /// The last piece resolved, which the program may yet refuse
    /// ([`Resolver::piece`]).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    unadmitted: Option<Unadmitted>,
}

/// A piece the resolver resolved as the program's next source, with what
/// the resolver held before it declared the piece's unit. The program
/// admitted the piece once its sources reach past `source`; a piece asked
/// as the same source again means it refused it, and what it declared is
/// rolled back first (D1178).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
struct Unadmitted {
    source: source::Id,
    before: Before,
}

/// What a piece's declaring changes of the resolver, as it was before
/// (D1178): its tables, and the type ids it took.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
struct Before {
    tables: tables::Before,
    type_ids: BTreeSet<type_def::Id>,
}

/// Which unit failures a pass goes on past, and where it keeps them.
type Tolerated<'a> = (
    &'a dyn Fn(source::Id, &Error, Passing) -> bool,
    &'a RefCell<Vec<Failure>>,
);

/// What a pass that goes on past a failure ([`resolve_tolerating`]) leaves
/// out of its unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Passing {
    /// The unit's types or items: what reads them fails with it.
    Unit,
    /// One path the unit names, as a re-export or a qualified call: the
    /// unit's types and items stay.
    Path,
}

impl Resolver<'_> {
    /// The program's own types and traits named `name`, where it is
    /// `wanted` as a type, that another module of the package declares and
    /// opens to `context`, each by its path from the crate's root. Its
    /// values are the lowering's (`lower_nominal::names`).
    fn own_candidates(
        &self,
        context: &Context,
        name: &str,
        wanted: rawr_resolve::imports::Wanted,
    ) -> Vec<rawr_resolve::Candidate> {
        use rawr_resolve::imports::Wanted;
        if !matches!(wanted, Wanted::Type | Wanted::Trait) {
            return Vec::new();
        }
        let namespace = &context.namespace;
        self.tables
            .addressed()
            .filter(|(address, declaration)| {
                address.name == name
                    && address.package == namespace.package()
                    && *address.modules != *namespace.modules()
                    && declaration.reach.reaches(namespace)
            })
            .filter_map(|(address, declaration)| {
                let noun = match &declaration.target {
                    Target::Trait(_) => "trait",
                    _ if wanted == Wanted::Trait => return None,
                    Target::Type(resolved::Target::Script { definition, .. }) => {
                        match self
                            .type_declarations
                            .iter()
                            .find(|declared| declared.id() == *definition)?
                            .kind()
                        {
                            type_def::Kind::Struct => "struct",
                            type_def::Kind::Enum => "enum",
                        }
                    }
                    Target::Type(resolved::Target::Alias(_)) => "type alias",
                    _ => return None,
                };
                let path = std::iter::once("crate")
                    .chain(address.modules.iter().map(ImmutableString::as_str))
                    .chain([name])
                    .collect::<Vec<_>>()
                    .join("::");
                Some(rawr_resolve::Candidate {
                    path: path.into(),
                    noun,
                })
            })
            .collect()
    }
}

pub(crate) fn resolve(graph: Graph, host: &host::Registry) -> Result<Program, Failure> {
    Resolver::new(
        graph,
        host,
        #[cfg(feature = "rust-import")]
        None,
        None,
    )?
    .resolve()
}

/// [`resolve`], going on past each unit whose failure `tolerated` takes, as
/// a crate-source binding's that refuses its item (D1120.4): the pass
/// fails at its first such failure, and keeps each later one in `others`,
/// so one check finds every unit that fails so. Lent `kept`, an owner's
/// check's, it reuses each unit's resolution `kept` holds while what it
/// reads is as it was, and keeps each it resolves again, so a check's
/// later round or the next check resolves again only what changed
/// (#1876, #2736).
#[cfg_attr(
    not(all(feature = "rust-import", not(target_arch = "wasm32"))),
    allow(dead_code)
)]
pub(crate) fn resolve_tolerating(
    graph: Graph,
    host: &host::Registry,
    mut kept: Option<&mut Resolutions>,
    tolerated: &dyn Fn(source::Id, &Error, Passing) -> bool,
    (others, gathering): (
        &RefCell<Vec<Failure>>,
        Option<&RefCell<Option<rawr_resolve::partial::Partial>>>,
    ),
) -> Result<Program, Failure> {
    let cell = kept
        .as_deref_mut()
        .map(|kept| RefCell::new(std::mem::take(kept)));
    let resolved = Resolver::new(
        graph,
        host,
        #[cfg(feature = "rust-import")]
        None,
        cell.as_ref(),
    )
    .and_then(|mut resolver| {
        resolver.tolerated = Some((tolerated, others));
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        {
            resolver.gathering = gathering;
        }
        #[cfg(not(all(feature = "rust-import", not(target_arch = "wasm32"))))]
        let _ = gathering;
        resolver.resolve()
    });
    if let (Some(cell), Some(kept)) = (cell, kept) {
        *kept = cell.into_inner();
        kept.said();
        // What a pass that resolved the program kept, for a check in a
        // later process (#2736); of one that failed, what it resolved
        // cleanly, so that check resolves only the rest again (#2904).
        #[cfg(feature = "rust-import")]
        match &resolved {
            Ok(_) => kept.save(host),
            Err(failure) => {
                let failed = std::iter::once(failure)
                    .chain(others.borrow().iter())
                    .flat_map(|failure| std::iter::once(failure.primary).chain(failure.secondary))
                    .collect::<Vec<_>>();
                kept.save_clean(host, &failed);
            }
        }
    }
    resolved
}

/// The resolution of `graph`, which records misses against native code in
/// `native`; a compile resolves through [`resolve_gathering`].
#[cfg(all(test, feature = "rust-import"))]
pub(crate) fn resolve_captured(
    graph: Graph,
    host: &host::Registry,
    native: std::sync::Arc<rawr_resolve::native::Capture>,
) -> Result<Program, Failure> {
    Resolver::new(graph, host, Some(native), None)?.resolve()
}

/// [`resolve_captured`], or [`resolve_kept`] when lent `kept`, going on past
/// each unit or item whose failure `tolerated` takes, as
/// [`resolve_tolerating`] does: the pass fails at its first such failure
/// and keeps each later one in `others`. A runner's round so finds every
/// failure its growth settles in one pass, and grows them all at once
/// (#2698). A native compile resolves through [`resolve_scoped`], which
/// keeps its scope.
#[cfg(all(feature = "rust-import", any(test, target_arch = "wasm32")))]
pub(crate) fn resolve_gathering(
    graph: Graph,
    host: &host::Registry,
    native: std::sync::Arc<rawr_resolve::native::Capture>,
    kept: Option<&mut Resolutions>,
    tolerated: &dyn Fn(source::Id, &Error, Passing) -> bool,
    others: &RefCell<Vec<Failure>>,
) -> Result<Program, Failure> {
    let Some(kept) = kept else {
        let mut resolver = Resolver::new(graph, host, Some(native), None)?;
        resolver.tolerated = Some((tolerated, others));
        return resolver.resolve();
    };
    rawr_resolve::steps::next("resolve › declaring units");
    let cell = RefCell::new(std::mem::take(kept));
    let resolved =
        Resolver::new(graph, host, Some(native), Some(&cell)).and_then(|mut resolver| {
            resolver.tolerated = Some((tolerated, others));
            resolver.resolve()
        });
    *kept = cell.into_inner();
    kept.said();
    resolved
}

/// [`resolve_captured`], reusing each unit's resolution that `kept` holds
/// while what it reads is as it was, and keeping each one it resolves
/// again (#1876). A compile resolves through [`resolve_gathering`].
#[cfg(all(test, feature = "rust-import"))]
pub(crate) fn resolve_kept(
    graph: Graph,
    registry: &host::Current,
    native: Option<std::sync::Arc<rawr_resolve::native::Capture>>,
    kept: &mut Resolutions,
) -> Result<Program, Failure> {
    rawr_resolve::steps::next("resolve › declaring units");
    let cell = RefCell::new(std::mem::take(kept));
    let resolved = Resolver::new(graph, registry, native, Some(&cell)).and_then(Resolver::resolve);
    *kept = cell.into_inner();
    kept.said();
    resolved
}

/// [`resolve_gathering`] lent `kept` as the caller holds it, which gives
/// the compile's scope beside the program: what resolving a piece the
/// reveal appends needs (D1187.2). Its dense ids reach no kept output.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn resolve_scoped<'a>(
    graph: Graph,
    host: &'a host::Registry,
    native: Option<std::sync::Arc<rawr_resolve::native::Capture>>,
    kept: Option<&'a RefCell<Resolutions>>,
    tolerated: &'a dyn Fn(source::Id, &Error, Passing) -> bool,
    others: &'a RefCell<Vec<Failure>>,
) -> Result<(Program, Scope<'a>), Failure> {
    rawr_resolve::steps::next("resolve › declaring units");
    let mut resolver = Resolver::new(graph, host, native, kept)?;
    resolver.tolerated = Some((tolerated, others));
    let program = resolver.resolve_in_place()?;
    // A piece's resolution is no unit's the next compile reuses.
    resolver.kept = None;
    resolver.tolerated = None;
    resolver.recording = declared::Recording::off();
    Ok((program, Scope(RefCell::new(resolver))))
}

/// What a compile keeps of its resolution for the pieces its reveal
/// appends (D1187.2): the resolver, its tables whole.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) struct Scope<'a>(RefCell<Resolver<'a>>);

/// A crate item's text that joins a compile as a new piece of its crate
/// module's program module (D1186.3, D1187.3): the module's file with the
/// item and the module's `use` items at their places, and the glob of the
/// crate module after them (`crate_source::interpreted::piece`).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[derive(Clone)]
pub(crate) struct PieceText {
    /// The program module of the crate module.
    pub(crate) module: ImmutableString,
    /// The program's path to the crate module.
    pub(crate) path: Box<[ImmutableString]>,
    /// What its diagnostics name it by.
    pub(crate) identity: String,
    pub(crate) text: String,
}

#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
impl Scope<'_> {
    /// `piece` resolved in its crate module's scope as the source
    /// `source`, the program's next: what `Program::append_piece` admits.
    /// `None` when it doesn't parse or resolve, so it publishes nothing.
    pub(crate) fn piece(
        &self,
        engine: &rawr_runtime::Engine,
        source: source::Id,
        piece: PieceText,
    ) -> Option<rawr_resolve::append::Piece> {
        self.0.borrow_mut().piece(engine, source, piece)
    }
}

impl<'a> Resolver<'a> {
    /// [`Scope::piece`]. A piece that doesn't resolve, and one the program
    /// refused, which is asked as the same source again, leave the
    /// resolver as they found it: a refusal publishes nothing (D1178).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    fn piece(
        &mut self,
        engine: &rawr_runtime::Engine,
        source: source::Id,
        piece: PieceText,
    ) -> Option<rawr_resolve::append::Piece> {
        self.tables.restore();
        if let Some(refused) = self.unadmitted.take()
            && refused.source == source
        {
            self.roll_back(refused.before, source);
        }
        let before = Before {
            tables: self.tables.before(),
            type_ids: self.type_ids.clone(),
        };
        let resolved = self.resolve_piece(engine, source, piece);
        match resolved {
            Some(_) => self.unadmitted = Some(Unadmitted { source, before }),
            None => self.roll_back(before, source),
        }
        resolved
    }

    /// The resolver as it was `before` the piece at `source` declared its
    /// unit.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    fn roll_back(&mut self, before: Before, source: source::Id) {
        self.tables.roll_back(before.tables);
        self.type_ids = before.type_ids;
        self.expansions.remove(&source);
        self.block_modules.remove(&source);
    }

    /// [`Self::piece`]'s resolution, which may leave what it declared in
    /// the resolver when it fails.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    fn resolve_piece(
        &mut self,
        engine: &rawr_runtime::Engine,
        source: source::Id,
        piece: PieceText,
    ) -> Option<rawr_resolve::append::Piece> {
        // A piece of a module no load opened reads its paths in its crate's
        // scope all the same (D1186.2).
        if !self
            .tables
            .crate_source_piece(self.entry_package, &piece.module, &piece.path)
            && std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1")
        {
            eprintln!(
                "rawr: no crate scope found for `{}`, whose piece reads no `crate::` path",
                piece.path.join("::")
            );
        }
        // A name an earlier source of the module re-exports through its
        // public glob is that source's binding: the piece leaves its own
        // `pub use` of it out, as that source's form of the module does. The
        // load's form of iced's `helpers` leaves out `pub use
        // crate::component::component;`, which names a function no seed
        // includes (`generic::without_unheld_reexports`), and binds
        // `component` through its glob, so a piece of `helpers` that kept
        // the `use` would bind it a second time and name a function the
        // build has no code for (#2698).
        let globbed = self
            .tables
            .globbed_exports(&self.package, std::slice::from_ref(&piece.module));
        let text = crate::crate_source::generic::without_globbed_reexports(&piece.text, &globbed);
        let evidence = rawr_runtime::diagnostic::Source::new(piece.identity, text.clone()).ok()?;
        let parsed = engine.parse_unit(&text).ok()?;
        let namespace = Namespace::from_parts(self.package.clone(), Box::new([piece.module]));
        let mut unit = Unit {
            context: Context {
                source,
                package: self.entry_package,
                namespace: namespace.clone(),
            },
            parsed,
            slots: Vec::new(),
            blocks: BlockItems::new(),
        };
        // Its ids are the program's to give (`Program::append`), and the
        // types it declares join with it (D1186 (d)).
        let mut next_item = 0;
        let declared = self.type_declarations.len();
        let declaring = self.declare_unit(&mut unit, &mut next_item);
        let declarations = self.type_declarations.split_off(declared);
        let refused = |failure: Failure| {
            if rawr_resolve::miss::verbose() {
                eprintln!(
                    "rawr: a piece of `{}` doesn't resolve: {}",
                    piece.path.join("::"),
                    failure.error
                );
            }
        };
        declaring.map_err(refused).ok()?;
        // Each alias the piece declares, as iced's `StyleFn` beside
        // `Container`, has its target before a signature or bound names
        // it, as the program's own aliases do (`resolve_aliases`).
        self.resolve_aliases_of(std::slice::from_ref(&unit))
            .map_err(refused)
            .ok()?;
        let calls = self.unit_qualified_calls(&unit).map_err(refused).ok()?;
        let owners = self.unit_pattern_owners(&unit).map_err(refused).ok()?;
        let Unit {
            context,
            parsed,
            slots,
            blocks,
        } = unit;
        let macros = self.piece_macros(&context, &text);
        let lexical = parsed.imports().to_vec().into_boxed_slice();
        let placement = parsed.use_placement();
        let (map, items, _, statements) = parsed.into_parts();
        let resolved = self
            .resolve_unit(&context, items, (&slots, &blocks), BTreeMap::new(), &[])
            .map_err(refused)
            .ok()?;
        let at = program::source::Id::from_index(source.index());
        let mut uses = Vec::new();
        let mut functions = Vec::new();
        for (shell, slot) in resolved.shells.into_iter().zip(slots.iter().flatten()) {
            let shell = item::Shell {
                id: slot.id,
                ..shell
            };
            match shell.kind {
                item::Kind::Use(_) => uses.push(shell),
                _ => functions.push(rawr_resolve::append::Fragment::of(shell)),
            }
        }
        // The paths the piece's bodies name through a module, held by its
        // first function.
        if let Some(first) = functions.first_mut() {
            first.qualified_functions = calls.functions;
            first.qualified_owners = calls.owners;
            first.qualified_aliases = calls.aliases;
            first.qualified_rust = calls.rust;
            first.qualified_traits = calls.traits;
            first.qualified_pattern_owners = owners;
        }
        let edition = self
            .tables
            .packages()
            .iter()
            .find(|package| package.name() == self.package.as_str())
            .map(graph::Package::edition)?;
        Some(rawr_resolve::append::Piece {
            source: at,
            map,
            evidence,
            edition,
            namespace,
            lexical,
            placement,
            aliases: resolved
                .aliases
                .into_iter()
                .map(|((_, name), alias)| (name, alias))
                .collect(),
            statements,
            uses,
            fragments: functions,
            declarations,
            macros,
        })
    }

    /// The `macro_rules!` macros of dependencies `text`, a piece in
    /// `context`, calls through a crate path that no facade holds, each
    /// read from its crate's source at the program's path to it, and in
    /// turn each its rules call through `$crate`: `log::trace!` of
    /// iced_widget's `scrollable`, through `__rawr_source_log`, brings
    /// `log!`. A piece's bodies call them as rustc expands them.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    fn piece_macros(
        &self,
        context: &Context,
        text: &str,
    ) -> Vec<rawr_runtime::host::item::Definition> {
        let Some(index) = &self.index else {
            return Vec::new();
        };
        // Each call by its path, and whether the path is the program's
        // already, as a `$crate` path read through its crate's root is.
        let mut pending = macro_calls(text)
            .into_iter()
            .map(|path| (path, false))
            .collect::<Vec<_>>();
        let mut found = BTreeMap::<String, rawr_runtime::host::item::Definition>::new();
        while let Some((path, spelled)) = pending.pop() {
            let path = if spelled {
                path
            } else {
                match self.crate_source_extern(context, &path) {
                    Some(path) => path,
                    None => continue,
                }
            };
            let Some(root) = path.first().cloned() else {
                continue;
            };
            let joined = path
                .iter()
                .map(ImmutableString::as_str)
                .collect::<Vec<_>>()
                .join("::");
            let held = self
                .host
                .overloads(&joined)
                .is_some_and(|items| items.iter().any(|item| item.kind().is_macro()));
            if held || found.contains_key(&joined) {
                continue;
            }
            let Some(rules) = index.macro_rules(&path) else {
                continue;
            };
            for nested in macro_calls(&rules) {
                if nested.first().is_some_and(|first| first == "$crate") {
                    let nested = std::iter::once(root.clone())
                        .chain(nested.into_iter().skip(1))
                        .collect();
                    pending.push((nested, true));
                }
            }
            if let Ok(definition) =
                rawr_runtime::host::item::Definition::macro_rules(joined.clone(), rules, root)
            {
                found.insert(joined, definition);
            }
        }
        found.into_values().collect()
    }

    /// The resolver of `graph`, its units declared and their globs bound,
    /// which records misses against native code in `native`. One that
    /// keeps its resolutions in `kept` reads what the last one kept there,
    /// with what it read of the registry (#1876, #2698).
    fn new(
        graph: Graph,
        host: &'a host::Registry,
        #[cfg(feature = "rust-import")] native: Option<
            std::sync::Arc<rawr_resolve::native::Capture>,
        >,
        kept: Option<&'a RefCell<Resolutions>>,
    ) -> Result<Self, Failure> {
        #[cfg(feature = "rust-import")]
        let records_misses = native.is_some();
        #[cfg(not(feature = "rust-import"))]
        let records_misses = false;
        let expanded = graph.expanded();
        let hosted = graph.hosted();
        #[cfg(feature = "rust-import")]
        let mirrors = graph.island_mirrors();
        #[cfg(feature = "rust-import")]
        let native_root = graph.native_root();
        #[cfg(feature = "rust-import")]
        let statics = graph.native_statics();
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        let natives = graph.native_instances();
        // The other paths the program names the modules its runner binds
        // by (D1123.1), which the registry's lookups go through.
        #[cfg(feature = "rust-import")]
        host.respell(graph.crate_source_spellings());
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        let index = crate::crate_source::interpreted::Index::of(&graph);
        let (packages, sources, parsed, entry_package, entry_source) = graph.into_parts();
        let package: ImmutableString = packages[entry_package.index()].name().into();
        // The facades of the program's own crate and its binary's, which
        // rawr's copy of the crate is built as.
        #[cfg(feature = "rust-import")]
        let own = {
            let entry = &packages[entry_package.index()];
            entry
                .rust_crate()
                .map(ImmutableString::from)
                .into_iter()
                .chain(
                    entry
                        .bin()
                        .is_some()
                        .then(|| ImmutableString::from(crate::island::BIN)),
                )
                .collect()
        };
        // Each mirror by its package's path, and by its Rust path from the
        // crate's name, as rawr's copy of the crate declares it.
        #[cfg(feature = "rust-import")]
        let mirrors = {
            let krate = packages[entry_package.index()]
                .rust_crate()
                .map_or_else(|| package.clone(), ImmutableString::from);
            mirrors
                .into_iter()
                .map(|path| {
                    let rust = std::iter::once(krate.clone())
                        .chain(path.iter().cloned())
                        .collect();
                    (std::iter::once(package.clone()).chain(path).collect(), rust)
                })
                .collect()
        };
        let evidence = sources
            .iter()
            .map(|source| source.diagnostic().clone())
            .collect();
        let mut package_by_name = BTreeMap::new();
        for package in &packages {
            package_by_name.insert(package.name().to_owned(), package.id());
        }
        let editions = sources
            .iter()
            .map(|source| packages[package_by_name[source.package()].index()].edition())
            .collect();

        #[cfg_attr(not(feature = "rust-import"), allow(unused_mut))]
        let mut units: Vec<Unit> = parsed
            .into_vec()
            .into_iter()
            .map(|unit| {
                let source = &sources[unit.source.index()];
                let package = package_by_name[source.package()];
                Unit {
                    context: Context {
                        source: unit.source,
                        package,
                        namespace: Namespace::from_parts(
                            source.package().into(),
                            source.modules().into(),
                        ),
                    },
                    parsed: unit.parsed,
                    slots: Vec::new(),
                    blocks: BlockItems::new(),
                }
            })
            .collect();
        // A marked static native code holds is native code's item, which
        // its module reads as if it were `pub use`d from there (#1291). One
        // whose type the bindings can't give stays a value of the
        // program's, as a `const` is.
        #[cfg(feature = "rust-import")]
        if let Some(app) = packages[entry_package.index()].rust_crate() {
            for path in &statics {
                let Some((name, modules)) = path.split_last() else {
                    continue;
                };
                let qualified = std::iter::once(app)
                    .chain(path.iter().map(ImmutableString::as_str))
                    .collect::<Vec<_>>()
                    .join("::");
                if !matches!(host.entry(&qualified), Some(host::Entry::Item(_))) {
                    continue;
                }
                let found = units.iter_mut().find(|unit| {
                    unit.context.package == entry_package
                        && *unit.context.namespace.modules() == *modules
                });
                let Some(unit) = found else {
                    continue;
                };
                for item in unit.parsed.items_mut() {
                    if let rawr_runtime::item::Parsed::Function(function) = item
                        && function.constant
                        && function.name.text == *name
                    {
                        *item =
                            rawr_runtime::item::Parsed::Use(native_static(function, app, modules));
                    }
                }
            }
        }

        // The crates this package's paths may start with, as rustc's extern
        // prelude has them. None for a host's one in-memory file, whose host
        // decides what it reaches. The entry package's root is the project
        // the program is built in.
        let project = packages[entry_package.index()].root();
        let prelude = packages
            .iter()
            .filter(|_| !hosted)
            .find(|candidate| candidate.name() == package.as_str())
            .map(|package| {
                rawr_resolve::extern_prelude::Prelude::new(package.dependency_aliases(), project)
            });
        let mut resolver = Self {
            #[cfg(feature = "rust-import")]
            native: None,
            host,
            package,
            evidence,
            editions,
            units,
            entry_source,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            entry_package,
            hosted,
            tables: Tables::new(packages, prelude),
            kept,
            type_declarations: Vec::new(),
            block_modules: BTreeMap::new(),
            expansions: BTreeMap::new(),
            type_ids: BTreeSet::new(),
            trait_names: BTreeMap::new(),
            trait_spellings: BTreeSet::new(),
            expanded,
            #[cfg(feature = "rust-import")]
            mirrors,
            #[cfg(feature = "rust-import")]
            native_root,
            #[cfg(feature = "rust-import")]
            own,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            natives,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            index,
            tolerated: None,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            gathering: None,
            recording: declared::Recording::off(),
            pieced: RefCell::default(),
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            unadmitted: None,
        };
        if let Some(kept) = kept {
            kept.borrow_mut().identify(&resolver);
        }
        resolver.predeclare()?;
        resolver.trait_names = resolver.shared_trait_names();
        resolver.trait_spellings = resolver.trait_spellings();
        if let Some(kept) = kept {
            kept.borrow_mut()
                .refresh(&resolver, host.declared(), records_misses);
        }
        resolver.predeclare_globs();
        #[cfg(feature = "rust-import")]
        {
            resolver.native = native;
        }
        Ok(resolver)
    }

    /// Declare each unit's items and imports. Each unit's items are read
    /// where the unit holds them, never copied (#1850).
    fn predeclare(&mut self) -> Result<(), Failure> {
        let mut units = std::mem::take(&mut self.units);
        let declared = self.predeclare_units(&mut units);
        self.units = units;
        declared
    }

    /// Declare each unit, from what an earlier compile kept of its
    /// declaring while its items are as they were (D1152.2, #2698), and
    /// keep each one's declaring for the next compile.
    fn predeclare_units(&mut self, units: &mut [Unit]) -> Result<(), Failure> {
        let mut next_item = 0_usize;
        let mut kept = self
            .kept
            .map(|kept| kept.borrow_mut().take_declarations())
            .unwrap_or_default();
        let mut declared = BTreeMap::new();
        let declared_units = units.iter_mut().try_for_each(|unit| {
            let identity = self
                .kept
                .map(|kept| kept.borrow().identity(unit.context.source));
            let reused = identity
                .as_ref()
                .and_then(|identity| kept.remove(identity))
                .and_then(|kept| self.redeclare(unit, kept, &mut next_item));
            let unit_declared = match reused {
                Some(reused) => Some(reused),
                None => {
                    let first = next_item;
                    if identity.is_some() {
                        self.recording = declared::Recording::new(first);
                    }
                    self.declare_unit(unit, &mut next_item)?;
                    self.recorded(unit, next_item - first)
                }
            };
            if let (Some(identity), Some(unit_declared)) = (identity, unit_declared) {
                declared.insert(identity, unit_declared);
            }
            Ok(())
        });
        if let Some(kept) = self.kept {
            kept.borrow_mut().keep_declarations(declared);
        }
        declared_units
    }

    /// Declare `unit`'s items and imports, its items numbered from
    /// `next_item`, recording what it declares.
    fn declare_unit(&mut self, unit: &mut Unit, next_item: &mut usize) -> Result<(), Failure> {
        {
            let context = &unit.context;
            // A crate module whose generic items the package holds is a
            // module of its root that no `mod` item declares
            // (`crate_source`): every module of the crate reaches it.
            if let [module] = context.namespace.modules()
                && rawr_runtime::naming::is_name(module)
                && self
                    .tables
                    .declaration(&Address {
                        package: context.namespace.package().clone(),
                        modules: Box::default(),
                        name: module.clone(),
                    })
                    .is_none()
            {
                let root =
                    Namespace::from_parts(context.namespace.package().clone(), Box::default());
                let address = Address {
                    package: root.package().clone(),
                    modules: Box::default(),
                    name: module.clone(),
                };
                self.insert_declaration(
                    address,
                    Declaration {
                        source: context.source,
                        span: Span::new(
                            rawr_runtime::Position::START,
                            rawr_runtime::Position::START,
                        ),
                        reach: root.reach(None),
                        target: Target::Module,
                    },
                )?;
            }
            let items = unit.parsed.items();
            let mut slots = Vec::with_capacity(items.len());
            let mut blocks = BlockItems::new();
            let mut block_modules = BlockModules::new();
            let ordinals = rawr_resolve::block::ordinals(items);

            for (index, parsed) in items.iter().enumerate() {
                if let rawr_runtime::item::Parsed::Module(module) = parsed {
                    let segment =
                        rawr_resolve::block::module_segment(&module.name.text, ordinals[index]);
                    // Each block's modules are named apart, so a second
                    // module of one name in one block is rustc's E0428.
                    if let Some(block) = parsed.scope()
                        && let Some((previous, _)) = block_modules.entry(block).or_default().insert(
                            module.name.text.clone(),
                            (module.name.span, segment.clone()),
                        )
                    {
                        return Err(Failure {
                            primary: context.source,
                            secondary: Some(context.source),
                            error: Error::DuplicateItem {
                                name: module.name.text.clone(),
                                declaration: module.name.span,
                                previous_declaration: previous,
                            },
                        });
                    }
                    let address = context.address(&segment);
                    self.insert_declaration(
                        address.clone(),
                        Declaration {
                            source: context.source,
                            span: module.name.span,
                            reach: context.namespace.reach(module.header.visibility.as_ref()),
                            target: Target::Module,
                        },
                    )?;
                    slots.push(None);
                    continue;
                }

                if let rawr_runtime::item::Parsed::TypeAlias(alias) = parsed {
                    let target = Target::Type(rawr_resolve::unresolved_alias(alias));
                    match parsed.scope() {
                        Some(block) => {
                            declare_in_block(&mut blocks, block, context, &alias.name, target)?;
                        }
                        None => self.insert_declaration(
                            context.address(&alias.name.text),
                            Declaration {
                                source: context.source,
                                span: alias.name.span,
                                reach: context.namespace.reach(alias.header.visibility.as_ref()),
                                target,
                            },
                        )?,
                    }
                    slots.push(None);
                    continue;
                }
                if let rawr_runtime::item::Parsed::Trait(declared) = parsed {
                    match parsed.scope() {
                        // A block's trait is its block's alone, at an
                        // address no path writes, as a block's module is:
                        // two bodies' `trait Shape` are two traits (#1708).
                        Some(block) => {
                            let segment = rawr_resolve::block::module_segment(
                                &declared.name.text,
                                ordinals[index],
                            );
                            let target = Target::Trait(context.address(&segment));
                            declare_in_block(&mut blocks, block, context, &declared.name, target)?;
                        }
                        None => {
                            let address = context.address(&declared.name.text);
                            self.insert_declaration(
                                address.clone(),
                                Declaration {
                                    source: context.source,
                                    span: declared.name.span,
                                    reach: context
                                        .namespace
                                        .reach(declared.header.visibility.as_ref()),
                                    target: Target::Trait(address),
                                },
                            )?;
                        }
                    }
                }
                let id = rawr_runtime::item::Id::from_index(*next_item);
                *next_item += 1;
                let mut slot = Slot { id, key: None };

                if let Some((name, type_kind, item_kind)) = rawr_resolve::named_declaration(parsed)
                {
                    let ordinal = ordinals[index];
                    let key = context
                        .namespace
                        .item_key(&name.text, item_kind)
                        .in_block(ordinal);
                    slot.key = Some(key.clone());
                    let target = match type_kind {
                        Some(kind) => {
                            let type_key = context.namespace.type_key(&name.text).in_block(ordinal);
                            let definition = self.define(&type_key);
                            if let rawr_runtime::item::Parsed::Enum(declared) = parsed {
                                self.declare_variants(
                                    definition,
                                    declared
                                        .variants
                                        .iter()
                                        .map(|variant| variant.name.text.clone())
                                        .collect(),
                                );
                            }
                            self.declare_type(
                                type_def::Declaration::new(
                                    definition,
                                    id,
                                    type_key.clone(),
                                    name.text.clone(),
                                    name.span,
                                    kind,
                                ),
                                *next_item - 1,
                            );
                            Target::Type(resolved::Target::Script {
                                definition,
                                identity: type_def::Identity::Script(type_key),
                            })
                        }
                        None => Target::Item(key),
                    };
                    match parsed.scope() {
                        Some(block) => declare_in_block(&mut blocks, block, context, name, target)?,
                        None => self.insert_declaration(
                            context.address(&name.text),
                            Declaration {
                                source: context.source,
                                span: name.span,
                                reach: context.namespace.reach(
                                    header(parsed).and_then(|header| header.visibility.as_ref()),
                                ),
                                target,
                            },
                        )?,
                    }
                }
                slots.push(Some(slot));
            }

            for parsed in items {
                let rawr_runtime::item::Parsed::Use(use_item) = parsed else {
                    continue;
                };
                // A block's `use` binds its names in its block only.
                if use_item.header.scope.is_some() {
                    continue;
                }
                if use_item.header.visibility.is_none() {
                    for (name, path) in use_paths(use_item) {
                        let address = context.address(&name.text);
                        let export = Export {
                            source: context.source,
                            context: context.clone(),
                            path,
                            span: name.span,
                            written: use_item.written(&name),
                            reach: context.namespace.reach(None),
                            glob: false,
                        };
                        self.alias_at(address, export);
                    }
                    continue;
                }
                for (name, path) in use_paths(use_item) {
                    let address = context.address(&name.text);
                    // rustc's E0255, in the declaration's namespace; the
                    // import binds there what the declaration is. An
                    // import of a crate's macro alone binds the macro
                    // namespace, beside the declaration. A module is in the
                    // type namespace alone, which the unit's bindings check
                    // the import's namespace against (`bind_uses`), as a
                    // function re-exported beside it binds the other.
                    if let Some(previous) = self.tables.declaration(&address)
                        && !matches!(previous.target, Target::Module)
                        && !self.macro_only_import(context, &path)
                    {
                        let (namespace, kind) = match previous.target {
                            Target::Trait(_) => ("type", "trait"),
                            Target::Item(_) => ("value", "value"),
                            _ => ("type", "type"),
                        };
                        let import = rawr_resolve::Import {
                            written: use_item.written(&name),
                            rename: use_item.rename(&name),
                            kind,
                        };
                        return Err(Failure {
                            primary: context.source,
                            secondary: Some(previous.source),
                            error: Error::duplicate(
                                name.text,
                                namespace,
                                import,
                                (previous.span, None),
                                previous.source == context.source,
                            ),
                        });
                    }
                    // A piece of a module the program holds already, which
                    // the load opened or a piece joined, reads the module's
                    // `use`s again at their places in its file: the same
                    // re-export is the module's one binding, never a second
                    // (#2698).
                    if self.tables.held_export(&address).is_some_and(|previous| {
                        previous.source != context.source
                            && previous.span == name.span
                            && previous.path == path
                    }) {
                        continue;
                    }
                    if let Some(previous) = self.export_at(
                        address,
                        Export {
                            source: context.source,
                            context: context.clone(),
                            path,
                            span: name.span,
                            written: use_item.written(&name),
                            reach: context.namespace.reach(use_item.header.visibility.as_ref()),
                            glob: false,
                        },
                    ) {
                        return Err(Failure {
                            primary: context.source,
                            secondary: Some(previous.source),
                            error: Error::DuplicateItem {
                                name: name.text,
                                declaration: name.span,
                                previous_declaration: previous.span,
                            },
                        });
                    }
                }
            }

            if !unit.parsed.expansions().is_empty() {
                self.expansions
                    .insert(unit.context.source, unit.parsed.expansions().into());
            }
            if !block_modules.is_empty() {
                self.block_modules
                    .insert(unit.context.source, block_modules);
            }
            unit.slots = slots;
            unit.blocks = blocks;
        }
        Ok(())
    }

    /// Each trait whose name another declared trait or a std trait has,
    /// with its path from its crate's root, its package's name first
    /// outside the entry package: a module's `Display` is `m::Display`, as
    /// rustc names it, and the bare name a scope without it writes is
    /// std's. Each block's trait, with the path rustc prints it by
    /// (`block::owner_path`).
    fn shared_trait_names(&self) -> BTreeMap<Address, ImmutableString> {
        let mut by_name = BTreeMap::<&str, Vec<&Address>>::new();
        for declaration in self.tables.declarations() {
            if let Target::Trait(address) = &declaration.target {
                by_name
                    .entry(address.name.as_str())
                    .or_default()
                    .push(address);
            }
        }
        let mut known = by_name
            .into_iter()
            .filter(|(name, addresses)| {
                addresses.len() > 1 || rawr_resolve::std_trait::anywhere(name).is_some()
            })
            .flat_map(|(_, addresses)| addresses)
            .map(|address| {
                let package = (address.package != self.package).then_some(&address.package);
                let path = package
                    .into_iter()
                    .chain(address.modules.iter())
                    .chain(std::iter::once(&address.name))
                    .map(ImmutableString::as_str)
                    .collect::<Vec<_>>()
                    .join("::");
                (address.clone(), path.into())
            })
            .collect::<BTreeMap<_, ImmutableString>>();
        // A block's trait is known by the path through the items around
        // it, as rustc prints it (`first::Shape`); two of one path are
        // known through their modules too, and then by their blocks' own
        // segments (#1708).
        let mut blocks = Vec::new();
        for unit in &self.units {
            for (block, declared) in &unit.blocks {
                for (name, (_, target)) in declared {
                    if let Target::Trait(address) = target {
                        let path =
                            rawr_resolve::block::owner_path(unit.parsed.items(), *block, name);
                        blocks.push((address.clone(), path));
                    }
                }
            }
        }
        let mut taken = self
            .tables
            .declarations()
            .filter_map(|declaration| match &declaration.target {
                Target::Trait(address) => Some(
                    known
                        .get(address)
                        .cloned()
                        .unwrap_or_else(|| address.name.clone()),
                ),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        let mut repeated = BTreeMap::<&str, usize>::new();
        for (_, path) in &blocks {
            *repeated.entry(path.as_str()).or_default() += 1;
        }
        let mut named = Vec::with_capacity(blocks.len());
        for (address, path) in &blocks {
            let mut path = ImmutableString::from(path.as_str());
            if repeated[path.as_str()] > 1 || taken.contains(&path) {
                let modules = address
                    .modules
                    .iter()
                    .map(ImmutableString::as_str)
                    .collect::<Vec<_>>();
                if !modules.is_empty() {
                    path = format!("{}::{path}", modules.join("::")).into();
                }
            }
            if !taken.insert(path.clone()) {
                path = address.name.clone();
            }
            named.push((address.clone(), path));
        }
        known.extend(named);
        known
    }

    /// Each name a signature may write a crate trait by
    /// ([`Resolver::trait_spellings`]).
    fn trait_spellings(&self) -> BTreeSet<ImmutableString> {
        let declared =
            self.tables
                .declarations()
                .filter_map(|declaration| match &declaration.target {
                    Target::Trait(address) => Some(address.name.clone()),
                    _ => None,
                });
        let renamed = self
            .units
            .iter()
            .flat_map(|unit| unit.parsed.items())
            .filter_map(|parsed| match parsed {
                rawr_runtime::item::Parsed::Use(used) => Some(used.bindings()),
                _ => None,
            })
            .flatten()
            .filter(|(name, path)| path.last() != Some(&name.text))
            .map(|(name, _)| name.text);
        // A block's trait, by its own name.
        let blocks = self
            .units
            .iter()
            .flat_map(|unit| unit.blocks.values())
            .flat_map(|declared| declared.iter())
            .filter(|(_, (_, target))| matches!(target, Target::Trait(_)))
            .map(|(name, _)| name.clone());
        declared.chain(renamed).chain(blocks).collect()
    }

    /// Bind each glob import's names, a public glob's as re-exports, until
    /// none binds more: a glob
    /// may reach names another glob bound, as `use Progress::*;` after
    /// `use rawr_resolve::*;` does, or a module's glob the names its parent's
    /// glob bound. A glob that names nothing binds nothing here; its
    /// module's bindings report it.
    fn predeclare_globs(&mut self) {
        loop {
            let mut found = BTreeMap::new();
            let mut beside = Vec::new();
            for unit in &self.units {
                let context = &unit.context;
                for parsed in unit.parsed.items() {
                    let rawr_runtime::item::Parsed::Use(used) = parsed else {
                        continue;
                    };
                    let rawr_runtime::item::UseTree::Glob { prefix, span } = &used.tree else {
                        continue;
                    };
                    let Some(segments) = self.glob_prefix(context, path_segments(prefix)) else {
                        continue;
                    };
                    // `pub use Shade::*;` re-exports the enum's variants,
                    // and `pub use inner::*;` the module's names (#1349).
                    let public = used.header.visibility.is_some();
                    for name in self.glob_names(context, &segments).unwrap_or_default() {
                        let address = context.address(&name);
                        // A name an explicit re-export binds keeps the
                        // glob's binding beside it, for the namespaces the
                        // re-export leaves (`with_glob_values`).
                        if public
                            && self.tables.export(&address).is_some()
                            && self.tables.beside_glob(&address).is_none()
                        {
                            let mut path = segments.to_vec();
                            path.push(name.clone());
                            beside.push((
                                address.clone(),
                                Export {
                                    source: context.source,
                                    context: context.clone(),
                                    path: path.into_boxed_slice(),
                                    span: *span,
                                    written: *span,
                                    reach: context.namespace.reach(used.header.visibility.as_ref()),
                                    glob: true,
                                },
                            ));
                        }
                        if self.tables.binds(&address) || found.contains_key(&address) {
                            continue;
                        }
                        let path = self.crate_source_globbed(context, &segments, name);
                        // A glob re-exports each name no further than
                        // the item reaches: `pub use inner::*;` of a
                        // `pub(super) fn` binds it for the parent alone.
                        let mut reach = context.namespace.reach(used.header.visibility.as_ref());
                        let (origin, origin_path) = self.origin(context, &path);
                        if let Some((_, declaration)) = self.declared_at(&origin, &origin_path)
                            && !reach.within(&declaration.reach)
                        {
                            reach = declaration.reach.clone();
                        }
                        let export = Export {
                            source: context.source,
                            context: context.clone(),
                            path: path.into_boxed_slice(),
                            span: *span,
                            written: *span,
                            reach,
                            glob: true,
                        };
                        found.insert(address, (export, public));
                    }
                }
            }
            for (address, export) in beside {
                self.tables.glob_beside(address, export);
            }
            if found.is_empty() {
                return;
            }
            for (address, (export, public)) in found {
                self.tables.glob_at(address, export, public);
            }
        }
    }

    fn insert_declaration(
        &mut self,
        address: Address,
        declaration: Declaration,
    ) -> Result<(), Failure> {
        self.recording
            .record(declared::Op::Declare(address.clone(), declaration.clone()));
        if let Some(previous) = self.tables.declare(address.clone(), declaration.clone()) {
            return Err(Failure {
                primary: declaration.source,
                secondary: Some(previous.source),
                error: Error::DuplicateItem {
                    name: address.name,
                    declaration: declaration.span,
                    previous_declaration: previous.span,
                },
            });
        }
        Ok(())
    }

    /// A unit whose calls fail goes on past as its items do
    /// ([`resolve_tolerating`]), so one pass finds every such unit.
    fn resolve_qualified_calls(&self) -> Result<ResolvedQualifiedCalls, Failure> {
        let mut resolved = ResolvedQualifiedCalls::default();
        for unit in &self.units {
            let found = self.reused(
                unit.context.source,
                kept::Unit::calls,
                |_| true,
                |_| None,
                || self.unit_qualified_calls(unit),
            );
            let found = match found {
                Ok(found) => found,
                Err(failure) => {
                    self.go_past(failure, Passing::Path)?;
                    continue;
                }
            };
            resolved.functions.extend(found.functions);
            resolved.owners.extend(found.owners);
            resolved.aliases.extend(found.aliases);
            resolved.rust.extend(found.rust);
            resolved.traits.extend(found.traits);
        }
        Ok(resolved)
    }

    /// The qualified paths `unit`'s bodies call or name, by where they are.
    fn unit_qualified_calls(&self, unit: &Unit) -> Result<ResolvedQualifiedCalls, Failure> {
        let mut resolved = ResolvedQualifiedCalls::default();
        let mut statements = None;
        for body in unit_bodies(&unit.parsed, &mut statements) {
            for call in qualified_calls(body) {
                let scoped = self
                    .in_blocks(&unit.context, &call.path, call.path_span)
                    .or_else(|| block_use_path(&unit.parsed, &call.path, call.path_span));
                let path = scoped.as_deref().unwrap_or(&call.path);
                let source = program::source::Id::from_index(unit.context.source.index());
                // `crate::widgets::button(..)` in a program module of a crate
                // module's generic items: the crate's function.
                if let Some(spelled) = self.crate_source_spelled(&unit.context, path) {
                    resolved
                        .rust
                        .insert((source, call.path_span), spelled.into_boxed_slice());
                    continue;
                }
                if !self.is_script_path(&unit.context, path) {
                    continue;
                }
                // `crate::model::Thing::new` into a `.rs` module
                // is the app crate's `polyglot::model::Thing::new`.
                if let Some(spelled) = self.rust_spelling(&unit.context, path) {
                    resolved
                        .rust
                        .insert((source, call.path_span), spelled.into_boxed_slice());
                    continue;
                }
                // `kinds::Secondary` after `pub use self::Kind::Secondary;`
                // in `kinds`: the variant of the enum the import names.
                let (origin_context, origin_path) = self.origin(&unit.context, path);
                if *origin_path != *path {
                    match self.variant(&origin_context, &origin_path) {
                        Some(item::Import::Variant { identity, .. }) => {
                            resolved.owners.insert((source, call.owner_span), identity);
                            continue;
                        }
                        // A crate's, spelled through its enum's path.
                        Some(item::Import::HostVariant { owner }) => {
                            let spelled = owner
                                .split("::")
                                .map(ImmutableString::from)
                                .chain(path.last().cloned())
                                .collect();
                            resolved.rust.insert((source, call.path_span), spelled);
                            continue;
                        }
                        _ => {}
                    }
                }

                if path.len() >= 3 {
                    let mut active = BTreeSet::new();
                    match self
                        .resolve_path(
                            &unit.context,
                            &path[..path.len() - 1],
                            call.owner_span,
                            &mut active,
                        )
                        .map_err(|failure| {
                            self.missing_segment(
                                &unit.context,
                                path,
                                |index| written_segment(path, call.path_span, index),
                                failure,
                            )
                        })
                        .map_err(|failure| self.through_private(&unit.context, &call, failure))?
                    {
                        Target::Type(resolved::Target::Script { identity, .. }) => {
                            resolved.owners.insert((source, call.owner_span), identity);
                            continue;
                        }
                        // `home::Shape::size(&x)`: the trait's function.
                        Target::Trait(address) => {
                            let known = self.known_trait_name(address);
                            resolved.traits.insert((source, call.owner_span), known);
                            continue;
                        }
                        Target::Module | Target::HostModuleItem { .. } | Target::Item(_) => {}
                        Target::HostItem { .. }
                        | Target::Type(
                            resolved::Target::Builtin
                            | resolved::Target::Host { .. }
                            | resolved::Target::Parameter
                            | resolved::Target::Opaque(_)
                            | resolved::Target::Projection(..)
                            | resolved::Target::Alias(_)
                            | resolved::Target::Std(_),
                        ) => continue,
                    }
                }

                let mut active = BTreeSet::new();
                match self
                    .resolve_path_in(
                        &unit.context,
                        path,
                        item::Namespace::Value,
                        call.path_span,
                        &mut active,
                    )
                    .map_err(|failure| self.not_in_module(&unit.context, &call, failure))
                    .map_err(|failure| {
                        self.missing_segment(
                            &unit.context,
                            path,
                            |index| written_segment(path, call.path_span, index),
                            failure,
                        )
                    })
                    .map_err(|failure| self.through_private(&unit.context, &call, failure))
                    .map_err(|failure| self.private_value(&unit.context, &call, failure))?
                {
                    Target::Item(key) => {
                        resolved.functions.insert((source, call.path_span), key);
                    }
                    // A qualified type, as in a `let` annotation.
                    Target::Type(resolved::Target::Script { identity, .. }) => {
                        resolved.owners.insert((source, call.path_span), identity);
                    }
                    // A qualified type alias, as `m::Mask` in a `let`
                    // annotation: the alias its module declares.
                    Target::Type(resolved::Target::Alias(alias)) => {
                        resolved.aliases.insert((source, call.path_span), alias);
                    }
                    // `<T as home::Shape>::size(..)`'s trait.
                    Target::Trait(address) => {
                        let known = self.known_trait_name(address);
                        resolved.traits.insert((source, call.path_span), known);
                    }
                    _ => {}
                }
            }
        }
        Ok(resolved)
    }

    fn resolve_qualified_pattern_owners(&self) -> Result<PatternOwners, Failure> {
        let mut resolved = BTreeMap::new();
        for unit in &self.units {
            let found = self.reused(
                unit.context.source,
                kept::Unit::owners,
                |_| true,
                |_| None,
                || self.unit_pattern_owners(unit),
            )?;
            resolved.extend(found);
        }
        Ok(resolved)
    }

    /// The types `unit`'s patterns name through a module, by where they
    /// are.
    fn unit_pattern_owners(&self, unit: &Unit) -> Result<PatternOwners, Failure> {
        let mut resolved = BTreeMap::new();
        let mut statements = None;
        for body in unit_bodies(&unit.parsed, &mut statements) {
            for (path, owner) in qualified_pattern_owners(body) {
                // A block's `use` shadows the module's names, as its child
                // module `window` beside `use crate::runtime::window;`.
                let scoped = self
                    .in_blocks(&unit.context, &path, owner)
                    .or_else(|| block_use_path(&unit.parsed, &path, owner));
                let path = scoped.as_deref().unwrap_or(&path);
                if !self.is_script_path(&unit.context, path) {
                    continue;
                }
                let mut active = BTreeSet::new();
                match self.resolve_path(&unit.context, path, owner, &mut active)? {
                    Target::Type(resolved::Target::Script { identity, .. }) => {
                        resolved.insert(
                            (
                                program::source::Id::from_index(unit.context.source.index()),
                                owner,
                            ),
                            identity,
                        );
                    }
                    Target::Module
                    | Target::Trait(_)
                    | Target::HostModuleItem { .. }
                    | Target::Item(_)
                    | Target::HostItem { .. }
                    | Target::Type(
                        resolved::Target::Builtin
                        | resolved::Target::Host { .. }
                        | resolved::Target::Parameter
                        | resolved::Target::Opaque(_)
                        | resolved::Target::Projection(..)
                        | resolved::Target::Alias(_)
                        | resolved::Target::Std(_),
                    ) => {}
                }
            }
        }
        Ok(resolved)
    }

    fn resolve(mut self) -> Result<Program, Failure> {
        self.resolve_in_place()
    }

    /// [`Self::resolve`], keeping the resolver's tables, which the
    /// compile's scope resolves pieces against (D1187.2).
    fn resolve_in_place(&mut self) -> Result<Program, Failure> {
        rawr_resolve::steps::next("resolve › validating exports");
        rawr_resolve::std_trait::begin();
        self.validate_restrictions()?;
        self.validate_exports()?;
        rawr_resolve::steps::next("resolve › macros and qualified paths");
        let qualified_pattern_owners = self.resolve_qualified_pattern_owners()?;
        let mut shells = Vec::new();
        let mut scripts = Vec::new();
        // Each unit the pass went past, with its map and no statements,
        // which the program of what resolved keeps in its place (D1189.1).
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        let mut passed = Vec::new();
        let entry = self.entry_source;
        let macros = rawr_runtime::macros::Table::new(
            self.units
                .iter()
                .filter(|unit| unit.context.source == entry)
                .chain(
                    self.units
                        .iter()
                        .filter(|unit| unit.context.source != entry),
                )
                .map(|unit| {
                    rawr_runtime::macros::Module::new(
                        program::source::Id::from_index(unit.context.source.index()),
                        unit.context.namespace.package(),
                        unit.context.namespace.modules(),
                        unit.parsed.items(),
                        unit.parsed.macros(),
                        unit.parsed.inner_attributes(),
                        unit.parsed.expansions(),
                    )
                }),
        );

        self.resolve_aliases()?;
        // The tables are whole: a kept resolution read after holds their
        // stamps.
        if let Some(kept) = self.kept {
            kept.borrow_mut().stamp(&mut self.tables);
        }
        // After the aliases, whose targets a qualified path to one reads.
        let qualified_calls = self.resolve_qualified_calls()?;
        let trait_names = self.source_trait_names();
        let prelude = self.prelude();
        let mut aliases = BTreeMap::new();
        let mut lexical = BTreeMap::new();
        let mut placements = BTreeMap::new();
        // Each unit's context, whose names an error past its own
        // resolution, as a trait an impl names, offers to import.
        let mut contexts = BTreeMap::new();
        let units = std::mem::take(&mut self.units);
        // Where each derive's expansion is, in the source of its item, and
        // the names the blocks around it bind there, which the expansion
        // sees as its item does (#1631).
        let derives = self.derive_sites();
        // Each derive of each unit's items, by the unit's source: what a
        // unit reads of them, found by an index rather than a walk over
        // every derive per unit.
        let mut derived = BTreeMap::<source::Id, Vec<(source::Id, Span)>>::new();
        for (expansion, (item, derive)) in &derives {
            derived
                .entry(*item)
                .or_default()
                .push((*expansion, *derive));
        }
        rawr_resolve::steps::next("resolve › units");
        let mut around = BTreeMap::<source::Id, BTreeMap<ImmutableString, resolved::Target>>::new();
        // The crate root's names, which a recorded instance's types are
        // written in (D869).
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        let mut root_types = None;
        // The sources' names each unit's header is written with, once for
        // every unit rather than once per unit (`kept::Resolutions::
        // read_header`, #2698).
        let mut names = None;
        for Unit {
            context,
            parsed,
            slots,
            blocks,
        } in units
        {
            lexical.insert(
                program::source::Id::from_index(context.source.index()),
                parsed.imports().to_vec().into_boxed_slice(),
            );
            contexts.insert(context.source, context.clone());
            let placement = parsed.use_placement();
            if let Some(at) = placement {
                placements.insert(program::source::Id::from_index(context.source.index()), at);
            }
            let (source_map, parsed_items, statements, statement_source) = parsed.into_parts();
            if context.source == self.entry_source {
                rawr_resolve::async_main(&parsed_items, prelude.as_ref()).map_err(|error| {
                    Failure {
                        primary: context.source,
                        secondary: None,
                        error,
                    }
                })?;
            }

            if context.source != self.entry_source
                && let Some(position) = statements
            {
                self.go_past(
                    Failure {
                        primary: context.source,
                        secondary: None,
                        error: Error::UnsupportedNominalSyntax {
                            construct:
                                "top-level executable statements outside the application entry"
                                    .into(),
                            source: Span::new(position, position),
                        },
                    },
                    Passing::Unit,
                )?;
                #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
                passed.push((context.clone(), source_map));
                continue;
            }

            let entering = around.remove(&context.source).unwrap_or_default();
            let sites = derived.remove(&context.source).unwrap_or_default();
            // The unit's items, which binding its `use`s again borrows and
            // resolving it takes.
            let items = std::cell::Cell::new(Some(parsed_items));
            let resolved = self
                .reused(
                    context.source,
                    kept::Unit::resolved,
                    // A crate function the crates' index named, which no
                    // program module declared, is bound again: a module
                    // may declare it now (D1186.2).
                    |kept| {
                        kept.entering == entering
                            && kept.sites == sites
                            && !kept.shells.iter().any(|shell| {
                                matches!(&shell.kind, item::Kind::Use(used)
                                if used.bindings.iter().any(|binding| {
                                    binding.target == item::Import::CrateSource
                                }))
                            })
                    },
                    |found| {
                        let parsed_items = items.take()?;
                        let rebound = self.rebound(&context, &parsed_items, &slots, found);
                        items.set(Some(parsed_items));
                        rebound
                    },
                    || {
                        self.resolve_unit(
                            &context,
                            items
                                .take()
                                .expect("binding a unit's uses again gives its items back"),
                            (&slots, &blocks),
                            entering.clone(),
                            &sites,
                        )
                    },
                )
                .map_err(|failure| Failure {
                    error: failure.error.unimported(
                        |name, wanted| self.own_candidates(&context, name, wanted),
                        placement,
                    ),
                    ..failure
                });
            let resolved = match resolved {
                Ok(resolved) => resolved,
                Err(failure) => {
                    self.go_past(failure, Passing::Unit)?;
                    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
                    passed.push((context.clone(), source_map));
                    continue;
                }
            };
            if let Some(kept) = self.kept {
                let text = self.evidence[context.source.index()].text();
                kept.borrow_mut()
                    .read_header((context.source, text), &resolved.shells, &mut names);
            }
            around.extend(resolved.around);
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            if resolved.root.is_some() {
                root_types = resolved.root;
            }
            aliases.extend(resolved.aliases);
            // A reused shell is numbered as the program numbers its items now.
            for (shell, slot) in resolved.shells.into_iter().zip(slots.iter().flatten()) {
                shells.push(item::Shell {
                    id: slot.id,
                    ..shell
                });
            }
            scripts.push((
                context.source,
                source_map,
                Script::new(
                    program::source::Id::from_index(context.source.index()),
                    context.namespace.clone(),
                    statement_source,
                ),
            ));
        }
        // Each unit's resolution stamp, which moves when what the program
        // holds of it may have changed (`kept::Resolutions::stamps`).
        let resolutions = self
            .kept
            .map(|kept| {
                kept.borrow_mut()
                    .stamps(scripts.iter().map(|(source, ..)| *source))
            })
            .unwrap_or_default();
        rawr_resolve::steps::next("resolve › natives");
        // A unit the pass went on past fails it before a later failure,
        // which the unit's may cause.
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        let natives = self
            .resolve_natives(root_types.as_ref())
            .map_err(|failure| self.passed().unwrap_or(failure))?;
        let declarations = std::mem::take(&mut self.type_declarations);
        let evidence = std::mem::take(&mut self.evidence);
        let editions = std::mem::take(&mut self.editions);
        #[cfg(feature = "rust-import")]
        let mirrors = std::mem::take(&mut self.mirrors);
        #[cfg(feature = "rust-import")]
        let own = std::mem::take(&mut self.own);
        // A unit the pass went on past left its types declared and no
        // shell of them.
        let went_past = self
            .tolerated
            .is_some_and(|(_, others)| !others.borrow().is_empty());
        let unimported = |error: LocatedError| {
            let failure = Failure::from_located(error);
            let placement =
                placements.get(&program::source::Id::from_index(failure.primary.index()));
            Failure {
                error: failure.error.unimported(
                    |name, wanted| {
                        contexts
                            .get(&failure.primary)
                            .map_or_else(Vec::new, |context| {
                                self.own_candidates(context, name, wanted)
                            })
                    },
                    placement.copied(),
                ),
                ..failure
            }
        };
        // An item's failure the pass goes on past is kept as a unit's is.
        let mut keep = |failure: LocatedError| match self.tolerated {
            Some((tolerated, others))
                if tolerated(
                    source::Id::from_index(failure.source().index()),
                    failure.error(),
                    Passing::Unit,
                ) =>
            {
                others.borrow_mut().push(unimported(failure));
                Ok(())
            }
            _ => Err(failure),
        };
        scripts.sort_by_key(|(source, ..)| source.index());
        let source_maps = scripts
            .iter()
            .map(|(_, map, _)| map.clone())
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let scripts = scripts
            .into_iter()
            .map(|(_, _, script)| script)
            .collect::<Vec<_>>()
            .into_boxed_slice();

        let entry = self
            .tables
            .packages()
            .iter()
            .find(|package| package.name() == self.package.as_str());
        let entry_crate = entry
            .and_then(|package| package.entry().and(package.rust_crate()))
            .map(ImmutableString::from);
        let features = entry
            .map(|package| package.features().clone())
            .unwrap_or_default();
        let workspace = entry.and_then(|package| package.workspace().cloned());
        let parts = rawr_resolve::assembly::Parts {
            #[cfg(feature = "rust-import")]
            native: self.native.clone(),
            package: self.package.clone(),
            entry: program::source::Id::from_index(self.entry_source.index()),
            source_maps,
            evidence,
            items: shells,
            declarations,
            qualified_functions: qualified_calls.functions,
            qualified_owners: qualified_calls.owners,
            qualified_aliases: qualified_calls.aliases,
            qualified_pattern_owners,
            qualified_rust: qualified_calls.rust,
            qualified_traits: qualified_calls.traits,
            trait_names,
            entry_crate,
            #[cfg(feature = "rust-import")]
            mirrors,
            #[cfg(feature = "rust-import")]
            native_root: self.native_root,
            #[cfg(feature = "rust-import")]
            own,
            crates: prelude,
            features,
            editions,
            workspace,
            aliases,
            scripts,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            natives,
            lexical,
            placements: placements.clone(),
            macros,
            resolutions,
        };
        // What resolved of a pass that went past a unit's failure, for a
        // check to lower only for its misses (D1189.1).
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        if went_past && let Some(gathering) = self.gathering {
            let failed = self
                .tolerated
                .map(|(_, others)| {
                    others
                        .borrow()
                        .iter()
                        .map(|failure| {
                            let module = contexts
                                .get(&failure.primary)
                                .and_then(|context| context.namespace.modules().last().cloned())
                                .unwrap_or_default();
                            (
                                program::source::Id::from_index(failure.primary.index()),
                                module,
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut refuse = |failure| -> Result<(), _> { Err(failure) };
            // Each unit the pass went past keeps its place with no
            // statements, so each source has its map.
            let mut whole = parts.clone();
            let mut placed = whole
                .scripts
                .iter()
                .cloned()
                .zip(whole.source_maps.iter().cloned())
                .chain(passed.into_iter().map(|(context, map)| {
                    (
                        rawr_resolve::Script::new(
                            program::source::Id::from_index(context.source.index()),
                            context.namespace,
                            String::new(),
                        ),
                        map,
                    )
                }))
                .collect::<Vec<_>>();
            placed.sort_by_key(|(script, _)| script.source().index());
            let (scripts, maps): (Vec<_>, Vec<_>) = placed.into_iter().unzip();
            whole.scripts = scripts.into_boxed_slice();
            whole.source_maps = maps.into_boxed_slice();
            *gathering.borrow_mut() = rawr_resolve::partial::Partial::assemble(
                whole,
                &failed,
                rawr_resolve::assembly::Passes {
                    host: self.host,
                    expanded: &self.expanded,
                    went_past: false,
                    keep: &mut refuse,
                },
            );
        }
        let passes = rawr_resolve::assembly::Passes {
            host: self.host,
            expanded: &self.expanded,
            went_past,
            keep: &mut keep,
        };
        let assembled = Program::assemble(parts, passes).map_err(|unfinished| match unfinished {
            rawr_resolve::assembly::Unfinished::Definitions(error) => self
                .passed()
                .unwrap_or_else(|| Failure::from_located(error)),
            rawr_resolve::assembly::Unfinished::Items(error) => {
                self.passed().unwrap_or_else(|| unimported(error))
            }
            rawr_resolve::assembly::Unfinished::WentPast => self
                .passed()
                .expect("a pass that went past a unit or an item keeps its failure"),
            rawr_resolve::assembly::Unfinished::Invalid(error) => Failure::from_located(error),
        });
        // What the tables held is what the next compile's stamps start
        // from, once this one resolved.
        if assembled.is_ok()
            && let Some(kept) = self.kept
        {
            kept.borrow_mut().keep(&mut self.tables);
        }
        assembled
    }

    /// Whether the program module `redirected`, a path `crate_source_path`
    /// gave, names through, declares the item it names there.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    fn declares_redirected(&self, context: &Context, redirected: &[ImmutableString]) -> bool {
        let [_, module, name] = redirected else {
            return true;
        };
        self.tables
            .declaration(&Address {
                package: self.tables.package_name(context.package).into(),
                modules: Box::new([module.clone()]),
                name: name.clone(),
            })
            .is_some()
    }

    /// Whether `path`, of the unit `context`, names a crate's generic function the crates' index
    /// holds, which no facade holds an item at and no program module of
    /// its crate module declares (D1186.2). Asking reads the program
    /// module's declarations, so a kept resolution that bound it so is
    /// read again once one declares it.
    fn crate_source_function(&self, context: &Context, path: &[ImmutableString]) -> bool {
        self.host.entry(&path.join("::")).is_none() && self.indexed_function(context, path)
    }

    /// Whether `path`, of the unit `context`, names a module a facade
    /// holds and nothing else there, beside a crate's generic function of
    /// the module's name that the crates' index holds (D1186.2): an import
    /// of it binds both, as rustc's binds each namespace. A base that never
    /// named iced's function `container` holds its module `container` for
    /// the style functions a theme reaches, and `use iced::widget::container`
    /// is that module and `helpers`'s generic `container` (#2698).
    fn crate_source_function_beside(&self, context: &Context, path: &[ImmutableString]) -> bool {
        matches!(self.host.entry(&path.join("::")), Some(host::Entry::Module))
            && self.indexed_function(context, path)
    }

    /// Whether `path`, of the unit `context`, names a crate's generic
    /// function the crates' index holds, which no program module of its
    /// crate module declares, whatever a facade holds at the path.
    fn indexed_function(&self, context: &Context, path: &[ImmutableString]) -> bool {
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        {
            // A program module its load opened for other items, as for a
            // type a call first uses (D1187.5), declares no more than they.
            self.crate_source_path(context, path)
                .is_none_or(|redirected| !self.declares_redirected(context, &redirected))
                && path.len() > 1
                && self.tables.reaches(&path[0])
                && self
                    .index
                    .as_ref()
                    .is_some_and(|index| index.source_function(path))
        }
        #[cfg(not(all(feature = "rust-import", not(target_arch = "wasm32"))))]
        {
            let _ = (context, path);
            false
        }
    }

    /// The first failure of a unit or an item the pass went on past
    /// ([`resolve_tolerating`]), which fails it, the later ones kept
    /// beside it.
    fn passed(&self) -> Option<Failure> {
        let (_, others) = self.tolerated?;
        let mut others = others.borrow_mut();
        (!others.is_empty()).then(|| others.remove(0))
    }

    /// Keep `failure`, a unit's, when the pass goes on past it
    /// ([`resolve_tolerating`]), else fail with it.
    fn go_past(&self, failure: Failure, passing: Passing) -> Result<(), Failure> {
        match self.tolerated {
            Some((tolerated, others)) if tolerated(failure.primary, &failure.error, passing) => {
                others.borrow_mut().push(failure);
                Ok(())
            }
            _ => Err(failure),
        }
    }

    /// `parsed_items`, the items of the unit `context`, with the slots and
    /// block items it declared, resolved: their shells, the type aliases
    /// the unit names, and the names the blocks around each derive of its
    /// items bind, by the derive's expansion in `sites`. `entering` holds
    /// the names the blocks around the derive the unit expands bind.
    fn resolve_unit(
        &self,
        context: &Context,
        parsed_items: Box<[rawr_runtime::item::Parsed]>,
        (slots, blocks): (&[Option<Slot>], &BlockItems),
        entering: BTreeMap<ImmutableString, resolved::Target>,
        sites: &[(source::Id, Span)],
    ) -> Result<kept::Resolved, Failure> {
        let (mut uses, mut types, _occupied) =
            self.resolve_unit_bindings(context, &parsed_items)?;
        let rest = || {
            // An expansion's blocks see what its item's blocks bind, as its
            // module does: serde's `__Visitor` of a body's `struct Entry`,
            // declared in the expansion's `const _` block, names `Entry`
            // (#1938).
            for (name, target) in &entering {
                if self.tables.declaration(&context.address(name)).is_none() {
                    types.insert(name.clone(), target.clone());
                }
            }
            let block_types =
                self.resolve_block_bindings(context, &parsed_items, blocks, &types, &mut uses)?;
            let mut around = Vec::new();
            for (expansion, derive) in sites {
                let Some(block) = rawr_resolve::block::innermost(&block_types, *derive) else {
                    continue;
                };
                let names = block
                    .iter()
                    .filter(|(name, target)| types.get(*name) != Some(*target))
                    .map(|(name, target)| (name.clone(), target.clone()))
                    .collect();
                around.push((*expansion, names));
            }
            let root = (context.source == self.entry_source).then(|| types.clone());
            // The host modules this unit's `use`s bind, by name: an imported
            // trait is one (`use freya::prelude::IntoElement;`). A crate
            // trait it imports is known by its name, never a host path.
            let modules = uses
                .iter()
                .flatten()
                .flat_map(|used| used.bindings.iter())
                .filter(|binding| {
                    matches!(
                        binding.target,
                        item::Import::Module | item::Import::ModuleItem { .. }
                    ) && !matches!(
                        self.resolve_path(
                            context,
                            &["self".into(), binding.name.text.clone()],
                            binding.name.span,
                            &mut BTreeSet::new(),
                        ),
                        Ok(Target::Trait(_))
                    )
                })
                .map(|binding| (binding.name.text.clone(), std_module(&binding.qualified)))
                .collect::<BTreeMap<_, _>>();
            let aliases = rawr_resolve::source_aliases(
                program::source::Id::from_index(context.source.index()),
                &types,
            );
            let mut shells = Vec::new();
            for (index, parsed) in parsed_items.into_vec().into_iter().enumerate() {
                let Some(slot) = &slots[index] else {
                    continue;
                };
                let types = parsed
                    .scope()
                    .and_then(|block| rawr_resolve::block::innermost(&block_types, block))
                    .unwrap_or(&types);
                // A block's items see the traits the blocks around them declare
                // or import, which the module's scope doesn't hold.
                let around = scope::Around {
                    blocks,
                    uses: &uses,
                    scope: parsed.scope(),
                };
                let parsed = {
                    let mut parsed = parsed;
                    qualify_opaque_bounds(&mut parsed, &modules);
                    write_renamed_modules(&mut parsed, &modules);
                    self.write_native_trait_objects(context, &mut parsed, &modules);
                    self.write_outside_paths(context, &mut parsed);
                    self.write_trait_names(context, &mut parsed, &around)
                        .map_err(|error| Failure {
                            primary: context.source,
                            secondary: None,
                            error,
                        })?;
                    parsed
                };
                // A function that binds a crate-source module's concrete item
                // binds nothing when rawr can't take the item's signature, as
                // when it can't lower its body (D1120.4): nothing calls it, and
                // interpreted code that reaches the item fails at its use. A
                // miss is asked for, as any signature's is.
                #[cfg(feature = "rust-import")]
                let unbound = binding_of(slot, &parsed).map(unbound);
                #[cfg(feature = "rust-import")]
                let shadowed = |root: &str| _occupied.contains_key(root);
                let resolve = |parsed| {
                    rawr_resolve::resolve_item(
                        slot.id,
                        program::source::Id::from_index(context.source.index()),
                        slot.key.clone(),
                        uses[index].clone(),
                        parsed,
                        types,
                        self.host,
                        #[cfg(feature = "rust-import")]
                        self.native.as_deref().map(|capture| {
                            capture
                                .at(program::source::Id::from_index(context.source.index()))
                                .with_shadowed(&shadowed)
                        }),
                    )
                };
                let resolved = resolve(parsed);
                #[cfg(feature = "rust-import")]
                let resolved = match (resolved, unbound) {
                    (Err(error), Some(unbound))
                        if !self.native.as_deref().is_some_and(|capture| {
                            capture.matches(
                                program::source::Id::from_index(context.source.index()),
                                &error,
                            )
                        }) =>
                    {
                        resolve(unbound)
                    }
                    // A miss in a binding's signature is asked for, and a pass
                    // that goes on past bindings (`resolve_tolerating`) goes on
                    // past this one too, as unbound: the unit's every binding
                    // that misses is asked for in one round (D1127.3).
                    (Err(error), Some(unbound)) => {
                        let restated = self.unresolved_type(context, &modules, error.clone());
                        let failure = Failure {
                            primary: context.source,
                            secondary: None,
                            error: restated,
                        };
                        match self.tolerated {
                            Some((tolerated, others))
                                if tolerated(failure.primary, &failure.error, Passing::Unit) =>
                            {
                                if let Some(capture) = self.native.as_deref() {
                                    capture.restate(
                                        program::source::Id::from_index(context.source.index()),
                                        &error,
                                        &failure.error,
                                    );
                                }
                                others.borrow_mut().push(failure);
                                resolve(unbound)
                            }
                            _ => Err(error),
                        }
                    }
                    (resolved, _) => resolved,
                };
                let shell = resolved.map_err(|error| {
                    let restated = self.unresolved_type(context, &modules, error.clone());
                    #[cfg(feature = "rust-import")]
                    if let Some(capture) = self.native.as_deref() {
                        capture.restate(
                            program::source::Id::from_index(context.source.index()),
                            &error,
                            &restated,
                        );
                    }
                    Failure {
                        primary: context.source,
                        secondary: None,
                        error: restated,
                    }
                })?;
                shells.push(shell);
            }
            Ok(kept::Resolved {
                entering,
                sites: sites.to_vec(),
                shells,
                aliases,
                around,
                root,
                rest: std::sync::Arc::new(tables::Reads::default()),
            })
        };
        // What a kept unit's resolution reads besides binding its module's
        // `use`s: one whose other reads alone find otherwise binds them
        // again (`Resolver::rebound`, D1167.2).
        let (resolved, rest) = match self.kept {
            Some(_) => self.tables.recorded(rest),
            None => (rest(), tables::Reads::default()),
        };
        resolved.map(|resolved| kept::Resolved {
            rest: std::sync::Arc::new(rest),
            ..resolved
        })
    }

    /// Each recorded instance, by the path native code's call names its
    /// function or method by, its types read in the crate root's names
    /// (D869); the template that path names is found where instances are
    /// compiled. One whose function is gone, or whose types rawr can't
    /// write, has no instance: its function was changed since the record,
    /// so native code is built again and records it anew.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    fn resolve_natives(
        &self,
        root: Option<&BTreeMap<ImmutableString, resolved::Target>>,
    ) -> Result<Vec<rawr_resolve::record::Native>, Failure> {
        let Some(root) = root else {
            return Ok(Vec::new());
        };
        let source = program::source::Id::from_index(self.entry_source.index());
        let Some(krate) = self
            .tables
            .packages()
            .iter()
            .find(|package| package.name() == self.package.as_str())
            .and_then(|package| package.rust_crate())
        else {
            return Ok(Vec::new());
        };
        let mut natives = Vec::new();
        for instance in &self.natives {
            let mut types = Vec::new();
            for written in &instance.types {
                let Some(parsed) = rawr_resolve::record::written(written, krate) else {
                    break;
                };
                let ty = type_ref::resolve(
                    parsed,
                    root,
                    self.host,
                    self.native.as_deref().map(|capture| capture.at(source)),
                )
                .map_err(|error| Failure {
                    primary: self.entry_source,
                    secondary: None,
                    error,
                })?;
                types.push(ty);
            }
            if types.len() == instance.types.len() {
                natives.push(rawr_resolve::record::Native {
                    path: instance.path.as_str().into(),
                    types: types.into_boxed_slice(),
                    key: crate::instances::key(&instance.name).into(),
                });
            }
        }
        Ok(natives)
    }

    /// Resolve each type alias's target in the module that declares it.
    /// An alias may name one another module declares, so the modules
    /// resolve theirs until every alias has its target or none more does.
    fn resolve_aliases(&mut self) -> Result<(), Failure> {
        let units = std::mem::take(&mut self.units);
        let resolved = self.resolve_aliases_of(&units);
        self.units = units;
        resolved
    }

    /// [`Self::resolve_aliases`] of `units`, each one's items read where
    /// it holds them (#1850).
    fn resolve_aliases_of(&mut self, units: &[Unit]) -> Result<(), Failure> {
        let declares = |unit: &Unit| {
            unit.parsed
                .items()
                .iter()
                .any(|parsed| matches!(parsed, rawr_runtime::item::Parsed::TypeAlias(_)))
        };
        if !units.iter().any(declares) {
            return Ok(());
        }
        loop {
            let mut resolved = false;
            let mut first = None;
            for unit in units.iter().filter(|unit| declares(unit)) {
                let context = &unit.context;
                let items = unit.parsed.items();
                let (_, mut types, _) = self.resolve_unit_bindings(context, items)?;
                let before = items
                    .iter()
                    .filter(|parsed| {
                        matches!(parsed, rawr_runtime::item::Parsed::TypeAlias(alias)
                            if matches!(types.get(&alias.name.text),
                                Some(resolved::Target::Alias(resolved::Alias { target: None, .. }))))
                    })
                    .count();
                let error = rawr_resolve::resolve_aliases(items, &mut types, self.host);
                for parsed in items {
                    let rawr_runtime::item::Parsed::TypeAlias(alias) = parsed else {
                        continue;
                    };
                    let Some(resolved::Target::Alias(done)) = types.get(&alias.name.text) else {
                        continue;
                    };
                    if done.target.is_none() {
                        continue;
                    }
                    if let Some(declaration) = self
                        .tables
                        .declaration_mut(&context.address(&alias.name.text))
                        && matches!(
                            declaration.target,
                            Target::Type(resolved::Target::Alias(resolved::Alias {
                                target: None,
                                ..
                            }))
                        )
                    {
                        declaration.target = Target::Type(resolved::Target::Alias(done.clone()));
                        resolved = true;
                    }
                }
                if let Some(error) = error
                    && first.is_none()
                    && before > 0
                {
                    first = Some(Failure {
                        primary: context.source,
                        secondary: None,
                        error,
                    });
                }
            }
            match first {
                None => return Ok(()),
                Some(failure) if !resolved => return Err(failure),
                Some(_) => {}
            }
        }
    }

    /// Whether each restricted visibility's path names an ancestor of the
    /// module its item is declared in, as rustc requires of `pub(in ..)`.
    fn validate_restrictions(&self) -> Result<(), Failure> {
        for unit in &self.units {
            for parsed in unit.parsed.items() {
                for visibility in visibilities(parsed) {
                    self.validate_restriction(&unit.context, visibility)
                        .map_err(|error| Failure {
                            primary: unit.context.source,
                            secondary: None,
                            error,
                        })?;
                }
            }
        }
        Ok(())
    }

    /// rustc's E0433 for a restriction's path through a module that doesn't
    /// exist or above the crate root, and its E0742 for one to a module that
    /// is no ancestor.
    fn validate_restriction(
        &self,
        context: &Context,
        visibility: &rawr_runtime::item::Visibility,
    ) -> Result<(), Error> {
        let module = context.namespace.modules();
        // A crate module's restriction names its own crate's modules, which
        // rustc checked there: its program module stands for one of them.
        if module
            .first()
            .is_some_and(|first| rawr_runtime::naming::is_name(first))
        {
            return Ok(());
        }
        let (Some(restricted), Some(path)) = (
            visibility.restricted(module),
            visibility.restriction.as_deref(),
        ) else {
            return Ok(());
        };
        let scope = match restricted {
            rawr_runtime::item::Restricted::AboveRoot(segment) => {
                let within = std::iter::once("crate")
                    .chain(module.iter().map(ImmutableString::as_str))
                    .collect::<Vec<_>>()
                    .join("::");
                return Err(Error::StdPath {
                    code: "E0433",
                    message: format!("too many leading `super` keywords within `{within}`").into(),
                    label: Some("this `super` would go above the crate root".into()),
                    note: None,
                    reference: segment.span,
                });
            }
            rawr_runtime::item::Restricted::Module(scope) => scope,
        };
        if module.starts_with(&scope) {
            return Ok(());
        }
        // The first segment that names no module, from where the path
        // starts.
        let mut at = match path[0].text.as_str() {
            "crate" => Vec::new(),
            _ => module.to_vec(),
        };
        for (index, segment) in path.iter().enumerate() {
            match segment.text.as_str() {
                "crate" | "self" if index == 0 => continue,
                "super" => {
                    at.pop();
                    continue;
                }
                _ => {}
            }
            let address = Address {
                package: context.namespace.package().clone(),
                modules: at.clone().into_boxed_slice(),
                name: segment.text.clone(),
            };
            let declared = self.tables.declaration(&address);
            if !matches!(
                declared.map(|declared| &declared.target),
                Some(Target::Module)
            ) {
                let parent = path[index - 1].text.as_str();
                let label = match declared {
                    Some(declaration) => format!(
                        "expected type, found {} `{}` in `{parent}`",
                        self.private_kind(&declaration.target).noun(),
                        segment.text
                    ),
                    None if parent == "crate" => {
                        format!("could not find `{}` in the crate root", segment.text)
                    }
                    None => format!("could not find `{}` in `{parent}`", segment.text),
                };
                return Err(Error::StdPath {
                    code: "E0433",
                    message: format!("cannot find `{}` in `{parent}`", segment.text).into(),
                    label: Some(label.into()),
                    note: None,
                    reference: segment.span,
                });
            }
            at.push(segment.text.clone());
        }
        let last = path.last().expect("a restriction's path has a segment");
        Err(Error::StdPath {
            code: "E0742",
            message: "visibilities can only be restricted to ancestor modules".into(),
            label: None,
            note: None,
            reference: Span::new(path[0].span.start(), last.span.end()),
        })
    }

    /// A re-export that fails goes on past as a unit does
    /// ([`resolve_tolerating`]), so one pass finds every one that fails,
    /// as rustc's E0432 marks each.
    fn validate_exports(&self) -> Result<(), Failure> {
        for (address, export) in self.tables.exports() {
            if let Err(failure) =
                self.validated(address, export, || self.validate_export(address, export))
            {
                self.go_past(failure, Passing::Path)?;
            }
        }
        Ok(())
    }

    /// Whether the re-export `export` at `address` names an item or a
    /// variant, as `pub use` may.
    fn validate_export(&self, address: &Address, export: &Export) -> Result<(), Failure> {
        // `pub use self::Kind::Secondary;` re-exports a variant.
        let (context, path) = self.origin(&export.context, &export.path);
        if self.variant(&context, &path).is_some() {
            return Ok(());
        }
        let mut active = BTreeSet::new();
        active.insert(address.clone());
        match self.resolve_any_path(&export.context, &export.path, export.span, &mut active) {
            Ok(_) => {}
            // A glob re-exports each of its names on its own, as rustc's
            // never fails for one of them: a name whose target rawr can't
            // name, as an alias of a std trait's object no header declares,
            // fails where a path names it (D1120.4, D1142.3). A name that
            // misses is still the import's miss.
            Err(failure)
                if export.glob && !matches!(failure.error, Error::UnknownImport { .. }) =>
            {
                return Ok(());
            }
            Err(failure) => return Err(failure),
        }
        // A re-export reaches no further than what it re-exports: rustc's
        // E0364.
        if let Some((address, declaration)) = self.declared_at(&context, &path)
            && !export.reach.within(&declaration.reach)
        {
            let name = &address.name;
            let message = match &declaration.reach {
                rawr_resolve::Reach::Within(module) if module.modules().is_empty() => {
                    format!("`{name}` is only public within the crate, and cannot be re-exported outside")
                }
                _ => format!("`{name}` is private, and cannot be re-exported"),
            };
            return Err(Failure {
                primary: export.source,
                secondary: None,
                error: Error::StdPath {
                    code: "E0364",
                    message: message.into(),
                    label: None,
                    note: Some(
                        format!("consider marking `{name}` as `pub` in the imported module").into(),
                    ),
                    reference: export.written,
                },
            });
        }
        Ok(())
    }

    /// The crate declaration `path` names from `origin`, where no import
    /// is on the way (`Resolver::origin`), with its address.
    fn declared_at(
        &self,
        origin: &Context,
        path: &[ImmutableString],
    ) -> Option<(Address, &Declaration)> {
        let (name, prefix) = path.split_last()?;
        let modules = match prefix {
            [] => origin.namespace.modules().to_vec(),
            _ => self.local_glob_module(origin, prefix)?,
        };
        let address = Address {
            package: origin.namespace.package().clone(),
            modules: modules.into_boxed_slice(),
            name: name.clone(),
        };
        let declaration = self.tables.declaration(&address)?;
        Some((address, declaration))
    }

    /// The names a glob import (`use dep::module::*;`) binds: every name
    /// of that module this unit sees that no declaration or explicit import
    /// of this unit already binds.
    fn glob_paths(
        &self,
        context: &Context,
        parsed: &rawr_runtime::item::Use,
        bound: &Bound,
    ) -> Result<Vec<UsePath>, Failure> {
        let rawr_runtime::item::UseTree::Glob { prefix, span } = &parsed.tree else {
            return Ok(Vec::new());
        };
        let segments = path_segments(prefix);
        let segments = parsed
            .header
            .scope
            .and_then(|block| self.in_blocks(context, &segments, block))
            .unwrap_or(segments);
        let Some(segments) = self.glob_prefix(context, segments) else {
            return Ok(Vec::new());
        };
        let module: ImmutableString = segments.join("::").into();
        let Some(names) = self.glob_names(context, &segments) else {
            // rustc stops at a first segment that names no crate or module.
            let error = match prefix.segments.first() {
                Some(root) if self.unresolved_root(context, &root.name.text) => {
                    Error::UnknownImport {
                        path: root.name.text.clone(),
                        reference: root.name.span,
                        missing: Unresolved::Unlinked,
                    }
                }
                // A std module std doesn't have is marked at the segment
                // that misses, as rustc marks a group's prefix.
                _ => match rawr_resolve::std_path::import(&module, prefix.span) {
                    Err(Error::UnknownImport {
                        path,
                        missing: Unresolved::Item { module, .. } | Unresolved::Module(module),
                        ..
                    }) => Error::UnknownImport {
                        reference: prefix
                            .segments
                            .get(path.split("::").count() - 1)
                            .map_or(*span, |segment| segment.name.span),
                        path,
                        missing: Unresolved::Module(module),
                    },
                    Err(error) => error,
                    Ok(_) => Error::UnknownImport {
                        path: module,
                        reference: *span,
                        missing: Unresolved::Path,
                    },
                },
            };
            return Err(Failure {
                primary: context.source,
                secondary: None,
                error,
            });
        };
        Ok(names
            .into_iter()
            .filter(|name| {
                item::Namespace::Both
                    .sides()
                    .iter()
                    .any(|side| !bound.contains_key(&(name.clone(), *side)))
            })
            .map(|name| {
                let path = self.crate_source_globbed(context, &segments, name.clone());
                (
                    rawr_runtime::item::Name {
                        span: *span,
                        text: name,
                    },
                    path.into_boxed_slice(),
                )
            })
            .collect())
    }

    /// The prefix a glob import written `segments` in `context` names:
    /// in a crate-source module, a prefix through `crate`, `super` or
    /// `self` names its own crate's module by its path from the program's
    /// `crate`, never the program root (D1167.6), so its glob reads only
    /// that module's names.
    /// `None` when the program holds no module of the crate there: the
    /// native module, which the crate-source route reaches, is no module
    /// of the program, and the glob binds nothing of it.
    fn glob_prefix(
        &self,
        context: &Context,
        segments: Box<[ImmutableString]>,
    ) -> Option<Box<[ImmutableString]>> {
        let segments = self
            .crate_source_start(context, &segments)
            .map_or(segments, Vec::into_boxed_slice);
        match self.own_crate_module(context, through_self(&segments)) {
            None => Some(segments),
            Some(own) => own.map(Vec::into_boxed_slice),
        }
    }

    /// Every name a glob import of `segments` reaches from `context`: a
    /// crate enum's variants (`use Shape::*;`) or std `Ordering`'s; the
    /// names a module of this crate binds that `context` sees (`use
    /// rawr_resolve::*;`); or a std or crate module's names. `None` when the
    /// prefix names none of these.
    fn names_of_glob(
        &self,
        context: &Context,
        segments: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let module: ImmutableString = segments.join("::").into();
        if let Some((definition, _)) = self.script_enum(context, segments) {
            return self
                .tables
                .variants(&definition)
                .map(<[ImmutableString]>::to_vec);
        }
        if rawr_resolve::std_ordering(&self.through_use(context, segments)) {
            return Some(
                rawr_resolve::ORDERING_VARIANTS
                    .iter()
                    .map(|name| ImmutableString::from(*name))
                    .collect(),
            );
        }
        if let Some(variants) = self
            .host
            .enum_variants(&rawr_resolve::std_reexport(&module, self.host))
        {
            return Some(variants);
        }
        if let Some(modules) = self.local_glob_module(context, segments) {
            return Some(self.module_names(context, &modules));
        }
        // `use std::collections::*;`: every name of that std module.
        if let Some(names) = rawr_resolve::std_path::glob(&module) {
            return Some(names);
        }
        matches!(
            self.host.entry(&module),
            Some(host::Entry::Module | host::Entry::ModuleItem(_))
        )
        .then(|| self.host.children(&module))
    }

    /// The names the crate module `modules` binds that `context` sees, as a
    /// glob import of it reaches them: its public items and re-exports,
    /// and, from inside it, its private items and imports too.
    fn module_names(&self, context: &Context, modules: &[ImmutableString]) -> Vec<ImmutableString> {
        // A crate-source module is inside the program module of each of
        // its crate module's ancestors, as its crate module is.
        let inside = context.namespace.modules().starts_with(modules)
            || matches!((modules, context.namespace.modules()), ([ancestor], [here, ..])
                if self.tables.crate_source_descends(context.package, here, ancestor));
        let package = context.namespace.package();
        let mut names = self
            .tables
            .declared_names(package, modules)
            .filter(|(_, reach)| self.reaches(reach, context))
            .map(|(name, _)| name)
            .chain(self.tables.exported_names(package, modules))
            .cloned()
            .collect::<BTreeSet<_>>();
        // A glob from outside the module never asks its private imports.
        if inside {
            names.extend(
                self.tables
                    .aliased_names(package, modules)
                    .chain(self.tables.globbed_names(package, modules))
                    .cloned(),
            );
        }
        names.into_iter().collect()
    }

    /// Where a path of this crate's names its item: through each `use` or
    /// glob import that binds it, to the path that import names
    /// (`rawr_resolve::Circle` after the root's `use Shape::*;` is `Shape::Circle`
    /// in the root).
    fn origin(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> (Context, Box<[ImmutableString]>) {
        let mut context = context.clone();
        let mut path: Box<[ImmutableString]> = path.into();
        // Each step follows a distinct import, so a cycle ends the walk
        // after as many steps as there are imports.
        let mut steps = 0..=self.tables.imports();
        loop {
            if steps.next().is_none() {
                self.tables.walked_imports();
                break;
            }
            if let Some(import) = self.path_import(&context, &path) {
                context = import.context.clone();
                path = import.path.clone();
                continue;
            }
            // `keyboard::key` after `use iced::keyboard;`: the crate path
            // the first name's `use` starts it at (`crate_alias`).
            if let Some((_, alias)) = self.crate_alias(&context, &path) {
                path = alias.path.iter().chain(&path[1..]).cloned().collect();
                context = alias.context.clone();
                continue;
            }
            // `crate::core::Length::Fill` after the root's `use
            // iced_winit::core;`: the path through the `use` that binds a
            // segment on the way, as rustc resolves each segment in turn
            // (#2698).
            // In a crate module's program module, `crate::core` is the
            // `use` of that crate's root, whose program module is a sibling
            // (`crate_source_sibling`), never the program's own root.
            let through = (2..path.len()).rev().find_map(|length| {
                let prefix = &path[..length];
                let import = self.path_import(&context, prefix).or_else(|| {
                    let sibling = self.crate_source_sibling(&context, prefix)?;
                    self.path_import(&context, &sibling)
                })?;
                Some((import, length))
            });
            let Some((import, length)) = through else {
                break;
            };
            path = import.path.iter().chain(&path[length..]).cloned().collect();
            context = import.context.clone();
        }
        (context, path)
    }

    /// The `use` or glob import that binds the item `path` names in a
    /// module of this crate, when no declaration there does.
    fn path_import(&self, context: &Context, path: &[ImmutableString]) -> Option<&Export> {
        let (name, prefix) = path.split_last()?;
        let modules = match self.own_crate_module(context, prefix) {
            // Its own crate's module, by its path from the program's
            // `crate`, which an address's modules start after.
            Some(own) => {
                let own = own?;
                match own.split_first() {
                    Some((first, rest)) if first == "crate" => rest.to_vec(),
                    _ => own,
                }
            }
            None => self.local_glob_module(context, prefix)?,
        };
        let address = Address {
            package: context.namespace.package().clone(),
            modules: modules.into_boxed_slice(),
            name: name.clone(),
        };
        if self.tables.declaration(&address).is_some() {
            return None;
        }
        self.tables
            .export(&address)
            .or_else(|| self.tables.alias(&address))
            .or_else(|| self.tables.glob(&address))
    }

    /// The variant `path` names from `context`, after [`Self::origin`]:
    /// `Shape::Circle` of an enum of this crate, which `rawr_resolve::Circle`
    /// reaches through the parent's import, std's `Ordering::Less`, or a
    /// crate enum's, as `iced::Alignment::Center` or the re-exported
    /// `iced::Center`.
    fn variant(&self, context: &Context, path: &[ImmutableString]) -> Option<item::Import> {
        let (last, prefix) = path.split_last()?;
        let Some((definition, identity)) = self.script_enum(context, prefix) else {
            if rawr_resolve::std_ordering(&self.through_use(context, prefix))
                && rawr_resolve::ORDERING_VARIANTS.contains(&last.as_str())
            {
                return Some(item::Import::OrderingVariant);
            }
            // A crate enum's variant a crate-source module names through
            // its own paths, as iced's `pub use Length::Fill` after `use
            // crate::core::Length` and `use iced_winit::core`, is the
            // variant at the program's spelling of that path, which a
            // whole-crate re-export leads to (#2698).
            let spelled = self.crate_source_spelled(context, path);
            return std::iter::once(path.to_vec())
                .chain(spelled)
                .find_map(|path| {
                    self.host
                        .enum_variant(&rawr_resolve::std_reexport(&path.join("::"), self.host))
                })
                .map(|owner| item::Import::HostVariant { owner });
        };
        self.tables
            .variants(&definition)
            .is_some_and(|variants| variants.contains(last))
            .then_some(item::Import::Variant {
                definition,
                identity,
            })
    }

    /// The crate enum a `use` prefix names, as `Shape`, `shapes::Shape` or
    /// `rawr_resolve::Shape`, or a name another `use` of this module imported.
    fn script_enum(
        &self,
        context: &Context,
        prefix: &[ImmutableString],
    ) -> Option<(type_def::Id, type_def::Identity)> {
        let target = match prefix {
            [] => return None,
            [name] => match self.tables.declaration(&context.address(name)) {
                Some(declaration) => declaration.target.clone(),
                None => {
                    let address = context.address(name);
                    let alias = self
                        .through_alias(&address)
                        .or_else(|| self.tables.glob(&address))?;
                    if alias.path.len() < 2 {
                        return None;
                    }
                    let mut active = BTreeSet::new();
                    self.resolve_any_path(&alias.context, &alias.path, alias.span, &mut active)
                        .ok()?
                }
            },
            _ => {
                if !self.is_script_path(context, prefix) {
                    return None;
                }
                let mut active = BTreeSet::new();
                self.resolve_any_path(context, prefix, Span::NONE, &mut active)
                    .ok()?
            }
        };
        match target {
            Target::Type(resolved::Target::Script {
                definition,
                identity,
            }) if self.tables.variants(&definition).is_some() => Some((definition, identity)),
            _ => None,
        }
    }

    /// The program module of its own crate a crate-source module's path
    /// through `crate`, `super` or `self` names, `None` within when the
    /// program holds no module of the crate there, as for a native one,
    /// which the crate-source route reaches: a crate's code names
    /// its own crate's modules, never the program root's names (D1167.6).
    /// `None` for a path of any other module, or one that starts at the
    /// program's crate-source module by its name.
    fn own_crate_module(
        &self,
        context: &Context,
        segments: &[ImmutableString],
    ) -> Option<Option<Vec<ImmutableString>>> {
        let [module] = context.namespace.modules() else {
            return None;
        };
        let first = segments.first()?;
        let program_path = first == "crate"
            && segments
                .get(1)
                .is_some_and(|next| rawr_runtime::naming::is_name(next));
        if !rawr_runtime::naming::is_name(module) || program_path {
            return None;
        }
        match first.as_str() {
            "crate" | "super" => Some(self.crate_source_sibling(context, segments)),
            // `self::a` is the child the crate module declares, or the
            // program module itself.
            "self" => self.crate_source_sibling(context, segments).map(Some),
            _ => None,
        }
    }

    /// The modules of this crate a glob import's prefix names: `super`,
    /// `rawr_resolve::super`, `crate`, `crate::a`, `self::a` or a child module.
    fn local_glob_module(
        &self,
        context: &Context,
        segments: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let segments = through_self(segments);
        let first = segments.first()?;
        let modules = context.namespace.modules();
        let supers = segments
            .iter()
            .take_while(|segment| *segment == "super")
            .count();
        let mut absolute = Vec::new();
        if supers > 0 {
            absolute.extend_from_slice(&modules[..modules.len().checked_sub(supers)?]);
            absolute.extend_from_slice(&segments[supers..]);
        } else if first == "crate" {
            absolute.extend_from_slice(&segments[1..]);
        } else if first == "self" {
            absolute.extend_from_slice(modules);
            absolute.extend_from_slice(&segments[1..]);
        } else if self.is_child_module(context, first) {
            absolute.extend_from_slice(modules);
            absolute.extend_from_slice(segments);
        } else {
            return None;
        }
        Some(absolute)
    }

    fn resolve_unit_bindings(
        &self,
        context: &Context,
        parsed_items: &[rawr_runtime::item::Parsed],
    ) -> Result<UnitBindings, Failure> {
        let mut occupied = BTreeMap::<ImmutableString, (source::Id, Span)>::new();
        let mut types = BTreeMap::new();

        // A module is in Rust's type namespace: a function or value of its
        // name may be imported beside it (`mod circle;` and
        // `use circle::circle;`).
        let mut modules = BTreeMap::<ImmutableString, (source::Id, Span)>::new();
        // Each name bound in each of Rust's namespaces, which an import of
        // that name in that namespace collides with, and whether an import
        // bound it: two imports are rustc's E0252.
        let mut bound = Bound::new();
        let declared = self
            .tables
            .declared_in(context.namespace.package(), context.namespace.modules());
        for (address, declaration) in declared {
            let namespace = match declaration.target {
                Target::Module | Target::Trait(_) => item::Namespace::Type,
                Target::Item(_) => item::Namespace::Value,
                _ => item::Namespace::Both,
            };
            for side in namespace.sides() {
                bound.insert(
                    (address.name.clone(), *side),
                    (declaration.source, declaration.span, None),
                );
            }
            if matches!(declaration.target, Target::Module) {
                modules.insert(address.name.clone(), (declaration.source, declaration.span));
                continue;
            }
            occupied.insert(address.name.clone(), (declaration.source, declaration.span));
            if let Target::Type(target) = &declaration.target {
                types.insert(address.name.clone(), target.clone());
            }
        }

        self.resolve_qualified_header_types(
            context,
            parsed_items,
            HeaderPaths::Module,
            &mut types,
        )?;
        let mut uses = vec![None; parsed_items.len()];

        let members = (0..parsed_items.len())
            .filter(|index| parsed_items[*index].scope().is_none())
            .collect::<Vec<_>>();
        let mut names = pieced::Names {
            types,
            bound,
            occupied,
        };
        self.bind_module_uses(context, parsed_items, &members, &mut names, &mut uses)?;
        let pieced::Names {
            mut types,
            mut occupied,
            ..
        } = names;
        rawr_resolve::module_header_types(parsed_items, &uses, self.host, &mut types);
        for (name, declaration) in modules {
            occupied.entry(name).or_insert(declaration);
        }
        Ok((uses, types, occupied))
    }

    /// Each derive's expansion with the source of its item and the span of
    /// the derive there.
    fn derive_sites(&self) -> BTreeMap<source::Id, (source::Id, Span)> {
        // Each source no derive expands, by its identity: the first of
        // each, read by an index rather than a walk per expansion.
        let mut items = BTreeMap::new();
        for (index, evidence) in self.evidence.iter().enumerate() {
            if evidence.origin().is_none() {
                items.entry(evidence.identity()).or_insert(index);
            }
        }
        self.evidence
            .iter()
            .enumerate()
            .filter_map(|(index, evidence)| {
                let origin = evidence.origin()?;
                let item = *items.get(origin.source().identity())?;
                Some((
                    source::Id::from_index(index),
                    (source::Id::from_index(item), origin.span()),
                ))
            })
            .collect()
    }

    /// Bind the names the `use`s among `members`, by their indices among
    /// `parsed_items`, import into the scope `scope` (`None` for the
    /// module), whose names so far are `names`.
    fn bind_uses(
        &self,
        context: &Context,
        parsed_items: &[rawr_runtime::item::Parsed],
        members: &[usize],
        scope: Option<Span>,
        names: &mut pieced::Names,
        uses: &mut [Option<item::Use>],
    ) -> Result<(), Failure> {
        let pieced::Names {
            types,
            bound,
            occupied,
        } = names;
        // Explicit imports first: a name they or a declaration bind shadows
        // the same name from a glob import, as in Rust.
        let glob = |parsed: &rawr_runtime::item::Parsed| {
            matches!(parsed, rawr_runtime::item::Parsed::Use(used)
                if matches!(used.tree, rawr_runtime::item::UseTree::Glob { .. }))
        };
        let mut order = members.to_vec();
        order.sort_by_key(|index| glob(&parsed_items[*index]));
        // The members of the first `use` that name nothing, by its span: a
        // group's hoisted paths share it. rustc reports them in one error.
        let mut unresolved: Option<(Span, Failure)> = None;
        for index in order {
            let rawr_runtime::item::Parsed::Use(parsed) = &parsed_items[index] else {
                continue;
            };
            if unresolved
                .as_ref()
                .is_some_and(|(span, ..)| *span != parsed.span)
            {
                continue;
            }
            let mut bindings = Vec::new();
            let mut traits = Vec::new();

            let globbed = self.glob_paths(context, parsed, bound)?;
            for (name, path) in use_paths(parsed).into_iter().chain(globbed) {
                let path = scope
                    .and_then(|block| self.in_blocks(context, &path, block))
                    .unwrap_or(path);
                // The crate's path as the import writes it, before it is
                // routed into a program module that stands for a crate
                // module: where the facades hold the crate's macro of the
                // name (`macro_beside`).
                let crate_path = path.join("::");
                let path = self
                    .crate_source_start(context, &path)
                    .map_or(path, Vec::into_boxed_slice);
                let module_only = parsed.binds_module_only(&name);
                // A crate item the program names through another module's
                // re-export, whose declaring module runs from source, is
                // that module's item: one item, whichever path names it
                // (D1152.5). The route is the item's namespace alone: a
                // module the path also names stays bound by the path, and
                // the routed function binds beside it, as
                // `iced::widget::container` is iced_widget's module
                // `container` and `helpers`'s function `container`.
                let routed = self
                    .tables
                    .crate_source_route(context.package, &path)
                    .and_then(|routed| {
                        let target = self
                            .resolve_path(context, &routed, name.span, &mut BTreeSet::new())
                            .ok()?;
                        Some((routed, target))
                    });
                let (path, routed_beside) = match routed {
                    Some((routed, Target::Item(key)))
                        if !module_only && self.names_module(context, &path) =>
                    {
                        (path, Some((key, routed.join("::").into())))
                    }
                    // `use crate::picked::{self, Mark};` binds the module
                    // `picked` alone, never the function of its name the
                    // route reaches, as iced_widget's `helpers` binds the
                    // module `button` beside its own `fn button`.
                    Some((_, Target::Item(_))) if module_only => (path, None),
                    Some((routed, _)) => (routed.into_boxed_slice(), None),
                    None => (path, None),
                };
                // `use ::image::ColorType;` names the crate `image`, never a
                // module of this crate or one another `use` brought in.
                if parsed.global() {
                    self.reject_local_global(
                        context,
                        &path,
                        rawr_resolve::prefix_span(&parsed.tree),
                    )?;
                }
                // `use keyboard::key;` after `use iced::keyboard;`: a path
                // through a library module this unit imported, as Rust's
                // paths start at a name in scope.
                let path = match path.split_first() {
                    Some((first, rest)) if !rest.is_empty() && !parsed.global() => uses
                        .iter()
                        .flatten()
                        .filter(|used| sees(used.header.scope, scope))
                        .flat_map(|used: &item::Use| used.bindings.iter())
                        .find(|binding| {
                            binding.name.text == *first
                                && matches!(
                                    binding.target,
                                    item::Import::Module | item::Import::ModuleItem { .. }
                                )
                                && self.host.entry(&binding.qualified).is_some()
                        })
                        .map_or(path.clone(), |binding| {
                            binding
                                .qualified
                                .split("::")
                                .map(ImmutableString::from)
                                .chain(rest.iter().cloned())
                                .collect()
                        }),
                    _ => path,
                };
                let (origin_context, origin_path) = self.origin(context, &path);
                let variant = self.variant(&origin_context, &origin_path);
                // A std or crate path another module's import names, as
                // `use rawr_resolve::*;` reaches the root's `use
                // std::collections::HashMap;`, is spelled as that import
                // spells it.
                // A path a crate module's import starts at another crate,
                // as iced_widget's root writes `pub use iced_renderer::core;`,
                // names that crate as the program does, through its hidden
                // dependency (`__rawr_source_iced_renderer`): the crate's own
                // name is no path the build holds.
                let externed = self.crate_source_extern(&origin_context, &origin_path);
                let spelled: &[ImmutableString] =
                    if self.is_script_path(&origin_context, &origin_path) {
                        &path
                    } else {
                        externed.as_deref().unwrap_or(&origin_path)
                    };
                // A crate's derive macro and nothing else at its path, as
                // `use serde::Deserialize;`.
                // A dependency's macro the facades hold no item at, as `use
                // rust_decimal_macros::dec;` names a proc macro, is bound in
                // the macro namespace for rustc to expand its calls. Against
                // native code's retained facades, a path they miss is a miss
                // first: preparation demands it, and binds it as a macro
                // only when the crate holds no item there. One rustc
                // resolved as a macro before stays one.
                let variant = variant.or_else(|| {
                    let qualified = rawr_resolve::std_reexport(&spelled.join("::"), self.host);
                    // An item of a program module that stands for a crate
                    // module, as its generic type alias, which no facade
                    // holds, is that item.
                    let program = self
                        .crate_source_path(context, &path)
                        .is_some_and(|mapped| {
                            self.resolve_path(context, &mapped, name.span, &mut BTreeSet::new())
                                .is_ok()
                        });
                    if program || self.host.entry(&qualified).is_some() {
                        None
                    } else if self.host.derive_macro(&qualified) {
                        Some(item::Import::Derive)
                    } else if self.missed_macro_use(context, &qualified) {
                        None
                    } else {
                        self.tables
                            .prelude()
                            .is_some_and(|prelude| prelude.crate_macro(self.host, &qualified))
                            .then_some(item::Import::CrateMacro)
                    }
                });
                let mut variant = variant;
                let target = match variant {
                    Some(_) => Target::Module,
                    None => {
                        let mut active = BTreeSet::new();
                        match self.resolve_any_path(context, &path, name.span, &mut active) {
                            Ok(target) => target,
                            // A crate's generic function no facade holds,
                            // which the crates' index names, is that
                            // function: it runs from its source whatever
                            // declared it (D1186.2).
                            Err(failure)
                                if matches!(failure.error, Error::UnknownImport { .. })
                                    && self.crate_source_function(context, spelled) =>
                            {
                                variant = Some(item::Import::CrateSource);
                                Target::Module
                            }
                            // A module opened for its prepared items alone
                            // binds only what its bindings name (D1120.5): an
                            // import that resolves to nothing the program
                            // reaches binds nothing there.
                            Err(_) if self.prepared_module(context) => continue,
                            // A glob binds each of its names on its own, as
                            // rustc's never fails for one of them: a name
                            // whose target rawr can't name, as an alias of a
                            // std trait's object no header declares, fails
                            // where a path names it (D1120.4, D1142.3). A
                            // name that misses is still the import's miss.
                            Err(failure)
                                if glob(&parsed_items[index])
                                    && !matches!(failure.error, Error::UnknownImport { .. }) =>
                            {
                                continue;
                            }
                            Err(failure) => {
                                #[cfg(feature = "rust-import")]
                                let missed = failure.error.clone();
                                let failure = self.unresolved_use(
                                    context,
                                    &parsed.tree,
                                    &path,
                                    name.span,
                                    failure,
                                );
                                let error = rawr_resolve::whole_import(failure.error, &parsed.tree);
                                // A miss against the retained facades stays
                                // the miss of the import rustc's E0432 marks.
                                #[cfg(feature = "rust-import")]
                                if let Some(capture) = self.native.as_deref() {
                                    capture.restate(
                                        program::source::Id::from_index(context.source.index()),
                                        &missed,
                                        &error,
                                    );
                                }
                                if !matches!(error, Error::UnknownImport { .. }) {
                                    return Err(Failure { error, ..failure });
                                }
                                unresolved = Some(match unresolved.take() {
                                    Some((span, first)) => (
                                        span,
                                        Failure {
                                            error: first.error.with_unknown_import(error),
                                            ..first
                                        },
                                    ),
                                    None => (parsed.span, Failure { error, ..failure }),
                                });
                                continue;
                            }
                        }
                    }
                };
                // `use crate::picked::{self, Mark};` in a program module that
                // declares the function `picked`, as iced_widget's `helpers`
                // beside `fn button`, binds the crate's module alone: the
                // path names it from the crate's root, never the function.
                let module_spelled = match target {
                    Target::Item(_) | Target::HostItem { .. } if module_only => {
                        self.crate_module_spelled(context, &path)
                    }
                    _ => None,
                };
                let target = if module_spelled.is_some() {
                    Target::Module
                } else {
                    target
                };
                // A glob's name is shadowed by the one a declaration or an
                // explicit import binds in its namespace, as in Rust: `use
                // m::badge;` beside `use m::badge::*;` keeps the glob's
                // function `badge`.
                let namespace = variant
                    .as_ref()
                    .map_or_else(|| target.namespace(), item::Import::namespace);
                if glob(&parsed_items[index])
                    && namespace
                        .sides()
                        .iter()
                        .any(|side| bound.contains_key(&(name.text.clone(), *side)))
                {
                    continue;
                }
                // An item of a `.rs` module keeps its crate spelling. A Rust
                // type another module of this crate imported, named through
                // that import (`use crate::Preset;` after the root's `use
                // preset::Preset;`), keeps the type's own spelling, so its
                // members are the ones the root's name reaches.
                let reexported = match &target {
                    Target::Type(resolved::Target::Host { definition, .. })
                        if definition.identity().imported().is_some()
                            && matches!(
                                path.first().map(ImmutableString::as_str),
                                Some("crate" | "super" | "self")
                            ) =>
                    {
                        Some(definition.path())
                    }
                    _ => None,
                };
                let qualified = match module_spelled {
                    Some(module) => module.join("::").into(),
                    None => rawr_resolve::std_reexport(
                        &self.rust_spelling(context, &path).map_or_else(
                            || reexported.unwrap_or_else(|| spelled.join("::")),
                            |spelling| spelling.join("::"),
                        ),
                        self.host,
                    ),
                };
                if let Target::Trait(address) = &target {
                    traits.push(self.known_trait_name(address.clone()));
                }
                // A crate module the program module stands for, beside a
                // function of its name that another such module, globbed into
                // the same parent, holds: `iced::widget::container` is the
                // module `container` and `helpers`'s generic `container`.
                let beside = match &target {
                    Target::Module | Target::HostModuleItem { .. } if routed_beside.is_some() => {
                        routed_beside
                    }
                    Target::Module if !module_only => self
                        .crate_source_beside(context, &path)
                        .or_else(|| self.function_beside(context, &path)),
                    _ => None,
                };
                // A module a facade holds beside a crate's generic function
                // of its name that no facade holds, which the crates' index
                // names: the import binds the function too, which runs from
                // its source (D1186.2).
                let source_beside = variant.is_none()
                    && beside.is_none()
                    && !module_only
                    && matches!(target, Target::Module)
                    && self.crate_source_item(context, &path).is_none()
                    && self.crate_source_function_beside(context, spelled);
                let import = match target {
                    _ if let Some(variant) = variant.clone() => variant,
                    Target::Module | Target::HostModuleItem { .. } if beside.is_some() => {
                        item::Import::Module
                    }
                    // A crate module the program module stands for, which
                    // shares its name with a native item, as
                    // `iced::widget::container` is a module and a function:
                    // the import binds both, as rustc's binds each namespace.
                    Target::Module
                        if !module_only
                            && let Some((definitions, owner)) =
                                self.crate_source_item(context, &path) =>
                    {
                        item::Import::ModuleItem { definitions, owner }
                    }
                    Target::Module | Target::Trait(_) => item::Import::Module,
                    // `use a::m::{self}` imports the module `m` only.
                    Target::HostModuleItem { .. } if module_only => item::Import::Module,
                    Target::HostModuleItem { definitions, owner } => {
                        item::Import::ModuleItem { definitions, owner }
                    }
                    Target::Type(resolved::Target::Script {
                        definition,
                        identity,
                    }) => {
                        types.insert(
                            name.text.clone(),
                            resolved::Target::Script {
                                definition,
                                identity: identity.clone(),
                            },
                        );
                        item::Import::ScriptType {
                            definition,
                            identity,
                        }
                    }
                    Target::Type(resolved::Target::Host { definition, owner }) => {
                        types.insert(
                            name.text.clone(),
                            resolved::Target::Host {
                                definition: definition.clone(),
                                owner: owner.clone(),
                            },
                        );
                        item::Import::Type { definition, owner }
                    }
                    // A std type Rawr doesn't represent, through a module of
                    // this crate that re-exports it.
                    Target::Type(resolved::Target::Std(path)) => {
                        types.insert(name.text.clone(), resolved::Target::Std(path));
                        item::Import::Module
                    }
                    Target::Type(resolved::Target::Alias(alias)) => {
                        types.insert(name.text.clone(), resolved::Target::Alias(alias));
                        item::Import::Alias
                    }
                    Target::Type(
                        resolved::Target::Builtin
                        | resolved::Target::Parameter
                        | resolved::Target::Opaque(_)
                        | resolved::Target::Projection(..),
                    ) => {
                        return Err(Failure {
                            primary: context.source,
                            secondary: None,
                            error: Error::InvalidImport {
                                path: qualified,
                                reason: "builtin types do not require `use`".into(),
                                reference: name.span,
                                declaration: None,
                            },
                        });
                    }
                    Target::Item(key) => item::Import::ScriptItem { key },
                    // A `use` that re-exports a macro under the name of an
                    // item of another namespace, as `pub use
                    // crate::controls_caption as caption;` beside `fn
                    // caption`, binds the macro alone, as rustc's binds each
                    // namespace on its own: the import binds the item at the
                    // written path beside it, so `caption(..)` calls the
                    // function and `caption!(..)` the macro.
                    Target::HostItem {
                        mut definitions,
                        owner,
                    } if definitions
                        .iter()
                        .all(|definition| definition.kind().is_macro()) =>
                    {
                        let written = rawr_resolve::std_reexport(&path.join("::"), self.host);
                        if let Some(host::Entry::Item(beside) | host::Entry::ModuleItem(beside)) =
                            self.host.entry(&written)
                        {
                            let mut merged = definitions.into_vec();
                            merged.extend(
                                beside
                                    .iter()
                                    .filter(|definition| !definition.kind().is_macro())
                                    .cloned(),
                            );
                            definitions = merged.into_boxed_slice();
                        }
                        item::Import::Item { definitions, owner }
                    }
                    Target::HostItem { definitions, owner } => {
                        item::Import::Item { definitions, owner }
                    }
                };
                occupied.insert(name.text.clone(), (context.source, name.span));
                let written = |side| rawr_resolve::Import {
                    written: parsed.written(&name),
                    rename: parsed.rename(&name),
                    kind: import.kind(side, &qualified),
                };
                let previous = import.namespace().sides().iter().find_map(|side| {
                    let previous = bound.insert(
                        (name.text.clone(), *side),
                        (context.source, name.span, Some(written(*side))),
                    );
                    previous.map(|previous| (*side, previous))
                });
                if let Some((side, (previous_source, previous_span, imported))) = previous {
                    return Err(Failure {
                        primary: context.source,
                        secondary: Some(previous_source),
                        error: Error::duplicate(
                            name.text.clone(),
                            side.noun(),
                            written(side),
                            (previous_span, imported),
                            previous_source == context.source,
                        ),
                    });
                }
                // A std type imported under another name, as iced's `Never`
                // is std's `Infallible`, names Rawr's type for that std path.
                if matches!(import, item::Import::Module)
                    && let Some(builtin) = rawr_resolve::renamed_std_type(&qualified, &name.text)
                {
                    types.insert(
                        name.text.clone(),
                        resolved::Target::Alias(resolved::Alias::builtin(builtin, name.span)),
                    );
                }
                // A std type names its std path, which a path through it
                // resolves by, unless it names one of Rawr's types above.
                if matches!(import, item::Import::Module)
                    && !types.contains_key(&name.text)
                    && let Some(path) = rawr_resolve::std_path::bound_type(&qualified)
                {
                    types.insert(name.text.clone(), resolved::Target::Std(path));
                }
                if let Some((key, beside)) = beside {
                    let written = rawr_resolve::Import {
                        written: parsed.written(&name),
                        rename: parsed.rename(&name),
                        kind: "function",
                    };
                    bound.insert(
                        (name.text.clone(), item::Namespace::Value),
                        (context.source, name.span, Some(written)),
                    );
                    bindings.push(item::Binding {
                        name: name.clone(),
                        qualified: beside,
                        target: item::Import::ScriptItem { key },
                    });
                }
                if source_beside {
                    let written = rawr_resolve::Import {
                        written: parsed.written(&name),
                        rename: parsed.rename(&name),
                        kind: "function",
                    };
                    bound.insert(
                        (name.text.clone(), item::Namespace::Value),
                        (context.source, name.span, Some(written)),
                    );
                    bindings.push(item::Binding {
                        name: name.clone(),
                        qualified: qualified.clone(),
                        target: item::Import::CrateSource,
                    });
                }
                // A from-source function the import binds, beside the
                // crate's macro of its name, as iced_widget's `column` and
                // `column!` once its module declares every item (D1152.4):
                // rustc's import binds every namespace the name has, so
                // `column![..]` is still the crate's macro.
                let beside_macro =
                    matches!(import, item::Import::ScriptItem { .. }) && scope.is_none();
                let macro_binding = beside_macro
                    .then(|| self.macro_beside(&crate_path))
                    .flatten()
                    .map(|(qualified, target)| item::Binding {
                        name: name.clone(),
                        qualified,
                        target,
                    });
                bindings.push(item::Binding {
                    name,
                    qualified,
                    target: import,
                });
                bindings.extend(macro_binding);
            }

            uses[index] = Some(item::Use {
                header: parsed.header.clone(),
                bindings: bindings.into_boxed_slice(),
                traits: traits.into_boxed_slice(),
                span: parsed.span,
            });
        }
        match unresolved {
            Some((_, failure)) => Err(failure),
            None => Ok(()),
        }
    }

    /// The names each block of the unit that binds a type sees: its own
    /// items and imports over those of the scopes it is nested in, the
    /// module's `types` outermost. The imports of its `use`s go in `uses`.
    fn resolve_block_bindings(
        &self,
        context: &Context,
        parsed_items: &[rawr_runtime::item::Parsed],
        blocks: &BlockItems,
        types: &BTreeMap<ImmutableString, resolved::Target>,
        uses: &mut [Option<item::Use>],
    ) -> Result<BTreeMap<Span, BTreeMap<ImmutableString, resolved::Target>>, Failure> {
        let mut block_types = BTreeMap::new();
        for block in rawr_resolve::block::scopes(parsed_items) {
            let members = (0..parsed_items.len())
                .filter(|index| parsed_items[*index].scope() == Some(block))
                .collect::<Vec<_>>();
            let declared = blocks.get(&block);
            // The types its items' headers name through a block's module.
            let mut through = BTreeMap::new();
            self.resolve_qualified_header_types(
                context,
                members.iter().map(|index| &parsed_items[*index]),
                HeaderPaths::Block,
                &mut through,
            )?;
            let binds_type = !through.is_empty()
                || declared.is_some_and(|items| {
                    items
                        .values()
                        .any(|(_, target)| matches!(target, Target::Type(_)))
                })
                || members.iter().any(|index| {
                    matches!(parsed_items[*index], rawr_runtime::item::Parsed::Use(_))
                });
            if !binds_type {
                continue;
            }
            let mut scoped = rawr_resolve::block::innermost(&block_types, block)
                .unwrap_or(types)
                .clone();
            scoped.extend(through);
            let mut names = pieced::Names {
                types: scoped,
                bound: Bound::new(),
                occupied: BTreeMap::new(),
            };
            for (name, (span, target)) in declared.into_iter().flatten() {
                let namespace = match target {
                    Target::Module | Target::Trait(_) => item::Namespace::Type,
                    Target::Item(_) => item::Namespace::Value,
                    _ => item::Namespace::Both,
                };
                for side in namespace.sides() {
                    names
                        .bound
                        .insert((name.clone(), *side), (context.source, *span, None));
                }
                names.occupied.insert(name.clone(), (context.source, *span));
                if let Target::Type(target) = target {
                    names.types.insert(name.clone(), target.clone());
                }
            }
            self.bind_uses(
                context,
                parsed_items,
                &members,
                Some(block),
                &mut names,
                uses,
            )?;
            let mut scoped = names.types;
            let members = members
                .iter()
                .map(|index| &parsed_items[*index])
                .collect::<Vec<_>>();
            let visible = uses
                .iter()
                .filter(|used| {
                    used.as_ref()
                        .is_some_and(|used| sees(used.header.scope, Some(block)))
                })
                .cloned()
                .collect::<Vec<_>>();
            self.block_use_header_types(context, &members, &visible, &mut scoped);
            rawr_resolve::module_header_types(&members, &visible, self.host, &mut scoped);
            if let Some(error) = rawr_resolve::resolve_aliases(&members, &mut scoped, self.host) {
                return Err(Failure {
                    primary: context.source,
                    secondary: None,
                    error,
                });
            }
            block_types.insert(block, scoped);
        }
        Ok(block_types)
    }

    /// The types the headers of a block's `members` name through a module
    /// one of the block's `uses` binds, into `types` by how they are
    /// written: `tree::Tag` after the block's `use crate::core::widget::
    /// tree::{self, Tree};`, as iced_widget's `opaque` writes it, resolved
    /// from the module the block is in, so a program module of a crate
    /// module spells its `crate::` path as the crate's.
    fn block_use_header_types(
        &self,
        context: &Context,
        members: &[&rawr_runtime::item::Parsed],
        uses: &[Option<item::Use>],
        types: &mut BTreeMap<ImmutableString, resolved::Target>,
    ) {
        let mut paths = Vec::new();
        for member in members {
            collect_item_type_paths(member, &mut paths);
        }
        for path in paths {
            let written = path_segments(path);
            let [first, rest @ ..] = &*written else {
                continue;
            };
            let name = ImmutableString::from(written.join("::"));
            if rest.is_empty() || path.global || types.contains_key(&name) {
                continue;
            }
            let Some(binding) = uses
                .iter()
                .flatten()
                .flat_map(|used| used.bindings.iter())
                .find(|binding| {
                    binding.name.text == *first
                        && matches!(
                            binding.target,
                            item::Import::Module | item::Import::ModuleItem { .. }
                        )
                })
            else {
                continue;
            };
            let segments = binding
                .qualified
                .split("::")
                .map(ImmutableString::from)
                .chain(rest.iter().cloned())
                .collect::<Vec<_>>();
            if let Ok(Target::Type(target)) =
                self.resolve_any_path(context, &segments, path.span, &mut BTreeSet::new())
            {
                types.insert(name, target);
            }
        }
    }

    /// The types the `paths` among the qualified paths of `parsed_items`'
    /// headers name, into `types` by how they are written. A path a
    /// binding of a prepared item writes that names nothing is gone past
    /// as a path, when the pass goes on past it ([`resolve_tolerating`]):
    /// the binding binds nothing, and one check finds every binding of
    /// the unit that misses so, as each variant of planus's generated
    /// `Type` naming `self::Map`, `self::Duration` and the rest where its
    /// module names none of them (D1120.4, #2904).
    fn resolve_qualified_header_types<'p>(
        &self,
        context: &Context,
        parsed_items: impl IntoIterator<Item = &'p rawr_runtime::item::Parsed>,
        paths: HeaderPaths,
        types: &mut BTreeMap<ImmutableString, resolved::Target>,
    ) -> Result<(), Failure> {
        let mut written_paths = Vec::new();
        // Where each impl's trait is written, which names a trait.
        let mut traits = BTreeSet::new();
        // Where each binding's paths are written.
        let mut bound = BTreeSet::new();
        for item in parsed_items {
            if let rawr_runtime::item::Parsed::Impl(item) = item
                && let Some(path) = &item.trait_
            {
                traits.insert(path.span);
            }
            let first = written_paths.len();
            collect_item_type_paths(item, &mut written_paths);
            if binds(context, item) {
                bound.extend(written_paths[first..].iter().map(|path| path.span));
            }
        }
        for path in written_paths {
            let written = path_segments(path);
            let scoped = self.in_blocks(context, &written, path.span);
            let through = if scoped.is_some() {
                HeaderPaths::Block
            } else {
                HeaderPaths::Module
            };
            if through != paths {
                continue;
            }
            let segments = scoped.as_deref().unwrap_or(&written);
            if path.global {
                self.reject_local_global(context, segments, path.span)?;
                continue;
            }
            // A crate type this compile runs from source in place of the
            // native type the path names is that type, whichever path
            // names it (D1143.1, D1152.5), as `combo_box::State<String>`
            // after `use iced::widget::combo_box;` is the `State` that
            // `combo_box(&self.fruits, ..)` lends.
            if let Some(sourced) = self.sourced_type(context, segments)
                && let Ok(Target::Type(target)) =
                    self.resolve_path(context, &sourced, path.span, &mut BTreeSet::new())
            {
                types.insert(written.join("::").into(), target);
                continue;
            }
            if segments.len() < 2 || !self.is_script_path(context, segments) {
                continue;
            }
            let mut active = BTreeSet::new();
            let target = self
                .resolve_path(context, segments, path.span, &mut active)
                .map_err(|failure| {
                    let noun = if traits.contains(&path.span) {
                        "trait"
                    } else {
                        "type"
                    };
                    let failure = self.unresolved_type_path(context, path, noun, failure);
                    // A segment's span where the path resolves as written.
                    let segment_span = |index: usize| {
                        (*segments == *written)
                            .then(|| path.segments.get(index).map(|segment| segment.name.span))
                            .flatten()
                    };
                    self.missing_segment(context, segments, segment_span, failure)
                });
            let target = match target {
                Ok(target) => target,
                Err(failure) if bound.contains(&path.span) => {
                    self.go_past(failure, Passing::Path)?;
                    continue;
                }
                Err(failure) => return Err(failure),
            };
            // An impl's trait path that names another item: rustc's E0404. A
            // trait of std or of a Rust crate, native code's included, is a
            // module of its host (`use rand::Rng;`), so a module is another
            // item only when the program declares it.
            let names_trait = match target {
                Target::Trait(_) => true,
                Target::Module | Target::HostModuleItem { .. } => {
                    !self.names_script_module(context, segments, &mut BTreeSet::new())
                }
                Target::Type(_) | Target::Item(_) | Target::HostItem { .. } => false,
            };
            if traits.contains(&path.span) && !names_trait {
                return Err(Failure {
                    primary: context.source,
                    secondary: None,
                    error: Error::StdPath {
                        code: "E0404",
                        message: format!(
                            "expected trait, found {} `{}`",
                            self.private_kind(&target).noun(),
                            written.join("::")
                        )
                        .into(),
                        label: Some("not a trait".into()),
                        note: None,
                        reference: path.span,
                    },
                });
            }
            match target {
                Target::Type(target) => {
                    types.insert(written.join("::").into(), target);
                }
                Target::Module
                | Target::Trait(_)
                | Target::HostModuleItem { .. }
                | Target::Item(_)
                | Target::HostItem { .. } => {}
            }
        }
        Ok(())
    }

    /// The program's path to the from-source type the compile runs in
    /// place of the native type `path` names in `context`, its first
    /// segment read through the `use` that binds it there
    /// (`Package::crate_source_sourced`).
    fn sourced_type(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let (first, rest) = path.split_first()?;
        let expanded = match self.through_alias(&context.address(first)) {
            Some(alias) if !rest.is_empty() => {
                alias.path.iter().chain(rest).cloned().collect::<Vec<_>>()
            }
            _ => path.to_vec(),
        };
        let qualified = rawr_resolve::std_reexport(&expanded.join("::"), self.host);
        let Some(host::Entry::Type(definition)) = self.host.entry(&qualified) else {
            return None;
        };
        let spelled = self
            .tables
            .crate_source_sourced(context.package, definition.identity())?
            .split("::")
            .map(ImmutableString::from)
            .collect::<Vec<_>>();
        let mapped = self.tables.crate_source_module(context.package, &spelled)?;
        let [_, module, name] = mapped.as_slice() else {
            return None;
        };
        let item = Address {
            package: self.tables.package_name(context.package).into(),
            modules: Box::new([module.clone()]),
            name: name.clone(),
        };
        self.tables
            .declaration(&item)
            .is_some_and(|declaration| {
                matches!(
                    declaration.target,
                    Target::Type(resolved::Target::Script { .. })
                )
            })
            .then_some(mapped)
    }

    fn is_script_path(&self, context: &Context, path: &[ImmutableString]) -> bool {
        self.is_direct_script_path(context, path)
            || path.len() > 1
                && path
                    .first()
                    .and_then(|first| self.module_alias(context, first))
                    .is_some_and(|alias| {
                        // A binding of a crate module the program module
                        // stands for, as `canvas` after `use
                        // events::canvas::{self, ..};`: a path through it
                        // is the program's only where the crate path it
                        // spells is, as a native trait of the module is
                        // the crate's.
                        if self
                            .crate_source_path(&alias.context, &alias.path)
                            .is_none()
                        {
                            return true;
                        }
                        let expanded = alias
                            .path
                            .iter()
                            .chain(&path[1..])
                            .cloned()
                            .collect::<Vec<_>>();
                        self.crate_source_path(&alias.context, &expanded).is_some()
                    })
    }

    /// Whether a `use` of `path` in `context` binds a crate's macro alone,
    /// as an opened crate module's `pub use crate::widgets_text as text;`
    /// re-exports a `macro_rules!`: every item the crates' facades hold at
    /// the path is a macro, so the import binds the macro namespace alone
    /// (`item::Import::namespace`).
    fn macro_only_import(&self, context: &Context, path: &[ImmutableString]) -> bool {
        let macros = |path: &[ImmutableString]| {
            self.host.overloads(&path.join("::")).is_some_and(|items| {
                !items.is_empty() && items.iter().all(|item| item.kind().is_macro())
            })
        };
        // In a crate module's program module, `crate` is that crate, whose
        // facade holds its exported macros at its root.
        let crate_path = match (path.split_first(), context.namespace.modules().first()) {
            (Some((first, rest)), Some(module)) if first == "crate" => {
                rawr_runtime::naming::crate_of(module).map(|krate| {
                    std::iter::once(ImmutableString::from(krate))
                        .chain(rest.iter().cloned())
                        .collect::<Vec<_>>()
                })
            }
            _ => None,
        };
        macros(path)
            || crate_path.is_some_and(|path| macros(&path))
            || self
                .crate_source_spelled(context, path)
                .is_some_and(|spelled| macros(&spelled))
    }

    /// `path` in a program module of a crate module's generic items
    /// (`crate_source`) when it starts at `crate` or `super`: the program's
    /// path to the crate's item, as `crate::core::Border` in `iced_widget`
    /// is `__rawr_source_iced_widget::core::Border`, through the package's
    /// hidden dependency on the crate.
    fn crate_source_spelled(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let module = context.namespace.modules().first()?;
        if context.namespace.modules().len() != 1 || !rawr_runtime::naming::is_name(module) {
            return None;
        }
        if let Some(spelled) = self.crate_source_extern(context, path) {
            return Some(spelled);
        }
        // A path into a child the crate module declares is its items'
        // route, unless the child has a program module of its own. A name
        // alone is a value or type of the module, as a function beside a
        // module of its name, never the module.
        if path.len() > 1
            && let Some((declared, routed)) = self.crate_source_child(context, path)
        {
            return self
                .crate_source_child_module(context, &declared)
                .is_none()
                .then_some(routed);
        }
        let supers = path
            .iter()
            .take_while(|segment| *segment == "super")
            .count();
        let (supers, rest) = match path.first()?.as_str() {
            // A program module's own path (`crate_source_sibling`).
            "crate"
                if path
                    .get(1)
                    .is_some_and(|next| rawr_runtime::naming::is_name(next)) =>
            {
                return None;
            }
            "crate" => (0, &path[1..]),
            "super" => (supers, &path[supers..]),
            _ => return None,
        };
        let spelled = self
            .tables
            .crate_source_path(context.package, module, supers, rest)?;
        // A path to an item another program module of the crate binds is
        // that module's (`crate_source_sibling`): any other is the crate's
        // own, whatever program module stands for its module (D1186.2).
        if self
            .tables
            .crate_source_module(context.package, &spelled)
            .is_some_and(|mapped| self.crate_source_binds(context, &mapped))
        {
            return None;
        }

        // A path through a module no other crate can name is its items'
        // route (`crate_source_routed`).
        Some(self.tables.crate_source_routed(context.package, spelled))
    }

    /// Whether `mapped`, the path `crate::<program module>::..` a crate
    /// path names through the program module of the crate module it goes
    /// through, names what that program module binds itself: the module,
    /// or an item it declares or imports by name, as a round's opened
    /// module declares iced_widget's `Container`, or a provided method of
    /// a crate trait it declares over the trait's `Self`. The crate path is then
    /// that binding's. Any other item of the module, as the `Style` no
    /// round declared, is the crate's own item, the one the crate path
    /// names wherever no program module stands for its module: whether a
    /// load opened the module, or a piece of it joined the compile, plays
    /// no part (D1186.2).
    fn crate_source_binds(&self, context: &Context, mapped: &[ImmutableString]) -> bool {
        let [_, module, rest @ ..] = mapped else {
            return true;
        };
        let Some(name) = rest.first() else {
            return true;
        };
        let address = |name: ImmutableString| Address {
            package: self.tables.package_name(context.package).into(),
            modules: Box::new([module.clone()]),
            name,
        };
        let named = address(name.clone());
        // A crate trait stays native, and a provided method of it the
        // program module declares as a function over its `Self` is the
        // module's, as `$crate::widgets::Widget::boxed` (`provided`).
        let provided = rest.get(1).is_some_and(|member| {
            self.tables
                .declaration(&address(
                    rawr_runtime::naming::provided(name, member).into(),
                ))
                .is_some()
        });
        // A path that goes on through the name needs the name in the type
        // namespace: iced_widget's root program module, which holds the
        // generic functions of `helpers` it globs, declares the function
        // `button`, which binds no module `button` for `crate::button::
        // Button` to go through.
        let through = rest.len() > 1;
        let declared = self.tables.declaration(&named).is_some_and(|declaration| {
            !through || declaration.target.namespace() != item::Namespace::Value
        });
        let imported = [self.tables.export(&named), self.tables.alias(&named)]
            .into_iter()
            .flatten()
            .any(|import| !through || self.imports_a_prefix(import));
        declared || imported || provided
    }

    /// The crate's path to the module `path` names from the crate root or
    /// a parent (`crate::picked`, `super::picked`) in a program module of
    /// a crate module, when the crate has a module there.
    fn crate_module_spelled(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let module = context.namespace.modules().first()?;
        let supers = path
            .iter()
            .take_while(|segment| *segment == "super")
            .count();
        let (supers, rest) = match path.first()?.as_str() {
            "crate" => (0, &path[1..]),
            "super" => (supers, &path[supers..]),
            _ => return None,
        };
        let spelled = self
            .tables
            .crate_source_path(context.package, module, supers, rest)?;
        matches!(
            self.host.entry(&spelled.join("::")),
            Some(host::Entry::Module | host::Entry::ModuleItem(_))
        )
        .then_some(spelled)
    }

    /// Whether `import` binds what a longer path may go through that only
    /// the program module holds, never the crate's own module or item. Its
    /// crate path is read from its own module's root, never through another
    /// binding, so the check never asks itself again.
    fn imports_a_prefix(&self, import: &Export) -> bool {
        let Some(module) = import.context.namespace.modules().first() else {
            return true;
        };
        let supers = import
            .path
            .iter()
            .take_while(|segment| *segment == "super")
            .count();
        let (supers, rest) = match import.path.first().map(ImmutableString::as_str) {
            Some("crate") => (0, &import.path[1..]),
            Some("super") => (supers, &import.path[supers..]),
            // A path from a crate's root, as a re-export's `events::framed`.
            _ => return self.host.entry(&import.path.join("::")).is_none(),
        };
        // One that names a crate's own module or item, as the `self` of
        // `use crate::framed::{self, Framed};` names the module `framed`,
        // binds nothing a path through it reaches but the crate's own, which
        // the crate path spells: only a program module's own binding does.
        self.tables
            .crate_source_path(import.context.package, module, supers, rest)
            .is_none_or(|spelled| self.host.entry(&spelled.join("::")).is_none())
    }

    /// `path` in a program module of a crate module's generic items whose
    /// first segment a `use` there binds to a module of the crate, as
    /// iced's `helpers` binds `text` by `use crate::text::{self, Text};`
    /// and writes `text::Catalog`: the crate's path to it, the `use`'s path
    /// spelled as [`Self::crate_source_spelled`] spells it and the rest
    /// after it, as rustc resolves the module in the type namespace beside
    /// the function `text`. `None` when the `use` binds no module.
    fn crate_source_alias_spelled(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let (first, rest) = path.split_first()?;
        if rest.is_empty() {
            return None;
        }
        let address = context.address(first);
        let import = self
            .tables
            .alias(&address)
            .or_else(|| self.tables.export(&address))?;
        // Only a module: a type the `use` binds, as `crate::core::Theme`,
        // is no prefix where a parameter of its name is in scope.
        let module = self.crate_source_spelled(&import.context, &import.path)?;
        if !matches!(
            self.host.entry(&module.join("::")),
            Some(host::Entry::Module | host::Entry::ModuleItem(_))
        ) {
            return None;
        }
        let mut spelled = module;
        spelled.extend_from_slice(rest);
        Some(spelled)
    }

    /// `path` in a program module of a crate module's generic items, as
    /// the imports it goes through name it from where it starts in
    /// another crate, spelled by the program's hidden dependency on that
    /// crate, when the build holds an item there: iced_widget's
    /// `crate::core::Overlay` in `overlay::menu` goes through the root's
    /// `pub use iced_renderer::core;`, and is
    /// `__rawr_source_iced_renderer::core::Overlay`, never the crate's own
    /// name, which no path the build holds names (D1120.4).
    fn crate_source_origin_spelled(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let (origin_context, origin_path) = self.origin(context, path);
        let spelled = self.crate_source_extern(&origin_context, &origin_path)?;
        self.host
            .entry(&spelled.join("::"))
            .is_some()
            .then_some(spelled)
    }

    /// The crate's path to the item `name` names in a program module of a
    /// crate module's generic items, when the module's `use` binds it to
    /// a native item of the crate (`use crate::framed::Shown;`), as
    /// [`Self::crate_source_spelled`] spells the `use`'s path, or when the
    /// crate module declares it natively (`Diffed` in its own module).
    fn crate_source_imported(
        &self,
        context: &Context,
        name: &ImmutableString,
    ) -> Option<Vec<ImmutableString>> {
        let address = context.address(name);
        if self.tables.declaration(&address).is_some() {
            return None;
        }
        if let Some(import) = self
            .tables
            .alias(&address)
            .or_else(|| self.tables.export(&address))
        {
            // `crate::framed::Shown`, or the native module's own path its
            // glob writes (`events::tinted::Diffed`).
            return self
                .crate_source_spelled(&import.context, &import.path)
                .or_else(|| {
                    let first = import.path.first()?;
                    if matches!(
                        first.as_str(),
                        "crate" | "self" | "super" | "std" | "core" | "alloc"
                    ) {
                        return None;
                    }
                    host_target(
                        self.host,
                        &import.path,
                        Span::NONE,
                        #[cfg(feature = "rust-import")]
                        None,
                    )
                    .ok()?;
                    Some(import.path.to_vec())
                });
        }
        // A trait the crate module declares itself, which the program
        // module's glob of the native module binds.
        let module = context.namespace.modules().first()?;
        if context.namespace.modules().len() != 1 || !rawr_runtime::naming::is_name(module) {
            return None;
        }
        let spelled = self.tables.crate_source_path(
            context.package,
            module,
            0,
            std::slice::from_ref(name),
        )?;
        host_target(
            self.host,
            &spelled,
            Span::NONE,
            #[cfg(feature = "rust-import")]
            None,
        )
        .ok()?;
        Some(spelled)
    }

    /// `path` in a program module of a crate module (`crate_source`) when
    /// it starts at a module the crate module declares, by its name or
    /// `self::`, and no item of the program module's, as rustc's uniform
    /// paths read softbuffer's `use backend_dispatch::*;` after `mod
    /// backend_dispatch;`: the crate's path to it from `crate`, and the
    /// program's path to its items (`Package::crate_source_child`).
    fn crate_source_child(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<(Vec<ImmutableString>, Vec<ImmutableString>)> {
        let module = context.namespace.modules().first()?;
        if context.namespace.modules().len() != 1 || !rawr_runtime::naming::is_name(module) {
            return None;
        }
        let path = match path.split_first()? {
            (first, rest) if first == "self" => rest,
            _ => path,
        };
        let (first, rest) = path.split_first()?;
        if self.tables.declaration(&context.address(first)).is_some() {
            return None;
        }
        self.tables
            .crate_source_child(context.package, module, first, rest)
    }

    /// The path a glob of `segments` binds `name` at in `context`. In a
    /// program module of a crate module that declares a module `name`, the
    /// name is that child, as its `mod` shadows the glob in the crate: the
    /// child's route (`crate_source_child`), as iced's `application`
    /// beside `run`'s `impl application::UpdateFn<..>`.
    fn crate_source_globbed(
        &self,
        context: &Context,
        segments: &[ImmutableString],
        name: ImmutableString,
    ) -> Vec<ImmutableString> {
        match self.crate_source_child(context, std::slice::from_ref(&name)) {
            Some((_, routed)) => routed,
            None => segments.iter().cloned().chain([name]).collect(),
        }
    }

    /// The path a program module of a crate module starts at a crate the
    /// defining crate names (`crate_source_extern`) or at one of the crate
    /// module's own children (`crate_source_child`) stands for.
    fn crate_source_start(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        self.crate_source_extern(context, path).or_else(|| {
            let (declared, routed) = self.crate_source_child(context, path)?;
            Some(
                self.crate_source_child_module(context, &declared)
                    .unwrap_or(routed),
            )
        })
    }

    /// The program module of the child module `declared` names from
    /// `crate` (`crate_source_child`), and the rest of it there, when the
    /// child has one of its own. The crate module's own program module
    /// holds no child: the child's items are its route then.
    fn crate_source_child_module(
        &self,
        context: &Context,
        declared: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let module = context.namespace.modules().first()?;
        self.crate_source_sibling(context, declared)
            .filter(|mapped| mapped.get(1) != Some(module))
    }

    /// `path` in a program module of a crate module (`crate_source`) when
    /// it starts at a crate the defining crate names by a dependency of its
    /// own and no item of the module's: the program's path through its
    /// name for that crate, as harfrust's `read_fonts::tables::aat` is
    /// `__rawr_source_read_fonts::tables::aat`, as rustc's extern prelude
    /// reads it in harfrust.
    fn crate_source_extern(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let module = context.namespace.modules().first()?;
        if context.namespace.modules().len() != 1 || !rawr_runtime::naming::is_name(module) {
            return None;
        }
        let (first, rest) = path.split_first()?;
        if self.tables.declaration(&context.address(first)).is_some() {
            return None;
        }
        // The program's own name for the crate spells the path as written,
        // so it is resolved as the extern path it is.
        let alias = self
            .tables
            .crate_source_extern(context.package, module, first)
            .filter(|alias| alias != first)?;
        Some(std::iter::once(alias).chain(rest.iter().cloned()).collect())
    }

    /// `path` in a program module of a crate module's generic items when it
    /// starts at `crate` or `super` and goes through a module of the crate
    /// whose generic items the package holds too, to an item that module's
    /// program module binds itself (`crate_source_binds`): that module's
    /// program path (`Package::crate_source_module`).
    fn crate_source_sibling(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let module = context.namespace.modules().first()?;
        if context.namespace.modules().len() != 1 || !rawr_runtime::naming::is_name(module) {
            return None;
        }
        if path.len() > 1
            && let Some((declared, _)) = self.crate_source_child(context, path)
        {
            return self.crate_source_child_module(context, &declared);
        }
        let supers = path
            .iter()
            .take_while(|segment| *segment == "super")
            .count();
        let (supers, rest) = match path.first()?.as_str() {
            "crate"
                if !path
                    .get(1)
                    .is_some_and(|next| rawr_runtime::naming::is_name(next)) =>
            {
                (0, &path[1..])
            }
            "super" => (supers, &path[supers..]),
            _ => return None,
        };
        let spelled = self
            .tables
            .crate_source_path(context.package, module, supers, rest)?;
        self.tables
            .crate_source_module(context.package, &spelled)
            .filter(|mapped| self.crate_source_binds(context, mapped))
    }

    /// The crate's macro at `path`, the crate path an import writes, with
    /// the path the facades hold it at: a `macro_rules!` they hold as an
    /// item, or a macro of the crate rustc expands. `None` when the crate
    /// has no macro there.
    fn macro_beside(&self, path: &str) -> Option<(ImmutableString, item::Import)> {
        let qualified = rawr_resolve::std_reexport(path, self.host);
        if let Some(host::Entry::Item(definitions)) = self.host.entry(&qualified) {
            let macros = definitions
                .iter()
                .filter(|definition| definition.kind().is_macro())
                .cloned()
                .collect::<Box<[_]>>();
            if !macros.is_empty() {
                let owner = self.host.item_owner(&qualified).cloned();
                return Some((
                    qualified,
                    item::Import::Item {
                        definitions: macros,
                        owner,
                    },
                ));
            }
        }
        self.tables
            .prelude()
            .is_some_and(|prelude| prelude.crate_macro(self.host, &qualified))
            .then_some((qualified, item::Import::CrateMacro))
    }

    /// The native item `path` names beside the crate module whose program
    /// module it stands for (`crate_source`), when the path names that
    /// module itself: the function `iced::widget::container` beside the
    /// module.
    fn crate_source_item(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<(
        Box<[host::item::Definition]>,
        Option<host::facade::Dependency>,
    )> {
        let mapped = self.crate_source_path(context, path)?;
        if mapped.len() != 2 {
            return None;
        }
        let qualified = path.join("::");
        match self.host.entry(&qualified) {
            Some(host::Entry::ModuleItem(definitions)) => Some((
                definitions.into(),
                self.host.item_owner(&qualified).cloned(),
            )),
            _ => None,
        }
    }

    /// The program's function of `path`'s name that a program module
    /// globbed into `path`'s parent holds, when `path` names a crate module
    /// the program module stands for (`crate_source_item`): its key and
    /// its path from the crate's root.
    fn crate_source_beside(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<(rawr_runtime::item::Key, ImmutableString)> {
        let (_, parent) = path.split_last()?;
        if self.crate_source_path(context, path)?.len() != 2 {
            return None;
        }
        // An import of a function the build's facades declare binds that
        // function, whatever runs it (D1186.2).
        if self.crate_source_item(context, path).is_some() {
            return None;
        }
        let module = rawr_runtime::naming::name(parent);
        if !self.tables.crate_source_mounted(context.package, &module) {
            return None;
        }
        let beside: Vec<ImmutableString> = [ImmutableString::from("crate"), module]
            .into_iter()
            .chain(path.last().cloned())
            .collect();
        match self.resolve_path(context, &beside, Span::NONE, &mut BTreeSet::new()) {
            Ok(Target::Item(key)) => Some((key, beside.join("::").into())),
            _ => None,
        }
    }

    /// The function a module of this crate re-exports beside its child
    /// module of the function's name, when `path` names that module: `use
    /// crate::ui::button;` after `ui`'s `pub mod button; pub use
    /// button::button;` imports both, as rustc binds each namespace.
    fn function_beside(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<(rawr_runtime::item::Key, ImmutableString)> {
        let target = self.resolve_path_in(
            context,
            path,
            item::Namespace::Value,
            Span::NONE,
            &mut BTreeSet::new(),
        );
        match target {
            Ok(Target::Item(key)) => Some((key, path.join("::").into())),
            _ => None,
        }
    }

    fn is_direct_script_path(&self, context: &Context, path: &[ImmutableString]) -> bool {
        if self.crate_source_spelled(context, path).is_some() {
            return false;
        }
        path.first().is_some_and(|first| {
            first == "crate"
                || first == "super"
                || first == "self" && path.len() > 1
                || self.is_child_module(context, first)
        }) || self.crate_source_path(context, path).is_some()
    }

    /// Whether code in `context` sees an item of `reach` (`Reach::reaches`).
    /// A program module of a crate module sees the private items of the
    /// program module of an ancestor of its crate module, as rustc lets
    /// iced's `layout::flex` import `layout`'s private `use crate::Vector;`.
    fn reaches(&self, reach: &rawr_resolve::Reach, context: &Context) -> bool {
        reach.reaches(&context.namespace)
            || matches!(reach, rawr_resolve::Reach::Within(module)
            if module.package() == context.namespace.package()
                && matches!(
                    (module.modules(), context.namespace.modules()),
                    ([ancestor], [here, ..])
                        if self.tables.crate_source_descends(context.package, here, ancestor)
                ))
    }

    /// Whether `context` is a program module that holds a crate module's
    /// prepared bindings alone (`Package::crate_source_prepared`).
    fn prepared_module(&self, context: &Context) -> bool {
        matches!(context.namespace.modules(), [module]
            if rawr_runtime::naming::is_name(module)
                && self.tables.crate_source_prepared(context.package, module))
    }

    /// `path` from the program module that stands for a crate module whose
    /// generic items the package holds (`crate_source`), when the path goes
    /// through that crate module: `events::tinted::Tint` is
    /// `crate::__rawr_crate__events__tinted::Tint`, which the program
    /// module's glob re-exports from the crate, and `events::tinted::shade`
    /// the program module's own `shade`. A crate's own code never names
    /// itself through the extern prelude, so in such a program module the
    /// crate's name is the native crate's, which its glob names. Another
    /// crate's name there goes through that crate's modules the program
    /// runs from source, as the program's own path does. A path to a
    /// function the build's facades declare, in either, is that function,
    /// whatever runs it (D1186.2).
    fn crate_source_path(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let first = path.first()?;
        let crate_source = context
            .namespace
            .modules()
            .first()
            .filter(|module| rawr_runtime::naming::is_name(module));
        if let Some(module) = crate_source {
            if let Some(sibling) = self.crate_source_sibling(context, path) {
                return Some(sibling);
            }
            if rawr_runtime::naming::crate_of(module) == Some(first.as_str()) {
                return None;
            }
        }
        if path.len() < 2
            || self.tables.declaration(&context.address(first)).is_some()
            || !self.tables.reaches(first)
        {
            return None;
        }
        // A path to a crate function the build's facades declare resolves
        // to that function, whether or not a round declared it from
        // source: the reveal decides each call of it by the verdict, and
        // lowers one it runs from source to the declaration (D1186.2).
        if self.native_function(path) {
            return None;
        }
        let package: ImmutableString = self.tables.package_name(context.package).into();
        // A crate module globbed into its crate's root stands for that root
        // (`crate_source::located::Located::mount`).
        (1..=path.len()).rev().find_map(|split| {
            let module = rawr_runtime::naming::name(&path[..split]);
            let address = Address {
                package: package.clone(),
                modules: Box::default(),
                name: module.clone(),
            };
            self.tables.declaration(&address)?;
            // A module prepared alone keeps every item native (D1120.5),
            // but a type a piece of it declares, which the compile runs
            // from source, is that type for the program's own paths too,
            // as a state's `fruits: combo_box::State<String>` is the
            // `State` `combo_box(&self.fruits, ..)` lends (D1143.1,
            // D1187.4).
            if self.tables.crate_source_prepared(context.package, &module)
                && !path.get(split).is_some_and(|next| {
                    let item = Address {
                        package: package.clone(),
                        modules: Box::new([module.clone()]),
                        name: next.clone(),
                    };
                    self.tables.declaration(&item).is_some_and(|declaration| {
                        matches!(
                            declaration.target,
                            Target::Type(resolved::Target::Script { .. })
                        )
                    })
                })
            {
                return None;
            }
            // A child module only the program module's glob of its crate
            // module gives is the crate's, at its native path, as `$crate::
            // widgets::Widget::boxed` through a crate root's program module
            // is the crate's `widgets`. An item the module doesn't declare
            // yet stays the program module's, which a later round fills.
            if let Some(next) = path.get(split) {
                let item = Address {
                    package: package.clone(),
                    modules: Box::new([module.clone()]),
                    name: next.clone(),
                };
                if self.tables.declaration(&item).is_none()
                    && matches!(
                        self.host.entry(&path[..=split].join("::")),
                        Some(host::Entry::Module)
                    )
                {
                    return None;
                }
            }
            // The module a crate module is globbed into keeps its other
            // items native too. A name that is a macro there too stays the
            // crate's, as `column` is `column!` and a function: one binding
            // holds either a program function or a crate macro.
            if self.tables.crate_source_mounted(context.package, &module) {
                let native = path[..=split].join("::");
                if let Some(host::Entry::ModuleItem(definitions) | host::Entry::Item(definitions)) =
                    self.host.entry(&native)
                    && definitions
                        .iter()
                        .any(|definition| definition.kind().is_macro())
                {
                    return None;
                }
            }
            Some(
                [ImmutableString::from("crate"), module]
                    .into_iter()
                    .chain(path[split..].iter().cloned())
                    .collect(),
            )
        })
    }

    /// Whether `path` names a crate function the build's facades declare
    /// with its identity, and no module: what a call of it resolves to
    /// whatever runs it (D1186.2). A path that names a module too stays
    /// the module's, and its import binds the function beside it
    /// (`crate_source_beside`).
    fn native_function(&self, path: &[ImmutableString]) -> bool {
        let qualified = rawr_resolve::std_reexport(&path.join("::"), self.host);
        let Some(host::Entry::Item(definitions)) = self.host.entry(&qualified) else {
            return false;
        };
        definitions.iter().any(|definition| {
            matches!(definition.kind(), host::item::Kind::Function)
                && definition.imported_identity().is_some()
        })
    }

    /// A `use` or glob binding of a script module in `context` (`use
    /// rawr_resolve::config;`, or `use rawr_resolve::*;` reaching the parent's), which a
    /// longer path may start with.
    fn module_alias(&self, context: &Context, name: &str) -> Option<&Export> {
        let address = context.address(name);
        let alias = self
            .through_alias(&address)
            .or_else(|| self.tables.export(&address))
            .or_else(|| self.tables.glob(&address))?;
        let module = self.is_direct_script_path(&alias.context, &alias.path)
            && self.names_script_module(&alias.context, &alias.path, &mut BTreeSet::new());
        module.then_some(alias)
    }

    /// Whether `path`, written in `context`, names a module of this crate,
    /// each segment through the declarations and the imports of the module
    /// before it: a std or a library module a `use` there binds is none.
    fn names_script_module(
        &self,
        context: &Context,
        path: &[ImmutableString],
        active: &mut BTreeSet<Address>,
    ) -> bool {
        if self.crate_source_spelled(context, path).is_some() {
            return false;
        }
        if let Some(mapped) = self.crate_source_path(context, path) {
            return self.names_script_module(context, &mapped, active);
        }
        let path = through_self(path);
        let supers = path
            .iter()
            .take_while(|segment| *segment == "super")
            .count();
        let modules = context.namespace.modules();
        let (base, tail) = match path.first().map(ImmutableString::as_str) {
            Some("super") => match modules.len().checked_sub(supers) {
                Some(parent) => (&modules[..parent], &path[supers..]),
                None => return false,
            },
            Some("crate") => (&[][..], &path[1..]),
            Some("self") => (modules, &path[1..]),
            _ => (modules, path),
        };
        let mut at = base.to_vec();
        for (index, name) in tail.iter().enumerate() {
            let address = Address {
                package: context.namespace.package().clone(),
                modules: at.as_slice().into(),
                name: name.clone(),
            };
            if let Some(declaration) = self.tables.declaration(&address) {
                if !matches!(declaration.target, Target::Module) {
                    return false;
                }
                at.push(name.clone());
                continue;
            }
            let Some(import) = self
                .through_alias(&address)
                .or_else(|| self.tables.export(&address))
                .or_else(|| self.tables.glob(&address))
            else {
                return false;
            };
            if !active.insert(address) {
                return false;
            }
            let expanded = import
                .path
                .iter()
                .chain(&tail[index + 1..])
                .cloned()
                .collect::<Vec<_>>();
            return self.names_script_module(&import.context, &expanded, active);
        }
        true
    }

    /// The `use` in `context` that binds the first name of the longer path
    /// `path` (`use iced::keyboard;` for `keyboard::key`), with its address.
    /// A crate path `path` names itself is its own, as `::iced::..` is: a
    /// name that is both is rustc's E0659, which no checked program has.
    fn crate_alias(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<(Address, &Export)> {
        let [first, _, ..] = path else {
            return None;
        };
        let address = context.address(first);
        let alias = self
            .through_alias(&address)
            .or_else(|| self.tables.export(&address))?;
        let direct = host_target(
            self.host,
            path,
            Span::NONE,
            #[cfg(feature = "rust-import")]
            None,
        );
        (alias.path.first() != Some(first) && direct.is_err()).then_some((address, alias))
    }

    /// The private `use` of `address` a longer path goes through: of two
    /// `use`s of one name in Rust's two namespaces, the one that names a
    /// module, as `badge::Secondary` goes through the module of `use
    /// badge::{self, badge};` and `badge(..)` calls the function.
    /// The path `segments` spells through the `use` that binds its first
    /// segment in `context`, as rustc resolves a path: `Ordering` after
    /// `use std::cmp::Ordering;` is `std::cmp::Ordering`.
    fn through_use(&self, context: &Context, segments: &[ImmutableString]) -> String {
        let alias = segments
            .first()
            .and_then(|first| self.through_alias(&context.address(first)))
            .filter(|alias| alias.path.first() != segments.first());
        match alias {
            Some(alias) => alias
                .path
                .iter()
                .chain(&segments[1..])
                .map(ImmutableString::as_str)
                .collect::<Vec<_>>()
                .join("::"),
            None => segments.join("::"),
        }
    }

    fn through_alias(&self, address: &Address) -> Option<&Export> {
        let first = self.tables.alias(address)?;
        let Some(other) = self.tables.other_alias(address) else {
            return Some(first);
        };
        let module = |alias: &Export| {
            alias.path.first() != Some(&address.name)
                && matches!(
                    self.resolve_any_path(
                        &alias.context,
                        &alias.path,
                        alias.span,
                        &mut BTreeSet::new()
                    ),
                    Ok(Target::Module | Target::HostModuleItem { .. })
                )
        };
        Some(if !module(first) && module(other) {
            other
        } else {
            first
        })
    }

    /// `path` as `context`'s module resolves it when it is written at
    /// `at`, when a block around `at` declares a module of its first
    /// segment: the path through that module's segment
    /// (`rawr_resolve::block::module_segment`), the innermost block's first. A
    /// block's module is no module's child, so nowhere else does its name
    /// reach it.
    fn in_blocks(
        &self,
        context: &Context,
        path: &[ImmutableString],
        at: Span,
    ) -> Option<Box<[ImmutableString]>> {
        let (first, rest) = path.split_first()?;
        let blocks = self.block_modules.get(&context.source)?;
        let expansions = self
            .expansions
            .get(&context.source)
            .map_or(&[][..], AsRef::as_ref);
        let segment = rawr_runtime::macros::sites(expansions, at)
            .find_map(|at| {
                blocks
                    .range(..=at)
                    .rev()
                    .filter(|(block, _)| rawr_resolve::block::encloses(**block, at))
                    .find_map(|(_, modules)| modules.get(first))
            })
            .map(|(_, segment)| segment)?;
        Some(std::iter::once(segment).chain(rest).cloned().collect())
    }

    fn is_child_module(&self, context: &Context, name: &str) -> bool {
        self.tables
            .declaration(&context.address(name))
            .is_some_and(|declaration| matches!(declaration.target, Target::Module))
    }

    fn resolve_any_path(
        &self,
        context: &Context,
        path: &[ImmutableString],
        reference: Span,
        active: &mut BTreeSet<Address>,
    ) -> Result<Target, Failure> {
        if let Some(spelled) = self.crate_source_spelled(context, path) {
            self.resolve_any_path(context, &spelled, reference, active)
        } else if self.is_script_path(context, path) {
            self.resolve_path(context, path, reference, active)
        } else if let Some((address, alias)) = self.crate_alias(context, path)
            && active.insert(address.clone())
        {
            // `use keyboard::key;` after `use iced::keyboard;`, wherever it
            // is resolved from, as a child module's `use rawr_resolve::*;` reaches
            // it: the path starts at the name in scope, as rustc's do.
            let expanded = alias
                .path
                .iter()
                .chain(&path[1..])
                .cloned()
                .collect::<Vec<_>>();
            let target = self.resolve_any_path(&alias.context, &expanded, reference, active);
            active.remove(&address);
            target
        } else {
            host_target(
                self.host,
                path,
                reference,
                #[cfg(feature = "rust-import")]
                self.native.as_deref().map(|capture| {
                    capture.at(program::source::Id::from_index(context.source.index()))
                }),
            )
            .map_err(|error| Failure {
                primary: context.source,
                secondary: None,
                error,
            })
        }
    }

    /// A path into a `.rs` module of a polyglot package
    /// (`crate::model::Thing`) names the app's own crate, imported under its
    /// crate name (`polyglot::model::Thing`).
    fn rust_module_item(
        &self,
        context: &Context,
        package: graph::Id,
        modules: &[ImmutableString],
        name: &ImmutableString,
        reference: Span,
    ) -> Option<Result<Target, Failure>> {
        let alias = self.tables.rust_crate(package)?;
        let mut item = modules.to_vec();
        item.push(name.clone());
        if !self.tables.is_native_path(package, &item) {
            return None;
        }
        let mut path = Vec::with_capacity(modules.len() + 2);
        path.push(ImmutableString::from(alias));
        path.extend(modules.iter().cloned());
        path.push(name.clone());
        Some(
            host_target(
                self.host,
                &path,
                reference,
                #[cfg(feature = "rust-import")]
                self.native.as_deref().map(|capture| {
                    capture.at(program::source::Id::from_index(context.source.index()))
                }),
            )
            .map_err(|error| Failure {
                primary: context.source,
                secondary: None,
                error,
            }),
        )
    }

    /// Each trait object of `item`'s signatures whose trait is native, as
    /// `dyn crate::page::Page`, `dyn page::Page` after `use crate::page;`
    /// or `dyn Page` after `use crate::page::Page;`, written from the app
    /// crate's root (`dyn polyglot::page::Page`), so the resolver finds the
    /// trait by its path (`type_ref::native_trait`). The trait's own
    /// arguments stay on its segment.
    fn write_native_trait_objects(
        &self,
        context: &Context,
        item: &mut rawr_runtime::item::Parsed,
        modules: &BTreeMap<ImmutableString, ImmutableString>,
    ) {
        use rawr_runtime::item::type_ref::{Path, Segment};
        let path = |path: &mut Path, _: Place| {
            let [dyn_, first, ..] = &path.segments[..] else {
                return;
            };
            if dyn_.name.text.as_str() != rawr_runtime::item::type_ref::DYN_SEGMENT {
                return;
            }
            let written = path.segments[1..]
                .iter()
                .map(|segment| segment.name.text.clone())
                .collect::<Vec<_>>();
            // A module binding that is a path of this crate, as `use
            // crate::widget;` in a crate module's program module where
            // `widget` has one too, goes on through that module's own
            // imports, as rustc resolves `widget::Operation` through
            // `widget`'s `pub use operation::Operation;`.
            let host_module = modules.get(&first.name.text).filter(|module| {
                !matches!(module.split("::").next(), Some("crate" | "self" | "super"))
            });
            let spelled = match host_module {
                Some(module) => module
                    .split("::")
                    .map(ImmutableString::from)
                    .chain(written[1..].iter().cloned())
                    .collect(),
                None => match self.rust_spelling(context, &written) {
                    Some(spelled) => spelled,
                    None => return,
                },
            };
            if spelled.len() < 2 {
                return;
            }
            let last = path.segments[path.segments.len() - 1].clone();
            let (at, span) = (first.name.span, first.span);
            let count = spelled.len();
            path.segments = std::iter::once(dyn_.clone())
                .chain(spelled.into_iter().enumerate().map(|(index, text)| {
                    if index + 1 == count {
                        Segment {
                            name: rawr_runtime::item::Name {
                                text,
                                span: last.name.span,
                            },
                            ..last.clone()
                        }
                    } else {
                        Segment {
                            name: rawr_runtime::item::Name { text, span: at },
                            arguments: Box::default(),
                            span,
                        }
                    }
                }))
                .collect();
        };
        each_signature_path(item, &path);
    }

    /// Each path of `item`'s signatures and bounds through this crate's
    /// modules that lands on a std or crate item through an import
    /// ([`Self::rust_spelling`]), written as that item's own path, as
    /// rustc resolves it: `rawr_resolve::fmt::Formatter` after the parent's `use
    /// std::fmt;` is `std::fmt::Formatter`. The written path's last
    /// segment keeps its arguments and its span.
    fn write_outside_paths(&self, context: &Context, item: &mut rawr_runtime::item::Parsed) {
        use rawr_runtime::item::type_ref::{Path, Segment, DYN_SEGMENT};
        let app = self.tables.rust_crate(context.package);
        let respell = |path: &mut Path, place: Place| {
            if let [only] = &path.segments[..]
                && place == Place::Trait
                && !path.global
                && let Some(spelled) = self.crate_source_imported(context, &only.name.text)
            {
                // `Shown` after a crate-source module's `use
                // crate::framed::Shown;` is the crate's trait, spelled
                // through the program's dependency on the crate.
                let (at, span) = (only.name.span, only.span);
                let last = only.clone();
                let count = spelled.len();
                path.segments = spelled
                    .into_iter()
                    .enumerate()
                    .map(|(index, text)| {
                        let name = rawr_runtime::item::Name { text, span: at };
                        if index + 1 == count {
                            Segment {
                                name,
                                ..last.clone()
                            }
                        } else {
                            Segment {
                                name,
                                arguments: Box::default(),
                                span,
                            }
                        }
                    })
                    .collect();
                return;
            }
            let [first, .., last] = &path.segments[..] else {
                return;
            };
            if path.global
                || first.name.text.as_str() == DYN_SEGMENT
                || path.segments[..path.segments.len() - 1]
                    .iter()
                    .any(|segment| !segment.arguments.is_empty())
            {
                return;
            }
            let written = path
                .segments
                .iter()
                .map(|segment| segment.name.text.clone())
                .collect::<Vec<_>>();
            // A crate-source module's `crate::` path names the crate's
            // item through the program's dependency on that crate.
            let spelled = match self
                .crate_source_spelled(context, &written)
                .or_else(|| self.crate_source_alias_spelled(context, &written))
                .or_else(|| self.crate_source_origin_spelled(context, &written))
            {
                Some(spelled) => Some(spelled),
                None if !self.is_script_path(context, &written) => return,
                // A path into a `.rs` module keeps its types' own resolution.
                None => self
                    .rust_spelling(context, &written)
                    .filter(|spelled| app.is_none_or(|app| spelled[0] != app)),
            };
            let Some(spelled) = spelled else {
                return;
            };
            let (at, span) = (first.name.span, first.span);
            let last = last.clone();
            let count = spelled.len();
            path.segments = spelled
                .into_iter()
                .enumerate()
                .map(|(index, text)| {
                    if index + 1 == count {
                        Segment {
                            name: rawr_runtime::item::Name {
                                text,
                                span: last.name.span,
                            },
                            ..last.clone()
                        }
                    } else {
                        Segment {
                            name: rawr_runtime::item::Name { text, span: at },
                            arguments: Box::default(),
                            span,
                        }
                    }
                })
                .collect();
        };
        // `dyn crate::core::widget::Operation` names its trait by the
        // path after `dyn`, which is respelled as a trait's.
        let path = |path: &mut Path, place: Place| {
            if path
                .segments
                .first()
                .is_some_and(|first| first.name.text.as_str() == DYN_SEGMENT)
                && path.segments.len() > 1
            {
                let mut segments = path.segments.to_vec();
                let marker = segments.remove(0);
                let mut traced = Path {
                    segments: segments.into_boxed_slice(),
                    ..path.clone()
                };
                respell(&mut traced, Place::Trait);
                path.segments = std::iter::once(marker)
                    .chain(traced.segments.into_vec())
                    .collect();
                return;
            }
            respell(path, place);
        };
        each_signature_path(item, &path);
    }

    /// The name the lowering knows the crate trait at `address` by: the
    /// path of [`Resolver::trait_names`] when another module's trait has its
    /// name, else its own name.
    fn known_trait_name(&self, address: Address) -> ImmutableString {
        self.trait_names
            .get(&address)
            .cloned()
            .unwrap_or(address.name)
    }

    /// The name each unit writes a trait of [`Resolver::trait_names`] by, its
    /// own or one it imports, with the path the trait is known by, so a
    /// body's `Shape::size(&c)` calls the trait the module names; and each
    /// trait a block declares, with its block, so a body's `Shape` in that
    /// block is the block's (#1708).
    fn source_trait_names(
        &self,
    ) -> BTreeMap<(program::source::Id, ImmutableString), rawr_resolve::Known> {
        let names = self
            .trait_names
            .keys()
            .map(|address| &address.name)
            .collect::<BTreeSet<_>>();
        let mut known = BTreeMap::<_, Vec<_>>::new();
        for unit in &self.units {
            let source = program::source::Id::from_index(unit.context.source.index());
            for name in &names {
                let path = ["self".into(), (*name).clone()];
                let resolved =
                    self.resolve_path(&unit.context, &path, Span::NONE, &mut BTreeSet::new());
                if let Ok(Target::Trait(address)) = resolved
                    && let Some(path) = self.trait_names.get(&address)
                {
                    known
                        .entry((source, (*name).clone()))
                        .or_default()
                        .push((None, path.clone()));
                }
            }
            for (block, declared) in &unit.blocks {
                for (name, (_, target)) in declared {
                    if let Target::Trait(address) = target
                        && let Some(path) = self.trait_names.get(address)
                    {
                        known
                            .entry((source, name.clone()))
                            .or_default()
                            .push((Some(*block), path.clone()));
                    }
                }
            }
        }
        known
            .into_iter()
            .map(|(key, names)| (key, names.into_boxed_slice()))
            .collect()
    }

    /// Each path of `item`'s signatures and bounds that names a crate
    /// trait, through its module (`m::Shape`, `rawr_resolve::Shape`,
    /// `crate::home::IntoView`), by a name a `use` gives it (`Shape as
    /// Outline`) or as a block around the item declares it, written as the
    /// one segment the trait is known by ([`Resolver::known_trait_name`]),
    /// its own arguments kept, as the module's scope resolves it; a std
    /// trait's name a `use` binds, written as the name the program knows
    /// the trait by (`std::io::Write` of `Write` after `use
    /// std::io::Write;`, `std_trait::known`); and a trait declaration whose
    /// name another trait has renamed to its path: two traits of one name
    /// are two items, as rustc's are.
    ///
    /// A trait's place that writes a crate or std trait's name nothing in
    /// scope binds (not the module's items, its `use`s and globs, the
    /// blocks around the item, or the prelude) is rustc's E0405: a trait is
    /// named through the scope of the module naming it, never by its name
    /// alone, nor by the path another item writes it by.
    fn write_trait_names(
        &self,
        context: &Context,
        item: &mut rawr_runtime::item::Parsed,
        around: &scope::Around<'_>,
    ) -> Result<(), Error> {
        use rawr_runtime::item::type_ref::{Path, Segment, DYN_SEGMENT};
        let refused = RefCell::new(None);
        let path = |path: &mut Path, place: Place| {
            let skip = usize::from(
                path.segments
                    .first()
                    .is_some_and(|first| first.name.text.as_str() == DYN_SEGMENT),
            );
            let place = if skip == 0 { place } else { Place::Trait };
            let written = &path.segments[skip..];
            let Some(last) = written.last() else {
                return;
            };
            let std_name = !rawr_runtime::std_table::traits_named(&last.name.text).is_empty();
            if !self.trait_spellings.contains(&last.name.text) && !std_name {
                return;
            }
            let (address, std) = match written {
                [only] => (
                    around.block_trait(&only.name.text).cloned(),
                    around.std_trait(&only.name.text),
                ),
                _ => (None, None),
            };
            let known = match (address, std) {
                (Some(address), _) => self.known_trait_name(address),
                // `Write` after `use std::io::Write;` is `std::io::Write`.
                (None, Some(definition)) => rawr_resolve::std_trait::known(definition).into(),
                (None, None) => {
                    let mut names = written
                        .iter()
                        .map(|segment| segment.name.text.clone())
                        .collect::<Vec<_>>();
                    if names.len() == 1 {
                        names.insert(0, "self".into());
                    }
                    match self.resolve_path(context, &names, path.span, &mut BTreeSet::new()) {
                        Ok(Target::Trait(address)) => self.known_trait_name(address),
                        Err(_)
                            if place == Place::Trait
                                && written.len() == 1
                                && !self.tables.binds(&context.address(&last.name.text))
                                && !around.binds(&last.name.text)
                                && !prelude_trait(&last.name.text) =>
                        {
                            refused
                                .borrow_mut()
                                .get_or_insert_with(|| rawr_resolve::unknown_trait(&last.name));
                            return;
                        }
                        _ => return,
                    }
                }
            };
            if let [only] = written
                && only.name.text == known
            {
                return;
            }
            let segment = Segment {
                name: rawr_runtime::item::Name {
                    text: known,
                    span: last.name.span,
                },
                ..last.clone()
            };
            path.segments = path.segments[..skip]
                .iter()
                .cloned()
                .chain(std::iter::once(segment))
                .collect();
            path.global = false;
        };
        each_signature_path(item, &path);
        if let rawr_runtime::item::Parsed::Trait(declared) = item {
            let address = around
                .block_trait(&declared.name.text)
                .cloned()
                .unwrap_or_else(|| context.address(&declared.name.text));
            if let Some(known) = self.trait_names.get(&address) {
                declared.name.text = known.clone();
            }
            for bound in declared
                .supertraits
                .iter_mut()
                .chain(declared.associated_bounds.iter_mut().flatten())
                .chain(
                    declared
                        .generics
                        .iter_mut()
                        .flat_map(|generic| generic.bounds.iter_mut()),
                )
            {
                path(bound, Place::Trait);
            }
        }
        refused.into_inner().map_or(Ok(()), Err)
    }

    /// `crate::…`, `rawr_resolve::…` or child-module paths that land in a `.rs`
    /// module of the current package, or name one, spelled through the
    /// app's crate name. A `use` that binds a `.rs` module (`use
    /// crate::units;`) so binds the app crate's module, and paths through
    /// the binding (`units::BONUS`) reach its items as rustc's do. One
    /// that goes through an import of a std or crate item, as
    /// `rawr_resolve::fmt::Display` after the parent's `use std::fmt;`, or
    /// `m::Display` after `m`'s `pub use std::fmt::Display;`, is that
    /// item's own path (`std::fmt::Display`).
    fn rust_spelling(
        &self,
        context: &Context,
        path: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        self.spelling_from(context, path, &mut BTreeSet::new())
    }

    /// [`Self::rust_spelling`], through no import in `active` again: a
    /// cycle of imports names nothing.
    fn spelling_from(
        &self,
        context: &Context,
        path: &[ImmutableString],
        active: &mut BTreeSet<Address>,
    ) -> Option<Vec<ImmutableString>> {
        if let Some(spelled) = self.crate_source_spelled(context, path) {
            return Some(spelled);
        }
        if let Some(mapped) = self.crate_source_path(context, path) {
            return self.spelling_from(context, &mapped, active);
        }
        let path = through_self(path);
        let first = path.first()?;
        let supers = path
            .iter()
            .take_while(|segment| *segment == "super")
            .count();
        let modules = context.namespace.modules();
        let mut absolute = Vec::with_capacity(path.len() + modules.len());
        if first == "crate" {
            absolute.extend_from_slice(&path[1..]);
        } else if supers > 0 {
            absolute.extend_from_slice(&modules[..modules.len().checked_sub(supers)?]);
            absolute.extend_from_slice(&path[supers..]);
        } else if first == "self" && path.len() > 1 {
            absolute.extend_from_slice(modules);
            absolute.extend_from_slice(&path[1..]);
        } else if self.is_child_module(context, first) {
            absolute.extend_from_slice(modules);
            absolute.extend_from_slice(path);
        } else if path.len() > 1
            && let Some(alias) = self.module_alias(context, first)
        {
            // `use crate::theme;` then `theme::text::base`: the path goes
            // on from the module the binding names, in that module's own
            // namespace, as rustc resolves it.
            let expanded = alias
                .path
                .iter()
                .chain(&path[1..])
                .cloned()
                .collect::<Vec<_>>();
            return self.spelling_from(&alias.context, &expanded, active);
        } else {
            return None;
        }
        if let Some(alias) = self.tables.rust_crate(context.package)
            && self.tables.names_native(context.package, &absolute)
        {
            return Some(
                std::iter::once(ImmutableString::from(alias))
                    .chain(absolute)
                    .collect(),
            );
        }
        self.imported_spelling(context, &absolute, active)
    }

    /// The crate spelling of the absolute path `absolute` of `context`'s
    /// package when one of its segments is an import of the module before
    /// it rather than a declaration there: `rawr_resolve::icon` from a module
    /// whose parent's `use rawr_resolve::*;` binds `icon` is the path that glob
    /// names, spelled from the glob's own module, as rustc follows it.
    fn imported_spelling(
        &self,
        context: &Context,
        absolute: &[ImmutableString],
        active: &mut BTreeSet<Address>,
    ) -> Option<Vec<ImmutableString>> {
        for (at, name) in absolute.iter().enumerate() {
            let address = Address {
                package: context.namespace.package().clone(),
                modules: absolute[..at].into(),
                name: name.clone(),
            };
            if let Some(declaration) = self.tables.declaration(&address) {
                if matches!(declaration.target, Target::Module) {
                    continue;
                }
                return None;
            }
            // An import `context` doesn't see spells nothing: the path is
            // its privacy error, as rustc's E0603.
            let import = self
                .tables
                .alias(&address)
                .or_else(|| self.tables.export(&address))
                .or_else(|| self.tables.glob(&address))
                .filter(|import| self.reaches(&import.reach, context))?;
            if !active.insert(address) {
                return None;
            }
            let expanded = import
                .path
                .iter()
                .chain(&absolute[at + 1..])
                .cloned()
                .collect::<Vec<_>>();
            return self.import_spelling(&import.context, expanded, active);
        }
        None
    }

    /// The spelling of `path`, an import's path in its module `context`
    /// expanded by the segments after it: [`Self::spelling_from`] for a
    /// path of this crate, and for one outside it, the std or crate path
    /// its first segment names through each `use` that binds it
    /// (`fmt::Display` after `use std::fmt;` is `std::fmt::Display`), as
    /// rustc resolves it. `None` where that first segment is an item of
    /// this crate, as an enum is the prefix of `use Shape::*;`'s paths, or
    /// where the path names nothing outside it.
    fn import_spelling(
        &self,
        context: &Context,
        path: Vec<ImmutableString>,
        active: &mut BTreeSet<Address>,
    ) -> Option<Vec<ImmutableString>> {
        // An import of a program module of a crate module's generic items
        // into a child it declares, as iced_core's `window` writes `pub use
        // redraw_request::RedrawRequest;`, is the child's route in the
        // crate, though the API holds no item there yet: the check asks
        // for it (`crate_source_spelled`).
        if let Some(spelled) = self.crate_source_spelled(context, &path) {
            return Some(spelled);
        }
        if self.is_script_path(context, &path) {
            return self.spelling_from(context, &path, active);
        }
        if let Some((address, alias)) = self.crate_alias(context, &path) {
            if !active.insert(address) {
                return None;
            }
            let expanded = alias.path.iter().chain(&path[1..]).cloned().collect();
            return self.import_spelling(&alias.context, expanded, active);
        }
        let first = path.first()?;
        if self.tables.declaration(&context.address(first)).is_some() {
            return None;
        }
        host_target(
            self.host,
            &path,
            Span::NONE,
            #[cfg(feature = "rust-import")]
            None,
        )
        .ok()?;
        Some(path)
    }

    fn resolve_path(
        &self,
        context: &Context,
        path: &[ImmutableString],
        reference: Span,
        active: &mut BTreeSet<Address>,
    ) -> Result<Target, Failure> {
        self.resolve_path_in(context, path, item::Namespace::Both, reference, active)
    }

    /// The item `path` names in `namespace`: of a module and a re-export of
    /// a function of its name (`mod button;` beside `pub use
    /// button::button;`), a value path such as a call names the function,
    /// as does any path from where the module is private.
    fn resolve_path_in(
        &self,
        context: &Context,
        path: &[ImmutableString],
        namespace: item::Namespace,
        reference: Span,
        active: &mut BTreeSet<Address>,
    ) -> Result<Target, Failure> {
        if let Some(spelled) = self.crate_source_spelled(context, path) {
            return self.resolve_any_path(context, &spelled, reference, active);
        }
        if let Some(mapped) = self.crate_source_path(context, path) {
            return self.resolve_path_in(context, &mapped, namespace, reference, active);
        }
        let path = through_self(path);
        let Some(first) = path.first() else {
            return Err(self.unknown_import(context, path, reference));
        };
        let supers = path
            .iter()
            .take_while(|segment| *segment == "super")
            .count();
        let modules = context.namespace.modules();
        let (package, base_modules, tail) = if supers > 0 {
            let Some(parent) = modules.len().checked_sub(supers) else {
                return Err(Failure {
                    primary: context.source,
                    secondary: None,
                    error: Error::InvalidImport {
                        path: path.join("::").into(),
                        reason: "too many leading `super` keywords".into(),
                        reference,
                        declaration: None,
                    },
                });
            };
            (context.package, &modules[..parent], &path[supers..])
        } else if first == "crate" {
            (context.package, &[][..], &path[1..])
        } else if first == "self" && path.len() > 1 {
            (context.package, modules, &path[1..])
        } else if self.is_child_module(context, first) {
            (context.package, context.namespace.modules(), path)
        } else if let Some(alias) = self.module_alias(context, first).filter(|_| path.len() > 1) {
            // `use rawr_resolve::config;` then `config::GAP`: expand the binding,
            // whose own path starts directly at a module.
            let expanded = alias
                .path
                .iter()
                .chain(&path[1..])
                .cloned()
                .collect::<Vec<_>>();
            return self.resolve_path_in(&alias.context, &expanded, namespace, reference, active);
        } else {
            return Err(self.unknown_import(context, path, reference));
        };
        let Some((name, tail_modules)) = tail.split_last() else {
            return Err(self.unknown_import(context, path, reference));
        };
        let mut modules = Vec::with_capacity(base_modules.len() + tail_modules.len());
        modules.extend_from_slice(base_modules);
        modules.extend_from_slice(tail_modules);
        if let Some(target) = self.rust_module_item(context, package, &modules, name, reference) {
            return target;
        }
        let package_name: ImmutableString = self.tables.package_name(package).into();
        let address = Address {
            package: package_name,
            modules: modules.into_boxed_slice(),
            name: name.clone(),
        };

        let beside = |declaration: &Declaration| {
            matches!(declaration.target, Target::Module)
                && self.tables.export(&address).is_some()
                && (namespace == item::Namespace::Value
                    || !self.reaches(&declaration.reach, context))
        };
        if let Some(declaration) = self.tables.declaration(&address)
            && !beside(declaration)
        {
            self.validate_visibility(context, &address, declaration, reference)?;
            return Ok(declaration.target.clone());
        }
        if let Some(export) = self.tables.export(&address) {
            self.validate_module_hops(context, &address, reference)?;
            if !self.reaches(&export.reach, context) {
                return Err(self.private_import(context, &address, export, reference, active));
            }
            if !active.insert(address.clone()) {
                return Err(Failure {
                    primary: context.source,
                    secondary: Some(export.source),
                    error: Error::InvalidImport {
                        path: path.join("::").into(),
                        reason: "cyclic public re-export".into(),
                        reference,
                        declaration: None,
                    },
                });
            }
            let target =
                self.resolve_any_path(&export.context, &export.path, export.span, active)?;
            let target = self.with_glob_values(&address, target, reference, active);
            active.remove(&address);
            return Ok(target);
        }
        // A private `use` is visible to the module's descendants, as in
        // Rust: `use crate::Preset;` inside `mod grid` reaches the root's
        // `use preset::Preset;`.
        if let Some(alias) = self.tables.alias(&address) {
            self.validate_module_hops(context, &address, reference)?;
            if !self.reaches(&alias.reach, context) {
                return Err(self.private_import(context, &address, alias, reference, active));
            }
            if !active.insert(address.clone()) {
                return Err(Failure {
                    primary: context.source,
                    secondary: Some(alias.source),
                    error: Error::InvalidImport {
                        path: path.join("::").into(),
                        reason: "cyclic import".into(),
                        reference,
                        declaration: None,
                    },
                });
            }
            let target = self.resolve_any_path(&alias.context, &alias.path, alias.span, active)?;
            active.remove(&address);
            return Ok(target);
        }
        // A name a private glob import binds, which the module's
        // descendants see as they see its private `use`s.
        if let Some(glob) = self.tables.glob(&address)
            && within(context, &address, address.modules.len())
            && active.insert(address.clone())
        {
            self.validate_module_hops(context, &address, reference)?;
            let target = self.resolve_any_path(&glob.context, &glob.path, glob.span, active)?;
            active.remove(&address);
            return Ok(target);
        }
        let from = base_modules.len();
        if let Some(target) =
            self.through_imported_module(context, &address, from, reference, active)
        {
            return target;
        }
        Err(self.unknown_import(context, path, reference))
    }

    /// `address` when one of its modules past the first `from` is an
    /// import of the module before it rather than a declaration there:
    /// `rawr_resolve::m::two` where the parent's `use crate::m;` binds `m` goes on
    /// from the module that import names, in the import's own module, as
    /// rustc resolves each segment through the scope of the one before it.
    /// `None` when every module is declared, or one is no import that
    /// reaches `context`.
    /// `target`, the macro a module's explicit `pub use` binds at
    /// `address`, with the functions and values a glob of the module binds
    /// at the name too: an import binds one namespace, so the glob's name
    /// stays in the others, as rustc binds each. A kept `events::widgets`
    /// holds `pub use crate::m as text;` beside its glob's function `text`,
    /// and `use events::widgets::text;` takes both.
    fn with_glob_values(
        &self,
        address: &Address,
        target: Target,
        reference: Span,
        active: &mut BTreeSet<Address>,
    ) -> Target {
        let Target::HostItem {
            definitions: macros,
            owner,
        } = target
        else {
            return target;
        };
        if macros.is_empty() || !macros.iter().all(|definition| definition.kind().is_macro()) {
            return Target::HostItem {
                definitions: macros,
                owner,
            };
        }
        let globbed = self.tables.beside_glob(address).cloned().and_then(|glob| {
            match self.resolve_any_path(&glob.context, &glob.path, reference, active) {
                Ok(Target::HostItem { definitions, owner }) => {
                    let values = definitions
                        .iter()
                        .filter(|definition| !definition.kind().is_macro())
                        .cloned()
                        .collect::<Vec<_>>();
                    (!values.is_empty()).then_some((values, owner))
                }
                _ => None,
            }
        });
        match globbed {
            Some((values, glob_owner)) => Target::HostItem {
                definitions: values.into_iter().chain(macros.into_vec()).collect(),
                owner: glob_owner.or(owner),
            },
            None => Target::HostItem {
                definitions: macros,
                owner,
            },
        }
    }

    fn through_imported_module(
        &self,
        context: &Context,
        address: &Address,
        from: usize,
        reference: Span,
        active: &mut BTreeSet<Address>,
    ) -> Option<Result<Target, Failure>> {
        let modules = &address.modules;
        for at in from..modules.len() {
            let module = Address {
                package: address.package.clone(),
                modules: modules[..at].into(),
                name: modules[at].clone(),
            };
            if let Some(declaration) = self.tables.declaration(&module) {
                if matches!(declaration.target, Target::Module) {
                    continue;
                }
                return None;
            }
            // A piece's `use crate::core;` in the program module its crate
            // module is globbed into, as iced_widget's `helpers` beside the
            // root's `pub use iced_renderer::core;`, binds the name the
            // root's re-export binds: it names its own address, so the path
            // goes on through the re-export, as rustc reads it.
            let import = [
                self.through_alias(&module),
                self.tables.export(&module),
                self.tables.glob(&module),
            ]
            .into_iter()
            .flatten()
            .find(|import| !self.names_itself(import, &module))
            .filter(|import| self.reaches(&import.reach, context))?;
            if !active.insert(module.clone()) {
                return None;
            }
            let expanded = import
                .path
                .iter()
                .chain(&modules[at + 1..])
                .chain(std::iter::once(&address.name))
                .cloned()
                .collect::<Vec<_>>();
            let target = self.resolve_any_path(&import.context, &expanded, reference, active);
            active.remove(&module);
            return Some(target);
        }
        None
    }

    /// Whether `import` names `address`, where it binds: `use
    /// crate::core;` in a program module of a crate module globbed into
    /// the crate's root, whose `core` the root's own `use` binds.
    fn names_itself(&self, import: &Export, address: &Address) -> bool {
        let Some((first, rest)) = import.path.split_first() else {
            return false;
        };
        let Some(module) = import.context.namespace.modules().first() else {
            return false;
        };
        if first != "crate" {
            return false;
        }
        let package = import.context.package;
        self.tables
            .crate_source_path(package, module, 0, rest)
            .and_then(|spelled| self.tables.crate_source_module(package, &spelled))
            .is_some_and(|mapped| {
                mapped.get(1..).is_some_and(|named| {
                    named
                        .iter()
                        .eq(address.modules.iter().chain(std::iter::once(&address.name)))
                })
            })
    }

    fn validate_visibility(
        &self,
        context: &Context,
        address: &Address,
        declaration: &Declaration,
        reference: Span,
    ) -> Result<(), Failure> {
        self.validate_module_hops(context, address, reference)?;
        if !self.reaches(&declaration.reach, context) {
            return Err(self.private(context, address, declaration, reference));
        }
        Ok(())
    }

    fn validate_module_hops(
        &self,
        context: &Context,
        address: &Address,
        reference: Span,
    ) -> Result<(), Failure> {
        for depth in 0..address.modules.len() {
            let module_address = Address {
                package: address.package.clone(),
                modules: address.modules[..depth].into(),
                name: address.modules[depth].clone(),
            };
            let Some(module) = self.tables.declaration(&module_address) else {
                return Err(self.unknown_import(context, &[], reference));
            };
            if !self.reaches(&module.reach, context) {
                return Err(self.private(context, &module_address, module, reference));
            }
        }
        Ok(())
    }

    /// rustc's E0603 for a path to `declaration`, an item private to a
    /// module `context` is outside of.
    fn private(
        &self,
        context: &Context,
        address: &Address,
        declaration: &Declaration,
        reference: Span,
    ) -> Failure {
        Failure {
            primary: context.source,
            secondary: Some(declaration.source),
            error: Error::PrivateItem {
                item: self.private_kind(&declaration.target),
                name: address.name.clone(),
                reference: last_segment(reference, &address.name),
                declaration: Some(declaration.span),
                detail: None,
            },
        }
    }

    /// rustc's E0603 for a path to `import`, a `use` binding at `address`
    /// that `context` is outside of the reach of: named by what it binds,
    /// as "function import `f` is private".
    fn private_import(
        &self,
        context: &Context,
        address: &Address,
        import: &Export,
        reference: Span,
        active: &mut BTreeSet<Address>,
    ) -> Failure {
        let mut imported = None;
        if active.insert(address.clone()) {
            // A std item is the kind std declares it as, as `Display` is a
            // trait, though Rawr holds it as a module.
            imported = self
                .import_spelling(&import.context, import.path.to_vec(), &mut BTreeSet::new())
                .and_then(|spelled| std_private(&spelled.join("::")))
                .or_else(|| {
                    self.resolve_any_path(&import.context, &import.path, import.span, active)
                        .ok()
                        .map(|target| self.private_kind(&target))
                })
                .and_then(Private::imported);
            active.remove(address);
        }
        Failure {
            primary: context.source,
            secondary: Some(import.source),
            error: Error::PrivateItem {
                item: imported.unwrap_or(Private::Import(rawr_resolve::Imported::Function)),
                name: address.name.clone(),
                reference: last_segment(reference, &address.name),
                declaration: Some(import.written),
                detail: self
                    .referent(context, import, &address.name, reference)
                    .map(|referent| Box::new(rawr_resolve::Detail::Import(referent))),
            },
        }
    }

    /// The crate item `import` binds as `bound`, when it is declared in
    /// the import's file, with whether `context` sees it, and the path
    /// rustc suggests in place of `written`, the path naming the import.
    fn referent(
        &self,
        context: &Context,
        import: &Export,
        bound: &ImmutableString,
        written: Span,
    ) -> Option<rawr_resolve::Referent> {
        let (origin, path) = self.origin(&import.context, &import.path);
        let (address, declaration) = self.declared_at(&origin, &path)?;
        let file = |source: source::Id| self.evidence[source.index()].identity();
        // rustc names the item by its own path when the use reaches it
        // by the import's name, and by the import's path otherwise.
        let instead = if *bound == address.name && self.sees(context, &address, &declaration.reach)
        {
            Some(rawr_resolve::Instead::Item(rustc_path(context, &address)))
        } else {
            let modules = import.path.split_last().map(|(_, modules)| modules);
            modules
                .filter(|modules| !modules.is_empty())
                .map(|modules| {
                    let segments = modules.iter().chain(std::iter::once(bound));
                    let path = segments.map(ImmutableString::as_str).collect::<Vec<_>>();
                    rawr_resolve::Instead::Import(path.join("::").into())
                })
        };
        (file(declaration.source) == file(import.source)).then(|| rawr_resolve::Referent {
            item: self.private_kind(&declaration.target),
            name: address.name.clone(),
            declaration: declaration.span,
            visible: self.reaches(&declaration.reach, context),
            instead,
            written,
        })
    }

    /// Whether `context` sees the item at `address`, which is visible
    /// where `reach` says: each module on its path, and the item itself.
    fn sees(&self, context: &Context, address: &Address, reach: &rawr_resolve::Reach) -> bool {
        self.reaches(reach, context)
            && self
                .validate_module_hops(context, address, Span::NONE)
                .is_ok()
    }

    /// `failure`, a private module on the path `call` names from
    /// `context`, with the item the path goes on to, as rustc labels it:
    /// "function `f` is not publicly re-exported", or a public re-export
    /// of it the use could name.
    fn through_private(
        &self,
        context: &Context,
        call: &QualifiedCall,
        mut failure: Failure,
    ) -> Failure {
        let Error::PrivateItem {
            item: Private::Module,
            name,
            detail: detail @ None,
            ..
        } = &mut failure.error
        else {
            return failure;
        };
        let Some(outer) = call.path.last().filter(|outer| *outer != name) else {
            return failure;
        };
        let (origin, path) = self.origin(context, &call.path);
        let Some((address, declaration)) = self.declared_at(&origin, &path) else {
            return failure;
        };
        let item = self.used_kind(context, declaration, call).0;
        // A public `use` of the item the use sees, of the item's name.
        let reexport = self
            .tables
            .exports()
            .filter(|(at, export)| {
                at.name == *outer
                    && at.package == address.package
                    && self.sees(context, at, &export.reach)
            })
            .find(|(_, export)| {
                let mut active = BTreeSet::new();
                self.resolve_any_path(&export.context, &export.path, export.span, &mut active)
                    .is_ok_and(|target| target == declaration.target)
            })
            .map(|(at, _)| rustc_path(context, at));
        *detail = Some(Box::new(rawr_resolve::Detail::Through(
            rawr_resolve::Beyond {
                item,
                name: outer.clone(),
                reference: call.name_span,
                reexport,
                written: call.path_span,
            },
        )));
        failure
    }

    /// What `declaration`, the item `call` names, is as rustc names it at
    /// that use: a struct named as a value is its constructor, a unit
    /// struct's or a tuple struct's, which comes with its fields.
    fn used_kind(
        &self,
        context: &Context,
        declaration: &Declaration,
        call: &QualifiedCall,
    ) -> (Private, Option<rawr_resolve::Fields>) {
        let item = self.private_kind(&declaration.target);
        let text = self.evidence[context.source.index()].text();
        if item != Private::Struct || !value_use(text, call.path_span) {
            return (item, None);
        }
        let declared = self
            .units
            .iter()
            .filter(|unit| unit.context.source == declaration.source)
            .find_map(|unit| {
                unit.parsed.items().iter().find_map(|parsed| match parsed {
                    rawr_runtime::item::Parsed::Struct(declared)
                        if declared.name.span == declaration.span =>
                    {
                        Some((&unit.context, declared))
                    }
                    _ => None,
                })
            });
        let Some((declaring, declared)) = declared else {
            return (item, None);
        };
        match declared.form {
            rawr_runtime::item::StructForm::Unit => (Private::UnitStruct, None),
            rawr_runtime::item::StructForm::Tuple => {
                let opens = |field: &rawr_runtime::item::Field| {
                    declaring
                        .namespace
                        .opens_to(field.visibility.as_ref(), &context.namespace)
                };
                let fields = declared
                    .fields
                    .first()
                    .zip(declared.fields.last())
                    .filter(|_| !declared.fields.iter().all(opens))
                    .map(|(first, last)| {
                        let start = first
                            .visibility
                            .as_ref()
                            .map_or(first.span, |visibility| visibility.span);
                        Span::new(start.start(), last.span.end())
                    });
                let private = declared
                    .fields
                    .iter()
                    .filter(|field| field.visibility.is_none() && !opens(field))
                    .map(|field| field.span.start())
                    .collect();
                let count = declared.fields.len();
                (
                    Private::TupleStructConstructor,
                    Some(rawr_resolve::Fields {
                        fields,
                        private,
                        count,
                    }),
                )
            }
            _ => (item, None),
        }
    }

    /// `failure`, a private struct `call` names from `context`, as rustc
    /// names it where the use is a value: a unit struct, or a tuple
    /// struct's constructor.
    fn private_value(
        &self,
        context: &Context,
        call: &QualifiedCall,
        mut failure: Failure,
    ) -> Failure {
        let Error::PrivateItem {
            item: item @ Private::Struct,
            name,
            declaration: Some(declared),
            detail: detail @ None,
            ..
        } = &mut failure.error
        else {
            return failure;
        };
        if call.path.last() != Some(name) {
            return failure;
        }
        let (origin, path) = self.origin(context, &call.path);
        let Some((_, declaration)) = self
            .declared_at(&origin, &path)
            .filter(|(_, declaration)| declaration.span == *declared)
        else {
            return failure;
        };
        let (used, fields) = self.used_kind(context, declaration, call);
        *item = used;
        *detail = fields.map(|fields| Box::new(rawr_resolve::Detail::Constructor(fields)));
        failure
    }

    /// What `target` is, as rustc names it in E0603.
    fn private_kind(&self, target: &Target) -> Private {
        match target {
            Target::Module => Private::Module,
            Target::Trait(_) => Private::Trait,
            Target::Type(resolved::Target::Script { definition, .. })
                if self.tables.variants(definition).is_some() =>
            {
                Private::Enum
            }
            Target::Type(resolved::Target::Alias(_)) => Private::TypeAlias,
            Target::Type(_) => Private::Struct,
            Target::Item(_) | Target::HostItem { .. } | Target::HostModuleItem { .. } => {
                Private::Function
            }
        }
    }

    /// A path that starts with `::` names an outside crate, as in Rust:
    /// `::config::GAP` is an error when `config` is a module of this crate.
    fn reject_local_global(
        &self,
        context: &Context,
        path: &[ImmutableString],
        reference: Span,
    ) -> Result<(), Failure> {
        let Some(first) = path.first() else {
            return Ok(());
        };
        let local = matches!(first.as_str(), "crate" | "self" | "super" | "Self")
            || self.is_script_path(context, path)
            || self.module_alias(context, first).is_some();
        if !local {
            return Ok(());
        }
        Err(Failure {
            primary: context.source,
            secondary: None,
            error: rawr_resolve::not_a_crate(first, reference),
        })
    }

    /// A path in a body whose module exists but has no item of its last
    /// segment's name is rustc's E0425 "cannot find value `X` in module
    /// `m`", not the E0432 of an unresolved `use`.
    fn not_in_module(&self, context: &Context, call: &QualifiedCall, failure: Failure) -> Failure {
        let Error::UnknownImport { .. } = failure.error else {
            return failure;
        };
        let Some((item, owner)) = call.path.split_last() else {
            return failure;
        };
        let mut active = BTreeSet::new();
        match self.resolve_path(context, owner, call.owner_span, &mut active) {
            Ok(Target::Module) => Failure {
                error: Error::NotInModule {
                    module: owner.join("::").into(),
                    item: item.clone(),
                    reference: call.name_span,
                },
                ..failure
            },
            _ => failure,
        }
    }

    /// rustc's E0433 for `path`, written at `written` in a body or a type,
    /// that `failure` refuses as an unresolved import where a module on the
    /// way has no module of the next segment's name: "cannot find `c` in
    /// `a`" at that segment, not the E0432 of an unresolved `use`. A miss
    /// of the last segment is the item's own error (`not_in_module`).
    fn missing_segment(
        &self,
        context: &Context,
        path: &[ImmutableString],
        segment_span: impl Fn(usize) -> Option<Span>,
        failure: Failure,
    ) -> Failure {
        let Error::UnknownImport {
            missing: Unresolved::Path,
            ..
        } = failure.error
        else {
            return failure;
        };
        let Some((end, reference)) = self
            .found_module(context, path)
            .filter(|end| end + 1 < path.len())
            .and_then(|end| Some((end, segment_span(end)?)))
        else {
            return failure;
        };
        let (segment, module) = (&path[end], &path[end - 1]);
        Failure {
            error: Error::StdPath {
                code: "E0433",
                message: format!("cannot find `{segment}` in `{module}`").into(),
                label: Some(format!("could not find `{segment}` in `{module}`").into()),
                note: None,
                reference,
            },
            ..failure
        }
    }

    fn unknown_import(
        &self,
        context: &Context,
        path: &[ImmutableString],
        reference: Span,
    ) -> Failure {
        Failure {
            primary: context.source,
            secondary: None,
            error: Error::UnknownImport {
                path: path.join("::").into(),
                reference,
                missing: Unresolved::Path,
            },
        }
    }

    /// Whether `qualified`, a dependency path a `use` in `context` names,
    /// is a miss against native code's retained facades rather than a
    /// macro: they hold no item there, and rustc hasn't resolved a macro
    /// there either.
    fn missed_macro_use(&self, context: &Context, qualified: &str) -> bool {
        #[cfg(feature = "rust-import")]
        return self.native.as_deref().is_some_and(|capture| {
            capture
                .at(program::source::Id::from_index(context.source.index()))
                .missing_binding(self.host, qualified)
        }) && self.tables.prelude().is_none_or(|prelude| {
            rawr_resolve::resolved_macro_use(
                prelude.project(),
                &crate::manifest::script::home(),
                qualified,
            )
            .is_none()
        });
        #[cfg(not(feature = "rust-import"))]
        {
            let _ = (context, qualified);
            false
        }
    }

    /// The crates this package's paths may start with, as rustc's extern
    /// prelude has them. `None` for a host's one in-memory file, whose host
    /// decides what it reaches.
    fn prelude(&self) -> Option<rawr_resolve::extern_prelude::Prelude> {
        self.tables.prelude().cloned()
    }

    /// Whether `root`, a path's first segment in `context`, names no crate,
    /// module or item in scope, where rustc stops resolving the path.
    fn unresolved_root(&self, context: &Context, root: &str) -> bool {
        let address = context.address(root);
        // A `use` binds the name, unless it is `use root;` itself.
        let bound = |used: Option<&Export>| {
            used.is_some_and(|export| {
                export.path.first().map(ImmutableString::as_str) != Some(root)
            })
        };
        !matches!(
            root,
            "std" | "core" | "alloc" | "crate" | "self" | "super" | "Self"
        ) && self.tables.declaration(&address).is_none()
            && !bound(self.tables.export(&address))
            && !bound(self.tables.alias(&address))
            && !bound(self.tables.glob(&address))
            && self.host.entry(root).is_none()
            && !self.tables.reaches(root)
    }

    /// What `path` in `context` names in this crate or another. A probe: a
    /// crate's miss it finds isn't recorded.
    fn probe(&self, context: &Context, path: &[ImmutableString]) -> Option<Target> {
        if self.is_script_path(context, path) {
            self.resolve_path(context, path, Span::NONE, &mut BTreeSet::new())
                .ok()
        } else {
            host_target(
                self.host,
                path,
                Span::NONE,
                #[cfg(feature = "rust-import")]
                None,
            )
            .ok()
        }
    }

    /// Whether `path` in `context` names a module of this crate or of
    /// another.
    fn names_module(&self, context: &Context, path: &[ImmutableString]) -> bool {
        matches!(
            self.probe(context, path),
            Some(Target::Module | Target::HostModuleItem { .. })
        )
    }

    /// The kind of value `path` in `context` names, as rustc's E0432 names
    /// a value where the path needs a module or a type: `function` or
    /// `constant`.
    fn value_noun(&self, context: &Context, path: &[ImmutableString]) -> Option<&'static str> {
        match self.probe(context, path)? {
            Target::Item(key) if key.kind() == rawr_runtime::item::Kind::Function => {
                Some("function")
            }
            Target::HostItem { definitions, .. } => match definitions.first()?.kind() {
                host::item::Kind::Value => Some("constant"),
                host::item::Kind::Function | host::item::Kind::IntrinsicFunction => {
                    Some("function")
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// The longest proper prefix of `path` in `context` that names a module,
    /// by its length.
    fn found_module(&self, context: &Context, path: &[ImmutableString]) -> Option<usize> {
        (1..path.len())
            .rev()
            .find(|&end| self.names_module(context, &path[..end]))
    }

    /// The module `module` names in `context`, as rustc's E0432 names it:
    /// its path from its crate's root, or the crate's name for a crate's
    /// root.
    fn rustc_module(&self, context: &Context, module: &[ImmutableString]) -> ImmutableString {
        let here = context.namespace.modules();
        let supers = module
            .iter()
            .take_while(|segment| *segment == "super")
            .count();
        let absolute = match module {
            [first, rest @ ..] if first == "crate" => rest.to_vec(),
            [first, rest @ ..] if first == "self" => [here, rest].concat(),
            _ if supers > 0 => {
                let parent = &here[..here.len().saturating_sub(supers)];
                [parent, &module[supers..]].concat()
            }
            [first, ..] if self.is_child_module(context, first) => [here, module].concat(),
            // Another crate's module, named from its root.
            [_, rest @ ..] if !rest.is_empty() && !self.is_script_path(context, module) => {
                rest.to_vec()
            }
            _ => module.to_vec(),
        };
        absolute.join("::").into()
    }

    /// rustc's E0432, or its E0433 where the path's first segment names no
    /// crate, for the `use` of `path` (written as `tree`, its name at
    /// `reference`) that `failure` refuses with no more than its path.
    fn unresolved_use(
        &self,
        context: &Context,
        tree: &rawr_runtime::item::UseTree,
        path: &[ImmutableString],
        reference: Span,
        failure: Failure,
    ) -> Failure {
        let Error::UnknownImport {
            reference: at,
            missing: Unresolved::Path,
            ..
        } = &failure.error
        else {
            return failure;
        };
        if *at != reference {
            return failure;
        }
        // The miss is at this `use`'s own span, so it is this module's,
        // though its path went on through another module's import, whose
        // context it failed in (`through_imported_module`).
        let failure = Failure {
            primary: context.source,
            ..failure
        };
        // A program module of a crate module's generic items misses only
        // what the crates hold, so its miss is asked for by the crate path
        // the `use` spells, as `crate::futures::futures::channel::oneshot`
        // in iced_runtime is through its `pub use iced_futures as futures;`
        // and iced_futures's `pub use futures;`, never by the program's
        // own spelling, which no demand gives.
        if context
            .namespace
            .modules()
            .first()
            .is_some_and(|module| rawr_runtime::naming::is_name(module))
            && let Some(spelled) = self.rust_spelling(context, path)
        {
            return Failure {
                error: Error::UnknownImport {
                    path: spelled.join("::").into(),
                    reference,
                    missing: Unresolved::Path,
                },
                ..failure
            };
        }
        let written = match tree {
            rawr_runtime::item::UseTree::Path(prefix, _)
            | rawr_runtime::item::UseTree::Group { prefix, .. }
            | rawr_runtime::item::UseTree::Glob { prefix, .. } => &prefix.segments,
        };
        // The span of the segment at `index`, as the `use` writes it.
        let segment = |index: usize| {
            written
                .get(index)
                .filter(|segment| path.get(index) == Some(&segment.name.text))
                .map(|segment| segment.name.span)
        };
        let error = match path {
            [root] if self.unresolved_root(context, root) => Error::UnknownImport {
                path: root.clone(),
                reference,
                missing: Unresolved::Crate,
            },
            [root, _, ..] if self.unresolved_root(context, root) => match segment(0) {
                Some(span) => Error::UnknownType {
                    name: root.clone(),
                    reference: span,
                    path: true,
                    imports: Box::default(),
                },
                None => return failure,
            },
            _ => match self.found_module(context, path) {
                Some(end) if end + 1 == path.len() => Error::UnknownImport {
                    path: path.join("::").into(),
                    reference,
                    missing: Unresolved::Item {
                        module: self.rustc_module(context, &path[..end]),
                        segment: reference,
                    },
                },
                Some(end) if let Some(span) = segment(end) => {
                    let module = self.rustc_module(context, &path[..end]);
                    Error::UnknownImport {
                        path: path[..=end].join("::").into(),
                        reference: span,
                        missing: match self.value_noun(context, &path[..=end]) {
                            Some(noun) => Unresolved::Value { noun, module },
                            None => Unresolved::Module(module),
                        },
                    }
                }
                _ => return failure,
            },
        };
        Failure { error, ..failure }
    }

    /// rustc's E0425 for the type path `path` into a module of this crate
    /// that `failure` refuses as an unresolved import: the module has no
    /// type of its last segment's name. E0405 where `noun` is `trait`, the
    /// path an impl's trait. So for a std module the path reaches through
    /// an import (`rawr_resolve::fmt::Missing` after `use std::fmt;`), which std's
    /// table refuses as having no item of the name.
    fn unresolved_type_path(
        &self,
        context: &Context,
        path: &rawr_runtime::item::type_ref::Path,
        noun: &str,
        failure: Failure,
    ) -> Failure {
        let segments = path_segments(path);
        match (&failure.error, path.segments.last()) {
            (
                Error::UnknownImport {
                    reference,
                    missing: Unresolved::Path | Unresolved::Item { .. },
                    ..
                },
                Some(last),
            ) if *reference == path.span
                && self.found_module(context, &segments) == Some(segments.len() - 1) =>
            {
                if noun == "trait" {
                    let module = segments[..segments.len() - 1].join("::");
                    return Failure {
                        error: Error::StdPath {
                            code: "E0405",
                            message: format!(
                                "cannot find trait `{}` in module `{module}`",
                                last.name.text
                            )
                            .into(),
                            label: Some(format!("not found in `{module}`").into()),
                            note: None,
                            reference: last.name.span,
                        },
                        ..failure
                    };
                }
                Failure {
                    error: Error::UnknownType {
                        name: segments.join("::").into(),
                        reference: last.name.span,
                        path: false,
                        imports: Box::default(),
                    },
                    ..failure
                }
            }
            _ => failure,
        }
    }

    /// rustc's error for a type path another crate's module doesn't
    /// resolve, which `error` reports at the whole path: E0433 at its first
    /// segment where that names no crate or module in scope, else E0425 at
    /// its last. A path through a module the unit's `use`s bind, by
    /// `modules`, names the module's own path, as rustc resolves it, which
    /// a miss demands from the crate; the report writes the module as the
    /// source does.
    fn unresolved_type(
        &self,
        context: &Context,
        modules: &BTreeMap<ImmutableString, ImmutableString>,
        error: Error,
    ) -> Error {
        let error = self.unresolved_type_written(context, error);
        let Error::UnknownType {
            name,
            reference,
            path: false,
            imports,
        } = &error
        else {
            return error;
        };
        let Some(qualified) = name
            .split_once("::")
            .and_then(|(root, rest)| Some(format!("{}::{rest}", modules.get(root)?)))
        else {
            return error;
        };
        Error::UnknownType {
            name: qualified.into(),
            reference: *reference,
            path: false,
            imports: imports.clone(),
        }
    }

    /// [`Self::unresolved_type`]'s error at the path as it is written.
    fn unresolved_type_written(&self, context: &Context, error: Error) -> Error {
        let Error::UnknownType {
            name,
            reference,
            path: false,
            ..
        } = &error
        else {
            return error;
        };
        let (Some((root, _)), Some((_, last))) = (name.split_once("::"), name.rsplit_once("::"))
        else {
            return error;
        };
        let start = reference.start();
        // The spans below are the path's own only where it is written as
        // `name` is, on one line.
        if text_end(start, name) != reference.end() {
            return error;
        }
        if self.unresolved_root(context, root) {
            return Error::UnknownType {
                name: root.into(),
                reference: Span::new(start, text_end(start, root)),
                path: true,
                imports: Box::default(),
            };
        }
        let last_start = text_end(start, &name[..name.len() - last.len()]);
        Error::UnknownType {
            name: name.clone(),
            reference: Span::new(last_start, reference.end()),
            path: false,
            imports: Box::default(),
        }
    }
}

/// The span of `path`'s segment at `index`, where `written` is `path` as
/// written on one line with no blanks: `None` where it is written another
/// way.
fn written_segment(path: &[ImmutableString], written: Span, index: usize) -> Option<Span> {
    let start = written.start();
    if text_end(start, &path.join("::")) != written.end() {
        return None;
    }
    let segment = path.get(index)?;
    let before = path[..index]
        .iter()
        .map(|segment| segment.chars().count() + 2)
        .sum::<usize>();
    let mut at = start;
    for _ in 0..before {
        at.advance();
    }
    Some(Span::new(at, text_end(at, segment)))
}

/// The position `text` ends at when it starts at `position` on one line.
fn text_end(mut position: rawr_runtime::Position, text: &str) -> rawr_runtime::Position {
    for _ in text.chars() {
        position.advance();
    }
    position
}

/// `self::super::m` is `rawr_resolve::m`: a leading `self` stays in the module
/// the next `super` leaves.
fn through_self(path: &[ImmutableString]) -> &[ImmutableString] {
    match path {
        [first, second, ..] if first == "self" && second == "super" => &path[1..],
        _ => path,
    }
}

/// The first segment of a path in a body: a name, or `self` before `::`,
/// which names the current module as rustc reads it.
fn path_head(tokens: &[rawr_runtime::item::BodyToken], index: usize) -> Option<ImmutableString> {
    use rawr_runtime::item::BodyTokenKind as Kind;

    match tokens[index].kind() {
        Kind::Identifier(name) => Some(name.clone()),
        Kind::SelfValue
            if tokens
                .get(index + 1)
                .is_some_and(|token| matches!(token.kind(), Kind::DoubleColon)) =>
        {
            Some("self".into())
        }
        _ => None,
    }
}

/// The paths of more than one segment `body` calls or names.
fn qualified_calls(body: &rawr_runtime::item::BodySyntax) -> Vec<QualifiedCall> {
    fn collect(syntax: &rawr_runtime::item::BodySyntax, output: &mut Vec<QualifiedCall>) {
        let tokens = syntax.tokens();
        let mut index = 0;

        while index < tokens.len() {
            let Some(first) = path_head(tokens, index) else {
                index += 1;
                continue;
            };
            if index > 0
                && matches!(
                    tokens[index - 1].kind(),
                    rawr_runtime::item::BodyTokenKind::DoubleColon
                )
            {
                index += 1;
                continue;
            }

            let mut segments = vec![(first, tokens[index].span())];
            let mut end = index;
            while end + 2 < tokens.len()
                && matches!(
                    tokens[end + 1].kind(),
                    rawr_runtime::item::BodyTokenKind::DoubleColon
                )
            {
                let rawr_runtime::item::BodyTokenKind::Identifier(name) = tokens[end + 2].kind()
                else {
                    break;
                };
                segments.push((name.clone(), tokens[end + 2].span()));
                end += 2;
            }

            // `crate::name!` calls the program's `#[macro_export]` macro,
            // which the lowering expands where it is called.
            let exported_call = segments.len() == 2
                && segments[0].0.as_str() == "crate"
                && tokens.get(end + 1).is_some_and(|token| {
                    matches!(token.kind(), rawr_runtime::item::BodyTokenKind::Bang)
                });
            if segments.len() >= 2 && !exported_call {
                let owner_end = segments[segments.len() - 2].1.end();
                let path_end = segments[segments.len() - 1].1.end();
                output.push(QualifiedCall {
                    path: segments
                        .iter()
                        .map(|(name, _)| name.clone())
                        .collect::<Vec<_>>()
                        .into_boxed_slice(),
                    path_span: Span::new(segments[0].1.start(), path_end),
                    owner_span: Span::new(segments[0].1.start(), owner_end),
                    name_span: segments[segments.len() - 1].1,
                });
            }
            index = end.saturating_add(1);
        }
    }

    let mut output = Vec::new();
    collect(body, &mut output);
    output
}

/// The paths `body`'s patterns name a type through a module by, each with
/// its owner's span.
fn qualified_pattern_owners(
    body: &rawr_runtime::item::BodySyntax,
) -> Vec<(Box<[ImmutableString]>, Span)> {
    fn collect_paths(
        tokens: &[rawr_runtime::item::BodyToken],
        output: &mut Vec<(Box<[ImmutableString]>, Span)>,
    ) {
        let mut index = 0;
        while index < tokens.len() {
            let Some(first) = path_head(tokens, index) else {
                index += 1;
                continue;
            };
            if index > 0
                && matches!(
                    tokens[index - 1].kind(),
                    rawr_runtime::item::BodyTokenKind::DoubleColon
                )
            {
                index += 1;
                continue;
            }

            let mut segments = vec![(first, tokens[index].span())];
            let mut end = index;
            while end + 2 < tokens.len()
                && matches!(
                    tokens[end + 1].kind(),
                    rawr_runtime::item::BodyTokenKind::DoubleColon
                )
            {
                let rawr_runtime::item::BodyTokenKind::Identifier(name) = tokens[end + 2].kind()
                else {
                    break;
                };
                segments.push((name.clone(), tokens[end + 2].span()));
                end += 2;
            }

            if segments.len() >= 3 {
                let owner_end = segments[segments.len() - 2].1.end();
                output.push((
                    segments[..segments.len() - 1]
                        .iter()
                        .map(|(name, _)| name.clone())
                        .collect::<Vec<_>>()
                        .into_boxed_slice(),
                    Span::new(segments[0].1.start(), owner_end),
                ));
            }
            index = end.saturating_add(1);
        }
    }

    fn collect(
        syntax: &rawr_runtime::item::BodySyntax,
        output: &mut Vec<(Box<[ImmutableString]>, Span)>,
    ) {
        use rawr_runtime::item::BodyTokenKind as Kind;

        let tokens = syntax.tokens();
        for match_start in
            (0..tokens.len()).filter(|index| matches!(tokens[*index].kind(), Kind::Match))
        {
            let Some(open) = tokens[match_start + 1..]
                .iter()
                .position(|token| matches!(token.kind(), Kind::LeftBrace))
                .map(|offset| match_start + 1 + offset)
            else {
                continue;
            };
            let mut arm_start = open + 1;
            let mut index = arm_start;
            let mut depth = 0_usize;
            let mut pattern_end = None;

            while index < tokens.len() {
                match tokens[index].kind() {
                    Kind::LeftParen | Kind::LeftBracket | Kind::LeftBrace => depth += 1,
                    Kind::RightParen | Kind::RightBracket if depth > 0 => depth -= 1,
                    Kind::RightBrace if depth > 0 => depth -= 1,
                    Kind::RightBrace => break,
                    Kind::If if depth == 0 && pattern_end.is_none() => {
                        pattern_end = Some(index);
                    }
                    Kind::DoubleArrow if depth == 0 => {
                        collect_paths(&tokens[arm_start..pattern_end.unwrap_or(index)], output);
                        pattern_end = Some(index);
                    }
                    Kind::Comma if depth == 0 && pattern_end.is_some() => {
                        arm_start = index + 1;
                        pattern_end = None;
                    }
                    _ => {}
                }
                index += 1;
            }
        }
    }

    let mut output = Vec::new();
    collect(body, &mut output);
    output
}

/// The bodies of `unit`, whose paths it resolves: its items' functions',
/// and its statements' (#1141), lexed into `statements`.
fn unit_bodies<'a>(
    unit: &'a rawr_runtime::parse::Unit,
    statements: &'a mut Option<rawr_runtime::item::BodySyntax>,
) -> Vec<&'a rawr_runtime::item::BodySyntax> {
    let (items, first, script) = unit.parts();
    *statements = first.map(|_| rawr_runtime::parser::statement_syntax(script));
    let mut bodies = items
        .iter()
        .flat_map(|parsed| match parsed {
            rawr_runtime::item::Parsed::Function(function) => std::slice::from_ref(function),
            rawr_runtime::item::Parsed::Impl(rawr_runtime::item::Impl { functions, .. })
            | rawr_runtime::item::Parsed::Trait(rawr_runtime::item::Trait { functions, .. }) => {
                functions
            }
            rawr_runtime::item::Parsed::Module(_)
            | rawr_runtime::item::Parsed::Use(_)
            | rawr_runtime::item::Parsed::Struct(_)
            | rawr_runtime::item::Parsed::Enum(_)
            | rawr_runtime::item::Parsed::TypeAlias(_) => &[],
        })
        .map(|function| &function.body_syntax)
        .collect::<Vec<_>>();
    bodies.extend(statements.as_ref());
    bodies
}

/// The path rustc suggests naming the item at `address` by from
/// `context`: its modules and name, through `crate::` outside the crate's
/// root.
fn rustc_path(context: &Context, address: &Address) -> ImmutableString {
    let root = context.namespace.modules().is_empty();
    let mut segments: Vec<&str> = Vec::with_capacity(address.modules.len() + 2);
    if !root {
        segments.push("crate");
    }
    segments.extend(address.modules.iter().map(ImmutableString::as_str));
    segments.push(&address.name);
    segments.join("::").into()
}

/// Whether the path at `path` in `text` names a value, as a call, an
/// operand or an argument does, and not a type, which follows a `:`, a
/// `->`, a `<` or an `as`, or comes before a struct literal's `{`.
fn value_use(text: &str, path: Span) -> bool {
    let line = |position: rawr_runtime::Position| {
        let line = text.split('\n').nth(position.line()?.checked_sub(1)?)?;
        Some(line.chars().collect::<Vec<_>>())
    };
    let (Some(first), Some(last)) = (line(path.start()), line(path.end())) else {
        return true;
    };
    let start = path.start().position().unwrap_or(1).saturating_sub(1);
    let end = path.end().position().unwrap_or(1).saturating_sub(1);
    let after: String = last.iter().skip(end).collect();
    let after = after.trim_start();
    if after.starts_with('{') || after.starts_with('<') {
        return false;
    }
    let before: String = first.iter().take(start).collect();
    let mut before = before.trim_end();
    // A borrow of a type is a type too.
    while let Some(stripped) = before
        .strip_suffix("&mut")
        .or_else(|| before.strip_suffix('&'))
    {
        before = stripped.trim_end();
    }
    let typed = before.ends_with("->")
        || before.ends_with('<')
        || (before.ends_with(':') && !before.ends_with("::"))
        || before.ends_with(" as")
        || before.ends_with("impl")
        || before.ends_with("dyn");
    !typed
}

/// The end of `reference` that names `name`, where rustc's E0603 points:
/// `make_sausage` of `sausage_factory::make_sausage`.
fn last_segment(reference: Span, name: &str) -> Span {
    let (start, end) = (reference.start(), reference.end());
    let length = u32::try_from(name.chars().count()).unwrap_or(u32::MAX);
    match (start.line(), end.line(), end.position()) {
        (Some(first), Some(last), Some(column)) if first == last && column > length as usize => {
            let line = u32::try_from(last).unwrap_or(u32::MAX);
            let column = u32::try_from(column).unwrap_or(u32::MAX);
            Span::new(rawr_runtime::Position::new(line, column - length), end)
        }
        _ => reference,
    }
}

/// Rust privacy: a private item declared in a module is visible from that
/// module and its descendants; `depth` is the length of the declaring path.
fn within(context: &Context, address: &Address, depth: usize) -> bool {
    address.package == context.namespace.package()
        && context
            .namespace
            .modules()
            .starts_with(&address.modules[..depth])
}

impl Context {
    fn address(&self, name: &str) -> Address {
        Address {
            package: self.namespace.package().clone(),
            modules: self.namespace.modules().into(),
            name: name.into(),
        }
    }
}

/// Whether code in the scope `here` sees a `use` of the scope `used`: the
/// module's everywhere, a block's in that block and the blocks nested in it.
fn sees(used: Option<Span>, here: Option<Span>) -> bool {
    match (used, here) {
        (None, _) => true,
        (Some(used), Some(here)) => rawr_resolve::block::encloses(used, here),
        (Some(_), None) => false,
    }
}

/// Declare `name` in `block` of `context`'s unit, as `target`: a second
/// item of that name in one block is rustc's E0428.
fn declare_in_block(
    blocks: &mut BlockItems,
    block: Span,
    context: &Context,
    name: &rawr_runtime::item::Name,
    target: Target,
) -> Result<(), Failure> {
    let declared = blocks.entry(block).or_default();
    if let Some((previous, _)) = declared.get(&name.text) {
        return Err(Failure {
            primary: context.source,
            secondary: Some(context.source),
            error: Error::DuplicateItem {
                name: name.text.clone(),
                declaration: name.span,
                previous_declaration: *previous,
            },
        });
    }
    declared.insert(name.text.clone(), (name.span, target));
    Ok(())
}

/// The `pub` markers of `parsed`: its own, its impl's functions' and its
/// struct's fields'.
fn visibilities(parsed: &rawr_runtime::item::Parsed) -> Vec<&rawr_runtime::item::Visibility> {
    let own = header(parsed).and_then(|header| header.visibility.as_ref());
    let members: Vec<_> = match parsed {
        rawr_runtime::item::Parsed::Impl(item) => item
            .functions
            .iter()
            .filter_map(|function| function.header.visibility.as_ref())
            .collect(),
        rawr_runtime::item::Parsed::Struct(item) => item
            .fields
            .iter()
            .filter_map(|field| field.visibility.as_ref())
            .collect(),
        _ => Vec::new(),
    };
    own.into_iter().chain(members).collect()
}

fn header(parsed: &rawr_runtime::item::Parsed) -> Option<&rawr_runtime::item::Header> {
    match parsed {
        rawr_runtime::item::Parsed::Module(item) => Some(&item.header),
        rawr_runtime::item::Parsed::Use(item) => Some(&item.header),
        rawr_runtime::item::Parsed::Struct(item) => Some(&item.header),
        rawr_runtime::item::Parsed::Enum(item) => Some(&item.header),
        rawr_runtime::item::Parsed::Impl(item) => Some(&item.header),
        rawr_runtime::item::Parsed::Trait(item) => Some(&item.header),
        rawr_runtime::item::Parsed::Function(item) => Some(&item.header),
        rawr_runtime::item::Parsed::TypeAlias(item) => Some(&item.header),
    }
}

/// `path`, written at `at`, from the path of the module a block's `use`
/// around it binds its first segment to: `crate::core::mouse::Interaction`
/// for `mouse::Interaction` after the block's `use crate::core::mouse;`,
/// as iced_widget's `opaque` writes it. So a program module of a crate
/// module spells it as the module's own `use` is spelled.
fn block_use_path(
    parsed: &parse::Unit,
    path: &[ImmutableString],
    at: Span,
) -> Option<Box<[ImmutableString]>> {
    let (first, rest) = path.split_first()?;
    if rest.is_empty() {
        return None;
    }
    parsed
        .items()
        .iter()
        .filter_map(|item| match item {
            rawr_runtime::item::Parsed::Use(used) => {
                let block = item.scope()?;
                rawr_resolve::block::encloses(block, at).then_some((block, used))
            }
            _ => None,
        })
        // The innermost block's binding, which starts last, shadows an
        // outer one's.
        .filter_map(|(block, used)| {
            let (_, bound) = use_paths(used)
                .into_iter()
                .find(|(name, _)| name.text == *first)?;
            Some((block, bound))
        })
        .max_by_key(|(block, _)| block.start())
        .map(|(_, bound)| bound.iter().chain(rest).cloned().collect())
}

fn use_paths(item: &rawr_runtime::item::Use) -> Vec<UsePath> {
    item.bindings()
}

fn path_segments(path: &rawr_runtime::item::type_ref::Path) -> Box<[ImmutableString]> {
    path.segments
        .iter()
        .map(|segment| segment.name.text.clone())
        .collect()
}

/// The `pub use app::modules::NAME;` a marked static native code holds
/// stands for (#1291), written where the static is, so a read of it, by
/// any path, is a read of native code's item in place.
#[cfg(feature = "rust-import")]
fn native_static(
    function: &rawr_runtime::item::Function,
    app: &str,
    modules: &[ImmutableString],
) -> rawr_runtime::item::Use {
    use rawr_runtime::item::type_ref::{Path, Segment};
    let name = &function.name;
    let segment = |text: ImmutableString| Segment {
        name: rawr_runtime::item::Name {
            text,
            span: name.span,
        },
        arguments: Box::default(),
        span: name.span,
    };
    let segments = std::iter::once(ImmutableString::from(app))
        .chain(modules.iter().cloned())
        .chain(std::iter::once(name.text.clone()))
        .map(segment)
        .collect();
    rawr_runtime::item::Use {
        scope: None,
        header: function.header.clone(),
        tree: rawr_runtime::item::UseTree::Path(
            Path {
                segments,
                span: name.span,
                global: false,
            },
            None,
        ),
        span: function.span,
    }
}

fn host_target(
    host: &host::Registry,
    path: &[ImmutableString],
    reference: Span,
    #[cfg(feature = "rust-import")] native: Option<rawr_resolve::native::Site<'_>>,
) -> Result<Target, Error> {
    let qualified = rawr_resolve::std_reexport(&path.join("::"), host);
    match host.entry(&qualified) {
        Some(host::Entry::Module) => Ok(Target::Module),
        Some(host::Entry::ModuleItem(definitions)) => Ok(Target::HostModuleItem {
            definitions: definitions.into(),
            owner: host.item_owner(&qualified).cloned(),
        }),
        Some(host::Entry::Type(definition)) => Ok(Target::Type(resolved::Target::Host {
            definition: definition.clone(),
            owner: host.type_owner(&qualified).cloned(),
        })),
        Some(host::Entry::Builtin(builtin)) => Ok(Target::Type(resolved::Target::Alias(
            resolved::Alias::builtin(builtin, reference),
        ))),
        // A crate's type alias, as `use iced::Result;`.
        Some(host::Entry::TypeAlias(alias)) => type_ref::host_alias(alias, host, reference)
            .map(|alias| Target::Type(resolved::Target::Alias(alias)))
            .ok_or_else(|| Error::UnknownType {
                name: qualified.clone(),
                reference,
                path: false,
                imports: Box::default(),
            }),
        Some(host::Entry::Item(definitions)) => Ok(Target::HostItem {
            definitions: definitions.into(),
            owner: host.item_owner(&qualified).cloned(),
        }),
        // `use tokio::join;`, a macro Rawr expands.
        None if rawr_resolve::tokio_macro(&qualified, host).is_some()
            || qualified.contains("::") && rawr_resolve::hasher_alias(&qualified).is_some() =>
        {
            Ok(Target::Module)
        }
        // A path into std, which its uses name: `use std::fmt;` for
        // hand-written `Debug` and `Display` impls.
        None if rawr_resolve::std_path::import(&qualified, reference)?.is_some() => {
            Ok(Target::Module)
        }
        None => {
            #[cfg(feature = "rust-import")]
            let missing = native.filter(|site| site.missing_binding(host, &qualified));
            let error = Error::UnknownImport {
                path: qualified,
                reference,
                missing: Unresolved::Path,
            };
            #[cfg(feature = "rust-import")]
            if let Some(native) = missing {
                native.record(&error);
            }
            Err(error)
        }
    }
}

/// A return type's `impl Trait` bound that starts at a host module a `use`
/// binds (`impl IntoElement` after `use freya::prelude::IntoElement;`) is
/// written out from the crate's root, `impl freya::prelude::IntoElement`,
/// so the resolver finds the imported trait by its path
/// (`resolved::OPAQUE_PREFIX`).
fn qualify_opaque_bounds(
    item: &mut rawr_runtime::item::Parsed,
    modules: &BTreeMap<ImmutableString, ImmutableString>,
) {
    use rawr_runtime::item::type_ref::{Argument, Segment, Type, IMPL_TYPE, QUALIFIED_SEGMENT};
    fn qualify(ty: &mut Type, modules: &BTreeMap<ImmutableString, ImmutableString>) {
        match ty {
            Type::Path(path) => {
                let opaque = matches!(&path.segments[..], [segment]
                    if segment.name.text == IMPL_TYPE);
                for segment in path.segments.iter_mut() {
                    // The trait of `<f32 as Num>::FromStrRadixErr` names a
                    // dependency's trait as an opaque bound does (D1128.2).
                    let bound_like = opaque || segment.name.text == QUALIFIED_SEGMENT;
                    for argument in segment.arguments.iter_mut() {
                        let Argument::Type(argument) = argument else {
                            continue;
                        };
                        if bound_like
                            && let Type::Path(bound) = argument
                            && !bound.global
                            && let Some(module) = bound
                                .segments
                                .first()
                                .and_then(|first| modules.get(&first.name.text))
                        {
                            let (at, span) = (bound.segments[0].name.span, bound.segments[0].span);
                            // The first segment's arguments (`Widget<Message>`)
                            // stay on the segment that names the trait.
                            let written = bound.segments[0].arguments.clone();
                            let count = module.split("::").count();
                            bound.segments = module
                                .split("::")
                                .enumerate()
                                .map(|(index, text)| Segment {
                                    name: rawr_runtime::item::Name {
                                        text: text.into(),
                                        span: at,
                                    },
                                    arguments: if index + 1 == count {
                                        written.clone()
                                    } else {
                                        Box::default()
                                    },
                                    span,
                                })
                                .chain(bound.segments.iter().skip(1).cloned())
                                .collect();
                        } else {
                            qualify(argument, modules);
                        }
                    }
                }
            }
            Type::Reference { target, .. } => qualify(target, modules),
            Type::Tuple { members, .. } => {
                for member in members.iter_mut() {
                    qualify(member, modules);
                }
            }
            Type::Unit(_) => {}
        }
    }
    // `impl canvas::Program<Message> for Arc`: a dependency's trait by a
    // module the unit's `use`s bind, written from the crate's root, so the
    // impl's header names the trait as the registry does.
    if let rawr_runtime::item::Parsed::Impl(item) = item
        && let Some(path) = &mut item.trait_
        && !path.global
        && let Some(module) = path
            .segments
            .first()
            .and_then(|first| modules.get(&first.name.text))
    {
        let (at, span) = (path.segments[0].name.span, path.segments[0].span);
        let written = path.segments[0].arguments.clone();
        let single = path.segments.len() == 1;
        let count = module.split("::").count();
        path.segments = module
            .split("::")
            .enumerate()
            .map(|(index, text)| Segment {
                name: rawr_runtime::item::Name {
                    text: text.into(),
                    span: at,
                },
                arguments: if single && index + 1 == count {
                    written.clone()
                } else {
                    Box::default()
                },
                span,
            })
            .chain(path.segments.iter().skip(1).cloned())
            .collect();
    }
    // `impl<R> Widget<M, T, R> for Quad where R: renderer::Renderer`: the
    // impl's own bounds name a dependency's trait the same way (D629), and
    // so do a type's, as iced's `Container<'a, W, Theme> where Theme:
    // Catalog`.
    match item {
        rawr_runtime::item::Parsed::Impl(item) => qualify_bounds(&mut item.generics, modules),
        rawr_runtime::item::Parsed::Struct(item) => qualify_bounds(&mut item.generics, modules),
        rawr_runtime::item::Parsed::Enum(item) => qualify_bounds(&mut item.generics, modules),
        _ => {}
    }
    // `type FromStrRadixErr = <f32 as Num>::FromStrRadixErr;`.
    if let rawr_runtime::item::Parsed::Impl(item) = item {
        for (_, ty) in item.associated.iter_mut() {
            qualify(ty, modules);
        }
    }
    // A trait's methods name them the same way, as a crate type's generic
    // inherent methods do once they are its inherent trait's
    // (`crate_source::inherent`): iced's `Tree::diff_children(&mut self,
    // new_children: &mut [impl Widget<..>])` after `use crate::Widget;`.
    let functions: Vec<&mut rawr_runtime::item::Function> = match item {
        rawr_runtime::item::Parsed::Function(function) => vec![function],
        rawr_runtime::item::Parsed::Impl(item) => item.functions.iter_mut().collect(),
        rawr_runtime::item::Parsed::Trait(item) => item.functions.iter_mut().collect(),
        _ => Vec::new(),
    };
    for function in functions {
        if let Some(output) = &mut function.output {
            qualify(output, modules);
        }
        for parameter in function.parameters.iter_mut() {
            qualify(&mut parameter.ty, modules);
        }
        // `fn modal(base: impl Widget<Message>)`, whose parameter's `impl`
        // is lifted to a generic parameter bounded by `Widget<Message>`,
        // or `W: Widget<Message>`: a dependency's trait by a module the
        // unit's `use`s bind, written from the crate's root (D629).
        qualify_bounds(&mut function.generics, modules);
    }
}

/// The path a signature names the module `qualified` a `use` binds by:
/// the std facade's module of a std module (`rawr_std::fmt`) is std's
/// (`std::fmt`), whose traits and types are std's own through it, as a
/// path written from std's root reaches them.
fn std_module(qualified: &ImmutableString) -> ImmutableString {
    qualified
        .strip_prefix(rawr_runtime::std_facade::ROOT)
        .and_then(|rest| rest.strip_prefix("::"))
        .map(|rest| format!("std::{rest}"))
        .filter(|std| rawr_runtime::std_table::is_module(std))
        .map_or_else(|| qualified.clone(), ImmutableString::from)
}

/// The kind of item the std path `path` names, as a privacy error names
/// it: `std::fmt::Display` is a trait. `None` for a module or a path std
/// has no item at.
fn std_private(path: &str) -> Option<Private> {
    let private = match rawr_runtime::std_table::any(path)?.kind {
        "fn" => Private::Function,
        "struct" | "union" => Private::Struct,
        "enum" => Private::Enum,
        "trait" => Private::Trait,
        "type" => Private::TypeAlias,
        _ => return None,
    };
    Some(private)
}

/// Whether the prelude has a trait of `name`, which every module sees.
fn prelude_trait(name: &str) -> bool {
    rawr_runtime::std_table::prelude(rawr_resolve::std_path::EDITION)
        .any(|path| path.kind == "trait" && path.path.rsplit("::").next() == Some(name))
}

/// Each bound of `generics` that names a dependency's trait by a module the
/// unit's `use`s bind (`Renderer: renderer::Renderer`), written from the
/// crate's root.
fn qualify_bounds(
    generics: &mut [rawr_runtime::item::GenericParam],
    modules: &BTreeMap<ImmutableString, ImmutableString>,
) {
    use rawr_runtime::item::type_ref::Segment;
    for generic in generics.iter_mut() {
        let mut bounds = generic.bounds.to_vec();
        for bound in &mut bounds {
            if bound.global {
                continue;
            }
            let Some(module) = bound
                .segments
                .first()
                .and_then(|first| modules.get(&first.name.text))
            else {
                continue;
            };
            let (at, span) = (bound.segments[0].name.span, bound.segments[0].span);
            let written = bound.segments[0].arguments.clone();
            let single = bound.segments.len() == 1;
            let count = module.split("::").count();
            bound.segments = module
                .split("::")
                .enumerate()
                .map(|(index, text)| Segment {
                    name: rawr_runtime::item::Name {
                        text: text.into(),
                        span: at,
                    },
                    arguments: if single && index + 1 == count {
                        written.clone()
                    } else {
                        Box::default()
                    },
                    span,
                })
                .chain(bound.segments.iter().skip(1).cloned())
                .collect();
        }
        generic.bounds = bounds.into_boxed_slice();
    }
}

impl Failure {
    fn from_located(error: LocatedError) -> Self {
        let (primary, secondary, error) = error.into_parts();
        Self {
            primary: source::Id::from_index(primary.index()),
            secondary: secondary.map(|source| source::Id::from_index(source.index())),
            error,
        }
    }
}

/// Each path `text` calls a macro by, `path!` followed by its group, with
/// `$crate` as its own first segment: never `macro_rules!`, which defines
/// one.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn macro_calls(text: &str) -> Vec<Vec<ImmutableString>> {
    use rawr_resolve::project::polyglot::Token;
    let tokens = rawr_resolve::project::polyglot::placed(text);
    let mut calls = Vec::new();
    for (at, (token, _)) in tokens.iter().enumerate() {
        if *token != Token::Punct(b'!')
            || !matches!(
                tokens.get(at + 1),
                Some((Token::Punct(b'(' | b'[' | b'{'), _))
            )
        {
            continue;
        }
        // The path before the `!`, read backwards.
        let mut path = Vec::new();
        let mut cursor = at;
        while let Some(before) = cursor.checked_sub(1)
            && let Token::Ident(name, _) = tokens[before].0
        {
            cursor = before;
            if name == "crate" && cursor >= 1 && tokens[cursor - 1].0 == Token::Punct(b'$') {
                path.push(ImmutableString::from("$crate"));
                break;
            }
            path.push(ImmutableString::from(name));
            let separated = cursor >= 2
                && tokens[cursor - 1].0 == Token::Punct(b':')
                && tokens[cursor - 2].0 == Token::Punct(b':');
            if !separated {
                break;
            }
            cursor -= 2;
        }
        path.reverse();
        if path.len() > 1 {
            calls.push(path);
        }
    }
    calls
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    /// The macro calls a piece's text makes, by their paths, as
    /// iced_widget's `log::trace!(..)`, and those a macro's rules make
    /// through `$crate`, as log's `trace!` calls `$crate::log!`: never a
    /// macro's definition, a lone name, or a `!` that negates.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn a_pieces_macro_calls_are_its_paths_before_a_bang_and_a_group() {
        let calls = |text: &str| {
            super::macro_calls(text)
                .into_iter()
                .map(|path| path.join("::"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            calls("fn f() { log::trace!(\"x\"); let a = !b; format!(\"y\"); }"),
            ["log::trace"]
        );
        assert_eq!(
            calls("macro_rules! trace { ($($a:tt)+) => { $crate::log!($crate::Level::Trace) }; }"),
            ["$crate::log"]
        );
    }

    /// The program of the package `pair` whose `left` module's function
    /// has the body `left`, resolved by a check's tolerating pass lent
    /// `kept`, written out.
    fn checked_pair(
        engine: &rawr_runtime::Engine,
        kept: Option<&mut super::Resolutions>,
        left: &str,
    ) -> String {
        let manifest = "[package]\nname = \"pair\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let files = vec![
            ("/pair/Cargo.toml".into(), manifest.into()),
            (
                "/pair/src/main.rs".into(),
                "// rawr\nmod left;\nmod right;\n\nfn main() {\n    left::left();\n    right::right();\n}\n".into(),
            ),
            (
                "/pair/src/left.rs".into(),
                format!("// rawr\npub fn left() {left}\n").into(),
            ),
            (
                "/pair/src/right.rs".into(),
                "// rawr\npub fn right() -> i64 {\n    2\n}\n".into(),
            ),
        ];
        let snapshot = crate::snapshot::Snapshot::new("/pair/src/main.rs".into(), files).unwrap();
        let graph = crate::Graph::load_snapshot(
            engine,
            &snapshot,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .unwrap();
        let others = RefCell::new(Vec::new());
        let program = super::resolve_tolerating(
            graph,
            engine.host_registry(),
            kept,
            &|_, _, _| false,
            (&others, None),
        )
        .unwrap_or_else(|failure| panic!("the pair resolves: {:?}", failure.error));
        rawr_resolve::Program::written(&program)
    }

    /// A check lent its owner's kept resolutions resolves again, after an
    /// edit to one module's function, only that module's unit, and gives
    /// what a fresh resolution gives (#2736).
    #[test]
    fn a_checks_kept_resolutions_resolve_again_only_the_edited_unit() {
        let engine = rawr_runtime::Engine::new();
        let mut kept = super::Resolutions::new();
        assert_eq!(
            checked_pair(&engine, Some(&mut kept), "{}"),
            checked_pair(&engine, None, "{}")
        );
        assert_eq!(kept.afresh(), 3, "nothing kept yet");
        let edited = "{\n    let _ = 3;\n}";
        assert_eq!(
            checked_pair(&engine, Some(&mut kept), edited),
            checked_pair(&engine, None, edited)
        );
        assert_eq!(kept.afresh(), 1, "the edited module alone");
    }

    /// A check in a later process reads the resolutions an earlier check
    /// kept in the project: after an edit to one module's function it
    /// resolves again only that module's unit and gives what a fresh
    /// resolution gives. Another rawr build reads none of them (#2736).
    #[test]
    fn a_later_checks_stored_resolutions_resolve_again_only_the_edited_unit() {
        let directory =
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
                .join(format!("rawr-stored-resolutions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let engine = rawr_runtime::Engine::new();
        let launch = |build: &str, left: &str| {
            let mut kept = super::Resolutions::new();
            kept.store_in(rawr_lower::Disk::new(directory.clone(), build));
            let found = checked_pair(&engine, Some(&mut kept), left);
            (found, kept.afresh(), kept.made())
        };
        let (first, afresh, made) = launch("a build", "{}");
        assert_eq!(first, checked_pair(&engine, None, "{}"));
        assert_eq!(afresh, 3, "nothing kept yet");
        let edited = "{\n    let _ = 3;\n}";
        let (found, afresh, again) = launch("a build", edited);
        assert_eq!(found, checked_pair(&engine, None, edited));
        assert_eq!(afresh, 1, "the edited module alone");
        assert!(again < made, "{again} of {made} resolutions made again");
        let (found, afresh, _) = launch("another build", edited);
        assert_eq!(found, checked_pair(&engine, None, edited));
        assert_eq!(afresh, 3, "another build reads nothing");
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A check whose pass fails keeps in the project each unit it resolved
    /// cleanly, and a check in a later process resolves only the rest
    /// again: the unit that failed and the entry, which reads it. Both
    /// fail as the first did (#2904).
    #[test]
    fn a_failed_checks_clean_units_are_reused_by_a_later_check() {
        let directory =
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
                .join(format!("rawr-failed-resolutions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let engine = rawr_runtime::Engine::new();
        let manifest = "[package]\nname = \"pair\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let files = vec![
            ("/pair/Cargo.toml".into(), manifest.into()),
            (
                "/pair/src/main.rs".into(),
                "// rawr\nmod left;\nmod right;\n\nfn main() {\n    left::left();\n    right::right();\n}\n".into(),
            ),
            (
                "/pair/src/left.rs".into(),
                "// rawr\npub fn left() {}\nlet left = 1;\n".into(),
            ),
            (
                "/pair/src/right.rs".into(),
                "// rawr\npub fn right() -> i64 {\n    2\n}\n".into(),
            ),
        ];
        let snapshot = crate::snapshot::Snapshot::new("/pair/src/main.rs".into(), files).unwrap();
        // One check in its own process: a compiler that reads what the
        // project keeps, and the pass's failure, whose `left` it goes past.
        let check = || {
            let graph = crate::Graph::load_snapshot(
                &engine,
                &snapshot,
                &mut rawr_resolve::project::cargo::Answers::new(),
            )
            .unwrap();
            let left = graph
                .sources()
                .iter()
                .position(|source| source.path().ends_with("left.rs"))
                .expect("the pair has a left module");
            let mut kept = super::Resolutions::new();
            kept.store_in(rawr_lower::Disk::new(directory.clone(), "a build"));
            let others = RefCell::new(Vec::new());
            let Err(failure) = super::resolve_tolerating(
                graph,
                engine.host_registry(),
                Some(&mut kept),
                &|source, _, _| source.index() == left,
                (&others, None),
            ) else {
                panic!("the left module fails");
            };
            (
                failure.primary.index(),
                format!("{:?}", failure.error),
                kept.afresh(),
            )
        };
        let (left, error, afresh) = check();
        assert_eq!(afresh, 3, "nothing kept yet");
        let (again, same, afresh) = check();
        assert_eq!((again, same), (left, error), "it fails as it did");
        assert_eq!(afresh, 2, "the failed unit and the entry, which reads it");
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A pass that goes on past the units it tolerates fails at the first
    /// and keeps each later one, so one check finds every unit that fails
    /// so (D1120.4).
    #[test]
    fn a_tolerating_pass_keeps_each_units_failure() {
        let engine = rawr_runtime::Engine::new();
        let manifest = "[package]\nname = \"pair\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let files = vec![
            ("/pair/Cargo.toml".into(), manifest.into()),
            (
                "/pair/src/main.rs".into(),
                "// rawr\nmod left;\nmod right;\n\nfn main() {\n    left::left();\n    right::right();\n}\n".into(),
            ),
            (
                "/pair/src/left.rs".into(),
                "// rawr\npub fn left() {}\nlet left = 1;\n".into(),
            ),
            (
                "/pair/src/right.rs".into(),
                "// rawr\npub fn right() {}\nlet right = 2;\n".into(),
            ),
        ];
        let snapshot = crate::snapshot::Snapshot::new("/pair/src/main.rs".into(), files).unwrap();
        let graph = crate::Graph::load_snapshot(
            &engine,
            &snapshot,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .unwrap();
        // Each module's source but the entry's.
        let modules = graph
            .sources()
            .iter()
            .enumerate()
            .filter(|(_, source)| !source.modules().is_empty())
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let others = RefCell::new(Vec::new());
        let tolerated = |source: super::source::Id, _: &super::Error, _: super::Passing| {
            modules.contains(&source.index())
        };
        let Err(first) = super::resolve_tolerating(
            graph,
            engine.host_registry(),
            None,
            &tolerated,
            (&others, None),
        ) else {
            panic!("both modules fail");
        };
        let others = others.into_inner();
        assert_eq!(others.len(), 1, "{:?}", first.error);
        assert_ne!(first.primary, others[0].primary);
        assert!(modules.contains(&first.primary.index()));
    }

    /// A runner's round goes on past each failure its growth may settle
    /// (#2698): a gathering pass lent kept resolutions fails at the first
    /// of two modules' failures and keeps the other, and the resolutions it
    /// kept resolve the program those modules' fix makes as a fresh pass
    /// does.
    #[cfg(feature = "rust-import")]
    #[test]
    fn a_gathering_pass_keeps_each_failure_and_what_it_kept_resolves_as_fresh() {
        let engine = rawr_runtime::Engine::new();
        let manifest = "[package]\nname = \"pair\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let snapshot = |left: &str, right: &str| {
            crate::snapshot::Snapshot::new(
                "/pair/src/main.rs".into(),
                vec![
                    ("/pair/Cargo.toml".into(), manifest.into()),
                    (
                        "/pair/src/main.rs".into(),
                        "// rawr\nmod left;\nmod right;\n\n\
                         fn main() {\n    left::left();\n    right::right();\n}\n"
                            .into(),
                    ),
                    ("/pair/src/left.rs".into(), left.into()),
                    ("/pair/src/right.rs".into(), right.into()),
                ],
            )
            .unwrap()
        };
        let resolved =
            |snapshot: &crate::snapshot::Snapshot,
             kept: Option<&mut super::Resolutions>,
             tolerated: &dyn Fn(super::source::Id, &super::Error, super::Passing) -> bool,
             others: &RefCell<Vec<super::Failure>>| {
                let graph = crate::Graph::load_snapshot(
                    &engine,
                    snapshot,
                    &mut rawr_resolve::project::cargo::Answers::new(),
                )
                .unwrap();
                let native = graph
                    .native_capture(&mut rawr_runtime::host::TestImportAllocation::default())
                    .unwrap();
                super::resolve_gathering(
                    graph,
                    engine.host_registry(),
                    native,
                    kept,
                    tolerated,
                    others,
                )
            };
        let failing = snapshot(
            "// rawr\npub fn left() {}\nlet left = 1;\n",
            "// rawr\npub fn right() {}\nlet right = 2;\n",
        );
        // Each module's source but the entry's.
        let modules = crate::Graph::load_snapshot(
            &engine,
            &failing,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .unwrap()
        .sources()
        .iter()
        .enumerate()
        .filter(|(_, source)| !source.modules().is_empty())
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
        let modules = |source: super::source::Id| modules.contains(&source.index());
        let mut kept = super::Resolutions::new();
        let others = RefCell::new(Vec::new());
        let Err(first) = resolved(
            &failing,
            Some(&mut kept),
            &|source, _, _| modules(source),
            &others,
        ) else {
            panic!("both modules fail");
        };
        let others = others.into_inner();
        assert_eq!(others.len(), 1, "{:?}", first.error);
        assert_ne!(first.primary, others[0].primary);
        let fixed = snapshot(
            "// rawr\npub fn left() {}\n",
            "// rawr\npub fn right() {}\n",
        );
        let none = |_: super::source::Id, _: &super::Error, _: super::Passing| false;
        let written = |program: super::Program| format!("{:?}", program.items());
        let reused = resolved(&fixed, Some(&mut kept), &none, &RefCell::default())
            .unwrap_or_else(|failure| panic!("{:?}", failure.error));
        let fresh = resolved(&fixed, None, &none, &RefCell::default())
            .unwrap_or_else(|failure| panic!("{:?}", failure.error));
        assert_eq!(written(reused), written(fresh));
    }

    /// A unit the pass goes on past declared its types, and has no shell
    /// of them: the pass fails with the unit's failure, never on the
    /// types (D1120.4).
    #[test]
    fn a_tolerated_units_types_leave_the_pass_its_failure() {
        let engine = rawr_runtime::Engine::new();
        let manifest = "[package]\nname = \"pair\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let files = vec![
            ("/pair/Cargo.toml".into(), manifest.into()),
            (
                "/pair/src/main.rs".into(),
                "// rawr\nmod left;\n\nfn main() {\n    left::left();\n}\n".into(),
            ),
            (
                "/pair/src/left.rs".into(),
                "// rawr\npub struct Left;\npub fn left() {}\nlet left = 1;\n".into(),
            ),
        ];
        let snapshot = crate::snapshot::Snapshot::new("/pair/src/main.rs".into(), files).unwrap();
        let graph = crate::Graph::load_snapshot(
            &engine,
            &snapshot,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .unwrap();
        let left = graph
            .sources()
            .iter()
            .position(|source| source.path().ends_with("left.rs"))
            .unwrap();
        let others = RefCell::new(Vec::new());
        let tolerated =
            |source: super::source::Id, _: &super::Error, _: super::Passing| source.index() == left;
        let Err(first) = super::resolve_tolerating(
            graph,
            engine.host_registry(),
            None,
            &tolerated,
            (&others, None),
        ) else {
            panic!("`left.rs` fails");
        };
        assert_eq!(first.primary.index(), left, "{:?}", first.error);
    }

    /// The graph of `/pair` with `files` beside its manifest.
    fn pair_graph(engine: &rawr_runtime::Engine, files: &[(&str, &str)]) -> crate::Graph {
        let manifest = "[package]\nname = \"pair\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let files = std::iter::once(("/pair/Cargo.toml".into(), manifest.into()))
            .chain(
                files
                    .iter()
                    .map(|(path, text)| ((*path).into(), (*text).into())),
            )
            .collect();
        let snapshot = crate::snapshot::Snapshot::new("/pair/src/main.rs".into(), files).unwrap();
        crate::Graph::load_snapshot(
            engine,
            &snapshot,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .unwrap()
    }

    /// A pass that goes on past a path keeps each re-export that misses,
    /// not the first by name alone, so one check finds them all, as iced's
    /// `pub use Length::{..}` and `pub use Alignment::Center` beside it.
    #[test]
    fn a_tolerating_pass_keeps_each_re_exports_miss() {
        let engine = rawr_runtime::Engine::new();
        let graph = pair_graph(
            &engine,
            &[
                (
                    "/pair/src/main.rs",
                    "// rawr\nmod kinds;\nmod shapes;\n\nfn main() {}\n",
                ),
                (
                    "/pair/src/kinds.rs",
                    "// rawr\npub use crate::shapes::Gone;\npub use crate::shapes::Missing;\n",
                ),
                ("/pair/src/shapes.rs", "// rawr\npub struct Here;\n"),
            ],
        );
        let others = RefCell::new(Vec::new());
        let tolerated = |_: super::source::Id, _: &super::Error, passing: super::Passing| {
            passing == super::Passing::Path
        };
        let Err(first) = super::resolve_tolerating(
            graph,
            engine.host_registry(),
            None,
            &tolerated,
            (&others, None),
        ) else {
            panic!("both re-exports miss");
        };
        let missed = std::iter::once(&first)
            .chain(others.borrow().iter())
            .filter_map(|failure| match &failure.error {
                super::Error::UnknownImport { path, .. } => Some(path.to_string()),
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>();
        assert!(
            missed.iter().any(|path| path.ends_with("Gone"))
                && missed.iter().any(|path| path.ends_with("Missing")),
            "{missed:?} {:?}",
            first.error
        );
    }

    /// A crate module's program module in a native crate's package is
    /// rawr's own, never the crate's native code: its `self::Map` is what
    /// the module binds, as the native type its glob gives, where every
    /// path of the package outside a marked module read as the native
    /// crate's, `app::__rawr_crate__parts__shapes::Map`, which names
    /// nothing, as Veere's planus bindings of `Box<self::Map>` did (#2904).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn a_program_modules_self_path_in_a_native_crate_is_its_own() {
        use crate::crate_source::{keep_in, program_item, program_items, Cause};
        use rawr_runtime::ImmutableString;

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/graph-tests")
            .join(format!("native-self-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paint = "// rawr\npub fn helper() -> i32 {\n    \
                     let _ = parts::shapes::twice(1);\n    1\n}\n";
        let files = [
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
                 [dependencies]\nparts = { path = \"parts\" }\n\n[workspace]\n",
            ),
            (
                "src/main.rs",
                "mod paint;\n\nfn main() {\n    let _ = paint::helper();\n}\n",
            ),
            ("src/paint.rs", paint),
            (
                "parts/Cargo.toml",
                "[package]\nname = \"parts\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("parts/src/lib.rs", "pub mod shapes;\n"),
            (
                "parts/src/shapes.rs",
                "pub struct Map;\n\
                 pub fn twice<T>(value: T) -> (T, self::Map) {\n    (value, Map)\n}\n",
            ),
        ];
        for (path, text) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let root = std::fs::canonicalize(root).unwrap();
        let painted = root.join("src/paint.rs");
        let rawr = rawr_location::rawr_directory_here(&root);
        let helper = program_item(&painted, paint, paint.find("twice").unwrap()).unwrap();
        let items = program_items([(painted.as_path(), paint)].into_iter());
        let twice = (
            ["parts", "shapes"].map(ImmutableString::from).into(),
            "parts|shapes|twice".to_owned(),
        );
        assert!(keep_in(&rawr, &items, &Cause::Item(helper), &[twice]));
        let mut engine = rawr_runtime::Engine::new();
        let abi = rawr_runtime::host::facade::Abi::new(1).unwrap();
        let mut parts = rawr_runtime::host::facade::Builder::new("parts", abi).unwrap();
        parts.module("shapes").unwrap();
        parts.type_::<()>("shapes::Map", &[], &[]).unwrap();
        engine
            .register_host_facade(parts.finish().unwrap())
            .unwrap();
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
        let graph = crate::Graph::load(&engine, &target, &mut answers).unwrap();
        let resolved = super::resolve(graph, engine.host_registry());
        let _ = std::fs::remove_dir_all(&root);
        if let Err(failure) = resolved {
            panic!("{:?}", failure.error);
        }
    }

    /// A pass that goes on past a path keeps each binding of one unit
    /// whose signature names a type the module can't name, not the
    /// first alone, as each variant of planus's generated `Type` naming
    /// `self::Map` and `self::Duration`, one check round a variant
    /// (#2904).
    #[test]
    fn a_tolerating_pass_keeps_each_bindings_header_miss() {
        let engine = rawr_runtime::Engine::new();
        let graph = pair_graph(
            &engine,
            &[
                (
                    "/pair/src/main.rs",
                    "// rawr\nmod __rawr_crate____flatbuf;\n\nfn main() {}\n",
                ),
                (
                    "/pair/src/__rawr_crate____flatbuf.rs",
                    "// rawr\npub enum Type {\n    Map,\n    Duration,\n}\n\
                     fn __rawr_bind_1(map: Box<self::Map>) -> Type {\n    Type::Map\n}\n\
                     fn __rawr_bind_2(duration: Box<self::Duration>) -> Type {\n    \
                     Type::Duration\n}\n",
                ),
            ],
        );
        let others = RefCell::new(Vec::new());
        let tolerated = |_: super::source::Id, _: &super::Error, passing: super::Passing| {
            passing == super::Passing::Path
        };
        let Err(first) = super::resolve_tolerating(
            graph,
            engine.host_registry(),
            None,
            &tolerated,
            (&others, None),
        ) else {
            panic!("both bindings miss");
        };
        let missed = std::iter::once(&first)
            .chain(others.borrow().iter())
            .filter_map(|failure| match &failure.error {
                super::Error::UnknownImport { path, .. } => Some(path.to_string()),
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            missed,
            ["self::Duration", "self::Map"].map(String::from).into(),
            "{:?}",
            first.error
        );
    }

    /// A pass that goes on past a path keeps each unit's qualified call
    /// that misses, not the first unit's alone, as iced_core's `size` and
    /// `gradient` each name a path rawr's check refuses.
    #[test]
    fn a_tolerating_pass_keeps_each_units_call_miss() {
        let engine = rawr_runtime::Engine::new();
        let graph = pair_graph(
            &engine,
            &[
                (
                    "/pair/src/main.rs",
                    "// rawr\nmod left;\nmod right;\n\nfn main() {\n    left::left();\n    right::right();\n}\n",
                ),
                ("/pair/src/left.rs", "// rawr\npub fn left() {\n    crate::gone::here::left();\n}\n"),
                ("/pair/src/right.rs", "// rawr\npub fn right() {\n    crate::gone::here::right();\n}\n"),
            ],
        );
        let sources = graph
            .sources()
            .iter()
            .enumerate()
            .filter(|(_, source)| !source.modules().is_empty())
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let others = RefCell::new(Vec::new());
        let tolerated = |_: super::source::Id, _: &super::Error, passing: super::Passing| {
            passing == super::Passing::Path
        };
        let Err(first) = super::resolve_tolerating(
            graph,
            engine.host_registry(),
            None,
            &tolerated,
            (&others, None),
        ) else {
            panic!("both calls miss");
        };
        let failed = std::iter::once(&first)
            .chain(others.borrow().iter())
            .map(|failure| failure.primary.index())
            .collect::<std::collections::BTreeSet<_>>();
        assert!(
            sources.iter().all(|source| failed.contains(source)),
            "{failed:?} of {sources:?}: {:?}",
            first.error
        );
    }

    /// A whole-program phase goes on past each item it tolerates, each of
    /// an impl's functions its own, so one check finds every function of
    /// one module whose projection misses, not one a round (D1127.3).
    #[test]
    fn a_tolerating_pass_keeps_each_items_projection_miss() {
        let engine = rawr_runtime::Engine::new();
        let manifest = "[package]\nname = \"pair\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let files = vec![
            ("/pair/Cargo.toml".into(), manifest.into()),
            (
                "/pair/src/main.rs".into(),
                "// rawr\nmod word;\n\nfn main() {}\n".into(),
            ),
            (
                "/pair/src/word.rs".into(),
                "// rawr\npub trait Abi {}\npub struct Word {}\n\
                 impl Word {\n    pub fn split(prim: <u8 as Abi>::Prim) {}\n    \
                 pub fn join(prim: <u8 as Abi>::Prim) {}\n}\n\
                 pub fn widen(prim: <u8 as Abi>::Prim) {}\n"
                    .into(),
            ),
        ];
        let snapshot = crate::snapshot::Snapshot::new("/pair/src/main.rs".into(), files).unwrap();
        let graph = crate::Graph::load_snapshot(
            &engine,
            &snapshot,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .unwrap();
        let others = RefCell::new(Vec::new());
        let tolerated = |_: super::source::Id, error: &super::Error, _: super::Passing| {
            matches!(error, super::Error::UnknownMember { .. })
        };
        let Err(first) = super::resolve_tolerating(
            graph,
            engine.host_registry(),
            None,
            &tolerated,
            (&others, None),
        ) else {
            panic!("each function misses `Prim`");
        };
        let others = others.into_inner();
        assert_eq!(others.len(), 2, "{:?} {others:?}", first.error);
        for failure in std::iter::once(&first).chain(&others) {
            assert!(
                matches!(&failure.error, super::Error::UnknownMember { member, .. } if &**member == "Prim"),
                "{:?}",
                failure.error
            );
        }
    }

    /// A `use` whose path goes on through another module's import fails
    /// against its own module's source, where its span is: `crate::x` is
    /// the root's `pub use a as x;`, and the miss under it is `b.rs`'s,
    /// as rustc reports it.
    #[test]
    fn a_use_through_another_modules_import_fails_at_its_own_source() {
        let engine = rawr_runtime::Engine::new();
        let manifest = "[package]\nname = \"pair\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let files = vec![
            ("/pair/Cargo.toml".into(), manifest.into()),
            (
                "/pair/src/main.rs".into(),
                "// rawr\npub mod a;\nmod b;\npub use a as x;\n\nfn main() {}\n".into(),
            ),
            ("/pair/src/a.rs".into(), "// rawr\npub fn f() {}\n".into()),
            (
                "/pair/src/b.rs".into(),
                "// rawr\n\n\n\n\n\n\n\nuse crate::x::missing::Thing;\n".into(),
            ),
        ];
        let snapshot = crate::snapshot::Snapshot::new("/pair/src/main.rs".into(), files).unwrap();
        let graph = crate::Graph::load_snapshot(
            &engine,
            &snapshot,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .unwrap();
        let b = graph
            .sources()
            .iter()
            .position(|source| source.path().ends_with("b.rs"))
            .unwrap();
        let Err(failure) = super::resolve(graph, engine.host_registry()) else {
            panic!("`missing` is no module of `a`");
        };
        assert_eq!(failure.primary.index(), b, "{:?}", failure.error);
    }

    /// A module's `pub use` of a crate enum's variant through a path whose
    /// middle segment another `use` binds, as iced's `pub use
    /// crate::core::Length::Fill` after its root's `use iced_winit::core;`,
    /// is the variant at the path that `use` names (#2698).
    #[cfg(feature = "rust-import")]
    #[test]
    fn a_variant_through_a_used_module_is_the_crates_variant() {
        let mut engine = rawr_runtime::Engine::new();
        let abi = rawr_runtime::host::facade::Abi::new(1).unwrap();
        let mut kit = rawr_runtime::host::facade::Builder::new("kit", abi).unwrap();
        kit.module("core").unwrap();
        kit.type_::<()>("core::Length", &[], &[]).unwrap();
        kit.linked_variants(
            "core::Length",
            &[("Fill", Vec::new()), ("Shrink", Vec::new())],
            false,
        )
        .unwrap();
        kit.item(
            rawr_runtime::host::item::Definition::function(
                "core::never",
                rawr_runtime::host::signature::Builder::new().finish(),
            )
            .unwrap(),
        )
        .unwrap();
        engine.register_host_facade(kit.finish().unwrap()).unwrap();
        let manifest = "[package]\nname = \"pair\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let files = vec![
            ("/pair/Cargo.toml".into(), manifest.into()),
            (
                "/pair/src/main.rs".into(),
                "// rawr\nuse kit::core;\nmod outer;\n\nfn main() {}\n".into(),
            ),
            (
                "/pair/src/outer.rs".into(),
                "// rawr\npub use crate::core::Length::Fill;\npub use crate::core::never;\n".into(),
            ),
        ];
        let snapshot = crate::snapshot::Snapshot::new("/pair/src/main.rs".into(), files).unwrap();
        let graph = crate::Graph::load_snapshot(
            &engine,
            &snapshot,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .unwrap();
        if let Err(failure) = super::resolve(graph, engine.host_registry()) {
            panic!("{:?}", failure.error);
        }
    }

    /// A piece the program can't take leaves the compile's scope as it
    /// found it (D1178): one that fails to resolve after declaring a type,
    /// and one that resolves but the program refuses, which is asked as
    /// the same source again, each let the next piece declare the same
    /// type, by the same id, never meeting it as a duplicate item.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn a_piece_the_program_does_not_take_leaves_the_scope_as_it_found_it() {
        let engine = rawr_runtime::Engine::new();
        let manifest = "[package]\nname = \"pair\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let snapshot = crate::snapshot::Snapshot::new(
            "/pair/src/main.rs".into(),
            vec![
                ("/pair/Cargo.toml".into(), manifest.into()),
                (
                    "/pair/src/main.rs".into(),
                    "// rawr\nmod left;\n\nfn main() {\n    left::left();\n}\n".into(),
                ),
                (
                    "/pair/src/left.rs".into(),
                    "// rawr\npub fn left() {}\n".into(),
                ),
            ],
        )
        .unwrap();
        let graph = crate::Graph::load_snapshot(
            &engine,
            &snapshot,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .unwrap();
        let none = |_: super::source::Id, _: &super::Error, _: super::Passing| false;
        let others = RefCell::new(Vec::new());
        let (program, scope) =
            super::resolve_scoped(graph, engine.host_registry(), None, None, &none, &others)
                .unwrap_or_else(|failure| panic!("{:?}", failure.error));
        let next = super::source::Id::from_index(program.source().len());
        let piece = |text: &str| {
            scope.piece(
                &engine,
                next,
                super::PieceText {
                    module: "left".into(),
                    path: Box::new(["left".into()]),
                    identity: "left#Pair".into(),
                    text: text.into(),
                },
            )
        };
        let declared = |piece: Option<rawr_resolve::append::Piece>| {
            let piece = piece.expect("the piece resolves");
            assert_eq!(piece.declarations.len(), 1);
            piece.declarations[0].id()
        };
        assert!(
            piece("pub struct Pair;\npub fn pair() {}\npub fn pair() {}\n").is_none(),
            "`pair` is declared twice"
        );
        let first = declared(piece("pub struct Pair;\n"));
        // The program refused it: the same source is asked again.
        let again = declared(piece("pub struct Pair;\n"));
        assert_eq!(first, again);
    }

    /// A piece the program takes holds a resolution stamp of its own
    /// (#2698): its resolution holds for the rest of the compile, so a
    /// later round's interface keeps what it read of the piece, as it
    /// keeps a resolved unit's, rather than walking it again.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn a_piece_the_program_takes_holds_a_resolution_stamp() {
        let engine = rawr_runtime::Engine::new();
        let manifest = "[package]\nname = \"pair\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let snapshot = crate::snapshot::Snapshot::new(
            "/pair/src/main.rs".into(),
            vec![
                ("/pair/Cargo.toml".into(), manifest.into()),
                (
                    "/pair/src/main.rs".into(),
                    "// rawr\nmod left;\n\nfn main() {\n    left::left();\n}\n".into(),
                ),
                (
                    "/pair/src/left.rs".into(),
                    "// rawr\npub fn left() {}\n".into(),
                ),
            ],
        )
        .unwrap();
        let graph = crate::Graph::load_snapshot(
            &engine,
            &snapshot,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .unwrap();
        let none = |_: super::source::Id, _: &super::Error, _: super::Passing| false;
        let others = RefCell::new(Vec::new());
        let (mut program, scope) =
            super::resolve_scoped(graph, engine.host_registry(), None, None, &none, &others)
                .unwrap_or_else(|failure| panic!("{:?}", failure.error));
        let next = super::source::Id::from_index(program.source().len());
        let piece = scope
            .piece(
                &engine,
                next,
                super::PieceText {
                    module: "left".into(),
                    path: Box::new(["left".into()]),
                    identity: "left#Pair".into(),
                    text: "pub struct Pair;\n".into(),
                },
            )
            .expect("the piece resolves");
        let stamped = rawr_runtime::program::source::Id::from_index(next.index());
        assert!(program.resolution(stamped).is_none());
        assert!(
            program.append_piece(piece, engine.host_registry()).is_ok(),
            "the program takes the piece"
        );
        assert!(
            program.resolution(stamped).is_some(),
            "the piece holds a stamp"
        );
    }

    /// A piece's stamp is its content's (#2698): a later compile that
    /// takes the same piece holds the stamp the earlier one did, so its
    /// interface keeps what the earlier one read of the piece, as M1's
    /// saves after `Container` joined walked each joined piece again. A
    /// piece of other text holds another stamp.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn a_later_compile_that_takes_the_same_piece_holds_its_stamp() {
        let engine = rawr_runtime::Engine::new();
        let manifest = "[package]\nname = \"pair\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let snapshot = crate::snapshot::Snapshot::new(
            "/pair/src/main.rs".into(),
            vec![
                ("/pair/Cargo.toml".into(), manifest.into()),
                (
                    "/pair/src/main.rs".into(),
                    "// rawr\nmod left;\n\nfn main() {\n    left::left();\n}\n".into(),
                ),
                (
                    "/pair/src/left.rs".into(),
                    "// rawr\npub fn left() {}\n".into(),
                ),
            ],
        )
        .unwrap();
        // One compile of the program that takes a piece of `text`, and the
        // piece's stamp.
        let taken = |text: &str| {
            let graph = crate::Graph::load_snapshot(
                &engine,
                &snapshot,
                &mut rawr_resolve::project::cargo::Answers::new(),
            )
            .unwrap();
            let none = |_: super::source::Id, _: &super::Error, _: super::Passing| false;
            let others = RefCell::new(Vec::new());
            let (mut program, scope) =
                super::resolve_scoped(graph, engine.host_registry(), None, None, &none, &others)
                    .unwrap_or_else(|failure| panic!("{:?}", failure.error));
            let next = super::source::Id::from_index(program.source().len());
            let piece = scope
                .piece(
                    &engine,
                    next,
                    super::PieceText {
                        module: "left".into(),
                        path: Box::new(["left".into()]),
                        identity: "left#Pair".into(),
                        text: text.into(),
                    },
                )
                .expect("the piece resolves");
            assert!(program.append_piece(piece, engine.host_registry()).is_ok());
            program.resolution(rawr_runtime::program::source::Id::from_index(next.index()))
        };
        let first = taken("pub struct Pair;\n");
        assert!(first.is_some());
        assert_eq!(
            taken("pub struct Pair;\n"),
            first,
            "the same piece, the same stamp"
        );
        assert_ne!(
            taken("pub struct Pair(i64);\n"),
            first,
            "another piece, another stamp"
        );
    }

    /// An interface's base extended to the program a piece grew is the one
    /// built afresh of it, part by part (#2698): each declaration of the
    /// sources as they were is carried over, and what the pieces declare,
    /// a type with its impl and functions, joins it. The base before a
    /// piece joins isn't, so a part the extension missed would show. A
    /// second piece of the same module extends the extended base.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn a_base_extended_by_a_joined_piece_is_the_one_built_afresh() {
        let engine = rawr_runtime::Engine::new();
        let manifest = "[package]\nname = \"pair\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let snapshot = crate::snapshot::Snapshot::new(
            "/pair/src/main.rs".into(),
            vec![
                ("/pair/Cargo.toml".into(), manifest.into()),
                (
                    "/pair/src/main.rs".into(),
                    "// rawr\nmod left;\nuse left::Side;\n\nfn main() {\n    \
                     let side = Side { width: 1 };\n    left::left(&side);\n}\n"
                        .into(),
                ),
                (
                    "/pair/src/left.rs".into(),
                    "// rawr\npub struct Side {\n    pub width: i64,\n}\n\
                     impl Side {\n    pub fn wide(&self) -> i64 {\n        self.width\n    }\n}\n\
                     pub fn left(side: &Side) -> i64 {\n    side.wide()\n}\n"
                        .into(),
                ),
            ],
        )
        .unwrap();
        // A check keeps no resolution and so stamps no source; a runner's
        // compile stamps each, and its walks are kept by them.
        let resolutions = RefCell::new(super::Resolutions::new());
        for kept in [None, Some(&resolutions)] {
            let graph = crate::Graph::load_snapshot(
                &engine,
                &snapshot,
                &mut rawr_resolve::project::cargo::Answers::new(),
            )
            .unwrap();
            let none = |_: super::source::Id, _: &super::Error, _: super::Passing| false;
            let others = RefCell::new(Vec::new());
            let (mut program, scope) =
                super::resolve_scoped(graph, engine.host_registry(), None, kept, &none, &others)
                    .unwrap_or_else(|failure| panic!("{:?}", failure.error));
            let mut bases = rawr_lower::fixtures::Bases::new(&engine, &program);
            let pieces = [
                (
                    "left#Pair",
                    "pub struct Pair {\n    pub side: i64,\n}\n\
                 impl Pair {\n    pub fn new() -> Self {\n        Pair { side: 2 }\n    }\n\
                 \x20   pub fn wide(&self) -> i64 {\n        self.side\n    }\n}\n\
                 pub fn paired() -> Pair {\n    Pair::new()\n}\n",
                ),
                ("left#other", "pub fn other() -> i64 {\n    3\n}\n"),
                // A std trait no earlier source names joins with its piece.
                (
                    "left#largest",
                    "pub fn largest<T: PartialOrd>(one: T, other: T) -> T {\n    \
                 if one > other { one } else { other }\n}\n",
                ),
            ];
            for (identity, text) in pieces {
                let next = super::source::Id::from_index(program.source().len());
                let piece = scope
                    .piece(
                        &engine,
                        next,
                        super::PieceText {
                            module: "left".into(),
                            path: Box::new(["left".into()]),
                            identity: identity.into(),
                            text: text.into(),
                        },
                    )
                    .expect("the piece resolves");
                assert!(program.append_piece(piece, engine.host_registry()).is_ok());
                let (extended, before) = bases.extended(&engine, &program);
                assert!(before.is_some(), "the base before {identity} joins differs");
                assert_eq!(extended, None, "the base extended by {identity}");
                assert_eq!(
                    program.std_traits().contains_key("PartialOrd"),
                    identity == "left#largest",
                    "the piece {identity} and the std traits the program names"
                );
            }
        }
    }
}
