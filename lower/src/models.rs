//! The program's and the crates' models: the lowering tables every parser
//! shares, and each nominal type's model.

use super::inference::AssociatedTypes;
use super::instances::Instances;
use super::obligation;
use super::ty::Ty;
use super::{
    function_name, inherit_block_names, inherit_names, instance_text, is_iterator_trait,
    item_generics, lex_rust, mentions_parameter, opaque_outputs, sequence, source_span,
    trait_objects, use_blocks, ImplArguments,
};
use rawr_resolve::method;
use rawr_resolve::{item, Program};
use rawr_runtime::resolved;
use rawr_runtime::tokenizer::Token;
use rawr_runtime::{capability, type_def, Engine, ImmutableString, Position, Shared, Span};
use std::collections::{BTreeMap, BTreeSet};

/// One source context over the program-wide lowering tables, which every
/// function, method and closure parser shares rather than copies.
#[derive(Clone)]
pub(super) struct Models {
    pub(super) context: rawr_runtime::program::source::Id,
    pub(super) tables: Shared<Tables>,
    /// The first segment of a path being read that starts with `::`
    /// (`::image::ImageReader`): an outside crate, which no `use` shadows.
    pub(super) global_head: Option<ImmutableString>,
    /// The instance's type parameter whose path is being read, which hides
    /// the items and imports of its name, as rustc's generic parameter
    /// does: `Theme::default()` in `impl<.., Theme, ..>` beside `use
    /// crate::core::Theme`.
    pub(super) parameter_head: Option<ImmutableString>,
    /// Where the lowering is in the source, which says whether a name a
    /// block's `use` binds is in scope; `NONE` before any token is read.
    pub(super) at: Position,
    /// Native closure copies retain the original whole-candidate contribution.
    #[cfg(feature = "rust-import")]
    pub(super) _imported_owner: Option<rawr_runtime::keep::Keep>,
    /// What a call of a crate trait's member over `Self` binds of the
    /// trait's native impls: what the call proves for an executable's
    /// reveal and lowering (`entry::with_uses`), the whole inventory for
    /// the native build's plan (#2698).
    #[cfg(feature = "rust-import")]
    pub(super) collecting: super::exact::Collecting,
    /// What a parser's setup reads of the native impls of the crate traits
    /// a projection names (`Parser::read_native_associated`), made by the
    /// first parser over these tables and shared by each later one, until
    /// a round extends or reveals them.
    #[cfg(feature = "rust-import")]
    pub(super) native_associated: Shared<std::sync::OnceLock<Option<NativeAssociated>>>,
    /// What each lookup of trait impls' functions found so far
    /// (`Models::trait_functions_found`) over these tables: a round that
    /// extends or reveals them starts another.
    #[cfg(feature = "rust-import")]
    found: Shared<std::sync::Mutex<Found>>,
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) _meter: Meter,
}

/// The digest of the functions each lookup of trait impls' functions finds
/// (`Models::trait_functions_found`).
#[cfg(feature = "rust-import")]
type Found = BTreeMap<super::kept::TraitFunctions, Option<[u8; 32]>>;

/// What `Parser::read_native_associated` made of a compile's tables: the
/// associated types, how many inference variables the reading took, what it
/// asked of the program beside its key, and the purpose it read them for.
#[cfg(feature = "rust-import")]
pub(super) struct NativeAssociated {
    pub(super) native: Shared<super::inference::Native>,
    pub(super) next: usize,
    pub(super) asked: Vec<super::kept::Read>,
    pub(super) collecting: super::exact::Collecting,
}

/// What blocks bind, by source and name, each with its block: a name read
/// in a block is the innermost enclosing block's that binds it, else the
/// module's (`Models::in_block`).
pub(super) type Blocks<T> =
    BTreeMap<(rawr_runtime::program::source::Id, ImmutableString), Vec<(Span, T)>>;

/// Bind in `to` each name `from` binds in `map` that `to` doesn't, and
/// that `module_level` says `from` binds outside its blocks
/// (`Tables::inherit_module_scopes`).
#[cfg(feature = "rust-import")]
fn inherit<V: Clone>(
    map: &mut BTreeMap<(rawr_runtime::program::source::Id, ImmutableString), V>,
    from: rawr_runtime::program::source::Id,
    to: rawr_runtime::program::source::Id,
    module_level: impl Fn(&ImmutableString) -> bool,
) {
    let bound = map
        .range((from, ImmutableString::new())..)
        .take_while(|((source, _), _)| *source == from)
        .filter(|((_, name), _)| module_level(name) && !map.contains_key(&(to, name.clone())))
        .map(|((_, name), value)| ((to, name.clone()), value.clone()))
        .collect::<Vec<_>>();
    map.extend(bound);
}

/// The program-wide lowering tables, built once per lowering.
pub(super) struct Tables {
    /// Each type's `IndexMut::index_mut` whose body is `&mut <place>`: its
    /// parameter's name and its body's text, inlined where the type is
    /// indexed (`indexed_place`).
    pub(super) index_mut: BTreeMap<type_def::Id, (ImmutableString, String)>,
    pub(super) runtime: rawr_runtime::program::model::Model,
    pub(super) host: Shared<rawr_runtime::host::Registry>,
    /// The `macro_rules!` macros of dependencies a piece's bodies call that
    /// no facade holds, read from their crates' source
    /// (`Program::source_macros`).
    #[cfg(feature = "rust-import")]
    pub(super) source_macros:
        Shared<BTreeMap<ImmutableString, rawr_runtime::host::item::Definition>>,
    /// What the program may reach while it compiles: the files
    /// `include_str!` reads and the variables `env!` reads (D683.4).
    pub(super) access: rawr_runtime::Access,
    /// The features Cargo enables for the package: `cfg(feature = "..")`
    /// holds for each.
    pub(super) features: rawr_runtime::features::Enabled,
    /// The edition each source's package is written in, by the source's
    /// index: empty for a source compiled alone.
    editions: Box<[rawr_runtime::edition::Edition]>,
    /// The entry package's workspace, as Cargo described it when the
    /// program loaded: what `env!("CARGO_CRATE_NAME")` and
    /// `module_path!()` name the entry target by.
    pub(super) workspace: Option<std::sync::Arc<rawr_resolve::project::cargo::Workspace>>,
    pub(super) imports:
        BTreeMap<(rawr_runtime::program::source::Id, ImmutableString), rawr_resolve::item::Binding>,
    /// Each source's module imports in the macro namespace of a name an
    /// item of the source declares in another, as rustc binds `pub use
    /// crate::text_macro as text;` beside `fn text`: only a `name!` call
    /// reads them.
    pub(super) macro_imports:
        BTreeMap<(rawr_runtime::program::source::Id, ImmutableString), rawr_resolve::item::Binding>,
    /// Each source's module imports of a crate's generic function no
    /// facade holds (`Import::CrateSource`) beside a module of its name
    /// the same `use` binds, as `use iced::widget::container` binds the
    /// module and `helpers`'s `container` on a build that never named the
    /// function (#2698): a call by the name reads it, and a path through
    /// the name the module.
    pub(super) source_functions:
        BTreeMap<(rawr_runtime::program::source::Id, ImmutableString), rawr_resolve::item::Binding>,
    /// Each source's original imports and their lexical scopes (D652).
    pub(super) lexical: BTreeMap<rawr_runtime::program::source::Id, Box<[rawr_runtime::item::Use]>>,
    /// The crate traits each source's `use`s put in scope, each with the
    /// block its `use` is in (`None` for the module's).
    pub(super) trait_imports: TraitImports,
    /// Where rustc puts a `use` it suggests in each source's module.
    pub(super) placements: BTreeMap<rawr_runtime::program::source::Id, Position>,
    /// The blocks a name is in scope in when only blocks' `use`s bind it
    /// in its source: rustc scopes a block's `use` to the block (#7).
    pub(super) block_scopes:
        BTreeMap<(rawr_runtime::program::source::Id, ImmutableString), Box<[Span]>>,
    /// The type each source names, by its definition (`by_definition`): a
    /// name a module's `use` or an alias gives a type is one more name for
    /// the one declaration, never a copy of it.
    by_name: BTreeMap<(rawr_runtime::program::source::Id, ImmutableString), type_def::Id>,
    /// The types blocks declare or import, each with its block (#1631), by
    /// definition.
    block_nominals: Blocks<type_def::Id>,
    /// The functions, constants and statics blocks declare or import, each
    /// by its key (`functions_by_key`).
    block_functions: Blocks<rawr_runtime::item::Key>,
    /// Each written block static's site, by where its name is: what its key
    /// is after its file's identity (D862). The body that declares it and
    /// every item nested there read it by this key.
    block_static_sites: BTreeMap<(rawr_runtime::program::source::Id, Position), ImmutableString>,
    /// The imports of blocks' `use`s.
    pub(super) block_imports: Blocks<rawr_resolve::item::Binding>,
    /// The source that declares each script type.
    pub(super) declared_in: BTreeMap<type_def::Id, rawr_runtime::program::source::Id>,
    /// The enum variants each source imports by name (`use Shape::*;`), with
    /// the name of their enum in that source.
    pub(super) variants:
        BTreeMap<(rawr_runtime::program::source::Id, ImmutableString), Box<[ImmutableString]>>,
    /// The crate enums' variants each source imports by name (`use
    /// iced::Center;`), each as the hidden name its enum is imported under
    /// and the variant's own name, which a renamed import keeps.
    pub(super) host_variants:
        BTreeMap<(rawr_runtime::program::source::Id, ImmutableString), Box<[ImmutableString]>>,
    /// Each script type's declaration, held once: every other table of
    /// types names one by its definition.
    pub(super) by_definition: BTreeMap<type_def::Id, Nominal>,
    /// The definition of each script type, by its identity
    /// ([`Self::identified`]).
    by_identity: BTreeMap<type_def::Identity, type_def::Id>,
    pub(super) qualified_functions:
        BTreeMap<(rawr_runtime::program::source::Id, Span), rawr_runtime::item::Key>,
    pub(super) qualified_owners:
        BTreeMap<(rawr_runtime::program::source::Id, Span), type_def::Identity>,
    /// The type alias a body's path names through a module, by the path's
    /// span.
    pub(super) qualified_aliases:
        BTreeMap<(rawr_runtime::program::source::Id, Span), resolved::Alias>,
    pub(super) qualified_pattern_owners:
        BTreeMap<(rawr_runtime::program::source::Id, Span), type_def::Identity>,
    pub(super) qualified_rust:
        BTreeMap<(rawr_runtime::program::source::Id, Span), Box<[ImmutableString]>>,
    /// The crate trait a body's path names through a module, by the span
    /// of the trait's path, as the name the trait is known by.
    qualified_traits: BTreeMap<(rawr_runtime::program::source::Id, Span), ImmutableString>,
    /// The name each source writes a crate trait by, when another module's
    /// trait has that name too, with the path the trait is known by, and
    /// each name a block's trait has there, with its block.
    trait_names:
        BTreeMap<(rawr_runtime::program::source::Id, ImmutableString), rawr_resolve::Known>,
    /// The app crate whose shadow holds an async `main`'s entry (D513.4).
    pub(super) entry_crate: Option<ImmutableString>,
    /// The marked types the runner holds as their mirrors in rawr's copy
    /// of the crate, by package and path (#1249).
    #[cfg(feature = "rust-import")]
    pub(super) mirrors: BTreeSet<Box<[ImmutableString]>>,
    /// Whether the crate root is native Rust (`resolve::Program::
    /// native_root`), so a marked type has a stand-in of its own.
    #[cfg(feature = "rust-import")]
    pub(super) native_root: bool,
    /// Each marked type by its mirror's identity, which the native crate's
    /// signatures name it by: `fn base(theme: &Theme)` in a native module
    /// takes the marked `Theme`.
    #[cfg(feature = "rust-import")]
    pub(super) mirrored: std::sync::Arc<super::ty::Mirrored>,
    /// The crates the program's paths may start with (`Program::crates`).
    pub(super) crates: Option<rawr_resolve::extern_prelude::Prelude>,
    /// The type aliases each source names, resolved once with the headers.
    pub(super) aliases:
        BTreeMap<(rawr_runtime::program::source::Id, ImmutableString), resolved::Alias>,
    /// The module each source is, which decides what it sees of another
    /// module's private items.
    pub(super) namespaces: BTreeMap<rawr_runtime::program::source::Id, rawr_resolve::Namespace>,
    /// The file each source is written in, as its diagnostics name it: an
    /// inline module's is its file's.
    pub(super) files: BTreeMap<rawr_runtime::program::source::Id, ImmutableString>,
    /// Each type's inherent functions by name: of two impls for its
    /// instances (`impl Foo<i32>` and `impl Foo<i64>`), the first's.
    pub(super) methods: BTreeMap<(type_def::Id, ImmutableString), method::Definition>,
    /// The inherent functions of a name two impls for a type's instances
    /// each give, which a call selects by its Self type
    /// (`Parser::self_typed_method`).
    pub(super) self_typed_methods:
        BTreeMap<(type_def::Id, ImmutableString), Box<[method::Definition]>>,
    /// Each type's `impl From<T>` functions, by the type converted to.
    pub(super) conversions: BTreeMap<type_def::Id, Vec<method::Definition>>,
    /// Functions of `impl Trait for Owner` blocks (and the trait defaults
    /// each such impl receives), by owner and function name, which a
    /// lowering looks up through `trait_functions` and its kin, each a
    /// read of the kept result being made (#2698).
    trait_methods: BTreeMap<(type_def::Id, ImmutableString), Vec<method::Definition>>,
    /// The crate's trait declarations by name, with their sources.
    pub(super) traits: BTreeMap<ImmutableString, (rawr_runtime::program::source::Id, item::Trait)>,
    /// The std type names the program reads through glob imports, which
    /// rustc writes by their paths (`trimmed::glob_names`).
    pub(super) glob_names: BTreeSet<ImmutableString>,
    /// `(trait, owner)` for each `impl Trait for Owner`.
    pub(super) impls: BTreeSet<(ImmutableString, type_def::Id)>,
    /// The crate types with an impl written for their `'static` instance
    /// (`impl Copy for Foo<'static>`), whose borrows the checker leaves to
    /// rustc.
    pub(super) static_impls: BTreeSet<type_def::Id>,
    /// The trait arguments of each `impl Trait<A> for Owner` of a generic
    /// trait, with the impl's own parameters.
    pub(super) impl_arguments: BTreeMap<(ImmutableString, type_def::Id), ImplArguments>,
    /// The bounds each `impl Trait for Owner<..>` asks of the owner's
    /// arguments, by trait and owner: `T: Debug` of `impl<T: Debug> Summary
    /// for Wrapper<T>`.
    pub(super) impl_bounds: BTreeMap<(ImmutableString, type_def::Id), Vec<obligation::Impl>>,
    /// The bounds each `impl Trait for &Owner<..>` (or, `true`, `&mut
    /// Owner<..>`) asks of the owner's arguments, by trait, owner and
    /// mutability: an impl of the reference's own, apart from `Owner`'s.
    pub(super) reference_impls:
        BTreeMap<(ImmutableString, type_def::Id, bool), Vec<obligation::Impl>>,
    /// The distinct argument lists without parameters of each generic
    /// trait's impls: one dispatcher per instance.
    pub(super) trait_instances: BTreeMap<ImmutableString, Vec<Box<[resolved::Type]>>>,
    /// `type Name = T;` of each `impl Trait for Owner`.
    pub(super) associated: Shared<AssociatedTypes>,
    /// The crate traits a bound names whose headers declare associated
    /// types, as iced's `container::Catalog` declares `Class`: a
    /// projection on a parameter they bound is the impl's type once the
    /// parameter is a crate type (`Parser::read_native_associated`).
    #[cfg(feature = "rust-import")]
    pub(super) native_projected: Shared<Box<[ImmutableString]>>,
    /// The std traits among `traits` (`Clone`, `Display`, ..).
    pub(super) std_traits: BTreeSet<ImmutableString>,
    /// Every function's opaque outputs by name (D1109): type parameters
    /// no caller chooses, which every body knows by their bounds.
    pub(super) opaque_outputs: Shared<BTreeMap<resolved::Opaque, item::OpaqueOutput>>,
    /// The function each source names, by its key.
    functions:
        BTreeMap<(rawr_runtime::program::source::Id, ImmutableString), rawr_runtime::item::Key>,
    /// Each function's declaration, held once: a name a `use` gives a
    /// function is one more name for it, and a revealed output is written
    /// to the one declaration every name reads.
    pub(super) functions_by_key: BTreeMap<rawr_runtime::item::Key, ScriptFunction>,
    /// The key of each function that holds a crate trait's provided method
    /// (`rawr_runtime::naming::provided`), found once per lowering: a method call
    /// asks for them, and every opened module's bindings are functions
    /// too (#2698).
    #[cfg(feature = "rust-import")]
    pub(super) provided: Box<[rawr_runtime::item::Key]>,
    pub(super) sources: rawr_runtime::program::source::Table,
    /// The program's root file: the crate root Cargo built the target from.
    pub(super) entry: rawr_runtime::program::source::Id,
    /// The generic functions compiled per instantiation (D629).
    pub(super) instances: crate::instances::Instances,
    /// The program's generic functions and inherent methods whose bodies
    /// use their parameters' types, each with those parameters: each is
    /// lowered per instance its calls bind (D1115).
    pub(super) templates: BTreeMap<rawr_runtime::item::Key, Box<[ImmutableString]>>,
    /// The script's impls of crate traits for its own types, which a
    /// crate's bound selects as rustc selects an impl (D627, D629).
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub(super) script_impls: Vec<ScriptTraitImpl>,
    /// The program's own `macro_rules!` macros and their scopes.
    pub(super) macros: rawr_runtime::macros::Table,
    /// Each of `macros`' rules, by its source and span, read once.
    pub(super) macro_rules: MacroRules,
    /// The tokens of the expansion of each call in a body that is laid
    /// out past its file's lines, inside the braces it is laid out in, by
    /// its source and where the call is written: the lowering reads the
    /// call from them, where the resolver read their paths.
    pub(super) laid_out: LaidOut,
    /// How much of the program these tables read: a reveal's round that
    /// appends instances adds what it appended (`Models::extend`).
    #[cfg(feature = "rust-import")]
    read: rawr_resolve::model::Extent,
    /// How many of the program's sources these tables read: a round that
    /// appends a piece of a crate module adds its source
    /// (`Tables::add_sources`, D1187.3).
    #[cfg(feature = "rust-import")]
    sources_read: usize,
    /// How many outputs a reveal named in these tables
    /// (`Models::reveal`), which an interface kept across rounds is
    /// stamped with (`kept::Stamp`).
    #[cfg(feature = "rust-import")]
    pub(super) revealed: usize,
    /// Those outputs' members, in the order they were named, which an
    /// interface kept across rounds reads again alone (`Base::revealed`).
    #[cfg(feature = "rust-import")]
    pub(super) revealed_members: Vec<rawr_resolve::instantiation::Member>,
}

/// The crate traits each source's `use`s put in scope, each with the block
/// its `use` is in (`None` for the module's).
pub(super) type TraitImports =
    BTreeMap<rawr_runtime::program::source::Id, Box<[(Option<Span>, ImmutableString)]>>;

/// The tokens of each call's expansion laid out past its file's lines, by
/// its source and where the call is written (`Tables::laid_out`).
/// Each `macro_rules!` definition's rules, by its source and span
/// (`Models::macro_rules`).
pub(super) type MacroRules = BTreeMap<
    (rawr_runtime::program::source::Id, Span),
    Result<Shared<rawr_runtime::macro_rules::Rules>, rawr_runtime::macro_rules::Malformed>,
>;

pub(super) type LaidOut =
    BTreeMap<(rawr_runtime::program::source::Id, Position), Shared<[(Token, Position)]>>;

/// A script's impl of a crate's trait for a script type (`Tables::
/// script_impls`): `impl<R: renderer::Renderer> Widget<M, T, R> for Quad`.
#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
#[derive(Clone)]
pub(super) struct ScriptTraitImpl {
    /// The impl item's index in this compile's program.
    pub(super) index: usize,
    /// The keys of the impl's methods, which name it across compiles
    /// (`demand::Seed`).
    #[cfg(feature = "rust-import")]
    pub(super) methods: Box<[rawr_runtime::item::Key]>,
    /// The trait's path from its crate's root.
    pub(super) path: ImmutableString,
    /// The impl's own type parameters.
    pub(super) generics: Box<[ImmutableString]>,
    /// The type it is for.
    pub(super) owner: resolved::Type,
    /// The trait's arguments as the header writes them.
    pub(super) arguments: Box<[resolved::Type]>,
    /// The crate traits each of `generics` is bounded by, as the impl's
    /// `W: Widget<Message, Theme, Renderer>` (`Generic::crate_bounds`).
    pub(super) crate_bounds: Box<[(ImmutableString, resolved::Type)]>,
    /// The associated types it gives, by name, as `type State = Strokes`.
    pub(super) associated: Box<[(ImmutableString, resolved::Type)]>,
}

impl ScriptTraitImpl {
    /// The impl at `index` among `program`'s items, `shell`, when it is a
    /// script's impl of a crate trait for a script type.
    fn of(program: &Program, index: usize, shell: &item::Shell) -> Option<Self> {
        let _ = program;
        let item::Kind::Impl(implementation) = &shell.kind else {
            return None;
        };
        let Some(item::TraitImpl::Native {
            path, arguments, ..
        }) = &implementation.trait_
        else {
            return None;
        };
        matches!(
            &implementation.owner,
            resolved::Type::Path(resolved::Path {
                target: resolved::Target::Script { .. },
                ..
            })
        )
        .then(|| Self {
            index,
            #[cfg(feature = "rust-import")]
            methods: super::demand::impl_methods(program, implementation),
            path: path.clone(),
            generics: implementation
                .generics
                .iter()
                .map(|generic| generic.name.text.clone())
                .collect(),
            owner: implementation.owner.clone(),
            arguments: arguments.clone(),
            crate_bounds: implementation
                .generics
                .iter()
                .flat_map(|generic| {
                    generic
                        .crate_bounds
                        .iter()
                        .map(|bound| (generic.name.text.clone(), bound.clone()))
                })
                .collect(),
            associated: implementation
                .associated
                .iter()
                .map(|(name, ty)| (name.text.clone(), ty.clone()))
                .collect(),
        })
    }
}

impl std::ops::Deref for Models {
    type Target = Tables;

    fn deref(&self) -> &Tables {
        &self.tables
    }
}

#[cfg(any(test, feature = "test-fixtures"))]
std::thread_local! {
    static MODEL_CLONES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(any(test, feature = "test-fixtures"))]
pub(super) struct Meter;

#[cfg(any(test, feature = "test-fixtures"))]
impl Clone for Meter {
    fn clone(&self) -> Self {
        MODEL_CLONES.with(|clones| clones.set(clones.get() + 1));
        Self
    }
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn reset_model_clones() {
    MODEL_CLONES.with(|clones| clones.set(0));
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn model_clones() -> usize {
    MODEL_CLONES.with(std::cell::Cell::get)
}

#[derive(Clone)]
pub(super) struct ScriptFunction {
    pub(super) key: rawr_runtime::item::Key,
    /// The file that defines it.
    pub(super) source: rawr_runtime::program::source::Id,
    pub(super) definition: item::Function,
    pub(super) generated: ImmutableString,
}

#[derive(Clone)]
pub(super) enum Nominal {
    Struct {
        definition: type_def::Definition,
        item: item::Struct,
    },
    Enum {
        definition: type_def::Definition,
        item: item::Enum,
    },
}

impl Models {
    pub(super) fn new(
        program: &Program,
        instances: &Instances,
        runtime: rawr_runtime::program::model::Model,
        host: Shared<rawr_runtime::host::Registry>,
        engine: &Engine,
    ) -> Self {
        let definitions: BTreeMap<_, _> = program
            .types()
            .iter()
            .cloned()
            .map(|definition| (definition.id(), definition))
            .collect();
        let mut by_name = BTreeMap::new();
        let mut declared_in = BTreeMap::new();
        let mut by_definition = BTreeMap::new();
        let mut by_identity = BTreeMap::new();
        let mut inherent =
            BTreeMap::<(type_def::Id, ImmutableString), Vec<method::Definition>>::new();
        for method in program
            .methods()
            .iter()
            .filter(|method| method.conversion().is_none() && method.trait_name().is_none())
        {
            inherent
                .entry((method.owner(), method.name().into()))
                .or_default()
                .push(method.clone());
        }
        let methods = inherent
            .iter()
            .map(|(key, definitions)| (key.clone(), definitions[0].clone()))
            .collect();
        let self_typed_methods = inherent
            .into_iter()
            .filter(|(_, definitions)| definitions.len() > 1)
            .map(|(key, definitions)| (key, definitions.into_boxed_slice()))
            .collect();
        let mut trait_methods =
            BTreeMap::<(type_def::Id, ImmutableString), Vec<method::Definition>>::new();
        let mut impls = BTreeSet::new();
        for method in program.methods().iter().chain(program.builtin_methods()) {
            if let Some(trait_name) = method.trait_name() {
                if method.reference_self().is_none() {
                    impls.insert((trait_name.clone(), method.owner()));
                }
                trait_methods
                    .entry((method.owner(), method.name().into()))
                    .or_default()
                    .push(method.clone());
            }
        }
        let traits = program
            .items()
            .iter()
            .filter_map(|shell| match &shell.kind {
                item::Kind::Trait(declared) => {
                    Some((declared.name.text.clone(), (shell.source, declared.clone())))
                }
                _ => None,
            })
            .collect::<BTreeMap<_, _>>();
        // The std traits the crate implements by hand, unless it declares
        // its own of that name.
        let mut traits = traits;
        let mut std_traits = BTreeSet::new();
        let bounds = program
            .items()
            .iter()
            .flat_map(|shell| item_generics(&shell.kind))
            .flat_map(|generic| generic.traits.iter())
            // `type Item: Into<String>;` bounds by a prelude trait too.
            .chain(program.items().iter().flat_map(|shell| {
                match &shell.kind {
                    item::Kind::Trait(declared) => declared
                        .associated_bounds
                        .iter()
                        .flat_map(|(_, traits)| traits.iter())
                        .collect::<Vec<_>>(),
                    _ => Vec::new(),
                }
            }))
            .map(|name| name.text.clone())
            .collect::<BTreeSet<_>>();
        // The std traits the crate implements or bounds by, with their
        // supertraits (an `Ord` bound reaches `PartialOrd`'s `partial_cmp`).
        let mut used = impls
            .iter()
            .map(|(trait_name, _)| trait_name.clone())
            .chain(
                bounds
                    .into_iter()
                    .filter(|name| program.std_traits().contains_key(name)),
            )
            .collect::<BTreeSet<_>>();
        let mut pending = used.iter().cloned().collect::<Vec<_>>();
        while let Some(name) = pending.pop() {
            let Some(declared) = program.std_traits().get(&name) else {
                continue;
            };
            for parent in declared.supertraits.1.iter() {
                if used.insert(parent.text.clone()) {
                    pending.push(parent.text.clone());
                }
            }
        }
        let mut declarations = program.std_traits().clone();
        // std's `Error`, which `Box<dyn Error>` names without an impl, std's
        // `Any`, which a crate's `Box<dyn Any>` field is an object of where
        // no source names it (#2761), and each std trait a body names a
        // trait object of (`Vec<Box<dyn Display>>`), as the program's scope
        // has it.
        let uses = rawr_resolve::std_trait::uses(program.items());
        let objects = trait_objects(engine, program.source().texts());
        let named = objects.iter().filter_map(|segments| {
            let segments = segments.iter().map(String::as_str).collect::<Vec<_>>();
            let name = *segments.last()?;
            // `dyn Iterator<Item = T>` is rawr's own iterator (`dyn_type`).
            if is_iterator_trait(name) {
                return None;
            }
            let definition = match &segments[..] {
                [_] => rawr_resolve::std_trait::named(
                    name,
                    uses.iter()
                        .map(|(binding, qualified)| (binding.as_str(), qualified.as_str())),
                )?,
                _ => rawr_resolve::std_trait::by_path(&segments)?,
            };
            Some((
                ImmutableString::from(rawr_resolve::std_trait::known(definition)),
                Some(definition),
            ))
        });
        for (name, definition) in [("Error", None), ("Any", None)]
            .map(|(name, definition)| (ImmutableString::from(name), definition))
            .into_iter()
            .chain(named)
        {
            if traits.contains_key(&name) {
                continue;
            }
            if !declarations.contains_key(&name)
                && let Some(declared) = definition
                    .or_else(|| rawr_resolve::std_trait::anywhere(&name))
                    .and_then(|definition| {
                        rawr_resolve::std_trait::declaration(definition, &[], &host)
                    })
            {
                declarations.insert(name.clone(), declared);
            }
            used.insert(name);
        }
        for trait_name in &used {
            if !traits.contains_key(trait_name)
                && let Some(declared) = declarations.get(trait_name)
            {
                traits.insert(
                    trait_name.clone(),
                    (rawr_runtime::program::source::Id::ROOT, declared.clone()),
                );
                // A std trait whose methods rawr's runtime runs for its own
                // values falls back to them; another dispatches as a crate
                // trait does.
                if declared
                    .std
                    .is_some_and(rawr_resolve::std_trait::runs_builtin)
                {
                    std_traits.insert(trait_name.clone());
                }
            }
        }
        let mut conversions = BTreeMap::<type_def::Id, Vec<method::Definition>>::new();
        for method in program
            .methods()
            .iter()
            .chain(program.builtin_methods())
            // A conversion compiled per instantiation is chosen as its
            // template, which binds its instance (D629).
            .filter(|method| {
                method.conversion().is_some() && !instances.types.contains_key(method.key())
            })
        {
            conversions
                .entry(method.owner())
                .or_default()
                .push(method.clone());
        }
        let mut functions = BTreeMap::new();
        let mut functions_by_key = BTreeMap::new();
        let mut imports = BTreeMap::<_, item::Binding>::new();
        let mut macro_imports = BTreeMap::<_, item::Binding>::new();
        let mut source_functions = BTreeMap::<_, item::Binding>::new();
        let mut block_nominals = Blocks::new();
        let mut block_functions = Blocks::new();
        let mut block_imports = Blocks::<item::Binding>::new();

        for shell in program.items().iter() {
            let nominal = match &shell.kind {
                item::Kind::Struct(item) => Nominal::Struct {
                    definition: definitions[&item.definition].clone(),
                    item: item.clone(),
                },
                item::Kind::Enum(item) => Nominal::Enum {
                    definition: definitions[&item.definition].clone(),
                    item: item.clone(),
                },
                item::Kind::Use(_)
                | item::Kind::Impl(_)
                | item::Kind::Trait(_)
                | item::Kind::Function(_) => continue,
            };
            let key = (shell.source, nominal.name().into());
            let id = nominal.definition().id();
            match shell.scope() {
                Some(block) => block_nominals.entry(key).or_default().push((block, id)),
                None => {
                    by_name.insert(key, id);
                }
            }
            declared_in.insert(id, shell.source);
            by_identity.insert(nominal.identity(), id);
            by_definition.insert(id, nominal);
        }

        for shell in program.items().iter() {
            if let item::Kind::Function(function) = &shell.kind {
                let key = shell
                    .key
                    .clone()
                    .expect("resolved functions retain stable item keys");
                let script = ScriptFunction {
                    key: key.clone(),
                    source: shell.source,
                    definition: function.clone(),
                    generated: function_name(&key).into(),
                };
                let name = (shell.source, function.name.text.clone());
                match shell.scope() {
                    Some(block) => block_functions
                        .entry(name)
                        .or_default()
                        .push((block, key.clone())),
                    None => {
                        functions.insert(name, key.clone());
                    }
                }
                functions_by_key.insert(key, script);
            }
        }

        let mut imported_variants = Vec::new();
        let mut ordering_variants = Vec::new();
        let mut host_variants = Vec::new();
        // A name only blocks' `use`s bind is in scope in those blocks; one a
        // module's `use` or an item of the source binds is in scope there.
        let declared = by_name
            .keys()
            .chain(functions.keys())
            .cloned()
            .collect::<BTreeSet<_>>();
        let mut block_scopes = BTreeMap::<_, Vec<Span>>::new();
        let mut module_names = BTreeSet::new();
        for shell in program.items().iter() {
            let item::Kind::Use(item) = &shell.kind else {
                continue;
            };
            let blocks = program
                .lexical()
                .get(&shell.source)
                .and_then(|imports| use_blocks(imports, item.span));
            for binding in &item.bindings {
                let key = (shell.source, binding.name.text.clone());
                match &blocks {
                    Some(blocks) if !declared.contains(&key) => {
                        block_scopes.entry(key).or_default().extend(blocks);
                    }
                    _ => {
                        module_names.insert(key);
                    }
                }
            }
            for binding in &item.bindings {
                // A module and a function of its name, bound in their own
                // namespaces, read as one name.
                let key = (shell.source, binding.name.text.clone());
                let join = |previous: Option<item::Binding>| match previous {
                    Some(previous) if previous.target.namespace() != binding.target.namespace() => {
                        item::Binding::join(previous, binding.clone())
                    }
                    _ => binding.clone(),
                };
                // A block's `use` binds its names in its block.
                match item.header.scope {
                    Some(block) => {
                        let bound = block_imports.entry(key.clone()).or_default();
                        let previous = bound
                            .iter()
                            .position(|(scope, _)| *scope == block)
                            .map(|index| bound.remove(index).1);
                        bound.push((block, join(previous)));
                    }
                    // A macro the name binds beside an item of the source
                    // or another namespace's import, as `use
                    // iced::widget::column;` binds a from-source function
                    // and the crate's `column!`: a `name!` call reads it,
                    // and every other use the other.
                    None if binding.target.namespace() == item::Namespace::Macro
                        && (declared.contains(&key)
                            || imports.get(&key).is_some_and(|bound| {
                                bound.target.namespace() != item::Namespace::Macro
                            })) =>
                    {
                        macro_imports.insert(key.clone(), binding.clone());
                    }
                    None => {
                        let previous = match imports.remove(&key) {
                            Some(previous)
                                if previous.target.namespace() == item::Namespace::Macro
                                    && binding.target.namespace() != item::Namespace::Macro =>
                            {
                                macro_imports.insert(key.clone(), previous);
                                None
                            }
                            previous => previous,
                        };
                        let joined = match beside_module(previous, binding) {
                            Ok((module, function)) => {
                                source_functions.insert(key.clone(), function);
                                module
                            }
                            Err(previous) => join(previous),
                        };
                        imports.insert(key.clone(), joined);
                    }
                }
                match &binding.target {
                    item::Import::ScriptType { identity, .. } => {
                        let nominal = *by_identity
                            .get(identity)
                            .expect("resolved script imports retain nominal identity");
                        match item.header.scope {
                            Some(block) => block_nominals
                                .entry(key)
                                .or_default()
                                .push((block, nominal)),
                            None => {
                                by_name.insert(key, nominal);
                            }
                        }
                    }
                    item::Import::ScriptItem { key: item_key } => {
                        assert!(
                            functions_by_key.contains_key(item_key),
                            "resolved script item imports retain callable identity"
                        );
                        let function = item_key.clone();
                        match item.header.scope {
                            Some(block) => block_functions
                                .entry(key)
                                .or_default()
                                .push((block, function)),
                            None => {
                                functions.insert(key, function);
                            }
                        }
                    }
                    item::Import::Variant { identity, .. } => {
                        imported_variants.push((
                            shell.source,
                            binding.name.text.clone(),
                            identity.clone(),
                        ));
                    }
                    item::Import::OrderingVariant => {
                        ordering_variants.push((shell.source, binding.name.text.clone()));
                    }
                    item::Import::HostVariant { owner } => {
                        host_variants.push((
                            shell.source,
                            binding.name.text.clone(),
                            owner.clone(),
                            binding.qualified.clone(),
                        ));
                    }
                    item::Import::Module
                    | item::Import::ModuleItem { .. }
                    | item::Import::Type { .. }
                    | item::Import::Item { .. }
                    | item::Import::Alias
                    | item::Import::Derive
                    | item::Import::CrateMacro
                    | item::Import::CrateSource => {}
                }
            }
        }
        let block_scopes = block_scopes
            .into_iter()
            .filter(|(key, _)| !module_names.contains(key))
            .map(|(key, blocks)| (key, blocks.into_boxed_slice()))
            .collect();
        // An imported variant reads as its enum's path, `Shape::Circle`. The
        // enum is named by its own name in that source, which a different
        // type of that name there leaves to a name no source can write.
        let mut variants = BTreeMap::new();
        for (source, name, identity) in imported_variants {
            let nominal = *by_identity
                .get(&identity)
                .expect("resolved variant imports retain nominal identity");
            let declared = &by_definition[&nominal];
            let own: ImmutableString = declared.name().into();
            let owner = match by_name.get(&(source, own.clone())) {
                Some(named) if by_definition[named].identity() == declared.identity() => own,
                Some(_) => {
                    let hidden: ImmutableString = format!("{own}\u{2}").into();
                    by_name.insert((source, hidden.clone()), nominal);
                    hidden
                }
                None => {
                    by_name.insert((source, own.clone()), nominal);
                    own
                }
            };
            variants.insert((source, name), Box::from([owner]));
        }
        for key in ordering_variants {
            variants.insert(
                key,
                Box::from(["std".into(), "cmp".into(), "Ordering".into()]),
            );
        }
        // A crate enum's variant reads as its enum's variant,
        // `Alignment::Center`, with the enum imported under a name no source
        // can write. A renamed import keeps the variant's own name.
        let mut variant_owners =
            BTreeMap::<(rawr_runtime::program::source::Id, ImmutableString), ImmutableString>::new(
            );
        let mut host_variants_by_name = BTreeMap::new();
        for (source, name, owner, qualified) in host_variants {
            let Some(rawr_runtime::host::Entry::Type(definition)) = host.entry(&owner) else {
                continue;
            };
            let canonical = host.canonical_str(&qualified);
            let Some(variant) = canonical.rsplit("::").next() else {
                continue;
            };
            let count = variant_owners.len();
            let hidden = variant_owners
                .entry((source, owner.clone()))
                .or_insert_with(|| format!("\u{2}{count}").into())
                .clone();
            imports
                .entry((source, hidden.clone()))
                .or_insert_with(|| item::Binding {
                    name: rawr_runtime::item::Name {
                        text: hidden.clone(),
                        span: Span::NONE,
                    },
                    qualified: owner.clone(),
                    target: item::Import::Type {
                        definition: definition.clone(),
                        owner: host.type_owner(&owner).cloned(),
                    },
                });
            host_variants_by_name.insert(
                (source, name),
                Box::from([hidden, ImmutableString::from(variant)]),
            );
        }
        let mut host_variants: BTreeMap<_, Box<[ImmutableString]>> = host_variants_by_name;

        let mut associated = AssociatedTypes::default();
        let mut impl_arguments = BTreeMap::<(ImmutableString, type_def::Id), ImplArguments>::new();
        let mut impl_bounds = BTreeMap::<_, Vec<obligation::Impl>>::new();
        let mut reference_impls = BTreeMap::<_, Vec<obligation::Impl>>::new();
        let mut implemented = Implemented {
            associated: &mut associated,
            impl_arguments: &mut impl_arguments,
            impl_bounds: &mut impl_bounds,
            reference_impls: &mut reference_impls,
            impls: &mut impls,
        };
        for shell in program.items().iter() {
            implemented.add(shell);
        }
        for (_, declared) in traits.values() {
            trait_associated(&mut associated, declared);
        }
        let trait_instances = trait_instances(program.items(), &traits, &conversions);

        // An alias of a script type names it in expressions too:
        // `Alias { .. }` and `Alias::new()`.
        for ((source, name), alias) in program.aliases() {
            if let Some(target) = &alias.target
                && let resolved::Type::Path(path) = &**target
                && let resolved::Target::Script { definition, .. } = &path.target
                && path.arguments.is_empty()
                && by_definition.contains_key(definition)
            {
                by_name
                    .entry((*source, name.clone()))
                    .or_insert(*definition);
            }
        }
        // A derive's expansion names what its item's source does (#593).
        let mut aliases = program.aliases().clone();
        for (expansion, item, derive) in program.source().expansions() {
            inherit_block_names(&block_nominals, &mut by_name, item, derive, expansion);
            inherit_block_names(&block_functions, &mut functions, item, derive, expansion);
            inherit_block_names(&block_imports, &mut imports, item, derive, expansion);
            inherit_names(&mut by_name, item, expansion);
            inherit_names(&mut functions, item, expansion);
            inherit_names(&mut imports, item, expansion);
            inherit_names(&mut variants, item, expansion);
            inherit_names(&mut host_variants, item, expansion);
            inherit_names(&mut aliases, item, expansion);
        }
        #[cfg(feature = "rust-import")]
        let mirrored = std::sync::Arc::new(
            program
                .mirrored(&host)
                .map(|(identity, definition)| (identity, definition.id()))
                .collect(),
        );
        // Each type this program's lowering reads names a mirror's marked
        // type, as its native signatures do (#1484).
        #[cfg(feature = "rust-import")]
        super::ty::lower_mirrors(std::sync::Arc::clone(&mirrored));
        #[cfg(feature = "rust-import")]
        let native_projected = native_projected(program.items().iter(), &host);
        // `impl<T: Program> Program for &T` of a crate whose associated
        // types are `T`'s: `<&Ticker as Program>::State` is Ticker's.
        #[cfg(feature = "rust-import")]
        for trait_name in &native_projected {
            let Some(header) = rawr_runtime::host::path::Path::parse(trait_name.as_str())
                .ok()
                .and_then(|path| host.trait_header(&path))
            else {
                continue;
            };
            for mutable in header.reference_forwards().iter() {
                associated
                    .reference_forwards
                    .insert((trait_name.clone(), *mutable));
            }
        }
        let tables = Tables {
            runtime,
            host,
            access: engine.access().clone(),
            features: program.features().clone(),
            editions: program.editions().into(),
            workspace: program.workspace().cloned(),
            imports,
            macro_imports,
            source_functions,
            lexical: program.lexical().clone(),
            trait_imports: trait_imports(program.items()),
            placements: program.placements().clone(),
            block_scopes,
            by_name,
            block_nominals,
            block_functions,
            block_static_sites: super::block_static::sites(program, engine),
            block_imports,
            declared_in,
            variants,
            host_variants,
            by_definition,
            by_identity,
            qualified_functions: program.qualified_functions().clone(),
            qualified_owners: program.qualified_owners().clone(),
            qualified_aliases: program.qualified_aliases().clone(),
            qualified_pattern_owners: program.qualified_pattern_owners().clone(),
            qualified_rust: program.qualified_rust().clone(),
            qualified_traits: program.qualified_traits().clone(),
            #[cfg(feature = "rust-import")]
            source_macros: Shared::new(program.source_macros().clone()),
            trait_names: program.trait_names().clone(),
            entry_crate: program.entry_crate().cloned(),
            #[cfg(feature = "rust-import")]
            mirrors: program.mirrors().keys().cloned().collect(),
            #[cfg(feature = "rust-import")]
            native_root: program.native_root(),
            #[cfg(feature = "rust-import")]
            mirrored,
            crates: program.crates().cloned(),
            aliases,
            namespaces: program
                .scripts()
                .iter()
                .map(|script| (script.source(), script.namespace().clone()))
                .collect(),
            files: program
                .scripts()
                .iter()
                .map(|script| {
                    (
                        script.source(),
                        program.source().identity_at(script.source()).into(),
                    )
                })
                .collect(),
            methods,
            self_typed_methods,
            conversions,
            trait_methods,
            traits,
            glob_names: super::trimmed::glob_names(program),
            impls,
            static_impls: program.items().iter().filter_map(static_impl).collect(),
            impl_arguments,
            impl_bounds,
            reference_impls,
            trait_instances,
            associated: Shared::new(associated),
            #[cfg(feature = "rust-import")]
            native_projected: Shared::new(native_projected),
            std_traits,
            opaque_outputs: Shared::new(opaque_outputs(program.items())),
            index_mut: program
                .methods()
                .iter()
                .filter_map(|definition| index_mut(program, definition))
                .collect(),
            functions,
            #[cfg(feature = "rust-import")]
            provided: functions_by_key
                .iter()
                .filter(|(_, function)| {
                    rawr_runtime::naming::is_provided(&function.definition.name.text)
                })
                .map(|(key, _)| key.clone())
                .collect(),
            functions_by_key,
            sources: program.source().table().clone(),
            entry: program.source().entry(),
            instances: instances.clone(),
            templates: program
                .items()
                .iter()
                .filter_map(|shell| {
                    let item::Kind::Function(function) = &shell.kind else {
                        return None;
                    };
                    let key = shell.key.as_ref()?;
                    if instances.templates.contains_key(key) || instances.types.contains_key(key) {
                        return None;
                    }
                    Some((key.clone(), super::instance::template_parameters(function)?))
                })
                .chain(
                    program
                        .methods()
                        .iter()
                        .chain(program.builtin_methods())
                        .filter_map(|definition| {
                            let key = definition.key();
                            if instances.templates.contains_key(key)
                                || instances.types.contains_key(key)
                            {
                                return None;
                            }
                            Some((
                                key.clone(),
                                super::instance::method_template_parameters(definition)?,
                            ))
                        }),
                )
                .collect(),
            macros: program.macros().clone(),
            laid_out: laid_out(program, engine),
            macro_rules: macro_rules(program, engine),
            #[cfg(feature = "rust-import")]
            read: rawr_resolve::model::Extent::of(program),
            #[cfg(feature = "rust-import")]
            sources_read: program.source().len(),
            #[cfg(feature = "rust-import")]
            revealed: 0,
            #[cfg(feature = "rust-import")]
            revealed_members: Vec::new(),
            script_impls: program
                .items()
                .iter()
                .enumerate()
                .filter_map(|(index, shell)| ScriptTraitImpl::of(program, index, shell))
                .collect(),
        };
        #[cfg(feature = "rust-import")]
        let tables = {
            let mut tables = tables;
            tables.inherit_module_scopes(0);
            tables
        };
        Self {
            context: program.source().entry(),
            tables: Shared::new(tables),
            global_head: None,
            parameter_head: None,
            at: Position::NONE,
            #[cfg(feature = "rust-import")]
            _imported_owner: None,
            #[cfg(feature = "rust-import")]
            collecting: super::exact::Collecting::of(instances.purpose),
            #[cfg(feature = "rust-import")]
            native_associated: Shared::default(),
            #[cfg(feature = "rust-import")]
            found: Shared::default(),
            #[cfg(any(test, feature = "test-fixtures"))]
            _meter: Meter,
        }
    }

    /// The models of `program` with `instances`, the runtime's model of it
    /// for `generation` among them, each type that names a marked type's
    /// mirror naming the marked type (#1484): a compile's one build, which
    /// each of its reveal's rounds extends ([`Self::extend`]).
    #[cfg(feature = "rust-import")]
    pub(super) fn build(
        engine: &Engine,
        program: &Program,
        instances: &Instances,
        host: &Shared<rawr_runtime::host::Registry>,
        generation: rawr_runtime::program::GenerationId,
    ) -> Self {
        let runtime = rawr_resolve::model::mirroring(
            rawr_resolve::model::new(generation, program),
            program,
            host,
        );
        Self::new(program, instances, runtime, Shared::clone(host), engine)
    }

    /// These models brought up to `program` and `instances` as a reveal's
    /// round left them, as [`Self::new`] of them would be, rather than
    /// built again (#2698): what `program` appended since they read it,
    /// the instances a round added (`Program::instantiate`), joins the
    /// tables and the runtime's model, and the instance tables are read
    /// again. A compile builds its models once.
    ///
    /// # Panics
    ///
    /// Panics if a parser still holds these models.
    #[cfg(feature = "rust-import")]
    pub(super) fn extend(&mut self, engine: &Engine, program: &Program, instances: &Instances) {
        self.native_associated = Shared::default();
        self.found = Shared::default();
        // Models read again keep the outputs the compile's reveals named:
        // the program holds them, and a base kept across rounds marks what
        // it digested by their count, so one revealed before the reading
        // is never taken for one revealed since (`interface::Base::extend`).
        let rebuild = |models: &mut Self| {
            let runtime = rawr_resolve::model::mirroring(
                rawr_resolve::model::new(models.runtime.generation(), program),
                program,
                &models.host,
            );
            let revealed = models.tables.revealed;
            let revealed_members = models.tables.revealed_members.clone();
            *models = Self::new(
                program,
                instances,
                runtime,
                Shared::clone(&models.host),
                engine,
            );
            let tables = Shared::get_mut(&mut models.tables)
                .expect("models just built are held by no parser");
            tables.revealed = revealed;
            tables.revealed_members = revealed_members;
        };
        #[cfg(any(test, feature = "test-fixtures"))]
        if REBUILT.get() {
            rebuild(self);
            return;
        }
        let tables = Shared::get_mut(&mut self.tables)
            .expect("no parser holds a compile's models between its rounds");
        // A piece whose sources hold what the tables can't take by key is
        // read with the program again.
        if !tables.takes_types(program) || !tables.takes_sources(program) {
            #[cfg(any(test, feature = "test-fixtures"))]
            READ_AGAIN.set(READ_AGAIN.get() + 1);
            if rawr_resolve::miss::verbose() {
                eprintln!(
                    "rawr: an appended piece holds what the models can't take by key: they \
                     read the program again"
                );
            }
            rebuild(self);
            return;
        }
        tables.add(engine, program, instances);
        tables.add_sources(program);
        tables.instanced(instances);
        #[cfg(feature = "rust-import")]
        if program.source_macros().len() != tables.source_macros.len() {
            tables.source_macros = Shared::new(program.source_macros().clone());
        }
        #[cfg(any(test, feature = "test-fixtures"))]
        if CHECKED.get() {
            let runtime = rawr_resolve::model::mirroring(
                rawr_resolve::model::new(self.runtime.generation(), program),
                program,
                &self.host,
            );
            let fresh = Self::new(
                program,
                instances,
                runtime,
                Shared::clone(&self.host),
                engine,
            );
            let (extended, rebuilt) = (self.tables.outline(), fresh.tables.outline());
            if extended != rebuilt {
                let differs = extended
                    .lines()
                    .zip(rebuilt.lines())
                    .find(|(one, other)| one != other);
                panic!("the extended models differ from rebuilt ones: {differs:?}");
            }
        }
    }

    /// These models with the outputs of `revealed` as `program` names them
    /// now (`Program::reveal_output`), as [`Self::new`] of it would be.
    ///
    /// # Panics
    ///
    /// Panics if a parser still holds these models.
    #[cfg(feature = "rust-import")]
    pub(super) fn reveal(
        &mut self,
        engine: &Engine,
        program: &Program,
        instances: &Instances,
        revealed: &[rawr_resolve::instantiation::Member],
    ) {
        #[cfg(any(test, feature = "test-fixtures"))]
        if REBUILT.get() {
            return self.extend(engine, program, instances);
        }
        let _ = (engine, instances);
        if revealed.is_empty() {
            return;
        }
        self.native_associated = Shared::default();
        self.found = Shared::default();
        let tables = Shared::get_mut(&mut self.tables)
            .expect("no parser holds a compile's models between its rounds");
        tables.reveal(program, revealed);
        tables.revealed += revealed.len();
        tables.revealed_members.extend_from_slice(revealed);
    }

    pub(super) fn get(&self, name: &str) -> Option<&Nominal> {
        if self.hidden(name) {
            return None;
        }
        let id = self.in_block(&self.block_nominals, name).or_else(|| {
            self.by_name
                .get(&(self.context, name.into()))
                .filter(|_| self.in_scope(name, self.at))
        })?;
        self.by_definition.get(id)
    }

    /// Whether the instance's type parameter `name` hides the items and
    /// imports of its name (`parameter_head`).
    fn hidden(&self, name: &str) -> bool {
        self.parameter_head
            .as_ref()
            .is_some_and(|head| head.as_str() == name)
    }

    /// What the innermost block around the lowering's place binds `name`
    /// to in `blocks`, when one does: rustc names a block's item
    /// throughout its block, and in the items nested there.
    fn in_block<'t, T>(&self, blocks: &'t Blocks<T>, name: &str) -> Option<&'t T> {
        if self.at.is_none() || blocks.is_empty() {
            return None;
        }
        blocks
            .get(&(self.context, name.into()))?
            .iter()
            .filter(|(block, _)| self.reaches(*block, self.at))
            .max_by_key(|(block, _)| block.start())
            .map(|(_, bound)| bound)
    }

    /// Whether `name` is in scope at `at` in this source as far as `use`s
    /// say: everywhere, unless only blocks' `use`s bind it, and then inside
    /// those blocks.
    pub(super) fn in_scope(&self, name: &str, at: Position) -> bool {
        at.is_none()
            || self
                .block_scopes
                .get(&(self.context, name.into()))
                .is_none_or(|blocks| blocks.iter().any(|block| self.reaches(*block, at)))
    }

    /// The enum an imported variant's name at `at` stands for in this
    /// source.
    pub(super) fn imported_variant(&self, name: &str, at: Position) -> Option<&[ImmutableString]> {
        self.variants
            .get(&(self.context, name.into()))
            .filter(|_| self.in_scope(name, at))
            .map(AsRef::as_ref)
    }

    pub(super) fn imports_variants(&self) -> bool {
        [&self.variants, &self.host_variants]
            .into_iter()
            .any(|variants| {
                variants
                    .range((self.context, ImmutableString::new())..)
                    .next()
                    .is_some_and(|((source, _), _)| *source == self.context)
            })
    }

    /// The whole path of the crate enum variant a name at `at` stands for
    /// in this source (`use iced::Center;`).
    pub(super) fn imported_host_variant(
        &self,
        name: &str,
        at: Position,
    ) -> Option<&[ImmutableString]> {
        self.host_variants
            .get(&(self.context, name.into()))
            .filter(|_| self.in_scope(name, at))
            .map(AsRef::as_ref)
    }

    pub(super) fn alias(&self, name: &str) -> Option<&resolved::Alias> {
        self.aliases.get(&(self.context, name.into()))
    }

    /// The type alias the path at `span` names through a module.
    pub(super) fn qualified_alias(&self, span: Span) -> Option<&resolved::Alias> {
        self.qualified_aliases.get(&(self.context, span))
    }

    pub(super) fn qualified_owner(&self, span: Span) -> Option<&Nominal> {
        let identity = self.qualified_owners.get(&(self.context, span))?;
        self.identified(identity)
    }

    /// The app-crate spelling of a qualified path into a `.rs` module.
    pub(super) fn qualified_rust(&self, span: Span) -> Option<&[ImmutableString]> {
        self.qualified_rust
            .get(&(self.context, span))
            .map(AsRef::as_ref)
    }

    /// The type a pattern's path names through a module: as a match arm's
    /// pattern resolves, or as any path among the body's tokens does at
    /// that place, which covers a pattern a macro call's expansion lays
    /// out after the body.
    pub(super) fn qualified_pattern_owner(&self, span: Span) -> Option<&Nominal> {
        let key = (self.context, span);
        let identity = self
            .qualified_pattern_owners
            .get(&key)
            .or_else(|| self.qualified_owners.get(&key))?;
        self.identified(identity)
    }

    /// Whether the source being lowered declares the script type `id`.
    pub(super) fn declared_here(&self, id: type_def::Id) -> bool {
        self.declared_in.get(&id) == Some(&self.context)
    }

    pub(super) fn definition(&self, id: type_def::Id) -> &Nominal {
        &self.by_definition[&id]
    }
}

impl Tables {
    /// Each name a source gives a function, with the function.
    pub(super) fn named_functions(
        &self,
    ) -> impl Iterator<
        Item = (
            &(rawr_runtime::program::source::Id, ImmutableString),
            &ScriptFunction,
        ),
    > {
        self.functions
            .iter()
            .filter_map(|(name, key)| Some((name, self.functions_by_key.get(key)?)))
    }

    /// The script type whose identity is `identity`.
    pub(super) fn identified(&self, identity: &type_def::Identity) -> Option<&Nominal> {
        self.by_definition.get(self.by_identity.get(identity)?)
    }
}

impl Models {
    /// What the runner holds the script type `id`'s values as where a
    /// crate's generic takes one: the mirror rawr's copy of a native root's
    /// crate declares for a marked type native code sees, whose values
    /// native code names (#1249), and else its proxy (D594).
    #[cfg(feature = "rust-import")]
    pub(super) fn holder(
        &self,
        id: type_def::Id,
    ) -> rawr_import_vocabulary::classify::representability::convert::Holder {
        use rawr_import_vocabulary::classify::representability::convert::Holder;
        let key = self.definition(id).definition().key();
        let path = std::iter::once(ImmutableString::from(key.package()))
            .chain(key.modules().iter().cloned())
            .chain([ImmutableString::from(key.name())])
            .collect::<Box<[_]>>();
        if self.mirrors.contains(&path) {
            return Holder::Mirror;
        }
        Holder::Proxy
    }

    /// The marked type `definition` mirrors in rawr's copy of a native
    /// root's crate, which marked code holds as itself.
    #[cfg(feature = "rust-import")]
    pub(super) fn mirrored(
        &self,
        definition: &rawr_runtime::host::type_def::Definition,
    ) -> Option<type_def::Id> {
        self.mirrored
            .get(definition.identity().imported()?)
            .copied()
    }

    /// The path the runner names the script type `id`'s proxy by, its
    /// crate's name first, as the script names it (`counter::State`,
    /// `counter::app::State`) (D594). A universe runner names it by its
    /// index in the program's definition order (`counter::__RawrScript1`,
    /// `model::crossing_name`), so it serves every program whose native
    /// calls are the same.
    #[cfg(feature = "rust-import")]
    pub(super) fn script_path(&self, id: type_def::Id) -> Box<str> {
        let key = self.definition(id).definition().key();
        let below = key
            .modules()
            .iter()
            .map(ImmutableString::as_str)
            .chain([key.name()])
            .collect::<Vec<_>>()
            .join("::");
        format!(
            "{}::{}",
            key.package().replace('-', "_"),
            self.runtime.crossing_path(&below)
        )
        .into_boxed_str()
    }

    /// The inherent function `name` of `owner`, or else the one trait
    /// function of that name its trait impls provide, as Rust looks them up.
    /// An inherent function this source can't see is passed over, as
    /// rustc's probe passes over a private candidate.
    pub(super) fn method(&self, owner: type_def::Id, name: &str) -> Option<&method::Definition> {
        if let Some(inherent) = self
            .methods
            .get(&(owner, name.into()))
            .filter(|method| self.sees(method))
        {
            return Some(inherent);
        }
        match self.trait_functions(owner, name)? {
            [single] => Some(single),
            _ => None,
        }
    }

    /// The functions `name` of `owner`'s trait impls, and the trait
    /// defaults each receives, in the order of their ids: a read of the
    /// kept result being made (`kept::Read::TraitFunctions`), as an
    /// operator, a loop or native code calls one without writing its name.
    pub(super) fn trait_functions(
        &self,
        owner: type_def::Id,
        name: &str,
    ) -> Option<&[method::Definition]> {
        #[cfg(feature = "rust-import")]
        super::kept::Asking::trait_functions(
            || super::kept::TraitFunctions::Of {
                owner,
                name: name.into(),
            },
            |asked| self.trait_functions_found(asked),
        );
        self.trait_methods
            .get(&(owner, name.into()))
            .map(Vec::as_slice)
    }

    /// Each type's trait impls' functions `name`, by the type: a read of
    /// the kept result being made, as `trait_functions` is.
    pub(super) fn trait_functions_named<'m>(
        &'m self,
        name: &'m str,
    ) -> impl Iterator<Item = (type_def::Id, &'m [method::Definition])> + 'm {
        #[cfg(feature = "rust-import")]
        super::kept::Asking::trait_functions(
            || super::kept::TraitFunctions::Named { name: name.into() },
            |asked| self.trait_functions_found(asked),
        );
        self.named_trait_functions(name)
    }

    /// The trait impl's function keyed `key`: a read of the kept result
    /// being made, as `trait_functions` is.
    pub(super) fn trait_function_keyed(
        &self,
        key: &rawr_runtime::item::Key,
    ) -> Option<&method::Definition> {
        #[cfg(feature = "rust-import")]
        super::kept::Asking::trait_functions(
            || super::kept::TraitFunctions::Keyed { key: key.clone() },
            |asked| self.trait_functions_found(asked),
        );
        self.keyed_trait_function(key)
    }

    /// Each function of `owner`'s trait impls, by its name: the set of
    /// them, which a dispatcher of a trait object or a lookup by the type
    /// alone reads, a read of the kept result being made, as
    /// `trait_functions` is.
    pub(super) fn trait_functions_of(
        &self,
        owner: type_def::Id,
    ) -> impl Iterator<Item = (&ImmutableString, &[method::Definition])> {
        #[cfg(feature = "rust-import")]
        super::kept::Asking::trait_functions(
            || super::kept::TraitFunctions::Owned { owner },
            |asked| self.trait_functions_found(asked),
        );
        self.owned_trait_functions(owner)
    }

    fn owned_trait_functions(
        &self,
        owner: type_def::Id,
    ) -> impl Iterator<Item = (&ImmutableString, &[method::Definition])> {
        let from = (owner, ImmutableString::new());
        self.trait_methods
            .range(from..)
            .take_while(move |((of, _), _)| *of == owner)
            .map(|((_, name), definitions)| (name, definitions.as_slice()))
    }

    fn named_trait_functions<'m>(
        &'m self,
        name: &'m str,
    ) -> impl Iterator<Item = (type_def::Id, &'m [method::Definition])> + 'm {
        self.trait_methods
            .iter()
            .filter(move |((_, named), _)| named.as_str() == name)
            .map(|((owner, _), definitions)| (*owner, definitions.as_slice()))
    }

    fn keyed_trait_function(&self, key: &rawr_runtime::item::Key) -> Option<&method::Definition> {
        self.trait_methods
            .values()
            .flatten()
            .find(|definition| definition.key() == key)
    }

    /// The digest of the trait impls' functions `asked` names as they are
    /// now, what a kept result that looked them up read; `None` when there
    /// are none. An instance is none of them: a kept result reads the
    /// instances it looked up apart (`Instances::looked`, D1166.3). Each is
    /// written by its owner, its key, its trait and its signature, whose
    /// places are its item's (Phase 12), never its body. Each lookup is
    /// digested once over the same tables, whichever thread asks it.
    #[cfg(feature = "rust-import")]
    pub(super) fn trait_functions_found(
        &self,
        asked: &super::kept::TraitFunctions,
    ) -> Option<[u8; 32]> {
        // Each write inserts one whole entry, so a panic elsewhere leaves
        // the table whole.
        let found = || {
            self.found
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        let known = found().get(asked).copied();
        if let Some(known) = known {
            return known;
        }
        let digest = self.trait_functions_digest(asked);
        found().insert(asked.clone(), digest);
        digest
    }

    #[cfg(feature = "rust-import")]
    fn trait_functions_digest(&self, asked: &super::kept::TraitFunctions) -> Option<[u8; 32]> {
        use super::kept::TraitFunctions;
        use sha2::Digest as _;
        let found: Vec<(type_def::Id, &method::Definition)> = match asked {
            TraitFunctions::Of { owner, name } => self
                .trait_methods
                .get(&(*owner, name.clone()))
                .into_iter()
                .flatten()
                .map(|definition| (*owner, definition))
                .collect(),
            TraitFunctions::Owned { owner } => self
                .owned_trait_functions(*owner)
                .flat_map(|(_, definitions)| {
                    definitions
                        .iter()
                        .map(move |definition| (*owner, definition))
                })
                .collect(),
            TraitFunctions::Named { name } => self
                .named_trait_functions(name)
                .flat_map(|(owner, definitions)| {
                    definitions
                        .iter()
                        .map(move |definition| (owner, definition))
                })
                .collect(),
            TraitFunctions::Keyed { key } => self
                .keyed_trait_function(key)
                .map(|definition| (definition.owner(), definition))
                .into_iter()
                .collect(),
        };
        let mut digest = sha2::Sha256::new();
        let mut any = false;
        for (owner, definition) in found {
            if self.instances.types.contains_key(definition.key()) {
                continue;
            }
            any = true;
            let written = rawr_runtime::item::unnumbered(|| {
                rawr_runtime::host::facade::Fingerprint::rooted(|| {
                    format!(
                        "{owner:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|",
                        definition.key(),
                        definition.trait_name(),
                        definition.trait_default(),
                        definition.trait_arguments(),
                        definition.receiver(),
                        definition.generics(),
                        definition.parameters(),
                        definition.output(),
                    )
                })
            });
            digest.update((written.len() as u64).to_le_bytes());
            digest.update(written.as_bytes());
        }
        any.then(|| digest.finalize().into())
    }

    /// The program's `From<S> for target` impls, which `s.into()` into
    /// `target` runs. A builtin owner's are into each of its Self types:
    /// `From<Roar> for f32` is not into `f64`.
    pub(super) fn conversions_into<'a>(
        &'a self,
        target: &'a Ty,
    ) -> impl Iterator<Item = &'a method::Definition> {
        super::op::owner_id(target)
            .and_then(|id| self.conversions.get(&id))
            .into_iter()
            .flatten()
            .filter(|conversion| {
                conversion
                    .builtin_owner()
                    .is_none_or(|owner| Ty::from_resolved(owner) == *target)
            })
    }

    /// The inherent function `name` of `owner` that is private to a module
    /// this source is outside of: rustc's E0624 where nothing else of that
    /// name is found.
    pub(super) fn private_method(
        &self,
        owner: type_def::Id,
        name: &str,
    ) -> Option<&method::Definition> {
        self.methods
            .get(&(owner, name.into()))
            .filter(|method| !self.sees(method))
    }

    /// Whether this source sees `method`: a trait impl's (which is as
    /// visible as its trait), or one whose `pub` marker, or its lack of
    /// one, opens it to this source's module, from the module of its impl.
    pub(super) fn sees(&self, method: &method::Definition) -> bool {
        method.trait_name().is_some()
            || method.source() == self.context
            || self.crate_sees(method.source())
            || match (
                self.namespaces.get(&self.context),
                self.namespaces.get(&method.source()),
            ) {
                (Some(here), Some(module)) => module.opens_to(method.visibility(), here),
                _ => method.visibility().is_some(),
            }
    }

    /// Whether this source sees `field` of the crate struct `owner`: one
    /// whose `pub` marker, or its lack of one, opens it to this source's
    /// module, from the struct's module.
    pub(super) fn sees_field(&self, owner: &type_def::Key, field: &item::Field) -> bool {
        let Some(here) = self.namespaces.get(&self.context) else {
            return true;
        };
        rawr_resolve::Namespace::type_opens_to(owner, field.visibility.as_ref(), here)
    }

    /// Whether the source being lowered is a crate's own code run from
    /// source, a program module of a crate module (`naming::name`), which
    /// rustc compiled as its crate's: privacy held there, so it may name a
    /// field the crate keeps from other crates (D1193.1).
    #[cfg(feature = "rust-import")]
    pub(super) fn crate_source(&self) -> bool {
        self.namespaces.get(&self.context).is_some_and(|namespace| {
            namespace
                .modules()
                .first()
                .is_some_and(|module| rawr_runtime::naming::is_name(module))
        })
    }

    /// Whether the source being lowered is a crate's own code run from
    /// source and `source` is its crate's too: rustc held the crate's
    /// privacy when it compiled it, so one sees the other's private items,
    /// as iced_widget's `scrollable::internals` calls `Axis::coordinate`
    /// of the module around it, whatever program modules hold the two
    /// (D1197.2).
    fn crate_sees(&self, source: rawr_runtime::program::source::Id) -> bool {
        #[cfg(feature = "rust-import")]
        {
            fn crate_of(namespace: &rawr_resolve::Namespace) -> Option<&str> {
                namespace
                    .modules()
                    .first()
                    .filter(|module| rawr_runtime::naming::is_name(module))
                    .and_then(|module| rawr_runtime::naming::crate_of(module))
            }
            match (
                self.namespaces.get(&self.context).and_then(crate_of),
                self.namespaces.get(&source).and_then(crate_of),
            ) {
                (Some(here), Some(there)) => here == there,
                _ => false,
            }
        }
        #[cfg(not(feature = "rust-import"))]
        {
            let _ = source;
            false
        }
    }

    /// The definition of the `macro_rules!` macro at `path`: a facade's,
    /// else one a piece's bodies call that its crate's source declares
    /// (`Program::source_macro`).
    #[cfg(feature = "rust-import")]
    pub(super) fn macro_rules(&self, path: &str) -> Option<rawr_runtime::host::item::Definition> {
        let held = self.host.overloads(path).and_then(|items| {
            if items
                .iter()
                .any(|item| item.kind() == rawr_runtime::host::item::Kind::IntrinsicMacro)
            {
                return None;
            }
            items
                .iter()
                .find(|item| item.macro_rules_source().is_some())
                .cloned()
        });
        held.or_else(|| self.source_macros.get(path).cloned())
    }

    /// Whether the crate type `key` is declared in the file of the source
    /// being lowered, so its spans are places the lowering's diagnostics
    /// may show.
    pub(super) fn type_in_this_file(&self, key: &type_def::Key) -> bool {
        let module = rawr_resolve::Namespace::of(key);
        self.namespaces
            .iter()
            .any(|(source, namespace)| *namespace == module && self.in_this_file(*source))
    }

    /// Whether `source` is written in the file of the source being lowered,
    /// so its spans are places the lowering's diagnostics may show.
    pub(super) fn in_this_file(&self, source: rawr_runtime::program::source::Id) -> bool {
        source == self.context
            || self
                .files
                .get(&source)
                .is_some_and(|file| self.files.get(&self.context) == Some(file))
    }

    /// The name of the program's type `model` where it is declared, when
    /// that is in the file being lowered.
    pub(super) fn name_declared_here(&self, model: &Nominal) -> Option<Span> {
        let (key, name) = match model {
            Nominal::Struct { item, .. } => (&item.key, item.name.span),
            Nominal::Enum { item, .. } => (&item.key, item.name.span),
        };
        self.type_in_this_file(key).then_some(name)
    }

    /// Where rustc puts a `use` it suggests in the module being lowered.
    pub(super) fn use_placement(&self) -> Option<Position> {
        self.placements.get(&self.context).copied()
    }

    /// Whether `owner` implements the crate trait `trait_name`.
    pub(super) fn implements(&self, trait_name: &str, owner: type_def::Id) -> bool {
        self.impls.contains(&(trait_name.into(), owner))
    }

    /// Whether rawr's runtime runs the std trait `name`'s methods for its
    /// own values in this program, which the program implements by hand or
    /// bounds by: a kept result made now reads it (`kept::Read::StdTrait`),
    /// as no key does (#2698).
    pub(super) fn runs(&self, name: &str) -> bool {
        let runs = self.std_traits.contains(name);
        #[cfg(feature = "rust-import")]
        super::kept::Asking::std_trait(name, runs);
        runs
    }

    /// The hand-written function `name` of the std trait `trait_name` for
    /// `owner`: `impl fmt::Display for Owner`'s `fmt`, for example.
    pub(super) fn std_impl(
        &self,
        owner: type_def::Id,
        trait_name: &str,
        name: &str,
    ) -> Option<&method::Definition> {
        self.std_impls(owner, trait_name, name).next()
    }

    /// Each hand-written function `name` of the std trait `trait_name` for
    /// `owner` at its Self type: a comparison trait's impl at another
    /// `Rhs` (`impl PartialEq<Feet> for Meters`) is `cross_impls`'.
    fn std_impls<'m, 't>(
        &'m self,
        owner: type_def::Id,
        trait_name: &'t str,
        name: &str,
    ) -> impl Iterator<Item = &'m method::Definition> + use<'m, 't> {
        let comparison = rawr_runtime::capability::Kind::from_derive(trait_name).is_some();
        self.runs(trait_name)
            .then(|| self.trait_functions(owner, name))
            .flatten()
            .into_iter()
            .flatten()
            .filter(move |definition| {
                definition
                    .trait_name()
                    .is_some_and(|implemented| implemented == trait_name)
                    && !(comparison && super::op::crosses_self(definition))
            })
    }

    /// Each hand-written function `name` of the comparison trait
    /// `trait_name` for `owner` at another type than `owner`'s:
    /// `impl PartialEq<Feet> for Meters`'s `eq`.
    pub(super) fn cross_impls<'m, 't>(
        &'m self,
        owner: type_def::Id,
        trait_name: &'t str,
        name: &str,
    ) -> impl Iterator<Item = &'m method::Definition> + use<'m, 't> {
        self.trait_functions(owner, name)
            .into_iter()
            .flatten()
            .filter(move |definition| {
                definition
                    .trait_name()
                    .is_some_and(|implemented| implemented == trait_name)
                    && super::op::crosses_self(definition)
            })
    }

    /// Whether two impls of the std trait `trait_name` for instances of
    /// `owner` each give `name` (`impl Ord for Foo<i32>` beside `impl Ord
    /// for Foo<i64>`): a value reached by its runtime type, which holds no
    /// type arguments, can't tell which is its impl.
    pub(super) fn self_typed_impls(
        &self,
        owner: type_def::Id,
        trait_name: &str,
        name: &str,
    ) -> bool {
        self.std_impls(owner, trait_name, name).count() > 1
    }

    /// `std_impl` of the impl for `owner`'s instance at `arguments`, of
    /// impls for its instances (`impl Display for Foo<i32>` beside `impl
    /// Display for Foo<i64>`): the one whose header's arguments `arguments`
    /// fit (`instance_fits`), else the first.
    pub(super) fn std_impl_at(
        &self,
        owner: type_def::Id,
        arguments: &[Ty],
        trait_name: &str,
        name: &str,
    ) -> Option<&method::Definition> {
        let first = self.std_impl(owner, trait_name, name)?;
        Some(
            self.std_impls(owner, trait_name, name)
                .find(|definition| {
                    super::generics::instance_fits(definition.owner_arguments(), arguments)
                })
                .unwrap_or(first),
        )
    }

    /// Whether the model builds `ty`'s `Default` once, when the program is
    /// compiled. A type with its own `impl Default` and an imported Rust
    /// type run code for it, and so does a struct deriving `Default` with
    /// such a field (`application::default_runs_code` reads the same). So
    /// does one with a field of a generic struct's instance, as `size:
    /// Size<f32>`: the struct's fields name its parameters, whose defaults
    /// are its arguments'.
    pub(super) fn default_folds(&self, ty: &Ty, visiting: &mut Vec<type_def::Id>) -> bool {
        match ty {
            Ty::Param(..) => false,
            Ty::Boxed(inner) | Ty::Reverse(inner) => self.default_folds(inner, visiting),
            // A cell is made where its default is used, so copies share
            // no cell, and so is a pointer, so each is an allocation.
            Ty::Cell(..) | Ty::Counted(..) | Ty::Weak(..) => false,
            Ty::Array {
                element,
                kind: sequence::Kind::Array(_),
            } => self.default_folds(element, visiting),
            Ty::Tuple(members) => members
                .iter()
                .all(|member| self.default_folds(member, visiting)),
            Ty::Host { proof, .. } => proof.definition.native_identity().is_some(),
            Ty::Script(id, _) => {
                if visiting.contains(id) {
                    return true;
                }
                if self.std_impl(*id, "Default", "default").is_some() {
                    return false;
                }
                let Nominal::Struct { item, .. } = self.definition(*id) else {
                    return true;
                };
                visiting.push(*id);
                let folds = item
                    .fields
                    .iter()
                    .all(|field| self.default_folds(&Ty::from_resolved(&field.ty), visiting));
                visiting.pop();
                folds
            }
            _ => true,
        }
    }

    /// Whether a value of `ty` holds a `Cell` or `RefCell` of its own, not
    /// behind an `Rc` or `Arc`. Its runtime copy would share the cell,
    /// while Rust's `clone` makes a new one.
    pub(super) fn holds_cell(&self, ty: &Ty, visiting: &mut Vec<type_def::Id>) -> bool {
        match ty {
            Ty::Cell(..) => true,
            Ty::Boxed(inner)
            | Ty::Reverse(inner)
            | Ty::Cow(inner)
            | Ty::Option(inner)
            | Ty::Array { element: inner, .. } => self.holds_cell(inner, visiting),
            Ty::Result(ok, err) => self.holds_cell(ok, visiting) || self.holds_cell(err, visiting),
            Ty::Tuple(members) | Ty::Keyed(_, members) => members
                .iter()
                .any(|member| self.holds_cell(member, visiting)),
            Ty::Script(id, arguments) => {
                if visiting.contains(id) || self.std_impl(*id, "Clone", "clone").is_some() {
                    return false;
                }
                if arguments
                    .iter()
                    .any(|argument| self.holds_cell(argument, visiting))
                {
                    return true;
                }
                visiting.push(*id);
                let holds = match self.definition(*id) {
                    Nominal::Struct { item, .. } => item
                        .fields
                        .iter()
                        .any(|field| self.holds_cell(&Ty::from_resolved(&field.ty), visiting)),
                    Nominal::Enum { item, .. } => item.variants.iter().any(|variant| {
                        variant
                            .payload
                            .iter()
                            .any(|ty| self.holds_cell(&Ty::from_resolved(ty), visiting))
                    }),
                };
                visiting.pop();
                holds
            }
            _ => false,
        }
    }

    pub(super) fn function(&self, name: &str) -> Option<&ScriptFunction> {
        let key = self.in_block(&self.block_functions, name).or_else(|| {
            self.functions
                .get(&(self.context, name.into()))
                .filter(|_| self.in_scope(name, self.at))
        })?;
        self.functions_by_key.get(key)
    }

    /// The site of the written block static whose name starts at `name`:
    /// its key after its file's identity.
    pub(super) fn block_static_site(&self, name: Position) -> Option<&ImmutableString> {
        self.block_static_sites.get(&(self.context, name))
    }

    /// The program's function whose key is `key`.
    #[cfg(feature = "rust-import")]
    pub(super) fn function_by_key(&self, key: &rawr_runtime::item::Key) -> Option<&ScriptFunction> {
        self.functions_by_key.get(key)
    }

    pub(super) fn qualified_function(&self, span: Span) -> Option<&ScriptFunction> {
        let key = self.qualified_functions.get(&(self.context, span))?;
        self.functions_by_key.get(key)
    }

    /// The path the crate trait this source names `name` at `at` is known
    /// by, when another trait has that name too, as `panel::Shape` of
    /// `Shape` in `mod panel`: the innermost block's around `at` that
    /// declares one, as `first::Shape` in `fn first`'s body, else the
    /// module's.
    pub(super) fn trait_name(&self, name: &str, at: Position) -> Option<&ImmutableString> {
        let known = self.trait_names.get(&(self.context, name.into()))?;
        known
            .iter()
            .filter(|(block, _)| block.is_none_or(|block| rawr_runtime::parse::contains(block, at)))
            .max_by_key(|(block, _)| block.map(|block| block.start()))
            .map(|(_, path)| path)
    }

    /// Whether `trait_name` is a native crate's trait, by its full path
    /// (`resolved::is_native_trait`), and none the program knows by a path:
    /// `home::Shape`, `first::Shape` and `std::io::Write` are the
    /// program's and std's (#758).
    pub(super) fn native_trait(&self, trait_name: &str) -> bool {
        resolved::is_native_trait(trait_name) && !self.traits.contains_key(trait_name)
    }

    /// The crate trait the path at `span` names through a module, as
    /// `home::Shape` of `home::Shape::size(&x)`, by the name it is known by.
    pub(super) fn qualified_trait(&self, span: Span) -> Option<&ImmutableString> {
        self.qualified_traits.get(&(self.context, span))
    }

    /// Each crate function this source imports that the crates' index
    /// named and no facade holds (`Import::CrateSource`), in source order.
    pub(super) fn crate_source_imports(&self) -> Vec<&rawr_resolve::item::Binding> {
        let mut imports = self
            .imports
            .range((self.context, ImmutableString::new())..)
            .take_while(|((source, _), _)| *source == self.context)
            .map(|(_, binding)| binding)
            .filter(|binding| binding.target == item::Import::CrateSource)
            .chain(
                self.source_functions
                    .range((self.context, ImmutableString::new())..)
                    .take_while(|((source, _), _)| *source == self.context)
                    .map(|(_, binding)| binding),
            )
            .collect::<Vec<_>>();
        imports.sort_by_key(|binding| binding.name.span.start());
        imports
    }

    pub(super) fn import(&self, name: &str) -> Option<&rawr_resolve::item::Binding> {
        if self
            .global_head
            .as_ref()
            .is_some_and(|head| head.as_str() == name)
            || self.hidden(name)
        {
            return None;
        }
        self.in_block(&self.block_imports, name).or_else(|| {
            self.imports
                .get(&(self.context, name.into()))
                .filter(|_| self.in_scope(name, self.at))
        })
    }

    /// Whether this source's imports put the trait `trait_name` in scope: a
    /// crate trait, known by its path (`is_native_trait`), by an import of
    /// its last segment that binds that path, so `use crate::ViewFn;`
    /// leaves `widgets::ViewFn` out; another by its name.
    pub(super) fn trait_imported(&self, trait_name: &str) -> bool {
        if !resolved::is_native_trait(trait_name) {
            return self.import(trait_name).is_some();
        }
        let last = trait_name.rsplit("::").next().unwrap_or(trait_name);
        self.import(last).is_some_and(|binding| {
            binding.qualified.as_str() == trait_name
                || self.host.canonical_str(&binding.qualified)
                    == self.host.canonical_str(trait_name)
        })
    }

    /// The identity of the crate trait at `path`, as its header gives it.
    #[cfg(feature = "rust-import")]
    pub(super) fn trait_identity(&self, path: &str) -> Option<[u8; 32]> {
        let path = rawr_runtime::host::path::Path::parse(path).ok()?;
        Some(self.host.trait_header(&path)?.identity())
    }

    /// The binding a `name!` call reads: the module's import of `name` in
    /// the macro namespace beside an item of that name, else its import.
    pub(super) fn macro_import(&self, name: &str) -> Option<&rawr_resolve::item::Binding> {
        self.macro_imports
            .get(&(self.context, name.into()))
            .or_else(|| self.import(name))
    }

    /// The binding a call by `name` reads: the crate's generic function
    /// the module's import binds beside a module of its name
    /// (`source_functions`), else its import.
    pub(super) fn called_import(&self, name: &str) -> Option<&rawr_resolve::item::Binding> {
        let import = self.import(name)?;
        Some(
            self.source_functions
                .get(&(self.context, name.into()))
                .filter(|_| import.target == item::Import::Module)
                .unwrap_or(import),
        )
    }

    /// Whether the crate trait `name` is in scope at the lowering's place
    /// in this source, as rustc asks before it calls one of the trait's
    /// methods: declared in this module, or in a block around the place,
    /// or brought in by a `use` of the module or of such a block.
    pub(super) fn crate_trait_in_scope(&self, name: &str) -> bool {
        let here = self.namespaces.get(&self.context);
        let reached = |block: &Option<Span>| block.is_none_or(|block| self.reaches(block, self.at));
        let declared = self.traits.get(name).is_some_and(|(source, declared)| {
            self.namespaces.get(source) == here && reached(&declared.header.scope)
        });
        declared
            || self
                .trait_imports
                .get(&self.context)
                .is_some_and(|imports| {
                    imports
                        .iter()
                        .any(|(block, imported)| imported == name && reached(block))
                })
    }

    /// The path rustc suggests importing the crate trait `name` by, from
    /// this source's module: `crate::shapes::Area` within this package,
    /// else through the trait's package.
    pub(super) fn trait_import_path(&self, name: &str) -> Option<String> {
        let (source, declared) = self.traits.get(name)?;
        let module = self.namespaces.get(source)?;
        let here = self.namespaces.get(&self.context)?;
        let root = if module.package() == here.package() {
            "crate"
        } else {
            module.package().as_str()
        };
        // A trait two modules declare is known by its path; its own name
        // is the path's last segment.
        let own = declared.name.text.rsplit("::").next()?;
        Some(
            std::iter::once(root)
                .chain(module.modules().iter().map(ImmutableString::as_str))
                .chain(std::iter::once(own))
                .collect::<Vec<_>>()
                .join("::"),
        )
    }

    /// Every import in scope at the lowering's place in this source: the
    /// module's `use`s and those of each block around it, as rustc puts a
    /// trait a function's `use itertools::Itertools;` names in scope for
    /// that function's method calls.
    #[cfg(feature = "rust-import")]
    pub(super) fn imports_in_scope(&self) -> impl Iterator<Item = &rawr_resolve::item::Binding> {
        let context = self.context;
        let module = self
            .imports
            .range((context, ImmutableString::new())..)
            .take_while(move |((source, _), _)| *source == context)
            .filter(|((_, name), _)| self.in_scope(name, self.at))
            .map(|(_, binding)| binding);
        let blocks = self
            .block_imports
            .range((context, ImmutableString::new())..)
            .take_while(move |((source, _), _)| *source == context)
            .flat_map(|(_, bound)| bound)
            .filter(|(block, _)| self.reaches(*block, self.at))
            .map(|(_, binding)| binding);
        module.chain(blocks)
    }

    /// The tokens of the expansion laid out of the call written at `at`.
    pub(super) fn laid_out(&self, at: Position) -> Option<&[(Token, Position)]> {
        self.tables
            .laid_out
            .get(&(self.context, at))
            .map(AsRef::as_ref)
    }

    /// Whether `block` holds `at`, or the call of an expansion `at` is in
    /// (`Table::sites`).
    pub(super) fn reaches(&self, block: Span, at: Position) -> bool {
        !at.is_none()
            && self
                .macros
                .sites(self.context, at)
                .any(|at| rawr_runtime::parse::contains(block, at))
    }

    /// The edition the source being lowered is written in.
    pub(super) fn edition(&self) -> rawr_runtime::edition::Edition {
        self.tables
            .editions
            .get(self.context.index())
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn for_source(&self, source: rawr_runtime::program::source::Id) -> Self {
        let mut models = self.clone();
        models.context = source;
        models
    }

    pub(super) fn host_items(&self, path: &str) -> Option<&[rawr_runtime::host::item::Definition]> {
        self.host.overloads(path)
    }

    pub(super) fn item_owner(&self, path: &str) -> Option<&rawr_runtime::host::facade::Dependency> {
        self.host.item_owner(path)
    }

    /// What names the support of `definition`'s ops: its schema and each
    /// one its fields reach, by their types' identities. A type the
    /// program adds elsewhere leaves it, and so the ops' names, as they
    /// were, which an old generation's frames call by name.
    pub(super) fn support_of(&self, definition: &type_def::Definition) -> u64 {
        let own = type_def::Identity::Script(definition.key().clone());
        let mut reached = BTreeMap::from([(own, Some(definition.schema()))]);
        let mut pending = vec![definition.schema()];
        while let Some(schema) = pending.pop() {
            for identity in schema.identities() {
                if reached.contains_key(identity) {
                    continue;
                }
                let schema = self
                    .identified(identity)
                    .map(|model| model.definition().schema());
                reached.insert(identity.clone(), schema);
                pending.extend(schema);
            }
        }
        let proof = reached.into_iter().collect::<Vec<_>>();
        rawr_runtime::program::schema::symbol_id(&proof)
    }
}

impl Nominal {
    pub(super) fn definition(&self) -> &type_def::Definition {
        match self {
            Self::Struct { definition, .. } | Self::Enum { definition, .. } => definition,
        }
    }

    pub(super) fn name(&self) -> &str {
        self.definition().name()
    }

    pub(super) fn identity(&self) -> type_def::Identity {
        type_def::Identity::Script(self.definition().key().clone())
    }

    pub(super) fn ty(&self) -> Ty {
        Ty::Script(self.definition().id(), Box::default())
    }

    /// The type's name where it is declared.
    pub(super) fn name_span(&self) -> Span {
        match self {
            Self::Struct { item, .. } => item.name.span,
            Self::Enum { item, .. } => item.name.span,
        }
    }

    /// The type's lifetime parameters, `'a` of `<'a, T>`.
    pub(super) fn lifetimes(&self) -> &[ImmutableString] {
        match self {
            Self::Struct { item, .. } => &item.regions.params,
            Self::Enum { item, .. } => &item.regions.params,
        }
    }

    /// The type's header: its attributes, its derives among them.
    pub(super) fn header(&self) -> &rawr_runtime::item::Header {
        match self {
            Self::Struct { item, .. } => &item.header,
            Self::Enum { item, .. } => &item.header,
        }
    }

    /// The parameters lifted for the type's `where` bounds on other types
    /// (`Vec<T>: Debug`), which building a value checks.
    pub(super) fn where_bounds(&self) -> &[item::Generic] {
        match self {
            Self::Struct { item, .. } => &item.where_bounds,
            Self::Enum { item, .. } => &item.where_bounds,
        }
    }

    /// The type's generic parameters.
    pub(super) fn generics(&self) -> &[item::Generic] {
        match self {
            Self::Struct { item, .. } => &item.generics,
            Self::Enum { item, .. } => &item.generics,
        }
    }

    pub(super) fn capabilities(&self) -> capability::Set {
        self.definition().capabilities()
    }
}

/// The crate traits each source's `use`s put in scope, each with the block
/// its `use` is in.
#[cfg(feature = "rust-import")]
impl Tables {
    /// Whether these tables can take the items `program` appended since
    /// they read it by key, as [`Self::add_types`] does: a type joins with
    /// its impls (D1186 (d)), but a trait they name already, or a derive's
    /// expansion, which names what its item's source does, is read with
    /// the program again.
    fn takes_types(&self, program: &Program) -> bool {
        let traits = program.items()[self.read.items()..]
            .iter()
            .all(|shell| match &shell.kind {
                item::Kind::Trait(declared) => !self.traits.contains_key(&declared.name.text),
                _ => true,
            });
        let expansions = program
            .source()
            .expansions()
            .iter()
            .all(|(expansion, ..)| expansion.index() < self.sources_read);
        traits && expansions
    }

    /// Whether these tables can take the sources `program` appended since
    /// they read it (`Program::append_piece`, D1187.3) by key, as
    /// [`Self::add_sources`] does: each `use` of theirs binds at module
    /// level a crate's path, a module, a crate source's function or a
    /// program type or function, and their aliases name no program type.
    /// A std trait their bounds name joins with their items
    /// ([`Self::add_types`]).
    fn takes_sources(&self, program: &Program) -> bool {
        let appended = self.sources_read..program.source().len();
        if appended.is_empty() {
            return true;
        }
        let added = |source: &rawr_runtime::program::source::Id| appended.contains(&source.index());
        let uses = program.items()[self.read.items()..]
            .iter()
            .filter(|shell| added(&shell.source))
            .filter_map(|shell| match &shell.kind {
                item::Kind::Use(used) => Some(used),
                _ => None,
            });
        let bindings = uses.clone().all(|used| {
            used.header.scope.is_none()
                && used.bindings.iter().all(|binding| {
                    matches!(
                        binding.target,
                        item::Import::Module
                            | item::Import::ModuleItem { .. }
                            | item::Import::Type { .. }
                            | item::Import::Item { .. }
                            | item::Import::Alias
                            | item::Import::Derive
                            | item::Import::CrateMacro
                            | item::Import::CrateSource
                            | item::Import::ScriptType { .. }
                            | item::Import::ScriptItem { .. }
                    )
                })
        });
        let aliases = program
            .aliases()
            .iter()
            .filter(|((source, _), _)| added(source))
            .all(|(_, alias)| {
                !alias.target.as_deref().is_some_and(|target| {
                    matches!(target, resolved::Type::Path(path)
                        if matches!(path.target, resolved::Target::Script { .. }))
                })
            });
        bindings && aliases
    }

    /// Add what the sources `program` appended since these tables read it
    /// hold beside their functions, each where [`Models::new`] would: their
    /// module-level imports, their `use`s, places and traits in scope,
    /// their aliases, the module each is, and the paths their bodies name
    /// through a module. [`Self::takes_sources`] holds of them.
    fn add_sources(&mut self, program: &Program) {
        let appended = self.sources_read..program.source().len();
        if appended.is_empty() {
            return;
        }
        let added = |source: &rawr_runtime::program::source::Id| appended.contains(&source.index());
        let shells = program
            .items()
            .iter()
            .filter(|shell| added(&shell.source))
            .collect::<Vec<_>>();
        for shell in &shells {
            let item::Kind::Use(used) = &shell.kind else {
                continue;
            };
            for binding in &used.bindings {
                let key = (shell.source, binding.name.text.clone());
                let declared = self.functions.contains_key(&key) || self.by_name.contains_key(&key);
                if binding.target.namespace() == item::Namespace::Macro
                    && (declared
                        || self.imports.get(&key).is_some_and(|bound| {
                            bound.target.namespace() != item::Namespace::Macro
                        }))
                {
                    self.macro_imports.insert(key, binding.clone());
                    continue;
                }
                let previous = match self.imports.remove(&key) {
                    Some(previous)
                        if previous.target.namespace() == item::Namespace::Macro
                            && binding.target.namespace() != item::Namespace::Macro =>
                    {
                        self.macro_imports.insert(key.clone(), previous);
                        None
                    }
                    previous => previous,
                };
                let joined = match beside_module(previous, binding) {
                    Ok((module, function)) => {
                        self.source_functions.insert(key.clone(), function);
                        module
                    }
                    Err(Some(previous))
                        if previous.target.namespace() != binding.target.namespace() =>
                    {
                        item::Binding::join(previous, binding.clone())
                    }
                    Err(_) => binding.clone(),
                };
                self.imports.insert(key.clone(), joined);
                // A program type or function a piece imports, as the
                // `Container` an earlier piece joined, is named as
                // `Models::new` names it.
                match &binding.target {
                    item::Import::ScriptType { identity, .. } => {
                        if let Some(nominal) = self.by_identity.get(identity).copied() {
                            self.by_name.insert(key, nominal);
                        }
                    }
                    item::Import::ScriptItem { key: item_key } => {
                        if self.functions_by_key.contains_key(item_key) {
                            self.functions.insert(key, item_key.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
        let owned = shells
            .iter()
            .map(|shell| (*shell).clone())
            .collect::<Vec<_>>();
        self.trait_imports.extend(trait_imports(&owned));
        for index in appended.clone() {
            let source = rawr_runtime::program::source::Id::from_index(index);
            if let Some(lexical) = program.lexical().get(&source) {
                self.lexical.insert(source, lexical.clone());
            }
            if let Some(placement) = program.placements().get(&source) {
                self.placements.insert(source, *placement);
            }
        }
        self.aliases.extend(
            program
                .aliases()
                .iter()
                .filter(|((source, _), _)| added(source))
                .map(|(key, alias)| (key.clone(), alias.clone())),
        );
        for script in program
            .scripts()
            .iter()
            .filter(|script| added(&script.source()))
        {
            self.namespaces
                .insert(script.source(), script.namespace().clone());
            self.files.insert(
                script.source(),
                program.source().identity_at(script.source()).into(),
            );
        }
        fn appended_paths<V: Clone>(
            to: &mut BTreeMap<(rawr_runtime::program::source::Id, Span), V>,
            from: &BTreeMap<(rawr_runtime::program::source::Id, Span), V>,
            start: usize,
        ) {
            to.extend(
                from.iter()
                    .filter(|((source, _), _)| source.index() >= start)
                    .map(|(at, value)| (*at, value.clone())),
            );
        }
        let start = appended.start;
        appended_paths(
            &mut self.qualified_functions,
            program.qualified_functions(),
            start,
        );
        appended_paths(
            &mut self.qualified_owners,
            program.qualified_owners(),
            start,
        );
        appended_paths(
            &mut self.qualified_aliases,
            program.qualified_aliases(),
            start,
        );
        appended_paths(
            &mut self.qualified_pattern_owners,
            program.qualified_pattern_owners(),
            start,
        );
        appended_paths(&mut self.qualified_rust, program.qualified_rust(), start);
        appended_paths(
            &mut self.qualified_traits,
            program.qualified_traits(),
            start,
        );
        self.editions = program.editions().into();
        self.sources = program.source().table().clone();
        self.glob_names = super::trimmed::glob_names(program);
        self.sources_read = program.source().len();
        self.inherit_module_scopes(start);
    }

    /// Give each source from index `from` on that is a piece of a crate
    /// module's program module (`Program::append_piece`) the names the
    /// module's earlier sources bind at its top level, where the piece
    /// binds none of its own: its declarations, its `use`s and the names
    /// they put in scope. A declaration of the module shadows the piece's
    /// own glob import of its name, as in Rust. A piece reads the module's
    /// scope, as the resolver resolved it (D1187.3, #2698), and a body's
    /// lowering reads names by its own source. An earlier source never
    /// reads a later one's, so no lookup made before the piece joined
    /// changes (D1187.4).
    fn inherit_module_scopes(&mut self, from: usize) {
        let mut earlier = BTreeMap::<(&str, &[ImmutableString]), Vec<_>>::new();
        let mut inheriting = Vec::new();
        for (source, namespace) in &self.namespaces {
            let crate_module = namespace
                .modules()
                .first()
                .is_some_and(|module| rawr_runtime::naming::is_name(module));
            if !crate_module {
                continue;
            }
            let module = (namespace.package().as_str(), namespace.modules());
            let sources = earlier.entry(module).or_default();
            if source.index() >= from && !sources.is_empty() {
                inheriting.push((*source, sources.clone()));
            }
            sources.push(*source);
        }
        for (source, sources) in inheriting {
            let module_level = |from: rawr_runtime::program::source::Id, name: &ImmutableString| {
                !self.block_scopes.contains_key(&(from, name.clone()))
            };
            // The module's declarations first: an item a source of the
            // module declares shadows a glob's import of its name, as
            // `Container` an earlier piece declares shadows the native one
            // the load's glob bound, as in Rust.
            for &from in &sources {
                let module_level = |name: &ImmutableString| module_level(from, name);
                inherit(&mut self.by_name, from, source, module_level);
                inherit(&mut self.functions, from, source, module_level);
            }
            // The source's own imports of those names are its glob's,
            // since an explicit one beside a declaration is rustc's E0255:
            // the declaration shadows them.
            let shadowed = self
                .imports
                .range((source, ImmutableString::new())..)
                .take_while(|((at, _), _)| *at == source)
                .filter(|((_, name), binding)| {
                    let key = (source, name.clone());
                    match binding.target.namespace() {
                        item::Namespace::Type => self.by_name.contains_key(&key),
                        item::Namespace::Value => self.functions.contains_key(&key),
                        item::Namespace::Both | item::Namespace::Macro => false,
                    }
                })
                .map(|(key, _)| key.clone())
                .collect::<Vec<_>>();
            for key in shadowed {
                self.imports.remove(&key);
            }
            for &from in &sources {
                let declared = |name: &ImmutableString, namespace: item::Namespace| {
                    let key = (source, name.clone());
                    match namespace {
                        item::Namespace::Type => self.by_name.contains_key(&key),
                        item::Namespace::Value => self.functions.contains_key(&key),
                        item::Namespace::Both => {
                            self.by_name.contains_key(&key) || self.functions.contains_key(&key)
                        }
                        item::Namespace::Macro => false,
                    }
                };
                let imported = self
                    .imports
                    .range((from, ImmutableString::new())..)
                    .take_while(|((at, _), _)| *at == from)
                    .filter(|((_, name), binding)| {
                        module_level(from, name)
                            && !self.imports.contains_key(&(source, name.clone()))
                            && !declared(name, binding.target.namespace())
                    })
                    .map(|((_, name), binding)| ((source, name.clone()), binding.clone()))
                    .collect::<Vec<_>>();
                self.imports.extend(imported);
                let module_level = |name: &ImmutableString| module_level(from, name);
                inherit(&mut self.macro_imports, from, source, module_level);
                inherit(&mut self.source_functions, from, source, module_level);
                inherit(&mut self.variants, from, source, module_level);
                inherit(&mut self.host_variants, from, source, module_level);
                inherit(&mut self.trait_names, from, source, module_level);
                inherit(&mut self.aliases, from, source, module_level);
                let traits = self
                    .trait_imports
                    .get(&from)
                    .into_iter()
                    .flatten()
                    .filter(|(block, _)| block.is_none())
                    .cloned()
                    .collect::<Vec<_>>();
                if !traits.is_empty() {
                    let own = self.trait_imports.remove(&source).unwrap_or_default();
                    let mut joined = own.into_vec();
                    for imported in traits {
                        if !joined.contains(&imported) {
                            joined.push(imported);
                        }
                    }
                    self.trait_imports.insert(source, joined.into_boxed_slice());
                }
            }
        }
    }

    /// Add what `program` appended since these tables read it: its
    /// instances (`Program::instantiate`), each a function item or a method
    /// named `{template}#{suffix}`, which no `use` and no other item binds.
    /// Each table holds them where [`Models::new`] would.
    fn add(&mut self, engine: &Engine, program: &Program, instances: &Instances) {
        let read = std::mem::replace(&mut self.read, rawr_resolve::model::Extent::of(program));
        let (items, methods, builtin_methods) = read.added(program);
        if items.is_empty() && methods.is_empty() && builtin_methods.is_empty() {
            return;
        }
        let first = read.items();
        rawr_resolve::model::extend(&mut self.runtime, program, read);
        // A piece's types join with their impls (D1186 (d)), before its
        // functions and methods, as `Models::new` reads them.
        let traits = self.add_types(engine, program, (items, methods, builtin_methods));
        let converted = methods
            .iter()
            .chain(builtin_methods)
            .any(|method| method.conversion().is_some());
        let functions = items
            .iter()
            .filter_map(|shell| match &shell.kind {
                item::Kind::Function(function) => Some((shell, function)),
                _ => None,
            })
            .collect::<Vec<_>>();
        if !functions.is_empty() {
            self.add_functions(engine, program, instances, &functions);
        }
        for method in methods.iter().chain(builtin_methods) {
            self.add_method(program, instances, method);
        }
        self.add_impls(program, items, first, traits || converted);
    }

    /// Add the types and traits of `items`, which `program` appended with
    /// `methods` and `builtin_methods`, where [`Models::new`] would: each
    /// type by its name and its identity, each trait the items declare, and
    /// each std trait their impls and bounds name, with its supertraits, or
    /// their sources' trait objects name, that these tables lack. Gives
    /// whether a trait joined. [`Self::takes_types`] holds of them.
    fn add_types(
        &mut self,
        engine: &Engine,
        program: &Program,
        (items, methods, builtin_methods): (
            &[item::Shell],
            &[method::Definition],
            &[method::Definition],
        ),
    ) -> bool {
        let added = items
            .iter()
            .filter_map(|shell| match &shell.kind {
                item::Kind::Struct(own) => Some((shell, own.definition)),
                item::Kind::Enum(own) => Some((shell, own.definition)),
                _ => None,
            })
            .collect::<Vec<_>>();
        if !added.is_empty() {
            let definitions = program
                .types()
                .iter()
                .filter(|definition| !self.by_definition.contains_key(&definition.id()))
                .map(|definition| (definition.id(), definition))
                .collect::<BTreeMap<_, _>>();
            for (shell, id) in added {
                let definition = definitions[&id].clone();
                let nominal = match &shell.kind {
                    item::Kind::Struct(item) => Nominal::Struct {
                        definition,
                        item: item.clone(),
                    },
                    item::Kind::Enum(item) => Nominal::Enum {
                        definition,
                        item: item.clone(),
                    },
                    _ => unreachable!("only types are added"),
                };
                let key = (shell.source, nominal.name().into());
                match shell.scope() {
                    Some(block) => self
                        .block_nominals
                        .entry(key)
                        .or_default()
                        .push((block, id)),
                    None => {
                        self.by_name.insert(key, id);
                    }
                }
                self.declared_in.insert(id, shell.source);
                self.by_identity.insert(nominal.identity(), id);
                self.by_definition.insert(id, nominal);
            }
        }
        let mut joined = Vec::new();
        for shell in items {
            if let item::Kind::Trait(declared) = &shell.kind {
                self.traits
                    .insert(declared.name.text.clone(), (shell.source, declared.clone()));
                joined.push(declared.name.text.clone());
            }
        }
        // The std traits the items implement or bound by, with their
        // supertraits, and each a trait object their sources write names.
        let std = program.std_traits();
        let mut used = methods
            .iter()
            .chain(builtin_methods)
            .filter_map(|method| method.trait_name().cloned())
            .chain(
                items
                    .iter()
                    .flat_map(|shell| item_generics(&shell.kind))
                    .flat_map(|generic| generic.traits.iter())
                    .chain(items.iter().flat_map(|shell| {
                        match &shell.kind {
                            item::Kind::Trait(declared) => declared
                                .associated_bounds
                                .iter()
                                .flat_map(|(_, traits)| traits.iter())
                                .collect::<Vec<_>>(),
                            _ => Vec::new(),
                        }
                    }))
                    .map(|name| name.text.clone())
                    .filter(|name| std.contains_key(name)),
            )
            .filter(|name| !self.traits.contains_key(name))
            .collect::<BTreeSet<_>>();
        let mut pending = used.iter().cloned().collect::<Vec<_>>();
        while let Some(name) = pending.pop() {
            let Some(declared) = std.get(&name) else {
                continue;
            };
            for parent in declared.supertraits.1.iter() {
                if !self.traits.contains_key(&parent.text) && used.insert(parent.text.clone()) {
                    pending.push(parent.text.clone());
                }
            }
        }
        let mut declarations = BTreeMap::new();
        let sources = items
            .iter()
            .map(|shell| shell.source.index())
            .filter(|index| *index >= self.sources_read)
            .collect::<BTreeSet<_>>();
        if !sources.is_empty() {
            let uses = rawr_resolve::std_trait::uses(program.items());
            let texts = sources.iter().map(|index| {
                program
                    .source()
                    .text_at(rawr_runtime::program::source::Id::from_index(*index))
            });
            for segments in trait_objects(engine, texts) {
                let segments = segments.iter().map(String::as_str).collect::<Vec<_>>();
                let Some(name) = segments.last().copied() else {
                    continue;
                };
                if is_iterator_trait(name) {
                    continue;
                }
                let definition = match &segments[..] {
                    [_] => rawr_resolve::std_trait::named(
                        name,
                        uses.iter()
                            .map(|(binding, qualified)| (binding.as_str(), qualified.as_str())),
                    ),
                    _ => rawr_resolve::std_trait::by_path(&segments),
                };
                let Some(definition) = definition else {
                    continue;
                };
                let name = ImmutableString::from(rawr_resolve::std_trait::known(definition));
                if self.traits.contains_key(&name) {
                    continue;
                }
                if !std.contains_key(&name)
                    && let Some(declared) =
                        rawr_resolve::std_trait::declaration(definition, &[], &self.host)
                {
                    declarations.insert(name.clone(), declared);
                }
                used.insert(name);
            }
        }
        for name in used {
            let Some(declared) = std.get(&name).or_else(|| declarations.get(&name)) else {
                continue;
            };
            if declared
                .std
                .is_some_and(rawr_resolve::std_trait::runs_builtin)
            {
                self.std_traits.insert(name.clone());
            }
            self.traits.insert(
                name.clone(),
                (rawr_runtime::program::source::Id::ROOT, declared.clone()),
            );
            joined.push(name);
        }
        let associated = Shared::make_mut(&mut self.associated);
        for name in &joined {
            if let Some((_, declared)) = self.traits.get(name) {
                trait_associated(associated, declared);
            }
        }
        !joined.is_empty()
    }

    /// Add what the impls among `items`, which `program` appended at its
    /// item `first` on, give these tables, where [`Models::new`] would,
    /// and the crate traits all of `items` name with associated types.
    /// With `traits`, a trait joined, or with a bound or an impl that may
    /// give a trait an instance, the traits' instances are read again.
    fn add_impls(&mut self, program: &Program, items: &[item::Shell], first: usize, traits: bool) {
        let mut implemented = Implemented {
            associated: Shared::make_mut(&mut self.associated),
            impl_arguments: &mut self.impl_arguments,
            impl_bounds: &mut self.impl_bounds,
            reference_impls: &mut self.reference_impls,
            impls: &mut self.impls,
        };
        let mut instanced = traits;
        for (offset, shell) in items.iter().enumerate() {
            implemented.add(shell);
            instanced |= item_generics(&shell.kind)
                .iter()
                .any(|generic| !generic.trait_arguments.is_empty());
            let item::Kind::Impl(implementation) = &shell.kind else {
                continue;
            };
            instanced |= UserImpl::of(implementation).is_some();
            self.static_impls.extend(static_impl(shell));
            Shared::make_mut(&mut self.opaque_outputs).extend(
                implementation
                    .functions
                    .iter()
                    .flat_map(|function| function.opaque_outputs.iter().cloned()),
            );
            self.script_impls
                .extend(ScriptTraitImpl::of(program, first + offset, shell));
        }
        for shell in items {
            if let item::Kind::Trait(declared) = &shell.kind {
                Shared::make_mut(&mut self.opaque_outputs).extend(
                    declared
                        .functions
                        .iter()
                        .flat_map(|function| function.opaque_outputs.iter().cloned()),
                );
            }
        }
        if instanced {
            self.trait_instances =
                trait_instances(program.items(), &self.traits, &self.conversions);
        }
        let added = native_projected(items.iter(), &self.host);
        let fresh = added
            .iter()
            .filter(|name| self.native_projected.binary_search(name).is_err())
            .cloned()
            .collect::<Vec<_>>();
        if fresh.is_empty() {
            return;
        }
        // `impl<T: Program> Program for &T` of a crate whose associated
        // types are `T`'s: `<&Ticker as Program>::State` is Ticker's.
        let associated = Shared::make_mut(&mut self.associated);
        for trait_name in &fresh {
            let Some(header) = rawr_runtime::host::path::Path::parse(trait_name.as_str())
                .ok()
                .and_then(|path| self.host.trait_header(&path))
            else {
                continue;
            };
            for mutable in header.reference_forwards().iter() {
                associated
                    .reference_forwards
                    .insert((trait_name.clone(), *mutable));
            }
        }
        let mut all = self.native_projected.to_vec();
        all.extend(fresh);
        all.sort();
        self.native_projected = Shared::new(all.into_boxed_slice());
    }

    /// Add `functions`, function items `program` appended.
    fn add_functions(
        &mut self,
        engine: &Engine,
        program: &Program,
        instances: &Instances,
        functions: &[(&item::Shell, &item::Function)],
    ) {
        let expansions = program.source().expansions();
        let mut provided = self.provided.to_vec();
        let mut statics = false;
        for &(shell, function) in functions {
            let key = shell
                .key
                .clone()
                .expect("resolved functions retain stable item keys");
            let script = ScriptFunction {
                key: key.clone(),
                source: shell.source,
                definition: function.clone(),
                generated: function_name(&key).into(),
            };
            let name = (shell.source, function.name.text.clone());
            match shell.scope() {
                Some(block) => self
                    .block_functions
                    .entry(name.clone())
                    .or_default()
                    .push((block, key.clone())),
                None => {
                    self.functions.insert(name.clone(), key.clone());
                }
            }
            // A derive's expansion names what its item's source does, as
            // `inherit_block_names` and `inherit_names` give it.
            for &(expansion, from, derive) in &expansions {
                let inner = self
                    .block_functions
                    .get(&(from, name.1.clone()))
                    .into_iter()
                    .flatten()
                    .filter(|(block, _)| rawr_resolve::block::encloses(*block, derive))
                    .max_by_key(|(block, _)| block.start())
                    .map(|(_, bound)| bound.clone());
                if let Some(bound) = inner {
                    self.functions
                        .entry((expansion, name.1.clone()))
                        .or_insert(bound);
                }
                if let Some(bound) = self.functions.get(&(from, name.1.clone())).cloned() {
                    self.functions
                        .entry((expansion, name.1.clone()))
                        .or_insert(bound);
                }
            }
            if rawr_runtime::naming::is_provided(&function.name.text)
                && let Err(at) = provided.binary_search(&key)
            {
                provided.insert(at, key.clone());
            }
            if !instances.templates.contains_key(&key)
                && !instances.types.contains_key(&key)
                && let Some(parameters) = super::instance::template_parameters(function)
            {
                self.templates.insert(key.clone(), parameters);
            }
            Shared::make_mut(&mut self.opaque_outputs)
                .extend(function.opaque_outputs.iter().cloned());
            statics |= function.body.static_item && shell.scope().is_some();
            self.functions_by_key.insert(key, script);
        }
        self.provided = provided.into_boxed_slice();
        if statics {
            self.block_static_sites = super::block_static::sites(program, engine);
        }
    }

    /// Add `method`, a method `program` appended.
    fn add_method(
        &mut self,
        program: &Program,
        instances: &Instances,
        method: &method::Definition,
    ) {
        // The methods of impls for builtin and crate types are numbered
        // past the program's own.
        let own = method.id() < method::Id::from_index(program.methods().len());
        if own && method.conversion().is_none() && method.trait_name().is_none() {
            let key = (method.owner(), ImmutableString::from(method.name()));
            if let Some(typed) = self.self_typed_methods.get_mut(&key) {
                let mut all = typed.to_vec();
                all.push(method.clone());
                *typed = all.into_boxed_slice();
            } else if let Some(first) = self.methods.get(&key) {
                let both = Box::from([first.clone(), method.clone()]);
                self.self_typed_methods.insert(key, both);
            } else {
                self.methods.insert(key, method.clone());
            }
        }
        // In the order of the methods' ids: the program's own before
        // those of impls for builtin and crate types.
        let ordered = |list: &mut Vec<method::Definition>| {
            let at = list.partition_point(|earlier| earlier.id() < method.id());
            list.insert(at, method.clone());
        };
        if let Some(trait_name) = method.trait_name() {
            if method.reference_self().is_none() {
                self.impls.insert((trait_name.clone(), method.owner()));
            }
            ordered(
                self.trait_methods
                    .entry((method.owner(), method.name().into()))
                    .or_default(),
            );
        }
        if method.conversion().is_some() && !instances.types.contains_key(method.key()) {
            ordered(self.conversions.entry(method.owner()).or_default());
            if let Some(target) = into_target(method)
                && self
                    .traits
                    .get("Into")
                    .is_some_and(|(_, declared)| declared.name.span == Span::NONE)
            {
                let known = self.trait_instances.entry("Into".into()).or_default();
                let text = instance_text(std::slice::from_ref(&target));
                if !known.iter().any(|known| instance_text(known) == text) {
                    known.push(Box::new([target]));
                }
            }
        }
        if own && let Some(entry) = index_mut(program, method) {
            self.index_mut.insert(entry.0, entry.1);
        }
        if !instances.templates.contains_key(method.key())
            && !instances.types.contains_key(method.key())
            && let Some(parameters) = super::instance::method_template_parameters(method)
        {
            self.templates.insert(method.key().clone(), parameters);
        }
    }

    /// Read `instances` again: the templates a round listed and the
    /// instances it added leave the templates a lowering instances itself
    /// (`templates`) and the conversions a call selects (`conversions`).
    fn instanced(&mut self, instances: &Instances) {
        self.templates.retain(|key, _| {
            !instances.templates.contains_key(key) && !instances.types.contains_key(key)
        });
        self.conversions.retain(|_, list| {
            list.retain(|method| !instances.types.contains_key(method.key()));
            !list.is_empty()
        });
        self.instances = instances.clone();
    }

    /// Name the output each of `revealed` has in `program` now wherever
    /// these tables hold its signature.
    fn reveal(&mut self, program: &Program, revealed: &[rawr_resolve::instantiation::Member]) {
        use rawr_resolve::instantiation::Member;
        let mut functions = BTreeMap::new();
        for member in revealed {
            match *member {
                Member::Function(index) => {
                    let shell = &program.items()[index];
                    let item::Kind::Function(definition) = &shell.kind else {
                        unreachable!("a revealed function is a function item");
                    };
                    let key = shell
                        .key
                        .clone()
                        .expect("resolved functions retain stable item keys");
                    functions.insert(key, definition);
                }
                Member::Method(id) => {
                    let definition = program.method(id);
                    let renew = |list: &mut [method::Definition]| {
                        for held in list.iter_mut().filter(|held| held.id() == id) {
                            *held = definition.clone();
                        }
                    };
                    let key = (definition.owner(), ImmutableString::from(definition.name()));
                    if let Some(held) = self.methods.get_mut(&key)
                        && held.id() == id
                    {
                        *held = definition.clone();
                    }
                    if let Some(list) = self.self_typed_methods.get_mut(&key) {
                        renew(list);
                    }
                    if let Some(list) = self.trait_methods.get_mut(&key) {
                        renew(list);
                    }
                    if let Some(list) = self.conversions.get_mut(&definition.owner()) {
                        renew(list);
                    }
                }
            }
        }
        if functions.is_empty() {
            return;
        }
        // Each function is held once, so every name of it, a module's or a
        // block's, reads what is written here.
        for (key, definition) in &functions {
            if let Some(script) = self.functions_by_key.get_mut(key) {
                script.definition = (*definition).clone();
            }
        }
        self.native_projected = Shared::new(native_projected(program.items().iter(), &self.host));
    }
}

/// The type `method`, a `From` conversion, converts to, which the
/// prelude's `Into` has an instance at; `None` for one of a generic type.
fn into_target(method: &method::Definition) -> Option<resolved::Type> {
    if !method.owner_arguments().is_empty() {
        return None;
    }
    Some(match method.builtin_owner() {
        Some(owner) => owner.clone(),
        None => resolved::Type::Path(resolved::Path {
            name: method.owner_name().into(),
            target: resolved::Target::Script {
                definition: method.owner(),
                identity: method.owner_identity().clone(),
            },
            arguments: Box::default(),
            span: Span::NONE,
        }),
    })
}

/// `definition`'s entry in `Tables::index_mut`, when it is an
/// `IndexMut::index_mut` whose body is `&mut <place>`.
fn index_mut(
    program: &Program,
    definition: &method::Definition,
) -> Option<(type_def::Id, (ImmutableString, String))> {
    if definition.name() != "index_mut"
        || !definition
            .trait_name()
            .is_some_and(|name| name.as_str() == "IndexMut")
    {
        return None;
    }
    let [parameter] = definition.parameters() else {
        return None;
    };
    if parameter.pattern.is_some() {
        return None;
    }
    let text = source_span(
        program.source().text_at(definition.source()),
        definition.body(),
    );
    Some((definition.owner(), (parameter.name.text.clone(), text)))
}

#[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
thread_local! {
    /// Whether a compile's models are built again at each round and pass,
    /// as they were before a compile built them once: what a test of the
    /// extended models compares them with (#2698).
    static REBUILT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether each extension of a compile's models is compared with the
    /// models built again from the program it extended to (#2698).
    static CHECKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How many times an extension read the program again instead.
    static READ_AGAIN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether each extension of a compile's models, and of the interface
/// base its rounds keep (`interface::Base::extend`), is compared with
/// one built again (`CHECKED`).
#[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
pub(super) fn checking() -> bool {
    CHECKED.get()
}

/// Run `compile` with each extension of its models compared with models
/// built again (`CHECKED`), and give how many extensions read the program
/// again instead (#2698).
#[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
pub(super) fn checked<T>(compile: impl FnOnce() -> T) -> (T, usize) {
    CHECKED.set(true);
    READ_AGAIN.set(0);
    let compiled = compile();
    CHECKED.set(false);
    (compiled, READ_AGAIN.get())
}

#[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
impl Tables {
    /// What a test compares extended and rebuilt tables by: each table's
    /// keys and what it holds, as far as it can be written.
    fn outline(&self) -> String {
        use std::fmt::Write;
        let mut written = String::new();
        let mut line = |name: &str, value: String| {
            let _ = writeln!(written, "{name}: {value}");
        };
        let nominals = |map: &BTreeMap<_, type_def::Id>| -> Vec<String> {
            map.iter()
                .map(
                    |(key, nominal): (&(rawr_runtime::program::source::Id, ImmutableString), _)| {
                        format!("{key:?}={:?}", self.by_definition[nominal].identity())
                    },
                )
                .collect()
        };
        line("runtime", self.runtime.outline());
        line("by_name", format!("{:?}", nominals(&self.by_name)));
        line(
            "block_nominals",
            format!(
                "{:?}",
                self.block_nominals
                    .iter()
                    .map(|(key, bound)| (
                        key,
                        bound
                            .iter()
                            .map(|(block, nominal)| (
                                *block,
                                self.by_definition[nominal].identity()
                            ))
                            .collect::<Vec<_>>()
                    ))
                    .collect::<Vec<_>>()
            ),
        );
        line("declared_in", format!("{:?}", self.declared_in));
        line(
            "by_definition",
            format!(
                "{:?}",
                self.by_definition
                    .iter()
                    .map(|(id, nominal)| (id, nominal.identity()))
                    .collect::<Vec<_>>()
            ),
        );
        line(
            "by_identity",
            format!("{:?}", self.by_identity.keys().collect::<Vec<_>>()),
        );
        line("methods", format!("{:?}", self.methods));
        line(
            "self_typed_methods",
            format!("{:?}", self.self_typed_methods),
        );
        line("conversions", format!("{:?}", self.conversions));
        line("trait_methods", format!("{:?}", self.trait_methods));
        line(
            "traits",
            format!(
                "{:?}",
                self.traits
                    .iter()
                    .map(|(name, (source, declared))| (name, source, declared))
                    .collect::<Vec<_>>()
            ),
        );
        line("std_traits", format!("{:?}", self.std_traits));
        line("impls", format!("{:?}", self.impls));
        line("static_impls", format!("{:?}", self.static_impls));
        line("impl_arguments", format!("{:?}", self.impl_arguments));
        line(
            "impl_bounds",
            format!(
                "{:?}",
                self.impl_bounds
                    .iter()
                    .map(|(key, impls)| (key, impls.len()))
                    .collect::<Vec<_>>()
            ),
        );
        line(
            "reference_impls",
            format!(
                "{:?}",
                self.reference_impls
                    .iter()
                    .map(|(key, impls)| (key, impls.len()))
                    .collect::<Vec<_>>()
            ),
        );
        line("trait_instances", format!("{:?}", self.trait_instances));
        line("associated", format!("{:?}", self.associated));
        line("native_projected", format!("{:?}", self.native_projected));
        line(
            "opaque_outputs",
            format!("{:?}", self.opaque_outputs.keys().collect::<Vec<_>>()),
        );
        line(
            "functions",
            format!(
                "{:?}",
                // An instance's name is one no text writes, so a piece
                // that inherits its module's names needs none of them.
                self.functions
                    .iter()
                    .map(|(key, function)| (key, &self.functions_by_key[function]))
                    .filter(|((source, name), function)| {
                        *source == function.source || !name.contains('#')
                    })
                    .map(|(key, function)| (key, &function.key, function.source))
                    .collect::<Vec<_>>()
            ),
        );
        line(
            "functions_by_key",
            format!("{:?}", self.functions_by_key.keys().collect::<Vec<_>>()),
        );
        line("provided", format!("{:?}", self.provided));
        line("templates", format!("{:?}", self.templates));
        line(
            "script_impls",
            format!(
                "{:?}",
                self.script_impls
                    .iter()
                    .map(|script| (
                        script.index,
                        &script.methods,
                        &script.path,
                        &script.generics,
                        &script.owner,
                        &script.arguments,
                        &script.crate_bounds,
                        &script.associated
                    ))
                    .collect::<Vec<_>>()
            ),
        );
        line("imports", format!("{:?}", self.imports));
        line("macro_imports", format!("{:?}", self.macro_imports));
        line("source_functions", format!("{:?}", self.source_functions));
        line("trait_imports", format!("{:?}", self.trait_imports));
        line("placements", format!("{:?}", self.placements));
        line("block_scopes", format!("{:?}", self.block_scopes));
        line("variants", format!("{:?}", self.variants));
        line("host_variants", format!("{:?}", self.host_variants));
        line(
            "aliases",
            format!("{:?}", self.aliases.keys().collect::<Vec<_>>()),
        );
        line("namespaces", format!("{:?}", self.namespaces));
        line("files", format!("{:?}", self.files));
        line(
            "qualified_functions",
            format!("{:?}", self.qualified_functions),
        );
        line("qualified_owners", format!("{:?}", self.qualified_owners));
        line("qualified_rust", format!("{:?}", self.qualified_rust));
        line("qualified_traits", format!("{:?}", self.qualified_traits));
        line("index_mut", format!("{:?}", self.index_mut));
        line("glob_names", format!("{:?}", self.glob_names));
        line(
            "instances",
            format!("{:?}", self.instances.templates.keys().collect::<Vec<_>>()),
        );
        written
    }
}

/// Whether a compile's models, and the interfaces they read, are built
/// again at each round and pass (`REBUILT`).
#[cfg(feature = "rust-import")]
pub(super) fn rebuilding() -> bool {
    #[cfg(any(test, feature = "test-fixtures"))]
    return REBUILT.get();
    #[cfg(not(any(test, feature = "test-fixtures")))]
    false
}

/// Run `compile` with its models built again at each round and pass
/// (`REBUILT`).
#[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
pub(super) fn rebuilt<T>(compile: impl FnOnce() -> T) -> T {
    REBUILT.set(true);
    let compiled = compile();
    REBUILT.set(false);
    compiled
}

fn trait_imports(items: &[item::Shell]) -> TraitImports {
    let mut imports = BTreeMap::<_, Vec<_>>::new();
    for shell in items {
        let item::Kind::Use(used) = &shell.kind else {
            continue;
        };
        imports.entry(shell.source).or_default().extend(
            used.traits
                .iter()
                .map(|name| (used.header.scope, name.clone())),
        );
    }
    imports
        .into_iter()
        .map(|(source, traits)| (source, traits.into_boxed_slice()))
        .collect()
}

/// Each `macro_rules!` definition of the program, read from its tokens,
/// by its source and span. A definition whose text the last call read is
/// read from what that call made (`by_text`).
fn macro_rules(program: &Program, engine: &Engine) -> MacroRules {
    type Read =
        Result<Shared<rawr_runtime::macro_rules::Rules>, rawr_runtime::macro_rules::Malformed>;
    thread_local! {
        static FOUND: std::cell::RefCell<super::by_text::Found<Read>> =
            std::cell::RefCell::default();
    }
    FOUND.with_borrow_mut(|found| {
        let mut pass = super::by_text::Pass::new(found);
        program
            .macros()
            .definitions()
            .map(|definition| {
                let text = source_span(
                    program.source().text_at(definition.source()),
                    definition.span(),
                );
                let rules = pass.read(&text, |text| {
                    rawr_runtime::macro_rules::Rules::from_tokens(&lex_rust(engine, text))
                        .map(Shared::new)
                });
                ((definition.source(), definition.span()), rules)
            })
            .collect()
    })
}

/// The tokens of each expansion the program's bodies lay out
/// (`Tables::laid_out`), lexed where they are laid out, without the braces
/// around them. An expansion whose text the last call read is read from
/// what that call made (`by_text`).
fn laid_out(program: &Program, engine: &Engine) -> LaidOut {
    thread_local! {
        static FOUND: std::cell::RefCell<super::by_text::Found<Inner>> =
            std::cell::RefCell::default();
    }
    FOUND.with_borrow_mut(|found| {
        laid_out_reading(program, engine, &mut super::by_text::Pass::new(found))
    })
}

/// The tokens inside an expansion's braces, if it is laid out in them
/// (`laid_out`).
type Inner = Option<Shared<[(Token, Position)]>>;

fn laid_out_reading(
    program: &Program,
    engine: &Engine,
    pass: &mut super::by_text::Pass<'_, Inner>,
) -> LaidOut {
    let mut laid_out = BTreeMap::new();
    for index in 0..program.source().texts().count() {
        let source = rawr_runtime::program::source::Id::from_index(index);
        for expansion in program.macros().expansions(source) {
            let lines = |line: usize| u32::try_from(line).unwrap_or(u32::MAX);
            let span = Span::new(
                Position::new(lines(expansion.lines().0), 1),
                Position::new(lines(expansion.lines().1), u32::MAX),
            );
            let text = source_span(program.source().text_at(source), span);
            let inner = pass.read(&text, |text| {
                let mut tokens = lex_rust(engine, text);
                tokens.pop_if(|(token, _)| *token == Token::EOF);
                // A body's call is laid out in braces; a module's is items.
                let [(Token::LeftBrace, _), inner @ .., (Token::RightBrace, _)] = &tokens[..]
                else {
                    return None;
                };
                Some(inner.into())
            });
            if let Some(inner) = inner {
                laid_out.insert((source, expansion.site().start()), inner);
            }
        }
    }
    laid_out
}

/// The tables the program's impls give, which [`Models::new`] reads from
/// every impl and a piece that joins with its impls adds to
/// (`Tables::add_types`, D1186 (d)).
struct Implemented<'t> {
    associated: &'t mut AssociatedTypes,
    impl_arguments: &'t mut BTreeMap<(ImmutableString, type_def::Id), ImplArguments>,
    impl_bounds: &'t mut BTreeMap<(ImmutableString, type_def::Id), Vec<obligation::Impl>>,
    reference_impls: &'t mut BTreeMap<(ImmutableString, type_def::Id, bool), Vec<obligation::Impl>>,
    impls: &'t mut BTreeSet<(ImmutableString, type_def::Id)>,
}

impl Implemented<'_> {
    /// Add what `shell` gives these tables when it is an impl, after each
    /// impl before it.
    fn add(&mut self, shell: &item::Shell) {
        let item::Kind::Impl(implementation) = &shell.kind else {
            return;
        };
        // `type State = ..` of the program's impl of a crate trait for a
        // type of its own, as the_matrix's `impl canvas::Program for
        // Ticker`: `<Ticker as canvas::Program>::State`, by the trait's
        // path (D1138.3).
        if let Some(item::TraitImpl::Native { path, .. }) = &implementation.trait_
            && let resolved::Type::Path(owner) = &implementation.owner
            && let resolved::Target::Script { definition, .. } = &owner.target
        {
            let (parameters, written) = owner_arguments(owner);
            for (assoc, ty) in &implementation.associated {
                let key = (*definition, path.clone(), assoc.text.clone());
                push_associated(
                    &mut self.associated.impls,
                    key,
                    (ty.clone(), parameters.clone(), written.clone()),
                );
            }
            return;
        }
        let Some(UserImpl {
            name,
            arguments: trait_arguments,
            reference,
            owner,
            definition,
        }) = UserImpl::of(implementation)
        else {
            return;
        };
        let (parameters, written) = owner_arguments(owner);
        if let Some(mutable) = reference {
            for (assoc, ty) in &implementation.associated {
                let key = (definition, name.text.clone(), assoc.text.clone(), mutable);
                push_associated(
                    &mut self.associated.reference_impls,
                    key,
                    (ty.clone(), parameters.clone(), written.clone()),
                );
            }
            self.reference_impls
                .entry((name.text.clone(), definition, mutable))
                .or_default()
                .push(obligation::Impl::new(
                    shell.source,
                    implementation,
                    name.span,
                    parameters,
                ));
            return;
        }
        // `impl PartialEq<Feet> for Meters` is no comparison of a
        // `Meters` with itself, which the capability is.
        let at_self = rawr_runtime::capability::Kind::from_derive(&name.text).is_none()
            || rawr_resolve::derive::compares_with_self(trait_arguments, &implementation.owner);
        if at_self {
            self.impls.insert((name.text.clone(), definition));
            self.impl_bounds
                .entry((name.text.clone(), definition))
                .or_default()
                .push(obligation::Impl::new(
                    shell.source,
                    implementation,
                    name.span,
                    parameters.clone(),
                ));
        }
        if !trait_arguments.is_empty() {
            self.impl_arguments
                .entry((name.text.clone(), definition))
                .or_default()
                .push((
                    implementation
                        .generics
                        .iter()
                        .map(|generic| generic.name.text.clone())
                        .collect(),
                    parameters.clone(),
                    trait_arguments.to_vec().into_boxed_slice(),
                ));
        }
        // Keyed by trait: two traits may each give one type an `Output`.
        for (assoc, ty) in &implementation.associated {
            let key = (definition, name.text.clone(), assoc.text.clone());
            push_associated(
                &mut self.associated.impls,
                key,
                (ty.clone(), parameters.clone(), written.clone()),
            );
        }
    }
}

/// The crate type `shell` writes an impl for its `'static` instance of
/// (`impl Copy for Foo<'static>`), when it does (`Tables::static_impls`).
fn static_impl(shell: &item::Shell) -> Option<type_def::Id> {
    match &shell.kind {
        item::Kind::Impl(implementation) if implementation.statics => match &implementation.owner {
            resolved::Type::Path(resolved::Path {
                target: resolved::Target::Script { definition, .. },
                ..
            }) => Some(*definition),
            _ => None,
        },
        _ => None,
    }
}

/// `associated` with `ty` after the types it has at `key`.
fn push_associated<K: Ord>(
    associated: &mut BTreeMap<K, Box<[super::inference::AssociatedType]>>,
    key: K,
    ty: super::inference::AssociatedType,
) {
    let mut impls = associated.remove(&key).map(Vec::from).unwrap_or_default();
    impls.push(ty);
    associated.insert(key, impls.into_boxed_slice());
}

/// An impl of a trait known by its name (`TraitImpl::User`), as the
/// models key it.
struct UserImpl<'i> {
    /// The trait, as the header names it.
    name: &'i rawr_runtime::item::Name,
    /// The trait's arguments.
    arguments: &'i [resolved::Type],
    /// Its mutability when the impl is for a reference: `impl Describe for
    /// &Point` is `Point`'s impl for `&Point`.
    reference: Option<bool>,
    /// The owner, the referent of a reference.
    owner: &'i resolved::Path,
    /// The owner's definition: an impl for a builtin type is keyed by its
    /// witness.
    definition: type_def::Id,
}

impl<'i> UserImpl<'i> {
    /// `implementation`, when it is one; `None` for another impl.
    fn of(implementation: &'i item::Impl) -> Option<Self> {
        let Some(item::TraitImpl::User { name, arguments }) = &implementation.trait_ else {
            return None;
        };
        let (reference, referent) = match &implementation.owner {
            resolved::Type::Reference {
                mutable, target, ..
            } => (Some(*mutable), &**target),
            owner => (None, owner),
        };
        let resolved::Type::Path(owner) = referent else {
            return None;
        };
        let definition = match &owner.target {
            resolved::Target::Script { definition, .. } => *definition,
            _ => type_def::Id::builtin(rawr_resolve::builtin_owner(referent)?.0),
        };
        Some(Self {
            name,
            arguments,
            reference,
            owner,
            definition,
        })
    }
}

/// Add what the trait `declared` says of its associated types to
/// `associated`: its forwarding impls for references, its associated
/// types bounded by `Iterator` with no `Item =`, and the equalities of
/// their bounds.
fn trait_associated(associated: &mut AssociatedTypes, declared: &item::Trait) {
    // `impl<T: For> For for &T`, forwarding to `T`'s.
    for forward in declared.reference_forwards.iter() {
        associated
            .reference_forwards
            .insert((declared.name.text.clone(), forward.mutable));
    }
    // `type Fore: Iterator;`, its item no equality names.
    for (index, name) in declared.associated.iter().enumerate() {
        let iterator = declared
            .associated_bounds
            .get(index)
            .is_some_and(|(_, bounds)| bounds.iter().any(|bound| is_iterator_trait(&bound.text)));
        let item = declared
            .associated_equalities
            .get(index)
            .is_some_and(|equalities| {
                equalities
                    .iter()
                    .any(|(bound, item, _)| is_iterator_trait(bound) && item.text == "Item")
            });
        if iterator && !item {
            associated
                .iterators
                .insert((declared.name.text.clone(), name.text.clone()));
        }
    }
    // `type Fore: Iterator<Item = Self::For>;`.
    for (name, equalities) in declared
        .associated
        .iter()
        .zip(declared.associated_equalities.iter())
        .filter(|(_, equalities)| !equalities.is_empty())
    {
        if !declared.generics.is_empty() {
            associated.trait_parameters.insert(
                declared.name.text.clone(),
                declared
                    .generics
                    .iter()
                    .map(|generic| generic.name.text.clone())
                    .collect(),
            );
        }
        associated.equalities.insert(
            (declared.name.text.clone(), name.text.clone()),
            equalities
                .iter()
                .map(|(bound, item, ty)| (bound.clone(), item.text.clone(), ty.clone()))
                .collect(),
        );
    }
}

/// The distinct argument lists without parameters of each generic trait's
/// instances among `items` (`Tables::trait_instances`), `traits` the
/// program's and `conversions` its `From` functions: each impl's, each
/// lending std trait's instance a bound names, and the prelude's own.
fn trait_instances(
    items: &[item::Shell],
    traits: &BTreeMap<ImmutableString, (rawr_runtime::program::source::Id, item::Trait)>,
    conversions: &BTreeMap<type_def::Id, Vec<method::Definition>>,
) -> BTreeMap<ImmutableString, Vec<Box<[resolved::Type]>>> {
    let mut trait_instances = BTreeMap::<ImmutableString, Vec<Box<[resolved::Type]>>>::new();
    let mut add = |trait_name: &ImmutableString, arguments: &[resolved::Type]| {
        let instances = trait_instances.entry(trait_name.clone()).or_default();
        let text = instance_text(arguments);
        if !instances
            .iter()
            .any(|instance| instance_text(instance) == text)
        {
            instances.push(arguments.into());
        }
    };
    for shell in items {
        let item::Kind::Impl(implementation) = &shell.kind else {
            continue;
        };
        if let Some(UserImpl {
            name,
            arguments,
            reference: None,
            ..
        }) = UserImpl::of(implementation)
            && !arguments.is_empty()
            && !arguments.iter().any(mentions_parameter)
        {
            add(&name.text, arguments);
        }
    }
    // A lending std trait's instance a bound names, as `T: AsRef<[u8]>`:
    // a call on the bounded value runs that instance's dispatcher, which
    // lends a native value the view the instance names (#1676). Only a
    // trait whose method borrows its receiver (`native_borrow`) has one.
    // The prelude's `Into` has one per target a bound names too, as
    // `T: Into<u32>`, whose dispatcher runs std's `From` of the value's
    // runtime type.
    for shell in items {
        let (generics, functions): (&[item::Generic], &[item::Function]) = match &shell.kind {
            item::Kind::Function(function) => (&function.generics, &[]),
            item::Kind::Impl(implementation) => {
                (&implementation.generics, &implementation.functions)
            }
            item::Kind::Trait(declared) => (&[], &declared.functions),
            _ => continue,
        };
        let bounds = generics
            .iter()
            .chain(
                functions
                    .iter()
                    .flat_map(|function| function.generics.iter()),
            )
            .flat_map(|generic| generic.trait_arguments.iter());
        for (trait_name, arguments) in bounds {
            let lends = traits.get(trait_name).is_some_and(|(_, declared)| {
                declared.name.span == Span::NONE
                    && (trait_name.as_str() == "Into"
                        || declared.functions.iter().any(|function| {
                            super::dispatch::native_borrow(declared, function).is_some()
                        }))
            });
            if lends && !arguments.is_empty() && !arguments.iter().any(mentions_parameter) {
                add(trait_name, arguments);
            }
        }
    }
    // The prelude's own `From` instances (`From<bool>` for `i64`), and
    // one `Into` instance per conversion target.
    let prelude = |name: &str| {
        traits
            .get(name)
            .is_some_and(|(_, declared)| declared.name.span == Span::NONE)
    };
    let builtin_path = |name: &str| {
        resolved::Type::Path(resolved::Path {
            name: name.into(),
            target: resolved::Target::Builtin,
            arguments: Box::default(),
            span: Span::NONE,
        })
    };
    if prelude("From") {
        for source in ["bool", "char"] {
            add(&"From".into(), &[builtin_path(source)]);
        }
    }
    if prelude("Into") {
        for target in ["i64", "f64", "String"] {
            add(&"Into".into(), &[builtin_path(target)]);
        }
        for target in conversions.values().flatten().filter_map(into_target) {
            add(&"Into".into(), &[target]);
        }
    }
    trait_instances
}

/// The impl parameter each of `owner`'s type arguments names, as `T` of
/// `impl<T> Shape for Wrapper<T>`, and the type arguments as the impl
/// writes them: what an associated type of the impl is instantiated by.
fn owner_arguments(
    owner: &resolved::Path,
) -> (Box<[Option<ImmutableString>]>, Box<[resolved::Type]>) {
    let types = || {
        owner
            .arguments
            .iter()
            .filter_map(|argument| match argument {
                resolved::Argument::Type(ty) => Some(ty),
                resolved::Argument::Lifetime(_) => None,
            })
    };
    let parameters = types()
        .map(|ty| match ty {
            resolved::Type::Path(path) if path.target == resolved::Target::Parameter => {
                Some(path.name.clone())
            }
            _ => None,
        })
        .collect();
    (parameters, types().cloned().collect())
}

/// The crate traits of `items`' bounds and of the projections their
/// signatures write (`<f32 as Num>::FromStrRadixErr`, D1128.2) whose
/// headers declare associated types (`Models::native_projected`).
#[cfg(feature = "rust-import")]
fn native_projected<'i>(
    items: impl Iterator<Item = &'i item::Shell> + Clone,
    host: &rawr_runtime::host::Registry,
) -> Box<[ImmutableString]> {
    fn projected<'a>(ty: &'a resolved::Type, found: &mut Vec<&'a ImmutableString>) {
        match ty {
            resolved::Type::Unit(_) => {}
            resolved::Type::Tuple { members, .. } => {
                members.iter().for_each(|member| projected(member, found));
            }
            resolved::Type::Reference { target, .. } => projected(target, found),
            resolved::Type::Path(path) => {
                if let resolved::Target::Projection(base, trait_name) = &path.target {
                    projected(base, found);
                    found.extend(trait_name);
                }
                for argument in &path.arguments {
                    if let resolved::Argument::Type(ty) = argument {
                        projected(ty, found);
                    }
                }
            }
        }
    }
    fn signature<'a>(function: &'a item::Function, found: &mut Vec<&'a ImmutableString>) {
        for parameter in &function.parameters {
            projected(&parameter.ty, found);
        }
        if let Some(output) = &function.output {
            projected(output, found);
        }
    }
    let mut written = Vec::new();
    for shell in items.clone() {
        match &shell.kind {
            item::Kind::Function(function) => signature(function, &mut written),
            item::Kind::Impl(item) => {
                item.functions
                    .iter()
                    .for_each(|function| signature(function, &mut written));
                for (_, ty) in &item.associated {
                    projected(ty, &mut written);
                }
            }
            _ => {}
        }
    }
    // A bound's supertraits bound the parameter too, as iced_widget's
    // `combo_box::Catalog: text_input::Catalog + menu::Catalog` gives
    // `<Theme as text_input::Catalog>::Class` to a `Theme: Catalog`.
    let mut bounds = items
        .flat_map(|shell| item_generics(&shell.kind))
        .flat_map(|generic| generic.native_traits.iter())
        .chain(written)
        .cloned()
        .collect::<Vec<_>>();
    let mut at = 0;
    while let Some(bound) = bounds.get(at).cloned() {
        at += 1;
        for supertrait in rawr_resolve::crate_trait_supertraits(host, &bound) {
            if !bounds.contains(&supertrait) {
                bounds.push(supertrait);
            }
        }
    }
    let mut found = bounds
        .into_iter()
        .filter(|path| {
            rawr_resolve::crate_trait_associated(host, path)
                .is_some_and(|associated| !associated.is_empty())
        })
        .collect::<Vec<_>>();
    found.sort();
    found.dedup();
    found.into_boxed_slice()
}

/// `binding` and `previous`, the module-level imports of one name, as the
/// module and the crate's generic function no facade holds that one `use`
/// binds beside it (`Tables::source_functions`), or `previous` back when
/// they aren't.
fn beside_module(
    previous: Option<item::Binding>,
    binding: &item::Binding,
) -> Result<(item::Binding, item::Binding), Option<item::Binding>> {
    match previous {
        Some(previous)
            if previous.target == item::Import::Module
                && binding.target == item::Import::CrateSource =>
        {
            Ok((previous, binding.clone()))
        }
        Some(previous)
            if previous.target == item::Import::CrateSource
                && binding.target == item::Import::Module =>
        {
            Ok((binding.clone(), previous))
        }
        previous => Err(previous),
    }
}

#[cfg(test)]
mod tests {
    use super::{Models, Nominal};
    use rawr_resolve::item;
    use rawr_runtime::Shared;

    /// A function and a type are each held once: the name that declares
    /// it, a module's alias and a block's alias read the one declaration,
    /// so a function whose output is revealed reads as revealed by every
    /// name.
    #[test]
    fn every_name_of_a_function_and_a_type_reads_the_one_declaration() {
        let text = |output: &str| {
            format!(
                "struct Square {{ side: i64 }}\n\
                 type Boxed = Square;\n\
                 fn pick<T>(value: T, other: i64) -> {output} {{ value }}\n\
                 fn main() {{\n    fn local() {{}}\n}}\n"
            )
        };
        let engine = rawr_runtime::Engine::new();
        let resolved = |output: &str| {
            rawr_resolve::resolve(
                engine.parse_unit(&text(output)).unwrap(),
                engine.host_registry(),
            )
            .unwrap()
        };
        let program = resolved("T");
        let runtime =
            rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
        let mut models = Models::new(
            &program,
            &Default::default(),
            runtime,
            engine.host_registry().share(),
            &engine,
        );
        let source = models.context;
        let block = models.block_functions[&(source, "local".into())][0].0;
        // One unit resolves no `use` of its own items, so each alias is
        // bound as `Models::new` binds an import's name: a module's
        // `use pick as choose;`, and a block's `use pick as inner;` and
        // `use Square as Inner;`. The alias `Boxed` is the unit's own.
        {
            let tables = Shared::get_mut(&mut models.tables).expect("the test holds the tables");
            let pick = tables.functions[&(source, "pick".into())].clone();
            let square = tables.by_name[&(source, "Square".into())];
            tables
                .functions
                .insert((source, "choose".into()), pick.clone());
            tables
                .block_functions
                .insert((source, "inner".into()), vec![(block, pick)]);
            tables
                .block_nominals
                .insert((source, "Inner".into()), vec![(block, square)]);
        }
        let declared = |models: &Models, name: &str| {
            let function = models.function(name).expect("the name is a function");
            (function.key.clone(), function.definition.clone())
        };
        let names = |models: &Models| {
            let outside = ["pick", "choose"].map(|name| declared(models, name));
            let mut inside = models.clone();
            inside.at = block.start();
            let [inner] = ["inner"].map(|name| declared(&inside, name));
            let square = ["Square", "Boxed"].map(|name| {
                let nominal = models.get(name).expect("the name is a type");
                std::ptr::from_ref::<Nominal>(nominal)
            });
            let boxed = std::ptr::from_ref::<Nominal>(inside.get("Inner").expect("a type"));
            assert!(square[0] == square[1] && square[0] == boxed);
            let [pick, choose] = outside;
            assert!(pick == choose && pick == inner);
            pick
        };
        let (key, before) = names(&models);
        assert_eq!(models.functions_by_key.len(), 3);

        // The program names the function's output anew.
        let renamed = resolved("i64");
        let (index, after) = renamed
            .items()
            .iter()
            .enumerate()
            .find_map(|(index, shell)| match &shell.kind {
                item::Kind::Function(function) if function.name.text == "pick" => {
                    Some((index, function.clone()))
                }
                _ => None,
            })
            .expect("the function");
        assert!(before != after);
        Shared::get_mut(&mut models.tables)
            .expect("the test alone holds the tables")
            .reveal(
                &renamed,
                &[rawr_resolve::instantiation::Member::Function(index)],
            );
        assert!(names(&models) == (key.clone(), after.clone()));
        assert!(models.functions_by_key[&key].definition == after);
    }
}
