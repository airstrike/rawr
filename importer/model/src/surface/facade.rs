//! Bounded runner-owned compiler facade plan.

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use rawr_import_vocabulary::classify::representability::{self, Representability};

mod bodies;
pub mod cases;
pub mod contribution;
mod converted;
mod headers;
pub mod image;
mod reexport;
mod sites;

pub use bodies::Bodies;
pub use contribution::{segment, unnamed, Contributions, Owner, SEGMENT};

/// The bindings plan's version: which classified paths the facade plan
/// selects and how it encodes them. Bump it when a change alters a plan
/// this module writes. A bump selects each plan again from the classified
/// contract it keeps, so nothing is classified again (#1766). 111: a plan
/// carries each module the walk reached again as a re-export (D1206.2).
/// 113: a root that reaches a module an earlier root reached, as a `$crate`
/// segment reaches its own crate, is a re-export of it (D1207.2). 114: a
/// crate is held once whatever root aliases reach it, at its own alias
/// first, and another alias's path to it is a re-export of it there, as is
/// a variant of an enum another alias holds (D1207.2, D1207.4). 115: a
/// trait impl another crate than its type's writes is held in that
/// crate's table under its own segment, which extends the type, and
/// tables that resolve through each other are an error (D1209.2-4). 116:
/// each extension holds the extended type's role in the impl, its self
/// type or an argument (D1210.2). 117: an impl's segment for its self
/// type is keyed by the impl alone (D1210.2). 118: a table lists the types
/// it declares at a path into a crate another table holds, and a table
/// naming one resolves it through the table that holds its crate
/// (D1207.1, D1209.4). 119: each module of a crate a root alias opens is
/// spelled under that alias, though another crate's path reaches it
/// first, so its types are declared in their own crate's table (D1207.1).
/// 120: a crate no root alias opens has its own table, named by its crate
/// segment; every table that holds a crate is the one table a type of it
/// resolves through, and each moved impl is in its writer's table
/// (D1211.1-2). 121: a table under a crate's segment carries the package
/// that builds the crate, from its unit (D1211.3), and a table lists the
/// types it declares of a crate no table holds, the sysroot's (D1211.6).
/// 122: a table keeps the foreign marker of a type no table holds, which is
/// an error, never the first declarer's (D1212.1). 123: tables link by
/// identity, with no build order: a runner image holds the table that
/// holds each type in place of the order, and tables that name each
/// other's types are no error (D1212.2). 124: a table holds a crate's
/// re-export of a std module and nothing of the sysroot below it, neither
/// a re-export nor a module alias (D1211.6).
pub const SCHEMA: u32 = 124;

/// The bindings plan's version (`SCHEMA`), which what a plan keeps of each
/// outcome is of.
#[must_use]
pub const fn schema() -> u32 {
    SCHEMA
}
const ALIAS_SITE_DOMAIN: &[u8] = b"rawr.import.surface.facade.alias-site/v2";
const PROJECTION_SOURCE_SITE_DOMAIN: &[u8] =
    b"rawr.import.surface.facade.projection-source-site/v1";
const ABI_SITE_DOMAIN: &[u8] = b"rawr.import.surface.facade.abi-site/v1";
const OPERATION_SITE_DOMAIN: &[u8] = b"rawr.import.surface.facade.operation-site/v1";

/// Exact static imported facades required to recompile a Rawr snapshot.
#[derive(Deserialize, Serialize)]
pub struct Plan {
    schema: u32,
    aliases: Box<[AliasSite]>,
    sources: Box<[ProjectionSourceSite]>,
    abis: Box<[AbiSite]>,
    operations: Box<[OperationSite]>,
    facades: Box<[Facade]>,
}

/// One compiler-authenticated source alias retained only for facade binding.
#[derive(Clone, Deserialize, Serialize)]
pub struct AliasSite {
    root: Box<str>,
    path: Box<str>,
    namespace: Namespace,
    #[serde(with = "rawr_import_vocabulary::hex")]
    export: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    alias: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    target: [u8; 32],
    parameters: Box<[AliasParameter]>,
    #[serde(with = "rawr_import_vocabulary::hex")]
    selector: [u8; 32],
}

/// One compiler-authenticated alias site used only to prove a projection source.
#[derive(Clone, Deserialize, Serialize)]
pub struct ProjectionSourceSite {
    root: Box<str>,
    path: Box<str>,
    namespace: Namespace,
    #[serde(with = "rawr_import_vocabulary::hex")]
    export: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    alias: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    source: [u8; 32],
    shape: SourceShape,
    parameters: Box<[AliasParameter]>,
    #[serde(with = "rawr_import_vocabulary::hex")]
    selector: [u8; 32],
}

/// One compiler-authenticated support-only nominal ABI site.
///
/// This record proves an exact public Rust shape without granting a Rawr-visible
/// declaration or operation. Framework profiles may assign closed roles to
/// selected sites after checking their own pinned source law.
#[derive(Clone, Deserialize, Serialize)]
pub struct AbiSite {
    root: Box<str>,
    path: Box<str>,
    namespace: Namespace,
    #[serde(with = "rawr_import_vocabulary::hex")]
    export: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    definition: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    shape: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    selector: [u8; 32],
}

/// One compiler-authenticated support-only free-operation site.
///
/// The shape digest seals the complete canonical compiler definition,
/// including the unit, full signature type trees, predicates, span, and
/// origin. The ordered formal ledger remains explicit so a framework profile
/// can prove one total specialization without making the item Rawr-nameable.
#[derive(Clone, Deserialize, Serialize)]
pub struct OperationSite {
    root: Box<str>,
    path: Box<str>,
    namespace: Namespace,
    #[serde(with = "rawr_import_vocabulary::hex")]
    export: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    definition: [u8; 32],
    formals: Box<[OperationParameter]>,
    #[serde(with = "rawr_import_vocabulary::hex")]
    shape: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    selector: [u8; 32],
}

/// One exact compiler formal retained by a support-only operation site.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct OperationParameter {
    #[serde(with = "rawr_import_vocabulary::hex")]
    owner: [u8; 32],
    index: u32,
    kind: ParameterKind,
}

/// Closed source shape admitted by the projection proof vocabulary.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum SourceShape {
    /// A nominal Rust struct. The complete generic shape is carried by `parameters`.
    Struct,
}

/// Closed Rust namespace carried by a support-only alias site.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Namespace {
    /// Module, type, trait, or type-alias namespace.
    Type,
    /// Function, constant, static, variant, or constructor namespace.
    Value,
    /// Macro namespace.
    Macro,
}

/// One ordered formal-parameter mapping from alias definition to target.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AliasParameter {
    kind: ParameterKind,
    alias: u32,
    target: u32,
}

/// Closed generic-parameter class used by an alias mapping.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum ParameterKind {
    /// Lifetime parameter.
    Lifetime,
    /// Type parameter.
    Type,
    /// Const parameter.
    Const,
}

/// One Rawr-visible imported root and its exact declarations.
#[derive(Deserialize, Serialize)]
pub struct Facade {
    root: Box<str>,
    #[serde(with = "table")]
    types: Box<[TypeDefinition]>,
    #[serde(with = "table")]
    items: Box<[Item]>,
    /// The traits Rawr code names (`use rand::Rng;`), and the modules it
    /// names in a `use` (`use crate::icon;`), in path order. Each is a
    /// module to Rawr. The bridge brings each trait into scope, so a method
    /// a trait provides resolves in Rust as it does in the program.
    traits: Box<[Box<str>]>,
    /// The type aliases of builtin types, as iced's `pub type Uri = String;`
    /// in `markdown`: each path, relative to the root, and the builtin's
    /// Rust name, in path order.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    builtins: Box<[(Box<str>, Box<str>)]>,
    /// The re-exported enum variants, as `pub use Alignment::Center;`:
    /// each path, relative to the root, and the variant's path through one
    /// of the facade's paths to its enum, in path order.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    variants: Box<[(Box<str>, Box<str>)]>,
    /// The crate's type aliases, as `pub type Result = std::result::Result<
    /// (), Error>;`, other than those of a builtin, in path order.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    type_aliases: Box<[TypeAlias]>,
    /// The `macro_rules!` macros the root exports, sorted by path.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    macros: Box<[Macro]>,
    /// The derive macros the root exports, as serde's `Serialize`: each
    /// path, relative to the root, sorted. A program's `#[derive(..)]`
    /// resolves a crate's derive through them.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    derives: Box<[Box<str>]>,
    /// The traits Rawr code names with their type parameters and defaults,
    /// in path order (D604).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    trait_headers: Box<[TraitHeader]>,
    /// The crate's trait impls whose types the facade names (D604).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    impls: Box<[ImplHeader]>,
    /// The root's re-exports of std items, as iced's `time::Duration`:
    /// each path, relative to the root, and the std path it names
    /// (`std::time::Duration`), in path order (`std_reexports`).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    std_reexports: Box<[(Box<str>, Box<str>)]>,
    /// The modules the root reaches through another of its paths, as
    /// iced_renderer's `pub use iced_wgpu as wgpu;` reaches iced_wgpu: each
    /// path, relative to the root, and the path it re-exports, in path
    /// order. The types and items below each such path are held once,
    /// below the path it re-exports (D1206.2); a runner's plan adds the
    /// modules it finds held twice (`Plan::runner`).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    reexports: Box<[(Box<str>, Box<str>)]>,
    /// The impls of another crate's types this crate writes, each held
    /// once under its own segment (`contribution::segment`), in segment
    /// order (D1209.2-3).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    extensions: Box<[Extension]>,
    /// The types the table declares at a path into a crate another table
    /// holds and declares too, as a crate's `pub use other::Thing;`
    /// declares `Thing`, in identity order. A table that names one
    /// resolves it through the table that holds its crate (`Resolution`,
    /// D1207.1).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    foreign: Box<[[u8; 32]]>,
    /// The types the table declares of a crate no table holds, the
    /// sysroot's, in identity order: a table that names one resolves it
    /// through the first that declares it (`Resolution`, D1211.6).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    shared: Box<[[u8; 32]]>,
    /// The package that builds the crate a table under its segment holds,
    /// from its unit, which the runner depends on when it writes a path
    /// through the segment (D1211.1, D1211.3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    package: Option<Package>,
}

/// The package that builds a crate, as Cargo records it: its name, its
/// version and its source (`registry+…`, `git+…`, `path+file://…`).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Package {
    name: Box<str>,
    version: Box<str>,
    source: Box<str>,
}

impl Package {
    #[must_use]
    pub fn new(name: Box<str>, version: Box<str>, source: Box<str>) -> Self {
        Self {
            name,
            version,
            source,
        }
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }
}

/// A segment of a facade's impls for another crate's type: the segment,
/// relative to the root, the identity of the type its items extend, and
/// the type's role in the impl, its self type or an argument (D1209.2,
/// D1210.2).
pub type Extension = (Box<str>, [u8; 32], rawr_import_vocabulary::surface::Role);

/// A trait Rawr code names (D604): its path, relative to the root, its
/// identity, and its type parameters other than `Self` with their
/// defaults, as `Widget<Message, Theme = crate::Theme, Renderer =
/// crate::Renderer>` has.
#[derive(Clone, Deserialize, Serialize)]
pub struct TraitHeader {
    path: Box<str>,
    #[serde(with = "rawr_import_vocabulary::hex")]
    identity: [u8; 32],
    parameters: Box<[Box<str>]>,
    defaults: Box<[Option<Type>]>,
    /// The callable that fills the trait through its one impl for every
    /// callable, a [`Type::Callable`] (#1981).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    call: Option<Type>,
    /// Its methods' opaque outputs, as the runner's impl of it for a
    /// program's type gives a value of one through a box (#2013).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outputs: Option<representability::signature::Outputs>,
    /// The names of its associated types.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    associated: Box<[Box<str>]>,
    /// The std traits each associated type's declaration bounds it by,
    /// by name (`headers::TraitHeader::associated_bounds`).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    associated_bounds: crate::surface::headers::AssociatedBounds,
    /// Each trait rustc elaborates as its supertrait, by its path.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    supertraits: Box<[Box<str>]>,
    /// The mutability of each impl of it for a reference whose associated
    /// types are the referent's (`headers::TraitHeader::reference_forwards`).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    reference_forwards: Box<[bool]>,
    /// The names of every associated function it declares, when the graph
    /// held them all (`headers::TraitHeader::methods`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    methods: Option<Box<[Box<str>]>>,
    /// The types its own crate implements it for, when they were read
    /// whole (`Implementors`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    implementors: Option<Implementors>,
}

/// The types a crate trait's own crate implements it for, by identity: the
/// nominal type each of its impls' self types names through any
/// references, sorted, and whether one impl's self type is a parameter or
/// a projection, which may be any type. Every impl of the crate is
/// counted, so a type not listed has no impl of the trait in the trait's
/// crate unless `blanket`. An impl in the type's own crate is the type's
/// to list (`TypeDefinition::implemented`), and a trait with type
/// parameters may also have one in a third crate that names a type of its
/// own as an argument, which neither list covers (D1190).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Implementors {
    types: Box<[[u8; 32]]>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    blanket: bool,
}

impl Implementors {
    /// The types of `types`, sorted, each once, and whether an impl may be
    /// for any type.
    #[must_use]
    pub fn new(mut types: Vec<[u8; 32]>, blanket: bool) -> Self {
        types.sort_unstable();
        types.dedup();
        Self {
            types: types.into_boxed_slice(),
            blanket,
        }
    }

    /// The identities of the nominal types the trait's crate implements it
    /// for, sorted.
    #[must_use]
    pub fn types(&self) -> &[[u8; 32]] {
        &self.types
    }

    /// Whether one of the crate's impls is for a parameter or a projection,
    /// which may be any type.
    #[must_use]
    pub const fn blanket(&self) -> bool {
        self.blanket
    }
}

impl TraitHeader {
    /// The types the trait's own crate implements it for, or `None` when
    /// they were not read whole (D1190).
    #[must_use]
    pub fn implementors(&self) -> Option<&Implementors> {
        self.implementors.as_ref()
    }
    /// The sorted names of every associated function the trait declares,
    /// as `size` of iced's `Widget`: `None` when the list may be
    /// incomplete (D1190).
    #[must_use]
    pub fn methods(&self) -> Option<&[Box<str>]> {
        self.methods.as_deref()
    }
    /// The mutability of each impl of the trait for `&T` (`false`) or
    /// `&mut T` (`true`) whose associated types are each `T`'s, as iced's
    /// `impl<T: Program> Program for &T` gives `type State = T::State`.
    #[must_use]
    pub fn reference_forwards(&self) -> &[bool] {
        &self.reference_forwards
    }
    /// Each trait rustc elaborates as its supertrait, through the
    /// supertraits' own, by its path, as `core::fmt::Debug` of iced_core's
    /// `trait Window: HasWindowHandle + HasDisplayHandle + Debug`.
    pub fn supertraits(&self) -> impl ExactSizeIterator<Item = &str> {
        self.supertraits.iter().map(AsRef::as_ref)
    }
    /// The names of its associated types, as `Class` of iced's
    /// `container::Catalog`.
    pub fn associated(&self) -> impl ExactSizeIterator<Item = &str> {
        self.associated.iter().map(AsRef::as_ref)
    }
    /// The std traits each associated type's declaration bounds it by, by
    /// name, as `State` of a canvas program's `type State: Default`.
    pub fn associated_bounds(&self) -> impl ExactSizeIterator<Item = (&str, &[Box<str>])> {
        self.associated_bounds
            .iter()
            .map(|(name, traits)| (name.as_ref(), traits.as_ref()))
    }
    /// The trait's path, relative to the root.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }
    /// The trait's identity.
    #[must_use]
    pub const fn identity(&self) -> &[u8; 32] {
        &self.identity
    }
    /// Its type parameters other than `Self`, in order.
    pub fn parameters(&self) -> impl ExactSizeIterator<Item = &str> {
        self.parameters.iter().map(AsRef::as_ref)
    }
    /// Each parameter's default, by position.
    #[must_use]
    pub fn defaults(&self) -> &[Option<Type>] {
        &self.defaults
    }
    /// The callable a program's function or closure fills the trait as,
    /// when the crate implements the trait for every callable of one
    /// signature, as iced's `Highlighter` for `Fn(Input, &Theme) ->
    /// Style`.
    #[must_use]
    pub const fn call(&self) -> Option<&Type> {
        self.call.as_ref()
    }
    /// Its methods' opaque outputs, when some method gives one
    /// (`signature::Outputs`).
    #[must_use]
    pub const fn outputs(&self) -> Option<&representability::signature::Outputs> {
        self.outputs.as_ref()
    }
}

/// One impl of a trait (D604), as `impl<W, M, T, R> Widget<M, T, R> for
/// Column<W> where W: Widget<M, T, R>`: its own type parameters, the trait
/// and its type arguments other than `Self`, the self type, the bounds of
/// its where-clauses that name a trait, and those that fix an associated
/// type.
#[derive(Clone, Deserialize, Serialize)]
pub struct ImplHeader {
    parameters: Box<[Box<str>]>,
    #[serde(with = "rawr_import_vocabulary::hex")]
    trait_identity: [u8; 32],
    arguments: Box<[Type]>,
    self_type: Type,
    bounds: Box<[ImplBound]>,
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    projections: Box<[ImplProjection]>,
    /// Each associated type the impl gives, by name, at its parameters.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    associated: Box<[(Box<str>, Type)]>,
    /// The trait's provided methods the impl leaves to the trait.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    defaulted: Box<[Box<str>]>,
}

/// A where-clause bound of an [`ImplHeader`] that fixes an associated type:
/// `<ty as Trait>::Name` is `value`, and is each case's second type where
/// `ty` is its first (`headers::ImplProjection`).
#[derive(Clone, Deserialize, Serialize)]
pub struct ImplProjection {
    ty: Type,
    value: Type,
    /// Shared by every projection of an equal list, and written once in a
    /// facade encoding (`cases`).
    #[serde(
        serialize_with = "cases::serialize_projection",
        deserialize_with = "cases::deserialize_projection"
    )]
    cases: std::sync::Arc<[(Type, Type)]>,
    /// The associated type the bound names, which an opaque type that is
    /// `ty` gives from its own bound (`signature::Projection`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    associated: Option<representability::signature::Associated>,
}

impl ImplProjection {
    /// The type whose associated type the bound names.
    #[must_use]
    pub const fn ty(&self) -> &Type {
        &self.ty
    }
    /// The type the associated type is.
    #[must_use]
    pub const fn value(&self) -> &Type {
        &self.value
    }
    /// Each type `ty` may be, with its associated type there.
    #[must_use]
    pub fn cases(&self) -> &[(Type, Type)] {
        &self.cases
    }
    /// The associated type the bound names, where it is known.
    #[must_use]
    pub fn associated(&self) -> Option<([u8; 32], &str)> {
        self.associated
            .as_ref()
            .map(|associated| (associated.trait_identity(), associated.name()))
    }
}

/// A where-clause bound of an [`ImplHeader`]: `ty: Trait<arguments>`.
#[derive(Clone, Deserialize, Serialize)]
pub struct ImplBound {
    ty: Type,
    #[serde(with = "rawr_import_vocabulary::hex")]
    trait_identity: [u8; 32],
    arguments: Box<[Type]>,
}

impl ImplHeader {
    /// The impl's own type parameters.
    pub fn parameters(&self) -> impl ExactSizeIterator<Item = &str> {
        self.parameters.iter().map(AsRef::as_ref)
    }
    /// The implemented trait's identity.
    #[must_use]
    pub const fn trait_identity(&self) -> &[u8; 32] {
        &self.trait_identity
    }
    /// The trait's type arguments other than `Self`.
    #[must_use]
    pub fn arguments(&self) -> &[Type] {
        &self.arguments
    }
    /// The type the impl is for.
    #[must_use]
    pub const fn self_type(&self) -> &Type {
        &self.self_type
    }
    /// Its where-clause bounds that name a trait.
    #[must_use]
    pub fn bounds(&self) -> &[ImplBound] {
        &self.bounds
    }
    /// Its where-clause bounds that fix an associated type.
    #[must_use]
    pub fn projections(&self) -> &[ImplProjection] {
        &self.projections
    }
    /// Each associated type the impl gives, by name, at its parameters,
    /// as `Class` of iced's `impl Catalog for Theme` is a boxed callable.
    #[must_use]
    pub fn associated(&self) -> &[(Box<str>, Type)] {
        &self.associated
    }
    /// The names of the trait's provided methods the impl leaves to the
    /// trait, whose own bodies rustc selects for its self type.
    #[must_use]
    pub fn defaulted(&self) -> &[Box<str>] {
        &self.defaulted
    }
}

impl ImplBound {
    /// The bounded type.
    #[must_use]
    pub const fn ty(&self) -> &Type {
        &self.ty
    }
    /// The bound's trait identity.
    #[must_use]
    pub const fn trait_identity(&self) -> &[u8; 32] {
        &self.trait_identity
    }
    /// The trait's type arguments other than `Self`.
    #[must_use]
    pub fn arguments(&self) -> &[Type] {
        &self.arguments
    }
}

/// One crate type alias: its path, relative to the root, its type
/// parameters with their defaults, and the type it names.
#[derive(Clone, Deserialize, Serialize)]
pub struct TypeAlias {
    path: Box<str>,
    parameters: Box<[Box<str>]>,
    /// Each parameter's default type, by position, or none when no
    /// parameter has one.
    #[serde(default)]
    defaults: Box<[Option<Type>]>,
    target: Type,
}

impl TypeAlias {
    /// The alias's path, relative to the root.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Its type parameters, in order.
    pub fn parameters(&self) -> impl ExactSizeIterator<Item = &str> {
        self.parameters.iter().map(AsRef::as_ref)
    }

    /// Each parameter's default type, by position, or none when no
    /// parameter has one.
    #[must_use]
    pub fn defaults(&self) -> &[Option<Type>] {
        &self.defaults
    }

    /// The type it names, in which each parameter is a [`Type::Parameter`].
    #[must_use]
    pub const fn target(&self) -> &Type {
        &self.target
    }

    /// Each crate type its target and defaults name.
    fn named(&self, named: &mut std::collections::BTreeSet<[u8; 32]>) {
        for ty in std::iter::once(&self.target).chain(self.defaults.iter().flatten()) {
            ty.named(named);
        }
    }

    /// Whether every crate type its target and defaults name is in
    /// `declared`.
    fn declared(&self, declared: &std::collections::BTreeSet<[u8; 32]>) -> bool {
        std::iter::once(&self.target)
            .chain(self.defaults.iter().flatten())
            .all(|ty| ty.declared(declared))
    }
}

/// One `macro_rules!` macro a dependency exports: its path below the
/// root, its definition as the crate's source writes it, and the segment
/// its `$crate` reads as after the root (`__rawr_crate_<name>_<id>`).
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Macro {
    path: Box<str>,
    source: Box<str>,
    krate: Box<str>,
}

impl Macro {
    /// The macro's path, relative to the root.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }
    /// The definition, from `macro_rules!` through the close of its body.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }
    /// The path segment `$crate` reads as after the root.
    #[must_use]
    pub fn krate(&self) -> &str {
        &self.krate
    }
}

/// The `macro_rules!` macros `graph` exports, each with its root alias,
/// sorted by root and path.
pub fn macros(graph: &crate::api::Graph) -> Result<Vec<(Box<str>, Macro)>, super::Error> {
    // The crate macros by their definitions, found once: an export's
    // target is looked up in them, never in every definition.
    let mut rules = graph
        .definitions()
        .filter_map(|definition| match definition.kind() {
            rawr_import_vocabulary::api::model::Kind::MacroRules { source, krate } => {
                Some((definition.id(), source, krate))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    rules.sort_unstable_by_key(|(id, ..)| *id);
    let mut macros = Vec::new();
    for export in graph.exports() {
        let rawr_import_vocabulary::api::ledger::Path::Imported(export) = export else {
            continue;
        };
        let Ok(found) = rules.binary_search_by(|(id, ..)| (*id).cmp(export.target())) else {
            continue;
        };
        let (_, source, krate) = rules[found];
        let key = export.key();
        macros
            .try_reserve(1)
            .map_err(|_| super::Error::Allocation)?;
        macros.push((
            copy(key.root_alias())?,
            Macro {
                path: path(key.path()),
                source: copy(source)?,
                krate: copy(krate)?,
            },
        ));
    }
    macros.sort_by(|(left_root, left), (right_root, right)| {
        left_root
            .cmp(right_root)
            .then_with(|| left.path.cmp(&right.path))
    });
    macros.dedup_by(|(left_root, left), (right_root, right)| {
        left_root == right_root && left.path == right.path
    });
    Ok(macros)
}

/// A derive macro a crate exports, as serde's `Serialize`.
#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Derive {
    /// The crate's root alias (`serde`).
    pub root: Box<str>,
    /// The path under that root (`Serialize`).
    pub path: Box<str>,
}

/// The derive macros `graph` exports, sorted by root and path. A derive's
/// crate is a proc macro, so its export has no definition: the extraction
/// rejects it as a public path of the derive-macro kind.
pub fn derives(graph: &crate::api::Graph) -> Result<Vec<Derive>, super::Error> {
    let mut derives = Vec::new();
    for export in graph.exports() {
        let rawr_import_vocabulary::api::ledger::Path::Rejected {
            key,
            reason:
                rawr_import_vocabulary::api::ledger::Reason::UnsupportedPublicPath { compiler_kind },
            ..
        } = export
        else {
            continue;
        };
        if key.namespace() != rawr_import_vocabulary::api::identity::Namespace::Macro
            || compiler_kind.as_ref() != rawr_import_vocabulary::api::ledger::DERIVE_MACRO
        {
            continue;
        }
        derives
            .try_reserve(1)
            .map_err(|_| super::Error::Allocation)?;
        derives.push(Derive {
            root: copy(key.root_alias())?,
            path: path(key.path()),
        });
    }
    derives.sort_unstable();
    derives.dedup();
    Ok(derives)
}

/// A path at which a crate's module is reached that is not the path the
/// module is kept at, as `pub use iced_core as core;` reaches iced_core's
/// root (D1206.2).
#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ModuleReexport {
    /// The crate's root alias (`iced_widget`).
    pub root: Box<str>,
    /// The path under that root the module is reached at again (`core`).
    pub path: Box<str>,
    /// The path under that root the module is kept at, empty for the root
    /// itself, or, when another root alias keeps it, that alias and the
    /// path under it after a leading `::`, as Rust names an extern crate
    /// (`::iced_core`).
    pub to: Box<str>,
}

/// The modules `graph`'s crates reach again, each beside the path it is
/// kept at, sorted by root and path.
pub fn module_reexports(graph: &crate::api::Graph) -> Result<Vec<ModuleReexport>, super::Error> {
    let aliases = graph.module_aliases();
    let mut reexports = Vec::new();
    reexports
        .try_reserve_exact(aliases.len())
        .map_err(|_| super::Error::Allocation)?;
    // What lies below a crate's re-export of a std module is std's, as
    // nom's `lib::std::collections::binary_heap` is std's
    // `collections::binary_heap`: the crate's table holds the re-export,
    // never modules of the sysroot below it (D1211.6).
    let std = std_reexports(graph)?;
    for alias in aliases.into_iter().filter(|alias| {
        !below_std(
            &std,
            &alias.root_alias,
            &path(alias.path.iter().map(AsRef::as_ref)),
        )
    }) {
        let to = if alias.to_root == alias.root_alias {
            path(alias.to.iter().map(AsRef::as_ref))
        } else {
            let mut to = format!("::{}", alias.to_root);
            for segment in &alias.to {
                to.push_str("::");
                to.push_str(segment);
            }
            to.into_boxed_str()
        };
        reexports.push(ModuleReexport {
            root: alias.root_alias,
            path: path(alias.path.iter().map(AsRef::as_ref)),
            to,
        });
    }
    reexports.sort_unstable();
    reexports.dedup();
    Ok(reexports)
}

/// A crate's re-export of an item of the standard library, as iced's
/// `time::Duration` is `core::time::Duration`.
#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct StdReexport {
    /// The crate's root alias (`iced`).
    pub root: Box<str>,
    /// The path under that root (`time::Duration`).
    pub path: Box<str>,
    /// The std path the item has (`std::time::Duration`).
    pub std: Box<str>,
}

/// The paths at which `graph`'s crates re-export an item of the standard
/// library, sorted by root and path. A re-export is the item it names, so
/// Rawr resolves the path as that item's std path.
pub fn std_reexports(graph: &crate::api::Graph) -> Result<Vec<StdReexport>, super::Error> {
    let mut sysroot = graph
        .definitions()
        .filter(|definition| {
            matches!(
                definition.kind(),
                rawr_import_vocabulary::api::model::Kind::Sysroot { .. }
            )
        })
        .map(|definition| (definition.id(), definition))
        .collect::<Vec<_>>();
    sysroot.sort_unstable_by(|left, right| left.0.cmp(right.0));
    let mut reexports = Vec::new();
    for export in graph.exports() {
        let rawr_import_vocabulary::api::ledger::Path::Imported(export) = export else {
            continue;
        };
        let Ok(index) = sysroot.binary_search_by(|(id, _)| (*id).cmp(export.target())) else {
            continue;
        };
        // std re-exports `core` and `alloc` at the same paths, so the path
        // a program writes is under `std`.
        let mut segments = sysroot[index].1.display_path();
        let Some(_) = segments
            .next()
            .filter(|root| matches!(*root, "std" | "core" | "alloc"))
        else {
            continue;
        };
        let mut std = String::from("std");
        for segment in segments {
            std.push_str("::");
            std.push_str(segment);
        }
        // A re-exported variant, as serde's `__private::Ok` is, is its
        // enum's: `std::result::Result::Ok`.
        if let Some(variant) = export.variant() {
            std.push_str("::");
            std.push_str(variant);
        }
        let std = std.into_boxed_str();
        let key = export.key();
        reexports
            .try_reserve(1)
            .map_err(|_| super::Error::Allocation)?;
        reexports.push(StdReexport {
            root: copy(key.root_alias())?,
            path: path(key.path()),
            std,
        });
    }
    reexports.sort_unstable();
    reexports.dedup();
    Ok(outermost(reexports))
}

/// `reexports`, sorted, without each below another of the same root, as
/// nom's `lib::std::collections::binary_heap` below
/// `lib::std::collections`: that one reaches it, at std's own path
/// (D1211.6).
fn outermost(reexports: Vec<StdReexport>) -> Vec<StdReexport> {
    let below = reexports
        .iter()
        .map(|reexport| below_std(&reexports, &reexport.root, &reexport.path))
        .collect::<Vec<_>>();
    reexports
        .into_iter()
        .zip(below)
        .filter_map(|(reexport, below)| (!below).then_some(reexport))
        .collect()
}

/// Whether `path` under `root` lies strictly below one of `reexports`, a
/// crate's re-export of a std item or module, which reaches all of it.
fn below_std(reexports: &[StdReexport], root: &str, path: &str) -> bool {
    path.match_indices("::").any(|(end, _)| {
        let prefix = &path[..end];
        reexports
            .binary_search_by(|reexport| (&*reexport.root, &*reexport.path).cmp(&(root, prefix)))
            .is_ok()
    })
}

/// One imported nominal definition and complete admitted shape at one of
/// its paths. The paths a crate's type is reached at share its body, as
/// an [`Item`]'s do.
#[derive(Clone, Deserialize, Serialize)]
pub struct TypeDefinition {
    path: Box<str>,
    body: std::sync::Arc<TypeBody>,
}

/// A type definition apart from its path.
#[derive(Deserialize, Serialize)]
struct TypeBody {
    #[serde(with = "rawr_import_vocabulary::hex")]
    identity: [u8; 32],
    parameters: Box<[Box<str>]>,
    /// Each parameter's default type, by position.
    #[serde(default)]
    defaults: Box<[Option<Type>]>,
    copy: bool,
    default: bool,
    debug: bool,
    clone: bool,
    /// Whether the native type implements `PartialEq`, `Eq` and `Hash`.
    #[serde(default)]
    partial_eq: bool,
    #[serde(default)]
    eq: bool,
    #[serde(default)]
    hash: bool,
    /// Whether the native type implements `PartialOrd` and `Ord`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    partial_ord: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ord: bool,
    /// How many lifetime parameters the native type declares (D558 tier 1).
    #[serde(default, skip_serializing_if = "is_zero")]
    lifetimes: u32,
    /// Whether the native type is covariant in each of its lifetimes, so
    /// its value at `'static` is one at a shorter lifetime (rustc's
    /// variance).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    covariant: bool,
    /// The positions, among its type parameters, of those a field's boxed
    /// callable gives, as `view: Box<dyn Fn(&D) -> W>` gives `W` of iced's
    /// `Lazy<'a, W, D>`: a script closure gives them at `'static`.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    given: Box<[u32]>,
    /// Whether the crate implements `Iterator` for the native type.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    iterator: bool,
    /// The `Output` of the crate's `impl Future` for the native type, over
    /// its parameters: what `.await` on a value of it gives (#2132).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    future: Option<Type>,
    /// The same `Output` as the bridge converts it, over the positions of
    /// the type's parameters: the runner makes the core's future of a value
    /// of the type from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    future_source: Option<representability::convert::Type>,
    /// Whether the crate implements `std::error::Error` for the native
    /// type (#1451).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    error: bool,
    /// Whether the type is the opaque `impl Trait` a function gives, which
    /// Rust code can't write (`rawr_import_vocabulary::surface::opaque`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    opaque: bool,
    /// The associated types an opaque type binds, each with the position
    /// of the parameter that is its value (`representability::signature::
    /// Opaque`): a call reads `P::State` from the `P` it fills.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    associated: Box<[(representability::signature::Associated, u32)]>,
    /// rustc's layout of a struct, for a cycle of body statics of it
    /// (D865).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layout: Option<rawr_import_vocabulary::api::model::Layout>,
    /// How many type arguments Rust code may write that the type drops, as
    /// `canvas::Geometry<Renderer>` writes the defaulted parameter of an
    /// alias whose type names none (`structure::Plan::dropped`).
    #[serde(default, skip_serializing_if = "is_zero")]
    dropped: u32,
    /// rustc's `type_name` of the type an alias that is its only name
    /// names (`structure::Plan::spelled`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spelled: Option<Box<str>>,
    /// The names of the type's public inherent items, which a check knows
    /// though no level read an item of one: a call of one is a miss, never
    /// a trait's item of the name (D1127.2).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    inherent: Box<[Box<str>]>,
    /// The traits the type's own crate implements for it, when its impls
    /// that name it were read whole (`implemented::Implemented`, D1190).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    implemented: Option<representability::implemented::Implemented>,
    shape: Shape,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// Closed imported nominal shape.
#[derive(Deserialize, Serialize)]
pub enum Shape {
    /// Struct form, constructor, and fields.
    Struct {
        form: Form,
        constructor: Option<rawr_identity::Selector>,
        fields: Box<[Field]>,
        constructible: bool,
        /// The first public field rawr can't hold, which a literal names.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unsupported: Option<Unsupported>,
        /// The names of the private fields whose type rawr holds no value
        /// of: a program that names one gets E0616 (D1193.1).
        #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
        withheld: Box<[Box<str>]>,
    },
    /// Enum variants in declaration order.
    Enum {
        variants: Box<[Variant]>,
        /// The enum is `#[non_exhaustive]`: a pattern outside its crate
        /// covers it only with a wildcard.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        non_exhaustive: bool,
    },
}

/// Closed nominal field grammar.
#[derive(Clone, Copy, Deserialize, Serialize)]
pub enum Form {
    /// No fields.
    Unit,
    /// Positional fields.
    Tuple,
    /// Named fields.
    Record,
}

/// One structural field, public or private (D1193.1): its name, its type,
/// its selector, who may name it, and the family its place is lent under.
#[derive(Deserialize, Serialize)]
pub struct Field {
    name: Box<str>,
    ty: Type,
    selector: rawr_identity::Selector,
    #[serde(default, skip_serializing_if = "FieldVisibility::is_public")]
    visibility: FieldVisibility,
    #[serde(default, skip_serializing_if = "Family::is_fixed")]
    family: Family,
}

/// Who may name a struct's field (D1193.1): a program only a public one,
/// and a body of the struct's own crate run from source any.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum FieldVisibility {
    /// `pub`.
    #[default]
    Public,
    /// Restricted to the field's crate or a module of it.
    Private,
}

impl FieldVisibility {
    /// Whether it is `pub`, which a plan leaves out.
    pub const fn is_public(&self) -> bool {
        matches!(self, Self::Public)
    }
}

pub use representability::structure::Family;

/// One compiler-visible enum variant.
#[derive(Deserialize, Serialize)]
pub struct Variant {
    name: Box<str>,
    fields: Box<[Field]>,
    constructible: bool,
    selector: rawr_identity::Selector,
    /// The first public field rawr can't hold, which a literal names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unsupported: Option<Unsupported>,
}

/// A public field whose type rawr can't hold, as the crate writes it.
#[derive(Clone, Deserialize, Serialize)]
pub struct Unsupported {
    field: Box<str>,
    ty: Box<str>,
}

impl Unsupported {
    /// The field's name.
    pub fn field(&self) -> &str {
        &self.field
    }
    /// The field's type, as the crate writes it.
    pub fn ty(&self) -> &str {
        &self.ty
    }
}

fn unsupported(
    plan: Option<&rawr_import_vocabulary::classify::representability::structure::Unsupported>,
) -> Option<Unsupported> {
    plan.map(|plan| Unsupported {
        field: plan.field().into(),
        ty: plan.ty().into(),
    })
}

/// One exact imported item overload at one of its paths. The paths a
/// crate's item is reached at, through each re-export of it, share its
/// body: the plan holds it once (`table`), and a runner converts it once.
#[derive(Clone, Deserialize, Serialize)]
pub struct Item {
    path: Box<str>,
    body: std::sync::Arc<ItemBody>,
}

/// The body the items at each path to one crate item share
/// ([`Item::body`]): two are equal when they are one body.
#[derive(Clone, Copy)]
pub struct Body<'a>(&'a ItemBody);

impl PartialEq for Body<'_> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}

impl Eq for Body<'_> {}

impl std::hash::Hash for Body<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::ptr::hash(self.0, state);
    }
}

/// An item overload apart from its path.
#[derive(Deserialize, Serialize)]
struct ItemBody {
    kind: ItemKind,
    selector: rawr_identity::Selector,
    signature: Signature,
    /// The signature of the item's form that a value fills, where it takes
    /// a callable through a crate's trait over `Fn` the crate also
    /// implements for a type of its own (`callable::Item::values`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    values: Option<Signature>,
    /// The trait's own method the item is an instance of, when the trait
    /// declares it (`classify::Outcome::member`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    member: Option<rawr_identity::Definition>,
    /// The trait whose impl the item is a member of, when it is a trait
    /// impl's (`classify::Outcome::trait_of`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trait_of: Option<rawr_identity::Definition>,
    /// That trait's path when std declares it
    /// (`classify::Outcome::std_trait`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    std_trait: Option<Box<str>>,
}

/// Which of the opaque types that items at `path` give `identity` is, in
/// the order the items are (`opaque::inherent_owner`).
fn opaque_sibling(items: &[Item], path: &str, identity: &[u8; 32]) -> usize {
    let mut given = Vec::new();
    for item in items.iter().filter(|item| *item.path == *path) {
        if let Type::Nominal { identity, .. } = &item.body.signature.output
            && !given.contains(&identity)
        {
            given.push(identity);
        }
    }
    given
        .iter()
        .position(|given| *given == identity)
        .unwrap_or_default()
}

/// Closed static item family.
#[derive(Clone, Copy, Deserialize, Serialize)]
pub enum ItemKind {
    /// Free function.
    Function,
    /// Associated function.
    AssociatedFunction,
    /// Owned receiver method.
    OwnedMethod,
    /// Shared receiver method.
    SharedMethod,
    /// Mutable receiver method.
    MutableMethod,
    /// Free constant.
    Constant,
    /// Associated constant.
    AssociatedConstant,
}

/// Exact generic parameters, inputs, and output for one item.
#[derive(Deserialize, Serialize)]
pub struct Signature {
    parameters: Box<[Box<str>]>,
    /// The derivable std traits each parameter's bounds name, by position:
    /// what a script type that fills it must implement (review 3).
    bounds: Bounds,
    inputs: Box<[Type]>,
    output: Type,
    /// What its bounds tie between its type parameters
    /// (`representability::signature::Relation`).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    relations: Box<[Relation]>,
    /// How the item's borrow guard output is reached, when the Rust output
    /// is one (`representability::signature::Guard`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    guard: Option<representability::signature::Guard>,
    /// How the output borrows what the call takes, when it does
    /// (`rawr_identity::signature::Scope`, D558 tier 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<rawr_identity::signature::Scope>,
    /// The inputs, by position, whose borrows the output keeps with the
    /// receiver (`representability::signature::Signature::lends`), as
    /// iced's `overlay` keeps its `&'b mut Tree` (#2698).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    lends: Box<[u32]>,
    /// Its callable parameters take a script function as a slot (D594).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    crossing: bool,
    /// The inputs, by position, that only a script function's own slot
    /// fills: a function pointer input, as `produce(f: fn() -> i64)`
    /// takes, which no closure Rawr makes coerces to.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    slotted: Box<[u32]>,
    /// The receiver's type a method's impl fixes, when one of its arguments
    /// holds the impl's own parameter, as `impl<T> Task<Option<T>>` fixes
    /// `Task<Option<T>>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    instance: Option<Type>,
    /// The associated types each opaque type the output names binds
    /// (`representability::signature::Opaque`), which its declaration
    /// carries.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    opaques: Box<[representability::signature::Opaque]>,
    /// The parameters among `parameters` that are const lengths, as `N`
    /// of `with_children<const N: usize>([Slot; N])`: a call's argument
    /// gives each, never a type (#1330).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    lengths: Box<[Box<str>]>,
    /// How rustc spells each parameter among `parameters` that Rawr names,
    /// as `impl Into<Size>` or `<S as Future>::Output`, by its name: what
    /// a message shows (`representability::signature::Parameter::renamed`).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    shown: Shown,
    /// The parameters a method's receiver's type arguments give, in their
    /// order, by the impl's names for them, which may not be the type's:
    /// `impl<T> Trait for Wrapper<T>` calls `T` what `struct Wrapper<B>`
    /// calls `B`. Empty for an item with no receiver, or one whose impl
    /// fixes its receiver's type (`instance`).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    receiver: Box<[Box<str>]>,
}

/// How rustc spells each parameter Rawr names, by its name.
type Shown = Box<[(Box<str>, Box<str>)]>;

/// A bound `R: Trait<A..>` and the trait's implementations Rawr can name:
/// an argument that fills `R` with one case's self type gives `A..` that
/// case's trait arguments.
#[derive(Deserialize, Serialize)]
pub struct Relation {
    parameter: Box<str>,
    arguments: Box<[Type]>,
    /// Shared by every relation of an equal list, and written once in a
    /// facade encoding (`cases`).
    #[serde(
        serialize_with = "cases::serialize_relation",
        deserialize_with = "cases::deserialize_relation"
    )]
    cases: std::sync::Arc<[Case]>,
    /// The bound's trait, by its definition identity, whose impl headers
    /// may fix what no case does (D604).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "rawr_import_vocabulary::hex::option"
    )]
    trait_identity: Option<[u8; 32]>,
    /// The associated type a projection's parameter stands for, which an
    /// opaque type that fills the bound parameter gives
    /// (`representability::signature::Associated`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    associated: Option<representability::signature::Associated>,
    /// The bound's trait by its std path, when std declares it, whose
    /// impls are its cases (`representability::signature::Relation`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    std_trait: Option<Box<str>>,
    /// Whether the cases are every impl of the trait for the bound's
    /// arguments (`representability::signature::Relation`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    exhaustive: bool,
}

/// One implementation of a [`Relation`]'s trait, its impl parameters
/// [`Type::Variable`]s.
#[derive(Deserialize, Serialize)]
pub struct Case {
    this: Type,
    arguments: Box<[Type]>,
    /// The implementation's bounds that fix an associated type
    /// (`signature::Projection`): each the type, the value, and the cases.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    projections: Box<[ImplProjection]>,
}

impl Relation {
    /// The type parameter the bound is on.
    pub fn parameter(&self) -> &str {
        &self.parameter
    }
    /// The trait's arguments in the item's terms.
    pub const fn arguments(&self) -> &[Type] {
        &self.arguments
    }
    /// The trait's implementations.
    pub fn cases(&self) -> &[Case] {
        &self.cases
    }
    /// The bound's trait, by its definition identity, when known.
    pub const fn trait_identity(&self) -> Option<[u8; 32]> {
        self.trait_identity
    }
    /// The associated type a projection's parameter stands for, by its
    /// trait's definition identity and its name.
    pub fn associated(&self) -> Option<([u8; 32], &str)> {
        self.associated
            .as_ref()
            .map(|associated| (associated.trait_identity(), associated.name()))
    }
    /// The bound's trait by its std path, when std declares it.
    pub fn std_trait(&self) -> Option<&str> {
        self.std_trait.as_deref()
    }
    /// Whether the cases are every impl of the trait for the bound's
    /// arguments.
    pub const fn is_exhaustive(&self) -> bool {
        self.exhaustive
    }
}

impl Case {
    /// The implementation's self type.
    pub const fn this(&self) -> &Type {
        &self.this
    }
    /// The implementation's trait arguments.
    pub const fn arguments(&self) -> &[Type] {
        &self.arguments
    }
    /// The implementation's bounds that fix an associated type.
    pub const fn projections(&self) -> &[ImplProjection] {
        &self.projections
    }
}

/// Closed Rawr compiler type reference vocabulary.
#[derive(Clone, Deserialize, Serialize)]
pub enum Type {
    /// Unit.
    Unit,
    /// A function's output `!`, which never gives a value.
    Never,
    /// Boolean.
    Bool,
    /// Character.
    Char,
    /// Floating-point number.
    F64,
    /// Integer.
    I64,
    /// Inclusive integer range.
    InclusiveRange,
    /// Immutable string.
    String,
    /// A `Cow<'_, str>` an item takes: the program's `Cow<str>`, apart
    /// from a `String` and a `&str`, so `From<String>`, `From<&'a str>`
    /// and `From<Cow<'a, str>>` of one type stay three forms (#1390).
    Text,
    /// core's `fmt::Arguments<'_>`, as log's `Record` takes and tracing's
    /// `impl Value for fmt::Arguments<'_>` is for: the program's
    /// `format_args!`, apart from a `String` (#1561).
    Arguments,
    /// Another Rust numeric primitive by name (`u32`, `f32`, ...).
    Primitive(Box<str>),
    /// Imported nominal type with exact semantic identity.
    Nominal {
        #[serde(with = "rawr_import_vocabulary::hex")]
        identity: [u8; 32],
        arguments: Box<[Type]>,
    },
    /// Direct compile-time imported function item with no runtime value.
    FunctionItem { input: Box<Type>, output: Box<Type> },
    /// Declared generic parameter by exact name.
    Parameter(Box<str>),
    /// A const generic argument's value among a nominal type's
    /// arguments, as `3` of `Buf<3>`.
    Constant(Box<str>),
    /// Rust's `Option<T>`, a Rawr `Option`.
    Option(Box<Type>),
    /// Rust's `Result<T, E>`, a Rawr `Result`.
    Result(Box<Type>, Box<Type>),
    /// An output `Vec<T>`, a Rawr `Vec`.
    Array(Box<Type>),
    /// A slice `[T]`, whose elements a call copies: a Rawr `[T]`.
    Slice(Box<Type>),
    /// Rust's array `[T; length]`, a Rawr array of that length, as a
    /// relation's case `From<[u16; 2]>` takes.
    FixedArray { element: Box<Type>, length: u32 },
    /// Rust's array `[T; N]` of the item's const parameter `N`, by name: a
    /// Rawr array whose length the call's argument gives `N` (#1330).
    ConstArray {
        element: Box<Type>,
        length: Box<str>,
    },
    /// An output tuple, a Rawr tuple.
    Tuple(Box<[Type]>),
    /// Rust's `Range<T>` of a float, a Rawr `Range<f64>` value.
    Range(Box<Type>),
    /// An implementation's own type parameter in a [`Case`].
    Variable(u32),
    /// A script closure a generic item's `F: FnOnce` parameter takes, of
    /// one input (a tuple of several, or unit) and one output (D513.7 b).
    Callable { input: Box<Type>, output: Box<Type> },
    /// A crate's trait object behind a pointer, of the trait `identity` at
    /// its type `arguments` (D872). The last `bound.len()` arguments are the
    /// associated types it binds, by those names (D1142.4), and `auto` the
    /// auto traits it names after its trait, as `Send` of `BoxStream`.
    Object {
        pointer: rawr_identity::object::Pointer,
        #[serde(with = "rawr_import_vocabulary::hex")]
        identity: [u8; 32],
        arguments: Box<[Type]>,
        #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
        bound: Box<[Box<str>]>,
        #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
        auto: Box<[rawr_identity::object::Auto]>,
    },
    /// An input `&T` or `&mut T` the call leases from the value's slot
    /// (D558.5).
    Reference { mutable: bool, target: Box<Type> },
    /// `<base as Trait>::name` of the trait `identity`, as an impl gives
    /// `type Editor = A::Editor` (D1197.3).
    Projection {
        base: Box<Type>,
        #[serde(with = "rawr_import_vocabulary::hex")]
        identity: [u8; 32],
        name: Box<str>,
    },
}

impl Signature {
    /// Each crate type the signature names, other than those every facade
    /// has (a future, std's types, a script closure).
    fn named(&self, named: &mut std::collections::BTreeSet<[u8; 32]>) {
        for ty in self
            .inputs
            .iter()
            .chain([&self.output])
            .chain(&self.instance)
        {
            ty.named(named);
        }
    }

    /// Whether every imported type the signature names is in `declared`.
    fn declared(&self, declared: &std::collections::BTreeSet<[u8; 32]>) -> bool {
        self.inputs.iter().all(|ty| ty.declared(declared))
            && self.output.declared(declared)
            && self
                .instance
                .as_ref()
                .is_none_or(|instance| instance.declared(declared))
    }
}

/// An opaque type a type names: its identity and the names of its
/// parameters.
type OpaqueUse = ([u8; 32], Box<[Box<str>]>);

impl Type {
    /// Each type among `opaque` this type names, with the names of its
    /// parameters: those of the item's parameters its arguments are.
    fn opaque(&self, opaque: &std::collections::BTreeSet<[u8; 32]>, found: &mut Vec<OpaqueUse>) {
        match self {
            Self::Nominal {
                identity,
                arguments,
            } => {
                if opaque.contains(identity) {
                    let names = arguments
                        .iter()
                        .enumerate()
                        .map(|(position, argument)| match argument {
                            Self::Parameter(name) => name.clone(),
                            _ => format!("T{position}").into(),
                        })
                        .collect();
                    found.push((*identity, names));
                }
                for argument in arguments.iter() {
                    argument.opaque(opaque, found);
                }
            }
            Self::Result(left, right) => {
                left.opaque(opaque, found);
                right.opaque(opaque, found);
            }
            Self::Option(element)
            | Self::Array(element)
            | Self::Slice(element)
            | Self::FixedArray { element, .. }
            | Self::ConstArray { element, .. }
            | Self::Range(element) => {
                element.opaque(opaque, found);
            }
            Self::Tuple(members)
            | Self::Object {
                arguments: members, ..
            } => {
                for member in members.iter() {
                    member.opaque(opaque, found);
                }
            }
            _ => {}
        }
    }

    fn named(&self, named: &mut std::collections::BTreeSet<[u8; 32]>) {
        match self {
            Self::Nominal {
                identity,
                arguments,
            } => {
                if !rawr_import_vocabulary::surface::identity::is_projected(identity)
                    && *identity
                        != *rawr_import_vocabulary::surface::identity::callable().as_bytes()
                {
                    named.insert(*identity);
                }
                for argument in arguments.iter() {
                    argument.named(named);
                }
            }
            Self::FunctionItem { input, output }
            | Self::Callable { input, output }
            | Self::Result(input, output) => {
                input.named(named);
                output.named(named);
            }
            Self::Option(element)
            | Self::Array(element)
            | Self::Slice(element)
            | Self::FixedArray { element, .. }
            | Self::ConstArray { element, .. }
            | Self::Range(element)
            | Self::Reference {
                target: element, ..
            } => element.named(named),
            // A trait object's trait is named by its trait header.
            Self::Tuple(members)
            | Self::Object {
                arguments: members, ..
            } => {
                for member in members.iter() {
                    member.named(named);
                }
            }
            _ => {}
        }
    }

    fn declared(&self, declared: &std::collections::BTreeSet<[u8; 32]>) -> bool {
        match self {
            Self::Nominal {
                identity,
                arguments,
            } => {
                // A boxed script closure, as `Map<Self, F, Message>` from
                // iced's `Widget::map` holds, is declared as the demand's
                // facade declares it (T417).
                (declared.contains(identity)
                    || rawr_import_vocabulary::surface::identity::is_projected(identity)
                    || *identity
                        == *rawr_import_vocabulary::surface::identity::callable().as_bytes())
                    && arguments.iter().all(|ty| ty.declared(declared))
            }
            Self::FunctionItem { input, output }
            | Self::Callable { input, output }
            | Self::Result(input, output) => input.declared(declared) && output.declared(declared),
            Self::Option(element)
            | Self::Array(element)
            | Self::Slice(element)
            | Self::FixedArray { element, .. }
            | Self::ConstArray { element, .. }
            | Self::Range(element)
            | Self::Reference {
                target: element, ..
            } => element.declared(declared),
            Self::Tuple(members)
            | Self::Object {
                arguments: members, ..
            } => members.iter().all(|ty| ty.declared(declared)),
            _ => true,
        }
    }
}

/// The API table that holds each crate, by its stable crate id
/// (`api::Graph::homes`, D1211.1-2).
#[derive(Clone, Copy)]
pub struct Homes<'g> {
    tables: &'g std::collections::HashMap<Box<str>, Option<Box<str>>>,
    defining: &'g std::collections::HashMap<[u8; 32], Box<str>>,
}

impl<'g> Homes<'g> {
    #[must_use]
    pub fn new(graph: &'g crate::api::Graph) -> Self {
        Self {
            tables: graph.homes(),
            defining: graph.defining_crates(),
        }
    }

    /// The table that holds the crate `krate`, by its stable crate id.
    #[must_use]
    pub fn get(self, krate: &str) -> Option<&'g str> {
        self.tables.get(krate)?.as_deref()
    }

    /// The stable crate id of the crate whose table holds what an outcome
    /// reads: the crate that defines its identity's definition, whatever
    /// key or path gave the outcome, as a crate's signature names a type
    /// of a crate it never re-exports (D1207.1, D1211.2); else `krate`,
    /// the outcome's own (`Outcome::krate`).
    #[must_use]
    pub fn defining<'k>(self, identity: Option<&[u8; 32]>, krate: &'k str) -> &'k str
    where
        'g: 'k,
    {
        identity
            .and_then(|identity| self.defining.get(identity))
            .map_or(krate, AsRef::as_ref)
    }

    /// Whether the table `root` may hold the type `identity`: the table of
    /// the crate that defines it, where the graph defines it (D1211.2,
    /// D1212.1).
    ///
    /// # Errors
    ///
    /// [`Unresolved::Misplaced`] when another table holds its crate.
    pub fn holds(self, root: &str, identity: &[u8; 32]) -> Result<(), Unresolved> {
        match self
            .defining
            .get(identity)
            .and_then(|krate| self.get(krate))
            .filter(|home| *home != root)
        {
            Some(home) => Err(Unresolved::Misplaced {
                identity: *identity,
                root: root.into(),
                home: home.into(),
            }),
            None => Ok(()),
        }
    }

    /// The table that holds the crate `krate`, by its stable crate id, or
    /// `None` for a crate of the sysroot no table holds (D1211.6).
    ///
    /// # Errors
    ///
    /// [`super::Error::TableHome`] when `krate` is no crate of the graph,
    /// which no table can hold.
    pub fn of(self, krate: &str) -> Result<Option<&'g str>, super::Error> {
        self.tables
            .get(krate)
            .map(Option::as_deref)
            .ok_or_else(|| super::Error::TableHome(krate.into()))
    }
}

impl Plan {
    /// Encode one classified contract into the runner's bounded facade plan.
    pub fn encode(
        contract: &crate::Contract<crate::Classified>,
    ) -> Result<Box<[u8]>, super::Error> {
        Self::encode_outcomes(contract.raw_graph(), contract.outcomes(), None)
            .map(|(bytes, _)| bytes)
    }

    pub fn encode_parts(
        graph: &crate::api::Graph,
        parts: &crate::classify::ClassifiedParts,
    ) -> Result<Box<[u8]>, super::Error> {
        Self::encode_outcomes(graph, parts.outcomes(), None).map(|(bytes, _)| bytes)
    }

    /// [`encode_parts`](Self::encode_parts), taking each outcome's
    /// contribution from `earlier` where one of the same outcome is kept,
    /// and giving each one this plan applied.
    pub fn encode_parts_from(
        graph: &crate::api::Graph,
        parts: &crate::classify::ClassifiedParts,
        earlier: &[&contribution::Contributions],
    ) -> Result<(Box<[u8]>, contribution::Contributions), super::Error> {
        let resolved = parts.resolved(graph).map_err(|_| super::Error::Encoding)?;
        let (bytes, contributions) =
            Self::encode_outcomes(graph, parts.outcomes(), Some((earlier, &resolved)))?;
        Ok((bytes, contributions.unwrap_or_default()))
    }

    /// The plan of `outcomes`. With `earlier`, and what a facade reads of
    /// each outcome by digest, an outcome whose contribution is kept there
    /// takes it, and the plan's contributions are given.
    fn encode_outcomes<'a>(
        graph: &crate::api::Graph,
        outcomes: impl ExactSizeIterator<Item = crate::classify::Outcome<'a>>,
        earlier: Option<(&[&contribution::Contributions], &[[u8; 32]])>,
    ) -> Result<(Box<[u8]>, Option<contribution::Contributions>), super::Error> {
        let mut generated = earlier.map(|_| contribution::Contributions::default());
        #[cfg(not(target_arch = "wasm32"))]
        let paths = outcomes.len();
        // Each re-exported variant: its root, its path, its enum and its
        // name, named through a path to the enum once every type is in.
        let mut variants = Vec::<contribution::Variant>::new();
        // Each trait Rawr code names: its root, its path and its identity,
        // whose header is written once every type is in (D604).
        let mut named_traits = Vec::<contribution::NamedTrait>::new();
        let mut building = Vec::<contribution::Building>::new();
        // Each item of a trait impl another crate writes, which that
        // crate's table holds (D1209.2).
        let mut moved = Vec::<contribution::Moved>::new();
        // Each case list the signatures name, converted once for all of
        // them.
        let mut converted = converted::Converted::default();
        // The table that holds each crate (D1207.1, D1209.5, D1211.2).
        let homes = Homes::new(graph);
        for (position, outcome) in outcomes.enumerate() {
            // A crate whose every item is left out still has its facade,
            // with nothing in it: the program's path into the crate finds
            // its module and says why the item can't be used yet (#1267).
            let root = outcome.export().root_alias();
            let index = match building.binary_search_by(|facade| facade.root.as_ref().cmp(root)) {
                Ok(index) => index,
                Err(index) => {
                    building
                        .try_reserve(1)
                        .map_err(|_| super::Error::Allocation)?;
                    building.insert(index, contribution::Building::new(copy(root)?));
                    index
                }
            };
            let contribution = match (earlier, &mut generated) {
                (Some((earlier, resolved)), Some(generated)) => {
                    let digest = *resolved.get(position).ok_or(super::Error::Encoding)?;
                    let kept = earlier.iter().find_map(|earlier| earlier.get(digest));
                    let contribution = match kept {
                        Some(kept) => std::sync::Arc::clone(kept),
                        None => std::sync::Arc::new(contribution::Contribution::of(
                            outcome,
                            &mut converted,
                        )?),
                    };
                    generated.keep(
                        digest,
                        std::sync::Arc::clone(&contribution),
                        outcome.export(),
                        outcome.identity().definition(),
                        kept.is_none(),
                    )?;
                    contribution
                }
                _ => std::sync::Arc::new(contribution::Contribution::of(outcome, &mut converted)?),
            };
            building[index].apply(&contribution, &mut variants, &mut named_traits, &mut moved)?;
            // A type at a path into a crate another table holds, as a
            // crate's `pub use other::Thing;` reaches it, is that table's:
            // another table naming it resolves it there (`Resolution`).
            // A type of a crate no table holds, the sysroot's, is any
            // declaring table's.
            let krate = homes.defining(
                outcome
                    .identity()
                    .definition()
                    .as_ref()
                    .map(|definition| definition.as_bytes()),
                outcome.krate(),
            );
            match homes.get(krate) {
                None => building[index].shared(&contribution),
                Some(home) if home != root => building[index].foreign(&contribution),
                Some(_) => {}
            }
        }
        // Each moved item in the table that holds its writer, once
        // whatever paths read its type (D1209.2, D1209.5, D1211.2).
        for (writer, extension, item) in moved {
            // A sysroot crate's blanket impl, as alloc's `ToString`, has
            // no table to move to (D1211.6).
            let Some(root) = homes.of(&writer)? else {
                continue;
            };
            let index = match building.binary_search_by(|facade| facade.root.as_ref().cmp(root)) {
                Ok(index) => index,
                Err(index) => {
                    building
                        .try_reserve(1)
                        .map_err(|_| super::Error::Allocation)?;
                    building.insert(index, contribution::Building::new(copy(root)?));
                    index
                }
            };
            building[index].extend(extension, item)?;
        }
        #[cfg(not(target_arch = "wasm32"))]
        crate::progress::hook::generated(
            generated
                .as_ref()
                .map_or(paths, contribution::Contributions::fresh),
        );
        let mut facades = building
            .into_iter()
            .map(contribution::Building::into_facade)
            .collect::<Vec<_>>();
        // A table under a crate's segment carries the package that builds
        // the crate, from its unit (D1211.3).
        for facade in &mut facades {
            if rawr_import_vocabulary::api::segment::named(&facade.root).is_some() {
                facade.package = graph
                    .definition_ids()
                    .chain(
                        graph
                            .implementations()
                            .map(|implementation| implementation.id()),
                    )
                    .map(rawr_import_vocabulary::api::identity::Definition::unit)
                    .find(|unit| unit.crate_segment() == *facade.root)
                    .and_then(rawr_import_vocabulary::api::identity::Unit::package)
                    .map(|package| {
                        Package::new(
                            package.name().into(),
                            package.version().into(),
                            package.source().into(),
                        )
                    });
            }
        }
        // A dependency's `macro_rules!` macros: Rawr expands their source.
        for (root, rules) in macros(graph)? {
            let index = match facades.binary_search_by(|facade| facade.root.cmp(&root)) {
                Ok(index) => index,
                Err(index) => {
                    facades
                        .try_reserve(1)
                        .map_err(|_| super::Error::Allocation)?;
                    facades.insert(
                        index,
                        Facade {
                            root,
                            types: Box::default(),
                            items: Box::default(),
                            traits: Box::default(),
                            builtins: Box::default(),
                            variants: Box::default(),
                            type_aliases: Box::default(),
                            macros: Box::default(),
                            derives: Box::default(),
                            trait_headers: Box::default(),
                            impls: Box::default(),
                            std_reexports: Box::default(),
                            reexports: Box::default(),
                            extensions: Box::default(),
                            foreign: Box::default(),
                            shared: Box::default(),
                            package: None,
                        },
                    );
                    index
                }
            };
            let facade = &mut facades[index];
            let mut list = std::mem::take(&mut facade.macros).into_vec();
            list.try_reserve(1).map_err(|_| super::Error::Allocation)?;
            list.push(rules);
            facade.macros = list.into_boxed_slice();
        }
        // A dependency's derive macros, which a program's `#[derive(..)]`
        // names.
        for Derive { root, path } in derives(graph)? {
            let index = match facades.binary_search_by(|facade| facade.root.cmp(&root)) {
                Ok(index) => index,
                Err(index) => {
                    facades
                        .try_reserve(1)
                        .map_err(|_| super::Error::Allocation)?;
                    facades.insert(
                        index,
                        Facade {
                            root,
                            types: Box::default(),
                            items: Box::default(),
                            traits: Box::default(),
                            builtins: Box::default(),
                            variants: Box::default(),
                            type_aliases: Box::default(),
                            macros: Box::default(),
                            derives: Box::default(),
                            trait_headers: Box::default(),
                            impls: Box::default(),
                            std_reexports: Box::default(),
                            reexports: Box::default(),
                            extensions: Box::default(),
                            foreign: Box::default(),
                            shared: Box::default(),
                            package: None,
                        },
                    );
                    index
                }
            };
            let facade = &mut facades[index];
            let mut list = std::mem::take(&mut facade.derives).into_vec();
            list.try_reserve(1).map_err(|_| super::Error::Allocation)?;
            list.push(path);
            facade.derives = list.into_boxed_slice();
        }
        // A crate's re-export of a std item names that item, which Rawr
        // resolves by its std path.
        for reexport in std_reexports(graph)? {
            let index = match facades.binary_search_by(|facade| facade.root.cmp(&reexport.root)) {
                Ok(index) => index,
                Err(index) => {
                    facades
                        .try_reserve(1)
                        .map_err(|_| super::Error::Allocation)?;
                    facades.insert(
                        index,
                        Facade {
                            root: reexport.root,
                            types: Box::default(),
                            items: Box::default(),
                            traits: Box::default(),
                            builtins: Box::default(),
                            variants: Box::default(),
                            type_aliases: Box::default(),
                            macros: Box::default(),
                            derives: Box::default(),
                            trait_headers: Box::default(),
                            impls: Box::default(),
                            std_reexports: Box::default(),
                            reexports: Box::default(),
                            extensions: Box::default(),
                            foreign: Box::default(),
                            shared: Box::default(),
                            package: None,
                        },
                    );
                    index
                }
            };
            let facade = &mut facades[index];
            let mut list = std::mem::take(&mut facade.std_reexports).into_vec();
            list.try_reserve(1).map_err(|_| super::Error::Allocation)?;
            list.push((reexport.path, reexport.std));
            facade.std_reexports = list.into_boxed_slice();
        }
        // A module reached again is the module at the path it is kept at,
        // which holds its entries once (D1206.2), under its own root alias
        // or another's (D1207.2): a root alias whose crate another keeps
        // has a facade of its re-exports alone.
        for alias in module_reexports(graph)? {
            let index = match facades.binary_search_by(|facade| facade.root.cmp(&alias.root)) {
                Ok(index) => index,
                Err(index) => {
                    facades
                        .try_reserve(1)
                        .map_err(|_| super::Error::Allocation)?;
                    facades.insert(index, Facade::empty(alias.root.clone()));
                    index
                }
            };
            let facade = &mut facades[index];
            let mut list = std::mem::take(&mut facade.reexports).into_vec();
            list.try_reserve(1).map_err(|_| super::Error::Allocation)?;
            list.push((alias.path, alias.to));
            facade.reexports = list.into_boxed_slice();
        }
        // An opaque `impl Trait` type a function gives is a type of its
        // own, declared beside the function (`rawr_import_vocabulary::surface::opaque`).
        let mut opaque = crate::api::opaque::identities(graph);
        // So is the opaque type a trait method's type parameter is, which
        // the function beside the trait's methods over its `Self` gives
        // (`opaque::parameter_name`).
        for facade in &facades {
            for item in facade.items.iter().filter(|item| {
                rawr_import_vocabulary::surface::member::declared(&item.path)
                    && rawr_import_vocabulary::surface::opaque::is_parameter(&item.path)
            }) {
                if let Type::Nominal { identity, .. } = &item.body.signature.output {
                    opaque.insert(*identity);
                }
            }
        }
        if !opaque.is_empty() {
            for facade in &mut facades {
                let mut types = std::mem::take(&mut facade.types).into_vec();
                // The opaque type a trait's method gives is declared beside
                // the method over the trait's `Self`, as Rawr declares it
                // (`rawr_import_vocabulary::surface::member`), and not again beside each type the
                // trait applies to, though each has the method, as iced's
                // `Widget::explain` is each widget's.
                let self_members = facade
                    .items
                    .iter()
                    .filter(|item| rawr_import_vocabulary::surface::member::declared(&item.path));
                let others = facade
                    .items
                    .iter()
                    .filter(|item| !rawr_import_vocabulary::surface::member::declared(&item.path));
                // Each path to the trait, as a crate's own path and its
                // re-export, has its self member, with the opaque type's
                // members beside it, so each path declares the type.
                for item in self_members.chain(others) {
                    let mut found = Vec::new();
                    item.body.signature.output.opaque(&opaque, &mut found);
                    let member = rawr_import_vocabulary::surface::member::declared(&item.path);
                    // A type's method gives one declared in the type's
                    // module, as `form::__rawr_opaque_Holder__items_mut`
                    // for `form::Holder::items_mut`: a type is no module.
                    let inherent = match item.path.rsplit_once("::") {
                        Some((parent, name))
                            if types
                                .iter()
                                .any(|ty| !ty.body.opaque && *ty.path == *parent) =>
                        {
                            Some((parent, name))
                        }
                        _ => None,
                    };
                    for (index, (identity, parameters)) in found.into_iter().enumerate() {
                        let owner = match inherent {
                            Some((parent, name)) => {
                                rawr_import_vocabulary::surface::opaque::inherent_owner(
                                    parent,
                                    name,
                                    opaque_sibling(&facade.items, &item.path, &identity),
                                )
                            }
                            None => item.path.to_string(),
                        };
                        let path = rawr_import_vocabulary::surface::opaque::path(&owner, index);
                        if types.iter().any(|ty| {
                            *ty.path == *path
                                || (!member
                                    && ty.body.opaque
                                    && ty.body.identity == identity
                                    && rawr_import_vocabulary::surface::member::declared(&ty.path))
                        }) {
                            continue;
                        }
                        let associated = item
                            .body
                            .signature
                            .opaques
                            .iter()
                            .find(|opaque| *opaque.definition() == identity)
                            .map(|opaque| opaque.associated().to_vec())
                            .unwrap_or_default()
                            .into_boxed_slice();
                        let parameters = rawr_import_vocabulary::surface::opaque::parameters(
                            parameters,
                            &associated,
                        );
                        let iterator = associated.iter().any(|(associated, _)| {
                            associated.trait_identity()
                                == *rawr_import_vocabulary::surface::identity::iterator().as_bytes()
                        });
                        types.try_reserve(1).map_err(|_| super::Error::Allocation)?;
                        types.push(TypeDefinition::new(
                            path.into(),
                            TypeBody {
                                identity,
                                parameters,
                                associated,
                                defaults: Box::default(),
                                copy: false,
                                default: false,
                                debug: false,
                                clone: false,
                                partial_eq: false,
                                eq: false,
                                hash: false,
                                partial_ord: false,
                                ord: false,
                                lifetimes: 0,
                                covariant: false,
                                given: Box::default(),
                                iterator,
                                future: None,
                                future_source: None,
                                error: false,
                                opaque: true,
                                layout: None,
                                dropped: 0,
                                spelled: None,
                                inherent: Box::default(),
                                implemented: None,
                                shape: Shape::Struct {
                                    form: Form::Record,
                                    constructor: None,
                                    fields: Box::default(),
                                    constructible: false,
                                    unsupported: None,
                                    withheld: Box::default(),
                                },
                            },
                        ));
                    }
                }
                facade.types = types.into_boxed_slice();
            }
        }
        // A facade resolves a type it names and another facade declares
        // through that facade, as a program module's `fn describe(version:
        // &semver::Version)` names semver's (`Resolution`). An item whose
        // signature names a type no facade declares (one the importer could
        // not model) is unavailable by itself; the rest of its facade stays.
        // A type a table holds is its defining crate's, whatever path or
        // key gave the outcome that declares it: a type declared only at
        // paths into the table of a crate that holds none of it is a type
        // none holds, never one the first declarer takes (D1211.2, D1212.1).
        for facade in &facades {
            for ty in facade.types.iter().filter(|ty| {
                facade.foreign.binary_search(&ty.body.identity).is_err()
                    && facade.shared.binary_search(&ty.body.identity).is_err()
                    && !ty.opaque()
            }) {
                homes
                    .holds(&facade.root, &ty.body.identity)
                    .map_err(|misplaced| super::Error::Tables(Box::new(misplaced)))?;
            }
        }
        let resolution = Resolution::new(&facades.iter().map(Facade::table).collect::<Vec<_>>())
            .map_err(|unresolved| super::Error::Tables(Box::new(unresolved)))?;
        for (index, facade) in facades.iter_mut().enumerate() {
            let declared = facade
                .types
                .iter()
                .map(|ty| ty.body.identity)
                .collect::<std::collections::BTreeSet<_>>();
            let resolved = declared
                .iter()
                .copied()
                .chain(
                    resolution
                        .through(index)
                        .iter()
                        .map(|(identity, _)| *identity),
                )
                .collect::<std::collections::BTreeSet<_>>();
            facade
                .types
                .sort_by(|left, right| left.path.cmp(&right.path));
            let mut items = std::mem::take(&mut facade.items).into_vec();
            items.retain(|item| item.body.signature.declared(&resolved));
            // A member of an opaque type is declared with its owner, which
            // the function or method that gives it declares: one the
            // facade leaves out, as ratatui's `Line::styled_graphemes`, has
            // no `next` either.
            items.retain(|item| {
                item.path.rsplit_once("::").is_none_or(|(owner, _)| {
                    !rawr_identity::opaque::declared(owner)
                        || facade
                            .types
                            .binary_search_by(|ty| (*ty.path).cmp(owner))
                            .is_ok()
                })
            });
            items.sort_by(|left, right| left.path.cmp(&right.path));
            facade.items = items.into_boxed_slice();
            // So is a type alias of such a type. An alias naming a type
            // another facade declares, as `pub type Updates =
            // Vec<check::Update>;` over another crate's module, resolves
            // it through that facade, as an item's signature does.
            let mut aliases = std::mem::take(&mut facade.type_aliases).into_vec();
            aliases.retain(|alias| alias.declared(&resolved));
            facade.type_aliases = aliases.into_boxed_slice();
        }
        // The trait headers and impl headers each facade's types reach,
        // which fix a type a trait's defaults leave open (D604), each
        // unit taken from an earlier plan where it reads the same.
        let mut heads = headers::Writer::new(
            graph,
            earlier.map(|(earlier, _)| earlier.iter().map(|earlier| earlier.headers()).collect()),
        );
        for facade in &mut facades {
            let declared = facade
                .types
                .iter()
                .map(|ty| ty.body.identity)
                .collect::<std::collections::BTreeSet<_>>();
            // Each opaque type's parameter count, at which an impl by its
            // bounds must write it.
            let opaque = facade
                .types
                .iter()
                .filter(|ty| ty.body.opaque)
                .map(|ty| (ty.body.identity, ty.body.parameters.len()))
                .collect::<std::collections::BTreeMap<_, _>>();
            let traits = named_traits
                .iter()
                .filter(|(root, _, _, _)| *root == facade.root)
                .map(|(_, path, identity, _)| (path.clone(), *identity))
                .collect::<Vec<_>>();
            let (mut trait_headers, impls) = heads.facade(&declared, &opaque, &traits)?;
            for header in &mut trait_headers {
                header.outputs = named_traits
                    .iter()
                    .find(|(root, _, identity, _)| {
                        *root == facade.root && *identity == header.identity
                    })
                    .and_then(|(_, _, _, outputs)| outputs.clone());
            }
            facade.trait_headers = trait_headers.into_boxed_slice();
            facade.impls = impls.into_boxed_slice();
        }
        let (headed, kept_headers) = heads.finish();
        #[cfg(not(target_arch = "wasm32"))]
        crate::progress::hook::headed(headed);
        for (root, path, identity, variant) in variants {
            let Ok(index) = facades.binary_search_by(|facade| facade.root.cmp(&root)) else {
                continue;
            };
            // A variant names its enum where the facade declares it, or
            // where another root alias keeps it, after a leading `::`
            // (D1207.2). One of an enum no facade declares is unavailable.
            let declared = |facade: &Facade| {
                facade
                    .types
                    .iter()
                    .find(|ty| ty.body.identity == identity)
                    .map(|ty| ty.path.clone())
            };
            let target = match declared(&facades[index]) {
                Some(owner) => format!("{owner}::{variant}"),
                None => match facades
                    .iter()
                    .find_map(|facade| Some((facade.root.clone(), declared(facade)?)))
                {
                    Some((root, owner)) => format!("::{root}::{owner}::{variant}"),
                    None => continue,
                },
            };
            let target = copy(&target)?;
            let facade = &mut facades[index];
            let mut named = std::mem::take(&mut facade.variants).into_vec();
            if let Err(position) =
                named.binary_search_by(|(candidate, _)| candidate.as_ref().cmp(path.as_ref()))
            {
                named.try_reserve(1).map_err(|_| super::Error::Allocation)?;
                named.insert(position, (path, target));
            }
            facade.variants = named.into_boxed_slice();
        }
        // Each path's sites, taken from an earlier plan where the path
        // reads the same.
        let sites = sites::sites(
            graph,
            earlier
                .map(|(earlier, _)| {
                    earlier
                        .iter()
                        .map(|earlier| earlier.sites())
                        .collect::<Vec<_>>()
                })
                .as_deref(),
        )?;
        #[cfg(not(target_arch = "wasm32"))]
        crate::progress::hook::sited(sites.fresh);
        let bytes = serde_json::to_vec(&Self {
            schema: SCHEMA,
            aliases: sites.aliases.into_boxed_slice(),
            sources: sites.sources.into_boxed_slice(),
            abis: sites.abis.into_boxed_slice(),
            operations: sites.operations.into_boxed_slice(),
            facades: facades.into_boxed_slice(),
        })
        .map_err(|_| super::Error::Encoding)?;
        if let Some(generated) = &mut generated {
            generated.keep_parts(
                kept_headers.unwrap_or_default(),
                sites.kept.unwrap_or_default(),
                contribution::Written {
                    headers: headed,
                    sites: sites.fresh,
                },
            );
        }
        Ok((bytes.into_boxed_slice(), generated))
    }

    /// The plan a generated runner embeds: its facades alone. A runner
    /// installs facades at every start; the alias, source, ABI and
    /// operation sites serve generation, so a runner never decodes them or
    /// rehashes their selectors. A module a facade reaches at several
    /// paths is held at one of them, which the others re-export
    /// (`Facade::runner`). It is checked as a decoded plan is.
    fn runner(&self) -> Result<Self, super::Error> {
        let plan = Self {
            schema: self.schema,
            aliases: Box::default(),
            sources: Box::default(),
            abis: Box::default(),
            operations: Box::default(),
            facades: self
                .facades
                .iter()
                .map(Facade::runner)
                .collect::<Result<_, _>>()
                .map_err(|_| super::Error::Encoding)?,
        };
        plan.validate()?;
        Ok(plan)
    }

    /// [`Plan::runner`]'s plan as JSON.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) fn runner_bytes(&self) -> Result<Vec<u8>, super::Error> {
        serde_json::to_vec(&self.runner()?).map_err(|_| super::Error::Encoding)
    }

    /// The image a generated runner embeds ([`image::Image`]): the
    /// runner's plan ([`Plan::runner`]), with every table its registry
    /// searches sorted and indexed, so a runner reads it where it lies.
    pub fn runner_image(&self) -> Result<Vec<u8>, super::Error> {
        image::write(&self.runner()?)
    }

    /// Decode one generated plan under the active importer bounds.
    pub fn decode(bytes: &[u8]) -> Result<Self, super::Error> {
        let plan: Self = serde_json::from_slice(bytes).map_err(|_| super::Error::Encoding)?;
        plan.validate()?;
        Ok(plan)
    }

    /// Iterate exact facade roots in canonical order.
    pub fn facades(&self) -> impl ExactSizeIterator<Item = &Facade> {
        self.facades.iter()
    }

    /// Iterate compiler-authenticated support-only alias sites in selector order.
    pub fn aliases(&self) -> impl ExactSizeIterator<Item = &AliasSite> {
        self.aliases.iter()
    }

    /// Iterate compiler-authenticated support-only projection source sites.
    pub fn projection_sources(&self) -> impl ExactSizeIterator<Item = &ProjectionSourceSite> {
        self.sources.iter()
    }

    /// Iterate compiler-authenticated support-only ABI sites.
    pub fn abi_sites(&self) -> impl ExactSizeIterator<Item = &AbiSite> {
        self.abis.iter()
    }

    /// Iterate compiler-authenticated support-only free-operation sites.
    pub fn operation_sites(&self) -> impl ExactSizeIterator<Item = &OperationSite> {
        self.operations.iter()
    }

    fn validate(&self) -> Result<(), super::Error> {
        if self.schema != SCHEMA
            || !self
                .facades
                .windows(2)
                .all(|pair| pair[0].root < pair[1].root)
            || !self
                .aliases
                .windows(2)
                .all(|pair| pair[0].selector < pair[1].selector)
            || !self
                .sources
                .windows(2)
                .all(|pair| pair[0].selector < pair[1].selector)
            || !self
                .abis
                .windows(2)
                .all(|pair| pair[0].selector < pair[1].selector)
            || !self
                .operations
                .windows(2)
                .all(|pair| pair[0].selector < pair[1].selector)
        {
            return Err(super::Error::Canonical);
        }
        for facade in &self.facades {
            if facade.root.is_empty()
                || !facade
                    .types
                    .windows(2)
                    .all(|pair| pair[0].path <= pair[1].path)
                || !facade
                    .items
                    .windows(2)
                    .all(|pair| pair[0].path <= pair[1].path)
                || !reexport::canonical(&facade.reexports)
            {
                return Err(super::Error::Canonical);
            }
        }
        for alias in &self.aliases {
            if alias.root.is_empty()
                || alias.path.is_empty()
                || alias.export == [0; 32]
                || alias.alias == [0; 32]
                || alias.target == [0; 32]
                || alias.selector != alias_selector(alias)
                || !alias
                    .parameters
                    .windows(2)
                    .all(|pair| pair[0].target < pair[1].target)
                || self
                    .facades
                    .iter()
                    .filter(|facade| facade.root.as_ref() == alias.root.as_ref())
                    .count()
                    != 1
            {
                return Err(super::Error::Canonical);
            }
        }
        for source in &self.sources {
            if source.root.is_empty()
                || source.path.is_empty()
                || source.export == [0; 32]
                || source.alias == [0; 32]
                || source.source == [0; 32]
                || source.namespace != Namespace::Type
                || source.shape != SourceShape::Struct
                || source.selector != projection_source_selector(source)
                || !source
                    .parameters
                    .windows(2)
                    .all(|pair| pair[0].target < pair[1].target)
                || self
                    .facades
                    .iter()
                    .filter(|facade| facade.root.as_ref() == source.root.as_ref())
                    .count()
                    != 1
            {
                return Err(super::Error::Canonical);
            }
        }
        for site in &self.abis {
            if site.root.is_empty()
                || site.path.is_empty()
                || site.namespace != Namespace::Type
                || site.export == [0; 32]
                || site.definition == [0; 32]
                || site.shape == [0; 32]
                || site.selector != abi_selector(site)
            {
                return Err(super::Error::Canonical);
            }
        }
        for site in &self.operations {
            if site.root.is_empty()
                || site.path.is_empty()
                || site.namespace != Namespace::Value
                || site.export == [0; 32]
                || site.definition == [0; 32]
                || site.shape == [0; 32]
                || site.selector != operation_selector(site)
                || !site
                    .formals
                    .windows(2)
                    .all(|pair| pair[0].index < pair[1].index)
                || site
                    .formals
                    .iter()
                    .any(|formal| formal.owner != site.definition)
            {
                return Err(super::Error::Canonical);
            }
        }
        Ok(())
    }
}

#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn iced_semantic_fixture() -> Box<[u8]> {
    let types = [
        ("Application", 2_usize, 1_u8),
        ("Element", 1, 3),
        ("Rectangle", 1, 0xb2),
        ("Result", 0, 6),
        ("Subscription", 1, 7),
        ("Task", 1, 8),
        ("Theme", 0, 9),
        ("Vector", 1, 0xb3),
    ]
    .into_iter()
    .map(|(path, parameters, identity)| {
        TypeDefinition::new(
            path.into(),
            TypeBody {
                identity: [identity; 32],
                parameters: (0..parameters)
                    .map(|parameter| format!("T{parameter}").into_boxed_str())
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
                defaults: Box::default(),
                copy: false,
                default: false,
                debug: false,
                clone: false,
                partial_eq: false,
                eq: false,
                hash: false,
                partial_ord: false,
                ord: false,
                lifetimes: 0,
                covariant: false,
                given: Box::default(),
                iterator: false,
                future: None,
                future_source: None,
                error: false,
                opaque: false,
                associated: Box::default(),
                layout: None,
                dropped: 0,
                spelled: None,
                inherent: Box::default(),
                implemented: None,
                shape: Shape::Struct {
                    form: Form::Unit,
                    constructor: None,
                    fields: Box::default(),
                    constructible: false,
                    unsupported: None,
                    withheld: Box::default(),
                },
            },
        )
    })
    .collect::<Vec<_>>()
    .into_boxed_slice();
    let mut abis = [
        fixture_abi("Color", 0),
        fixture_abi("Length", 1),
        fixture_abi("Rectangle", 2),
        fixture_abi("Vector", 3),
    ];
    abis.sort_unstable_by_key(|site| site.selector);
    assert!(abis
        .windows(2)
        .all(|pair| pair[0].selector < pair[1].selector));
    serde_json::to_vec(&Plan {
        schema: SCHEMA,
        aliases: Box::from([fixture_alias()]),
        sources: Box::from([fixture_source("Text", [0xe3; 32], [0xa3; 32], [0x22; 32])]),
        abis: Box::from(abis),
        operations: Box::from([fixture_operation()]),
        facades: Box::from([Facade {
            root: ROOT_FIXTURE.into(),
            types,
            items: Box::default(),
            traits: Box::default(),
            builtins: Box::default(),
            variants: Box::default(),
            type_aliases: Box::default(),
            macros: Box::default(),
            derives: Box::default(),
            trait_headers: Box::default(),
            impls: Box::default(),
            std_reexports: Box::default(),
            reexports: Box::default(),
            extensions: Box::default(),
            foreign: Box::default(),
            shared: Box::default(),
            package: None,
        }]),
    })
    .expect("the static iced semantic fixture encodes")
    .into_boxed_slice()
}

#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn iced_text_module_fixture(bytes: &[u8]) -> Box<[u8]> {
    let mut plan = Plan::decode(bytes).expect("the iced facade fixture decodes");
    let facade = plan
        .facades
        .iter_mut()
        .find(|facade| facade.root.as_ref() == ROOT_FIXTURE)
        .expect("the iced facade fixture retains one iced root");
    let mut types = std::mem::take(&mut facade.types).into_vec();
    {
        let (path, identity) = ("widget::label::Style", [0xf4; 32]);
        let index = types
            .binary_search_by(|definition| definition.path.as_ref().cmp(path))
            .expect_err("the module-collision fixture adds distinct child paths");
        types.insert(
            index,
            TypeDefinition::new(
                path.into(),
                TypeBody {
                    identity,
                    parameters: Box::default(),
                    defaults: Box::default(),
                    copy: false,
                    default: false,
                    debug: false,
                    clone: false,
                    partial_eq: false,
                    eq: false,
                    hash: false,
                    partial_ord: false,
                    ord: false,
                    lifetimes: 0,
                    covariant: false,
                    given: Box::default(),
                    iterator: false,
                    future: None,
                    future_source: None,
                    error: false,
                    opaque: false,
                    associated: Box::default(),
                    layout: None,
                    dropped: 0,
                    spelled: None,
                    inherent: Box::default(),
                    implemented: None,
                    shape: Shape::Struct {
                        form: Form::Unit,
                        constructor: None,
                        fields: Box::default(),
                        constructible: false,
                        unsupported: None,
                        withheld: Box::default(),
                    },
                },
            ),
        );
    }
    facade.types = types.into_boxed_slice();
    let primary = facade
        .items
        .iter_mut()
        .find(|item| item.path.as_ref() == "widget::button::primary")
        .expect("the iced fixture retains one ordinary qualified member");
    primary.path = "widget::text::primary".into();
    facade
        .items
        .sort_by(|left, right| left.path.cmp(&right.path));
    plan.validate()
        .expect("the text-module collision fixture remains canonical");
    serde_json::to_vec(&plan)
        .expect("the text-module collision fixture encodes")
        .into_boxed_slice()
}

#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn iced_projection_fixture() -> Box<[u8]> {
    let dial = TypeDefinition::new(
        "Dial".into(),
        TypeBody {
            identity: [0xd1; 32],
            parameters: Box::from([Box::<str>::from("Message")]),
            defaults: Box::default(),
            copy: false,
            default: false,
            debug: false,
            clone: false,
            partial_eq: false,
            eq: false,
            hash: false,
            partial_ord: false,
            ord: false,
            lifetimes: 0,
            covariant: false,
            given: Box::default(),
            iterator: false,
            future: None,
            future_source: None,
            error: false,
            opaque: false,
            associated: Box::default(),
            layout: None,
            dropped: 0,
            spelled: None,
            inherent: Box::default(),
            implemented: None,
            shape: Shape::Struct {
                form: Form::Unit,
                constructor: None,
                fields: Box::default(),
                constructible: false,
                unsupported: None,
                withheld: Box::default(),
            },
        },
    );
    let iced = iced_semantic_fixture();
    let iced = Plan::decode(&iced).expect("the static iced facade fixture decodes");
    let Plan {
        aliases,
        sources: _,
        abis,
        operations,
        facades,
        schema: _,
    } = iced;
    let iced = facades
        .into_vec()
        .pop()
        .expect("the static iced facade fixture has one owner");
    serde_json::to_vec(&Plan {
        schema: SCHEMA,
        aliases,
        sources: Box::from([fixture_source("Dial", [0xe4; 32], [0xa4; 32], [0xd1; 32])]),
        abis,
        operations,
        facades: Box::from([
            Facade {
                root: "dial".into(),
                types: Box::from([dial]),
                items: Box::default(),
                traits: Box::default(),
                builtins: Box::default(),
                variants: Box::default(),
                type_aliases: Box::default(),
                macros: Box::default(),
                derives: Box::default(),
                trait_headers: Box::default(),
                impls: Box::default(),
                std_reexports: Box::default(),
                reexports: Box::default(),
                extensions: Box::default(),
                foreign: Box::default(),
                shared: Box::default(),
                package: None,
            },
            iced,
        ]),
    })
    .expect("the static iced cross-facade projection fixture encodes")
    .into_boxed_slice()
}

/// A runner's two facades: `native` has a constructible unit `Source` and
/// `produce() -> Source`, and `target` has `Event<Message>`. Built from the
/// typed plan, so it is always at the current schema.
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn runner_native_fixture() -> Box<[u8]> {
    runner_fixture(false)
}

/// The runner plan a runner embeds for the native fixture whose `Source`
/// and `produce` lie in one module the root reaches at three paths:
/// `renderer::wgpu`, `wgpu` and `__rawr_crate_wgpu_0123456789abcdef`, as
/// `pub use wgpu;` and a macro's `$crate` reach a crate.
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn runner_reexported_fixture() -> Box<[u8]> {
    reexported_plan()
        .runner_bytes()
        .expect("the re-exported fixture encodes")
        .into_boxed_slice()
}

/// The full plan of [`runner_reexported_fixture`], before a runner holds
/// each module once.
#[cfg(any(test, feature = "test-fixtures"))]
fn reexported_plan() -> Plan {
    let mut plan = Plan::decode(&runner_native_fixture()).expect("the runner fixture decodes");
    let native = &mut plan.facades[0];
    let modules = [
        "renderer::wgpu",
        "wgpu",
        "__rawr_crate_wgpu_0123456789abcdef",
    ];
    let mut types = Vec::new();
    let mut items = Vec::new();
    for module in modules {
        types.extend(native.types.iter().map(|ty| TypeDefinition {
            path: format!("{module}::{}", ty.path).into(),
            body: std::sync::Arc::clone(&ty.body),
        }));
        items.extend(native.items.iter().map(|item| Item {
            path: format!("{module}::{}", item.path).into(),
            body: std::sync::Arc::clone(&item.body),
        }));
    }
    types.sort_by(|left, right| left.path.cmp(&right.path));
    items.sort_by(|left, right| left.path.cmp(&right.path));
    native.types = types.into_boxed_slice();
    native.items = items.into_boxed_slice();
    native.traits = Box::from(["renderer".into(), "renderer::wgpu".into(), "wgpu".into()]);
    plan.validate()
        .expect("the re-exported fixture is canonical");
    plan
}

/// The runner fixture with `Source` declared by `target`, so `native`'s
/// `produce` resolves through a facade after it in root order.
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn runner_foreign_fixture() -> Box<[u8]> {
    runner_fixture(true)
}

/// The runner's plan of the full plan `plan`, as JSON.
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn runner_json_fixture(plan: &[u8]) -> Box<[u8]> {
    Plan::decode(plan)
        .and_then(|plan| plan.runner_bytes())
        .expect("a runner fixture writes as a runner's plan")
        .into_boxed_slice()
}

/// The image a runner embeds for `plan`, a full plan or, with
/// `reexported`, one a runner's plan already holds as it re-exports.
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn runner_image_fixture(plan: &[u8], reexported: bool) -> Box<[u8]> {
    let plan = Plan::decode(plan).expect("a runner fixture decodes");
    if reexported {
        image::write(&plan)
    } else {
        plan.runner_image()
    }
    .expect("a runner fixture writes as an image")
    .into_boxed_slice()
}

#[cfg(any(test, feature = "test-fixtures"))]
fn runner_fixture(foreign: bool) -> Box<[u8]> {
    use rawr_identity::{Definition, Form as Selected, Selector};
    let unit =
        |path: &str, identity: [u8; 32], parameters: &[&str], constructor: Option<Selector>| {
            TypeDefinition::new(
                path.into(),
                TypeBody {
                    identity,
                    parameters: parameters.iter().map(|&name| name.into()).collect(),
                    defaults: Box::default(),
                    associated: Box::default(),
                    copy: false,
                    default: false,
                    debug: false,
                    clone: false,
                    partial_eq: false,
                    eq: false,
                    hash: false,
                    partial_ord: false,
                    ord: false,
                    lifetimes: 0,
                    covariant: false,
                    given: Box::default(),
                    iterator: false,
                    future: None,
                    future_source: None,
                    error: false,
                    opaque: false,
                    layout: None,
                    dropped: 0,
                    spelled: None,
                    inherent: Box::default(),
                    implemented: None,
                    shape: Shape::Struct {
                        form: Form::Unit,
                        constructible: constructor.is_some(),
                        unsupported: None,
                        constructor,
                        fields: Box::default(),
                        withheld: Box::default(),
                    },
                },
            )
        };
    let facade = |root: &str, types, items| Facade {
        root: root.into(),
        types,
        items,
        traits: Box::default(),
        builtins: Box::default(),
        variants: Box::default(),
        type_aliases: Box::default(),
        macros: Box::default(),
        derives: Box::default(),
        trait_headers: Box::default(),
        impls: Box::default(),
        std_reexports: Box::default(),
        reexports: Box::default(),
        extensions: Box::default(),
        foreign: Box::default(),
        shared: Box::default(),
        package: None,
    };
    let source = [11; 32];
    let produce = Item {
        path: "produce".into(),
        body: std::sync::Arc::new(ItemBody {
            kind: ItemKind::Function,
            selector: Selector::Function {
                item: Definition::authenticated([21; 32]),
            },
            signature: Signature {
                parameters: Box::default(),
                bounds: Box::default(),
                inputs: Box::default(),
                output: Type::Nominal {
                    identity: source,
                    arguments: Box::default(),
                },
                relations: Box::default(),
                guard: None,
                scope: None,
                lends: Box::default(),
                crossing: false,
                slotted: Box::default(),
                instance: None,
                opaques: Box::default(),
                lengths: Box::default(),
                shown: Box::default(),
                receiver: Box::default(),
            },
            values: None,
            member: None,
            trait_of: None,
            std_trait: None,
        }),
    };
    let plan = Plan {
        schema: SCHEMA,
        aliases: Box::default(),
        sources: Box::default(),
        abis: Box::default(),
        operations: Box::default(),
        facades: {
            let source = unit(
                "Source",
                source,
                &[],
                Some(Selector::StructConstructor(Selected::Unit)),
            );
            let event = unit("Event", [12; 32], &["Message"], None);
            let (native, target) = if foreign {
                (Box::default(), Box::from([event, source]))
            } else {
                (Box::from([source]), Box::from([event]))
            };
            Box::from([
                facade("native", native, Box::from([produce])),
                facade("target", target, Box::default()),
            ])
        },
    };
    plan.validate().expect("the runner fixture is canonical");
    serde_json::to_vec(&plan)
        .expect("the runner fixture encodes")
        .into_boxed_slice()
}

#[cfg(any(test, feature = "test-fixtures"))]
const ROOT_FIXTURE: &str = "iced";

#[cfg(any(test, feature = "test-fixtures"))]
fn fixture_alias() -> AliasSite {
    let mut alias = AliasSite {
        root: ROOT_FIXTURE.into(),
        path: "Element".into(),
        namespace: Namespace::Type,
        export: [0xe1; 32],
        alias: [0xa1; 32],
        target: [3; 32],
        parameters: Box::from([AliasParameter {
            kind: ParameterKind::Type,
            alias: 0,
            target: 0,
        }]),
        selector: [0; 32],
    };
    alias.selector = alias_selector(&alias);
    alias
}

#[cfg(any(test, feature = "test-fixtures"))]
fn fixture_source(
    path: &str,
    export: [u8; 32],
    alias: [u8; 32],
    source: [u8; 32],
) -> ProjectionSourceSite {
    let mut site = ProjectionSourceSite {
        root: if source == [0xd1; 32] {
            "dial"
        } else {
            ROOT_FIXTURE
        }
        .into(),
        path: path.into(),
        namespace: Namespace::Type,
        export,
        alias,
        source,
        shape: SourceShape::Struct,
        parameters: Box::from([
            AliasParameter {
                kind: ParameterKind::Lifetime,
                alias: 0,
                target: 0,
            },
            AliasParameter {
                kind: ParameterKind::Type,
                alias: 1,
                target: 1,
            },
        ]),
        selector: [0; 32],
    };
    site.selector = projection_source_selector(&site);
    site
}

#[cfg(any(test, feature = "test-fixtures"))]
fn fixture_abi(path: &str, index: u8) -> AbiSite {
    let mut site = AbiSite {
        root: ROOT_FIXTURE.into(),
        path: path.into(),
        namespace: Namespace::Type,
        export: [0xf0 + index; 32],
        definition: [0xb0 + index; 32],
        shape: [0xc0 + index; 32],
        selector: [0; 32],
    };
    site.selector = abi_selector(&site);
    site
}

#[cfg(any(test, feature = "test-fixtures"))]
fn fixture_operation() -> OperationSite {
    let mut site = OperationSite {
        root: ROOT_FIXTURE.into(),
        path: "widget::text".into(),
        namespace: Namespace::Value,
        export: [0xe5; 32],
        definition: [0xa5; 32],
        formals: Box::from([
            OperationParameter {
                owner: [0xa5; 32],
                index: 0,
                kind: ParameterKind::Lifetime,
            },
            OperationParameter {
                owner: [0xa5; 32],
                index: 1,
                kind: ParameterKind::Type,
            },
            OperationParameter {
                owner: [0xa5; 32],
                index: 2,
                kind: ParameterKind::Type,
            },
        ]),
        shape: [0x25; 32],
        selector: [0; 32],
    };
    site.selector = operation_selector(&site);
    site
}

/// Where each of a program's API tables resolves a crate type its items
/// name and another table declares, as rustc resolves a path into a
/// dependency through that crate: through the one table that holds the
/// type's crate (D1207.1, D1211.2). Tables link by identity, so tables
/// may name each other's types and none is built before another
/// (D1212.2). A type two tables hold and a type tables declare that none
/// holds are internal errors ([`Unresolved`]).
pub struct Resolution {
    through: Box<[Through]>,
    /// The index of the table that holds each type, by its identity.
    homes: Box<[([u8; 32], usize)]>,
}

/// The types one table resolves through others: each identity, with the
/// index of the table it resolves through.
type Through = Box<[([u8; 32], usize)]>;

/// One API table as [`Resolution`] reads it.
pub struct Table<'a> {
    /// The table's root alias.
    pub root: &'a str,
    /// The types the table declares.
    pub declared: std::collections::BTreeSet<[u8; 32]>,
    /// The types among `declared` the table declares at a path into a
    /// crate another table holds, as a crate's `pub use other::Thing;`
    /// declares `Thing` (`Facade::foreign`).
    pub foreign: std::collections::BTreeSet<[u8; 32]>,
    /// The types among `declared` any declaring table holds: an opaque
    /// type, as a function's `impl Trait` output, which each table that
    /// gives one spells from its own root, and a type of a crate no table
    /// holds, the sysroot's (`Facade::shared`). Another table resolves one
    /// through the first that declares it.
    pub shared: std::collections::BTreeSet<[u8; 32]>,
    /// The types the table's items, types, aliases and extensions name,
    /// each with the path of the first that names it (`Facade::naming`).
    pub named: std::collections::BTreeMap<[u8; 32], Box<str>>,
}

/// Why a program's API tables can't be resolved, which no crate graph
/// gives (D1211.2).
#[derive(Debug, Eq, PartialEq)]
pub enum Unresolved {
    /// A type two tables both hold, though one crate defines it.
    Owners {
        identity: [u8; 32],
        first: Box<str>,
        second: Box<str>,
    },
    /// A type a table holds whose defining crate another table holds.
    Misplaced {
        identity: [u8; 32],
        root: Box<str>,
        home: Box<str>,
    },
    /// A type a table names, at the path of the item that names it, that
    /// other tables declare, none of which holds it.
    Unowned {
        identity: [u8; 32],
        root: Box<str>,
        item: Box<str>,
    },
}

impl std::fmt::Display for Unresolved {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Owners {
                identity,
                first,
                second,
            } => write!(
                formatter,
                "API tables `{}` and `{}` both hold type {}, which one crate defines",
                table_name(first),
                table_name(second),
                Hex(identity),
            ),
            Self::Misplaced {
                identity,
                root,
                home,
            } => write!(
                formatter,
                "API table `{}` holds type {}, whose crate's table is `{}`",
                table_name(root),
                Hex(identity),
                table_name(home),
            ),
            Self::Unowned {
                identity,
                root,
                item,
            } => write!(
                formatter,
                "API table `{}` names type {} in `{}`, which other tables declare and none holds",
                table_name(root),
                Hex(identity),
                public_path(item),
            ),
        }
    }
}

/// A table's root alias as a message shows it: a crate's segment as the
/// crate's name, as `host::path::public` writes it (D1211.4).
fn table_name(root: &str) -> &str {
    rawr_import_vocabulary::api::segment::named(root).map_or(root, |named| named.name)
}

/// A path as a message shows it, from the crate whose segment it runs
/// through last, as `host::path::public` writes it (D1212.1):
/// `iced::__rawr_crate_iced_core_<id>::text::Span` is `iced_core::text::Span`.
fn public_path(path: &str) -> String {
    let segments = path.split("::").collect::<Vec<_>>();
    match segments
        .iter()
        .rposition(|segment| rawr_import_vocabulary::api::segment::named(segment).is_some())
    {
        Some(at) => std::iter::once(table_name(segments[at]))
            .chain(segments[at + 1..].iter().copied())
            .collect::<Vec<_>>()
            .join("::"),
        None => path.to_owned(),
    }
}

/// An identity written in hex.
struct Hex<'a>(&'a [u8; 32]);

impl std::fmt::Display for Hex<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl Resolution {
    /// The resolution of `tables`, each by its index.
    ///
    /// # Errors
    ///
    /// [`Unresolved`] when two tables hold one type, or a type a table
    /// names is declared by tables none of which holds it.
    pub fn new(tables: &[Table<'_>]) -> Result<Self, Unresolved> {
        // Each held type's table: the one table that holds its crate.
        let mut providers = std::collections::BTreeMap::<[u8; 32], usize>::new();
        // A type any table holds as shared, as an opaque type each table
        // that gives it declares, is shared in every table, whatever their
        // order.
        let shared = tables
            .iter()
            .flat_map(|table| table.shared.iter().copied())
            .collect::<std::collections::BTreeSet<_>>();
        for (index, table) in tables.iter().enumerate() {
            for identity in table.declared.difference(&table.foreign) {
                if shared.contains(identity) {
                    providers.entry(*identity).or_insert(index);
                    continue;
                }
                if let Some(first) = providers.insert(*identity, index) {
                    return Err(Unresolved::Owners {
                        identity: *identity,
                        first: tables[first].root.into(),
                        second: table.root.into(),
                    });
                }
            }
        }
        let foreign = tables
            .iter()
            .flat_map(|table| table.foreign.iter())
            .collect::<std::collections::BTreeSet<_>>();
        let mut resolved = Vec::with_capacity(tables.len());
        for table in tables {
            let mut named = Vec::new();
            for (identity, item) in table
                .named
                .iter()
                .filter(|(identity, _)| !table.declared.contains(*identity))
            {
                match providers.get(identity) {
                    Some(provider) => named.push((*identity, *provider)),
                    None if foreign.contains(identity) => {
                        return Err(Unresolved::Unowned {
                            identity: *identity,
                            root: table.root.into(),
                            item: item.clone(),
                        });
                    }
                    // A type no table declares is one the importer could
                    // not model, which leaves the items naming it out.
                    None => {}
                }
            }
            resolved.push(named.into_boxed_slice());
        }
        Ok(Self {
            through: resolved.into_boxed_slice(),
            homes: providers.into_iter().collect(),
        })
    }

    /// The types the facade at `index` resolves through another facade,
    /// each with that facade's index, in identity order.
    #[must_use]
    pub fn through(&self, index: usize) -> &[([u8; 32], usize)] {
        &self.through[index]
    }

    /// Each type a table declares, with the index of the one table that
    /// holds it, in identity order: the home a configuration binds the
    /// type to wherever a table names it (D1212.2). A type any declaring
    /// table holds is the first's.
    pub fn homes(&self) -> impl ExactSizeIterator<Item = ([u8; 32], usize)> + '_ {
        self.homes.iter().copied()
    }
}

impl Facade {
    /// A facade of `root` that holds nothing yet.
    fn empty(root: Box<str>) -> Self {
        Self {
            root,
            types: Box::default(),
            items: Box::default(),
            traits: Box::default(),
            builtins: Box::default(),
            variants: Box::default(),
            type_aliases: Box::default(),
            macros: Box::default(),
            derives: Box::default(),
            trait_headers: Box::default(),
            impls: Box::default(),
            std_reexports: Box::default(),
            reexports: Box::default(),
            extensions: Box::default(),
            foreign: Box::default(),
            shared: Box::default(),
            package: None,
        }
    }

    /// Each crate type its items, its types' fields and defaults, and its
    /// type aliases name, other than those every facade has: another root
    /// alias may hold it (D1207.2).
    #[must_use]
    pub fn named(&self) -> std::collections::BTreeSet<[u8; 32]> {
        self.naming().into_keys().collect()
    }

    /// [`named`](Self::named), each type with the first of the table's
    /// items, types, aliases or extensions that names it, at its path
    /// from the root, which a message names (D1212.1).
    #[must_use]
    pub fn naming(&self) -> std::collections::BTreeMap<[u8; 32], Box<str>> {
        let mut naming = std::collections::BTreeMap::new();
        let mut name = |named: std::collections::BTreeSet<[u8; 32]>, path: &str| {
            for identity in named {
                naming
                    .entry(identity)
                    .or_insert_with(|| format!("{}::{path}", self.root).into_boxed_str());
            }
        };
        // An impl this crate writes for another crate's type names the type
        // it extends (D1209.3).
        for (segment, extends, _) in self.extensions.iter() {
            name(std::collections::BTreeSet::from([*extends]), segment);
        }
        // An item's paths share its body, which names its types once.
        let mut seen = std::collections::HashSet::new();
        for item in self.items.iter().filter(|item| seen.insert(item.body())) {
            let mut named = std::collections::BTreeSet::new();
            for signature in std::iter::once(&item.body.signature).chain(&item.body.values) {
                signature.named(&mut named);
            }
            name(named, &item.path);
        }
        let mut seen = std::collections::HashSet::new();
        for ty in self
            .types
            .iter()
            .filter(|ty| seen.insert(std::sync::Arc::as_ptr(&ty.body)))
        {
            let mut named = std::collections::BTreeSet::new();
            let fields: Box<dyn Iterator<Item = &Field>> = match &ty.body.shape {
                Shape::Struct { fields, .. } => Box::new(fields.iter()),
                Shape::Enum { variants, .. } => {
                    Box::new(variants.iter().flat_map(|variant| variant.fields.iter()))
                }
            };
            for field in fields {
                field.ty.named(&mut named);
            }
            for default in ty.body.defaults.iter().flatten() {
                default.named(&mut named);
            }
            name(named, &ty.path);
        }
        for alias in self.type_aliases.iter() {
            let mut named = std::collections::BTreeSet::new();
            alias.named(&mut named);
            name(named, &alias.path);
        }
        naming
    }

    /// The table as [`Resolution`] reads it.
    #[must_use]
    pub fn table(&self) -> Table<'_> {
        Table {
            root: &self.root,
            declared: self.types.iter().map(|ty| ty.body.identity).collect(),
            foreign: self.foreign.iter().copied().collect(),
            shared: self
                .types
                .iter()
                .filter(|ty| ty.opaque())
                .map(|ty| ty.body.identity)
                .chain(self.shared.iter().copied())
                .collect(),
            named: self.naming(),
        }
    }

    /// The package that builds the crate a table under its segment holds
    /// (D1211.3).
    #[must_use]
    pub fn package(&self) -> Option<&Package> {
        self.package.as_ref()
    }

    /// Return the Rawr-visible facade root.
    pub fn root(&self) -> &str {
        &self.root
    }
    /// Iterate exact nominal declarations.
    pub fn types(&self) -> impl ExactSizeIterator<Item = &TypeDefinition> {
        self.types.iter()
    }
    /// Iterate exact item overloads.
    pub fn items(&self) -> impl ExactSizeIterator<Item = &Item> {
        self.items.iter()
    }
    /// Iterate the traits and the modules Rawr code names, relative to the
    /// root.
    pub fn traits(&self) -> impl ExactSizeIterator<Item = &str> {
        self.traits.iter().map(AsRef::as_ref)
    }
    /// Iterate the root's re-exports of std items: each path, relative to
    /// the root, and the std path it names, in path order.
    pub fn std_reexports(&self) -> impl ExactSizeIterator<Item = (&str, &str)> {
        self.std_reexports
            .iter()
            .map(|(path, std)| (path.as_ref(), std.as_ref()))
    }

    /// Iterate the type aliases of builtins: each path, relative to the
    /// root, and the builtin's Rust name (`String`, `u32`).
    pub fn builtins(&self) -> impl ExactSizeIterator<Item = (&str, &str)> {
        self.builtins
            .iter()
            .map(|(path, builtin)| (path.as_ref(), builtin.as_ref()))
    }

    /// Iterate the crate's type aliases other than those of a builtin, in
    /// path order.
    pub fn type_aliases(&self) -> impl ExactSizeIterator<Item = &TypeAlias> {
        self.type_aliases.iter()
    }

    /// Iterate the re-exported enum variants: each path, relative to the
    /// root, and the variant's path through its enum's
    /// (`alignment::Alignment::Center`).
    pub fn variants(&self) -> impl ExactSizeIterator<Item = (&str, &str)> {
        self.variants
            .iter()
            .map(|(path, variant)| (path.as_ref(), variant.as_ref()))
    }

    /// Iterate the root's `macro_rules!` macros, sorted by path.
    pub fn macros(&self) -> impl ExactSizeIterator<Item = &Macro> {
        self.macros.iter()
    }

    /// Iterate the root's derive macros, each path relative to the root,
    /// sorted.
    pub fn derives(&self) -> impl ExactSizeIterator<Item = &str> {
        self.derives.iter().map(AsRef::as_ref)
    }

    /// Iterate the headers of the traits Rawr code names (D604).
    pub fn trait_headers(&self) -> impl ExactSizeIterator<Item = &TraitHeader> {
        self.trait_headers.iter()
    }

    /// Iterate the crate's trait impls whose types the facade names (D604).
    pub fn impls(&self) -> impl ExactSizeIterator<Item = &ImplHeader> {
        self.impls.iter()
    }

    /// Iterate the modules reached through another path (`reexports`):
    /// each path, relative to the root, and the path it re-exports, in
    /// path order.
    pub fn reexports(&self) -> impl ExactSizeIterator<Item = (&str, &str)> {
        self.reexports
            .iter()
            .map(|(path, target)| (path.as_ref(), target.as_ref()))
    }

    /// The impls of another crate's types the root's crate writes, in
    /// segment order (D1209.2-3, D1210.2).
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }
}

/// The Rust name of the builtin a type alias names, as `pub type Uri =
/// String;` names `String`.
#[must_use]
pub fn builtin_alias(ty: &representability::convert::Type) -> Option<&'static str> {
    use representability::convert::{Builtin, Type};
    match ty {
        Type::Builtin(Builtin::String) => Some("String"),
        Type::Builtin(builtin) => builtin.rust_name(),
        _ => None,
    }
}

impl AliasSite {
    pub(crate) fn checked(
        export: &rawr_import_vocabulary::api::ledger::Export,
        alias: &rawr_import_vocabulary::api::model::Definition,
        target: &rawr_import_vocabulary::api::model::Definition,
    ) -> Result<Option<Self>, super::Error> {
        use rawr_import_vocabulary::api::{identity, model};

        if export.target() != alias.id()
            || export.key().namespace() != identity::Namespace::Type
            || alias.id().namespace() != identity::Namespace::Type
            || target.id().namespace() != identity::Namespace::Type
        {
            return Ok(None);
        }
        let model::Kind::TypeAlias { ty, generics } = alias.kind() else {
            return Ok(None);
        };
        let model::Type::Definition { id, arguments } = ty else {
            return Ok(None);
        };
        if id != target.id() {
            return Ok(None);
        }
        let target_generics = match target.kind() {
            model::Kind::Struct { generics, .. } | model::Kind::Enum { generics, .. } => generics,
            _ => return Ok(None),
        };
        let Some(parameters) =
            alias_parameters(alias, generics, target, target_generics, arguments)
        else {
            return Ok(None);
        };
        let mut site = Self {
            root: copy(export.key().root_alias())?,
            path: path(export.key().path()),
            namespace: Namespace::Type,
            export: *rawr_import_vocabulary::surface::identity::Export::imported(export).as_bytes(),
            alias: *rawr_import_vocabulary::surface::identity::of(alias.id()).as_bytes(),
            target: *rawr_import_vocabulary::surface::identity::of(target.id()).as_bytes(),
            parameters,
            selector: [0; 32],
        };
        site.selector = alias_selector(&site);
        Ok(Some(site))
    }

    pub(crate) fn try_copy(&self) -> Result<Self, super::Error> {
        let mut parameters = Vec::new();
        parameters
            .try_reserve_exact(self.parameters.len())
            .map_err(|_| super::Error::Allocation)?;
        parameters.extend_from_slice(&self.parameters);
        Ok(Self {
            root: copy(&self.root)?,
            path: copy(&self.path)?,
            namespace: self.namespace,
            export: self.export,
            alias: self.alias,
            target: self.target,
            parameters: parameters.into_boxed_slice(),
            selector: self.selector,
        })
    }

    /// Return the facade root containing this source-visible alias.
    pub fn root(&self) -> &str {
        &self.root
    }

    /// Return the exact facade-relative source path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Return the exact Rust namespace.
    pub const fn namespace(&self) -> Namespace {
        self.namespace
    }

    /// Borrow the exact export identity.
    pub const fn export_identity(&self) -> &[u8; 32] {
        &self.export
    }

    /// Borrow the source alias definition identity.
    pub const fn alias_identity(&self) -> &[u8; 32] {
        &self.alias
    }

    /// Borrow the normalized semantic target identity.
    pub const fn target_identity(&self) -> &[u8; 32] {
        &self.target
    }

    /// Borrow the complete ordered formal-parameter mapping.
    pub const fn parameters(&self) -> &[AliasParameter] {
        &self.parameters
    }

    /// Borrow the domain-separated alias-site selector.
    pub const fn selector(&self) -> &[u8; 32] {
        &self.selector
    }
}

impl ProjectionSourceSite {
    pub(crate) fn checked(
        export: &rawr_import_vocabulary::api::ledger::Export,
        alias: &rawr_import_vocabulary::api::model::Definition,
        source: &rawr_import_vocabulary::api::model::Definition,
    ) -> Result<Option<Self>, super::Error> {
        let Some(alias) = AliasSite::checked(export, alias, source)? else {
            return Ok(None);
        };
        if !matches!(
            source.kind(),
            rawr_import_vocabulary::api::model::Kind::Struct { .. }
        ) {
            return Ok(None);
        }
        let mut site = Self {
            root: alias.root,
            path: alias.path,
            namespace: alias.namespace,
            export: alias.export,
            alias: alias.alias,
            source: alias.target,
            shape: SourceShape::Struct,
            parameters: alias.parameters,
            selector: [0; 32],
        };
        site.selector = projection_source_selector(&site);
        Ok(Some(site))
    }

    pub(crate) fn try_copy(&self) -> Result<Self, super::Error> {
        let mut parameters = Vec::new();
        parameters
            .try_reserve_exact(self.parameters.len())
            .map_err(|_| super::Error::Allocation)?;
        parameters.extend_from_slice(&self.parameters);
        Ok(Self {
            root: copy(&self.root)?,
            path: copy(&self.path)?,
            namespace: self.namespace,
            export: self.export,
            alias: self.alias,
            source: self.source,
            shape: self.shape,
            parameters: parameters.into_boxed_slice(),
            selector: self.selector,
        })
    }

    pub fn root(&self) -> &str {
        &self.root
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub const fn namespace(&self) -> Namespace {
        self.namespace
    }
    pub const fn export_identity(&self) -> &[u8; 32] {
        &self.export
    }
    pub const fn alias_identity(&self) -> &[u8; 32] {
        &self.alias
    }
    pub const fn source_identity(&self) -> &[u8; 32] {
        &self.source
    }
    pub const fn shape(&self) -> SourceShape {
        self.shape
    }
    pub const fn parameters(&self) -> &[AliasParameter] {
        &self.parameters
    }
    pub const fn selector(&self) -> &[u8; 32] {
        &self.selector
    }
}

impl AbiSite {
    /// Return the selected facade root.
    pub fn root(&self) -> &str {
        &self.root
    }

    /// Return the exact facade-relative public path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Return the exact Rust namespace.
    pub const fn namespace(&self) -> Namespace {
        self.namespace
    }

    /// Borrow the exact public export identity.
    pub const fn export_identity(&self) -> &[u8; 32] {
        &self.export
    }

    /// Borrow the exact underlying definition identity.
    pub const fn definition_identity(&self) -> &[u8; 32] {
        &self.definition
    }

    /// Borrow the complete compiler-shape digest.
    pub const fn shape_digest(&self) -> &[u8; 32] {
        &self.shape
    }

    /// Borrow the domain-separated ABI-site selector.
    pub const fn selector(&self) -> &[u8; 32] {
        &self.selector
    }

    pub(crate) fn try_copy(&self) -> Result<Self, super::Error> {
        Ok(Self {
            root: copy(&self.root)?,
            path: copy(&self.path)?,
            namespace: self.namespace,
            export: self.export,
            definition: self.definition,
            shape: self.shape,
            selector: self.selector,
        })
    }
}

impl OperationSite {
    /// Return the selected facade root.
    pub fn root(&self) -> &str {
        &self.root
    }

    /// Return the exact facade-relative public operation path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Return the exact Rust namespace.
    pub const fn namespace(&self) -> Namespace {
        self.namespace
    }

    /// Borrow the exact public export identity.
    pub const fn export_identity(&self) -> &[u8; 32] {
        &self.export
    }

    /// Borrow the exact underlying function identity.
    pub const fn definition_identity(&self) -> &[u8; 32] {
        &self.definition
    }

    /// Borrow the complete ordered compiler formal ledger.
    pub const fn formals(&self) -> &[OperationParameter] {
        &self.formals
    }

    /// Borrow the digest of the complete compiler function definition.
    pub const fn shape_digest(&self) -> &[u8; 32] {
        &self.shape
    }

    /// Borrow the domain-separated operation-site selector.
    pub const fn selector(&self) -> &[u8; 32] {
        &self.selector
    }

    pub(crate) fn try_copy(&self) -> Result<Self, super::Error> {
        let mut formals = Vec::new();
        formals
            .try_reserve_exact(self.formals.len())
            .map_err(|_| super::Error::Allocation)?;
        formals.extend_from_slice(&self.formals);
        Ok(Self {
            root: copy(&self.root)?,
            path: copy(&self.path)?,
            namespace: self.namespace,
            export: self.export,
            definition: self.definition,
            formals: formals.into_boxed_slice(),
            shape: self.shape,
            selector: self.selector,
        })
    }
}

impl OperationParameter {
    /// Borrow the exact semantic owner of this compiler formal.
    pub const fn owner(&self) -> &[u8; 32] {
        &self.owner
    }

    /// Return the compiler generic index.
    pub const fn index(&self) -> u32 {
        self.index
    }

    /// Return the exact generic-parameter class.
    pub const fn kind(&self) -> ParameterKind {
        self.kind
    }
}

impl AliasParameter {
    /// Return the closed generic-parameter class.
    pub const fn kind(&self) -> ParameterKind {
        self.kind
    }

    /// Return the alias definition's formal index.
    pub const fn alias_index(&self) -> u32 {
        self.alias
    }

    /// Return the normalized target's formal index.
    pub const fn target_index(&self) -> u32 {
        self.target
    }
}

/// The definition `graph` declares at `id`: one, as the graph keeps its
/// definitions sorted by identity.
fn definition<'graph>(
    graph: &'graph crate::api::Graph,
    id: &rawr_import_vocabulary::api::identity::Definition,
) -> Option<&'graph rawr_import_vocabulary::api::model::Definition> {
    graph
        .definition_index(id)
        .and_then(|index| graph.definition_at(index))
}

fn alias_site(
    graph: &crate::api::Graph,
    export: &rawr_import_vocabulary::api::ledger::Export,
) -> Result<Option<AliasSite>, super::Error> {
    let Some(alias) = definition(graph, export.target()) else {
        return Ok(None);
    };
    let rawr_import_vocabulary::api::model::Kind::TypeAlias {
        ty: rawr_import_vocabulary::api::model::Type::Definition { id, .. },
        ..
    } = alias.kind()
    else {
        return Ok(None);
    };
    let Some(target) = definition(graph, id) else {
        return Ok(None);
    };
    AliasSite::checked(export, alias, target)
}

fn abi_site(
    graph: &crate::api::Graph,
    export: &rawr_import_vocabulary::api::ledger::Export,
) -> Result<Option<AbiSite>, super::Error> {
    let Some(definition) = definition(graph, export.target()) else {
        return Ok(None);
    };
    abi_site_from_definition(export, definition)
}

fn operation_site(
    graph: &crate::api::Graph,
    export: &rawr_import_vocabulary::api::ledger::Export,
) -> Result<Option<OperationSite>, super::Error> {
    let Some(definition) = definition(graph, export.target()) else {
        return Ok(None);
    };
    operation_site_from_definition(export, definition)
}

fn operation_site_from_definition(
    export: &rawr_import_vocabulary::api::ledger::Export,
    definition: &rawr_import_vocabulary::api::model::Definition,
) -> Result<Option<OperationSite>, super::Error> {
    use rawr_import_vocabulary::api::{identity, model};

    if export.target() != definition.id()
        || export.key().namespace() != identity::Namespace::Value
        || definition.owner() != &model::Owner::Free
        || definition.visibility() != &model::Visibility::Public
    {
        return Ok(None);
    }
    let model::Kind::Function {
        signature: _,
        generics,
    } = definition.kind()
    else {
        return Ok(None);
    };
    let definition_identity =
        *rawr_import_vocabulary::surface::identity::of(definition.id()).as_bytes();
    let mut formals = Vec::new();
    formals
        .try_reserve_exact(generics.parameters().len())
        .map_err(|_| super::Error::Allocation)?;
    // A free function's parameters are its own.
    for parameter in generics.parameters() {
        formals.push(OperationParameter {
            owner: definition_identity,
            index: parameter.index(),
            kind: parameter_kind(parameter.kind()),
        });
    }
    formals.sort_unstable_by_key(|formal| formal.index);
    let canonical = serde_json::to_vec(definition).map_err(|_| super::Error::Encoding)?;
    let mut site = OperationSite {
        root: copy(export.key().root_alias())?,
        path: path(export.key().path()),
        namespace: Namespace::Value,
        export: *rawr_import_vocabulary::surface::identity::Export::imported(export).as_bytes(),
        definition: definition_identity,
        formals: formals.into_boxed_slice(),
        shape: Sha256::digest(canonical).into(),
        selector: [0; 32],
    };
    site.selector = operation_selector(&site);
    Ok(Some(site))
}

fn abi_site_from_definition(
    export: &rawr_import_vocabulary::api::ledger::Export,
    definition: &rawr_import_vocabulary::api::model::Definition,
) -> Result<Option<AbiSite>, super::Error> {
    use rawr_import_vocabulary::api::{identity, model};

    if export.key().namespace() != identity::Namespace::Type
        || definition.owner() != &model::Owner::Free
        || definition.visibility() != &model::Visibility::Public
        || !matches!(
            definition.kind(),
            model::Kind::Struct { .. } | model::Kind::Enum { .. }
        )
    {
        return Ok(None);
    }
    let canonical = serde_json::to_vec(&(
        definition.id(),
        definition.owner(),
        definition.visibility(),
        definition.kind(),
    ))
    .map_err(|_| super::Error::Encoding)?;
    let mut site = AbiSite {
        root: copy(export.key().root_alias())?,
        path: path(export.key().path()),
        namespace: Namespace::Type,
        export: *rawr_import_vocabulary::surface::identity::Export::imported(export).as_bytes(),
        definition: *rawr_import_vocabulary::surface::identity::of(definition.id()).as_bytes(),
        shape: Sha256::digest(canonical).into(),
        selector: [0; 32],
    };
    site.selector = abi_selector(&site);
    Ok(Some(site))
}

fn projection_source_site(
    graph: &crate::api::Graph,
    export: &rawr_import_vocabulary::api::ledger::Export,
) -> Result<Option<ProjectionSourceSite>, super::Error> {
    let Some(alias) = definition(graph, export.target()) else {
        return Ok(None);
    };
    let rawr_import_vocabulary::api::model::Kind::TypeAlias {
        ty: rawr_import_vocabulary::api::model::Type::Definition { id, .. },
        ..
    } = alias.kind()
    else {
        return Ok(None);
    };
    let Some(source) = definition(graph, id) else {
        return Ok(None);
    };
    ProjectionSourceSite::checked(export, alias, source)
}

fn alias_parameters(
    alias: &rawr_import_vocabulary::api::model::Definition,
    alias_generics: &rawr_import_vocabulary::api::model::Generics,
    target: &rawr_import_vocabulary::api::model::Definition,
    target_generics: &rawr_import_vocabulary::api::model::Generics,
    arguments: &[rawr_import_vocabulary::api::model::Argument],
) -> Option<Box<[AliasParameter]>> {
    use rawr_import_vocabulary::api::model;

    if alias_generics.parameters().len() != arguments.len()
        || target_generics.parameters().len() != arguments.len()
    {
        return None;
    }
    let mut output = Vec::new();
    output.try_reserve_exact(arguments.len()).ok()?;
    for (target_parameter, argument) in target_generics.parameters().zip(arguments) {
        if target_parameter.owner() != target.id() {
            return None;
        }
        let (owner, index, kind) = match argument {
            model::Argument::Lifetime(model::Lifetime::Early { owner, index }) => {
                (owner, *index, ParameterKind::Lifetime)
            }
            model::Argument::Type(model::Type::Parameter { owner, index }) => {
                (owner, *index, ParameterKind::Type)
            }
            model::Argument::Const(model::Const::Parameter { owner, index }) => {
                (owner, *index, ParameterKind::Const)
            }
            _ => return None,
        };
        if owner != alias.id()
            || parameter_kind(target_parameter.kind()) != kind
            || !alias_generics.parameters().any(|parameter| {
                parameter.owner() == alias.id()
                    && parameter.index() == index
                    && parameter_kind(parameter.kind()) == kind
            })
        {
            return None;
        }
        output.push(AliasParameter {
            kind,
            alias: index,
            target: target_parameter.index(),
        });
    }
    Some(output.into_boxed_slice())
}

fn parameter_kind(kind: &rawr_import_vocabulary::api::model::ParameterKind) -> ParameterKind {
    match kind {
        rawr_import_vocabulary::api::model::ParameterKind::Lifetime { .. } => {
            ParameterKind::Lifetime
        }
        rawr_import_vocabulary::api::model::ParameterKind::Type { .. } => ParameterKind::Type,
        rawr_import_vocabulary::api::model::ParameterKind::Const { .. } => ParameterKind::Const,
    }
}

fn alias_selector(alias: &AliasSite) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(ALIAS_SITE_DOMAIN);
    framed_bytes(&mut digest, alias.root.as_bytes());
    framed_bytes(&mut digest, alias.path.as_bytes());
    digest.update([match alias.namespace {
        Namespace::Type => 0,
        Namespace::Value => 1,
        Namespace::Macro => 2,
    }]);
    digest.update(alias.export);
    digest.update(alias.alias);
    digest.update(alias.target);
    digest.update(
        u64::try_from(alias.parameters.len())
            .unwrap_or(u64::MAX)
            .to_le_bytes(),
    );
    for parameter in &alias.parameters {
        digest.update([match parameter.kind {
            ParameterKind::Lifetime => 0,
            ParameterKind::Type => 1,
            ParameterKind::Const => 2,
        }]);
        digest.update(parameter.alias.to_le_bytes());
        digest.update(parameter.target.to_le_bytes());
    }
    digest.finalize().into()
}

fn projection_source_selector(source: &ProjectionSourceSite) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(PROJECTION_SOURCE_SITE_DOMAIN);
    framed_bytes(&mut digest, source.root.as_bytes());
    framed_bytes(&mut digest, source.path.as_bytes());
    digest.update([match source.namespace {
        Namespace::Type => 0,
        Namespace::Value => 1,
        Namespace::Macro => 2,
    }]);
    digest.update(source.export);
    digest.update(source.alias);
    digest.update(source.source);
    digest.update([match source.shape {
        SourceShape::Struct => 0,
    }]);
    digest.update(
        u64::try_from(source.parameters.len())
            .unwrap_or(u64::MAX)
            .to_le_bytes(),
    );
    for parameter in &source.parameters {
        digest.update([match parameter.kind {
            ParameterKind::Lifetime => 0,
            ParameterKind::Type => 1,
            ParameterKind::Const => 2,
        }]);
        digest.update(parameter.alias.to_le_bytes());
        digest.update(parameter.target.to_le_bytes());
    }
    digest.finalize().into()
}

fn abi_selector(site: &AbiSite) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(ABI_SITE_DOMAIN);
    framed_bytes(&mut digest, site.root.as_bytes());
    framed_bytes(&mut digest, site.path.as_bytes());
    digest.update([match site.namespace {
        Namespace::Type => 0,
        Namespace::Value => 1,
        Namespace::Macro => 2,
    }]);
    digest.update(site.export);
    digest.update(site.definition);
    digest.update(site.shape);
    digest.finalize().into()
}

fn operation_selector(site: &OperationSite) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(OPERATION_SITE_DOMAIN);
    framed_bytes(&mut digest, site.root.as_bytes());
    framed_bytes(&mut digest, site.path.as_bytes());
    digest.update([match site.namespace {
        Namespace::Type => 0,
        Namespace::Value => 1,
        Namespace::Macro => 2,
    }]);
    digest.update(site.export);
    digest.update(site.definition);
    digest.update(
        u64::try_from(site.formals.len())
            .unwrap_or(u64::MAX)
            .to_le_bytes(),
    );
    for formal in &site.formals {
        digest.update(formal.owner);
        digest.update(formal.index.to_le_bytes());
        digest.update([match formal.kind {
            ParameterKind::Lifetime => 0,
            ParameterKind::Type => 1,
            ParameterKind::Const => 2,
        }]);
    }
    digest.update(site.shape);
    digest.finalize().into()
}

fn framed_bytes(digest: &mut Sha256, bytes: &[u8]) {
    digest.update(u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_le_bytes());
    digest.update(bytes);
}

impl TypeDefinition {
    fn new(path: Box<str>, body: TypeBody) -> Self {
        Self {
            path,
            body: std::sync::Arc::new(body),
        }
    }
    /// Return the facade-relative path.
    pub fn path(&self) -> &str {
        &self.path
    }
    /// Return the stable imported identity.
    pub fn identity(&self) -> &[u8; 32] {
        &self.body.identity
    }
    /// Return generic parameter names.
    pub fn parameters(&self) -> impl ExactSizeIterator<Item = &str> {
        self.body.parameters.iter().map(AsRef::as_ref)
    }
    /// Return each parameter's default type, by position.
    pub fn defaults(&self) -> &[Option<Type>] {
        &self.body.defaults
    }
    /// Return whether the native type is copyable.
    pub fn copy(&self) -> bool {
        self.body.copy
    }
    /// Return whether the native type implements `Default`.
    pub fn default(&self) -> bool {
        self.body.default
    }
    /// Return whether the native type implements `PartialEq`.
    pub fn partial_eq(&self) -> bool {
        self.body.partial_eq
    }
    /// Return whether the native type implements `Eq`.
    pub fn eq(&self) -> bool {
        self.body.eq
    }
    /// Return whether the native type implements `Hash`.
    pub fn hash(&self) -> bool {
        self.body.hash
    }
    /// Return whether the native type implements `PartialOrd`.
    pub fn partial_ord(&self) -> bool {
        self.body.partial_ord
    }
    /// Return whether the native type implements `Ord`.
    pub fn ord(&self) -> bool {
        self.body.ord
    }
    /// Return whether the native type implements `Debug`.
    pub fn debug(&self) -> bool {
        self.body.debug
    }
    /// Return whether the native type implements `Clone`.
    pub fn cloneable(&self) -> bool {
        self.body.clone
    }
    /// Return how many lifetime parameters the native type declares.
    pub fn lifetimes(&self) -> u32 {
        self.body.lifetimes
    }
    /// Return how many type arguments Rust code may write that the type
    /// drops, as `canvas::Geometry<Renderer>` writes an alias's defaulted
    /// parameter the type names none of.
    pub fn dropped(&self) -> u32 {
        self.body.dropped
    }
    /// Return rustc's `type_name` of the type an alias that is its only
    /// name names, where the facade names it by the alias.
    pub fn spelled(&self) -> Option<&str> {
        self.body.spelled.as_deref()
    }
    /// Return the names of the type's public inherent items, sorted,
    /// whether or not an item of one was read.
    pub fn inherent(&self) -> impl ExactSizeIterator<Item = &str> {
        self.body.inherent.iter().map(AsRef::as_ref)
    }
    /// Return the traits the type's own crate implements for it, or `None`
    /// when its crate's impls of it may not all have been read (D1190).
    pub fn implemented(&self) -> Option<&representability::implemented::Implemented> {
        self.body.implemented.as_ref()
    }
    /// Return whether the native type is covariant in each of its
    /// lifetimes.
    pub fn covariant(&self) -> bool {
        self.body.covariant
    }
    /// Return the positions, among its type parameters, of those a field's
    /// boxed callable gives.
    pub fn given(&self) -> &[u32] {
        &self.body.given
    }
    /// Return whether the crate implements `Iterator` for the native type.
    pub fn iterator(&self) -> bool {
        self.body.iterator
    }
    /// Return the `Output` of the crate's `impl Future` for the native
    /// type, over its parameters, when it is a future.
    pub fn future(&self) -> Option<&Type> {
        self.body.future.as_ref()
    }
    /// Return that `Output` as the bridge converts it, over the positions
    /// of the type's parameters.
    pub fn future_source(&self) -> Option<&representability::convert::Type> {
        self.body.future_source.as_ref()
    }
    /// Return whether the crate implements `std::error::Error` for the
    /// native type.
    pub fn error(&self) -> bool {
        self.body.error
    }
    /// Return whether the type is the opaque `impl Trait` a function gives.
    pub fn opaque(&self) -> bool {
        self.body.opaque
    }
    /// Each associated type an opaque type binds, by its trait's identity
    /// and its name, with the position of the parameter that is its value.
    pub fn associated(&self) -> impl Iterator<Item = ([u8; 32], &str, u32)> {
        self.body.associated.iter().map(|(associated, position)| {
            (associated.trait_identity(), associated.name(), *position)
        })
    }
    /// Return the exact nominal shape.
    pub fn shape(&self) -> &Shape {
        &self.body.shape
    }
    /// rustc's layout of a struct, when it has one without generics but
    /// lifetimes.
    pub fn layout(&self) -> Option<&rawr_import_vocabulary::api::model::Layout> {
        self.body.layout.as_ref()
    }
}

impl Shape {
    /// Decompose a struct shape.
    pub const fn struct_parts(
        &self,
    ) -> Option<(Form, Option<&rawr_identity::Selector>, &[Field], bool)> {
        match self {
            Self::Struct {
                form,
                constructor,
                fields,
                constructible,
                ..
            } => Some((*form, constructor.as_ref(), fields, *constructible)),
            Self::Enum { .. } => None,
        }
    }
    /// The selector of the literal of a struct its crate keeps a field
    /// private of, which only its crate's body writes and the runner builds
    /// at rustc's recorded layout (D1197.3): every field, in declaration
    /// order, as iced_core's `Tag(TypeId)`. `None` for a struct a program
    /// may construct, or one with a field rawr holds no value of.
    pub fn private_constructor(&self) -> Option<rawr_identity::Selector> {
        let Self::Struct {
            form,
            fields,
            constructible: false,
            withheld,
            ..
        } = self
        else {
            return None;
        };
        if !withheld.is_empty() {
            return None;
        }
        let named = fields
            .iter()
            .map(|field| match &field.selector {
                rawr_identity::Selector::StructField(named) => Some(named.clone()),
                _ => None,
            })
            .collect::<Option<Box<[_]>>>()?;
        let form = match form {
            Form::Unit => rawr_identity::Form::Unit,
            Form::Tuple => rawr_identity::Form::Tuple {
                arity: u32::try_from(named.len()).ok()?,
            },
            Form::Record => rawr_identity::Form::Named { fields: named },
        };
        Some(rawr_identity::Selector::StructConstructor(form))
    }
    /// The names of a struct's private fields rawr holds no value of.
    pub fn withheld(&self) -> &[Box<str>] {
        match self {
            Self::Struct { withheld, .. } => withheld,
            Self::Enum { .. } => &[],
        }
    }
    /// The first public field of a struct rawr can't hold.
    pub const fn unsupported(&self) -> Option<&Unsupported> {
        match self {
            Self::Struct { unsupported, .. } => unsupported.as_ref(),
            Self::Enum { .. } => None,
        }
    }
    /// Whether the enum is `#[non_exhaustive]`; a struct is not an enum.
    pub const fn non_exhaustive(&self) -> bool {
        match self {
            Self::Enum { non_exhaustive, .. } => *non_exhaustive,
            Self::Struct { .. } => false,
        }
    }
    /// Borrow enum variants.
    pub const fn variants(&self) -> Option<&[Variant]> {
        match self {
            Self::Enum { variants, .. } => Some(variants),
            Self::Struct { .. } => None,
        }
    }
}

impl Field {
    /// Return the source field name.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Return the exact field type.
    pub const fn ty(&self) -> &Type {
        &self.ty
    }
    /// Return the semantic field selector.
    pub const fn selector(&self) -> &rawr_identity::Selector {
        &self.selector
    }
    /// Who may name the field.
    pub const fn visibility(&self) -> FieldVisibility {
        self.visibility
    }
    /// The family the field's place is lent under.
    pub const fn family(&self) -> Family {
        self.family
    }
}

impl Variant {
    /// Return the source variant name.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Return ordered variant fields.
    pub const fn fields(&self) -> &[Field] {
        &self.fields
    }
    /// Return whether source construction is admitted.
    pub const fn constructible(&self) -> bool {
        self.constructible
    }
    /// The first public field of the variant rawr can't hold.
    pub const fn unsupported(&self) -> Option<&Unsupported> {
        self.unsupported.as_ref()
    }
    /// Return the semantic variant selector.
    pub const fn selector(&self) -> &rawr_identity::Selector {
        &self.selector
    }
}

impl Item {
    /// Return the facade-relative item path.
    pub fn path(&self) -> &str {
        &self.path
    }
    /// Return the closed item family.
    pub fn kind(&self) -> ItemKind {
        self.body.kind
    }
    /// Return the semantic operation selector.
    pub fn selector(&self) -> &rawr_identity::Selector {
        &self.body.selector
    }
    /// Return the exact item signature.
    pub fn signature(&self) -> &Signature {
        &self.body.signature
    }
    /// Return the signature of the item's form that a value fills, when it
    /// has one.
    pub fn values(&self) -> Option<&Signature> {
        self.body.values.as_ref()
    }
    /// Return the trait's own method the item is an instance of, when the
    /// trait declares it.
    pub fn member(&self) -> Option<rawr_identity::Definition> {
        self.body.member
    }
    /// Return the trait whose impl the item is a member of, when it is a
    /// trait impl's.
    pub fn trait_of(&self) -> Option<rawr_identity::Definition> {
        self.body.trait_of
    }
    /// Return the std path of the item's trait, when std declares it.
    pub fn std_trait(&self) -> Option<&str> {
        self.body.std_trait.as_deref()
    }
    /// The item apart from its path: equal for this item at each of its
    /// paths, so whatever is made of one body serves them all.
    #[must_use]
    pub fn body(&self) -> Body<'_> {
        Body(&self.body)
    }
    /// The body of an item being generated, which no other item shares
    /// until a plan is decoded.
    fn made_mut(&mut self) -> &mut ItemBody {
        std::sync::Arc::get_mut(&mut self.body)
            .expect("an item being generated shares its body with no other")
    }
}

/// A facade's items and types as a plan holds them: each distinct body
/// once, then each path with the index of its body, in path order. A
/// crate's item reached through many re-exports, as iced's widgets are
/// through each crate that re-exports iced, is one body at many paths.
mod table {
    use std::collections::HashMap;
    use std::sync::Arc;

    use serde::de::Error as _;
    use serde::ser::Error as _;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::value::RawValue;
    use sha2::{Digest as _, Sha256};

    use super::{Item, ItemBody, TypeBody, TypeDefinition};

    /// An entry a facade holds at each of its paths.
    pub(super) trait Entry: Sized {
        type Body: Serialize + for<'de> Deserialize<'de>;
        fn path(&self) -> &str;
        fn body(&self) -> &Self::Body;
        fn at(path: Box<str>, body: Arc<Self::Body>) -> Self;
    }

    impl Entry for Item {
        type Body = ItemBody;
        fn path(&self) -> &str {
            &self.path
        }
        fn body(&self) -> &ItemBody {
            &self.body
        }
        fn at(path: Box<str>, body: Arc<ItemBody>) -> Self {
            Self { path, body }
        }
    }

    impl Entry for TypeDefinition {
        type Body = TypeBody;
        fn path(&self) -> &str {
            &self.path
        }
        fn body(&self) -> &TypeBody {
            &self.body
        }
        fn at(path: Box<str>, body: Arc<TypeBody>) -> Self {
            Self { path, body }
        }
    }

    /// The case lists the bodies name, each once (`cases`), then the
    /// bodies, then the paths.
    #[derive(Serialize)]
    struct Written<'a> {
        #[serde(skip_serializing_if = "super::cases::Written::is_empty")]
        cases: super::cases::Written,
        bodies: Vec<Box<RawValue>>,
        paths: Vec<(&'a str, u32)>,
    }

    /// Reads [`Written`]: the bodies with each case list read as its place
    /// in the lists before them.
    struct Read<B>(std::marker::PhantomData<B>);

    impl<'de, B: Deserialize<'de>> serde::de::Visitor<'de> for Read<B> {
        type Value = (Vec<B>, Vec<(Box<str>, u32)>);

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a facade's entries")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut lists = None;
            let mut bodies = None;
            let mut paths = None;
            while let Some(field) = map.next_key::<Box<str>>()? {
                match &*field {
                    "cases" => lists = Some(map.next_value::<super::cases::Lists>()?),
                    "bodies" => {
                        let lists = lists.take().unwrap_or_default();
                        bodies = Some(lists.read(|| map.next_value::<Vec<B>>())?);
                    }
                    "paths" => paths = Some(map.next_value()?),
                    _ => {
                        map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
            }
            Ok((
                bodies.ok_or_else(|| A::Error::missing_field("bodies"))?,
                paths.ok_or_else(|| A::Error::missing_field("paths"))?,
            ))
        }
    }

    // Serde's `with` hands the field as it is declared.
    #[allow(clippy::borrowed_box)]
    pub(super) fn serialize<E: Entry, S: Serializer>(
        entries: &Box<[E]>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        write(entries.iter(), serializer)
    }

    fn write<'entry, E: Entry + 'entry, S: Serializer>(
        entries: impl ExactSizeIterator<Item = &'entry E>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        // Bodies are the same when they are written the same, though the
        // generator made them apart. Each is found by its digest, so its
        // text is held once, in the plan (#2698).
        // Each case list the bodies name is written once beside them.
        let (written, cases) = super::cases::write(|| {
            let mut index = HashMap::<[u8; 32], u32>::new();
            let mut bodies = Vec::new();
            let mut paths = Vec::with_capacity(entries.len());
            for entry in entries {
                let body = serde_json::to_string(entry.body()).map_err(S::Error::custom)?;
                let digest = Sha256::digest(body.as_bytes()).into();
                let next = u32::try_from(bodies.len()).map_err(S::Error::custom)?;
                let position = match index.get(&digest) {
                    Some(&position) => position,
                    None => {
                        bodies.push(RawValue::from_string(body).map_err(S::Error::custom)?);
                        index.insert(digest, next);
                        next
                    }
                };
                paths.push((entry.path(), position));
            }
            Ok((bodies, paths))
        });
        let (bodies, paths) = written?;
        Written {
            cases,
            bodies,
            paths,
        }
        .serialize(serializer)
    }

    pub(super) fn deserialize<'de, E: Entry, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Box<[E]>, D::Error> {
        let (bodies, paths) = deserializer.deserialize_struct(
            "Written",
            &["cases", "bodies", "paths"],
            Read::<E::Body>(std::marker::PhantomData),
        )?;
        let bodies = bodies.into_iter().map(Arc::new).collect::<Vec<_>>();
        paths
            .into_iter()
            .map(|(path, position)| {
                let body = usize::try_from(position)
                    .ok()
                    .and_then(|position| bodies.get(position))
                    .ok_or_else(|| D::Error::custom("an entry names a body the plan lacks"))?;
                Ok(E::at(path, Arc::clone(body)))
            })
            .collect()
    }
}

impl Signature {
    /// Return generic parameter names.
    pub fn parameters(&self) -> impl ExactSizeIterator<Item = &str> {
        self.parameters.iter().map(AsRef::as_ref)
    }
    /// Return the parameters a method's receiver's type arguments give, in
    /// their order; none when the type's own names are the signature's.
    pub fn receiver_parameters(&self) -> impl ExactSizeIterator<Item = &str> {
        self.receiver.iter().map(AsRef::as_ref)
    }
    /// Return the derivable std traits the bounds on the parameter at
    /// `index` name.
    pub fn bounds(&self, index: usize) -> &[Box<str>] {
        self.bounds.get(index).map_or(&[], |bounds| bounds)
    }
    /// Return ordered input types.
    pub const fn inputs(&self) -> &[Type] {
        &self.inputs
    }
    /// Return the output type.
    pub const fn output(&self) -> &Type {
        &self.output
    }
    /// Return what its bounds tie between its type parameters.
    pub const fn relations(&self) -> &[Relation] {
        &self.relations
    }

    /// How the item's borrow guard output is reached, when it gives one.
    #[must_use]
    pub const fn scope(&self) -> Option<rawr_identity::signature::Scope> {
        self.scope
    }

    pub const fn guard(&self) -> Option<representability::signature::Guard> {
        self.guard
    }

    /// The inputs, by position, whose borrows the output keeps with the
    /// receiver.
    #[must_use]
    pub fn lends(&self) -> &[u32] {
        &self.lends
    }

    /// Whether a script function fills each callable parameter as a slot
    /// (D594).
    #[must_use]
    pub const fn crossing(&self) -> bool {
        self.crossing
    }

    /// The inputs, by position, that only a script function's own slot
    /// fills.
    #[must_use]
    pub fn slotted(&self) -> &[u32] {
        &self.slotted
    }

    /// The receiver's type a method's impl fixes, when one of its
    /// arguments holds the impl's own parameter.
    #[must_use]
    pub const fn instance(&self) -> Option<&Type> {
        self.instance.as_ref()
    }

    /// Whether the parameter `name` is a const length, which a call's
    /// argument gives (#1330).
    #[must_use]
    pub fn is_length(&self, name: &str) -> bool {
        self.lengths.iter().any(|length| &**length == name)
    }

    /// How rustc spells each parameter Rawr names, by its name.
    pub fn shown(&self) -> impl Iterator<Item = (&str, &str)> {
        self.shown.iter().map(|(name, shown)| (&**name, &**shown))
    }
}

/// The derivable std traits each parameter's bounds name, by position.
type Bounds = Box<[Box<[Box<str>]>]>;

/// Each parameter's derivable std bounds, or none when no parameter has any.
fn bounds(source: &[representability::signature::Parameter]) -> Result<Bounds, super::Error> {
    if source.iter().all(|parameter| parameter.bounds().is_empty()) {
        return Ok(Box::default());
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(source.len())
        .map_err(|_| super::Error::Allocation)?;
    for parameter in source {
        output.push(
            parameter
                .bounds()
                .iter()
                .map(|name| copy(name))
                .collect::<Result<Box<[_]>, _>>()?,
        );
    }
    Ok(output.into_boxed_slice())
}

/// The facade type `outcome` declares at `path`, if any.
fn type_definition(
    path: &str,
    outcome: crate::classify::Outcome<'_>,
) -> Result<Option<TypeDefinition>, super::Error> {
    declared(written_type_definition(path, outcome)).map(Option::flatten)
}

fn written_type_definition(
    path: &str,
    outcome: crate::classify::Outcome<'_>,
) -> Result<Option<TypeDefinition>, Unwritten> {
    let Some(definition) = outcome.identity().definition() else {
        return Ok(None);
    };
    let borrowing = match outcome.representability() {
        Representability::Struct(plan) => (plan.lifetimes(), plan.iterator(), plan.covariant()),
        Representability::Enum(plan) => (plan.lifetimes(), plan.iterator(), plan.covariant()),
        _ => (0, false, false),
    };
    let error = match outcome.representability() {
        Representability::Struct(plan) => plan.error(),
        Representability::Enum(plan) => plan.error(),
        _ => false,
    };
    let (future, parameters_of) = match outcome.representability() {
        Representability::Struct(plan) => (plan.future(), plan.parameters()),
        Representability::Enum(plan) => (plan.future(), plan.parameters()),
        _ => (None, &[][..]),
    };
    // The bridge's `Output` names each parameter by its position, as a
    // value's type gives its arguments.
    // A parameter's own future's `Output` is that position's synthetic.
    let future_source = future.and_then(|output| {
        output.with_parameters(&|index| {
            let synthetic = index & representability::signature::FUTURE_OUTPUT;
            parameters_of
                .iter()
                .position(|parameter| parameter.index() == index & !synthetic)
                .and_then(|position| u32::try_from(position).ok())
                .map(|position| representability::convert::Type::Parameter(position | synthetic))
        })
    });
    let awaited = representability::signature::with_awaited(parameters_of);
    let future = future.map(|output| ty(output, &awaited)).transpose()?;
    let layout = match outcome.representability() {
        Representability::Struct(plan) => plan.layout().cloned(),
        _ => None,
    };
    let dropped = match outcome.representability() {
        Representability::Struct(plan) => plan.dropped(),
        _ => 0,
    };
    let spelled = match outcome.representability() {
        Representability::Struct(plan) => plan.spelled().map(Box::from),
        _ => None,
    };
    let inherent = match outcome.representability() {
        Representability::Struct(plan) => plan.inherent(),
        Representability::Enum(plan) => plan.inherent(),
        _ => &[],
    };
    let implemented = match outcome.representability() {
        Representability::Struct(plan) => plan.implemented().cloned(),
        Representability::Enum(plan) => plan.implemented().cloned(),
        _ => None,
    };
    let inherent = {
        let mut copied = Vec::new();
        copied
            .try_reserve_exact(inherent.len())
            .map_err(|_| super::Error::Allocation)?;
        copied.extend(inherent.iter().cloned());
        copied.into_boxed_slice()
    };
    let given = match outcome.representability() {
        Representability::Struct(plan) => plan.given(),
        Representability::Enum(plan) => plan.given(),
        _ => &[],
    };
    let given = {
        let mut copied = Vec::new();
        copied
            .try_reserve_exact(given.len())
            .map_err(|_| super::Error::Allocation)?;
        copied.extend_from_slice(given);
        copied.into_boxed_slice()
    };
    let (parameters, defaults, copyable, default, debug, clone, compare, shape) =
        match outcome.representability() {
            Representability::Struct(plan) => (
                parameters(plan.parameters())?,
                defaults(plan.parameters())?,
                plan.copy(),
                plan.default(),
                plan.debug(),
                plan.cloneable(),
                [
                    plan.partial_eq(),
                    plan.eq(),
                    plan.hash(),
                    plan.partial_ord(),
                    plan.ord(),
                ],
                {
                    let (fields, withheld) = struct_fields(plan)?;
                    Shape::Struct {
                        form: form(plan.form()),
                        constructor: plan
                            .constructor()
                            .map(rawr_identity::Selector::try_clone)
                            .transpose()?,
                        fields,
                        constructible: plan.constructible(),
                        unsupported: unsupported(plan.unsupported()),
                        withheld,
                    }
                },
            ),
            Representability::Enum(plan) => {
                let mut variants = Vec::new();
                variants
                    .try_reserve_exact(plan.variants().len())
                    .map_err(|_| super::Error::Allocation)?;
                for variant in plan.variants() {
                    variants.push(Variant {
                        name: copy(variant.name())?,
                        fields: fields(variant.fields(), plan.parameters())?,
                        constructible: variant.constructible(),
                        selector: variant.selector().try_clone()?,
                        unsupported: unsupported(variant.unsupported()),
                    });
                }
                (
                    parameters(plan.parameters())?,
                    defaults(plan.parameters())?,
                    plan.copy(),
                    plan.default(),
                    plan.debug(),
                    plan.cloneable(),
                    [
                        plan.partial_eq(),
                        plan.eq(),
                        plan.hash(),
                        plan.partial_ord(),
                        plan.ord(),
                    ],
                    Shape::Enum {
                        variants: variants.into_boxed_slice(),
                        non_exhaustive: plan.non_exhaustive(),
                    },
                )
            }
            Representability::Value(_)
            | Representability::Function(_)
            | Representability::Method(_)
            | Representability::Constant(_)
            | Representability::FunctionItem(_)
            | Representability::Invocation(_)
            | Representability::Excluded(_)
            | Representability::Rejected(_) => return Ok(None),
        };
    Ok(Some(TypeDefinition::new(
        copy(path)?,
        TypeBody {
            identity: *definition.as_bytes(),
            parameters,
            defaults,
            copy: copyable,
            default,
            debug,
            clone,
            partial_eq: compare[0],
            eq: compare[1],
            hash: compare[2],
            partial_ord: compare[3],
            ord: compare[4],
            lifetimes: borrowing.0,
            covariant: borrowing.2,
            given,
            iterator: borrowing.1,
            future,
            future_source,
            error,
            opaque: false,
            associated: Box::default(),
            layout,
            dropped,
            spelled,
            inherent,
            implemented,
            shape,
        },
    )))
}

/// The facade item `outcome` declares at `path`, if any, its case lists
/// converted once in `converted`.
fn item(
    path: &str,
    outcome: crate::classify::Outcome<'_>,
    converted: &mut converted::Converted,
) -> Result<Option<Item>, super::Error> {
    declared(written_item(path, outcome, converted)).map(Option::flatten)
}

fn written_item(
    path: &str,
    outcome: crate::classify::Outcome<'_>,
    converted: &mut converted::Converted,
) -> Result<Option<Item>, Unwritten> {
    use rawr_identity::Selector;
    // Whether the callable form is written: one Rawr can't write leaves
    // only the form a value fills, as iced_test's `Simulator::click(S)`
    // takes a `&str` through `Selector`, which it also implements for
    // closures over a `Candidate<'_>` (#1678).
    let mut callable_written = true;
    let (kind, signature) = match outcome.representability() {
        Representability::Function(plan) => (
            match outcome.identity().selector() {
                Selector::Function { .. } => ItemKind::Function,
                Selector::AssociatedFunction { .. } => ItemKind::AssociatedFunction,
                _ => return Ok(None),
            },
            signature(plan.signature(), converted)?,
        ),
        Representability::Method(plan) => (
            match plan.receiver() {
                rawr_identity::ownership::Receiver::Owned => ItemKind::OwnedMethod,
                rawr_identity::ownership::Receiver::Shared => ItemKind::SharedMethod,
                rawr_identity::ownership::Receiver::Mutable => ItemKind::MutableMethod,
            },
            signature(plan.signature(), converted)?,
        ),
        Representability::Constant(plan) => (
            match outcome.identity().selector() {
                Selector::Constant { .. } => ItemKind::Constant,
                Selector::AssociatedConstant { .. } => ItemKind::AssociatedConstant,
                _ => return Ok(None),
            },
            Signature {
                parameters: Box::default(),
                bounds: Box::default(),
                inputs: Box::default(),
                output: ty(plan.ty(), &[])?,
                relations: Box::default(),
                guard: None,
                scope: None,
                lends: Box::default(),
                crossing: false,
                slotted: Box::default(),
                instance: None,
                opaques: Box::default(),
                lengths: Box::default(),
                shown: Box::default(),
                receiver: Box::default(),
            },
        ),
        Representability::Value(_)
        | Representability::Struct(_)
        | Representability::Enum(_)
        | Representability::Excluded(_)
        | Representability::Rejected(_) => return Ok(None),
        Representability::FunctionItem(plan) => (
            match outcome.identity().selector() {
                Selector::Function { .. } => ItemKind::Function,
                Selector::AssociatedFunction { .. } => ItemKind::AssociatedFunction,
                // A generic method Rawr calls at the types it infers: every
                // parameter a type, the one callable a script closure fills,
                // as Freya's `on_press` takes (D551.6), or a callable a
                // script function fills by a slot, as `Frame::with_save(&mut
                // self, f: impl FnOnce(&mut Frame) -> R)` takes (D594).
                Selector::Method { .. }
                    if (plan.class().is_none()
                        || plan.call().is_some()
                        || !plan.crossings().is_empty())
                        && plan.signature().parameters().iter().all(|parameter| {
                            parameter.kind() == representability::signature::Kind::Type
                                || plan
                                    .call()
                                    .into_iter()
                                    .chain(plan.crossings())
                                    .any(|call| call.parameter() == parameter.index())
                        }) =>
                {
                    match plan.receiver() {
                        Some(rawr_identity::ownership::Receiver::Owned) => ItemKind::OwnedMethod,
                        Some(rawr_identity::ownership::Receiver::Shared) => ItemKind::SharedMethod,
                        Some(rawr_identity::ownership::Receiver::Mutable) => {
                            ItemKind::MutableMethod
                        }
                        None => return Ok(None),
                    }
                }
                Selector::Method { .. } => return Ok(None),
                _ => return Ok(None),
            },
            // A script function fills each callable as a slot (D594).
            item_signature(plan, converted)?,
        ),
        // A callable parameter whose closure Rawr can't make, and that no
        // script function fills by a slot (D594), leaves the item
        // uncallable, as cosmic text's `with_buffer_mut` is. iced's
        // `Task::sip` takes two callables, each filled by a slot.
        Representability::Invocation(plan)
            if plan.item().values().is_none()
                && plan.call().is_none()
                && plan.item().crossings().is_empty()
                && plan.signature().parameters().iter().any(|parameter| {
                    parameter.kind() == representability::signature::Kind::Callable
                }) =>
        {
            return Ok(None);
        }
        Representability::Invocation(plan) => (
            match outcome.identity().selector() {
                Selector::AssociatedFunction { .. } => ItemKind::AssociatedFunction,
                Selector::Method { .. } => match plan.receiver() {
                    Some(rawr_identity::ownership::Receiver::Owned) => ItemKind::OwnedMethod,
                    Some(rawr_identity::ownership::Receiver::Shared) => ItemKind::SharedMethod,
                    Some(rawr_identity::ownership::Receiver::Mutable) => ItemKind::MutableMethod,
                    None => return Ok(None),
                },
                _ => return Ok(None),
            },
            // A closure the item takes, as `PaneGrid::new(&state, view)`'s,
            // is the closure's type, as a function item's is, and a script
            // function fills it as a slot (D594), as iced's
            // `Application::subscription` takes one.
            match (item_signature(plan.item(), converted), plan.item().values()) {
                (Ok(signature), _) if !unfilled_callable(plan.item()) => signature,
                (Ok(_) | Err(Unwritten::Type), Some(values)) => {
                    callable_written = false;
                    item_signature(values, converted)?
                }
                (Ok(_), None) => return Ok(None),
                (Err(error), _) => return Err(error),
            },
        ),
    };
    let values = match outcome.representability() {
        Representability::FunctionItem(plan) => plan.values(),
        Representability::Invocation(plan) => plan.item().values(),
        _ => None,
    };
    let mut values = values
        .map(|values| item_signature(values, converted))
        .transpose()?;
    // A callable no closure or slot fills leaves only the form a value
    // fills, as iced's `selector::find(S)` takes a widget `Id` through
    // `Selector`, which iced also implements for `FnMut` closures.
    let signature = match (outcome.representability(), values.take()) {
        (Representability::FunctionItem(plan), Some(form)) if unfilled_callable(plan) => form,
        (Representability::Invocation(_), Some(_)) if !callable_written => signature,
        (_, form) => {
            values = form;
            signature
        }
    };
    // A method of a generic impl that fixes none of its receiver's type
    // arguments leads its signature with the impl's parameters the receiver
    // gives, in its type's argument order, whatever the impl names them.
    let mut signature = signature;
    if let Representability::Invocation(plan) = outcome.representability()
        && plan.receiver().is_some()
        && signature.instance.is_none()
    {
        signature.receiver = receiver_parameters(plan)?;
    }
    Ok(Some(Item {
        path: copy(path)?,
        body: std::sync::Arc::new(ItemBody {
            kind,
            selector: outcome.identity().selector().try_clone()?,
            signature,
            values,
            member: outcome.member(),
            trait_of: outcome.trait_of(),
            std_trait: outcome.std_trait().map(Box::from),
        }),
    }))
}

/// Whether `plan` takes a callable that neither a script closure nor a
/// script function's slot fills.
fn unfilled_callable(plan: &representability::callable::Item) -> bool {
    plan.call().is_none()
        && plan.crossings().is_empty()
        && plan
            .signature()
            .parameters()
            .iter()
            .any(|parameter| parameter.kind() == representability::signature::Kind::Callable)
}

/// The signature of a generic item: a closure it takes is the closure's
/// type, and a script function fills each callable as a slot (D594).
fn item_signature(
    plan: &representability::callable::Item,
    converted: &mut converted::Converted,
) -> Result<Signature, Unwritten> {
    if plan.crossings().is_empty() {
        match plan.call() {
            Some(call) => callable_signature(plan.signature(), &[call], converted),
            None => signature(plan.signature(), converted),
        }
    } else {
        let calls = plan.crossings().iter().collect::<Vec<_>>();
        let mut signature = callable_signature(plan.signature(), &calls, converted)?;
        signature.crossing = true;
        signature.slotted = plan
            .signature()
            .inputs()
            .iter()
            .enumerate()
            .filter(|(_, input)| {
                calls.iter().any(|call| {
                    call.pointer()
                        && **input == representability::convert::Type::Parameter(call.parameter())
                })
            })
            .filter_map(|(position, _)| u32::try_from(position).ok())
            .collect();
        Ok(signature)
    }
}

fn signature(
    source: &representability::signature::Signature,
    converted: &mut converted::Converted,
) -> Result<Signature, Unwritten> {
    // A future parameter is no type parameter of Rawr's signature: its
    // input is the core future of its synthetic output (D527).
    let kept = source
        .parameters()
        .iter()
        .filter(|parameter| parameter.kind() != representability::signature::Kind::Future)
        .cloned()
        .collect::<Vec<_>>();
    let parameters = parameters(&kept)?;
    let bounds = bounds(&kept)?;
    let mut inputs = Vec::new();
    inputs
        .try_reserve_exact(source.inputs().len())
        .map_err(|_| super::Error::Allocation)?;
    for input in source.inputs() {
        inputs.push(item_input_ty(input, source.parameters())?);
    }
    Ok(Signature {
        parameters,
        bounds,
        inputs: inputs.into_boxed_slice(),
        output: ty(source.output(), source.parameters())?,
        relations: relations(source, converted)?,
        guard: source.guard(),
        scope: source.scope(),
        lends: source.lends().into(),
        crossing: false,
        slotted: Box::default(),
        instance: fixed_instance(source)?,
        opaques: source.opaques().into(),
        lengths: lengths(&kept)?,
        shown: shown(&kept)?,
        receiver: Box::default(),
    })
}

/// The signature's relations, their impl parameters as variables. A
/// relation on a parameter the signature does not keep is dropped.
fn relations(
    source: &representability::signature::Signature,
    converted: &mut converted::Converted,
) -> Result<Box<[Relation]>, Unwritten> {
    use representability::signature::IMPL_PARAMETER;
    fn pattern(
        source: &representability::convert::Type,
        parameters: &[representability::signature::Parameter],
    ) -> Result<Type, Unwritten> {
        Ok(match source {
            representability::convert::Type::Parameter(index) if index & IMPL_PARAMETER != 0 => {
                Type::Variable(index & !IMPL_PARAMETER)
            }
            representability::convert::Type::Range(element) => {
                Type::Range(Box::new(pattern(element, parameters)?))
            }
            representability::convert::Type::Option(element) => {
                Type::Option(Box::new(pattern(element, parameters)?))
            }
            // A `Result` or `Vec` of them, as `impl<C, T, E> FromSpread<
            // Result<T, E>> for Result<C, E>` and `impl<T> FromSpread<T> for
            // Vec<T>` are for.
            representability::convert::Type::Result(ok, err) => Type::Result(
                Box::new(pattern(ok, parameters)?),
                Box::new(pattern(err, parameters)?),
            ),
            representability::convert::Type::Sequence {
                element,
                owned: true,
                length: None,
            } => Type::Array(Box::new(pattern(element, parameters)?)),
            // A `&str` an implementation is for, as iced_test's `impl
            // Selector for &str` is: the string the program lends (#1678).
            representability::convert::Type::Builtin(
                representability::convert::Builtin::Str
                | representability::convert::Builtin::StaticStr,
            ) => input_ty(source, parameters)?,
            // A crate type that names the impl's own parameters, as
            // `Text<'a, Theme, Renderer>` of `From<Text<..>> for Element<..>`.
            representability::convert::Type::Nominal {
                definition,
                arguments,
            } => Type::Nominal {
                identity: *definition.as_bytes(),
                arguments: arguments
                    .iter()
                    .map(|argument| pattern(argument, parameters))
                    .collect::<Result<_, _>>()?,
            },
            other => ty(other, parameters)?,
        })
    }
    let parameters = source.parameters();
    let mut output = Vec::new();
    output
        .try_reserve_exact(source.relations().len())
        .map_err(|_| super::Error::Allocation)?;
    for relation in source.relations() {
        let Some(parameter) = parameters
            .iter()
            .find(|parameter| parameter.index() == relation.parameter())
        else {
            continue;
        };
        let Ok(arguments) = relation
            .arguments()
            .iter()
            .map(|argument| pattern(argument, parameters))
            .collect::<Result<Box<[_]>, _>>()
        else {
            continue;
        };
        let converted::Converted {
            relations,
            projections,
        } = &mut *converted;
        let cases = relations.convert(relation.shared_cases(), parameters, || {
            let mut cases = Vec::new();
            cases
                .try_reserve_exact(relation.cases().len())
                .map_err(|_| super::Error::Allocation)?;
            for case in relation.cases() {
                let Ok(this) = pattern(case.this(), parameters) else {
                    continue;
                };
                let Ok(implemented) = case
                    .arguments()
                    .iter()
                    .map(|argument| pattern(argument, parameters))
                    .collect::<Result<Box<[_]>, _>>()
                else {
                    continue;
                };
                let mut written = Vec::new();
                for projection in case.projections() {
                    let (Ok(ty), Ok(value)) = (
                        pattern(projection.ty(), parameters),
                        pattern(projection.value(), parameters),
                    ) else {
                        continue;
                    };
                    let cases =
                        projections.convert(projection.shared_cases(), parameters, || {
                            Ok::<_, super::Error>(
                                projection
                                    .cases()
                                    .iter()
                                    .map(|(this, at)| {
                                        Some((
                                            pattern(this, parameters).ok()?,
                                            pattern(at, parameters).ok()?,
                                        ))
                                    })
                                    .collect::<Option<_>>(),
                            )
                        })?;
                    let Some(cases) = cases else {
                        continue;
                    };
                    written.push(ImplProjection {
                        ty,
                        value,
                        cases,
                        associated: projection.associated().cloned(),
                    });
                }
                cases.push(Case {
                    this,
                    arguments: implemented,
                    projections: written.into_boxed_slice(),
                });
            }
            Ok::<_, super::Error>(std::sync::Arc::from(cases))
        })?;
        if cases.is_empty()
            && relation.trait_identity().is_none()
            && relation.associated().is_none()
        {
            continue;
        }
        // A case the facade can't write leaves the rest short of every impl.
        let exhaustive = relation.is_exhaustive() && cases.len() == relation.cases().len();
        output.push(Relation {
            parameter: copy(parameter.name())?,
            arguments,
            cases,
            trait_identity: relation.trait_identity(),
            associated: relation.associated().cloned(),
            std_trait: relation.std_trait().map(copy).transpose()?,
            exhaustive,
        });
    }
    Ok(output.into_boxed_slice())
}

/// A generic item's signature whose callable parameter takes a script
/// closure: the parameter is the closure's type, and is no type parameter.
/// Nor is a future parameter beside it, as `Task::perform`'s (`signature`).
fn callable_signature(
    source: &representability::signature::Signature,
    calls: &[&representability::callable::Call],
    converted: &mut converted::Converted,
) -> Result<Signature, Unwritten> {
    let kept = source
        .parameters()
        .iter()
        .filter(|parameter| {
            parameter.kind() != representability::signature::Kind::Future
                && calls
                    .iter()
                    .all(|call| parameter.index() != call.parameter())
        })
        .cloned()
        .collect::<Vec<_>>();
    let parameters = parameters(&kept)?;
    let bounds = bounds(&kept)?;
    let all = source.parameters();
    let closure = |call: &representability::callable::Call| -> Result<Type, Unwritten> {
        let input = match call.inputs() {
            [] => Type::Unit,
            [single] => ty(single, all)?,
            many => Type::Tuple(
                many.iter()
                    .map(|input| ty(input, all))
                    .collect::<Result<Box<[_]>, _>>()?,
            ),
        };
        Ok(Type::Callable {
            input: Box::new(input),
            output: Box::new(ty(call.output(), all)?),
        })
    };
    let mut inputs = Vec::new();
    inputs
        .try_reserve_exact(source.inputs().len())
        .map_err(|_| super::Error::Allocation)?;
    for input in source.inputs() {
        let made = |input: &representability::convert::Type| {
            calls
                .iter()
                .find(|call| *input == representability::convert::Type::Parameter(call.parameter()))
        };
        inputs.push(match input {
            input if let Some(call) = made(input) => closure(call)?,
            // An `Option` of a closure, as `on_toggle_maybe(Option<F>)`.
            representability::convert::Type::Option(inner) if let Some(call) = made(inner) => {
                Type::Option(Box::new(closure(call)?))
            }
            // A borrow of one, as a borrowed callable's object is read
            // (`&mut dyn FnMut(..)` of iced's `Operation::traverse`).
            representability::convert::Type::Borrowed { mutable, ty: inner }
                if let Some(call) = made(inner) =>
            {
                Type::Reference {
                    mutable: *mutable,
                    target: Box::new(closure(call)?),
                }
            }
            input => item_input_ty(input, all)?,
        });
    }
    Ok(Signature {
        parameters,
        bounds,
        inputs: inputs.into_boxed_slice(),
        output: ty(source.output(), all)?,
        // A literal's argument settles by its other parameters' bounds, as
        // `on_resize(10, ..)`'s `impl Into<Pixels>` does.
        relations: relations(source, converted)?,
        guard: source.guard(),
        scope: source.scope(),
        lends: source.lends().into(),
        crossing: false,
        slotted: Box::default(),
        instance: fixed_instance(source)?,
        opaques: source.opaques().into(),
        lengths: lengths(&kept)?,
        shown: shown(&kept)?,
        receiver: Box::default(),
    })
}

/// The receiver's type a method's impl fixes, when one of its arguments
/// is more than a parameter, as `impl<T> Task<Option<T>>` fixes
/// `Task<Option<T>>` and `impl From<Text<'a, Theme>> for Slot<'a, M>`
/// fixes the receiver of `Text`'s `into` to the crate's own `Theme`: which
/// form of an overloaded method a receiver takes, and the arguments the
/// receiver's type left open, as rustc's impl selection binds them. A
/// receiver that names a parameter the signature declares no type
/// parameter for, as an opaque program's members name the callables
/// `timed(..)` captured, fixes no form a call can name.
fn fixed_instance(
    source: &representability::signature::Signature,
) -> Result<Option<Type>, Unwritten> {
    use representability::convert::Type as Converted;
    fn names_parameter(ty: &Converted, matching: &dyn Fn(u32) -> bool) -> bool {
        let names = |ty: &Converted| names_parameter(ty, matching);
        match ty {
            Converted::Parameter(index) => matching(*index),
            Converted::Nominal { arguments, .. }
            | Converted::Tuple(arguments)
            | Converted::Script { arguments, .. } => arguments.iter().any(names),
            Converted::Option(element)
            | Converted::Borrowed { ty: element, .. }
            | Converted::Range(element)
            | Converted::Sequence { element, .. } => names(element),
            Converted::Result(ok, err) => names(ok) || names(err),
            _ => false,
        }
    }
    let Some(instance @ Converted::Nominal { arguments, .. }) = source.instance() else {
        return Ok(None);
    };
    let undeclared = |index: u32| {
        !source.parameters().iter().any(|parameter| {
            parameter.index() == index
                && parameter.kind() == representability::signature::Kind::Type
        })
    };
    if names_parameter(instance, &undeclared)
        || arguments
            .iter()
            .all(|argument| matches!(argument, Converted::Parameter(_)))
    {
        return Ok(None);
    }
    Ok(Some(ty(instance, source.parameters())?))
}

fn fields(
    source: &[representability::structure::Field],
    parameters: &[representability::signature::Parameter],
) -> Result<Box<[Field]>, Unwritten> {
    let mut output = Vec::new();
    output
        .try_reserve_exact(source.len())
        .map_err(|_| super::Error::Allocation)?;
    for field in source {
        output.push(Field {
            name: copy(field.name())?,
            ty: ty(field.ty(), parameters)?,
            selector: field.selector().try_clone()?,
            visibility: FieldVisibility::Public,
            family: Family::Fixed,
        });
    }
    Ok(output.into_boxed_slice())
}

/// A struct's fields, and the names of its private fields rawr holds no
/// value of (`struct_fields`).
type Carried = (Box<[Field]>, Box<[Box<str>]>);

/// Every field of the struct `plan` gives, in declared order (D1193.1):
/// its public fields as its API has them, and each private one rawr holds
/// a value of with its own selector, each with its visibility and its
/// family. Beside them, the names of the private fields rawr holds no
/// value of, which a program's E0616 names all the same. A plan with no
/// shape record gives its public fields alone.
fn struct_fields(plan: &representability::structure::Plan) -> Result<Carried, Unwritten> {
    let public = fields(plan.fields(), plan.parameters())?;
    if plan.shape().is_empty() {
        return Ok((public, Box::default()));
    }
    let mut public = public.into_vec().into_iter().map(Some).collect::<Vec<_>>();
    let mut output = Vec::new();
    output
        .try_reserve_exact(plan.shape().len())
        .map_err(|_| super::Error::Allocation)?;
    let mut withheld = Vec::new();
    for declared in plan.shape() {
        if declared.public() {
            // A public field rawr can't hold is the plan's `unsupported`.
            if let Some(mut field) = public
                .iter_mut()
                .find(|field| {
                    field
                        .as_ref()
                        .is_some_and(|field| *field.name == *declared.name())
                })
                .and_then(Option::take)
            {
                field.family = declared.family();
                output.push(field);
            }
            continue;
        }
        let held = match declared.ty().map(|held| ty(held, plan.parameters())) {
            Some(Ok(held)) => Some(held),
            Some(Err(Unwritten::Failed(error))) => return Err(Unwritten::Failed(error)),
            Some(Err(Unwritten::Type)) | None => None,
        };
        let Some(held) = held else {
            withheld
                .try_reserve(1)
                .map_err(|_| super::Error::Allocation)?;
            withheld.push(copy(declared.name())?);
            continue;
        };
        output.push(Field {
            name: copy(declared.name())?,
            ty: held,
            selector: rawr_identity::Selector::StructField(rawr_identity::Field::new(
                declared.index(),
                copy(declared.name())?,
            )),
            visibility: FieldVisibility::Private,
            family: declared.family(),
        });
    }
    // A public field the shape doesn't list stays, as its API has it.
    output.extend(public.into_iter().flatten());
    Ok((output.into_boxed_slice(), withheld.into_boxed_slice()))
}

fn parameters(
    source: &[representability::signature::Parameter],
) -> Result<Box<[Box<str>]>, super::Error> {
    let mut output = Vec::new();
    output
        .try_reserve_exact(source.len())
        .map_err(|_| super::Error::Allocation)?;
    for parameter in source {
        output.push(copy(parameter.name())?);
    }
    Ok(output.into_boxed_slice())
}

/// How rustc spells each parameter among `source` that Rawr names, by its
/// name, in order.
fn shown(source: &[representability::signature::Parameter]) -> Result<Shown, super::Error> {
    let mut output = Vec::new();
    for parameter in source {
        let Some(shown) = parameter.renamed() else {
            continue;
        };
        output
            .try_reserve(1)
            .map_err(|_| super::Error::Allocation)?;
        output.push((copy(parameter.name())?, copy(shown)?));
    }
    Ok(output.into_boxed_slice())
}

/// The names of `plan`'s leading parameters, its impl's that its receiver's
/// type arguments give, in order.
fn receiver_parameters(
    plan: &representability::callable::Invocation,
) -> Result<Box<[Box<str>]>, super::Error> {
    let parameters = plan
        .signature()
        .parameters()
        .get(..plan.container_parameters())
        .unwrap_or_default();
    let mut output = Vec::new();
    output
        .try_reserve_exact(parameters.len())
        .map_err(|_| super::Error::Allocation)?;
    for parameter in parameters {
        output.push(copy(parameter.name())?);
    }
    Ok(output.into_boxed_slice())
}

/// The names of the const parameters among `source`, in order.
fn lengths(
    source: &[representability::signature::Parameter],
) -> Result<Box<[Box<str>]>, super::Error> {
    let mut output = Vec::new();
    for parameter in source
        .iter()
        .filter(|parameter| parameter.kind() == representability::signature::Kind::Constant)
    {
        output
            .try_reserve(1)
            .map_err(|_| super::Error::Allocation)?;
        output.push(copy(parameter.name())?);
    }
    Ok(output.into_boxed_slice())
}

/// Each parameter's default type, or none when no parameter has one.
fn defaults(
    source: &[representability::signature::Parameter],
) -> Result<Box<[Option<Type>]>, Unwritten> {
    if source.iter().all(|parameter| parameter.default().is_none()) {
        return Ok(Box::default());
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(source.len())
        .map_err(|_| super::Error::Allocation)?;
    for parameter in source {
        output.push(
            parameter
                .default()
                .map(|default| ty(default, source))
                .transpose()?,
        );
    }
    Ok(output.into_boxed_slice())
}

/// An item's input: a `Cow<'a, str>` is its own type (`Type::Text`), and
/// another is `input_ty`'s.
fn item_input_ty(
    source: &representability::convert::Type,
    parameters: &[representability::signature::Parameter],
) -> Result<Type, Unwritten> {
    use representability::convert::{Builtin, Type as Source};
    if matches!(source, Source::Builtin(Builtin::Text)) {
        return Ok(Type::Text);
    }
    input_ty(source, parameters)
}

/// An item's input. A `&str` or `&'static str` is a shared reference to
/// the string, as rustc sees it, so it stays apart from a `String` input:
/// iced's `Id::from` has both, and the argument picks one. A `&str` an
/// input holds, as a future's `Option<&str>` or `(&str, &Cache)` does,
/// is a borrow there too (#677), as the program's checker reads it.
fn input_ty(
    source: &representability::convert::Type,
    parameters: &[representability::signature::Parameter],
) -> Result<Type, Unwritten> {
    use representability::convert::{Builtin, Type as Source};
    Ok(match source {
        Source::Builtin(Builtin::Str | Builtin::StaticStr) => Type::Reference {
            mutable: false,
            target: Box::new(Type::String),
        },
        Source::Option(element) => Type::Option(Box::new(input_ty(element, parameters)?)),
        Source::Tuple(members) => {
            let mut converted = Vec::new();
            converted
                .try_reserve_exact(members.len())
                .map_err(|_| super::Error::Allocation)?;
            for member in members {
                converted.push(input_ty(member, parameters)?);
            }
            Type::Tuple(converted.into_boxed_slice())
        }
        // A shared borrow of a tuple that holds borrows, as log's `&(&str,
        // &'static str, ..)`: a borrow of the tuple of what each lends.
        Source::Borrowed {
            mutable: false,
            ty: target,
        } if matches!(**target, Source::Tuple(_)) => Type::Reference {
            mutable: false,
            target: Box::new(input_ty(target, parameters)?),
        },
        source => ty(source, parameters)?,
    })
}

/// Why a type isn't written into a facade declaration.
enum Unwritten {
    /// A type no declaration names, as a type rustc infers at a call, a
    /// script type's proxy, or a parameter the declaration doesn't
    /// declare: the facade leaves the declaration out.
    Type,
    Failed(super::Error),
}

impl From<super::Error> for Unwritten {
    fn from(error: super::Error) -> Self {
        Self::Failed(error)
    }
}

impl From<rawr_identity::Allocation> for Unwritten {
    fn from(error: rawr_identity::Allocation) -> Self {
        Self::Failed(error.into())
    }
}

/// The declaration `written` gives, or none when it names a type no
/// declaration names (`Unwritten::Type`).
fn declared<T>(written: Result<T, Unwritten>) -> Result<Option<T>, super::Error> {
    match written {
        Ok(declaration) => Ok(Some(declaration)),
        Err(Unwritten::Type) => Ok(None),
        Err(Unwritten::Failed(error)) => Err(error),
    }
}

fn ty(
    source: &representability::convert::Type,
    parameters: &[representability::signature::Parameter],
) -> Result<Type, Unwritten> {
    use representability::convert::{Builtin, Type as Source};
    Ok(match source {
        Source::Inferred => return Err(Unwritten::Type),
        Source::Projection {
            base,
            principal,
            name,
        } => Type::Projection {
            base: Box::new(ty(base, parameters)?),
            identity: *principal.as_bytes(),
            name: copy(name)?,
        },
        Source::Object(object) => {
            let mut arguments = Vec::new();
            arguments
                .try_reserve_exact(object.arguments().len() + object.bindings().len())
                .map_err(|_| super::Error::Allocation)?;
            for argument in object
                .arguments()
                .iter()
                .chain(object.bindings().iter().map(|binding| binding.ty()))
            {
                arguments.push(ty(argument, parameters)?);
            }
            Type::Object {
                pointer: object.pointer(),
                identity: *object.principal().as_bytes(),
                arguments: arguments.into_boxed_slice(),
                bound: object
                    .bindings()
                    .iter()
                    .map(|binding| Box::from(binding.name()))
                    .collect(),
                auto: object.auto().into(),
            }
        }
        Source::Unit => Type::Unit,
        Source::Never => Type::Never,
        Source::Constant(constant) => Type::Constant(copy(constant)?),
        Source::Builtin(Builtin::Bool) => Type::Bool,
        Source::Builtin(Builtin::Char) => Type::Char,
        Source::Builtin(Builtin::F64) => Type::F64,
        Source::Builtin(Builtin::I64) => Type::I64,
        Source::Builtin(Builtin::InclusiveRange) => Type::InclusiveRange,
        Source::Builtin(Builtin::String | Builtin::Str | Builtin::StaticStr | Builtin::Text) => {
            Type::String
        }
        Source::Builtin(Builtin::Arguments) => Type::Arguments,
        Source::Builtin(builtin) => Type::Primitive(builtin.rust_name().unwrap_or_default().into()),
        Source::Nominal {
            definition,
            arguments,
        } => {
            let mut converted = Vec::new();
            converted
                .try_reserve_exact(arguments.len())
                .map_err(|_| super::Error::Allocation)?;
            for argument in arguments {
                converted.push(ty(argument, parameters)?);
            }
            Type::Nominal {
                identity: *definition.as_bytes(),
                arguments: converted.into_boxed_slice(),
            }
        }
        Source::FunctionItem { input, output } => Type::FunctionItem {
            input: Box::new(ty(input, parameters)?),
            output: Box::new(ty(output, parameters)?),
        },
        Source::ProfileMessage { payload, .. } => ty(payload, parameters)?,
        Source::Borrowed {
            mutable,
            ty: target,
        } => Type::Reference {
            mutable: *mutable,
            target: Box::new(ty(target, parameters)?),
        },
        Source::Option(element) => Type::Option(Box::new(ty(element, parameters)?)),
        Source::Range(element) => Type::Range(Box::new(ty(element, parameters)?)),
        Source::Result(ok, err) => Type::Result(
            Box::new(ty(ok, parameters)?),
            Box::new(ty(err, parameters)?),
        ),
        Source::Sequence {
            element,
            length: Some(length),
            ..
        } => Type::FixedArray {
            element: Box::new(ty(element, parameters)?),
            length: *length,
        },
        Source::ConstArray { element, parameter } => {
            let parameter = parameters
                .iter()
                .find(|declared| declared.index() == *parameter)
                .ok_or(Unwritten::Type)?;
            Type::ConstArray {
                element: Box::new(ty(element, parameters)?),
                length: copy(parameter.name())?,
            }
        }
        // `&[&'static str]`: a slice of `&str`.
        Source::Sequence {
            element,
            owned: false,
            ..
        } if matches!(
            **element,
            Source::Builtin(Builtin::Str | Builtin::StaticStr)
        ) =>
        {
            Type::Slice(Box::new(input_ty(element, parameters)?))
        }
        Source::Sequence {
            element,
            owned: false,
            ..
        } => Type::Slice(Box::new(ty(element, parameters)?)),
        Source::Sequence { element, .. } => Type::Array(Box::new(ty(element, parameters)?)),
        Source::Tuple(members) => {
            let mut converted = Vec::new();
            converted
                .try_reserve_exact(members.len())
                .map_err(|_| super::Error::Allocation)?;
            for member in members {
                converted.push(ty(member, parameters)?);
            }
            Type::Tuple(converted.into_boxed_slice())
        }
        Source::Parameter(index) => {
            let parameter = parameters
                .iter()
                .find(|parameter| parameter.index() == *index)
                .ok_or(Unwritten::Type)?;
            Type::Parameter(copy(parameter.name())?)
        }
        // A script type's proxy fills a call's instance, never a facade's
        // declaration.
        Source::Script { .. } => return Err(Unwritten::Type),
    })
}

fn form(source: rawr_import_vocabulary::api::model::FieldForm) -> Form {
    match source {
        rawr_import_vocabulary::api::model::FieldForm::Unit => Form::Unit,
        rawr_import_vocabulary::api::model::FieldForm::Tuple => Form::Tuple,
        rawr_import_vocabulary::api::model::FieldForm::Record => Form::Record,
    }
}

/// `segments` joined by `::`. An export's path has at least one, as
/// extraction admits only such exports.
fn path<'a>(segments: impl ExactSizeIterator<Item = &'a str>) -> Box<str> {
    let mut output = String::new();
    for segment in segments {
        if !output.is_empty() {
            output.push_str("::");
        }
        output.push_str(segment);
    }
    output.into_boxed_str()
}

fn copy(source: &str) -> Result<Box<str>, super::Error> {
    let mut output = String::new();
    output
        .try_reserve_exact(source.len())
        .map_err(|_| super::Error::Allocation)?;
    output.push_str(source);
    Ok(output.into_boxed_str())
}

#[cfg(test)]
mod std_reexport_tests {
    use super::StdReexport;

    fn reexport(path: &str, std: &str) -> StdReexport {
        StdReexport {
            root: "__rawr_source_nom".into(),
            path: path.into(),
            std: std.into(),
        }
    }

    /// A crate's re-export of a std module, as nom's `pub mod lib { pub
    /// mod std { pub use std::{collections, vec}; } }`, reaches all that
    /// lies below it at std's own path: its table holds that re-export,
    /// and neither a re-export nor a module of the sysroot below it, so no
    /// module of it is declared without its parent (D1211.6).
    #[test]
    fn a_reexported_std_module_holds_what_lies_below_it() {
        let reexports = super::outermost(vec![
            reexport("lib::std::collections", "std::collections"),
            reexport(
                "lib::std::collections::binary_heap",
                "std::collections::binary_heap",
            ),
            reexport(
                "lib::std::collections::binary_heap::BinaryHeap",
                "std::collections::binary_heap::BinaryHeap",
            ),
            reexport("lib::std::vec", "std::vec"),
        ]);
        let paths = reexports
            .iter()
            .map(|reexport| &*reexport.path)
            .collect::<Vec<_>>();
        assert_eq!(paths, ["lib::std::collections", "lib::std::vec"]);
        assert!(super::below_std(
            &reexports,
            "__rawr_source_nom",
            "lib::std::collections::binary_heap"
        ));
        assert!(!super::below_std(
            &reexports,
            "__rawr_source_nom",
            "lib::std"
        ));
        assert!(!super::below_std(
            &reexports,
            "other",
            "lib::std::collections::binary_heap"
        ));
    }
}

#[cfg(test)]
mod resolution_tests {
    use super::{Resolution, Table};

    fn set(identities: &[u8]) -> std::collections::BTreeSet<[u8; 32]> {
        identities.iter().map(|identity| [*identity; 32]).collect()
    }

    /// A table of `root` that declares `declared`, of which `foreign` at a
    /// path into a crate another table holds, and names `named`.
    fn table<'a>(root: &'a str, declared: &[u8], foreign: &[u8], named: &[u8]) -> Table<'a> {
        Table {
            root,
            declared: set(declared),
            foreign: set(foreign),
            shared: set(&[]),
            named: named
                .iter()
                .map(|identity| ([*identity; 32], format!("{root}::item_{identity}").into()))
                .collect(),
        }
    }

    /// A program's facade that names a dependency's type resolves the type
    /// through the dependency's, and each type's home is the table that
    /// holds it.
    #[test]
    fn a_facade_resolves_another_facades_type_through_its_home() {
        let resolution = Resolution::new(&[
            table("app", &[1], &[], &[1, 2]),
            table("dep", &[2], &[], &[2]),
        ])
        .unwrap();
        assert_eq!(resolution.through(0), [([2; 32], 1)]);
        assert!(resolution.through(1).is_empty());
        assert_eq!(
            resolution.homes().collect::<Vec<_>>(),
            [([1; 32], 0), ([2; 32], 1)]
        );
    }

    /// Tables that name each other's types, as iced_core's items
    /// instantiated at a program crate's `Theme` name that crate's type
    /// while its items name iced_core's, each resolve the other's through
    /// it: tables link by identity, with no build order (D1212.2).
    #[test]
    fn tables_naming_each_others_types_resolve_through_each_other() {
        let segment = "__rawr_crate_iced_core__0_14_0_0123456789abcdef";
        let resolution = Resolution::new(&[
            table(segment, &[1], &[], &[1, 2]),
            table("ui", &[2], &[], &[1, 2]),
        ])
        .unwrap();
        assert_eq!(resolution.through(0), [([2; 32], 1)]);
        assert_eq!(resolution.through(1), [([1; 32], 0)]);
    }

    /// A crate of the sysroot no root reaches has no table, so its blanket
    /// impl a type's outcome lists, as alloc's `ToString`, stays where it
    /// is; a crate the graph doesn't hold is an internal error (D1211.2,
    /// D1211.6).
    #[test]
    fn a_sysroot_crate_has_no_table_and_an_unknown_crate_is_an_error() {
        let graph = crate::test_fixture::opaque_left_out_functions();
        let homes = super::Homes::new(&graph);
        let sysroot = graph
            .definition_ids()
            .find(|definition| definition.unit().authority().sysroot().is_some())
            .expect("the fixture names core's `Future`")
            .unit()
            .stable_crate_id()
            .to_owned();
        assert_eq!(homes.of(&sysroot).ok(), Some(None));
        assert!(homes.of("ffffffffffffffff").is_err());
    }

    /// A crate that re-exports another's type through a third crate's
    /// whole-crate module re-export, as harfrust's `pub use
    /// read_fonts::types::Tag` where read_fonts' `types` is `pub use
    /// font_types as types`, declares the type at a path into the table of
    /// the type's own crate, and so do the opaque outputs of its methods,
    /// which each table that holds the type gives: the type resolves
    /// through its own crate's table alone and the opaque types through
    /// the first that declares them, never as a type two tables hold
    /// (D1207.1, D1211.2).
    #[test]
    fn a_type_reexported_through_a_whole_crate_module_is_its_own_crates() {
        let segment = "__rawr_crate_font_types__0_12_7_0123456789abcdef";
        let mut harfrust = table("__rawr_source_harfrust", &[1, 5], &[1], &[1, 2, 5]);
        harfrust.shared = set(&[5]);
        let mut font_types = table(segment, &[1, 5], &[], &[1, 5]);
        font_types.shared = set(&[5]);
        let resolution = Resolution::new(&[
            harfrust,
            font_types,
            table("__rawr_source_skrifa", &[2], &[], &[1, 2]),
        ])
        .unwrap();
        assert_eq!(resolution.through(2), [([1; 32], 1)]);
        let mut unmarked = table("__rawr_source_harfrust", &[1, 5], &[1], &[1, 5]);
        unmarked.shared = set(&[]);
        assert!(matches!(
            Resolution::new(&[unmarked, table(segment, &[1, 5], &[], &[1, 5])]).err(),
            Some(super::Unresolved::Owners { .. })
        ));
    }

    /// A type a crate's public signature names from a crate it never
    /// re-exports, as harfrust's `fn coords(&self) -> &[F2Dot14]` names
    /// font_types' `F2Dot14`, is held by the table of the crate that
    /// defines it, though the outcome that declares it came by a key of
    /// the naming crate: ownership follows the identity's defining unit,
    /// never the key or the route (D1207.1, D1211.2).
    #[test]
    fn a_type_a_signature_names_is_held_by_its_defining_crates_table() {
        let segment = "__rawr_crate_font_types__0_12_7_2fb161679cee6f75";
        let tables = std::collections::HashMap::from([
            (
                Box::from("00000000000000a1"),
                Some(Box::from("__rawr_source_harfrust")),
            ),
            (Box::from("2fb161679cee6f75"), Some(Box::from(segment))),
        ]);
        let defining = std::collections::HashMap::from([([7; 32], Box::from("2fb161679cee6f75"))]);
        let homes = super::Homes {
            tables: &tables,
            defining: &defining,
        };
        // harfrust's key gave the outcome; the type is font_types'.
        let krate = homes.defining(Some(&[7; 32]), "00000000000000a1");
        assert_eq!(homes.get(krate), Some(segment));
        assert_eq!(homes.defining(None, "00000000000000a1"), "00000000000000a1");
        assert_eq!(
            homes.defining(Some(&[8; 32]), "00000000000000a1"),
            "00000000000000a1"
        );
    }

    /// A table holds a type only when it is the table of the type's
    /// defining crate, as `ui`'s `Theme` is `ui`'s table's however
    /// iced_wgpu's table comes to declare it (D1212.1).
    #[test]
    fn a_held_types_table_is_its_defining_crates() {
        let tables = std::collections::HashMap::from([
            (
                Box::from("00000000000000a1"),
                Some(Box::from("__rawr_source_iced_wgpu")),
            ),
            (Box::from("b8d3bee793182116"), Some(Box::from("ui"))),
        ]);
        let defining = std::collections::HashMap::from([([7; 32], Box::from("b8d3bee793182116"))]);
        let homes = super::Homes {
            tables: &tables,
            defining: &defining,
        };
        assert!(homes.holds("ui", &[7; 32]).is_ok());
        let misplaced = homes
            .holds("__rawr_source_iced_wgpu", &[7; 32])
            .unwrap_err();
        assert!(
            matches!(misplaced, super::Unresolved::Misplaced { ref home, .. } if &**home == "ui")
        );
        // A type the graph doesn't define is no crate's to check.
        assert!(homes.holds("__rawr_source_iced_wgpu", &[8; 32]).is_ok());
    }

    /// rand re-exports rand_core's `SeedableRng`, so both tables give the
    /// opaque type the trait method `from_rng<R: RngCore>`'s parameter is.
    /// A table that holds it as shared makes it shared in every table,
    /// whichever comes first, so the two never both hold it (D1211.6,
    /// D1212.2).
    #[test]
    fn an_opaque_type_two_tables_give_is_shared_in_both() {
        let rand = "__rawr_crate_rand__0_8_8_58bea016dbdc066f";
        let rand_core = "__rawr_crate_rand_core__0_6_4_2486490de81cace3";
        let mut first = table(rand, &[1], &[], &[1]);
        first.shared = set(&[1]);
        let resolution = Resolution::new(&[first, table(rand_core, &[1], &[], &[1])]);
        assert!(resolution.is_ok(), "{:?}", resolution.err());
        let mut second = table(rand_core, &[1], &[], &[1]);
        second.shared = set(&[1]);
        let resolution = Resolution::new(&[table(rand, &[1], &[], &[1]), second]);
        assert!(resolution.is_ok(), "{:?}", resolution.err());
    }

    /// A crate's segment names its table in a message as the crate's own
    /// name, as `host::path::public` writes it, never its id (D1211.4).
    #[test]
    fn an_error_names_a_segments_table_by_its_crate() {
        let segment = "__rawr_crate_iced_widget__0_14_0_0123456789abcdef";
        let owners = Resolution::new(&[
            table("iced", &[1], &[], &[]),
            table(segment, &[1], &[], &[]),
        ]);
        let message = owners.err().expect("two tables hold one type").to_string();
        assert!(message.contains("and `iced_widget`"), "{message}");
        assert!(!message.contains(segment), "{message}");
    }

    /// A type two tables both hold, or one a table names that tables
    /// declare only at paths into another crate's table, is an internal
    /// error, never resolved through whichever table comes first
    /// (D1211.2).
    #[test]
    fn a_type_is_held_by_exactly_one_table() {
        let owners = Resolution::new(&[table("a", &[1], &[], &[]), table("b", &[1], &[], &[])]);
        assert!(matches!(
            owners.err(),
            Some(super::Unresolved::Owners { first, second, .. })
                if &*first == "a" && &*second == "b"
        ));
        let unowned = Resolution::new(&[table("a", &[1], &[1], &[]), table("b", &[], &[], &[1])]);
        assert!(matches!(
            unowned.err(),
            Some(super::Unresolved::Unowned { root, .. }) if &*root == "b"
        ));
    }

    /// A crate no root alias opens, as `wgpu_types` behind `wgpu` and
    /// `wgpu_hal`, has its own table under its segment. `wgpu` depends on
    /// `wgpu_hal`, both name `wgpu_types`' types and `wgpu` re-exports
    /// them. Both resolve them through that table, so `wgpu_hal` never
    /// resolves through `wgpu`, which names its types (D1211.2).
    #[test]
    fn siblings_resolve_a_crate_with_no_root_alias_through_its_own_table() {
        let segment = "__rawr_crate_wgpu_types__27_0_1_0123456789abcdef";
        let resolution = Resolution::new(&[
            table("wgpu", &[1, 3], &[3], &[1, 2, 3]),
            table("wgpu_hal", &[2], &[], &[2, 3]),
            table(segment, &[3], &[], &[3]),
        ])
        .unwrap();
        assert_eq!(resolution.through(0), [([2; 32], 1)]);
        assert_eq!(resolution.through(1), [([3; 32], 2)]);
    }

    /// A type a downstream crate re-exports, as `iced` re-exports
    /// `iced_core::Color`, is declared by its table and its own crate's.
    /// A sibling that names it, as `iced_widget` does, resolves it through
    /// the table that holds its crate, though the re-exporting table's
    /// root comes first (D1207.1, D1212.2).
    #[test]
    fn a_reexported_type_resolves_through_the_table_that_holds_its_crate() {
        let resolution = Resolution::new(&[
            table("iced", &[1, 3], &[1], &[1, 2, 3]),
            table("iced_core", &[1], &[], &[1]),
            table("iced_widget", &[2], &[], &[1, 2]),
        ])
        .unwrap();
        assert_eq!(resolution.through(2), [([1; 32], 1)]);
        assert_eq!(resolution.through(0), [([2; 32], 2)]);
    }

    /// A facade whose only item is a type alias, as `pub type Updates =
    /// Vec<check::Update>;` naming another crate's type, names that type
    /// through its target, and resolves the type through the facade that
    /// declares it (#694).
    #[test]
    fn a_type_alias_names_another_facades_type_through_its_target() {
        let update = super::Type::Nominal {
            identity: [2; 32],
            arguments: Box::default(),
        };
        let facade = super::Facade {
            root: "model".into(),
            types: Box::default(),
            items: Box::default(),
            traits: Box::default(),
            builtins: Box::default(),
            variants: Box::default(),
            type_aliases: Box::new([super::TypeAlias {
                path: "extension::registry::Updates".into(),
                parameters: Box::default(),
                defaults: Box::default(),
                target: super::Type::Array(Box::new(update)),
            }]),
            macros: Box::default(),
            derives: Box::default(),
            trait_headers: Box::default(),
            impls: Box::default(),
            std_reexports: Box::default(),
            reexports: Box::default(),
            extensions: Box::default(),
            foreign: Box::default(),
            shared: Box::default(),
            package: None,
        };
        assert_eq!(facade.named(), set(&[2]));
        let resolution =
            Resolution::new(&[facade.table(), table("check", &[2], &[], &[])]).unwrap();
        assert_eq!(resolution.through(0), [([2; 32], 1)]);
        assert!(facade.type_aliases[0].declared(&set(&[2])));
        assert!(!facade.type_aliases[0].declared(&set(&[])));
    }
}

#[cfg(test)]
mod implemented_tests {
    use rawr_import_vocabulary::classify::representability::implemented;
    use rawr_import_vocabulary::surface::identity;

    /// The traits of the fixture's struct, whose own crate's impls were
    /// read whole, as its facade type gives them, with the identities of
    /// its crate's trait and of core's `Deref`.
    fn implemented() -> (implemented::Implemented, [u8; 32], [u8; 32]) {
        let crate::test_fixture::Implemented {
            graph,
            shape,
            deref,
        } = crate::test_fixture::implemented_traits();
        let contract = graph
            .classify(
                &crate::classify::Policy::standard(),
                &rawr_import_vocabulary::limits::Limits::standard(),
            )
            .expect("the fixture classifies");
        let outcome = contract
            .outcomes()
            .find(|outcome| {
                matches!(
                    outcome.representability(),
                    super::Representability::Struct(_)
                )
            })
            .expect("the fixture's struct is classified");
        let ty = super::type_definition("S0", outcome)
            .expect("the struct's facade type is written")
            .expect("the struct declares a facade type");
        let implemented = ty
            .implemented()
            .cloned()
            .expect("the type's impls were read whole");
        (
            implemented,
            *identity::of(&shape).as_bytes(),
            *identity::of(&deref).as_bytes(),
        )
    }

    /// A type whose own crate's impls were read whole lists in its facade
    /// type the traits its crate implements for it (D1190).
    #[test]
    fn a_type_read_whole_lists_the_traits_its_crate_implements() {
        let (implemented, shape, deref) = implemented();
        let mut expected = [shape, deref];
        expected.sort_unstable();
        assert_eq!(implemented.traits(), expected);
    }

    /// A type its crate implements core's `Deref` for, and not `DerefMut`,
    /// derefs to a shared target in its facade type (D1190).
    #[test]
    fn a_type_read_whole_says_it_derefs() {
        let (implemented, _, _) = implemented();
        assert_eq!(implemented.deref(), implemented::Deref::Shared);
    }
}

#[cfg(test)]
mod painted_surface_tests {
    use std::collections::{BTreeMap, BTreeSet};

    use rawr_import_vocabulary::surface::identity;

    /// `impl<T> Painter for Surface<T>`, written in the trait's crate: the
    /// type's own list leaves the trait out, and the trait crate's list of
    /// implementors names the type by the identity its facade type has, so
    /// a lookup never proves `paint` absent from a `Surface` (D1210.1).
    #[test]
    fn a_trait_crates_impl_for_another_crates_type_is_in_the_traits_implementors() {
        let (graph, surface, painter) = crate::test_fixture::painted_surface();
        let painter = *identity::of(&painter).as_bytes();
        let implementors = crate::surface::headers::Models::new(&graph)
            .facade(&BTreeSet::new(), &BTreeMap::new())
            .trait_header("painter::Painter", &painter)
            .expect("the fixture's trait has a header")
            .implementors
            .expect("the trait's implementors were read whole");
        let contract = graph
            .classify(
                &crate::classify::Policy::standard(),
                &rawr_import_vocabulary::limits::Limits::standard(),
            )
            .expect("the fixture classifies");
        let outcome = contract
            .outcomes()
            .find(|outcome| {
                matches!(
                    outcome.representability(),
                    super::Representability::Struct(_)
                )
            })
            .expect("the fixture's struct is classified");
        let ty = super::type_definition("surface::Surface", outcome)
            .expect("the struct's facade type is written")
            .expect("the struct declares a facade type");
        let own = ty.implemented().expect("the type's impls were read whole");
        assert!(!own.traits().contains(&painter));
        assert_eq!(*ty.identity(), *identity::of(&surface).as_bytes());
        assert_eq!(implementors.types(), [*ty.identity()]);
    }
}

#[cfg(test)]
mod derive_tests {
    #[test]
    fn a_crates_derive_macros_are_its_rejected_macro_paths_of_the_derive_kind() {
        let graph = crate::test_fixture::derive_exports();
        let derives = super::derives(&graph).unwrap();
        assert_eq!(
            derives,
            [super::Derive {
                root: "fixture".into(),
                path: "Serialize".into(),
            }]
        );
    }
}

#[cfg(test)]
mod alias_schema_tests {
    use super::Plan;

    #[test]
    fn facade_schema_one_and_missing_alias_ledger_reject() {
        let bytes = super::iced_semantic_fixture();
        let mut stale: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        stale["schema"] = serde_json::json!(1);
        assert!(Plan::decode(&serde_json::to_vec(&stale).unwrap()).is_err());
        let mut missing: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        missing.as_object_mut().unwrap().remove("aliases");
        assert!(Plan::decode(&serde_json::to_vec(&missing).unwrap()).is_err());
    }
}

#[cfg(test)]
mod table_tests {
    use std::sync::Arc;

    use super::Plan;

    /// An item and a type reached at a second path, as a re-export reaches
    /// them, are written once, and the plan read back shares each body
    /// between its paths and writes the same bytes again.
    #[test]
    fn an_entry_at_two_paths_is_written_once_and_read_back_shared() {
        let mut plan = Plan::decode(&super::runner_native_fixture()).unwrap();
        let index = plan
            .facades
            .iter()
            .position(|facade| !facade.items.is_empty() && !facade.types.is_empty())
            .unwrap();
        let facade = &mut plan.facades[index];
        let mut items = std::mem::take(&mut facade.items).into_vec();
        let mut types = std::mem::take(&mut facade.types).into_vec();
        let (item_bodies, type_bodies) = (items.len(), types.len());
        items.push(super::Item {
            path: format!("{}_again", items[0].path).into(),
            body: Arc::clone(&items[0].body),
        });
        items.sort_by(|left, right| left.path.cmp(&right.path));
        types.push(super::TypeDefinition {
            path: format!("{}_again", types[0].path).into(),
            body: Arc::clone(&types[0].body),
        });
        types.sort_by(|left, right| left.path.cmp(&right.path));
        facade.items = items.into_boxed_slice();
        facade.types = types.into_boxed_slice();

        let bytes = serde_json::to_vec(&plan).unwrap();
        let written: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let count = |table: &str, part: &str| {
            written["facades"][index][table][part]
                .as_array()
                .unwrap()
                .len()
        };
        assert_eq!(count("items", "bodies"), item_bodies);
        assert_eq!(count("items", "paths"), item_bodies + 1);
        assert_eq!(count("types", "bodies"), type_bodies);
        assert_eq!(count("types", "paths"), type_bodies + 1);

        let read = Plan::decode(&bytes).unwrap();
        let items = &read.facades[index].items;
        let again = items
            .iter()
            .find(|item| item.path.ends_with("_again"))
            .unwrap();
        let path = again.path.strip_suffix("_again").unwrap();
        let original = items.iter().find(|item| &*item.path == path).unwrap();
        assert!(again.body() == original.body());
        assert_eq!(serde_json::to_vec(&read).unwrap(), bytes);
    }

    /// A path that names a body the plan lacks is no plan.
    #[test]
    fn a_path_naming_a_missing_body_rejects() {
        let bytes = super::runner_native_fixture();
        let mut plan: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let facade = plan["facades"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|facade| !facade["items"]["paths"].as_array().unwrap().is_empty())
            .unwrap();
        facade["items"]["paths"][0][1] = serde_json::json!(u32::MAX);
        assert!(Plan::decode(&serde_json::to_vec(&plan).unwrap()).is_err());
    }
}
