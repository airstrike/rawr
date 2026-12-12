//! Pinned rustc callback and atomically published external-metadata fragments.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::{self, Cursor, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::compat::Reexport as RustReexport;
use rustc_driver::{Callbacks, Compilation};
use rustc_hir as hir;
use rustc_hir::def::{CtorKind, DefKind, Namespace as RustNamespace, Res};
use rustc_hir::definitions::DefPathData;
use rustc_infer::infer::TyCtxtInferExt;
use rustc_middle::mir;
use rustc_middle::ty::{self, Ty, TyCtxt, TypeVisitableExt};
use rustc_span::def_id::{CrateNum, DefId};
use rustc_span::symbol::kw;
use rustc_span::{Span as RustSpan, Symbol};
use rustc_trait_selection::infer::InferCtxtExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

#[path = "compiler/attempt.rs"]
mod attempt;

#[path = "compiler/completion.rs"]
mod completion;

#[path = "../../src/extract/engine.rs"]
#[allow(
    dead_code,
    reason = "shared with the library, which replays recorded units"
)]
pub(super) mod engine;

#[path = "compiler/layout.rs"]
mod layout;

#[path = "compiler/scope.rs"]
mod scope;

#[path = "../../src/extract/sidecar.rs"]
#[allow(
    dead_code,
    reason = "shared with the library, which reads the sidecars it writes"
)]
mod sidecar;

#[path = "compiler/slice.rs"]
mod slice;

#[path = "compiler/table.rs"]
mod table;

#[path = "compiler/units.rs"]
mod units;

/// D711 step 0's whole walk of the sysroot (`--std-catalog`).
#[path = "compiler/std_catalog.rs"]
pub(super) mod std_catalog;

/// D711 step 1's std table rawr embeds (`--std-table`).
#[path = "compiler/std_table.rs"]
pub(super) mod std_table;

/// A crate derive's items for a program's type (`--expand`, #593).
#[path = "compiler/expand.rs"]
pub(super) mod expand;

use engine::model::{
    Authority, Binding, Id, Namespace, Reexport, ReexportEvidence, ReexportId, ReexportKind,
    Scalar, ScalarPredicateOutcome, ScalarPredicateProof, Span,
};
use engine::{Emission, Hash, Level};
use units::raw;

const MAX_DEPTH: usize = 256;
const DIAGNOSTIC_FILE: &str = "rawr-probe-recursion.journal";
const DIAGNOSTIC_SLOT_BYTES: usize = 512;
const DIAGNOSTIC_SLOTS: u64 = 512;
const MAX_DIAGNOSTIC_EVENTS: u64 = 4_000_000;
const MAX_DIAGNOSTIC_IDENTITIES: usize = 500_000;
const MAX_DIAGNOSTIC_INSTANTIATIONS: usize = 2_500_000;
const DIAGNOSTIC_IDENTITY_BYTES: usize = 224;
// Field-form and public-completeness proof entered at schema 8; exact sealed
// inner-rustc stack authority revisions enter at schemas 9 and 10; bounded
// evidence-only recursion diagnostics enter at schema 13; the separated
// canonicalization byte authority enters at schema 14; compiler-authenticated
// anonymous import support evidence enters at schema 15; distinct support-only
// type-constant proof enters at schema 16; closed scalar predicate completion
// and applicability evidence enters at schema 17. Schema 18 additionally requires
// the invocation-bound completion record after successful compiler return.
// Schema 19 adds the separate complete query-candidate observation population.
// Schema 20 adds the selected crate's name index for demanded units. Schema 21
// keeps a Future impl's `Output`; schema 22 keeps an Iterator impl's `Item` and
// `next`; schema 23 keeps an AsRef impl's `as_ref`. Schema 27 gives a
// constant of no scalar value as its own. Schema 28 names a type only an
// alias reaches under its crate's `$crate` segment, and gives an alias of an
// associated type as the type it names at its defaults. Schema 29 applies a
// blanket implementation through a type's own implementation of the trait
// its where-clause names. Schema 34 keeps each implementation of a trait
// whose associated type a selected signature projects from a parameter.
// Schema 38 applies a blanket implementation of a generic trait through each
// of the type's own implementations of its bound, not only through one.
// Schema 41 normalizes a projection a function or impl names in its own
// environment, as `Self::Scalar` in an impl that sets it. Schema 43 gives a
// blanket implementation's application its associated types, normalized in
// the context it applies through. Schema 48 gives the `impl Trait` a trait's
// method gives from its default body as the trait's opaque type. Schema 55
// marks a type parameter a struct's or an enum's boxed callable field gives.
// Schema 57 keeps an alias's own type's implementation of a trait whose
// associated type it passes on from the type's arguments, and reads them
// for an implementation's bound that fixes a parameter's associated type.
// Schema 61 gives a struct its layout: its pointers that may hold a
// static's address, for a cycle of body statics (D865). Schema 63 gives a
// `dyn Trait` its trait's impls for numbers and std types (#1561). Schema
// 65 leaves out a std trait's impls for scalars. Schema 67 writes each id
// of a body once, in its leading `ids`, and names it by index elsewhere.
// Schema 69 extracts only the names of a crate a plan that demands anything
// names nothing of. Schema 70 walks no crate whole for its table when the
// plan demands anything (#1665). Schema 71 keeps a blanket implementation
// that sets a projected associated type to one of its parameters, with that
// item (#1674). Schema 72 reads whether a crate enum is `#[non_exhaustive]`
// (#1681). Schema 73 keeps a crate trait's impls for `&str` with the
// associated type a parameter's projection names (#1678). Schema 74 gives a
// crate type the compound assignments' impls for a number that take it, as
// `impl AddAssign<Turn> for f32` (#987). Schema 77 keeps a selected trait's
// blanket impl over a parameter `I` bounded `&I: Other`, with each impl of
// `Other` for `&[T]` (#2079). Schema 78 keeps a crate trait's impl that
// forwards the associated type a parameter's projection names to its own
// parameter's, with that item (#2060). Schema 107 gives a standard trait
// whose supertrait is `Iterator` its shape, as `DoubleEndedIterator`
// (#2698). Schema 108 normalizes a projection on a concrete trait reference
// whose own arguments hold a lifetime, as `<Theme as Catalog>::Class<'_>`,
// to the impl's value at that lifetime (#2698). Schema 110 holds those with
// the expansion of a macro call through a hidden crate (#2290). Schema 111
// writes a const argument's integer value without rustc's type suffix, as
// `2` of objc2's `MethodFamily<2>` (#2698). Schema 112 marks a struct
// whose tail is unsized at any arguments, as bytes' `UninitSlice([..])`
// (#2698). Schema 113 gives a sysroot trait its public path. Schema 115
// carries each demanded path's level (D1127.1). Schema 116 reads a
// middle-level path's trait impl headers (`Unit::Headers`) and its
// inherent items of one name (`Unit::InherentMember`, D1127.2). Schema 119
// records beside a crate's calls each touch of a type's structure its
// generic bodies make (D1157.1). Schema 120 reads each function of a
// crate's generic trait impl for a demanded type, as `From::from` of
// `impl<M, T> From<Text<T>> for Element<M, T>` (D1158.2, D1159). `main.rs`,
// the importer's `src/cargo/toolchain.rs` and `src/extract.rs` (`PROTOCOL`)
// hold the same number and move with it. Schema 122 writes each elaborated supertrait of a crate's
// trait by its crate and definition path, whichever crate extracts it.
// Schema 126 gives a crate trait the types its own crate implements it
// for (D1190). Schema 125 lists beside a body's implementations each definition whose
// impl tables a unit read, so its own crate's trait impls are all there
// (D1190). Schema 127 records beside a crate's calls the concrete types
// whose `TypeId` its bodies observe at concrete arguments (D1191.2).
// Schema 128 keeps a struct's private fields, each with its visibility and
// its type, in its shape (D1144.1, D1193.2).
const PROTOCOL_SCHEMA: u32 = 130;

pub(super) struct Invocation {
    pub(super) inventory: bool,
    pub(super) package: Package,
    pub(super) root: Root,
    /// Paths, root alias first, that Rawr names in this unit (crate
    /// re-exports too), which alone seed its extraction: none when Rawr
    /// names nothing of it, so only its names are extracted. `None` when the
    /// request demands nothing, so every public path seeds it.
    pub(super) demand: Option<Vec<engine::Demanded>>,
    pub(super) unit_key: String,
    pub(super) dependencies: Vec<String>,
    /// The artifacts of every crate the unit reaches through its
    /// dependencies: what its API can name, whatever else the session
    /// loaded (#672), each with its package's version.
    pub(super) closure: Vec<ClosureArtifact>,
    pub(super) target: String,
    pub(super) target_kind: String,
    pub(super) target_kinds: Vec<String>,
    pub(super) crate_types: Vec<String>,
    pub(super) crate_name: String,
    pub(super) edition: String,
    pub(super) profile: String,
    pub(super) host: String,
    pub(super) selected_target: String,
    pub(super) features: Vec<String>,
    pub(super) invocation_nonce: String,
    pub(super) unit_correlation: String,
    pub(super) compiler_commit: String,
    pub(super) protocol_directory: PathBuf,
    pub(super) artifact: Artifact,
}

/// An artifact of a crate a unit reaches, and the version of the package
/// that built it, which names the crate's segment (`crate_segment`).
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(super) struct ClosureArtifact {
    pub(super) path: String,
    pub(super) version: String,
}

impl Invocation {
    /// What this unit's extraction starts from.
    fn seed(&self) -> engine::Seed<'_> {
        self.demand
            .as_deref()
            .map_or(engine::Seed::Whole, engine::Seed::Paths)
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Artifact {
    pub(super) path: String,
    pub(super) length: u64,
    pub(super) digest: String,
    pub(super) profile: String,
    pub(super) fresh: bool,
    pub(super) probe_alias: String,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(super) struct Package {
    pub(super) cargo_id: String,
    pub(super) name: String,
    pub(super) version: String,
    pub(super) source: String,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Root {
    Selected { aliases: Vec<String> },
}

struct Extractor {
    invocations: Option<Vec<Invocation>>,
    reuse: Option<PathBuf>,
    arguments_digest: String,
    budget: Option<Budget>,
    diagnostic_measurement: bool,
    diagnostic: Option<Diagnostic>,
    result: Option<Result<Budget, String>>,
}

/// Answers the engine's units from the compiler (`engine::Oracle`). A unit
/// only emits: every decision about what the walk reaches is the engine's,
/// so each answer depends on the selected crate and the unit alone.
struct Builder<'tcx, 'invocation, 'budget, 'diagnostic> {
    tcx: TyCtxt<'tcx>,
    invocation: &'invocation Invocation,
    selected: CrateNum,
    /// What the unit being answered emitted so far.
    emissions: Vec<Emission>,
    /// Definitions by def-path hash, as this session's emissions named them.
    definitions: HashMap<Hash, DefId>,
    /// Trait obligations and associated obligations by their stable keys.
    obligations: HashMap<String, TraitObligation<'tcx>>,
    associated: HashMap<String, AssociatedObligation<'tcx>>,
    /// Every crate the session registered, for the handshake's artifacts.
    sysroot: BTreeMap<CrateNum, Sysroot>,
    external: BTreeMap<CrateNum, ExternalCrate>,
    implementation_index: HashMap<CrateNum, HashMap<DefId, Vec<scope::Reached>>>,
    obligation_candidates: HashMap<TraitObligationKey<'tcx>, Vec<scope::Reached>>,
    /// While a blanket implementation is applied through a type's own
    /// implementation of the trait its where-clause names, that
    /// implementation and the application's identity, which owns its
    /// parameters (`apply_blanket_through`).
    reowned: Option<(DefId, Id)>,
    /// The selected crate's public aliases with no parameters of a generic
    /// type at fixed arguments, found once (`instance_alias`).
    instance_aliases: Option<Vec<(DefId, Ty<'tcx>)>>,
    /// The selected crate's public aliases that pass their own parameters
    /// on to a type, by that type (`passing_alias`).
    passing_aliases: HashMap<DefId, DefId>,
    /// The crates the selected crate reaches, with the sysroot's, found
    /// once (`scope`): every trait and implementation a unit names comes
    /// from these alone, so the crate's table is the crate's whatever else
    /// is selected (#1097).
    scope: Option<scope::Scope>,
    /// Each sysroot crate's traits by their shortest public path in it,
    /// found once per crate (`sysroot_trait_path`).
    sysroot_paths: HashMap<CrateNum, HashMap<DefId, Vec<String>>>,
    /// Each crate's segment (`crate_segment`), found once per crate.
    segments: HashMap<CrateNum, String>,
    budget: &'budget mut Budget,
    diagnostic: &'diagnostic mut Option<Diagnostic>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct TraitObligation<'tcx> {
    trait_id: DefId,
    self_ty: Ty<'tcx>,
    arguments: crate::compat::GenericArgsRef<'tcx>,
    polarity: crate::compat::ClausePolarity,
    associated: Option<DefId>,
    param_env: ty::ParamEnv<'tcx>,
    relevance: DefId,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct TraitObligationKey<'tcx> {
    trait_id: DefId,
    self_ty: Ty<'tcx>,
    arguments: crate::compat::GenericArgsRef<'tcx>,
    polarity: crate::compat::ClausePolarity,
    associated: Option<DefId>,
    param_env: ty::ParamEnv<'tcx>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct ScalarPredicateKey {
    owner_hash: [u8; 16],
    parameter: u32,
    trait_hash: [u8; 16],
    scalar: Scalar,
}

impl<'tcx> TraitObligation<'tcx> {
    fn key(self) -> TraitObligationKey<'tcx> {
        TraitObligationKey {
            trait_id: self.trait_id,
            self_ty: self.self_ty,
            arguments: self.arguments,
            polarity: self.polarity,
            associated: self.associated,
            param_env: self.param_env,
        }
    }
}

/// How much of a definition's impl tables a unit reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Reading {
    /// Every impl table, with a nominal type's inherent impls
    /// (`Unit::Implementations`).
    Implementations,
    /// A nominal type's inherent names and its trait impl headers, with no
    /// inherent impl, as the middle level reads them (`Unit::Headers`,
    /// D1127.1).
    Headers,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum AssociatedDemandKind {
    SelectedMember,
    NominalSurface,
    /// One named item of an inherent impl, its `trait_item`, as a
    /// middle-level `Type::name` demands it (D1127.2).
    InherentMember,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct AssociatedObligation<'tcx> {
    kind: AssociatedDemandKind,
    trait_item: Option<DefId>,
    arguments: Option<crate::compat::GenericArgsRef<'tcx>>,
    param_env: ty::ParamEnv<'tcx>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AssociatedPathKind {
    Named,
    AnonymousSupport(AnonymousAssociatedSupport),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct AnonymousAssociatedSupport {
    parent: DefId,
    method: Symbol,
    disambiguator: u32,
}

/// Whether `value`, an impl's associated type, is the associated type
/// `item` of one of the impl's parameters, as `type State = P::State` is.
fn forwards_item(value: Ty<'_>, item: DefId) -> bool {
    matches!(value.kind(), ty::Alias(_, alias)
        if alias.kind == (ty::AliasTyKind::Projection { def_id: item })
            && matches!(alias.self_ty().kind(), ty::Param(_)))
}

/// Whether `ty` is an associated type of a type parameter, as `I::Item`
/// of a parameter `I` is.
fn parameter_projection(ty: Ty<'_>) -> bool {
    matches!(ty.kind(), ty::Alias(_, alias)
        if matches!(alias.kind, ty::AliasTyKind::Projection { .. })
            && matches!(alias.self_ty().kind(), ty::Param(_)))
}

fn take_owned_candidate_bucket<K, V>(index: &mut HashMap<K, Vec<V>>, key: &K) -> Option<Vec<V>>
where
    K: Eq + std::hash::Hash,
{
    index.remove(key)
}

fn effective_associated_item<I: Copy>(
    trait_item: I,
    implementor: Option<I>,
    has_default: bool,
) -> Result<I, String> {
    match implementor {
        Some(implementor) => Ok(implementor),
        None if has_default => Ok(trait_item),
        None => Err("selected required trait item has no implementor or default".to_owned()),
    }
}

#[derive(Clone, Copy)]
/// What one extraction owned, counted for the diagnostic probe's report.
/// No count refuses an extraction: limits never decide whether Rawr runs.
pub(super) struct Budget {
    bytes: usize,
    items: usize,
    edges: usize,
}

struct Diagnostic {
    file: fs::File,
    sequence: u64,
    depth: u64,
    max_depth: u64,
    identities: HashSet<DiagnosticIdentity>,
    instantiations: HashSet<DiagnosticInstantiation>,
    buffer: Box<[u8]>,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct DiagnosticIdentity {
    hash: [u8; 16],
    namespace: Namespace,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct DiagnosticInstantiation {
    identity: DiagnosticIdentity,
    substitution: u64,
}

/// One edge of a selected crate's name index: `name` is a public child
/// of module `parent`, of compiler `kind`, defining `id` (its def-path hash).
/// The crate root is the edge with an empty parent and name.
#[derive(Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct IndexName {
    parent: String,
    name: String,
    kind: &'static str,
    id: String,
}

#[derive(Serialize)]
#[serde(deny_unknown_fields)]
struct Handshake {
    schema: u32,
    package: Package,
    root: Root,
    target: String,
    target_kind: String,
    target_kinds: Vec<String>,
    crate_types: Vec<String>,
    crate_name: String,
    edition: String,
    profile: String,
    compilation: TargetCompilation,
    host: String,
    selected_target: String,
    features: Vec<String>,
    probe_arguments_digest: String,
    compiler_commit: String,
    invocation_nonce: String,
    unit_correlation: String,
    unit_key: String,
    dependencies: Vec<String>,
    artifact: ArtifactHandshake,
    sysroot: Vec<Sysroot>,
    loaded_crates: Vec<ExternalCrate>,
    external_crates: Vec<ExternalCrate>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct ArtifactHandshake {
    path: String,
    length: u64,
    digest: String,
    profile: String,
    fresh: bool,
    crate_hash: String,
    stable_crate_id: String,
    probe_alias: String,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum TargetCompilation {
    Target,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Sysroot {
    compiler_commit: String,
    selected_target: String,
    crate_name: String,
    stable_crate_id: String,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct ExternalCrate {
    crate_name: String,
    stable_crate_id: String,
    artifacts: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ImplementationCrateAuthority {
    Sysroot,
    External,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    id: Id,
    display_path: Vec<String>,
    owner: Owner,
    visibility: Visibility,
    shape: Shape,
    span: Span,
    origin: Origin,
    /// The names of a struct, enum or union's public inherent items, read
    /// with its shape, so a check never takes a trait's item of one of
    /// them that no level read (D1127.2).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    inherent: Vec<String>,
    /// The types a crate trait's own crate implements it for, read whole
    /// (D1190).
    #[serde(skip_serializing_if = "Option::is_none")]
    implementors: Option<Implementors>,
}

/// The types a crate trait's own crate implements it for: the nominal type
/// each impl's self type names through any references, sorted, and whether
/// one impl's self type is a parameter or a projection, which may be any
/// type (D1190).
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Implementors {
    types: Vec<Id>,
    blanket: bool,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Owner {
    Free,
    Definition { id: Id },
    Implementation { id: Id },
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Visibility {
    Public,
    Restricted { scope: Id },
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
// Each item's shape is built once and serialized; boxing a variant would allocate per item.
#[allow(clippy::large_enum_variant)]
enum Shape {
    UnnameablePrivate,
    Module,
    Struct {
        field_form: FieldForm,
        fields: Vec<Field>,
        fields_complete: bool,
        non_exhaustive: bool,
        generics: Generics,
        layout: Explicit<Layout>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        unsized_tail: bool,
    },
    Union {
        field_form: FieldForm,
        fields: Vec<Field>,
        fields_complete: bool,
        non_exhaustive: bool,
        generics: Generics,
    },
    Enum {
        variants: Vec<Variant>,
        non_exhaustive: bool,
        generics: Generics,
    },
    Const {
        ty: Type,
        value: Explicit<Constant>,
    },
    #[cfg_attr(
        rawr_rustc_no_type_const,
        allow(dead_code, reason = "a newer compiler has no `type const`")
    )]
    TypeConst {
        ty: Type,
        rhs: Explicit<Constant>,
    },
    Static {
        ty: Type,
        mutable: bool,
        thread_local: bool,
    },
    TypeAlias {
        ty: Type,
        generics: Generics,
    },
    Function {
        signature: Signature,
        generics: Generics,
    },
    Trait {
        unsafe_trait: bool,
        auto_trait: bool,
        supertraits: Vec<Predicate>,
        associated: Vec<Id>,
        /// The associated functions with a default body.
        provided: Vec<Id>,
        generics: Generics,
        /// A sysroot trait's path as rustc prints it through public
        /// modules, as `core::ops::Add` of `core::ops::arith::Add`.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        visible_path: Vec<String>,
        /// Each trait rustc elaborates as its supertrait, through the
        /// supertraits' own, by its path as rustc prints it: `core::fmt::Debug`
        /// of iced_core's `trait Window: .. + Debug` (schema 118).
        #[serde(skip_serializing_if = "Vec::is_empty")]
        elaborated: Vec<String>,
    },
    AssociatedType {
        bounds: Vec<Predicate>,
        default: Explicit<Type>,
        generics: Generics,
    },
    Sysroot {
        compiler_kind: String,
        /// A sysroot trait's path as rustc prints it through public
        /// modules, as `core::convert::From`, which half's `impl From<u8>
        /// for bf16` is called through beside num-traits' `NumCast::from`.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        visible_path: Vec<String>,
    },
    /// A `macro_rules!` definition, as its crate's source writes it, and the
    /// path segment naming its crate's root for `$crate`.
    MacroRules {
        source: String,
        krate: String,
    },
    Unknown {
        compiler_kind: String,
    },
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Field {
    name: String,
    index: u32,
    visibility: Visibility,
    ty: Type,
    span: Span,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum FieldForm {
    Record,
    Tuple,
    Unit,
}

/// rustc's layout of a struct, as far as a cycle of body statics of it
/// needs (D865): the offsets of its pointers' address words that may hold
/// a static's address, outside any enum variant or union, and whether
/// another is inside one.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    size: u64,
    pointers: Vec<u64>,
    varied: bool,
}

struct Fields {
    form: FieldForm,
    /// Every field in declared order, each with its visibility.
    fields: Vec<Field>,
    complete: bool,
    non_exhaustive: bool,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Variant {
    name: String,
    field_form: FieldForm,
    fields: Vec<Field>,
    fields_complete: bool,
    non_exhaustive: bool,
    discriminant: Explicit<Constant>,
    span: Span,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Explicit<T> {
    Absent,
    Present { value: T },
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Signature {
    safety: Safety,
    const_function: bool,
    async_function: bool,
    abi: String,
    variadic: bool,
    binders: Vec<Binder>,
    receiver: Receiver,
    inputs: Vec<Type>,
    output: Type,
    #[serde(skip_serializing_if = "Option::is_none")]
    guard: Option<Guard>,
}

/// A method's output that borrows what it reaches through `Deref`, as
/// `RefCell::borrow_mut` and Freya's `State::write` give: rustc's
/// normalized `<Output as Deref>::Target`, and whether the output is also
/// `DerefMut`.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Guard {
    target: Type,
    mutable: bool,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum Safety {
    Safe,
    Unsafe,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Receiver {
    None,
    Value {
        ty: Type,
    },
    Reference {
        lifetime: Lifetime,
        mutability: Mutability,
        ty: Type,
    },
    Explicit {
        ty: Type,
    },
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum Mutability {
    Shared,
    Mutable,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Generics {
    parameters: Vec<Parameter>,
    predicates: Vec<Predicate>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Parameter {
    owner: Id,
    index: u32,
    name: String,
    parameter_kind: ParameterKind,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ParameterKind {
    Lifetime {
        bounds: Vec<Bound>,
        /// Whether a type's value at `'static` is one at any shorter
        /// lifetime here, as rustc's variance says: a struct's or an enum's
        /// covariant or bivariant lifetime. False for every other owner.
        covariant: bool,
    },
    Type {
        bounds: Vec<Bound>,
        default: Explicit<Type>,
        /// Whether a field's boxed callable of a struct's or an enum's
        /// gives it, as `view: Box<dyn Fn(&D) -> W>` gives `W`. False for
        /// every other owner.
        given: bool,
    },
    Const {
        ty: Type,
        default: Explicit<Constant>,
    },
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Predicate {
    Bound { ty: Type, bound: Bound },
    ProjectionEquality { projection: Type, ty: Type },
    LifetimeOutlives { longer: Lifetime, shorter: Lifetime },
    TypeOutlives { ty: Type, lifetime: Lifetime },
    ConstEvaluatable { value: Constant },
    Unknown { compiler_kind: String },
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Bound {
    Trait {
        trait_id: Id,
        arguments: Vec<Argument>,
        polarity: Polarity,
        binders: Vec<Binder>,
    },
    MaybeSized,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Binder {
    owner: Id,
    depth: u32,
    index: u32,
    name: String,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Lifetime {
    Static,
    Early { owner: Id, index: u32 },
    Late { binder: Binder, index: u32 },
    Erased,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Type {
    Primitive {
        name: String,
    },
    Definition {
        id: Id,
        arguments: Vec<Argument>,
    },
    Parameter {
        owner: Id,
        index: u32,
    },
    #[serde(rename = "self_type")]
    SelfTy {
        owner: Id,
    },
    Tuple {
        elements: Vec<Type>,
    },
    Slice {
        element: Box<Type>,
    },
    Array {
        element: Box<Type>,
        length: Constant,
    },
    Reference {
        lifetime: Lifetime,
        mutability: Mutability,
        ty: Box<Type>,
    },
    RawPointer {
        mutability: Mutability,
        ty: Box<Type>,
    },
    FunctionPointer {
        signature: Box<Signature>,
    },
    TraitObject {
        bounds: Vec<ObjectBound>,
        lifetime: Lifetime,
    },
    ImplTrait {
        id: Id,
        bounds: Vec<Predicate>,
        captures: Vec<Argument>,
    },
    Projection {
        trait_id: Id,
        associated: Id,
        arguments: Vec<Argument>,
    },
    Never,
    Unknown {
        compiler_kind: String,
    },
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ObjectBound {
    Trait {
        bound: Bound,
    },
    ProjectionEquality {
        associated: Id,
        arguments: Vec<Argument>,
        ty: Type,
    },
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Argument {
    Lifetime { lifetime: Lifetime },
    Type { ty: Type },
    Const { value: Constant },
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Constant {
    Literal {
        ty: String,
        value: String,
    },
    Parameter {
        owner: Id,
        index: u32,
    },
    Unevaluated {
        definition: Id,
        arguments: Vec<Argument>,
    },
    Unknown {
        compiler_kind: String,
    },
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Trait {
    Inherent,
    Trait { id: Id, arguments: Vec<Argument> },
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum Polarity {
    Positive,
    Negative,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Origin {
    Source,
    Expansion {
        call_site: Span,
        definition_site: Span,
    },
    Synthesized {
        mechanism: String,
    },
}

pub(super) fn run(
    arguments: Vec<String>,
    protocol_directory: &Path,
    invocations: Vec<Invocation>,
    mut budget: Budget,
    diagnose_recursion: bool,
    reuse: Option<PathBuf>,
) -> Result<ExitCode, String> {
    let arguments_digest = arguments_digest(&arguments, &mut budget)?;
    let completion = completion::Prepared::bind(
        protocol_directory,
        &invocations,
        &arguments_digest,
        &mut budget,
    )?;
    let collector = attempt::Collector::install()?;
    let mut diagnostic = diagnose_recursion
        .then(|| Diagnostic::create(Path::new(DIAGNOSTIC_FILE)))
        .transpose()?;
    if let Some(diagnostic) = &mut diagnostic {
        diagnostic.milestone("compiler", "run-compiler-enter", "global")?;
    }
    let mut callbacks = Extractor {
        invocations: Some(invocations),
        reuse,
        arguments_digest,
        budget: Some(budget),
        diagnostic_measurement: diagnose_recursion,
        diagnostic,
        result: None,
    };
    let exit = rustc_driver::catch_with_exit_code(|| {
        crate::compat::compiler_entrypoint(&arguments, &mut callbacks);
    });
    match callbacks.result {
        Some(Ok(mut budget)) if exit == ExitCode::SUCCESS => {
            completion.publish(collector.complete()?, &mut budget)?;
            if diagnose_recursion {
                println!("rawr-compiler-items-v1\t{}", budget.items);
            }
            Ok(exit)
        }
        Some(Err(error)) => Err(error),
        Some(Ok(_)) => Ok(exit),
        None if exit == ExitCode::SUCCESS => {
            Err("metadata probe completed without analysis callback".to_owned())
        }
        None => Ok(exit),
    }
}

impl Callbacks for Extractor {
    fn after_analysis<'tcx>(
        &mut self,
        _compiler: &rustc_interface::interface::Compiler,
        tcx: TyCtxt<'tcx>,
    ) -> Compilation {
        let Some(invocations) = self.invocations.take() else {
            self.result = Some(Err("analysis callback ran more than once".to_owned()));
            return Compilation::Stop;
        };
        let Some(budget) = self.budget.take() else {
            self.result = Some(Err("analysis callback lost its allocation proof".to_owned()));
            return Compilation::Stop;
        };
        if let Some(diagnostic) = &mut self.diagnostic
            && let Err(error) = diagnostic.milestone("compiler", "after-analysis-enter", "global")
        {
            self.result = Some(Err(error));
            return Compilation::Stop;
        }
        self.result = Some(extract_all(
            tcx,
            invocations,
            self.reuse.as_deref(),
            &self.arguments_digest,
            budget,
            self.diagnostic_measurement,
            &mut self.diagnostic,
        ));
        Compilation::Stop
    }
}

fn extract_all(
    tcx: TyCtxt<'_>,
    invocations: Vec<Invocation>,
    reuse: Option<&Path>,
    arguments_digest: &str,
    budget: Budget,
    diagnostic_measurement: bool,
    diagnostic: &mut Option<Diagnostic>,
) -> Result<Budget, String> {
    // The diagnostic traversal owns its wider evidence envelope. Protocol
    // rendering and publication retain a fresh production budget, while the
    // ordinary probe gives each crate the budget it started with.
    let mut publication_budget = diagnostic_measurement.then(Budget::standard);
    // A diagnostic traversal always extracts, and records nothing.
    let tables = match reuse {
        Some(directory) if !diagnostic_measurement => Some(table::Tables::open(directory)?),
        _ => None,
    };
    let mut used = Vec::new();
    // Each crate is extracted and published before the next, so each owns
    // its bytes alone: an intrinsic inventory reads every crate of a
    // closure as large as iced's in one run. The counts add up for the
    // report.
    // The session loaded one set of crates for every selected one: their
    // sources are canonicalized once, not once for each selected crate
    // (#1794).
    let mut total = budget;
    let sources = crate_sources(tcx, &mut total)?;
    let loaded = loaded_external_crates(tcx, &sources, &mut total)?;
    let start = budget;
    for invocation in invocations {
        let mut budget = start;
        let selected = selected_crate(&sources, &invocation.artifact.path, &mut budget)?;
        if let Some(diagnostic) = diagnostic {
            diagnostic.milestone(
                "compiler",
                "selected-crate-resolved",
                invocation.crate_name.as_str(),
            )?;
        }
        if tcx.crate_name(selected).as_str() != invocation.crate_name {
            return Err("selected rmeta crate name disagrees with Cargo authority".to_owned());
        }
        let loaded_crates = loaded.clone();
        if let Some(diagnostic) = diagnostic.as_mut() {
            diagnostic.milestone(
                "compiler",
                "loaded-crates-complete",
                invocation.crate_name.as_str(),
            )?;
        }
        // A crate's units are the crate's alone: its members see only the
        // traits of the crates it reaches (`Builder::reaches`), so its table
        // replays in any program that selects it (#672).
        let session = engine::session_key([invocation.unit_key.as_str()]);
        let crate_hash = budget.formatted(format_args!("{:?}", tcx.crate_hash(selected)))?;
        let stable_crate_id =
            budget.formatted(format_args!("{:016x}", tcx.stable_crate_id(selected)))?;
        let (sysroot, external, body) = extract(
            tcx,
            &invocation,
            selected,
            &crate_hash,
            &stable_crate_id,
            &loaded_crates,
            &session,
            tables.as_ref(),
            &mut used,
            &mut budget,
            diagnostic,
        )?;
        let (protocol_directory, handshake) = handshake(
            invocation,
            arguments_digest,
            crate_hash,
            stable_crate_id,
            sysroot,
            loaded_crates,
            external,
            &mut budget,
        )?;
        publish(
            &protocol_directory,
            &handshake,
            &body,
            publication_budget.as_mut().unwrap_or(&mut budget),
        )?;
        total.items = total.items.saturating_add(budget.items - start.items);
        total.edges = total.edges.saturating_add(budget.edges - start.edges);
        total.bytes = total.bytes.max(budget.bytes);
    }
    if let Some(tables) = &tables {
        tables.prune(&used);
    }
    Ok(total)
}

/// One crate the session loaded, with its sources' canonical paths.
struct CrateSource {
    crate_num: CrateNum,
    paths: Vec<PathBuf>,
}

/// Each crate the session loaded, its sources canonicalized once.
fn crate_sources(tcx: TyCtxt<'_>, budget: &mut Budget) -> Result<Vec<CrateSource>, String> {
    tcx.crates(())
        .iter()
        .map(|crate_num| {
            let paths = tcx
                .used_crate_source(*crate_num)
                .paths()
                .map(|path| canonical_path(path, "compiler crate source", budget))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(CrateSource {
                crate_num: *crate_num,
                paths,
            })
        })
        .collect()
}

/// The loaded crate, of `sources`, whose sources hold `artifact`.
fn selected_crate(
    sources: &[CrateSource],
    artifact: &str,
    budget: &mut Budget,
) -> Result<CrateNum, String> {
    let artifact = canonical_path(Path::new(artifact), "selected rmeta", budget)?;
    let mut found = sources
        .iter()
        .filter(|source| source.paths.contains(&artifact))
        .map(|source| source.crate_num);
    match (found.next(), found.next()) {
        (Some(crate_num), None) => Ok(crate_num),
        (Some(_), Some(_)) => Err("selected rmeta resolved to multiple compiler crates".to_owned()),
        (None, _) => Err("selected rmeta was not force-loaded by the metadata probe".to_owned()),
    }
}

/// `adt` at the instance its path names as a type, as `Rgb` is `Rgb<Srgb,
/// f32>`: each type parameter at its default and each lifetime at
/// `'static`. `None` when a type or const parameter has no default.
fn defaulted_instance<'tcx>(tcx: TyCtxt<'tcx>, adt: DefId) -> Option<Ty<'tcx>> {
    let mut complete = true;
    let arguments =
        ty::GenericArgs::for_item(tcx, adt, |parameter, previous| match parameter.kind {
            ty::GenericParamDefKind::Lifetime => tcx.lifetimes.re_static.into(),
            ty::GenericParamDefKind::Type {
                has_default: true, ..
            } => tcx
                .type_of(parameter.def_id)
                .instantiate(tcx, previous)
                .skip_norm_wip()
                .into(),
            _ => {
                complete = false;
                tcx.types.unit.into()
            }
        });
    complete.then(|| tcx.type_of(adt).instantiate(tcx, arguments).skip_norm_wip())
}

/// The struct or enum the type alias `alias` names with each of its own
/// parameters, all and in order, as iced's `pub type Element<'a, Message,
/// Theme = crate::Theme, Renderer = crate::Renderer> = core::Element<'a,
/// Message, Theme, Renderer>` does.
fn passed_on_target(tcx: TyCtxt<'_>, alias: DefId) -> Option<DefId> {
    let generics = tcx.generics_of(alias);
    let aliased = tcx.type_of(alias).instantiate_identity().skip_norm_wip();
    let ty::Adt(definition, arguments) = aliased.kind() else {
        return None;
    };
    (generics.parent_count == 0
        && !generics.own_params.is_empty()
        && arguments.len() == generics.own_params.len()
        && arguments
            .iter()
            .enumerate()
            .all(|(index, argument)| match argument.kind() {
                ty::GenericArgKind::Type(ty) => matches!(
                    ty.kind(),
                    ty::Param(parameter) if parameter.index as usize == index
                ),
                ty::GenericArgKind::Lifetime(region) => matches!(
                    region.kind(),
                    ty::ReEarlyParam(parameter) if parameter.index as usize == index
                ),
                ty::GenericArgKind::Const(_) => false,
            }))
    .then(|| definition.did())
}

/// The type a generic alias whose target names an associated type gives
/// at its defaults, as iced's `pub type Geometry<Renderer =
/// crate::Renderer> = <Renderer as geometry::Renderer>::Geometry` is
/// `fallback::Geometry<iced_wgpu::Geometry, iced_tiny_skia::Geometry>`:
/// a generic struct or enum at arguments that name no parameter and no
/// associated type. Rust code writes it as the alias with no arguments.
/// `None` when a parameter has no default or the projection does not
/// normalize to such a type.
fn projected_alias_instance<'tcx>(tcx: TyCtxt<'tcx>, alias: DefId) -> Option<Ty<'tcx>> {
    let generics = tcx.generics_of(alias);
    if generics.parent_count != 0 || generics.own_params.is_empty() {
        return None;
    }
    if !tcx
        .type_of(alias)
        .instantiate_identity()
        .skip_norm_wip()
        .has_aliases()
    {
        return None;
    }
    let instance = defaulted_instance(tcx, alias)?;
    let instance = tcx
        .try_normalize_erasing_regions(
            ty::TypingEnv::fully_monomorphized(),
            ty::Unnormalized::new(instance),
        )
        .ok()?;
    (matches!(instance.kind(), ty::Adt(_, arguments) if !arguments.is_empty())
        && !instance.has_aliases()
        && !instance.has_param()
        && !instance
            .walk()
            .any(|argument| matches!(argument.kind(), ty::GenericArgKind::Lifetime(_))))
    .then_some(instance)
}

/// A selected crate's sysroot and external crates, and its body.
type Extracted = (Vec<Sysroot>, Vec<ExternalCrate>, Vec<u8>);

/// The selected crate's body for the invocation's demand, its sysroot and
/// external crates. The walk is the engine's (`engine.rs`). A table that
/// recorded every unit the demand needs replays it with no compiler work;
/// otherwise the compiler answers, and what it answered joins the table, so
/// the table grows with each demand a crate meets. Only a request that
/// demands nothing walks the crate whole (#1665).
#[allow(
    clippy::too_many_arguments,
    reason = "the extraction joins the session, the crate and its recorded table"
)]
fn extract<'tcx>(
    tcx: TyCtxt<'tcx>,
    invocation: &Invocation,
    selected: CrateNum,
    crate_hash: &str,
    stable_crate_id: &str,
    loaded: &[ExternalCrate],
    session: &str,
    tables: Option<&table::Tables>,
    used: &mut Vec<String>,
    budget: &mut Budget,
    diagnostic: &mut Option<Diagnostic>,
) -> Result<Extracted, String> {
    let root = engine::Root {
        module: tcx.def_path_hash(selected.as_def_id()).0.to_le_bytes(),
        krate: stable_crate_id.to_owned(),
    };
    let Root::Selected { aliases } = &invocation.root;
    if invocation.inventory {
        let mut builder = Builder::new(tcx, invocation, selected, budget, diagnostic);
        builder
            .definitions
            .insert(root.module, selected.as_def_id());
        let extracted =
            engine::Engine::new(&mut builder, root, aliases.clone(), session.to_owned())
                .inventory()
                .map_err(units::fault)?;
        let body = extracted.body()?;
        let (sysroot, external) = units::registered(
            &invocation.compiler_commit,
            &invocation.selected_target,
            &extracted.crates,
            loaded,
            builder.budget,
        )?;
        return Ok((sysroot, external, body));
    }
    let key = tables.map(|tables| tables.key_for(invocation, crate_hash));
    // A demand that grows the one the table was made from, as each round of
    // a first run's demand does, cannot replay: neither read nor merge it.
    // The settled table still joins what this walk records.
    let outgrown = tables.zip(key.as_deref()).is_some_and(|(tables, key)| {
        tables.outgrown(key, session, invocation.seed().paths(), used)
    });
    let (served, kept) = if outgrown {
        (None, None)
    } else {
        (
            tables
                .zip(key.as_deref())
                .and_then(|(tables, key)| tables.served(key)),
            tables
                .zip(key.as_deref())
                .map(|(tables, key)| tables.load(key, &root, crate_hash, used)),
        )
    };
    if let Some(Some(memo)) = &kept {
        let mut replay = engine::Replay(memo);
        if let Ok(extracted) = engine::Engine::new(
            &mut replay,
            root.clone(),
            aliases.clone(),
            session.to_owned(),
        )
        .run(invocation.seed())
        {
            let body = extracted.body()?;
            let (sysroot, external) = units::registered(
                &invocation.compiler_commit,
                &invocation.selected_target,
                &extracted.crates,
                loaded,
                budget,
            )?;
            return Ok((sysroot, external, body));
        }
    }
    let mut builder = Builder::new(tcx, invocation, selected, budget, diagnostic);
    builder
        .definitions
        .insert(root.module, selected.as_def_id());
    let mut memo = engine::Memo::default();
    let extracted = {
        let mut record = engine::Record {
            live: &mut builder,
            memo: &mut memo,
        };
        engine::Engine::new(
            &mut record,
            root.clone(),
            aliases.clone(),
            session.to_owned(),
        )
        .own_segment(crate_segment(tcx, invocation, selected, selected))
        .run(invocation.seed())
        .map_err(units::fault)?
    };
    if let (Some(tables), Some(key)) = (tables, &key) {
        // Whether a table that was read holds only known demands.
        let read = matches!(kept, Some(Some(_)));
        let mut kept = kept.flatten().unwrap_or_default();
        if outgrown && let Some(settled) = tables.settled(key, &root, crate_hash) {
            kept.absorb(&settled);
        }
        let seed = invocation.seed();
        // The table holds what demand reached, never the crate whole: a
        // cold check pays for its own demand alone, and a later demand the
        // table lacks is walked then and joins it (#1665).
        if let engine::Seed::Whole = seed {
            memo.whole = true;
        }
        kept.absorb(&memo);
        let made = table::Served::new(session, seed.paths(), &kept);
        let served = if read {
            served.and_then(|served| made.merged(&served))
        } else {
            Some(made)
        };
        tables.store(key, &root, crate_hash, &kept, served);
    }
    let body = extracted.body()?;
    let (sysroot, external) = units::registered(
        &invocation.compiler_commit,
        &invocation.selected_target,
        &extracted.crates,
        loaded,
        builder.budget,
    )?;
    Ok((sysroot, external, body))
}

#[allow(
    clippy::too_many_arguments,
    reason = "the handshake joins the invocation, the session and the extraction"
)]
fn handshake(
    invocation: Invocation,
    arguments_digest: &str,
    crate_hash: String,
    stable_crate_id: String,
    sysroot: Vec<Sysroot>,
    loaded_crates: Vec<ExternalCrate>,
    external_crates: Vec<ExternalCrate>,
    budget: &mut Budget,
) -> Result<(PathBuf, Handshake), String> {
    let Invocation {
        inventory: _,
        package,
        root,
        demand: _,
        unit_key,
        dependencies,
        closure: _,
        target,
        target_kind,
        target_kinds,
        crate_types,
        crate_name,
        edition,
        profile,
        host,
        selected_target,
        features,
        invocation_nonce,
        unit_correlation,
        compiler_commit,
        protocol_directory,
        artifact,
    } = invocation;
    let probe_arguments_digest = budget.owned(arguments_digest)?;
    Ok((
        protocol_directory,
        Handshake {
            schema: PROTOCOL_SCHEMA,
            package,
            root,
            target,
            target_kind,
            target_kinds,
            crate_types,
            crate_name,
            edition,
            profile,
            compilation: TargetCompilation::Target,
            host,
            selected_target,
            features,
            probe_arguments_digest,
            compiler_commit,
            invocation_nonce,
            unit_correlation,
            unit_key,
            dependencies,
            artifact: ArtifactHandshake {
                path: artifact.path,
                length: artifact.length,
                digest: artifact.digest,
                profile: artifact.profile,
                fresh: artifact.fresh,
                crate_hash,
                stable_crate_id,
                probe_alias: artifact.probe_alias,
            },
            sysroot,
            loaded_crates,
            external_crates,
        },
    ))
}

/// Every public path of the selected crate, names only, as module
/// edges. Each module is walked once, so a module public under two paths is
/// one alias edge (the same id); a re-exported foreign crate root
/// (`pub use other_crate;`) is an edge of kind `crate`, never walked.
/// Each trait of `krate` by its shortest path through the crate's public
/// modules, its crate's name first: a breadth-first walk from its root,
/// whose children come in the crate's own order, so every session that
/// loads the crate finds the same path.
fn public_traits(tcx: TyCtxt<'_>, krate: CrateNum) -> HashMap<DefId, Vec<String>> {
    let root = krate.as_def_id();
    let mut traits = HashMap::new();
    let mut walked = HashSet::from([root]);
    let mut pending =
        std::collections::VecDeque::from([(root, vec![tcx.crate_name(krate).as_str().to_owned()])]);
    while let Some((module, path)) = pending.pop_front() {
        for child in tcx.module_children(module) {
            let Res::Def(kind, def_id) = child.res else {
                continue;
            };
            if !child.vis.is_public() || def_id.krate != krate {
                continue;
            }
            let named = || {
                let mut named = path.clone();
                named.push(child.ident.name.as_str().to_owned());
                named
            };
            match kind {
                DefKind::Trait => {
                    traits.entry(def_id).or_insert_with(named);
                }
                DefKind::Mod if walked.insert(def_id) => pending.push_back((def_id, named())),
                _ => {}
            }
        }
    }
    traits
}

fn name_index(tcx: TyCtxt<'_>, root: DefId, budget: &mut Budget) -> Result<Vec<IndexName>, String> {
    let mut index = vec![IndexName {
        parent: String::new(),
        name: String::new(),
        kind: "module",
        id: def_hash(tcx, root)?,
    }];
    let mut walked = HashSet::from([root]);
    let mut pending = vec![root];
    while let Some(module) = pending.pop() {
        let parent = def_hash(tcx, module)?;
        for child in tcx.module_children(module) {
            let Res::Def(kind, def_id) = child.res else {
                continue;
            };
            if !child.vis.is_public() || child.ident.name == kw::Underscore {
                continue;
            }
            let foreign = def_id.is_crate_root() && def_id.krate != root.krate;
            budget.items(1)?;
            budget.bytes(parent.len().saturating_add(32))?;
            index.push(IndexName {
                parent: parent.clone(),
                name: budget.owned(child.ident.name.as_str())?,
                kind: if foreign {
                    "crate"
                } else {
                    def_kind_text(kind)
                },
                id: def_hash(tcx, def_id)?,
            });
            if kind == DefKind::Mod && !foreign && walked.insert(def_id) {
                pending.push(def_id);
            }
        }
    }
    index.sort_unstable();
    Ok(index)
}

impl Diagnostic {
    fn create(path: &Path) -> Result<Self, String> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|error| format!("failed to create recursion diagnostic journal: {error}"))?;
        file.set_len(
            u64::try_from(DIAGNOSTIC_SLOT_BYTES)
                .unwrap_or(u64::MAX)
                .saturating_mul(DIAGNOSTIC_SLOTS),
        )
        .map_err(|error| format!("failed to size recursion diagnostic journal: {error}"))?;
        let mut buffer = Vec::new();
        buffer
            .try_reserve_exact(DIAGNOSTIC_SLOT_BYTES)
            .map_err(|error| format!("failed to allocate recursion diagnostic slot: {error}"))?;
        buffer.resize(DIAGNOSTIC_SLOT_BYTES, 0);
        Ok(Self {
            file,
            sequence: 0,
            depth: 0,
            max_depth: 0,
            identities: HashSet::new(),
            instantiations: HashSet::new(),
            buffer: buffer.into_boxed_slice(),
        })
    }

    fn milestone(
        &mut self,
        stage: &'static str,
        operation: &'static str,
        identity: &str,
    ) -> Result<(), String> {
        self.write_record(
            "milestone",
            stage,
            operation,
            "global",
            identity,
            None,
            None,
            "none",
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn breadcrumb(
        &mut self,
        state: &'static str,
        stage: &'static str,
        operation: &'static str,
        namespace: &'static str,
        identity: &str,
        semantic: DiagnosticIdentity,
        substitution: Option<u64>,
        deduplication: &'static str,
        substitutions_change_key: bool,
    ) -> Result<(), String> {
        if state == "begin" {
            self.depth = self
                .depth
                .checked_add(1)
                .ok_or_else(|| "recursion diagnostic traversal depth overflowed".to_owned())?;
            self.max_depth = self.max_depth.max(self.depth);
        } else if state != "complete" {
            return Err("recursion diagnostic breadcrumb state is invalid".to_owned());
        } else if self.depth == 0 {
            return Err("recursion diagnostic traversal depth underflowed".to_owned());
        }

        if !self.identities.contains(&semantic) {
            if self.identities.len() >= MAX_DIAGNOSTIC_IDENTITIES {
                return Err("recursion diagnostic semantic identity limit exceeded".to_owned());
            }
            self.identities.try_reserve(1).map_err(|error| {
                format!("failed to reserve recursion diagnostic semantic identity: {error}")
            })?;
            self.identities.insert(semantic);
        }
        if let Some(substitution) = substitution {
            let instantiation = DiagnosticInstantiation {
                identity: semantic,
                substitution,
            };
            if !self.instantiations.contains(&instantiation) {
                if self.instantiations.len() >= MAX_DIAGNOSTIC_INSTANTIATIONS {
                    return Err("recursion diagnostic instantiation limit exceeded".to_owned());
                }
                self.instantiations.try_reserve(1).map_err(|error| {
                    format!("failed to reserve recursion diagnostic instantiation: {error}")
                })?;
                self.instantiations.insert(instantiation);
            }
        }

        let result = self.write_record(
            state,
            stage,
            operation,
            namespace,
            identity,
            Some(semantic),
            substitution,
            deduplication,
            substitutions_change_key,
        );
        if state == "complete" {
            self.depth = self.depth.saturating_sub(1);
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn write_record(
        &mut self,
        state: &'static str,
        stage: &'static str,
        operation: &'static str,
        namespace: &'static str,
        identity: &str,
        semantic: Option<DiagnosticIdentity>,
        substitution: Option<u64>,
        deduplication: &'static str,
        substitutions_change_key: bool,
    ) -> Result<(), String> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| "recursion diagnostic sequence overflowed".to_owned())?;
        if self.sequence > MAX_DIAGNOSTIC_EVENTS {
            return Err("recursion diagnostic event limit exceeded".to_owned());
        }
        let mut identity_end = identity.len().min(DIAGNOSTIC_IDENTITY_BYTES);
        while !identity.is_char_boundary(identity_end) {
            identity_end = identity_end.saturating_sub(1);
        }
        let identity = &identity[..identity_end];
        self.buffer.fill(0);
        {
            let mut cursor = Cursor::new(self.buffer.as_mut());
            let substitution_present = substitution.is_some();
            write!(
                cursor,
                concat!(
                    "rawr-recursion-v2\t{:020}\t{}\t{}\t{}",
                    "\t{}\t{}\tsemantic={}\tinstantiation={:016x}",
                    "\tinstantiated={}\tdedup={}",
                    "\tsubstitutions_change_key={}",
                    "\tdepth={}\tmax_depth={}\tunique_identities={}",
                    "\tunique_instantiations={}\n"
                ),
                self.sequence,
                state,
                stage,
                operation,
                namespace,
                identity,
                semantic.is_some(),
                substitution.unwrap_or_default(),
                substitution_present,
                deduplication,
                substitutions_change_key,
                self.depth,
                self.max_depth,
                self.identities.len(),
                self.instantiations.len(),
            )
            .map_err(|error| format!("failed to encode recursion diagnostic record: {error}"))?;
        }
        let slot = self.sequence.saturating_sub(1) % DIAGNOSTIC_SLOTS;
        let offset = slot.saturating_mul(u64::try_from(DIAGNOSTIC_SLOT_BYTES).unwrap_or(u64::MAX));
        self.file
            .seek(SeekFrom::Start(offset))
            .map_err(|error| format!("failed to seek recursion diagnostic journal: {error}"))?;
        self.file
            .write_all(&self.buffer)
            .map_err(|error| format!("failed to write recursion diagnostic record: {error}"))?;
        self.file
            .flush()
            .map_err(|error| format!("failed to flush recursion diagnostic record: {error}"))
    }
}

impl Budget {
    pub(super) fn standard() -> Self {
        Self {
            bytes: 0,
            items: 0,
            edges: 0,
        }
    }

    #[cfg(test)]
    pub(super) const fn usage(&self) -> (usize, usize, usize) {
        (self.bytes, self.items, self.edges)
    }

    /// Counts owned items for the diagnostic probe's report. The count never
    /// refuses an extraction: limits never decide whether Rawr runs.
    pub(super) fn items(&mut self, amount: usize) -> Result<(), String> {
        self.items = self.items.saturating_add(amount);
        Ok(())
    }

    /// Counts API edges for the diagnostic probe's report. As with items,
    /// the count never refuses: an intrinsic inventory reads a whole
    /// closure (iced's is past a million edges), and limits never decide
    /// whether Rawr runs.
    fn edge(&mut self, amount: usize) -> Result<(), String> {
        self.edges = self.edges.saturating_add(amount);
        Ok(())
    }

    pub(super) fn string(&mut self, value: &str) -> Result<(), String> {
        checked_string(value)?;
        self.string_length(value.len())
    }

    pub(super) fn bytes(&mut self, amount: usize) -> Result<(), String> {
        self.bytes = self.bytes.saturating_add(amount);
        Ok(())
    }

    pub(super) fn path_capacity(&mut self, maximum: usize) -> Result<(), String> {
        self.items(1)?;
        self.bytes(maximum)
    }

    pub(super) fn validate_path(&self, path: &Path, maximum: usize) -> Result<(), String> {
        if path.as_os_str().len() > maximum {
            Err("compiler path exceeded its prospective allocation proof".to_owned())
        } else {
            Ok(())
        }
    }

    pub(super) fn owned(&mut self, value: &str) -> Result<String, String> {
        self.string(value)?;
        let mut owned = String::new();
        owned
            .try_reserve_exact(value.len())
            .map_err(|error| format!("compiler string allocation failed: {error}"))?;
        owned.push_str(value);
        Ok(owned)
    }

    pub(super) fn formatted(&mut self, arguments: fmt::Arguments<'_>) -> Result<String, String> {
        struct Counter(usize);

        impl fmt::Write for Counter {
            fn write_str(&mut self, value: &str) -> fmt::Result {
                self.0 = self.0.checked_add(value.len()).ok_or(fmt::Error)?;
                Ok(())
            }
        }

        let retained = arguments;
        let mut counter = Counter(0);
        fmt::write(&mut counter, arguments)
            .map_err(|_| "compiler formatted string length overflowed".to_owned())?;
        self.string_length(counter.0)?;
        let mut value = String::new();
        value
            .try_reserve_exact(counter.0)
            .map_err(|error| format!("compiler string allocation failed: {error}"))?;
        fmt::write(&mut value, retained)
            .map_err(|_| "compiler formatted string rendering failed".to_owned())?;
        Ok(value)
    }

    fn string_length(&mut self, length: usize) -> Result<(), String> {
        if length == 0 {
            return Err("compiler string is empty".to_owned());
        }
        self.items(1)?;
        self.bytes(length)
    }

    fn hexadecimal(&mut self, bytes: &[u8]) -> Result<String, String> {
        let length = bytes.len().saturating_mul(2);
        self.string_length(length)?;
        let mut encoded = String::new();
        encoded
            .try_reserve_exact(length)
            .map_err(|error| format!("compiler hexadecimal allocation failed: {error}"))?;
        for byte in bytes {
            use std::fmt::Write as _;
            let _ = write!(encoded, "{byte:02x}");
        }
        Ok(encoded)
    }
}

fn loaded_external_crates(
    tcx: TyCtxt<'_>,
    sources: &[CrateSource],
    budget: &mut Budget,
) -> Result<Vec<ExternalCrate>, String> {
    let mut loaded = Vec::new();
    for CrateSource { crate_num, paths } in sources {
        let source = tcx.used_crate_source(*crate_num);
        let sysroot = tcx.sess.opts.sysroot.path();
        let mut artifacts = Vec::new();
        let mut all_sysroot = true;
        for (path, canonical) in source.paths().zip(paths) {
            budget.edge(1)?;
            all_sysroot &= path.starts_with(sysroot);
            let text = canonical
                .to_str()
                .ok_or_else(|| "loaded artifact path is not UTF-8".to_owned())?;
            budget.items(1)?;
            artifacts
                .try_reserve(1)
                .map_err(|error| format!("loaded artifact allocation failed: {error}"))?;
            artifacts.push(budget.owned(text)?);
        }
        if artifacts.is_empty() {
            return Err("loaded compiler crate has no artifact evidence".to_owned());
        }
        if all_sysroot {
            continue;
        }
        artifacts.sort_unstable();
        artifacts.dedup();
        let crate_name = tcx.crate_name(*crate_num);
        let stable_crate_id =
            budget.formatted(format_args!("{:016x}", tcx.stable_crate_id(*crate_num)))?;
        budget.items(1)?;
        loaded
            .try_reserve(1)
            .map_err(|error| format!("loaded crate allocation failed: {error}"))?;
        loaded.push(ExternalCrate {
            crate_name: budget.owned(crate_name.as_str())?,
            stable_crate_id,
            artifacts,
        });
    }
    loaded.sort_unstable();
    if loaded.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err("duplicate loaded compiler crate evidence".to_owned());
    }
    Ok(loaded)
}

impl<'tcx> Builder<'tcx, '_, '_, '_> {
    fn breadcrumb(
        &mut self,
        state: &'static str,
        stage: &'static str,
        operation: &'static str,
        def_id: DefId,
        namespace: Namespace,
        deduplication: &'static str,
    ) -> Result<(), String> {
        let Some(diagnostic) = self.diagnostic.as_mut() else {
            return Ok(());
        };
        let raw_hash = self.tcx.def_path_hash(def_id).0.to_le_bytes();
        let hash = hex(&raw_hash)?;
        let path = self.tcx.def_path_str(def_id);
        let mut identity = String::new();
        let retained_path = path
            .len()
            .min(DIAGNOSTIC_IDENTITY_BYTES.saturating_sub(hash.len() + 1));
        identity
            .try_reserve_exact(hash.len().saturating_add(1).saturating_add(retained_path))
            .map_err(|error| {
                format!("failed to allocate recursion diagnostic identity: {error}")
            })?;
        identity.push_str(&hash);
        identity.push(':');
        let mut path_end = retained_path;
        while !path.is_char_boundary(path_end) {
            path_end = path_end.saturating_sub(1);
        }
        identity.push_str(&path[..path_end]);
        diagnostic.breadcrumb(
            state,
            stage,
            operation,
            match namespace {
                Namespace::Type => "type",
                Namespace::Value => "value",
                Namespace::Macro => "macro",
            },
            &identity,
            DiagnosticIdentity {
                hash: raw_hash,
                namespace,
            },
            None,
            deduplication,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn instantiated_breadcrumb(
        &mut self,
        state: &'static str,
        stage: &'static str,
        operation: &'static str,
        def_id: DefId,
        namespace: Namespace,
        ty: Ty<'tcx>,
        deduplication: &'static str,
    ) -> Result<(), String> {
        let Some(diagnostic) = self.diagnostic.as_mut() else {
            return Ok(());
        };
        let raw_hash = self.tcx.def_path_hash(def_id).0.to_le_bytes();
        let hash = hex(&raw_hash)?;
        let path = self.tcx.def_path_str(def_id);
        let mut identity = String::new();
        let retained_path = path
            .len()
            .min(DIAGNOSTIC_IDENTITY_BYTES.saturating_sub(hash.len() + 1));
        identity
            .try_reserve_exact(hash.len().saturating_add(1).saturating_add(retained_path))
            .map_err(|error| {
                format!("failed to allocate recursion diagnostic identity: {error}")
            })?;
        identity.push_str(&hash);
        identity.push(':');
        let mut path_end = retained_path;
        while !path.is_char_boundary(path_end) {
            path_end = path_end.saturating_sub(1);
        }
        identity.push_str(&path[..path_end]);
        let mut instantiation = DefaultHasher::new();
        ty.hash(&mut instantiation);
        diagnostic.breadcrumb(
            state,
            stage,
            operation,
            match namespace {
                Namespace::Type => "type",
                Namespace::Value => "value",
                Namespace::Macro => "macro",
            },
            &identity,
            DiagnosticIdentity {
                hash: raw_hash,
                namespace,
            },
            Some(instantiation.finish()),
            deduplication,
            false,
        )
    }

    fn reexport(&mut self, reexport: RustReexport) -> Result<Reexport, String> {
        let identified =
            |builder: &mut Self, kind: ReexportKind, id: DefId| -> Result<Reexport, String> {
                let crate_name = builder.tcx.crate_name(id.krate);
                let stable_crate_id = builder.budget.formatted(format_args!(
                    "{:016x}",
                    builder.tcx.stable_crate_id(id.krate)
                ))?;
                Ok(Reexport {
                    kind,
                    evidence: ReexportEvidence::Identified {
                        item: ReexportId {
                            crate_name: builder.budget.owned(crate_name.as_str())?,
                            stable_crate_id,
                            def_path_hash: builder.def_hash(id)?,
                        },
                        span: builder.span(builder.tcx.def_span(id))?,
                    },
                })
            };
        match reexport {
            RustReexport::Single(id) => identified(self, ReexportKind::Single, id),
            RustReexport::Glob(id) => identified(self, ReexportKind::Glob, id),
            RustReexport::ExternCrate(id) => identified(self, ReexportKind::ExternCrate, id),
            RustReexport::MacroUse => Ok(Reexport {
                kind: ReexportKind::MacroUse,
                evidence: ReexportEvidence::IdentitylessMacro,
            }),
            RustReexport::MacroExport => Ok(Reexport {
                kind: ReexportKind::MacroExport,
                evidence: ReexportEvidence::IdentitylessMacro,
            }),
        }
    }

    /// The public alias of the selected crate with no parameters that
    /// names `ty`, a generic type at fixed arguments, as iced's
    /// `Renderer` names `fallback::Renderer<iced_wgpu::Renderer,
    /// iced_tiny_skia::Renderer>` (D604.5). The selected crate's modules
    /// are walked once.
    fn instance_alias(&mut self, ty: Ty<'tcx>) -> Option<DefId> {
        if !matches!(ty.kind(), ty::Adt(_, arguments) if !arguments.is_empty()) {
            return None;
        }
        self.find_aliases();
        self.instance_aliases
            .as_ref()?
            .iter()
            .find(|(_, aliased)| *aliased == ty)
            .map(|(alias, _)| *alias)
    }

    /// The selected crate's public alias that passes its own parameters on,
    /// all and in order, to the struct or enum `target`, as iced's
    /// `widget::Text<'a, Theme = ..> = core::widget::Text<'a, Theme>`: Rust
    /// code outside the crates may write the type only through it.
    fn passing_alias(&mut self, target: DefId) -> Option<DefId> {
        self.find_aliases();
        self.passing_aliases.get(&target).copied()
    }

    /// Walks the selected crate's modules once for its public aliases.
    fn find_aliases(&mut self) {
        if self.instance_aliases.is_none() {
            let tcx = self.tcx;
            let mut found = Vec::new();
            let mut passing = HashMap::new();
            let mut modules = vec![self.selected.as_def_id()];
            let mut seen = HashSet::new();
            while let Some(module) = modules.pop() {
                if !seen.insert(module) {
                    continue;
                }
                for child in tcx.module_children(module) {
                    if !child.vis.is_public() {
                        continue;
                    }
                    let Res::Def(kind, def_id) = child.res else {
                        continue;
                    };
                    match kind {
                        DefKind::Mod if def_id.krate == self.selected => modules.push(def_id),
                        DefKind::TyAlias if tcx.generics_of(def_id).count() == 0 => {
                            let aliased =
                                tcx.type_of(def_id).instantiate_identity().skip_norm_wip();
                            if matches!(aliased.kind(), ty::Adt(_, arguments) if !arguments.is_empty())
                                && !found.iter().any(|(known, _)| *known == def_id)
                            {
                                found.push((def_id, aliased));
                            }
                        }
                        DefKind::TyAlias => {
                            if let Some(target) = passed_on_target(tcx, def_id) {
                                passing.entry(target).or_insert(def_id);
                            }
                        }
                        _ => {}
                    }
                }
            }
            self.instance_aliases = Some(found);
            self.passing_aliases = passing;
        }
    }

    fn ensure_with_demand(
        &mut self,
        def_id: DefId,
        namespace: Namespace,
        demand: Level,
    ) -> Result<(), String> {
        let owner = self.compiler_definition_owner(def_id)?;
        self.request_definition(def_id, namespace, owner, demand)
    }

    fn request_definition(
        &mut self,
        def_id: DefId,
        namespace: Namespace,
        owner: Owner,
        demand: Level,
    ) -> Result<(), String> {
        let (request, alias) = self.definition_request(def_id, namespace, owner, demand)?;
        self.budget.items(2)?;
        self.emissions.push(Emission::Request { request, alias });
        Ok(())
    }

    /// The request for `def_id` at `demand`. A type the root reaches only
    /// through an alias that passes its parameters on is written through
    /// that alias, so the alias's shape comes with it (D604.5).
    fn definition_request(
        &mut self,
        def_id: DefId,
        namespace: Namespace,
        owner: Owner,
        demand: Level,
    ) -> Result<(engine::Request, Option<engine::Request>), String> {
        let alias = if namespace == Namespace::Type
            && matches!(self.tcx.def_kind(def_id), DefKind::Struct | DefKind::Enum)
            && let Some(alias) = self.passing_alias(def_id)
        {
            let owner = self.compiler_definition_owner(alias)?;
            Some(engine::Request {
                key: self.key(alias, Namespace::Type),
                owner: raw(&owner)?,
                level: Level::Shape,
            })
        } else {
            None
        };
        let request = engine::Request {
            key: self.key(def_id, namespace),
            owner: raw(&owner)?,
            level: demand,
        };
        Ok((request, alias))
    }

    fn request_trait_obligation(
        &mut self,
        owner: DefId,
        trait_id: DefId,
        arguments: crate::compat::GenericArgsRef<'tcx>,
        polarity: crate::compat::ClausePolarity,
        associated: Option<DefId>,
    ) -> Result<(), String> {
        let self_ty = arguments
            .iter()
            .next()
            .and_then(|argument| argument.as_type())
            .ok_or_else(|| "trait obligation Self argument is absent".to_owned())?;
        let obligation = TraitObligation {
            trait_id,
            self_ty,
            arguments,
            polarity,
            associated,
            param_env: self.tcx.param_env(owner),
            relevance: owner,
        };
        let key = self.obligation_key(obligation);
        self.obligations.insert(key.clone(), obligation);
        self.budget.items(1)?;
        let class = match obligation.self_ty.kind() {
            // A bound that fixes a parameter's associated type, as iced's
            // `impl Widget for Image<Handle>` has `Renderer: image::Renderer<
            // Handle = Handle>`, reads the trait's implementations at each
            // type only an alias names wherever it is, so the classifier can
            // read what the bound fixes there.
            ty::Param(_) if obligation.associated.is_some() => engine::Class::Concrete,
            ty::Param(_) => engine::Class::Parameter,
            _ if parameter_projection(obligation.self_ty) => engine::Class::Parameter,
            ty::Bound(..) | ty::Placeholder(_) | ty::Infer(_) | ty::Alias(..) => {
                engine::Class::Inert
            }
            _ => engine::Class::Concrete,
        };
        self.emissions.push(Emission::Obligation { key, class });
        Ok(())
    }

    fn process_trait_obligation(
        &mut self,
        obligation: TraitObligation<'tcx>,
        selected: bool,
    ) -> Result<(), String> {
        if self.tcx.def_kind(obligation.trait_id) != DefKind::Trait {
            return Err("implementation obligation owner is not a trait".to_owned());
        }
        // A parameter, bound variable, or alias carries symbolic trait
        // evidence. It has no concrete receiver candidate until a later
        // instantiation and therefore must not fan out to every currently
        // loaded implementation. Concrete constructors containing
        // parameters (for example `Wrapper<T>` or `&T`) remain eligible.
        match crate::compat::kind(obligation.self_ty) {
            // A bound that fixes an associated type only asks what the
            // trait's implementations give it.
            ty::Param(_) if obligation.associated.is_some() => {
                return self.request_relation_implementations(obligation);
            }
            ty::Param(parameter) if selected => {
                self.request_relation_implementations(obligation)?;
                return self.process_scalar_predicate_obligation(obligation, *parameter);
            }
            // A bound on a parameter's projection that ties another
            // parameter, as rand's `I::Item: SampleBorrow<X>`: the trait's
            // implementations, as for a parameter's own bound (#1084).
            _ if selected && parameter_projection(obligation.self_ty) => {
                return self.request_relation_implementations(obligation);
            }
            ty::Param(_) | ty::Bound(..) | ty::Placeholder(_) | ty::Infer(_) | ty::Alias(..) => {
                return Ok(())
            }
            _ => {}
        }
        let obligation_key = obligation.key();
        let (mut candidates, cache_was_absent) =
            match take_owned_candidate_bucket(&mut self.obligation_candidates, &obligation_key) {
                Some(candidates) => (candidates, false),
                None => (Vec::new(), true),
            };
        if cache_was_absent {
            candidates = self.relevant_implementations(obligation.trait_id, obligation.self_ty)?;
            self.budget.edge(candidates.len())?;
            self.budget.items(candidates.len())?;
            candidates.sort_unstable_by_key(|implementation| {
                self.tcx.def_path_hash(implementation.id()).0.to_le_bytes()
            });
            candidates.dedup();
            self.budget.items(1)?;
            self.obligation_candidates.try_reserve(1).map_err(|error| {
                format!("trait obligation candidate cache allocation failed: {error}")
            })?;
        }
        let result = (|| {
            for implementation in candidates.iter().copied() {
                let candidate_trait = self
                    .tcx
                    .impl_opt_trait_ref(implementation.id())
                    .map(|reference| reference.instantiate_identity().skip_norm_wip())
                    .ok_or_else(|| {
                        "rustc relevant trait candidate is an inherent implementation".to_owned()
                    })?;
                if candidate_trait.def_id != obligation.trait_id {
                    return Err("rustc relevant candidate trait identity disagrees".to_owned());
                }
                let associated = obligation
                    .associated
                    .map(|trait_item| AssociatedObligation {
                        kind: AssociatedDemandKind::SelectedMember,
                        trait_item: Some(trait_item),
                        arguments: Some(obligation.arguments),
                        param_env: obligation.param_env,
                    });
                self.request_implementation(implementation, obligation.relevance, associated)?;
            }
            Ok(())
        })();
        if self
            .obligation_candidates
            .insert(obligation_key, candidates)
            .is_some()
        {
            return Err("trait obligation candidate cache identity collision".to_owned());
        }
        result
    }

    /// A selected item's bound `R: Trait<T>` that ties its parameter to
    /// another: the trait's implementations, so the classifier can read
    /// which self types give which trait arguments. rand's `random_range`
    /// has `R: SampleRange<T>`, implemented for `Range<T>`. Only a trait
    /// outside the sysroot with at most [`RELATION_IMPLEMENTATIONS`]
    /// implementations is read.
    fn request_relation_implementations(
        &mut self,
        obligation: TraitObligation<'tcx>,
    ) -> Result<(), String> {
        /// More implementations than this are not read.
        const RELATION_IMPLEMENTATIONS: usize = 64;
        // `P: Into<T>`, as Freya's `WindowConfig::new(impl Into<AppComponent>)`:
        // `T`'s implementations of `From<F>` for a parameter `F`, so the
        // classifier can read the callable one (D551.6), and those for a
        // concrete `S`, as Freya's `From<(u8, u8, u8)> for Fill`, so it can
        // read which argument shapes give `T`.
        if obligation.polarity == crate::compat::ClausePolarity::Positive
            && obligation.associated.is_none()
            && Some(obligation.trait_id) == self.tcx.get_diagnostic_item(rustc_span::sym::Into)
            && let Some(target) = obligation
                .arguments
                .get(1)
                .and_then(|argument| argument.as_type())
            && let ty::Adt(..) = target.kind()
            && let Some(from) = self.tcx.get_diagnostic_item(rustc_span::sym::From)
        {
            let mut implementations = self.relevant_implementations(from, target)?;
            implementations.sort_unstable_by_key(|implementation| {
                self.tcx.def_path_hash(implementation.id()).0.to_le_bytes()
            });
            for implementation in implementations.into_iter().take(RELATION_IMPLEMENTATIONS) {
                self.budget.edge(1)?;
                if self.tcx.impl_polarity(implementation.id()) == ty::ImplPolarity::Positive {
                    self.request_implementation(implementation, obligation.relevance, None)?;
                }
            }
            return Ok(());
        }
        // A projection of a parameter a selected signature names, as iced's
        // `Cache<Renderer>::draw` gives `Renderer::Geometry`: the trait's
        // implementations for each type only one of the selected crate's
        // aliases names (iced's `Renderer`) and for that type's arguments,
        // each with its associated type, so the classifier can read what
        // the projection is there (T318).
        if let Some(trait_item) = obligation.associated {
            if obligation.polarity != crate::compat::ClausePolarity::Positive
                || obligation.trait_id.krate == rustc_span::def_id::LOCAL_CRATE
                || self.is_sysroot_crate(obligation.trait_id.krate)?
                || self.tcx.def_kind(trait_item) != DefKind::AssocTy
            {
                return Ok(());
            }
            // The opaque type a trait's method returns, as iced's
            // `Function::with` returns `impl Fn(B) -> O`: what each blanket
            // implementation over a parameter of its own gives it, so the
            // classifier can read it where a callable fills that parameter.
            if self.tcx.opt_rpitit_info(trait_item).is_some() {
                let mut implementations = Vec::new();
                for implementation in self.implementations(obligation.trait_id)? {
                    self.budget.edge(1)?;
                    let impl_id = implementation.id();
                    if self.tcx.impl_polarity(impl_id) != ty::ImplPolarity::Positive {
                        continue;
                    }
                    let Some(reference) = self.tcx.impl_opt_trait_ref(impl_id) else {
                        continue;
                    };
                    if matches!(
                        reference
                            .instantiate_identity()
                            .skip_norm_wip()
                            .self_ty()
                            .kind(),
                        ty::Param(_)
                    ) {
                        implementations.push(implementation);
                    }
                }
                implementations.sort_unstable_by_key(|implementation| {
                    self.tcx.def_path_hash(implementation.id()).0.to_le_bytes()
                });
                let associated = Some(AssociatedObligation {
                    kind: AssociatedDemandKind::SelectedMember,
                    trait_item: Some(trait_item),
                    arguments: Some(obligation.arguments),
                    param_env: obligation.param_env,
                });
                for implementation in implementations {
                    self.request_implementation(implementation, obligation.relevance, associated)?;
                }
                return Ok(());
            }
            // A blanket implementation over a parameter of its own that sets
            // the item to one of its parameters, as futures' `impl<F, T, E>
            // TryFuture for F where F: Future<Output = Result<T, E>>` sets
            // `Ok = T`: what the projection is for every type it applies to,
            // so the classifier can read it from the implementation's bounds
            // (#1674).
            let mut blankets = Vec::new();
            for implementation in self.implementations(obligation.trait_id)? {
                self.budget.edge(1)?;
                let impl_id = implementation.id();
                if self.tcx.impl_polarity(impl_id) != ty::ImplPolarity::Positive {
                    continue;
                }
                let Some(reference) = self.tcx.impl_opt_trait_ref(impl_id) else {
                    continue;
                };
                let over_parameter = matches!(
                    reference
                        .instantiate_identity()
                        .skip_norm_wip()
                        .self_ty()
                        .kind(),
                    ty::Param(_)
                );
                let Some(value) = self.tcx.impl_item_implementor_ids(impl_id).get(&trait_item)
                else {
                    continue;
                };
                let value = self
                    .tcx
                    .type_of(*value)
                    .instantiate_identity()
                    .skip_norm_wip();
                if over_parameter && matches!(value.kind(), ty::Param(_)) {
                    blankets.push(implementation);
                }
            }
            blankets.sort_unstable_by_key(|implementation| {
                self.tcx.def_path_hash(implementation.id()).0.to_le_bytes()
            });
            let blanket = Some(AssociatedObligation {
                kind: AssociatedDemandKind::SelectedMember,
                trait_item: Some(trait_item),
                arguments: Some(obligation.arguments),
                param_env: obligation.param_env,
            });
            for implementation in blankets {
                self.request_implementation(implementation, obligation.relevance, blanket)?;
            }
            self.find_aliases();
            let aliased = self
                .instance_aliases
                .iter()
                .flatten()
                .map(|(_, aliased)| *aliased)
                .collect::<Vec<_>>();
            let mut arguments = Vec::new();
            for self_ty in &aliased {
                if let ty::Adt(_, adt_arguments) = self_ty.kind() {
                    arguments.extend(adt_arguments.types());
                }
            }
            // An alias's own type's implementation, as iced's `impl<A, B>
            // image::Renderer for fallback::Renderer<A, B> { type Handle =
            // A::Handle; }` at `iced::Renderer`, is kept whatever its value:
            // the classifier reads its projection at the type's arguments,
            // whose implementations follow.
            let mut implementations = Vec::new();
            let mut forwarding = Vec::new();
            for (self_ty, own) in aliased
                .iter()
                .map(|self_ty| (*self_ty, true))
                .chain(arguments.into_iter().map(|self_ty| (self_ty, false)))
            {
                self.budget.edge(1)?;
                let found = self.relevant_implementations(obligation.trait_id, self_ty)?;
                if own {
                    forwarding.extend(found.iter().map(|implementation| implementation.id()));
                }
                implementations.extend(found);
                if implementations.len() > RELATION_IMPLEMENTATIONS {
                    return Ok(());
                }
            }
            // Its implementations for `&str`, which no crate type holds and
            // the program's string fills, as iced_test's `impl Selector for
            // &str { type Output = Text; }` gives `S::Output` of
            // `click("Increment")` (#1678). And each one of a type that
            // forwards the item to the same item of its own parameter, as
            // `impl<P: Trait> Trait for Wrapper<P>` gives `type State =
            // P::State`: the classifier makes it a case whose value that
            // parameter's item fixes, as an opaque type that fills the
            // parameter gives it from its bound (#2060).
            for implementation in self.implementations(obligation.trait_id)? {
                self.budget.edge(1)?;
                let impl_id = implementation.id();
                let Some(reference) = self.tcx.impl_opt_trait_ref(impl_id) else {
                    continue;
                };
                let self_ty = reference.instantiate_identity().skip_norm_wip().self_ty();
                let forwarded = matches!(self_ty.kind(), ty::Adt(..))
                    && self
                        .tcx
                        .impl_item_implementor_ids(impl_id)
                        .get(&trait_item)
                        .is_some_and(|value| {
                            forwards_item(
                                self.tcx
                                    .type_of(*value)
                                    .instantiate_identity()
                                    .skip_norm_wip(),
                                trait_item,
                            )
                        });
                if forwarded
                    || matches!(
                        self_ty.kind(),
                        ty::Ref(_, target, ty::Mutability::Not) if target.is_str()
                    )
                {
                    implementations.push(implementation);
                }
            }
            if implementations.len() > RELATION_IMPLEMENTATIONS {
                return Ok(());
            }
            implementations.sort_unstable_by_key(|implementation| {
                self.tcx.def_path_hash(implementation.id()).0.to_le_bytes()
            });
            implementations.dedup();
            let associated = Some(AssociatedObligation {
                kind: AssociatedDemandKind::SelectedMember,
                trait_item: Some(trait_item),
                arguments: Some(obligation.arguments),
                param_env: obligation.param_env,
            });
            for implementation in implementations {
                let impl_id = implementation.id();
                let Some(value) = self.tcx.impl_item_implementor_ids(impl_id).get(&trait_item)
                else {
                    continue;
                };
                let value = self
                    .tcx
                    .type_of(*value)
                    .instantiate_identity()
                    .skip_norm_wip();
                if self.tcx.impl_polarity(impl_id) == ty::ImplPolarity::Positive
                    && (!matches!(value.kind(), ty::Alias(..))
                        || forwards_item(value, trait_item)
                        || forwarding.contains(&impl_id))
                {
                    self.request_implementation(implementation, obligation.relevance, associated)?;
                }
            }
            return Ok(());
        }
        if obligation.polarity != crate::compat::ClausePolarity::Positive
            || obligation.trait_id.krate == rustc_span::def_id::LOCAL_CRATE
            || self.is_sysroot_crate(obligation.trait_id.krate)?
        {
            return Ok(());
        }
        // A bound of no arguments ties no parameter, but its impl for a
        // string reference says at which lifetime a `&str` fills the
        // parameter, as `impl Heading for &'static str` makes a literal
        // passed to `heading(impl Heading)` live for the program. Two such
        // impls would overlap, so there is at most one. Its impls for
        // numbers say which type a literal is where only one of its kind
        // has one, as lilt's `Float` is `f32` alone (#1028).
        if obligation.arguments.len() < 2 {
            let mut implementations = Vec::new();
            for implementation in self.implementations(obligation.trait_id)? {
                self.budget.edge(1)?;
                let impl_id = implementation.id();
                let Some(reference) = self.tcx.impl_opt_trait_ref(impl_id) else {
                    continue;
                };
                let reference = reference.instantiate_identity().skip_norm_wip();
                let lends_or_numbers = match reference.self_ty().kind() {
                    ty::Ref(_, target, ty::Mutability::Not) => target.is_str(),
                    kind => matches!(kind, ty::Int(_) | ty::Uint(_) | ty::Float(_)),
                };
                if lends_or_numbers && self.tcx.impl_polarity(impl_id) == ty::ImplPolarity::Positive
                {
                    implementations.push(implementation);
                }
            }
            implementations.sort_unstable_by_key(|implementation| {
                self.tcx.def_path_hash(implementation.id()).0.to_le_bytes()
            });
            for implementation in implementations {
                self.request_implementation(implementation, obligation.relevance, None)?;
            }
            return Ok(());
        }
        // The selected crate's own relations: another selected crate's
        // impls are its own table's (#672).
        let mut implementations = self.implementations(obligation.trait_id)?;
        if implementations.len() > RELATION_IMPLEMENTATIONS {
            return Ok(());
        }
        self.budget.edge(implementations.len())?;
        implementations.sort_unstable_by_key(|implementation| {
            self.tcx.def_path_hash(implementation.id()).0.to_le_bytes()
        });
        for implementation in implementations {
            if self.tcx.impl_polarity(implementation.id()) == ty::ImplPolarity::Positive {
                self.request_implementation(implementation, obligation.relevance, None)?;
            }
        }
        Ok(())
    }

    fn process_scalar_predicate_obligation(
        &mut self,
        obligation: TraitObligation<'tcx>,
        parameter: ty::ParamTy,
    ) -> Result<(), String> {
        if obligation.polarity != crate::compat::ClausePolarity::Positive
            || obligation.associated.is_some()
            || obligation.arguments.len() != 1
            || self.parameter_owner_def_id(
                obligation.relevance,
                parameter.index,
                ParameterClass::Type,
            )? != obligation.relevance
        {
            return Ok(());
        }

        for (scalar, scalar_ty) in [
            (Scalar::Unit, self.tcx.types.unit),
            (Scalar::Bool, self.tcx.types.bool),
            (Scalar::Char, self.tcx.types.char),
            (Scalar::F64, self.tcx.types.f64),
            (Scalar::I64, self.tcx.types.i64),
        ] {
            let concrete_arguments = self.tcx.mk_args(&[scalar_ty.into()]);
            let concrete = TraitObligation {
                trait_id: obligation.trait_id,
                self_ty: scalar_ty,
                arguments: concrete_arguments,
                polarity: obligation.polarity,
                associated: None,
                param_env: ty::ParamEnv::empty(),
                relevance: obligation.relevance,
            };
            self.process_trait_obligation(concrete, false)?;
            let candidates = self
                .obligation_candidates
                .get(&concrete.key())
                .ok_or_else(|| "completed scalar predicate query is absent".to_owned())?;
            let applies = self
                .tcx
                .infer_ctxt()
                .build(ty::TypingMode::non_body_analysis())
                .type_implements_trait(obligation.trait_id, [scalar_ty], ty::ParamEnv::empty())
                .must_apply_modulo_regions();
            let mut direct = None;
            let mut ambiguous = false;
            if applies {
                for implementation in candidates.iter().copied() {
                    let impl_id = implementation.id();
                    let Some(reference) = self
                        .tcx
                        .impl_opt_trait_ref(impl_id)
                        .map(|reference| reference.instantiate_identity().skip_norm_wip())
                    else {
                        continue;
                    };
                    if reference.def_id != obligation.trait_id
                        || reference.args.len() != 1
                        || reference.self_ty() != scalar_ty
                        || self.tcx.impl_polarity(impl_id) != ty::ImplPolarity::Positive
                        || self.tcx.generics_of(impl_id).count() != 0
                        || !crate::compat::own_clauses(self.tcx, impl_id).is_empty()
                    {
                        continue;
                    }
                    if direct.replace(impl_id).is_some() {
                        ambiguous = true;
                    }
                }
            }
            let outcome = match (applies, direct, ambiguous) {
                (false, _, _) => ScalarPredicateOutcome::Absent,
                (true, Some(implementation), false) => ScalarPredicateOutcome::Positive {
                    implementation: self.id(implementation, Namespace::Type)?,
                },
                (true, _, _) => ScalarPredicateOutcome::Unresolved,
            };
            let key = ScalarPredicateKey {
                owner_hash: self.tcx.def_path_hash(obligation.relevance).0.to_le_bytes(),
                parameter: parameter.index,
                trait_hash: self.tcx.def_path_hash(obligation.trait_id).0.to_le_bytes(),
                scalar,
            };
            let proof = ScalarPredicateProof {
                owner: self.id(
                    obligation.relevance,
                    definition_namespace(self.tcx.def_kind(obligation.relevance)),
                )?,
                parameter: parameter.index,
                trait_id: self.id(obligation.trait_id, Namespace::Type)?,
                scalar,
                outcome,
            };
            self.budget.items(1)?;
            self.emissions.push(Emission::Scalar {
                key: format!(
                    "{}:{}:{}:{:?}",
                    hex(&key.owner_hash)?,
                    key.parameter,
                    hex(&key.trait_hash)?,
                    key.scalar
                ),
                proof,
            });
        }
        Ok(())
    }

    fn expand_selected_surface(&mut self, def_id: DefId) -> Result<(), String> {
        self.budget.items(1)?;
        self.breadcrumb(
            "begin",
            "selected-surface",
            "selected-surface",
            def_id,
            definition_namespace(self.tcx.def_kind(def_id)),
            "definition",
        )?;
        let kind = self.tcx.def_kind(def_id);
        let associated_default =
            kind == DefKind::AssocTy && self.tcx.defaultness(def_id).has_value();
        match selected_surface_work(kind, associated_default) {
            SelectedSurfaceWork::StructLike => {
                for field in &self.tcx.adt_def(def_id).non_enum_variant().fields {
                    self.edge(1)?;
                    if field.vis.is_public() {
                        let ty = self
                            .tcx
                            .type_of(field.did)
                            .instantiate_identity()
                            .skip_norm_wip();
                        self.expand_selected_type(ty)?;
                    }
                }
                Ok(())
            }
            SelectedSurfaceWork::Enum => {
                for variant in self.tcx.adt_def(def_id).variants() {
                    self.edge(variant.fields.len())?;
                    for field in &variant.fields {
                        if field.vis.is_public() {
                            let ty = self
                                .tcx
                                .type_of(field.did)
                                .instantiate_identity()
                                .skip_norm_wip();
                            self.expand_selected_type(ty)?;
                        }
                    }
                }
                Ok(())
            }
            SelectedSurfaceWork::Typed => {
                let ty = self
                    .tcx
                    .type_of(def_id)
                    .instantiate_identity()
                    .skip_norm_wip();
                self.expand_selected_type(ty)
            }
            SelectedSurfaceWork::Function => {
                let signature = self
                    .tcx
                    .fn_sig(def_id)
                    .instantiate_identity()
                    .skip_norm_wip()
                    .skip_binder();
                for ty in signature
                    .inputs()
                    .iter()
                    .copied()
                    .chain(std::iter::once(signature.output()))
                {
                    self.expand_selected_type(ty)?;
                }
                Ok(())
            }
            SelectedSurfaceWork::Trait => {
                for item in self.tcx.associated_items(def_id).in_definition_order() {
                    self.edge(1)?;
                    self.ensure_with_demand(
                        item.def_id,
                        namespace(item.namespace()),
                        Level::Selected,
                    )?;
                }
                Ok(())
            }
            SelectedSurfaceWork::AssociatedTypeDefault => {
                let ty = self
                    .tcx
                    .type_of(def_id)
                    .instantiate_identity()
                    .skip_norm_wip();
                self.expand_selected_type(ty)
            }
            SelectedSurfaceWork::Noop => Ok(()),
            SelectedSurfaceWork::Reject => Err(format!(
                "selected public surface has unsupported compiler kind `{}`",
                def_kind_text(kind)
            )),
        }?;
        self.breadcrumb(
            "complete",
            "selected-surface",
            "selected-surface",
            def_id,
            definition_namespace(kind),
            "definition",
        )?;
        Ok(())
    }

    fn expand_selected_type(&mut self, ty: Ty<'tcx>) -> Result<(), String> {
        for argument in ty.walk() {
            self.edge(1)?;
            if let Some(inner) = argument.as_type()
                && let ty::Adt(definition, _) = inner.kind()
                && !self.is_sysroot_crate(definition.did().krate)?
            {
                let def_id = definition.did();
                self.instantiated_breadcrumb(
                    "begin",
                    "selected-surface",
                    "selected-type-edge",
                    def_id,
                    Namespace::Type,
                    inner,
                    "definition",
                )?;
                if self.tcx.visibility(def_id).is_public() {
                    self.ensure_with_demand(def_id, Namespace::Type, Level::Selected)?;
                } else {
                    self.ensure_with_demand(def_id, Namespace::Type, Level::Shape)?;
                }
                self.instantiated_breadcrumb(
                    "complete",
                    "selected-surface",
                    "selected-type-edge",
                    def_id,
                    Namespace::Type,
                    inner,
                    "definition",
                )?;
            }
        }
        Ok(())
    }

    fn ensure(&mut self, def_id: DefId, namespace: Namespace) -> Result<(), String> {
        self.ensure_with_demand(def_id, namespace, Level::Shape)
    }

    fn materialize_shape(
        &mut self,
        def_id: DefId,
        namespace: Namespace,
        owner: Owner,
    ) -> Result<(), String> {
        if def_id.is_local() {
            Err("selected metadata refers to the Rawr probe crate".to_owned())
        } else if self.is_sysroot_crate(def_id.krate)? {
            self.insert_sysroot(def_id, namespace, owner)
        } else {
            self.insert_external(def_id, namespace, owner)
        }
    }

    fn insert_definition(
        &mut self,
        def_id: DefId,
        namespace: Namespace,
        owner: Owner,
    ) -> Result<(), String> {
        self.request_definition(def_id, namespace, owner, Level::Shape)
    }

    fn insert_external(
        &mut self,
        def_id: DefId,
        namespace: Namespace,
        owner: Owner,
    ) -> Result<(), String> {
        if matches!(self.tcx.def_kind(def_id), DefKind::Impl { .. }) {
            // An impl is an anonymous coherence identity, not a nameable Rust
            // definition. External metadata is therefore not required to
            // encode visibility for it. The implementation ledger retains the
            // identity; its exact trait, Self-type, and associated-item
            // relevance is materialized by `insert_external_implementation`.
            return Ok(());
        }
        let owner = self.validate_definition_owner(def_id, owner)?;
        self.register_external(def_id.krate)?;
        let anonymous_support = match associated_path_kind(self.tcx, def_id)? {
            Some(AssociatedPathKind::AnonymousSupport(support)) => {
                self.validate_anonymous_associated_owner(support, &owner)?;
                Some(support)
            }
            Some(AssociatedPathKind::Named) | None => None,
        };
        self.budget.items(1)?;
        // rustc encodes no visibility for an opaque type in a crate's
        // metadata (asking for one is an ICE); it is as visible as the item
        // that defines it, the function whose output it is or its alias.
        let visibility = if matches!(self.tcx.def_kind(def_id), DefKind::OpaqueTy) {
            self.tcx.visibility(self.tcx.parent(def_id))
        } else {
            self.tcx.visibility(def_id)
        };
        // Intrinsic facts include owned private declarations as semantic support.
        // Their visibility remains exact; ordinary facade capture still requires
        // a nameable declaration and never gains a new public export here.
        let nameable = self.invocation.inventory
            || visibility.is_public()
            || matches!(&owner, Owner::Implementation { .. });
        let shape = if nameable {
            self.local_shape(def_id)
        } else {
            Ok(Shape::UnnameablePrivate)
        };
        let inherent = if nameable {
            self.inherent_names(def_id)?
        } else {
            Vec::new()
        };
        let implementors = if nameable {
            self.implementors(def_id)?
        } else {
            None
        };
        let definition = Definition {
            inherent,
            implementors,
            id: self.id(def_id, namespace)?,
            display_path: self.definition_path(def_id)?,
            owner,
            visibility: self.visibility(visibility)?,
            shape: shape?,
            span: self.span(self.tcx.def_span(def_id))?,
            origin: match anonymous_support {
                Some(_) => Origin::Synthesized {
                    mechanism: self.budget.owned("return-position-impl-trait-in-trait")?,
                },
                None => self.origin(self.tcx.def_span(def_id))?,
            },
        };
        let alias = (namespace == Namespace::Type && self.tcx.def_kind(def_id) == DefKind::TyAlias)
            .then(|| passed_on_target(self.tcx, def_id))
            .flatten()
            .map(|target| self.alias_target(target))
            .transpose()?;
        self.emit_definition(def_id, namespace, &definition, alias)
    }

    /// A definition's impl tables, as `reading` reads them.
    fn expand_implementations(&mut self, def_id: DefId, reading: Reading) -> Result<(), String> {
        self.budget.items(1)?;
        let kind = self.tcx.def_kind(def_id);
        self.breadcrumb(
            "begin",
            "implementation",
            "implementations",
            def_id,
            definition_namespace(kind),
            "definition",
        )?;
        match implementation_work(kind) {
            // A selected trait contributes its own associated surface below.
            // Implementations require an exact Self-bearing predicate,
            // projection, or demanded nominal edge; a trait definition alone
            // is not an unconstrained request for every implementation. Its
            // impls for a number, `bool` or `char` are the members it gives
            // the scalar, which no type of a crate's holds, as num-traits'
            // `impl NumCast for u64` gives `u64` its `to_u32`
            // (`surface::scalar`).
            // A std trait's impls for scalars are std's, which Rawr's own
            // std gives them; extracting them, as core's `impl From<u8> for
            // u64` of a program that names `From`, brought their members
            // without the sysroot impls that own them.
            ImplementationWork::Trait if self.is_sysroot_crate(def_id.krate)? => {}
            ImplementationWork::Trait => {
                let mut scalars = Vec::new();
                // A trait with associated types gives each of its crate's
                // own impls' types, which a program's copy of the crate's
                // generic code projects on the trait's parameter, as iced's
                // `Container` holds `Theme::Class<'a>` of iced_widget's
                // `impl container::Catalog for Theme` (#2698). A type's
                // own crate's impls come with the type.
                let associated_types = self
                    .tcx
                    .associated_items(def_id)
                    .in_definition_order()
                    .any(|item| item.is_type());
                for implementation in self.implementations(def_id)? {
                    self.budget.edge(1)?;
                    let impl_id = implementation.id();
                    let Some(reference) = self.tcx.impl_opt_trait_ref(impl_id) else {
                        continue;
                    };
                    if associated_types
                        && impl_id.krate == def_id.krate
                        && self.tcx.impl_polarity(impl_id) == ty::ImplPolarity::Positive
                    {
                        let nominal = AssociatedObligation {
                            kind: AssociatedDemandKind::NominalSurface,
                            trait_item: None,
                            arguments: None,
                            param_env: self.tcx.param_env(impl_id),
                        };
                        self.request_implementation(implementation, def_id, Some(nominal))?;
                    }
                    let reference = reference.instantiate_identity().skip_norm_wip();
                    if matches!(
                        reference.self_ty().kind(),
                        ty::Int(_) | ty::Uint(_) | ty::Float(_) | ty::Bool | ty::Char
                    ) && self.tcx.impl_polarity(impl_id) == ty::ImplPolarity::Positive
                    {
                        scalars.push((implementation, reference.args));
                    }
                }
                scalars.sort_unstable_by_key(|(implementation, _)| {
                    self.tcx.def_path_hash(implementation.id()).0.to_le_bytes()
                });
                // Each of the trait's functions, as the selected trait's own
                // surface selects them all.
                let functions = self
                    .tcx
                    .associated_items(def_id)
                    .in_definition_order()
                    .filter(|item| self.tcx.def_kind(item.def_id) == DefKind::AssocFn)
                    .map(|item| item.def_id)
                    .collect::<Vec<_>>();
                for (implementation, arguments) in scalars {
                    for function in &functions {
                        self.budget.edge(1)?;
                        let associated = AssociatedObligation {
                            kind: AssociatedDemandKind::SelectedMember,
                            trait_item: Some(*function),
                            arguments: Some(arguments),
                            param_env: self.tcx.param_env(implementation.id()),
                        };
                        self.request_implementation(implementation, def_id, Some(associated))?;
                    }
                }
                self.request_slice_applications(def_id)?;
            }
            ImplementationWork::Nominal => {
                // The names its inherent impls give: a demanded member of one
                // of them needs no trait (`Unit::Member`).
                let mut names = self
                    .tcx
                    .inherent_impls(def_id)
                    .iter()
                    .flat_map(|implementation| {
                        self.tcx
                            .associated_items(*implementation)
                            .in_definition_order()
                            .map(|item| item.name().to_string())
                    })
                    .collect::<Vec<_>>();
                names.sort_unstable();
                names.dedup();
                self.emissions.push(Emission::Inherent { names });
                let inherent_count = if reading == Reading::Implementations {
                    self.tcx.inherent_impls(def_id).len()
                } else {
                    0
                };
                self.edge(inherent_count)?;
                self.budget.items(inherent_count)?;
                let mut inherent = Vec::new();
                inherent
                    .try_reserve_exact(inherent_count)
                    .map_err(|error| {
                        format!("inherent implementation allocation failed: {error}")
                    })?;
                inherent.extend_from_slice(&self.tcx.inherent_impls(def_id)[..inherent_count]);
                inherent.sort_unstable_by_key(|impl_id| {
                    self.tcx.def_path_hash(*impl_id).0.to_le_bytes()
                });
                inherent.dedup();
                let scope = self.scope()?;
                let inherent = inherent
                    .into_iter()
                    .filter_map(|implementation| scope.reached(implementation))
                    .collect::<Vec<_>>();
                let nominal_demand = Some(AssociatedObligation {
                    kind: AssociatedDemandKind::NominalSurface,
                    trait_item: None,
                    arguments: None,
                    param_env: self.tcx.param_env(def_id),
                });
                for implementation in inherent {
                    self.request_implementation(implementation, def_id, nominal_demand)?;
                }
                self.ensure_implementation_index(def_id.krate)?;
                // The middle level reads the bucket and leaves it, so the
                // type's `Implementations`, if it is read at `Selected`
                // later, requests the same candidates.
                let candidates = if reading == Reading::Implementations {
                    self.implementation_index
                        .get_mut(&def_id.krate)
                        .and_then(|index| take_owned_candidate_bucket(index, &def_id))
                        .unwrap_or_default()
                } else {
                    self.implementation_index
                        .get(&def_id.krate)
                        .and_then(|index| index.get(&def_id))
                        .cloned()
                        .unwrap_or_default()
                };
                for implementation in candidates {
                    self.request_implementation(implementation, def_id, nominal_demand)?;
                }
            }
            ImplementationWork::Noop => {}
            ImplementationWork::Reject => {
                return Err(format!(
                    "implementation expansion has unsupported compiler kind `{}`",
                    def_kind_text(kind)
                ));
            }
        }
        self.breadcrumb(
            "complete",
            "implementation",
            "implementations",
            def_id,
            definition_namespace(kind),
            "definition",
        )?;
        Ok(())
    }

    fn ensure_implementation_index(&mut self, crate_num: CrateNum) -> Result<(), String> {
        if self.implementation_index.contains_key(&crate_num) {
            return Ok(());
        }
        let tcx = self.tcx;
        let scope = self.scope()?;
        let implementations = tcx
            .trait_impls_in_crate(crate_num)
            .iter()
            .filter_map(|implementation| scope.reached(*implementation))
            .collect::<Vec<_>>();
        let mut index: HashMap<DefId, Vec<scope::Reached>> = HashMap::new();
        for implementation in implementations {
            let self_type = tcx
                .type_of(implementation.id())
                .instantiate_identity()
                .skip_norm_wip();
            let trait_ref = tcx
                .impl_opt_trait_ref(implementation.id())
                .map(|reference| reference.instantiate_identity().skip_norm_wip());
            for argument in self_type.walk().chain(
                trait_ref
                    .into_iter()
                    .flat_map(|reference| reference.args.iter()),
            ) {
                self.edge(1)?;
                if let Some(inner) = argument.as_type()
                    && let ty::Adt(definition, _) = inner.kind()
                {
                    let nominal = definition.did();
                    if !index.contains_key(&nominal) {
                        self.budget.items(1)?;
                        index.try_reserve(1).map_err(|error| {
                            format!("implementation index allocation failed: {error}")
                        })?;
                    }
                    let candidates = index.entry(nominal).or_default();
                    if candidates.last() != Some(&implementation) {
                        self.budget.items(1)?;
                        candidates.try_reserve(1).map_err(|error| {
                            format!("implementation index allocation failed: {error}")
                        })?;
                        candidates.push(implementation);
                    }
                }
            }
        }
        for candidates in index.values_mut() {
            candidates.sort_unstable_by_key(|implementation| {
                tcx.def_path_hash(implementation.id()).0.to_le_bytes()
            });
            candidates.dedup();
        }
        self.budget.items(1)?;
        self.implementation_index
            .try_reserve(1)
            .map_err(|error| format!("implementation index allocation failed: {error}"))?;
        self.implementation_index.insert(crate_num, index);
        Ok(())
    }

    fn expand_associated_obligations(
        &mut self,
        impl_id: DefId,
        compiler_trait_ref: Option<ty::TraitRef<'tcx>>,
        obligations: &[AssociatedObligation<'tcx>],
        implementation_id: &Id,
        application: bool,
    ) -> Result<Vec<Id>, String> {
        let mut selected = BTreeMap::new();
        match compiler_trait_ref {
            None => {
                if obligations
                    .iter()
                    .any(|obligation| obligation.kind == AssociatedDemandKind::SelectedMember)
                {
                    return Err(
                        "trait associated obligation resolved to an inherent implementation"
                            .to_owned(),
                    );
                }
                if obligations
                    .iter()
                    .any(|obligation| obligation.kind == AssociatedDemandKind::NominalSurface)
                {
                    for item in self.tcx.associated_items(impl_id).in_definition_order() {
                        if self.tcx.visibility(item.def_id).is_public() {
                            self.select_associated_definition(item.def_id, &mut selected)?;
                        }
                    }
                }
                for obligation in obligations
                    .iter()
                    .filter(|obligation| obligation.kind == AssociatedDemandKind::InherentMember)
                {
                    let item = obligation
                        .trait_item
                        .ok_or_else(|| "inherent member obligation lost its item".to_owned())?;
                    self.select_associated_definition(item, &mut selected)?;
                }
            }
            Some(reference) => {
                let trait_id: DefId = reference.def_id;
                let implementors = self.tcx.impl_item_implementor_ids(impl_id);
                for obligation in obligations.iter() {
                    match obligation.kind {
                        // A demanded nominal admits a trait implementation header as
                        // applicability evidence. It does not make every trait member
                        // a selected source surface: a member of a std trait is
                        // demanded where the program names it, as a crate trait's
                        // is (#709). A Rust future's `Output` is the exception:
                        // Rawr types the future as `Task<Output>`. So is a
                        // crate trait's associated type, which a program's
                        // copy of the crate's generic code projects on the
                        // trait's parameter, as iced's `Container` holds
                        // `Theme::Class<'a>` (#2698).
                        AssociatedDemandKind::NominalSurface => {
                            if Some(trait_id) == self.tcx.lang_items().future_trait()
                                && let Some(output) = self.tcx.lang_items().future_output()
                            {
                                self.select_trait_item_for_impl(
                                    impl_id,
                                    trait_id,
                                    output,
                                    implementors,
                                    &mut selected,
                                )?;
                            }
                            // A crate's generic impl of a trait for the
                            // demanded type gives each of the trait's
                            // functions too, as `ui`'s `From<Text<T>> for
                            // Element<M, T>` gives `from`: no prepared
                            // binding names a generic impl's member, and a
                            // program's held instance of its types joins it
                            // (D1158.2, D1159).
                            if !self.is_sysroot_crate(impl_id.krate)?
                                && self.tcx.generics_of(impl_id).own_params.iter().any(
                                    |parameter| {
                                        matches!(
                                            parameter.kind,
                                            ty::GenericParamDefKind::Type { .. }
                                        )
                                    },
                                )
                            {
                                let functions = self
                                    .tcx
                                    .associated_items(trait_id)
                                    .in_definition_order()
                                    .filter(|item| {
                                        self.tcx.def_kind(item.def_id) == DefKind::AssocFn
                                    })
                                    .map(|item| item.def_id)
                                    .collect::<Vec<_>>();
                                self.edge(functions.len())?;
                                for item in functions {
                                    self.select_trait_item_for_impl(
                                        impl_id,
                                        trait_id,
                                        item,
                                        implementors,
                                        &mut selected,
                                    )?;
                                }
                            }
                            if !self.is_sysroot_crate(trait_id.krate)? {
                                let types = self
                                    .tcx
                                    .associated_items(trait_id)
                                    .in_definition_order()
                                    .filter(|item| item.is_type())
                                    .map(|item| item.def_id)
                                    .collect::<Vec<_>>();
                                self.edge(types.len())?;
                                for item in types {
                                    self.select_trait_item_for_impl(
                                        impl_id,
                                        trait_id,
                                        item,
                                        implementors,
                                        &mut selected,
                                    )?;
                                }
                            }
                        }
                        AssociatedDemandKind::InherentMember => {
                            return Err(
                                "inherent member obligation resolved to a trait implementation"
                                    .to_owned(),
                            );
                        }
                        AssociatedDemandKind::SelectedMember => {
                            let trait_item = obligation.trait_item.ok_or_else(|| {
                                "selected associated obligation lost its trait item".to_owned()
                            })?;
                            if obligation.arguments.is_none() {
                                return Err(
                                    "selected associated obligation lost substitutions".to_owned()
                                );
                            }
                            self.select_trait_item_for_impl(
                                impl_id,
                                trait_id,
                                trait_item,
                                implementors,
                                &mut selected,
                            )?;
                        }
                    }
                }
            }
        }

        let mut associated = Vec::new();
        self.budget.items(selected.len())?;
        associated
            .try_reserve_exact(selected.len())
            .map_err(|error| format!("associated item allocation failed: {error}"))?;
        for definition_id in selected.into_values() {
            let mut definition_id = definition_id;
            let mut item = self.tcx.associated_item(definition_id);
            if application && item.container_id(self.tcx) == impl_id {
                // A blanket implementation's own member (`ToString::to_string`
                // in `impl<T: Display> ToString for T`) is one definition that
                // every type it applies to shares. The application names the
                // trait's declaration instead, which dispatches to it.
                definition_id = item.trait_item_def_id().ok_or_else(|| {
                    "blanket application member has no trait declaration".to_owned()
                })?;
                item = self.tcx.associated_item(definition_id);
            }
            let item_namespace = namespace(item.namespace());
            let parent = item.container_id(self.tcx);
            let owner = if parent == impl_id {
                self.charge_id(implementation_id)?;
                Owner::Implementation {
                    id: implementation_id.clone(),
                }
            } else if self.tcx.def_kind(parent) == DefKind::Trait {
                Owner::Definition {
                    id: self.id(parent, Namespace::Type)?,
                }
            } else {
                return Err("selected associated item has an invalid compiler owner".to_owned());
            };
            self.insert_definition(definition_id, item_namespace, owner)?;
            self.breadcrumb(
                "begin",
                "implementation",
                "associated-obligation",
                definition_id,
                item_namespace,
                "definition+namespace",
            )?;
            self.ensure_with_demand(definition_id, item_namespace, Level::Selected)?;
            self.breadcrumb(
                "complete",
                "implementation",
                "associated-obligation",
                definition_id,
                item_namespace,
                "definition+namespace",
            )?;
            associated.push(self.id(definition_id, item_namespace)?);
        }
        associated.sort_unstable();
        associated.dedup();
        Ok(associated)
    }

    fn select_trait_item_for_impl(
        &mut self,
        impl_id: DefId,
        trait_id: DefId,
        trait_item: DefId,
        implementors: &rustc_hir::def_id::DefIdMap<DefId>,
        selected: &mut BTreeMap<[u8; 16], DefId>,
    ) -> Result<(), String> {
        let item = self.tcx.associated_item(trait_item);
        if item.container_id(self.tcx) != trait_id {
            return Err("associated obligation item does not belong to its trait".to_owned());
        }
        self.select_effective_trait_item(trait_item, implementors, selected)?;
        // A provided function that projects the trait's `Self`, as
        // `map<F: Fn(Self::Item) -> R>`, names the associated types the
        // implementation gives, which a member of it reads them as.
        if item.is_fn() && !implementors.contains_key(&trait_item) {
            for associated in self.projected_on_self(trait_id, trait_item) {
                if let Some(given) = implementors.get(&associated) {
                    self.select_associated_definition(*given, selected)?;
                }
            }
        }
        if item.is_fn() {
            let linked = self
                .tcx
                .associated_types_for_impl_traits_in_trait_or_impl(trait_id)
                .get(&trait_item)
                .map(Vec::as_slice)
                .unwrap_or_default();
            self.edge(linked.len())?;
            for linked_item in linked {
                self.select_effective_trait_item(*linked_item, implementors, selected)?;
            }
        }
        if !matches!(self.tcx.def_kind(impl_id), DefKind::Impl { of_trait: true }) {
            return Err("associated obligation target is not a trait implementation".to_owned());
        }
        Ok(())
    }

    /// The associated types of `trait_id` that its function `function`
    /// projects on the trait's `Self` in its signature or its own where
    /// clauses.
    fn projected_on_self(&self, trait_id: DefId, function: DefId) -> Vec<DefId> {
        let signature = self
            .tcx
            .fn_sig(function)
            .instantiate_identity()
            .skip_norm_wip()
            .skip_binder();
        let mut arguments = signature
            .inputs_and_output
            .iter()
            .map(ty::GenericArg::from)
            .collect::<Vec<_>>();
        for (clause, _) in crate::compat::own_clauses(self.tcx, function) {
            match clause.kind().skip_binder() {
                ty::ClauseKind::Trait(predicate) => {
                    arguments.extend(predicate.trait_ref.args.iter());
                }
                ty::ClauseKind::Projection(predicate) => {
                    arguments.extend(predicate.projection_term.args.iter());
                    arguments.extend(predicate.term.as_type().map(ty::GenericArg::from));
                }
                _ => {}
            }
        }
        let mut projected = arguments
            .into_iter()
            .flat_map(ty::GenericArg::walk)
            .filter_map(|argument| match argument.as_type()?.kind() {
                ty::Alias(_, alias)
                    if let ty::AliasTyKind::Projection { def_id } = alias.kind
                        && self.tcx.parent(def_id) == trait_id
                        && matches!(alias.self_ty().kind(), ty::Param(parameter) if parameter.index == 0) =>
                {
                    Some(def_id)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        projected.sort_unstable_by_key(|id| self.tcx.def_path_hash(*id).0.to_le_bytes());
        projected.dedup();
        projected
    }

    fn select_effective_trait_item(
        &mut self,
        trait_item: DefId,
        implementors: &rustc_hir::def_id::DefIdMap<DefId>,
        selected: &mut BTreeMap<[u8; 16], DefId>,
    ) -> Result<(), String> {
        let effective = effective_associated_item(
            trait_item,
            implementors.get(&trait_item).copied(),
            self.tcx.defaultness(trait_item).has_value(),
        )?;
        self.select_associated_definition(effective, selected)
    }

    fn select_associated_definition(
        &mut self,
        definition_id: DefId,
        selected: &mut BTreeMap<[u8; 16], DefId>,
    ) -> Result<(), String> {
        self.edge(1)?;
        let key = self.tcx.def_path_hash(definition_id).0.to_le_bytes();
        match selected.get(&key) {
            Some(existing) if *existing != definition_id => {
                Err("stable associated definition identity collision".to_owned())
            }
            Some(_) => Ok(()),
            None => {
                self.budget.items(1)?;
                selected.insert(key, definition_id);
                Ok(())
            }
        }
    }

    fn insert_implementation_relevance_owner(
        &mut self,
        owner_id: DefId,
        relevance: &mut BTreeSet<Id>,
    ) -> Result<(), String> {
        if !matches!(self.tcx.def_kind(owner_id), DefKind::Impl { .. }) {
            return self.insert_implementation_relevance_definition(owner_id, relevance);
        }

        let self_ty = self
            .tcx
            .type_of(owner_id)
            .instantiate_identity()
            .skip_norm_wip();
        for argument in self_ty.walk() {
            if let Some(inner) = argument.as_type()
                && let ty::Adt(definition, _) = inner.kind()
            {
                self.insert_implementation_relevance_definition(definition.did(), relevance)?;
            }
        }
        if let Some(reference) = self
            .tcx
            .impl_opt_trait_ref(owner_id)
            .map(|reference| reference.instantiate_identity().skip_norm_wip())
        {
            self.insert_implementation_relevance_definition(reference.def_id, relevance)?;
        }
        Ok(())
    }

    fn insert_implementation_relevance_definition(
        &mut self,
        def_id: DefId,
        relevance: &mut BTreeSet<Id>,
    ) -> Result<(), String> {
        if matches!(self.tcx.def_kind(def_id), DefKind::Impl { .. }) {
            return Err("implementation relevance did not resolve to nameable evidence".to_owned());
        }
        let namespace = definition_namespace(self.tcx.def_kind(def_id));
        self.edge(1)?;
        self.ensure(def_id, namespace)?;
        self.budget.items(1)?;
        relevance.insert(self.id(def_id, namespace)?);
        Ok(())
    }

    /// Every registration is emitted, so a unit replayed alone still names
    /// the crates it reached; the session keeps each crate's artifacts once.
    fn register_external(&mut self, crate_num: CrateNum) -> Result<(), String> {
        if let Some(external) = self.external.get(&crate_num) {
            let (crate_name, stable_crate_id) = (
                external.crate_name.clone(),
                external.stable_crate_id.clone(),
            );
            let emission = Emission::Register {
                sysroot: false,
                crate_name,
                stable_crate_id,
                segment: self.crate_segment(crate_num),
            };
            self.emissions.push(emission);
            return Ok(());
        }
        let mut artifacts = Vec::new();
        for path in self.tcx.used_crate_source(crate_num).paths() {
            self.edge(1)?;
            let path = canonical_path(path, "external artifact", self.budget)?;
            let text = path
                .to_str()
                .ok_or_else(|| "external artifact path is not UTF-8".to_owned())?;
            self.budget.items(1)?;
            artifacts
                .try_reserve(1)
                .map_err(|error| format!("external artifact allocation failed: {error}"))?;
            artifacts.push(self.budget.owned(text)?);
        }
        artifacts.sort_unstable();
        artifacts.dedup();
        if artifacts.is_empty() {
            return Err("external compiler crate has no artifact evidence".to_owned());
        }
        let compiler_crate_name = self.tcx.crate_name(crate_num);
        let crate_name = compiler_crate_name.as_str();
        let stable_crate_id = self
            .budget
            .formatted(format_args!("{:016x}", self.tcx.stable_crate_id(crate_num)))?;
        self.budget.items(1)?;
        self.external.insert(
            crate_num,
            ExternalCrate {
                crate_name: self.budget.owned(crate_name)?,
                stable_crate_id,
                artifacts,
            },
        );
        self.register_external(crate_num)
    }

    fn insert_sysroot(
        &mut self,
        def_id: DefId,
        namespace: Namespace,
        owner: Owner,
    ) -> Result<(), String> {
        let owner = self.validate_definition_owner(def_id, owner)?;
        self.register_sysroot(def_id.krate)?;
        let anonymous_support = match associated_path_kind(self.tcx, def_id)? {
            Some(AssociatedPathKind::AnonymousSupport(support)) => {
                self.validate_anonymous_associated_owner(support, &owner)?;
                Some(support)
            }
            Some(AssociatedPathKind::Named) | None => None,
        };
        // `PartialOrd`'s provided `lt`, `le`, `gt` and `ge`, which a crate's
        // impl that writes only `partial_cmp` gives its type, as a crate's
        // `rotation < 180.0` of iced's `Degrees` calls (T412): its
        // signature, which the impl's trait reference instantiates. So is
        // `Into::into`, which a crate's `impl From<Degrees> for f32` gives
        // `Degrees` through core's blanket `impl<T, U: From<T>> Into<U> for
        // T`, as a crate's `f32::from(degrees)` calls. So are `Iterator` and
        // its `next`, which a crate's `impl Iterator<Item = T>` gives its
        // value, as polars' `downcast_iter_mut` does: a `for` loop and the
        // iterator's adaptors pull from it. Any other standard definition
        // stays opaque.
        let shape = if self.comparison_provided(def_id)
            || self.conversion_member(def_id)
            || self.iteration(def_id)
        {
            self.local_shape(def_id)?
        } else {
            Shape::Sysroot {
                compiler_kind: self
                    .budget
                    .owned(def_kind_text(self.tcx.def_kind(def_id)))?,
                visible_path: self.sysroot_trait_path(def_id),
            }
        };
        let definition = Definition {
            inherent: Vec::new(),
            implementors: None,
            id: self.id(def_id, namespace)?,
            display_path: self.definition_path(def_id)?,
            owner,
            visibility: Visibility::Public,
            shape,
            span: self.span(self.tcx.def_span(def_id))?,
            origin: match anonymous_support {
                Some(_) => Origin::Synthesized {
                    mechanism: self.budget.owned("return-position-impl-trait-in-trait")?,
                },
                None => self.origin(self.tcx.def_span(def_id))?,
            },
        };
        self.emit_definition(def_id, namespace, &definition, None)
    }

    /// `def_id` is one of `PartialOrd`'s provided comparisons, `lt`, `le`,
    /// `gt` or `ge`, whose signature names nothing but the trait's own
    /// parameters and `bool`.
    fn comparison_provided(&self, def_id: DefId) -> bool {
        self.tcx.def_kind(def_id) == DefKind::AssocFn
            && self.tcx.lang_items().partial_ord_trait() == Some(self.tcx.parent(def_id))
            && matches!(
                self.tcx.item_name(def_id).as_str(),
                "lt" | "le" | "gt" | "ge"
            )
    }

    /// `def_id` is core's `Iterator` or its `next`, whose signature names
    /// nothing but the trait's `Self` and `Item`, or a standard trait whose
    /// supertrait `Iterator` is, as `DoubleEndedIterator` and
    /// `ExactSizeIterator` of iced's `Layout::iter` output are: what an
    /// `impl DoubleEndedIterator<Item = T>` gives is an iterator through it.
    fn iteration(&self, def_id: DefId) -> bool {
        let iterator = self.tcx.lang_items().iterator_trait();
        match self.tcx.def_kind(def_id) {
            DefKind::Trait => {
                iterator == Some(def_id)
                    || iterator.is_some_and(|iterator| {
                        crate::compat::explicit_super_clauses(self.tcx, def_id)
                            .skip_binder()
                            .iter()
                            .any(|(clause, _)| {
                                clause
                                    .as_trait_clause()
                                    .is_some_and(|bound| bound.def_id() == iterator)
                            })
                    })
            }
            DefKind::AssocFn => {
                iterator == Some(self.tcx.parent(def_id))
                    && self.tcx.item_name(def_id).as_str() == "next"
            }
            _ => false,
        }
    }

    /// `def_id` is `Into::into`, whose signature names nothing but the
    /// trait's own parameters.
    fn conversion_member(&self, def_id: DefId) -> bool {
        self.tcx.def_kind(def_id) == DefKind::AssocFn
            && self.tcx.get_diagnostic_item(rustc_span::sym::Into) == Some(self.tcx.parent(def_id))
            && self.tcx.item_name(def_id).as_str() == "into"
    }

    /// A `macro_rules!` macro's definition, read from its crate's source
    /// from its definition span to the close of its body: rawr expands it
    /// as rustc does. `None` for a procedural or `macro` 2.0 macro, or when
    /// the source is not on disk.
    fn macro_rules_shape(&mut self, def_id: DefId) -> Result<Option<Shape>, String> {
        let source_map = self.tcx.sess.source_map();
        let span = self.tcx.def_span(def_id);
        let file = source_map.lookup_source_file(span.lo());
        if !source_map.ensure_source_file_source_present(&file) {
            return Ok(None);
        }
        let text = match (file.src.as_deref(), file.external_src.read().get_source()) {
            (Some(text), _) => text.to_owned(),
            (None, Some(text)) => text.to_owned(),
            (None, None) => return Ok(None),
        };
        let start = file.original_relative_byte_pos(span.lo()).0 as usize;
        let Some(source) = text.get(start..).and_then(macro_rules_source) else {
            return Ok(None);
        };
        // The macros its rules call through `$crate`, which an expansion
        // names though the program never does, come with it.
        for path in crate_macro_calls(source) {
            self.edge(1)?;
            if let Some(called) = crate_macro(self.tcx, def_id.krate, &path) {
                self.ensure(called, Namespace::Macro)?;
            }
        }
        Ok(Some(Shape::MacroRules {
            source: self.budget.owned(source)?,
            krate: {
                let segment = self.crate_segment(def_id.krate);
                self.budget.owned(&segment)?
            },
        }))
    }

    fn compiler_definition_owner(&mut self, def_id: DefId) -> Result<Owner, String> {
        if !is_associated_definition_kind(self.tcx.def_kind(def_id)) {
            return Ok(Owner::Free);
        }
        let parent = self.tcx.associated_item(def_id).container_id(self.tcx);
        match self.tcx.def_kind(parent) {
            DefKind::Trait => Ok(Owner::Definition {
                id: self.id(parent, Namespace::Type)?,
            }),
            DefKind::Impl { .. } => Ok(Owner::Implementation {
                id: self.id(parent, Namespace::Type)?,
            }),
            _ => Err("associated definition has an unsupported compiler container".to_owned()),
        }
    }

    fn validate_definition_owner(&mut self, def_id: DefId, owner: Owner) -> Result<Owner, String> {
        let expected = self.compiler_definition_owner(def_id)?;
        if owner == expected {
            Ok(owner)
        } else {
            Err("definition owner does not match its exact compiler container".to_owned())
        }
    }

    /// The names of the public items of `def_id`'s inherent impls when it
    /// is a struct, enum or union, sorted and once each.
    fn inherent_names(&mut self, def_id: DefId) -> Result<Vec<String>, String> {
        if !matches!(
            self.tcx.def_kind(def_id),
            DefKind::Struct | DefKind::Enum | DefKind::Union
        ) {
            return Ok(Vec::new());
        }
        let mut names = Vec::new();
        for implementation in self.tcx.inherent_impls(def_id) {
            for item in self
                .tcx
                .associated_items(*implementation)
                .in_definition_order()
            {
                if self.tcx.visibility(item.def_id).is_public() {
                    self.budget.items(1)?;
                    names.push(item.name().to_string());
                }
            }
        }
        names.sort_unstable();
        names.dedup();
        Ok(names)
    }

    /// The types the crate trait `def_id`'s own crate implements it for
    /// ([`Implementors`]): `None` for any other definition, a sysroot
    /// trait, which Rawr's own std answers for, or one whose crate
    /// implements it for a probe type. Each type's crate is registered, so
    /// the importer names it as it names the type.
    fn implementors(&mut self, def_id: DefId) -> Result<Option<Implementors>, String> {
        if self.tcx.def_kind(def_id) != DefKind::Trait || self.is_sysroot_crate(def_id.krate)? {
            return Ok(None);
        }
        let own = self
            .tcx
            .all_impls(def_id)
            .filter(|implementation| implementation.krate == def_id.krate)
            .collect::<Vec<_>>();
        let mut types = Vec::new();
        let mut blanket = false;
        for implementation in own {
            self.edge(1)?;
            if self.tcx.impl_polarity(implementation) != ty::ImplPolarity::Positive {
                continue;
            }
            let mut self_type = self
                .tcx
                .type_of(implementation)
                .instantiate_identity()
                .skip_norm_wip();
            while let ty::Ref(_, referent, _) = crate::compat::kind(self_type) {
                self_type = *referent;
            }
            match self_type.kind() {
                ty::Adt(definition, _) => {
                    let nominal = definition.did();
                    if nominal.is_local() {
                        return Ok(None);
                    }
                    if self.is_sysroot_crate(nominal.krate)? {
                        self.register_sysroot(nominal.krate)?;
                    } else {
                        self.register_external(nominal.krate)?;
                    }
                    self.budget.items(1)?;
                    types.push(self.id(nominal, Namespace::Type)?);
                }
                // No nominal type is one of these.
                ty::Bool
                | ty::Char
                | ty::Int(_)
                | ty::Uint(_)
                | ty::Float(_)
                | ty::Str
                | ty::Array(..)
                | ty::Slice(_)
                | ty::RawPtr(..)
                | ty::FnDef(..)
                | ty::FnPtr(..)
                | ty::Dynamic(..)
                | ty::Closure(..)
                | ty::Tuple(_)
                | ty::Never
                | ty::Foreign(_) => {}
                // A parameter or a projection may be any type, and so may
                // whatever else rustc has.
                _ => blanket = true,
            }
        }
        types.sort_unstable();
        types.dedup();
        Ok(Some(Implementors { types, blanket }))
    }

    fn local_shape(&mut self, def_id: DefId) -> Result<Shape, String> {
        let kind = self.tcx.def_kind(def_id);
        let namespace = definition_namespace(kind);
        self.breadcrumb(
            "begin",
            "definition-shape",
            "local-shape",
            def_id,
            namespace,
            "definition+namespace",
        )?;
        let shape = match kind {
            DefKind::Mod => Shape::Module,
            DefKind::Struct => {
                let fields = self.fields(def_id, self.tcx.adt_def(def_id).non_enum_variant())?;
                let layout = match layout::of(self.tcx, def_id) {
                    Some(pointers) => {
                        self.budget.items(pointers.offsets.len())?;
                        Explicit::Present {
                            value: Layout {
                                size: pointers.size,
                                pointers: pointers.offsets,
                                varied: pointers.varied,
                            },
                        }
                    }
                    None => Explicit::Absent,
                };
                Shape::Struct {
                    field_form: fields.form,
                    fields: fields.fields,
                    fields_complete: fields.complete,
                    non_exhaustive: fields.non_exhaustive,
                    generics: self.generics(def_id)?,
                    layout,
                    unsized_tail: layout::unsized_tail(self.tcx, def_id),
                }
            }
            DefKind::Union => {
                let fields = self.fields(def_id, self.tcx.adt_def(def_id).non_enum_variant())?;
                Shape::Union {
                    field_form: fields.form,
                    fields: fields.fields,
                    fields_complete: fields.complete,
                    non_exhaustive: fields.non_exhaustive,
                    generics: self.generics(def_id)?,
                }
            }
            DefKind::Enum => {
                let mut variants = Vec::new();
                self.edge(self.tcx.adt_def(def_id).variants().len())?;
                for variant in self.tcx.adt_def(def_id).variants() {
                    let name = variant.name.as_str();
                    self.budget.items(1)?;
                    variants
                        .try_reserve(1)
                        .map_err(|error| format!("variant allocation failed: {error}"))?;
                    let fields = self.fields(def_id, variant)?;
                    variants.push(Variant {
                        name: self.budget.owned(name)?,
                        field_form: fields.form,
                        fields: fields.fields,
                        fields_complete: fields.complete,
                        non_exhaustive: fields.non_exhaustive,
                        discriminant: match variant.discr {
                            ty::VariantDiscr::Explicit(discriminant) => Explicit::Present {
                                value: self.constant(discriminant)?,
                            },
                            ty::VariantDiscr::Relative(_) => Explicit::Absent,
                        },
                        span: self.span(self.tcx.def_span(variant.def_id))?,
                    });
                }
                Shape::Enum {
                    variants,
                    non_exhaustive: self.tcx.adt_def(def_id).is_variant_list_non_exhaustive(),
                    generics: self.generics(def_id)?,
                }
            }
            DefKind::Fn | DefKind::AssocFn => Shape::Function {
                signature: self.signature(def_id)?,
                generics: self.generics(def_id)?,
            },
            #[cfg(not(rawr_rustc_no_type_const))]
            DefKind::Const {
                is_type_const: true,
            }
            | DefKind::AssocConst {
                is_type_const: true,
            } => self.type_constant_shape(def_id)?,
            crate::compat::value_const!(Const) => Shape::Const {
                ty: self.type_of(
                    self.tcx
                        .type_of(def_id)
                        .instantiate_identity()
                        .skip_norm_wip(),
                    def_id,
                    0,
                )?,
                value: Explicit::Present {
                    value: self.constant(def_id)?,
                },
            },
            crate::compat::value_const!(AssocConst) => Shape::Const {
                ty: self.type_of(
                    self.tcx
                        .type_of(def_id)
                        .instantiate_identity()
                        .skip_norm_wip(),
                    def_id,
                    0,
                )?,
                value: if self.tcx.defaultness(def_id).has_value() {
                    Explicit::Present {
                        value: self.constant(def_id)?,
                    }
                } else {
                    Explicit::Absent
                },
            },
            DefKind::Static { mutability, .. } => Shape::Static {
                ty: self.type_of(
                    self.tcx
                        .type_of(def_id)
                        .instantiate_identity()
                        .skip_norm_wip(),
                    def_id,
                    0,
                )?,
                mutable: mutability.is_mut(),
                thread_local: self.tcx.is_thread_local_static(def_id),
            },
            // An alias that names an associated type is the type it gives
            // at its defaults, with the alias's own defaulted parameters,
            // which the type names none of: Rust code writes it with none
            // of them or with them all, as a crate may write
            // `canvas::Geometry<Renderer>`, and rustc normalizes it to that
            // type.
            DefKind::TyAlias if let Some(instance) = projected_alias_instance(self.tcx, def_id) => {
                Shape::TypeAlias {
                    ty: self.type_of(instance, def_id, 0)?,
                    generics: self.generics(def_id)?,
                }
            }
            DefKind::TyAlias => Shape::TypeAlias {
                ty: self.type_of(
                    self.tcx
                        .type_of(def_id)
                        .instantiate_identity()
                        .skip_norm_wip(),
                    def_id,
                    0,
                )?,
                generics: self.generics(def_id)?,
            },
            DefKind::Trait => self.trait_shape(def_id)?,
            DefKind::AssocTy => self.associated_type_shape(def_id)?,
            DefKind::Macro(..) if let Some(shape) = self.macro_rules_shape(def_id)? => shape,
            kind => Shape::Unknown {
                compiler_kind: self.budget.owned(def_kind_text(kind))?,
            },
        };
        self.breadcrumb(
            "complete",
            "definition-shape",
            "local-shape",
            def_id,
            namespace,
            "definition+namespace",
        )?;
        Ok(shape)
    }

    #[cfg(not(rawr_rustc_no_type_const))]
    fn type_constant_shape(&mut self, def_id: DefId) -> Result<Shape, String> {
        if !self.tcx.is_type_const(def_id) {
            return Err("type-constant kind disagrees with compiler metadata".to_owned());
        }
        let has_value = match self.tcx.def_kind(def_id) {
            DefKind::Const {
                is_type_const: true,
            } => true,
            DefKind::AssocConst {
                is_type_const: true,
            } => {
                let item = self.tcx.associated_item(def_id);
                let has_value = self.tcx.defaultness(def_id).has_value();
                if !has_value && !matches!(item.container, ty::AssocContainer::Trait) {
                    return Err("implementation-owned type constant has no compiler RHS".to_owned());
                }
                has_value
            }
            _ => return Err("type-constant shape has a non-type-constant DefKind".to_owned()),
        };
        let ty = self
            .tcx
            .type_of(def_id)
            .instantiate_identity()
            .skip_norm_wip();
        let rhs = if has_value {
            Explicit::Present {
                value: self.ty_constant(
                    crate::compat::const_of_item(self.tcx, def_id)?
                        .instantiate_identity()
                        .skip_norm_wip(),
                    def_id,
                )?,
            }
        } else {
            Explicit::Absent
        };
        Ok(Shape::TypeConst {
            ty: self.type_of(ty, def_id, 0)?,
            rhs,
        })
    }

    fn trait_shape(&mut self, def_id: DefId) -> Result<Shape, String> {
        let trait_definition = self.tcx.trait_def(def_id);
        let owner = self.id(def_id, Namespace::Type)?;
        let tcx = self.tcx;
        let associated_count = tcx.associated_items(def_id).in_definition_order().count();
        self.edge(associated_count)?;
        let mut associated = Vec::new();
        let mut provided = Vec::new();
        for item in tcx.associated_items(def_id).in_definition_order() {
            let associated_id = item.def_id;
            let associated_namespace = namespace(item.namespace());
            self.charge_id(&owner)?;
            self.insert_definition(
                associated_id,
                associated_namespace,
                Owner::Definition { id: owner.clone() },
            )?;
            self.budget.items(1)?;
            associated
                .try_reserve(1)
                .map_err(|error| format!("trait associated allocation failed: {error}"))?;
            associated.push(self.id(associated_id, associated_namespace)?);
            if item.is_fn() && tcx.defaultness(associated_id).has_value() {
                provided
                    .try_reserve(1)
                    .map_err(|error| format!("trait provided allocation failed: {error}"))?;
                provided.push(self.id(associated_id, associated_namespace)?);
            }
        }
        let predicates = crate::compat::explicit_super_clauses(tcx, def_id).skip_binder();
        self.edge(predicates.len())?;
        let supertraits =
            self.predicates_from_clauses(def_id, predicates.iter().map(|(clause, _)| *clause))?;
        Ok(Shape::Trait {
            unsafe_trait: matches!(trait_definition.safety, hir::Safety::Unsafe),
            auto_trait: self.tcx.trait_is_auto(def_id),
            supertraits,
            associated,
            provided,
            generics: self.generics(def_id)?,
            visible_path: if self.is_sysroot_crate(def_id.krate)? {
                self.sysroot_trait_path(def_id)
            } else {
                Vec::new()
            },
            elaborated: self.elaborated_supertraits(def_id)?,
        })
    }

    /// Each trait rustc elaborates as a supertrait of the trait `def_id`,
    /// transitively, by its path: a sysroot trait's through public
    /// modules, any other's by its crate and definition path
    /// (`crate_path`). rustc prints a path as the extracting crate sees
    /// it, so iced_widget's `combo_box::Catalog` elaborated
    /// `text_input::Catalog` there and `iced_widget::text_input::Catalog`
    /// in iced, and one definition was extracted with two shapes (#2698).
    fn elaborated_supertraits(&mut self, def_id: DefId) -> Result<Vec<String>, String> {
        let mut paths = Vec::new();
        let mut seen = vec![def_id];
        let mut pending = vec![def_id];
        while let Some(each) = pending.pop() {
            for (clause, _) in crate::compat::explicit_super_clauses(self.tcx, each)
                .skip_binder()
                .iter()
            {
                if let Some(bound) = clause.as_trait_clause()
                    && !seen.contains(&bound.def_id())
                {
                    seen.push(bound.def_id());
                    pending.push(bound.def_id());
                }
            }
        }
        for &supertrait in &seen[1..] {
            let visible = if self.is_sysroot_crate(supertrait.krate)? {
                self.sysroot_trait_path(supertrait)
            } else {
                Vec::new()
            };
            self.budget.items(1)?;
            paths.push(if visible.is_empty() {
                let path = self.tcx.def_path(supertrait);
                let names = path
                    .data
                    .iter()
                    .filter_map(|component| component.data.get_opt_name())
                    .collect::<Vec<_>>();
                crate_path(
                    self.tcx.crate_name(supertrait.krate).as_str(),
                    names.iter().map(|name| name.as_str()),
                )
            } else {
                visible.join("::")
            });
        }
        paths.sort_unstable();
        paths.dedup();
        Ok(paths)
    }

    /// A sysroot trait's shortest path through its own crate's public
    /// modules: `core::ops::Add` of `core::ops::arith::Add`. Empty for
    /// anything else. rustc's own printing names a trait through the
    /// shortest re-export the session sees (`futures::Future` in a crate
    /// that depends on futures), so it differs per crate and one
    /// definition was extracted with two shapes; the crate's own modules
    /// are the same in every session. A trait no public path reaches
    /// keeps rustc's.
    fn sysroot_trait_path(&mut self, def_id: DefId) -> Vec<String> {
        if self.tcx.def_kind(def_id) != DefKind::Trait {
            return Vec::new();
        }
        let tcx = self.tcx;
        let paths = self
            .sysroot_paths
            .entry(def_id.krate)
            .or_insert_with(|| public_traits(tcx, def_id.krate));
        if let Some(path) = paths.get(&def_id) {
            return path.clone();
        }
        rustc_middle::ty::print::with_no_trimmed_paths!(self.tcx.def_path_str(def_id))
            .split("::")
            .map(str::to_owned)
            .collect()
    }

    fn associated_type_shape(&mut self, def_id: DefId) -> Result<Shape, String> {
        let bounds_owner = self
            .tcx
            .associated_item(def_id)
            .trait_item_def_id()
            .unwrap_or(def_id);
        let default = match self.tcx.defaultness(def_id) {
            hir::Defaultness::Default { has_value: true } | hir::Defaultness::Final => {
                Explicit::Present {
                    value: self.type_of(
                        self.tcx
                            .type_of(def_id)
                            .instantiate_identity()
                            .skip_norm_wip(),
                        def_id,
                        0,
                    )?,
                }
            }
            hir::Defaultness::Default { has_value: false } => Explicit::Absent,
        };
        Ok(Shape::AssociatedType {
            bounds: self.item_bounds(bounds_owner, bounds_owner)?,
            default,
            generics: self.generics(def_id)?,
        })
    }

    fn fields(&mut self, owner: DefId, variant: &ty::VariantDef) -> Result<Fields, String> {
        self.edge(variant.fields.len())?;
        // Every field, private ones with their restricted visibility and
        // their type, so the shape record holds the struct whole (D1144.1,
        // D1193.2); `complete` still says whether all of them are public.
        let complete = variant.fields.iter().all(|field| field.vis.is_public());
        let mut fields = Vec::new();
        for (index, field) in variant.fields.iter().enumerate() {
            let name = field.name.as_str();
            self.budget.items(1)?;
            fields
                .try_reserve(1)
                .map_err(|error| format!("field allocation failed: {error}"))?;
            fields.push(Field {
                name: self.budget.owned(name)?,
                index: u32::try_from(index)
                    .map_err(|_| "compiler field index exceeds u32".to_owned())?,
                visibility: self.visibility(field.vis)?,
                ty: self.type_of(
                    self.tcx
                        .type_of(field.did)
                        .instantiate_identity()
                        .skip_norm_wip(),
                    owner,
                    0,
                )?,
                span: self.span(self.tcx.def_span(field.did))?,
            });
        }
        Ok(Fields {
            form: match variant.ctor_kind() {
                None => FieldForm::Record,
                Some(CtorKind::Fn) => FieldForm::Tuple,
                Some(CtorKind::Const) => FieldForm::Unit,
            },
            fields,
            complete,
            non_exhaustive: variant.is_field_list_non_exhaustive(),
        })
    }

    fn signature(&mut self, def_id: DefId) -> Result<Signature, String> {
        let signature = self
            .tcx
            .fn_sig(def_id)
            .instantiate_identity()
            .skip_norm_wip();
        let method = self.tcx.def_kind(def_id) == DefKind::AssocFn
            && self.tcx.associated_item(def_id).is_method();
        self.poly_signature(signature, def_id, method)
    }

    fn poly_signature(
        &mut self,
        poly: ty::PolyFnSig<'tcx>,
        owner: DefId,
        method: bool,
    ) -> Result<Signature, String> {
        let binders = self.binders(owner, poly.bound_vars())?;
        let signature = poly.skip_binder();
        self.edge(signature.inputs().len().saturating_add(1))?;
        let mut inputs = Vec::new();
        for ty in signature.inputs() {
            self.budget.items(1)?;
            inputs
                .try_reserve(1)
                .map_err(|error| format!("signature input allocation failed: {error}"))?;
            inputs.push(self.type_of(*ty, owner, 0)?);
        }
        let receiver = if method {
            if inputs.is_empty() {
                return Err("method signature has no receiver input".to_owned());
            }
            let first = inputs.remove(0);
            match first {
                Type::Reference {
                    lifetime,
                    mutability,
                    ty,
                } => Receiver::Reference {
                    lifetime,
                    mutability,
                    ty: *ty,
                },
                // A trait's `self` is `Self`, as in Freya's default
                // `fn expanded(self) -> Self`.
                ty @ (Type::Definition { .. } | Type::SelfTy { .. }) => Receiver::Value { ty },
                ty => Receiver::Explicit { ty },
            }
        } else {
            Receiver::None
        };
        let guard = if method && matches!(receiver, Receiver::Reference { .. }) {
            self.guard(poly, owner)?
        } else {
            None
        };
        Ok(Signature {
            safety: if signature.safety().is_safe() {
                Safety::Safe
            } else {
                Safety::Unsafe
            },
            const_function: matches!(self.tcx.constness(owner), hir::Constness::Const { .. }),
            async_function: self.tcx.asyncness(owner).is_async(),
            abi: self.budget.formatted(format_args!("{}", signature.abi()))?,
            variadic: signature.c_variadic(),
            binders,
            receiver,
            inputs,
            output: self.type_of(signature.output(), owner, 0)?,
            guard,
        })
    }

    /// A borrowing method's output that is a guard: a nominal type holding
    /// a lifetime, not a reference, that implements `Deref`. rustc
    /// normalizes the output and its `Deref::Target` in the method's own
    /// environment, so `ReadRef<'_, T>`, Freya's projection through
    /// generational-box's `AnyStorage`, gives `T`. A target that still
    /// holds a lifetime or an alias is none.
    fn guard(&mut self, poly: ty::PolyFnSig<'tcx>, owner: DefId) -> Result<Option<Guard>, String> {
        let tcx = self.tcx;
        let output = poly.skip_binder().output();
        let holds_lifetime = output
            .walk()
            .any(|argument| matches!(argument.kind(), ty::GenericArgKind::Lifetime(_)));
        if matches!(output.kind(), ty::Ref(..)) || !holds_lifetime {
            return Ok(None);
        }
        let lang = tcx.lang_items();
        let (Some(deref), Some(deref_mut), Some(target)) = (
            lang.deref_trait(),
            lang.deref_mut_trait(),
            lang.deref_target(),
        ) else {
            return Ok(None);
        };
        let typing_env = ty::TypingEnv::non_body_analysis(tcx, owner);
        let output = tcx.instantiate_bound_regions_with_erased(poly.output());
        let Ok(output) =
            tcx.try_normalize_erasing_regions(typing_env, ty::Unnormalized::new(output))
        else {
            return Ok(None);
        };
        if !matches!(output.kind(), ty::Adt(..)) {
            return Ok(None);
        }
        let infcx = tcx.infer_ctxt().build(ty::TypingMode::non_body_analysis());
        if !infcx
            .type_implements_trait(deref, [output], typing_env.param_env)
            .must_apply_modulo_regions()
        {
            return Ok(None);
        }
        let mutable = infcx
            .type_implements_trait(deref_mut, [output], typing_env.param_env)
            .must_apply_modulo_regions();
        let projection = Ty::new_projection(tcx, ty::IsRigid::No, target, [output]);
        let Ok(target) =
            tcx.try_normalize_erasing_regions(typing_env, ty::Unnormalized::new(projection))
        else {
            return Ok(None);
        };
        if target.has_aliases()
            || target
                .walk()
                .any(|argument| matches!(argument.kind(), ty::GenericArgKind::Lifetime(_)))
        {
            return Ok(None);
        }
        self.budget.items(1)?;
        Ok(Some(Guard {
            target: self.type_of(target, owner, 0)?,
            mutable,
        }))
    }

    /// What the projection `ty` normalizes to, when it names no parameter,
    /// bound variable or lifetime, and the result names no associated or
    /// opaque type and no lifetime.
    fn normalized_projection(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let has_lifetime = |ty: Ty<'tcx>| {
            ty.walk()
                .any(|argument| matches!(argument.kind(), ty::GenericArgKind::Lifetime(_)))
        };
        if ty.has_param() || ty.has_bound_vars() || has_lifetime(ty) {
            return None;
        }
        let normalized = self
            .tcx
            .try_normalize_erasing_regions(
                ty::TypingEnv::fully_monomorphized(),
                ty::Unnormalized::new(ty),
            )
            .ok()?;
        (!normalized.has_aliases() && !has_lifetime(normalized)).then_some(normalized)
    }

    /// What the projection `ty` normalizes to in the environment of
    /// `owner`, a function or an implementation, when `ty` names no bound
    /// variable or lifetime and the result names no associated or opaque
    /// type and no lifetime. A projection that only a where-clause bounds,
    /// as `<I as Iterator>::Item` of a parameter `I`, stays one.
    fn normalized_in(&self, ty: Ty<'tcx>, owner: DefId) -> Option<Ty<'tcx>> {
        let has_lifetime = |ty: Ty<'tcx>| {
            ty.walk()
                .any(|argument| matches!(argument.kind(), ty::GenericArgKind::Lifetime(_)))
        };
        if !ty.has_param()
            || ty.has_bound_vars()
            || has_lifetime(ty)
            || !matches!(
                self.tcx.def_kind(owner),
                DefKind::Fn | DefKind::AssocFn | DefKind::Impl { .. }
            )
        {
            return None;
        }
        let normalized = self
            .tcx
            .try_normalize_erasing_regions(
                ty::TypingEnv::non_body_analysis(self.tcx, owner),
                ty::Unnormalized::new(ty),
            )
            .ok()?;
        (!normalized.has_aliases() && !has_lifetime(normalized)).then_some(normalized)
    }

    /// What the projection `ty` on a trait reference that names no
    /// parameter and no lifetime normalizes to with its own lifetimes
    /// kept, as rustc confirms the one impl that applies: iced's `fn
    /// style(&self, class: &Self::Class<'_>)` in `impl Catalog for Theme`
    /// takes `&StyleFn<'_, Theme>`, the impl's `type Class<'a> =
    /// StyleFn<'a, Self>` at the signature's late-bound lifetime, and its
    /// `fn default<'a>() -> Self::Class<'a>` gives `StyleFn<'a, Theme>` at
    /// the function's own early-bound one. The projection's own arguments
    /// may be lifetimes of the signature, never a type or const. A value
    /// the impl doesn't give itself (the trait's default, a specialized
    /// one) and a value that would name an impl's erased lifetime are
    /// none.
    fn normalized_through_impl(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let tcx = self.tcx;
        let ty::Alias(_, alias) = ty.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id } = alias.kind else {
            return None;
        };
        let trait_id = tcx.parent(def_id);
        let own = tcx.generics_of(trait_id).count();
        let trait_ref = ty::TraitRef::new(tcx, trait_id, alias.args.iter().take(own));
        let named_lifetime = trait_ref
            .args
            .iter()
            .any(|argument| matches!(argument.kind(), ty::GenericArgKind::Lifetime(_)));
        let own_typed = alias.args.iter().skip(own).any(|argument| {
            !matches!(argument.kind(), ty::GenericArgKind::Lifetime(_)) && argument.has_param()
        });
        if trait_ref.has_param()
            || own_typed
            || named_lifetime
            || trait_ref.has_escaping_bound_vars()
        {
            return None;
        }
        let selected = tcx.codegen_select_candidate(
            ty::TypingEnv::fully_monomorphized()
                .as_query_input(tcx.erase_and_anonymize_regions(trait_ref)),
        );
        let Ok(rustc_middle::traits::ImplSource::UserDefined(selected)) = selected else {
            return None;
        };
        let value = tcx
            .impl_item_implementor_ids(selected.impl_def_id)
            .get(&def_id)?;
        let arguments = alias.args.rebase_onto(tcx, trait_id, selected.args);
        let normalized = tcx
            .type_of(*value)
            .instantiate(tcx, arguments)
            .skip_norm_wip();
        (!normalized.has_erased_regions()).then_some(normalized)
    }

    fn type_of(&mut self, ty: Ty<'tcx>, owner: DefId, depth: usize) -> Result<Type, String> {
        check_type_depth(depth)?;
        Ok(match crate::compat::kind(ty) {
            ty::Bool => self.primitive("bool")?,
            ty::Char => self.primitive("char")?,
            ty::Int(kind) => self.primitive(kind.name_str())?,
            ty::Uint(kind) => self.primitive(kind.name_str())?,
            ty::Float(kind) => self.primitive(kind.name_str())?,
            ty::Str => self.primitive("str")?,
            #[cfg_attr(
                not(rawr_rustc_generic_args_value),
                allow(
                    clippy::explicit_auto_deref,
                    reason = "a newer compiler's arguments are a value"
                )
            )]
            ty::Adt(definition, arguments) => {
                let def_id = definition.did();
                self.ensure(def_id, Namespace::Type)?;
                Type::Definition {
                    id: self.id(def_id, Namespace::Type)?,
                    arguments: self.arguments(*arguments, owner, depth.saturating_add(1))?,
                }
            }
            ty::Param(parameter) => {
                let resolved =
                    self.parameter_owner(owner, parameter.index, ParameterClass::Type)?;
                if resolved.self_type {
                    Type::SelfTy {
                        owner: resolved.owner,
                    }
                } else {
                    Type::Parameter {
                        owner: resolved.owner,
                        index: parameter.index,
                    }
                }
            }
            ty::Tuple(elements) => Type::Tuple {
                elements: {
                    self.edge(elements.len())?;
                    let mut extracted = Vec::new();
                    for element in elements.iter() {
                        self.budget.items(1)?;
                        extracted
                            .try_reserve(1)
                            .map_err(|error| format!("tuple allocation failed: {error}"))?;
                        extracted.push(self.type_of(element, owner, depth.saturating_add(1))?);
                    }
                    extracted
                },
            },
            ty::Slice(element) => {
                self.budget.items(1)?;
                Type::Slice {
                    element: Box::new(self.type_of(*element, owner, depth.saturating_add(1))?),
                }
            }
            ty::Array(element, length) => {
                self.budget.items(1)?;
                Type::Array {
                    element: Box::new(self.type_of(*element, owner, depth.saturating_add(1))?),
                    length: self.ty_constant(*length, owner)?,
                }
            }
            ty::Ref(region, inner, mutability) => {
                self.budget.items(1)?;
                Type::Reference {
                    lifetime: self.lifetime(*region, owner)?,
                    mutability: mutability_of(*mutability),
                    ty: Box::new(self.type_of(*inner, owner, depth.saturating_add(1))?),
                }
            }
            ty::RawPtr(inner, mutability) => {
                self.budget.items(1)?;
                Type::RawPointer {
                    mutability: mutability_of(*mutability),
                    ty: Box::new(self.type_of(*inner, owner, depth.saturating_add(1))?),
                }
            }
            ty::FnPtr(signature, header) => {
                self.budget.items(1)?;
                // A function pointer implements `Fn`, and the classifier
                // reads one as its `Fn(..) -> R` bound, whatever else the
                // crate names.
                let lang = self.tcx.lang_items();
                if let (Some(callable), Some(once), Some(output)) =
                    (lang.fn_trait(), lang.fn_once_trait(), lang.fn_once_output())
                {
                    self.ensure(callable, Namespace::Type)?;
                    self.ensure(once, Namespace::Type)?;
                    self.ensure(output, Namespace::Type)?;
                }
                Type::FunctionPointer {
                    signature: Box::new(self.poly_signature(
                        signature.with(*header),
                        owner,
                        false,
                    )?),
                }
            }
            ty::Dynamic(predicates, region) => {
                let mut bounds = Vec::new();
                self.edge(predicates.len())?;
                for predicate in predicates.iter() {
                    let binders = self.binders(owner, predicate.bound_vars())?;
                    match predicate.skip_binder() {
                        ty::ExistentialPredicate::Trait(reference) => {
                            self.ensure(reference.def_id, Namespace::Type)?;
                            self.request_object_implementations(reference.def_id)?;
                            self.budget.items(1)?;
                            bounds.try_reserve(1).map_err(|error| {
                                format!("trait object bound allocation failed: {error}")
                            })?;
                            bounds.push(ObjectBound::Trait {
                                bound: Bound::Trait {
                                    trait_id: self.id(reference.def_id, Namespace::Type)?,
                                    arguments: self.arguments(reference.args, owner, depth)?,
                                    polarity: Polarity::Positive,
                                    binders,
                                },
                            });
                        }
                        ty::ExistentialPredicate::AutoTrait(def_id) => {
                            self.ensure(def_id, Namespace::Type)?;
                            self.budget.items(1)?;
                            bounds.try_reserve(1).map_err(|error| {
                                format!("trait object bound allocation failed: {error}")
                            })?;
                            bounds.push(ObjectBound::Trait {
                                bound: Bound::Trait {
                                    trait_id: self.id(def_id, Namespace::Type)?,
                                    arguments: Vec::new(),
                                    polarity: Polarity::Positive,
                                    binders,
                                },
                            });
                        }
                        ty::ExistentialPredicate::Projection(projection) => {
                            let associated: DefId = projection.def_id;
                            self.ensure(self.tcx.parent(associated), Namespace::Type)?;
                            self.ensure(associated, Namespace::Type)?;
                            let Some(value) = projection.term.as_type() else {
                                return Ok(Type::Unknown {
                                    compiler_kind: self
                                        .budget
                                        .owned("trait-object-const-associated-binding")?,
                                });
                            };
                            self.budget.items(1)?;
                            bounds.try_reserve(1).map_err(|error| {
                                format!("trait object bound allocation failed: {error}")
                            })?;
                            bounds.push(ObjectBound::ProjectionEquality {
                                associated: self.id(associated, Namespace::Type)?,
                                arguments: self.arguments(projection.args, owner, depth)?,
                                ty: self.type_of(value, owner, depth.saturating_add(1))?,
                            });
                        }
                    }
                }
                Type::TraitObject {
                    bounds,
                    lifetime: self.lifetime(*region, owner)?,
                }
            }
            ty::Alias(_, alias) => match alias.kind {
                // A projection on types that name no parameter, as a
                // function's `-> canvas::Geometry` is `<iced::Renderer as
                // geometry::Renderer>::Geometry`, is the type rustc
                // normalizes it to.
                ty::AliasTyKind::Projection { .. }
                    if let Some(normalized) = self.normalized_projection(ty) =>
                {
                    return self.type_of(normalized, owner, depth.saturating_add(1));
                }
                // A projection an implementation's own items name, as
                // palette's `fn shift_hue(self, amount: Self::Scalar)` in
                // `impl<S, T> ShiftHue for Hsl<S, T>` names `<Hsl<S, T> as
                // ShiftHue>::Scalar`, is the type rustc normalizes it to in
                // the owner's environment: here the impl's `T`.
                ty::AliasTyKind::Projection { .. }
                    if let Some(normalized) = self.normalized_in(ty, owner) =>
                {
                    return self.type_of(normalized, owner, depth.saturating_add(1));
                }
                // A projection whose own arguments hold a lifetime, as
                // `<Theme as Catalog>::Class<'a>` at a signature's
                // late-bound `'a`, is the impl's value at that lifetime.
                ty::AliasTyKind::Projection { .. }
                    if let Some(normalized) = self.normalized_through_impl(ty) =>
                {
                    return self.type_of(normalized, owner, depth.saturating_add(1));
                }
                // The `impl Trait` a trait's method gives from the trait's
                // own default body, as iced's `Widget::explain`: the type
                // rustc gives the method's synthetic associated type, the
                // trait's opaque type at the projection's arguments.
                ty::AliasTyKind::Projection { def_id }
                    if matches!(
                        self.tcx.opt_rpitit_info(def_id),
                        Some(ty::ImplTraitInTraitData::Trait { .. })
                    ) && self.tcx.defaultness(def_id).has_value() =>
                {
                    let opaque = self
                        .tcx
                        .type_of(def_id)
                        .instantiate(self.tcx, alias.args)
                        .skip_norm_wip();
                    return self.type_of(opaque, owner, depth.saturating_add(1));
                }
                ty::AliasTyKind::Projection { def_id } => {
                    let associated: DefId = def_id;
                    self.request_trait_obligation(
                        owner,
                        self.tcx.parent(associated),
                        alias.args,
                        crate::compat::ClausePolarity::Positive,
                        Some(associated),
                    )?;
                    self.ensure(self.tcx.parent(associated), Namespace::Type)?;
                    self.ensure(associated, Namespace::Type)?;
                    Type::Projection {
                        trait_id: self.id(self.tcx.parent(associated), Namespace::Type)?,
                        associated: self.id(associated, Namespace::Type)?,
                        arguments: self.arguments(alias.args, owner, depth)?,
                    }
                }
                ty::AliasTyKind::Opaque { def_id } => {
                    let opaque: DefId = def_id;
                    Type::ImplTrait {
                        id: self.id(opaque, Namespace::Type)?,
                        // `explicit_item_bounds(opaque)` is expressed over
                        // `GenericArgs::identity_for_item(opaque)`: formal
                        // parameters use the opaque's own generics and exact
                        // parent chain. The alias arguments below remain
                        // actual substitutions in the defining-use context.
                        bounds: self.item_bounds(opaque, opaque)?,
                        captures: self.arguments(alias.args, owner, depth.saturating_add(1))?,
                    }
                }
                ty::AliasTyKind::Free { def_id } => {
                    let alias_id: DefId = def_id;
                    self.ensure(alias_id, Namespace::Type)?;
                    Type::Definition {
                        id: self.id(alias_id, Namespace::Type)?,
                        arguments: self.arguments(alias.args, owner, depth)?,
                    }
                }
                ty::AliasTyKind::Inherent { def_id } => {
                    let alias_id: DefId = def_id;
                    self.ensure(alias_id, Namespace::Type)?;
                    Type::Definition {
                        id: self.id(alias_id, Namespace::Type)?,
                        arguments: self.arguments(alias.args, owner, depth)?,
                    }
                }
            },
            ty::Never => Type::Never,
            kind => Type::Unknown {
                compiler_kind: self.budget.owned(ty_kind_text(kind))?,
            },
        })
    }

    fn arguments(
        &mut self,
        arguments: crate::compat::GenericArgsRef<'tcx>,
        owner: DefId,
        depth: usize,
    ) -> Result<Vec<Argument>, String> {
        self.arguments_iter(arguments.iter(), owner, depth)
    }

    fn arguments_iter(
        &mut self,
        arguments: impl Iterator<Item = ty::GenericArg<'tcx>>,
        owner: DefId,
        depth: usize,
    ) -> Result<Vec<Argument>, String> {
        self.arguments_iter_with_opaque(arguments, owner, depth, None)
    }

    fn arguments_with_opaque(
        &mut self,
        arguments: crate::compat::GenericArgsRef<'tcx>,
        owner: DefId,
        depth: usize,
        opaque: Option<DefId>,
    ) -> Result<Vec<Argument>, String> {
        self.arguments_iter_with_opaque(arguments.iter(), owner, depth, opaque)
    }

    fn arguments_iter_with_opaque(
        &mut self,
        arguments: impl Iterator<Item = ty::GenericArg<'tcx>>,
        owner: DefId,
        depth: usize,
        opaque: Option<DefId>,
    ) -> Result<Vec<Argument>, String> {
        let mut extracted = Vec::new();
        for argument in arguments {
            self.edge(1)?;
            self.budget.items(1)?;
            extracted
                .try_reserve(1)
                .map_err(|error| format!("generic argument allocation failed: {error}"))?;
            extracted.push(match argument.kind() {
                ty::GenericArgKind::Lifetime(region) => Argument::Lifetime {
                    lifetime: self.lifetime(region, owner)?,
                },
                ty::GenericArgKind::Type(ty) => Argument::Type {
                    ty: match opaque_argument_action(opaque, opaque_identity(ty)) {
                        OpaqueArgumentAction::SelfReference(opaque) => Type::SelfTy {
                            owner: self.id(opaque, Namespace::Type)?,
                        },
                        OpaqueArgumentAction::ConvertNormally => self.type_of(ty, owner, depth)?,
                    },
                },
                ty::GenericArgKind::Const(value) => Argument::Const {
                    value: self.ty_constant(value, owner)?,
                },
            });
        }
        Ok(extracted)
    }

    fn constant(&mut self, def_id: DefId) -> Result<Constant, String> {
        let ty = self
            .tcx
            .type_of(def_id)
            .instantiate_identity()
            .skip_norm_wip();
        let typing = crate::compat::post_analysis(self.tcx, def_id);
        let evaluated = self.tcx.const_eval_poly(def_id).ok();
        Ok(
            match evaluated.and_then(|value| value.try_to_bits_for_ty(self.tcx, typing, ty)) {
                Some(value) => {
                    let ty = primitive_name(ty).unwrap_or("scalar");
                    Constant::Literal {
                        ty: self.budget.owned(ty)?,
                        value: self.budget.formatted(format_args!("0x{value:x}"))?,
                    }
                }
                // A constant rustc evaluates to no scalar, as iced's
                // `Font::MONOSPACE: Font` or `Theme::ALL: &[Theme]`, is
                // the constant's own value: Rawr reads it by its path
                // where the bridge runs.
                None if evaluated.is_some() => Constant::Unevaluated {
                    definition: self.id(def_id, Namespace::Value)?,
                    arguments: Vec::new(),
                },
                None => Constant::Unknown {
                    compiler_kind: self.budget.owned("non-scalar-constant")?,
                },
            },
        )
    }

    fn ty_constant(&mut self, value: ty::Const<'tcx>, owner: DefId) -> Result<Constant, String> {
        Ok(match value.kind() {
            // rustc writes an integer's type after it (`2_u8`). Rust code
            // writes the value alone (`MethodFamily<2>`), as the anonymous
            // constant's is.
            ty::ConstKind::Value(value) => Constant::Literal {
                ty: self.budget.owned("const")?,
                value: self.budget.owned(unsuffixed(&format!("{value}")))?,
            },
            ty::ConstKind::Param(parameter) => Constant::Parameter {
                owner: self
                    .parameter_owner(owner, parameter.index, ParameterClass::Const)?
                    .owner,
                index: parameter.index,
            },
            ty::ConstKind::Alias(_rigidity, alias) => {
                let definition = match alias.kind {
                    ty::AliasConstKind::Projection { def_id } => {
                        let definition: DefId = def_id;
                        self.request_trait_obligation(
                            owner,
                            self.tcx.parent(definition),
                            alias.args,
                            crate::compat::ClausePolarity::Positive,
                            Some(definition),
                        )?;
                        definition
                    }
                    #[cfg(not(rawr_rustc_inherent_const_kinds))]
                    ty::AliasConstKind::Inherent { def_id } => def_id,
                    #[cfg(rawr_rustc_inherent_const_kinds)]
                    ty::AliasConstKind::InherentSelf { def_id }
                    | ty::AliasConstKind::InherentImpl { def_id } => def_id,
                    ty::AliasConstKind::Free { def_id } => def_id,
                    ty::AliasConstKind::Anon { def_id } => {
                        return self.anonymous_constant(
                            value,
                            def_id,
                            alias.args,
                            alias.type_of(self.tcx).skip_norm_wip(),
                            owner,
                        );
                    }
                };
                self.ensure(definition, Namespace::Value)?;
                Constant::Unevaluated {
                    definition: self.id(definition, Namespace::Value)?,
                    arguments: self.arguments(alias.args, owner, 0)?,
                }
            }
            kind => Constant::Unknown {
                compiler_kind: self.budget.owned(const_kind_text(kind))?,
            },
        })
    }

    fn anonymous_constant(
        &mut self,
        value: ty::Const<'tcx>,
        definition: DefId,
        arguments: crate::compat::GenericArgsRef<'tcx>,
        constant_ty: Ty<'tcx>,
        owner: DefId,
    ) -> Result<Constant, String> {
        if !crate::compat::is_anonymous_constant(self.tcx.def_kind(definition)) {
            return Err("anonymous constant kind disagrees with compiler definition".to_owned());
        }
        // An anonymous constant Rawr cannot represent rejects only the items
        // whose shapes contain it; it never fails the whole extraction.
        if value.has_param()
            || value.has_infer()
            || value.has_placeholders()
            || value.has_bound_vars()
            || value.references_error()
        {
            return self.unknown_constant("anonymous-constant:generic");
        }
        let typing_env = crate::compat::post_analysis(self.tcx, owner);
        let unevaluated = mir::Const::Unevaluated(
            mir::UnevaluatedConst::new(definition, arguments),
            constant_ty,
        );
        // A `bool` or integer constant is its value, typed: zerocopy's
        // derives name each field by an `i128` constant.
        if constant_ty != self.tcx.types.usize {
            let value = match constant_ty.kind() {
                ty::Bool => unevaluated
                    .try_eval_bool(self.tcx, typing_env)
                    .map(|value| value.to_string()),
                ty::Uint(_) => unevaluated
                    .try_eval_bits(self.tcx, typing_env)
                    .map(|value| value.to_string()),
                ty::Int(_) => unevaluated
                    .try_eval_scalar_int(self.tcx, typing_env)
                    .map(|value| value.to_int(value.size()).to_string()),
                _ => return self.unknown_constant("anonymous-constant:literal-type"),
            };
            let Some(value) = value else {
                return self.unknown_constant("anonymous-constant:evaluation");
            };
            return Ok(Constant::Literal {
                ty: self
                    .budget
                    .owned(primitive_name(constant_ty).unwrap_or("const"))?,
                value: self.budget.owned(&value)?,
            });
        }
        let Some(evaluated) = unevaluated.try_eval_target_usize(self.tcx, typing_env) else {
            return self.unknown_constant("anonymous-constant:evaluation");
        };
        Ok(Constant::Literal {
            ty: self.budget.owned("const")?,
            value: self.budget.formatted(format_args!("{evaluated}"))?,
        })
    }

    fn unknown_constant(&mut self, compiler_kind: &str) -> Result<Constant, String> {
        Ok(Constant::Unknown {
            compiler_kind: self.budget.owned(compiler_kind)?,
        })
    }

    fn generics(&mut self, def_id: DefId) -> Result<Generics, String> {
        let generics = self.tcx.generics_of(def_id);
        let clauses = crate::compat::own_clauses(self.tcx, def_id);
        self.edge(clauses.len())?;
        let mut parameter_bounds = HashMap::<DefId, Vec<Bound>>::new();
        let mut own_type_parameters = HashMap::<u32, DefId>::new();
        for parameter in &generics.own_params {
            if matches!(parameter.kind, ty::GenericParamDefKind::Type { .. }) {
                self.budget.items(1)?;
                own_type_parameters.try_reserve(1).map_err(|error| {
                    format!("generic parameter index allocation failed: {error}")
                })?;
                own_type_parameters.insert(parameter.index, parameter.def_id);
            }
        }
        let sized = self
            .tcx
            .lang_items()
            .sized_trait()
            .ok_or_else(|| "compiler metadata has no Sized lang item".to_owned())?;
        let mut sized_parameters = HashSet::new();
        let mut predicates = Vec::new();
        for (clause, _) in clauses {
            let kind = clause.kind().skip_binder();
            if matches!(kind, ty::ClauseKind::ConstArgHasType(..)) {
                // The exact const-parameter type is already retained in
                // `ParameterKind::Const`; this compiler well-formedness clause
                // adds no independent public predicate.
                continue;
            }
            if let ty::ClauseKind::Trait(trait_predicate) = kind
                && trait_predicate.def_id() == sized
                && trait_predicate.polarity == crate::compat::ClausePolarity::Positive
                && let ty::Param(parameter) = trait_predicate.self_ty().kind()
                && let Some(parameter_id) = own_type_parameters.get(&parameter.index)
            {
                self.budget.items(1)?;
                sized_parameters
                    .try_reserve(1)
                    .map_err(|error| format!("Sized parameter allocation failed: {error}"))?;
                sized_parameters.insert(*parameter_id);
                if !self.invocation.inventory {
                    continue;
                }
            }
            let predicate = self.predicate(def_id, *clause)?;
            self.budget.items(1)?;
            predicates
                .try_reserve(1)
                .map_err(|error| format!("generic predicate allocation failed: {error}"))?;
            predicates.push(predicate);
        }
        for parameter in own_type_parameters.values() {
            if !sized_parameters.contains(parameter) {
                self.edge(1)?;
                if !parameter_bounds.contains_key(parameter) {
                    self.budget.items(1)?;
                    parameter_bounds
                        .try_reserve(1)
                        .map_err(|error| format!("generic bound map allocation failed: {error}"))?;
                    parameter_bounds.insert(*parameter, Vec::new());
                }
                let bounds = parameter_bounds
                    .get_mut(parameter)
                    .ok_or_else(|| "generic bound map lost its key".to_owned())?;
                self.budget.items(1)?;
                bounds
                    .try_reserve(1)
                    .map_err(|error| format!("generic bound allocation failed: {error}"))?;
                bounds.push(Bound::MaybeSized);
            }
        }
        self.edge(generics.own_params.len())?;
        let owner = match &self.reowned {
            Some((reowned, id)) if *reowned == def_id => id.clone(),
            _ => self.id(def_id, definition_namespace(self.tcx.def_kind(def_id)))?,
        };
        // A type's variances, by parameter index (rustc has them for types
        // and functions alone).
        let variances = matches!(
            self.tcx.def_kind(def_id),
            DefKind::Struct | DefKind::Enum | DefKind::Union
        )
        .then(|| self.tcx.variances_of(def_id));
        let given = self.given_parameters(def_id);
        let mut parameters = Vec::new();
        for parameter in &generics.own_params {
            let name = self.budget.owned(parameter.name.as_str())?;
            let mut bounds = parameter_bounds
                .remove(&parameter.def_id)
                .unwrap_or_default();
            bounds.sort_unstable();
            bounds.dedup();
            // A default only an alias of the selected crate names, as
            // `Widget`'s `Renderer = crate::Renderer` names
            // `fallback::Renderer<iced_wgpu::Renderer,
            // iced_tiny_skia::Renderer>`: the alias is demanded, so Rust
            // code can write the default (D604.5).
            if let ty::GenericParamDefKind::Type {
                has_default: true, ..
            } = parameter.kind
            {
                let default = self
                    .tcx
                    .type_of(parameter.def_id)
                    .instantiate_identity()
                    .skip_norm_wip();
                if let Some(alias) = self.instance_alias(default) {
                    self.ensure_with_demand(alias, Namespace::Type, Level::Shape)?;
                }
            }
            let parameter_kind = match parameter.kind {
                ty::GenericParamDefKind::Lifetime => ParameterKind::Lifetime {
                    bounds,
                    covariant: variances
                        .and_then(|variances| variances.get(parameter.index as usize))
                        .is_some_and(|variance| {
                            matches!(variance, ty::Variance::Covariant | ty::Variance::Bivariant)
                        }),
                },
                ty::GenericParamDefKind::Type { has_default, .. } => ParameterKind::Type {
                    bounds,
                    default: if has_default {
                        Explicit::Present {
                            value: self.type_of(
                                self.tcx
                                    .type_of(parameter.def_id)
                                    .instantiate_identity()
                                    .skip_norm_wip(),
                                def_id,
                                0,
                            )?,
                        }
                    } else {
                        Explicit::Absent
                    },
                    given: given.contains(&parameter.index),
                },
                ty::GenericParamDefKind::Const { has_default, .. } => {
                    if !bounds.is_empty() {
                        return Err("const generic parameter has declared bounds".to_owned());
                    }
                    ParameterKind::Const {
                        ty: self.type_of(
                            self.tcx
                                .type_of(parameter.def_id)
                                .instantiate_identity()
                                .skip_norm_wip(),
                            def_id,
                            0,
                        )?,
                        default: if has_default {
                            Explicit::Present {
                                value: self.ty_constant(
                                    self.tcx
                                        .const_param_default(parameter.def_id)
                                        .instantiate_identity()
                                        .skip_norm_wip(),
                                    def_id,
                                )?,
                            }
                        } else {
                            Explicit::Absent
                        },
                    }
                }
            };
            self.budget.items(1)?;
            self.charge_id(&owner)?;
            parameters
                .try_reserve(1)
                .map_err(|error| format!("generic parameter allocation failed: {error}"))?;
            parameters.push(Parameter {
                owner: owner.clone(),
                index: parameter.index,
                name,
                parameter_kind,
            });
        }
        if !parameter_bounds.is_empty() {
            return Err("declared bound parameter is absent from compiler generics".to_owned());
        }
        predicates.sort_unstable();
        predicates.dedup();
        Ok(Generics {
            parameters,
            predicates,
        })
    }

    /// The type parameters of the struct, enum or union `def_id` that one
    /// of its fields' boxed callables gives, by index: `W` of iced's
    /// `Lazy<'a, W, D>`, whose `view: Box<dyn Fn(&D) -> W + 'a>` makes its
    /// content. Empty for any other item.
    fn given_parameters(&self, def_id: DefId) -> BTreeSet<u32> {
        let mut given = BTreeSet::new();
        let (DefKind::Struct | DefKind::Enum | DefKind::Union) = self.tcx.def_kind(def_id) else {
            return given;
        };
        let Some(output) = self.tcx.lang_items().fn_once_output() else {
            return given;
        };
        for field in self.tcx.adt_def(def_id).all_fields() {
            let ty = self
                .tcx
                .type_of(field.did)
                .instantiate_identity()
                .skip_norm_wip();
            for argument in ty.walk() {
                let ty::GenericArgKind::Type(ty) = argument.kind() else {
                    continue;
                };
                let ty::Dynamic(predicates, _) = ty.kind() else {
                    continue;
                };
                for predicate in predicates.iter() {
                    if let ty::ExistentialPredicate::Projection(projection) =
                        predicate.skip_binder()
                        && projection.def_id == output
                        && let Some(value) = projection.term.as_type()
                        && let ty::Param(parameter) = value.kind()
                    {
                        given.insert(parameter.index);
                    }
                }
            }
        }
        given
    }

    fn predicate(&mut self, owner: DefId, clause: ty::Clause<'tcx>) -> Result<Predicate, String> {
        self.predicate_with_opaque(owner, clause, None)
    }

    fn predicate_with_opaque(
        &mut self,
        owner: DefId,
        clause: ty::Clause<'tcx>,
        opaque: Option<DefId>,
    ) -> Result<Predicate, String> {
        let bound = clause.kind();
        let binders = self.binders(owner, bound.bound_vars())?;
        Ok(match bound.skip_binder() {
            ty::ClauseKind::Trait(predicate) => {
                self.request_trait_obligation(
                    owner,
                    predicate.def_id(),
                    predicate.trait_ref.args,
                    predicate.polarity,
                    None,
                )?;
                self.ensure(predicate.def_id(), Namespace::Type)?;
                let opaque_self = if let ty::Alias(_, alias) = predicate.self_ty().kind() {
                    match alias.kind {
                        ty::AliasTyKind::Opaque { def_id } => {
                            opaque.is_some_and(|opaque| def_id == opaque)
                        }
                        ty::AliasTyKind::Projection { .. }
                        | ty::AliasTyKind::Inherent { .. }
                        | ty::AliasTyKind::Free { .. } => false,
                    }
                } else {
                    false
                };
                let self_ty = if opaque_self {
                    Type::SelfTy {
                        owner: self.id(
                            opaque.ok_or_else(|| "opaque self identity is absent".to_owned())?,
                            Namespace::Type,
                        )?,
                    }
                } else {
                    self.type_of(predicate.self_ty(), owner, 0)?
                };
                Predicate::Bound {
                    ty: self_ty,
                    bound: Bound::Trait {
                        trait_id: self.id(predicate.def_id(), Namespace::Type)?,
                        arguments: self.arguments_iter(
                            predicate.trait_ref.args.iter().skip(1),
                            owner,
                            0,
                        )?,
                        polarity: match predicate.polarity {
                            crate::compat::ClausePolarity::Positive => Polarity::Positive,
                            crate::compat::ClausePolarity::Negative => Polarity::Negative,
                        },
                        binders,
                    },
                }
            }
            ty::ClauseKind::RegionOutlives(predicate) => Predicate::LifetimeOutlives {
                longer: self.lifetime(predicate.0, owner)?,
                shorter: self.lifetime(predicate.1, owner)?,
            },
            ty::ClauseKind::TypeOutlives(predicate) => Predicate::TypeOutlives {
                ty: match opaque_argument_action(opaque, opaque_identity(predicate.0)) {
                    OpaqueArgumentAction::SelfReference(opaque) => Type::SelfTy {
                        owner: self.id(opaque, Namespace::Type)?,
                    },
                    OpaqueArgumentAction::ConvertNormally => self.type_of(predicate.0, owner, 0)?,
                },
                lifetime: self.lifetime(predicate.1, owner)?,
            },
            ty::ClauseKind::Projection(predicate) => {
                let associated: DefId = predicate.def_id();
                self.request_trait_obligation(
                    owner,
                    self.tcx.parent(associated),
                    predicate.projection_term.args,
                    crate::compat::ClausePolarity::Positive,
                    Some(associated),
                )?;
                self.ensure(self.tcx.parent(associated), Namespace::Type)?;
                self.ensure(associated, Namespace::Type)?;
                let projection = Type::Projection {
                    trait_id: self.id(self.tcx.parent(associated), Namespace::Type)?,
                    associated: self.id(associated, Namespace::Type)?,
                    arguments: self.arguments_with_opaque(
                        predicate.projection_term.args,
                        owner,
                        0,
                        opaque,
                    )?,
                };
                match predicate.term.as_type() {
                    Some(ty) => Predicate::ProjectionEquality {
                        projection,
                        ty: self.type_of(ty, owner, 0)?,
                    },
                    None => Predicate::Unknown {
                        compiler_kind: self.budget.owned("const-projection-predicate")?,
                    },
                }
            }
            ty::ClauseKind::ConstEvaluatable(value) => Predicate::ConstEvaluatable {
                value: self.ty_constant(value, owner)?,
            },
            ty::ClauseKind::ConstArgHasType(..) => Predicate::Unknown {
                compiler_kind: self.budget.owned("const-argument-has-type")?,
            },
            ty::ClauseKind::WellFormed(..) => Predicate::Unknown {
                compiler_kind: self.budget.owned("well-formed-clause")?,
            },
            ty::ClauseKind::HostEffect(..) => Predicate::Unknown {
                compiler_kind: self.budget.owned("host-effect-clause")?,
            },
            ty::ClauseKind::UnstableFeature(..) => Predicate::Unknown {
                compiler_kind: self.budget.owned("unstable-feature-clause")?,
            },
            // Only a `ParamEnv` stores this, never an item's own clauses.
            #[cfg(rawr_rustc_compressed_trait_clauses)]
            ty::ClauseKind::CompressedTrait(..) => Predicate::Unknown {
                compiler_kind: self.budget.owned("compressed-trait-clause")?,
            },
        })
    }

    fn predicates_from_clauses(
        &mut self,
        owner: DefId,
        clauses: impl IntoIterator<Item = ty::Clause<'tcx>>,
    ) -> Result<Vec<Predicate>, String> {
        let mut predicates = Vec::new();
        for clause in clauses {
            self.budget.items(1)?;
            predicates
                .try_reserve(1)
                .map_err(|error| format!("predicate allocation failed: {error}"))?;
            predicates.push(self.predicate(owner, clause)?);
        }
        predicates.sort_unstable();
        predicates.dedup();
        Ok(predicates)
    }

    fn item_bounds(&mut self, def_id: DefId, owner: DefId) -> Result<Vec<Predicate>, String> {
        let tcx = self.tcx;
        let predicates = tcx.explicit_item_bounds(def_id).skip_binder();
        self.edge(predicates.len())?;
        let mut extracted = Vec::new();
        for (clause, _) in predicates {
            self.budget.items(1)?;
            extracted
                .try_reserve(1)
                .map_err(|error| format!("item bound allocation failed: {error}"))?;
            extracted.push(self.predicate_with_opaque(owner, *clause, Some(def_id))?);
        }
        extracted.sort_unstable();
        extracted.dedup();
        Ok(extracted)
    }

    fn binders(
        &mut self,
        owner: DefId,
        variables: &'tcx ty::List<ty::BoundVariableKind<'tcx>>,
    ) -> Result<Vec<Binder>, String> {
        self.edge(variables.len())?;
        let owner = self.id(owner, definition_namespace(self.tcx.def_kind(owner)))?;
        let mut binders = Vec::new();
        self.budget.items(variables.len())?;
        binders
            .try_reserve_exact(variables.len())
            .map_err(|error| format!("compiler binder allocation failed: {error}"))?;
        for (index, variable) in variables.iter().enumerate() {
            let name = match variable {
                ty::BoundVariableKind::Region(region) => match region.get_name(self.tcx) {
                    Some(name) => self.budget.owned(name.as_str())?,
                    None => self.budget.formatted(format_args!("'#{index}"))?,
                },
                ty::BoundVariableKind::Ty(ty::BoundTyKind::Param(def_id)) => {
                    let name = self.tcx.item_name(def_id);
                    self.budget.owned(name.as_str())?
                }
                ty::BoundVariableKind::Ty(ty::BoundTyKind::Anon) => {
                    self.budget.formatted(format_args!("type#{index}"))?
                }
                ty::BoundVariableKind::Const => {
                    self.budget.formatted(format_args!("const#{index}"))?
                }
            };
            self.charge_id(&owner)?;
            binders.push(Binder {
                owner: owner.clone(),
                depth: 0,
                index: u32::try_from(index)
                    .map_err(|_| "compiler binder index exceeds u32".to_owned())?,
                name,
            });
        }
        Ok(binders)
    }

    fn lifetime(&mut self, region: ty::Region<'tcx>, owner: DefId) -> Result<Lifetime, String> {
        Ok(match region.kind() {
            ty::ReStatic => Lifetime::Static,
            ty::ReEarlyParam(parameter) => Lifetime::Early {
                owner: self
                    .parameter_owner(owner, parameter.index, ParameterClass::Lifetime)?
                    .owner,
                index: parameter.index,
            },
            ty::ReBound(depth, bound) => {
                let depth = match depth {
                    ty::BoundVarIndexKind::Bound(depth) => depth.as_u32(),
                    ty::BoundVarIndexKind::Canonical => {
                        return Err(
                            "canonical lifetime binder escaped compiler canonicalization"
                                .to_owned(),
                        );
                    }
                };
                let name = match bound.kind.get_name(self.tcx) {
                    Some(name) => self.budget.owned(name.as_str())?,
                    None => self
                        .budget
                        .formatted(format_args!("'#{}", bound.var.as_u32()))?,
                };
                Lifetime::Late {
                    binder: Binder {
                        owner: self.id(owner, definition_namespace(self.tcx.def_kind(owner)))?,
                        depth,
                        index: bound.var.as_u32(),
                        name,
                    },
                    index: bound.var.as_u32(),
                }
            }
            ty::ReLateParam(parameter) => {
                let index = match parameter.kind {
                    ty::LateParamRegionKind::Anon(index)
                    | ty::LateParamRegionKind::NamedAnon(index, _) => index,
                    ty::LateParamRegionKind::Named(def_id) => self
                        .tcx
                        .generics_of(parameter.scope)
                        .param_def_id_to_index(self.tcx, def_id)
                        .ok_or_else(|| {
                            "late lifetime parameter is absent from generics".to_owned()
                        })?,
                    ty::LateParamRegionKind::ClosureEnv => 0,
                };
                let name = match parameter.kind.get_name(self.tcx) {
                    Some(name) => self.budget.owned(name.as_str())?,
                    None => self.budget.formatted(format_args!("'#{index}"))?,
                };
                Lifetime::Late {
                    binder: Binder {
                        owner: self.id(
                            parameter.scope,
                            definition_namespace(self.tcx.def_kind(parameter.scope)),
                        )?,
                        depth: 0,
                        index,
                        name,
                    },
                    index,
                }
            }
            ty::ReErased => Lifetime::Erased,
            ty::ReVar(_) | ty::RePlaceholder(_) | ty::ReError(_) => {
                return Err("unstable compiler lifetime escaped into public API".to_owned());
            }
        })
    }

    fn parameter_owner(
        &mut self,
        owner: DefId,
        index: u32,
        expected: ParameterClass,
    ) -> Result<ResolvedParameter, String> {
        let owner = self.parameter_owner_def_id(owner, index, expected)?;
        let generics = self.tcx.generics_of(owner);
        Ok(ResolvedParameter {
            owner: match &self.reowned {
                Some((reowned, id)) if *reowned == owner => id.clone(),
                _ => self.id(owner, definition_namespace(self.tcx.def_kind(owner)))?,
            },
            self_type: expected == ParameterClass::Type && generics.has_self && index == 0,
        })
    }

    fn parameter_owner_def_id(
        &self,
        mut owner: DefId,
        index: u32,
        expected: ParameterClass,
    ) -> Result<DefId, String> {
        loop {
            let generics = self.tcx.generics_of(owner);
            if let Some(parameter) = generics
                .own_params
                .iter()
                .find(|parameter| parameter.index == index)
            {
                validate_parameter_class(Some(parameter_class(&parameter.kind)), expected)?;
                return Ok(owner);
            }
            let Some(parent) = generics.parent else {
                return match validate_parameter_class(None, expected) {
                    Ok(()) => Err("generic parameter owner validation lost its failure".to_owned()),
                    Err(error) => Err(error),
                };
            };
            owner = parent;
        }
    }

    fn id(&mut self, def_id: DefId, namespace: Namespace) -> Result<Id, String> {
        let crate_name = self.tcx.crate_name(def_id.krate);
        let crate_name = self.budget.owned(crate_name.as_str())?;
        let stable_crate_id = self.budget.formatted(format_args!(
            "{:016x}",
            self.tcx.stable_crate_id(def_id.krate)
        ))?;
        let authority = Authority::Compiler {
            crate_name,
            stable_crate_id,
        };
        Ok(Id {
            authority,
            def_path_hash: self.def_hash(def_id)?,
            namespace,
        })
    }

    /// The impls of `trait_id`, the trait of a `dyn Trait` a signature
    /// names, that a program's value may be coerced through (D874): those
    /// for a number, `bool`, `char` or `str`, and for a std type of no type
    /// arguments, as tracing-core's `impl Value for i64` and `impl Value
    /// for fmt::Arguments<'_>`. A crate type's impls come with the type.
    fn request_object_implementations(&mut self, trait_id: DefId) -> Result<(), String> {
        if trait_id.krate == rustc_span::def_id::LOCAL_CRATE
            || self.is_sysroot_crate(trait_id.krate)?
        {
            return Ok(());
        }
        let mut implementations = Vec::new();
        for implementation in self.implementations(trait_id)? {
            self.budget.edge(1)?;
            let impl_id = implementation.id();
            if self.tcx.impl_polarity(impl_id) != ty::ImplPolarity::Positive
                || self
                    .tcx
                    .generics_of(impl_id)
                    .own_params
                    .iter()
                    .any(|parameter| !matches!(parameter.kind, ty::GenericParamDefKind::Lifetime))
            {
                continue;
            }
            let Some(reference) = self.tcx.impl_opt_trait_ref(impl_id) else {
                continue;
            };
            let coerced = match reference
                .instantiate_identity()
                .skip_norm_wip()
                .self_ty()
                .kind()
            {
                ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_) | ty::Float(_) | ty::Str => true,
                ty::Adt(definition, arguments) => {
                    arguments.types().next().is_none()
                        && self.is_sysroot_crate(definition.did().krate)?
                }
                _ => false,
            };
            if coerced {
                implementations.push(implementation);
            }
        }
        implementations.sort_unstable_by_key(|implementation| {
            self.tcx.def_path_hash(implementation.id()).0.to_le_bytes()
        });
        for implementation in implementations {
            self.request_implementation(implementation, trait_id, None)?;
        }
        Ok(())
    }

    fn is_sysroot_crate(&self, crate_num: CrateNum) -> Result<bool, String> {
        let source = self.tcx.used_crate_source(crate_num);
        let mut paths = source.paths();
        let Some(first) = paths.next() else {
            return Err("compiler crate source contains no paths".to_owned());
        };
        let sysroot = self.tcx.sess.opts.sysroot.path();
        Ok(first.starts_with(sysroot) && paths.all(|path| path.starts_with(sysroot)))
    }

    fn register_sysroot(&mut self, crate_num: CrateNum) -> Result<(), String> {
        if let Some(sysroot) = self.sysroot.get(&crate_num) {
            let (crate_name, stable_crate_id) =
                (sysroot.crate_name.clone(), sysroot.stable_crate_id.clone());
            let emission = Emission::Register {
                sysroot: true,
                crate_name,
                stable_crate_id,
                segment: self.crate_segment(crate_num),
            };
            self.emissions.push(emission);
            return Ok(());
        }
        if !self.is_sysroot_crate(crate_num)? {
            return Err("non-sysroot crate cannot enter compiler authority registry".to_owned());
        }
        let crate_name = self.tcx.crate_name(crate_num);
        let crate_name = self.budget.owned(crate_name.as_str())?;
        let compiler_commit = self.budget.owned(&self.invocation.compiler_commit)?;
        let selected_target = self.budget.owned(&self.invocation.selected_target)?;
        let stable_crate_id = self
            .budget
            .formatted(format_args!("{:016x}", self.tcx.stable_crate_id(crate_num)))?;
        self.budget.items(1)?;
        self.sysroot.insert(
            crate_num,
            Sysroot {
                compiler_commit,
                selected_target,
                crate_name,
                stable_crate_id,
            },
        );
        self.register_sysroot(crate_num)
    }

    fn span(&mut self, span: RustSpan) -> Result<Span, String> {
        let source_map = self.tcx.sess.source_map();
        let start = source_map.lookup_char_pos(span.lo());
        let end = source_map.lookup_char_pos(span.hi());
        if start.file.name != end.file.name {
            return Err("compiler span crosses source files".to_owned());
        }
        let file = self.budget.formatted(format_args!(
            "{}",
            source_map.filename_for_diagnostics(&start.file.name)
        ))?;
        Ok(Span {
            file,
            byte_start: start.file.original_relative_byte_pos(span.lo()).0,
            byte_end: end.file.original_relative_byte_pos(span.hi()).0,
            line_start: u32::try_from(start.line)
                .map_err(|_| "source start line exceeds u32".to_owned())?,
            column_start: u32::try_from(start.col.0)
                .map_err(|_| "source start column exceeds u32".to_owned())?,
            line_end: u32::try_from(end.line)
                .map_err(|_| "source end line exceeds u32".to_owned())?,
            column_end: u32::try_from(end.col.0)
                .map_err(|_| "source end column exceeds u32".to_owned())?,
        })
    }

    /// A newer compiler scopes a visibility by its module (`ModId`), an
    /// older one by `DefId`; both name the module's `DefId`.
    fn visibility<Scope: Into<DefId>>(
        &mut self,
        visibility: ty::Visibility<Scope>,
    ) -> Result<Visibility, String> {
        match visibility.map_id(Into::into) {
            ty::Visibility::Public => Ok(Visibility::Public),
            ty::Visibility::Restricted(scope) => {
                self.ensure(scope, Namespace::Type)?;
                Ok(Visibility::Restricted {
                    scope: self.id(scope, Namespace::Type)?,
                })
            }
        }
    }

    fn origin(&mut self, span: RustSpan) -> Result<Origin, String> {
        if !span.from_expansion() {
            return Ok(Origin::Source);
        }
        match span.source_callee() {
            Some(expansion) if !expansion.def_site.is_dummy() => Ok(Origin::Expansion {
                call_site: self.span(expansion.call_site.source_callsite())?,
                definition_site: self.span(expansion.def_site)?,
            }),
            Some(_) | None => Ok(Origin::Synthesized {
                mechanism: self
                    .budget
                    .owned("compiler-expansion-without-definition-site")?,
            }),
        }
    }

    fn validate_anonymous_associated_owner(
        &mut self,
        support: AnonymousAssociatedSupport,
        owner: &Owner,
    ) -> Result<(), String> {
        let expected = self.id(support.parent, Namespace::Type)?;
        let matches = match (self.tcx.def_kind(support.parent), owner) {
            (DefKind::Trait, Owner::Definition { id }) => id == &expected,
            (DefKind::Impl { .. }, Owner::Implementation { id }) => id == &expected,
            _ => false,
        };
        if matches {
            Ok(())
        } else {
            Err("anonymous associated support has an invalid compiler parent owner".to_owned())
        }
    }

    fn display_path(&mut self, def_id: DefId) -> Result<Vec<String>, String> {
        let associated = associated_path_kind(self.tcx, def_id)?;
        let path = self.tcx.def_path(def_id);
        let last = path.data.len().checked_sub(1);
        let mut parts = Vec::new();
        for (index, component) in path.data.into_iter().enumerate() {
            if Some(index) == last {
                match associated {
                    Some(AssociatedPathKind::Named) => {
                        let name = self.tcx.item_name(def_id);
                        self.push_definition_path_part(&mut parts, name.as_str())?;
                        continue;
                    }
                    Some(AssociatedPathKind::AnonymousSupport(support)) => {
                        let segment = anonymous_associated_segment(
                            support.method.as_str(),
                            support.disambiguator,
                            self.budget,
                        )?;
                        self.push_owned_definition_path_part(&mut parts, segment)?;
                        continue;
                    }
                    None => {}
                }
            }
            if let Some(name) = component.data.get_opt_name() {
                self.push_definition_path_part(&mut parts, name.as_str())?;
            }
        }
        if parts.is_empty() {
            if !definition_has_item_name(self.tcx.def_kind(def_id)) {
                return Err("compiler definition path has unsupported unnamed kind".to_owned());
            }
            let name = self.tcx.item_name(def_id);
            self.push_definition_path_part(&mut parts, name.as_str())?;
        }
        Ok(parts)
    }

    fn push_definition_path_part(
        &mut self,
        parts: &mut Vec<String>,
        part: &str,
    ) -> Result<(), String> {
        let part = self.budget.owned(part)?;
        self.push_owned_definition_path_part(parts, part)
    }

    fn push_owned_definition_path_part(
        &mut self,
        parts: &mut Vec<String>,
        part: String,
    ) -> Result<(), String> {
        if parts.len() >= MAX_DEPTH {
            return Err("compiler definition path depth exceeded".to_owned());
        }
        self.edge(1)?;
        self.budget.items(1)?;
        parts
            .try_reserve(1)
            .map_err(|error| format!("definition path allocation failed: {error}"))?;
        parts.push(part);
        Ok(())
    }

    fn definition_path(&mut self, def_id: DefId) -> Result<Vec<String>, String> {
        let qualify = def_id.krate != self.selected;
        let mut parts = self.display_path(def_id)?;
        if qualify {
            if parts.len() >= MAX_DEPTH {
                return Err("compiler definition path depth exceeded".to_owned());
            }
            self.edge(1)?;
            let crate_name = self.tcx.crate_name(def_id.krate);
            self.budget.items(1)?;
            parts
                .try_reserve(1)
                .map_err(|error| format!("definition path allocation failed: {error}"))?;
            parts.insert(0, self.budget.owned(crate_name.as_str())?);
        }
        Ok(parts)
    }

    fn def_hash(&mut self, def_id: DefId) -> Result<String, String> {
        self.budget.string_length(32)?;
        def_hash(self.tcx, def_id)
    }

    fn primitive(&mut self, name: &str) -> Result<Type, String> {
        Ok(Type::Primitive {
            name: self.budget.owned(name)?,
        })
    }

    fn charge_id(&mut self, id: &Id) -> Result<(), String> {
        let Authority::Compiler {
            crate_name,
            stable_crate_id,
        } = &id.authority;
        self.string(crate_name)?;
        self.string(stable_crate_id)?;
        self.string(&id.def_path_hash)
    }

    fn edge(&mut self, amount: usize) -> Result<(), String> {
        self.budget.edge(amount)
    }

    fn string(&mut self, value: &str) -> Result<(), String> {
        self.budget.string(value)
    }
}

/// The path segment a `$crate` of a macro defined in `krate` reads as,
/// after the root of the dependency the macro was imported through, which
/// `select_path` resolves to that crate's root whether or not the
/// dependency re-exports it: the crate's name, its package's version and
/// its stable crate id (`segment`). The selected crate's version is its
/// package's; another crate's is that of the artifact of `invocation`'s
/// closure the session loaded it from, and a sysroot crate or the probe's
/// own has none.
fn crate_segment(
    tcx: TyCtxt<'_>,
    invocation: &Invocation,
    selected: CrateNum,
    krate: CrateNum,
) -> String {
    let version = if krate == selected {
        Some(invocation.package.version.as_str())
    } else if krate == rustc_span::def_id::LOCAL_CRATE {
        // The probe's own crate, which no artifact holds.
        None
    } else {
        tcx.used_crate_source(krate).paths().find_map(|path| {
            let path = fs::canonicalize(path).ok()?;
            let path = path.to_str()?;
            invocation
                .closure
                .iter()
                .find(|reached| reached.path == path)
                .map(|reached| reached.version.as_str())
        })
    };
    crate::segment::crate_segment(
        tcx.crate_name(krate).as_str(),
        version,
        &format!("{:016x}", tcx.stable_crate_id(krate).as_u64()),
    )
}

/// An integer literal `text` without the type rustc writes after it, as
/// `2` of `2_u8` and `-1` of `-1_i32`. Any other literal is as written.
fn unsuffixed(text: &str) -> &str {
    let Some((value, suffix)) = text.rsplit_once('_') else {
        return text;
    };
    let integer = value.strip_prefix('-').unwrap_or(value);
    let typed = matches!(
        suffix,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
    );
    if typed && !integer.is_empty() && integer.bytes().all(|byte| byte.is_ascii_digit()) {
        value
    } else {
        text
    }
}

/// The paths after `$crate::` of the macro calls `source` writes,
/// `$crate::name!` or `$crate::module::name!`, each once.
fn crate_macro_calls(source: &str) -> BTreeSet<Vec<&str>> {
    let mut calls = BTreeSet::new();
    for (at, _) in source.match_indices("$crate") {
        let mut rest = &source[at + "$crate".len()..];
        let mut path = Vec::new();
        while let Some(after) = rest.trim_start().strip_prefix("::") {
            let after = after.trim_start();
            let end = after
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(after.len());
            if end == 0 {
                break;
            }
            path.push(&after[..end]);
            rest = &after[end..];
        }
        if !path.is_empty() && rest.trim_start().starts_with('!') {
            calls.insert(path);
        }
    }
    calls
}

/// The macro `path` names from the root of `krate`: its modules, then the
/// macro.
fn crate_macro(tcx: TyCtxt<'_>, krate: CrateNum, path: &[&str]) -> Option<DefId> {
    let (name, modules) = path.split_last()?;
    let mut module = krate.as_def_id();
    for segment in modules {
        module = tcx
            .module_children(module)
            .iter()
            .find_map(|child| match child.res {
                Res::Def(DefKind::Mod, id) if child.ident.name.as_str() == *segment => Some(id),
                _ => None,
            })?;
    }
    tcx.module_children(module)
        .iter()
        .find_map(|child| match child.res {
            Res::Def(DefKind::Macro(..), id) if child.ident.name.as_str() == *name => Some(id),
            _ => None,
        })
}

/// `macro_rules! name { .. }` at the start of `text`, through the close of
/// its body (and the `;` after a `(..)` or `[..]` body). Strings, chars and
/// comments do not count toward the delimiters. `None` for anything else.
fn macro_rules_source(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("macro_rules")?.trim_start();
    let rest = rest.strip_prefix('!')?;
    let bytes = text.as_bytes();
    let mut index = text.len() - rest.len();
    // The name, then the body's opening delimiter.
    while index < bytes.len() && !matches!(bytes[index], b'{' | b'(' | b'[') {
        index += 1;
    }
    let open = *bytes.get(index)?;
    let mut depth = 0_usize;
    while index < bytes.len() {
        match bytes[index] {
            b'{' | b'(' | b'[' => depth += 1,
            b'}' | b')' | b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    let mut end = index + 1;
                    if open != b'{' {
                        let after = text[end..].trim_start();
                        if after.starts_with(';') {
                            end = text.len() - after.len() + 1;
                        }
                    }
                    return text.get(..end);
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                let mut nested = 0_usize;
                while index + 1 < bytes.len() {
                    if bytes[index] == b'/' && bytes[index + 1] == b'*' {
                        nested += 1;
                        index += 2;
                    } else if bytes[index] == b'*' && bytes[index + 1] == b'/' {
                        nested -= 1;
                        index += 2;
                        if nested == 0 {
                            break;
                        }
                    } else {
                        index += 1;
                    }
                }
                continue;
            }
            b'"' => {
                // A raw string ends at a quote followed by its hashes, as
                // `r#".."#` does; any other string at an unescaped quote.
                let hashes = text[..index]
                    .bytes()
                    .rev()
                    .take_while(|byte| *byte == b'#')
                    .count();
                let raw = text[..index - hashes].ends_with('r');
                index += 1;
                while index < bytes.len() {
                    if !raw && bytes[index] == b'\\' {
                        index += 2;
                        continue;
                    }
                    if bytes[index] == b'"'
                        && bytes.len() > index + hashes
                        && bytes[index + 1..=index + hashes]
                            .iter()
                            .all(|byte| *byte == b'#')
                    {
                        index += hashes;
                        break;
                    }
                    index += 1;
                }
            }
            // A char literal; a lifetime's `'` has no closing quote.
            b'\'' => {
                if bytes.get(index + 1) == Some(&b'\\') {
                    index += 2;
                    while index < bytes.len() && bytes[index] != b'\'' {
                        index += 1;
                    }
                } else if let Some(width) = text[index + 1..].chars().next().map(char::len_utf8)
                    && bytes.get(index + 1 + width) == Some(&b'\'')
                {
                    index += 1 + width;
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn def_hash(tcx: TyCtxt<'_>, def_id: DefId) -> Result<String, String> {
    hex(&tcx.def_path_hash(def_id).0.to_le_bytes())
}

fn associated_path_kind(
    tcx: TyCtxt<'_>,
    def_id: DefId,
) -> Result<Option<AssociatedPathKind>, String> {
    if tcx.def_kind(def_id) != DefKind::AssocTy {
        return Ok(None);
    }
    let path = tcx.def_path(def_id);
    let leaf = path
        .data
        .last()
        .ok_or_else(|| "associated type has no compiler path component".to_owned())?;
    match leaf.data {
        DefPathData::TypeNs(_) => Ok(Some(AssociatedPathKind::Named)),
        DefPathData::AnonAssocTy(method) => {
            let parent = tcx
                .opt_parent(def_id)
                .ok_or_else(|| "anonymous associated type has no compiler parent".to_owned())?;
            if !matches!(tcx.def_kind(parent), DefKind::Trait | DefKind::Impl { .. }) {
                return Err(
                    "anonymous associated type has an unsupported compiler parent".to_owned(),
                );
            }
            Ok(Some(AssociatedPathKind::AnonymousSupport(
                AnonymousAssociatedSupport {
                    parent,
                    method,
                    disambiguator: leaf.disambiguator,
                },
            )))
        }
        _ => Err("associated type has unsupported compiler path data".to_owned()),
    }
}

const fn is_associated_definition_kind(kind: DefKind) -> bool {
    matches!(
        kind,
        DefKind::AssocFn | DefKind::AssocConst { .. } | DefKind::AssocTy
    )
}

fn anonymous_associated_segment(
    method: &str,
    disambiguator: u32,
    budget: &mut Budget,
) -> Result<String, String> {
    if method.is_empty() {
        return Err("anonymous associated type has an empty method anchor".to_owned());
    }
    budget.formatted(format_args!(
        "{{anonymous-associated-type:{method}#{disambiguator}}}"
    ))
}

fn definition_has_item_name(kind: DefKind) -> bool {
    matches!(
        kind,
        DefKind::Mod
            | DefKind::Struct
            | DefKind::Union
            | DefKind::Enum
            | DefKind::Variant
            | DefKind::Trait
            | DefKind::TyAlias
            | DefKind::ForeignTy
            | DefKind::TraitAlias
            | DefKind::AssocTy
            | DefKind::TyParam
            | DefKind::Fn
            | DefKind::Const { .. }
            | DefKind::ConstParam
            | DefKind::Static { .. }
            | DefKind::AssocFn
            | DefKind::AssocConst { .. }
            | DefKind::Macro(..)
            | DefKind::LifetimeParam
            | DefKind::ExternCrate
            | DefKind::Field
    )
}

fn namespace(namespace: RustNamespace) -> Namespace {
    match namespace {
        RustNamespace::TypeNS => Namespace::Type,
        RustNamespace::ValueNS => Namespace::Value,
        RustNamespace::MacroNS => Namespace::Macro,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OpaqueArgumentAction<I> {
    SelfReference(I),
    ConvertNormally,
}

fn opaque_argument_action<I: Copy + Eq>(
    active: Option<I>,
    argument: Option<I>,
) -> OpaqueArgumentAction<I> {
    match (active, argument) {
        (Some(active), Some(argument)) if active == argument => {
            OpaqueArgumentAction::SelfReference(active)
        }
        _ => OpaqueArgumentAction::ConvertNormally,
    }
}

const fn implementation_crate_authority(is_sysroot: bool) -> ImplementationCrateAuthority {
    if is_sysroot {
        ImplementationCrateAuthority::Sysroot
    } else {
        ImplementationCrateAuthority::External
    }
}

fn opaque_identity(ty: Ty<'_>) -> Option<DefId> {
    match ty.kind() {
        ty::Alias(_, alias) => match alias.kind {
            ty::AliasTyKind::Opaque { def_id } => Some(def_id),
            ty::AliasTyKind::Projection { .. }
            | ty::AliasTyKind::Inherent { .. }
            | ty::AliasTyKind::Free { .. } => None,
        },
        _ => None,
    }
}

fn check_type_depth(depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        Err("compiler type depth exceeded".to_owned())
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ParameterClass {
    Lifetime,
    Type,
    Const,
}

struct ResolvedParameter {
    owner: Id,
    self_type: bool,
}

fn parameter_class(kind: &ty::GenericParamDefKind) -> ParameterClass {
    match kind {
        ty::GenericParamDefKind::Lifetime => ParameterClass::Lifetime,
        ty::GenericParamDefKind::Type { .. } => ParameterClass::Type,
        ty::GenericParamDefKind::Const { .. } => ParameterClass::Const,
    }
}

fn validate_parameter_class(
    actual: Option<ParameterClass>,
    expected: ParameterClass,
) -> Result<(), String> {
    match actual {
        Some(actual) if actual == expected => Ok(()),
        Some(_) => Err("generic parameter kind disagrees with compiler use".to_owned()),
        None => Err("generic parameter owner is absent".to_owned()),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SelectedSurfaceWork {
    StructLike,
    Enum,
    Typed,
    Function,
    Trait,
    AssociatedTypeDefault,
    Noop,
    Reject,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ImplementationWork {
    Trait,
    Nominal,
    Noop,
    Reject,
}

fn selected_surface_work(kind: DefKind, associated_default: bool) -> SelectedSurfaceWork {
    match kind {
        DefKind::Struct | DefKind::Union => SelectedSurfaceWork::StructLike,
        DefKind::Enum => SelectedSurfaceWork::Enum,
        DefKind::TyAlias
        | DefKind::Const { .. }
        | DefKind::AssocConst { .. }
        | DefKind::Static { .. } => SelectedSurfaceWork::Typed,
        DefKind::Fn | DefKind::AssocFn => SelectedSurfaceWork::Function,
        DefKind::Trait => SelectedSurfaceWork::Trait,
        DefKind::AssocTy if associated_default => SelectedSurfaceWork::AssociatedTypeDefault,
        DefKind::AssocTy
        | DefKind::Mod
        | DefKind::Variant
        | DefKind::ForeignTy
        | DefKind::TraitAlias
        | DefKind::TyParam
        | DefKind::ConstParam
        | DefKind::Ctor(..)
        | DefKind::Macro(..)
        | DefKind::LifetimeParam
        | DefKind::ExternCrate
        | DefKind::Use
        | DefKind::ForeignMod
        | DefKind::AnonConst
        | DefKind::OpaqueTy
        | DefKind::GlobalAsm
        | DefKind::Field => SelectedSurfaceWork::Noop,
        #[cfg(not(rawr_rustc_anon_inline_const))]
        DefKind::InlineConst => SelectedSurfaceWork::Noop,
        DefKind::Impl { .. } | DefKind::Closure | DefKind::SyntheticCoroutineBody => {
            SelectedSurfaceWork::Reject
        }
        #[cfg(rawr_rustc_test_binder_constraints)]
        DefKind::TestBinderConstraints => SelectedSurfaceWork::Reject,
    }
}

fn implementation_work(kind: DefKind) -> ImplementationWork {
    match kind {
        DefKind::Trait => ImplementationWork::Trait,
        DefKind::Struct | DefKind::Union | DefKind::Enum | DefKind::ForeignTy => {
            ImplementationWork::Nominal
        }
        DefKind::Mod
        | DefKind::Variant
        | DefKind::TyAlias
        | DefKind::TraitAlias
        | DefKind::AssocTy
        | DefKind::TyParam
        | DefKind::Fn
        | DefKind::Const { .. }
        | DefKind::ConstParam
        | DefKind::Static { .. }
        | DefKind::Ctor(..)
        | DefKind::AssocFn
        | DefKind::AssocConst { .. }
        | DefKind::Macro(..)
        | DefKind::LifetimeParam
        | DefKind::ExternCrate
        | DefKind::Use
        | DefKind::ForeignMod
        | DefKind::AnonConst
        | DefKind::OpaqueTy
        | DefKind::GlobalAsm
        | DefKind::Field => ImplementationWork::Noop,
        #[cfg(not(rawr_rustc_anon_inline_const))]
        DefKind::InlineConst => ImplementationWork::Noop,
        DefKind::Impl { .. } | DefKind::Closure | DefKind::SyntheticCoroutineBody => {
            ImplementationWork::Reject
        }
        #[cfg(rawr_rustc_test_binder_constraints)]
        DefKind::TestBinderConstraints => ImplementationWork::Reject,
    }
}

fn definition_namespace(kind: DefKind) -> Namespace {
    match kind {
        DefKind::Mod
        | DefKind::Struct
        | DefKind::Union
        | DefKind::Enum
        | DefKind::Variant
        | DefKind::Trait
        | DefKind::TyAlias
        | DefKind::ForeignTy
        | DefKind::TraitAlias
        | DefKind::AssocTy
        | DefKind::TyParam
        | DefKind::OpaqueTy
        | DefKind::Impl { .. }
        | DefKind::Field => Namespace::Type,
        DefKind::Fn
        | DefKind::Const { .. }
        | DefKind::ConstParam
        | DefKind::Static { .. }
        | DefKind::Ctor(..)
        | DefKind::AssocFn
        | DefKind::AssocConst { .. }
        | DefKind::AnonConst
        | DefKind::Closure
        | DefKind::SyntheticCoroutineBody => Namespace::Value,
        #[cfg(not(rawr_rustc_anon_inline_const))]
        DefKind::InlineConst => Namespace::Value,
        DefKind::Macro(..) => Namespace::Macro,
        DefKind::LifetimeParam
        | DefKind::ExternCrate
        | DefKind::Use
        | DefKind::ForeignMod
        | DefKind::GlobalAsm => Namespace::Type,
        #[cfg(rawr_rustc_test_binder_constraints)]
        DefKind::TestBinderConstraints => Namespace::Type,
    }
}

fn safety(value: hir::Safety) -> Safety {
    match value {
        hir::Safety::Safe => Safety::Safe,
        hir::Safety::Unsafe => Safety::Unsafe,
    }
}

fn mutability_of(value: hir::Mutability) -> Mutability {
    match value {
        hir::Mutability::Not => Mutability::Shared,
        hir::Mutability::Mut => Mutability::Mutable,
    }
}

fn primitive_name(ty: Ty<'_>) -> Option<&'static str> {
    match ty.kind() {
        ty::Bool => Some("bool"),
        ty::Char => Some("char"),
        ty::Int(kind) => Some(kind.name_str()),
        ty::Uint(kind) => Some(kind.name_str()),
        ty::Float(kind) => Some(kind.name_str()),
        ty::Str => Some("str"),
        unsupported => {
            let _unsupported = unsupported;
            None
        }
    }
}

fn def_kind_text(kind: DefKind) -> &'static str {
    match kind {
        #[cfg(rawr_rustc_test_binder_constraints)]
        DefKind::TestBinderConstraints => "test-binder-constraints",
        DefKind::Mod => "module",
        DefKind::Struct => "struct",
        DefKind::Union => "union",
        DefKind::Enum => "enum",
        DefKind::Variant => "variant",
        DefKind::Trait => "trait",
        DefKind::TyAlias => "type-alias",
        DefKind::ForeignTy => "foreign-type",
        DefKind::TraitAlias => "trait-alias",
        DefKind::AssocTy => "associated-type",
        DefKind::TyParam => "type-parameter",
        DefKind::Fn => "function",
        DefKind::Const { .. } => "constant",
        DefKind::ConstParam => "const-parameter",
        DefKind::Static { .. } => "static",
        DefKind::Ctor(..) => "constructor",
        DefKind::AssocFn => "associated-function",
        DefKind::AssocConst { .. } => "associated-constant",
        DefKind::Macro(..) => "macro",
        DefKind::LifetimeParam => "lifetime-parameter",
        DefKind::ExternCrate => "extern-crate",
        DefKind::Use => "use",
        DefKind::ForeignMod => "foreign-module",
        DefKind::AnonConst => "anonymous-constant",
        #[cfg(not(rawr_rustc_anon_inline_const))]
        DefKind::InlineConst => "inline-constant",
        DefKind::OpaqueTy => "opaque-type",
        DefKind::GlobalAsm => "global-assembly",
        DefKind::Impl { .. } => "implementation",
        DefKind::Closure => "closure",
        DefKind::SyntheticCoroutineBody => "synthetic-coroutine-body",
        DefKind::Field => "field",
    }
}

fn ty_kind_text(kind: &ty::TyKind<'_>) -> &'static str {
    match kind {
        ty::Bool => "bool",
        ty::Char => "char",
        ty::Int(_) => "integer",
        ty::Uint(_) => "unsigned-integer",
        ty::Float(_) => "float",
        ty::Adt(..) => "adt",
        ty::Foreign(_) => "foreign",
        ty::Str => "str",
        ty::Array(..) => "array",
        ty::Pat(..) => "pattern-type",
        ty::Slice(_) => "slice",
        ty::RawPtr(..) => "raw-pointer",
        ty::Ref(..) => "reference",
        ty::FnDef(..) => "function-definition",
        ty::FnPtr(..) => "function-pointer",
        ty::UnsafeBinder(_) => "unsafe-binder",
        ty::Dynamic(..) => "trait-object",
        ty::Closure(..) => "closure",
        ty::CoroutineClosure(..) => "coroutine-closure",
        ty::Coroutine(..) => "coroutine",
        ty::CoroutineWitness(..) => "coroutine-witness",
        ty::Never => "never",
        ty::Tuple(_) => "tuple",
        ty::Alias(..) => "alias",
        ty::Param(_) => "parameter",
        ty::Bound(..) => "bound",
        ty::Placeholder(_) => "placeholder",
        ty::Infer(_) => "inference",
        ty::Error(_) => "error",
        #[cfg(rawr_rustc_view_types)]
        ty::View(..) => "view",
    }
}

fn const_kind_text(kind: ty::ConstKind<'_>) -> &'static str {
    match kind {
        ty::ConstKind::Param(_) => "parameter",
        ty::ConstKind::Infer(_) => "inference",
        ty::ConstKind::Bound(..) => "bound",
        ty::ConstKind::Placeholder(_) => "placeholder",
        ty::ConstKind::Alias(..) => "alias",
        ty::ConstKind::Value(_) => "value",
        ty::ConstKind::Expr(_) => "expression",
        ty::ConstKind::Error(_) => "error",
    }
}

fn arguments_digest(arguments: &[String], budget: &mut Budget) -> Result<String, String> {
    let mut digest = Sha256::new();
    for argument in arguments {
        let length = u64::try_from(argument.len())
            .map_err(|_| "rustc argument length exceeds u64".to_owned())?;
        digest.update(length.to_le_bytes());
        digest.update(argument.as_bytes());
    }
    budget.hexadecimal(&digest.finalize())
}

fn canonical_path(path: &Path, label: &str, budget: &mut Budget) -> Result<PathBuf, String> {
    budget.path_capacity(super::CANONICAL_PATH_BYTES)?;
    let canonical = fs::canonicalize(path)
        .map_err(|error| format!("failed to canonicalize {label}: {error}"))?;
    budget.validate_path(&canonical, super::CANONICAL_PATH_BYTES)?;
    Ok(canonical)
}

fn join_path(parent: &Path, child: &Path, budget: &mut Budget) -> Result<PathBuf, String> {
    let maximum = parent
        .as_os_str()
        .len()
        .saturating_add(1)
        .saturating_add(child.as_os_str().len());
    budget.path_capacity(maximum)?;
    let path = parent.join(child);
    budget.validate_path(&path, maximum)?;
    Ok(path)
}

/// Write `{"handshake":…,` and the body's fields: the bytes serializing both
/// as one struct gives.
fn publish(
    directory: &Path,
    handshake: &Handshake,
    body: &[u8],
    budget: &mut Budget,
) -> Result<(), String> {
    let correlation = &handshake.unit_correlation;
    let fields = body
        .strip_prefix(b"{")
        .ok_or_else(|| "compiler sidecar body is not an object".to_owned())?;
    if correlation.len() != 64
        || !correlation
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("invalid planned sidecar correlation".to_owned());
    }
    let destination_name = budget.formatted(format_args!("{correlation}.json"))?;
    let destination = join_path(directory, Path::new(&destination_name), budget)?;
    let temporary_name =
        budget.formatted(format_args!(".{correlation}.tmp-{}", std::process::id()))?;
    let temporary = join_path(directory, Path::new(&temporary_name), budget)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|error| format!("failed to create sidecar temporary: {error}"))?;
    // serde_json emits one small write per token; buffer them so the sidecar
    // costs a few large writes instead of millions of system calls.
    let mut bounded = Bounded {
        file: io::BufWriter::with_capacity(1 << 20, &mut file),
        written: 0,
    };
    bounded
        .write_all(b"{\"handshake\":")
        .map_err(|error| format!("failed to write compiler sidecar: {error}"))?;
    serde_json::to_writer(&mut bounded, handshake)
        .map_err(|error| format!("failed to encode compiler sidecar: {error}"))?;
    bounded
        .write_all(b",")
        .and_then(|()| bounded.write_all(fields))
        .map_err(|error| format!("failed to write compiler sidecar: {error}"))?;
    bounded
        .file
        .flush()
        .map_err(|error| format!("failed to write compiler sidecar: {error}"))?;
    drop(bounded);
    file.sync_all()
        .map_err(|error| format!("failed to sync compiler sidecar: {error}"))?;
    fs::hard_link(&temporary, &destination)
        .map_err(|error| format!("failed to atomically publish compiler sidecar: {error}"))?;
    fs::remove_file(&temporary)
        .map_err(|error| format!("failed to retire compiler sidecar temporary: {error}"))
}

struct Bounded<'a> {
    file: io::BufWriter<&'a mut fs::File>,
    written: usize,
}

impl Write for Bounded<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self.file.write(bytes)?;
        self.written = self.written.saturating_add(count);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn checked_string(value: &str) -> Result<(), String> {
    if value.is_empty() {
        Err("compiler string is empty".to_owned())
    } else {
        Ok(())
    }
}

fn hex(bytes: &[u8]) -> Result<String, String> {
    let length = bytes.len().saturating_mul(2);
    let mut encoded = String::new();
    encoded
        .try_reserve_exact(length)
        .map_err(|error| format!("compiler hexadecimal allocation failed: {error}"))?;
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(encoded, "{byte:02x}");
    }
    Ok(encoded)
}

/// A definition's path as every crate that reads it writes it: its
/// crate's name, then the names of its definition path, whichever crate
/// extracts it.
fn crate_path<'a>(krate: &str, names: impl Iterator<Item = &'a str>) -> String {
    let mut path = krate.to_owned();
    for name in names {
        path.push_str("::");
        path.push_str(name);
    }
    path
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashMap};
    use std::path::PathBuf;

    use super::{
        anonymous_associated_segment, check_type_depth, definition_has_item_name,
        effective_associated_item, implementation_crate_authority, implementation_work,
        opaque_argument_action, selected_surface_work, take_owned_candidate_bucket,
        validate_parameter_class, Artifact, Budget, Diagnostic, DiagnosticIdentity,
        ImplementationCrateAuthority, ImplementationWork, Invocation, Namespace,
        OpaqueArgumentAction, Package, ParameterClass, Root, SelectedSurfaceWork, DIAGNOSTIC_SLOTS,
        DIAGNOSTIC_SLOT_BYTES, MAX_DEPTH,
    };
    use rustc_hir::def::DefKind;

    /// A crate trait's path starts at its crate whichever crate extracts
    /// it, as iced_widget's own `text_input::Catalog` is
    /// `iced_widget::text_input::Catalog` there too (#2698).
    #[test]
    fn a_crate_path_starts_at_its_crate() {
        assert_eq!(
            super::crate_path("iced_widget", ["text_input", "Catalog"].into_iter()),
            "iced_widget::text_input::Catalog"
        );
    }

    #[test]
    fn buffered_sidecar_writer_keeps_bytes_and_counts_every_token() {
        use std::io::Write as _;
        let path = std::env::temp_dir().join(format!("rawr-sidecar-writer-{}", std::process::id()));
        let mut file = std::fs::File::create(&path).unwrap();
        let mut bounded = super::Bounded {
            file: std::io::BufWriter::with_capacity(1 << 20, &mut file),
            written: 0,
        };
        let fragment = serde_json::json!({"name": "a", "items": [1, 2, 3]});
        let value = serde_json::json!({ "fragments": vec![fragment; 1000] });
        serde_json::to_writer(&mut bounded, &value).unwrap();
        bounded.file.flush().unwrap();
        let written = bounded.written;
        drop(bounded);
        let expected = serde_json::to_vec(&value).unwrap();
        assert_eq!(written, expected.len());
        assert_eq!(std::fs::read(&path).unwrap(), expected);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn completion_binding_uses_the_original_budget_and_one_directory() {
        let mut row = invocation(&["fixture"]);
        let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        row.invocation_nonce = digest.to_owned();
        row.unit_correlation = digest.to_owned();
        let mut measured = Budget::standard();
        let directory = std::path::Path::new("protocol");
        super::completion::Prepared::bind(
            directory,
            std::slice::from_ref(&row),
            digest,
            &mut measured,
        )
        .unwrap();
        let mut other = invocation(&["other"]);
        other.invocation_nonce = digest.to_owned();
        other.unit_correlation = digest.to_owned();
        other.protocol_directory = PathBuf::from("other");
        assert!(super::completion::Prepared::bind(
            directory,
            &[row, other],
            digest,
            &mut Budget::standard()
        )
        .is_err());
    }

    #[test]
    fn pinned_sysroot_search_selection_tracks_lib64_existence() {
        // Test the actual linked compiler configuration, not our copy of its
        // source: CFG_LIBDIR_RELATIVE can replace the fallback algorithm.
        let root =
            std::env::temp_dir().join(format!("rawr-sysroot-selection-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let target = "aarch64-apple-darwin";
        let selected = || rustc_session::filesearch::make_target_lib_path(&root, target);
        assert_eq!(
            selected(),
            root.join("lib/rustlib").join(target).join("lib")
        );
        let primary = root.join("lib64/rustlib");
        std::fs::create_dir_all(&primary).unwrap();
        assert_eq!(
            selected(),
            root.join("lib64/rustlib").join(target).join("lib")
        );
        std::fs::remove_dir(&primary).unwrap();
        // The selection tests exists(), not is_dir(): preserve this edge in any
        // parent-side determinant proof rather than silently preferring lib.
        std::fs::write(&primary, b"not a directory").unwrap();
        assert_eq!(
            selected(),
            root.join("lib64/rustlib").join(target).join("lib")
        );
        std::fs::remove_file(&primary).unwrap();
        assert_eq!(
            selected(),
            root.join("lib/rustlib").join(target).join("lib")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn compiler_run_publishes_completion_only_after_success() {
        const CHILD: &str = "RAWR_COMPLETION_RUN_TEST";
        let Some(mode) = std::env::var_os(CHILD) else {
            for mode in ["success", "diagnostic", "failure"] {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "compiler::tests::compiler_run_publishes_completion_only_after_success",
                        "--nocapture",
                    ])
                    .env(CHILD, mode)
                    .status()
                    .unwrap();
                assert!(status.success(), "mode {mode}");
            }
            return;
        };
        let root = std::env::temp_dir().join(format!("rawr-completion-run-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let library = root.join("library.rs");
        std::fs::write(&library, "#![no_std]\npub struct Example;\n").unwrap();
        let artifact = root.join("libfixture.rmeta");
        assert!(std::process::Command::new("rustc")
            .args([
                "--crate-name=fixture",
                "--crate-type=rlib",
                "--emit=metadata"
            ])
            .arg(&library)
            .arg("-o")
            .arg(&artifact)
            .status()
            .unwrap()
            .success());
        let source = root.join("probe.rs");
        std::fs::write(
            &source,
            if mode != "failure" {
                "#![no_std]\npub struct Probe;"
            } else {
                "invalid syntax !"
            },
        )
        .unwrap();
        let protocol = root.join("protocol");
        std::fs::create_dir(&protocol).unwrap();
        let identity = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let mut row = invocation(&["fixture"]);
        row.invocation_nonce = identity.to_owned();
        row.unit_correlation = identity.to_owned();
        row.protocol_directory = protocol.clone();
        row.artifact.path = artifact.to_str().unwrap().to_owned();
        row.artifact.length = std::fs::metadata(&artifact).unwrap().len();
        row.artifact.digest = identity.to_owned();
        row.artifact.probe_alias = "fixture".to_owned();
        let arguments = vec![
            "rustc".to_owned(),
            "--crate-name=probe".to_owned(),
            "--crate-type=rlib".to_owned(),
            "--emit=metadata".to_owned(),
            "-Zunstable-options".to_owned(),
            format!("--extern=force,noprelude:fixture={}", artifact.display()),
            source.to_str().unwrap().to_owned(),
        ];
        let digest = super::arguments_digest(&arguments, &mut Budget::standard()).unwrap();
        let previous_directory = std::env::current_dir().unwrap();
        std::env::set_current_dir(&root).unwrap();
        let directory = row.protocol_directory.clone();
        let result = super::run(
            arguments,
            &directory,
            vec![row],
            Budget::standard(),
            mode == "diagnostic",
            None,
        );
        std::env::set_current_dir(previous_directory).unwrap();
        if mode != "failure" {
            assert_eq!(result.unwrap(), std::process::ExitCode::SUCCESS);
            let bytes = std::fs::read(protocol.join("attempts")).unwrap();
            crate::attempt_protocol::Completion::decode(&bytes)
                .unwrap()
                .require_invocation(
                    &digest,
                    [crate::attempt_protocol::Invocation {
                        nonce: identity,
                        correlation: identity,
                    }],
                )
                .unwrap();
            assert!(protocol.join(format!("{identity}.json")).is_file());
        } else {
            assert!(!matches!(result, Ok(code) if code == std::process::ExitCode::SUCCESS));
            assert!(!protocol.join("attempts").exists());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_crate_replays_its_recorded_units_and_a_changed_one_is_extracted() {
        use sha2::Digest as _;
        const CHILD: &str = "RAWR_EXTRACTION_REUSE_TEST";
        const ROOT: &str = "RAWR_EXTRACTION_REUSE_ROOT";
        let Some(step) = std::env::var_os(CHILD) else {
            let root =
                std::env::temp_dir().join(format!("rawr-extraction-reuse-{}", std::process::id()));
            std::fs::create_dir(&root).unwrap();
            let root = std::fs::canonicalize(root).unwrap();
            std::fs::create_dir(root.join("cache")).unwrap();
            // One compiler session per process: each step is a probe run in
            // its own bundle-like directory, sharing the table directory.
            for step in ["first", "unchanged", "changed"] {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "compiler::tests::a_crate_replays_its_recorded_units_and_a_changed_one_is_extracted",
                        "--nocapture",
                    ])
                    .env(CHILD, step)
                    .env(ROOT, &root)
                    .status()
                    .unwrap();
                assert!(status.success(), "step {step}");
            }
            std::fs::remove_dir_all(root).unwrap();
            return;
        };
        let step = step.to_str().unwrap();
        let root = PathBuf::from(std::env::var_os(ROOT).unwrap());
        let cache = root.join("cache");
        let bundle = root.join(step);
        std::fs::create_dir(&bundle).unwrap();
        let artifact = bundle.join("libfixture.rmeta");
        let library = root.join("library.rs");
        if step == "unchanged" {
            // The relocated clone of an unchanged unit: same bytes, new path.
            std::fs::copy(root.join("first/libfixture.rmeta"), &artifact).unwrap();
        } else {
            let item = if step == "first" {
                "Example"
            } else {
                "Changed"
            };
            std::fs::write(&library, format!("#![no_std]\npub struct {item};\n")).unwrap();
            assert!(std::process::Command::new("rustc")
                .args([
                    "--crate-name=fixture",
                    "--crate-type=rlib",
                    "--emit=metadata"
                ])
                .arg(&library)
                .arg("-o")
                .arg(&artifact)
                .status()
                .unwrap()
                .success());
        }
        let source = bundle.join("probe.rs");
        std::fs::write(&source, "#![no_std]\npub struct Probe;").unwrap();
        let protocol = bundle.join("protocol");
        std::fs::create_dir(&protocol).unwrap();
        let identity = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let bytes = std::fs::read(&artifact).unwrap();
        let mut row = invocation(&["fixture"]);
        row.invocation_nonce = identity.to_owned();
        row.unit_correlation = identity.to_owned();
        row.protocol_directory = protocol.clone();
        row.artifact.path = artifact.to_str().unwrap().to_owned();
        row.artifact.length = bytes.len() as u64;
        row.artifact.digest = super::hex(&sha2::Sha256::digest(&bytes)).unwrap();
        row.artifact.probe_alias = "fixture".to_owned();
        let arguments = vec![
            "rustc".to_owned(),
            "--crate-name=probe".to_owned(),
            "--crate-type=rlib".to_owned(),
            "--emit=metadata".to_owned(),
            "-Zunstable-options".to_owned(),
            format!("--extern=force,noprelude:fixture={}", artifact.display()),
            source.to_str().unwrap().to_owned(),
        ];
        let previous_directory = std::env::current_dir().unwrap();
        std::env::set_current_dir(&bundle).unwrap();
        let directory = row.protocol_directory.clone();
        let result = super::run(
            arguments,
            &directory,
            vec![row],
            Budget::standard(),
            false,
            Some(cache.clone()),
        );
        std::env::set_current_dir(previous_directory).unwrap();
        assert_eq!(result.unwrap(), std::process::ExitCode::SUCCESS);
        let sidecar = std::fs::read_to_string(protocol.join(format!("{identity}.json"))).unwrap();
        // Each table, without the record of what it was made from.
        let kept: Vec<_> = std::fs::read_dir(&cache)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_none())
            .collect();
        assert_eq!(kept.len(), 1, "one table per probed crate: {kept:?}");
        let table: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&kept[0]).unwrap()).unwrap();
        assert_eq!(table["whole"], true, "the whole crate is recorded");
        // The sidecar names this bundle's artifact, never the kept one's.
        assert!(sidecar.contains(&format!("\"path\":\"{}\"", artifact.display())));
        match step {
            "first" => {
                assert!(sidecar.contains("\"Example\""));
                // Mark the recorded units, so only a replay can carry the
                // mark into the next sidecar.
                let marked = std::fs::read_to_string(&kept[0])
                    .unwrap()
                    .replace("\"Example\"", "\"Exampel\"");
                std::fs::write(&kept[0], marked).unwrap();
                std::fs::write(root.join("kept"), kept[0].to_str().unwrap()).unwrap();
            }
            "unchanged" => {
                assert!(sidecar.contains("\"Exampel\""), "the recorded units replay");
                assert_eq!(
                    kept[0].to_str().unwrap(),
                    std::fs::read_to_string(root.join("kept")).unwrap()
                );
            }
            _ => {
                assert!(
                    sidecar.contains("\"Changed\""),
                    "a changed crate is extracted"
                );
                assert!(!sidecar.contains("Exampel"));
                assert_ne!(
                    kept[0].to_str().unwrap(),
                    std::fs::read_to_string(root.join("kept")).unwrap(),
                    "the stale table is retired"
                );
            }
        }
    }

    /// A plan that demands one item of a crate walks that item's units, not
    /// the crate's, and keeps them as the crate's table. A later demand the
    /// table lacks walks it and grows the table; a demand the table holds
    /// replays it (#1665).
    #[test]
    fn a_demand_walks_its_own_units_and_a_new_demand_grows_the_table() {
        use sha2::Digest as _;
        const CHILD: &str = "RAWR_EXTRACTION_DEMAND_TEST";
        const ROOT: &str = "RAWR_EXTRACTION_DEMAND_ROOT";
        const LIBRARY: &str = "#![no_std]\n\
            pub mod alpha {\n    pub struct Alpha;\n    impl Alpha {\n        pub fn new() -> Self {\n            Alpha\n        }\n    }\n}\n\
            pub mod bravo {\n    pub struct Bravo(pub u8);\n    pub fn make() -> Bravo {\n        Bravo(1)\n    }\n}\n\
            pub mod charlie {\n    pub struct Charlie {\n        pub value: u32,\n    }\n    pub trait Named {\n        fn name(&self) -> u32;\n    }\n    impl Named for Charlie {\n        fn name(&self) -> u32 {\n            self.value\n        }\n    }\n}\n";
        let Some(step) = std::env::var_os(CHILD) else {
            let root =
                std::env::temp_dir().join(format!("rawr-extraction-demand-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir(&root).unwrap();
            let root = std::fs::canonicalize(root).unwrap();
            let library = root.join("library.rs");
            std::fs::write(&library, LIBRARY).unwrap();
            assert!(std::process::Command::new("rustc")
                .args([
                    "--crate-name=fixture",
                    "--crate-type=rlib",
                    "--emit=metadata",
                    "--edition=2024",
                ])
                .arg(&library)
                .arg("-o")
                .arg(root.join("libfixture.rmeta"))
                .status()
                .unwrap()
                .success());
            // One compiler session per process: each step is a probe run in
            // its own bundle-like directory.
            for step in ["whole", "first", "second", "again"] {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "compiler::tests::a_demand_walks_its_own_units_and_a_new_demand_grows_the_table",
                        "--nocapture",
                    ])
                    .env(CHILD, step)
                    .env(ROOT, &root)
                    .status()
                    .unwrap();
                assert!(status.success(), "step {step}");
            }
            std::fs::remove_dir_all(root).unwrap();
            return;
        };
        let step = step.to_str().unwrap();
        let root = PathBuf::from(std::env::var_os(ROOT).unwrap());
        let path = |segments: &[&str]| crate::compiler::engine::Demanded {
            path: segments
                .iter()
                .map(|segment| (*segment).to_owned())
                .collect::<Vec<_>>(),
            level: crate::compiler::engine::Level::Selected,
        };
        // The whole walk keeps its own tables; the demands share theirs.
        let (cache, demand) = match step {
            "whole" => (root.join("whole-tables"), None),
            "second" => (
                root.join("cache"),
                Some(vec![path(&["fixture", "bravo", "make"])]),
            ),
            _ => (
                root.join("cache"),
                Some(vec![path(&["fixture", "alpha", "Alpha"])]),
            ),
        };
        std::fs::create_dir_all(&cache).unwrap();
        let bundle = root.join(step);
        std::fs::create_dir(&bundle).unwrap();
        let artifact = root.join("libfixture.rmeta");
        let source = bundle.join("probe.rs");
        std::fs::write(&source, "#![no_std]\npub struct Probe;").unwrap();
        let protocol = bundle.join("protocol");
        std::fs::create_dir(&protocol).unwrap();
        let identity = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let bytes = std::fs::read(&artifact).unwrap();
        let mut row = invocation(&["fixture"]);
        row.demand = demand;
        row.invocation_nonce = identity.to_owned();
        row.unit_correlation = identity.to_owned();
        row.protocol_directory = protocol.clone();
        row.artifact.path = artifact.to_str().unwrap().to_owned();
        row.artifact.length = bytes.len() as u64;
        row.artifact.digest = super::hex(&sha2::Sha256::digest(&bytes)).unwrap();
        row.artifact.probe_alias = "fixture".to_owned();
        let arguments = vec![
            "rustc".to_owned(),
            "--crate-name=probe".to_owned(),
            "--crate-type=rlib".to_owned(),
            "--emit=metadata".to_owned(),
            "-Zunstable-options".to_owned(),
            format!("--extern=force,noprelude:fixture={}", artifact.display()),
            source.to_str().unwrap().to_owned(),
        ];
        let previous_directory = std::env::current_dir().unwrap();
        std::env::set_current_dir(&bundle).unwrap();
        let directory = row.protocol_directory.clone();
        let result = super::run(
            arguments,
            &directory,
            vec![row],
            Budget::standard(),
            false,
            Some(cache.clone()),
        );
        std::env::set_current_dir(previous_directory).unwrap();
        assert_eq!(result.unwrap(), std::process::ExitCode::SUCCESS);
        let sidecar = std::fs::read_to_string(protocol.join(format!("{identity}.json"))).unwrap();
        let kept: Vec<_> = std::fs::read_dir(&cache)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_none())
            .collect();
        assert_eq!(kept.len(), 1, "one table per probed crate: {kept:?}");
        let table: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&kept[0]).unwrap()).unwrap();
        // Each unit the walks asked the compiler, as the table records it.
        let units = table["units"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry[0].to_string())
            .collect::<BTreeSet<_>>();
        std::fs::write(
            root.join(format!("{step}.units")),
            serde_json::to_vec(&units).unwrap(),
        )
        .unwrap();
        let recorded = |step: &str| -> BTreeSet<String> {
            serde_json::from_slice(&std::fs::read(root.join(format!("{step}.units"))).unwrap())
                .unwrap()
        };
        match step {
            "whole" => {
                assert_eq!(table["whole"], true, "nothing demanded walks it whole");
            }
            "first" => {
                assert_eq!(table["whole"], false, "a demand walks no crate whole");
                let whole = recorded("whole");
                assert!(
                    units.len() < whole.len(),
                    "one item's walk asks {} units, the whole walk {}",
                    units.len(),
                    whole.len()
                );
                assert!(units.is_subset(&whole));
                assert!(sidecar.contains("\"Alpha\""));
            }
            "second" => {
                let first = recorded("first");
                assert!(
                    first.is_subset(&units) && first.len() < units.len(),
                    "a new demand grows the table"
                );
                assert!(units.len() < recorded("whole").len());
                assert!(sidecar.contains("\"make\""), "the new item is extracted");
                // Mark a recorded name, so only a replay can carry the
                // mark into the next sidecar.
                let marked = std::fs::read_to_string(&kept[0])
                    .unwrap()
                    .replace("\"Alpha\"", "\"Alpah\"");
                std::fs::write(&kept[0], marked).unwrap();
            }
            _ => {
                assert!(
                    sidecar.contains("\"Alpah\""),
                    "a demand the grown table holds replays it"
                );
                assert_eq!(units, recorded("second"), "the replay asks nothing");
            }
        }
    }

    fn invocation(aliases: &[&str]) -> Invocation {
        Invocation {
            inventory: false,
            package: Package {
                cargo_id: "fixture 0.1.0".to_owned(),
                name: "fixture".to_owned(),
                version: "0.1.0".to_owned(),
                source: "path+fixture".to_owned(),
            },
            root: Root::Selected {
                aliases: aliases.iter().map(|alias| (*alias).to_owned()).collect(),
            },
            demand: None,
            unit_key: "unit".to_owned(),
            dependencies: Vec::new(),
            closure: Vec::new(),
            target: "src/lib.rs".to_owned(),
            target_kind: "lib".to_owned(),
            target_kinds: Vec::new(),
            crate_types: Vec::new(),
            crate_name: "fixture".to_owned(),
            edition: "2024".to_owned(),
            profile: "dev".to_owned(),
            host: "aarch64-apple-darwin".to_owned(),
            selected_target: "aarch64-apple-darwin".to_owned(),
            features: Vec::new(),
            invocation_nonce: "nonce".to_owned(),
            unit_correlation: "correlation".to_owned(),
            compiler_commit: "commit".to_owned(),
            protocol_directory: PathBuf::from("protocol"),
            artifact: Artifact {
                path: "artifact.rmeta".to_owned(),
                length: 1,
                digest: "digest".to_owned(),
                profile: "dev".to_owned(),
                fresh: false,
                probe_alias: "probe".to_owned(),
            },
        }
    }

    #[test]
    fn edges_past_a_million_are_counted_and_never_refused() {
        let mut budget = Budget::standard();
        budget.edge(1_000_000).expect("a million edges");
        budget.edge(1).expect("the next edge");
        assert_eq!(budget.usage().2, 1_000_001);
    }

    #[test]
    fn anonymous_associated_support_segments_are_structured_stable_and_bounded() {
        let mut budget = Budget::standard();
        let first = anonymous_associated_segment("new", 0, &mut budget)
            .expect("the first RPITIT support segment is exact");
        let repeated = anonymous_associated_segment("new", 0, &mut budget)
            .expect("the same metadata produces the same segment");
        let sibling = anonymous_associated_segment("new", 1, &mut budget)
            .expect("the sibling disambiguator produces a segment");
        let method = anonymous_associated_segment("screenshot", 0, &mut budget)
            .expect("the method anchor contributes to the segment");
        assert_eq!(first, "{anonymous-associated-type:new#0}");
        assert_eq!(first, repeated);
        assert_ne!(first, sibling);
        assert_ne!(first, method);
        assert!(anonymous_associated_segment("", 0, &mut budget).is_err());
        assert!(definition_has_item_name(DefKind::AssocTy));
        assert!(!definition_has_item_name(DefKind::Impl { of_trait: true }));
        assert!(!definition_has_item_name(DefKind::OpaqueTy));
    }

    #[test]
    fn selected_trait_member_uses_implementor_then_default_and_rejects_missing_required_item() {
        assert_eq!(
            effective_associated_item("trait-required", Some("impl-required"), false),
            Ok("impl-required")
        );
        assert_eq!(
            effective_associated_item("trait-default", None, true),
            Ok("trait-default")
        );
        assert_eq!(
            effective_associated_item("trait-required", None, false),
            Err("selected required trait item has no implementor or default".to_owned())
        );
    }

    #[test]
    fn implementation_authority_keeps_sysroot_out_of_external_registration() {
        assert_eq!(
            implementation_crate_authority(true),
            ImplementationCrateAuthority::Sysroot
        );
        assert_eq!(
            implementation_crate_authority(false),
            ImplementationCrateAuthority::External
        );
    }

    #[test]
    fn canonical_candidate_bucket_moves_once_without_clone_or_reordering() {
        #[derive(Debug, Eq, PartialEq)]
        struct NonClone(u32);

        let mut index = HashMap::new();
        index.insert(7_u32, vec![NonClone(2), NonClone(5), NonClone(9)]);
        let allocation = index
            .get(&7)
            .expect("the canonical bucket is retained")
            .as_ptr();
        let candidates = take_owned_candidate_bucket(&mut index, &7)
            .expect("the canonical bucket is consumed once");
        assert_eq!(candidates.as_ptr(), allocation);
        assert_eq!(candidates, [NonClone(2), NonClone(5), NonClone(9)]);
        assert!(!index.contains_key(&7));
        assert!(take_owned_candidate_bucket(&mut index, &7).is_none());
    }

    #[test]
    fn opaque_projection_reuses_only_the_matching_self_identity() {
        assert_eq!(
            opaque_argument_action(Some(17_u32), Some(17_u32)),
            OpaqueArgumentAction::SelfReference(17)
        );
    }

    #[test]
    fn opaque_projection_preserves_nonmatching_and_unidentified_arguments() {
        assert_eq!(
            opaque_argument_action(Some(17_u32), Some(23_u32)),
            OpaqueArgumentAction::ConvertNormally
        );
        assert_eq!(
            opaque_argument_action(Some(17_u32), None),
            OpaqueArgumentAction::ConvertNormally
        );
        assert_eq!(
            opaque_argument_action::<u32>(None, Some(17_u32)),
            OpaqueArgumentAction::ConvertNormally
        );
    }

    #[test]
    fn opaque_type_outlives_reuses_only_the_matching_subject_identity() {
        assert_eq!(
            opaque_argument_action(Some(29_u32), Some(29_u32)),
            OpaqueArgumentAction::SelfReference(29)
        );
        assert_eq!(
            opaque_argument_action(Some(29_u32), Some(31_u32)),
            OpaqueArgumentAction::ConvertNormally
        );
        assert_eq!(
            opaque_argument_action::<u32>(None, Some(29_u32)),
            OpaqueArgumentAction::ConvertNormally
        );
    }

    #[test]
    fn type_depth_control_accepts_the_boundary_and_fails_closed_after_it() {
        check_type_depth(MAX_DEPTH).expect("the exact type-depth boundary remains accepted");
        assert_eq!(
            check_type_depth(MAX_DEPTH + 1),
            Err("compiler type depth exceeded".to_owned())
        );
    }

    #[test]
    fn generic_parameter_owner_control_rejects_absent_and_wrong_kind_slots() {
        assert_eq!(
            validate_parameter_class(None, ParameterClass::Lifetime),
            Err("generic parameter owner is absent".to_owned())
        );
        assert_eq!(
            validate_parameter_class(Some(ParameterClass::Type), ParameterClass::Const),
            Err("generic parameter kind disagrees with compiler use".to_owned())
        );
        validate_parameter_class(Some(ParameterClass::Lifetime), ParameterClass::Lifetime)
            .expect("an exact parameter kind remains accepted");
    }

    #[test]
    fn recursion_diagnostic_retains_fixed_crash_surviving_slots() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the diagnostic fixture clock follows the epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "rawr-import-recursion-diagnostic-{}-{nonce}",
            std::process::id()
        ));
        let mut diagnostic = Diagnostic::create(&path).expect("the fixed journal is created");
        diagnostic
            .milestone("compiler", "after-analysis-enter", "global")
            .expect("the completed boundary is retained");
        diagnostic
            .breadcrumb(
                "begin",
                "selected-surface",
                "selected-type-edge",
                "type",
                "0123456789abcdef:iced::widget::text",
                DiagnosticIdentity {
                    hash: [0x17; 16],
                    namespace: Namespace::Type,
                },
                Some(0x42),
                "definition",
                false,
            )
            .expect("the unmatched operation is retained");
        drop(diagnostic);

        let bytes = std::fs::read(&path).expect("the fixed journal remains after writer exit");
        assert_eq!(
            bytes.len(),
            DIAGNOSTIC_SLOT_BYTES
                * usize::try_from(DIAGNOSTIC_SLOTS).expect("the slot count fits usize")
        );
        let first = String::from_utf8_lossy(&bytes[..DIAGNOSTIC_SLOT_BYTES]);
        let second =
            String::from_utf8_lossy(&bytes[DIAGNOSTIC_SLOT_BYTES..DIAGNOSTIC_SLOT_BYTES * 2]);
        assert!(first.contains("milestone\tcompiler\tafter-analysis-enter\tglobal\tglobal"));
        assert!(second.contains(concat!(
            "begin\tselected-surface\tselected-type-edge\ttype\t",
            "0123456789abcdef:iced::widget::text"
        )));
        assert!(second.contains("depth=1\tmax_depth=1\tunique_identities=1"));
        assert!(second.contains("unique_instantiations=1"));
        assert!(second.contains("substitutions_change_key=false"));
        std::fs::remove_file(path).expect("the diagnostic fixture is retired");
    }

    #[test]
    fn selected_surface_classification_is_explicit_for_work_noop_and_rejection() {
        assert_eq!(
            selected_surface_work(DefKind::Fn, false),
            SelectedSurfaceWork::Function
        );
        assert_eq!(
            selected_surface_work(DefKind::AssocTy, true),
            SelectedSurfaceWork::AssociatedTypeDefault
        );
        assert_eq!(
            selected_surface_work(DefKind::Mod, false),
            SelectedSurfaceWork::Noop
        );
        assert_eq!(
            selected_surface_work(DefKind::Closure, false),
            SelectedSurfaceWork::Reject
        );
    }

    #[test]
    fn implementation_classification_is_explicit_for_work_noop_and_rejection() {
        assert_eq!(
            implementation_work(DefKind::Trait),
            ImplementationWork::Trait
        );
        assert_eq!(
            implementation_work(DefKind::Struct),
            ImplementationWork::Nominal
        );
        assert_eq!(implementation_work(DefKind::Fn), ImplementationWork::Noop);
        assert_eq!(
            implementation_work(DefKind::Closure),
            ImplementationWork::Reject
        );
    }
}
