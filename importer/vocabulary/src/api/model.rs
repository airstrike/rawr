//! Canonical normal-build Rust API shapes retained before representability.

use serde::{Deserialize, Serialize};

use super::identity;
use super::usage::{Retained, RetainedCategory};

/// A bounded byte- and line-positioned source range.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct Span {
    /// The file's path, which spans of one file share: a large workspace's
    /// graph holds some two million spans over some eight thousand files.
    /// Spans compare by the path's text.
    #[serde(deserialize_with = "shared_path")]
    file: std::sync::Arc<str>,
    byte_start: u32,
    byte_end: u32,
    line_start: u32,
    column_start: u32,
    line_end: u32,
    column_end: u32,
}

/// Compiler origin evidence for a normal-build item.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Origin {
    /// The item was written at its retained source span.
    Source,
    /// The item came from macro expansion with both call and definition sites.
    Expansion {
        /// The position that invoked the expansion.
        call_site: Span,
        /// The macro definition position.
        definition_site: Span,
    },
    /// The compiler synthesized the item from a named language mechanism.
    Synthesized(Box<str>),
}

impl Origin {
    /// Whether `self` and `other` name the same origin, with their spans
    /// compared by [`Span::same_place`].
    fn same_place(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Expansion {
                    call_site,
                    definition_site,
                },
                Self::Expansion {
                    call_site: other_call,
                    definition_site: other_definition,
                },
            ) => call_site.same_place(other_call) && definition_site.same_place(other_definition),
            _ => self == other,
        }
    }
}

/// Effective visibility after compiler name resolution.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Visibility {
    /// Reachable from outside the defining crate.
    Public,
    /// Visible only within one canonical definition scope.
    Restricted(identity::Definition),
}

/// Whether a definition is free or owned by another definition/implementation.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Owner {
    /// A crate/module-level definition.
    Free,
    /// A definition owned by a canonical parent item.
    Definition(identity::Definition),
    /// A definition owned by one canonical implementation edge.
    Implementation(identity::Definition),
}

/// A complete canonical definition ledger entry.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct Definition {
    id: identity::Definition,
    display_path: Box<[Box<str>]>,
    owner: Owner,
    visibility: Visibility,
    kind: Kind,
    span: Span,
    origin: Origin,
    /// The names of a struct, enum or union's public inherent items, which
    /// a level that read none of them still knows (D1127.2).
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    inherent: Box<[Box<str>]>,
    /// A struct or enum whose own crate's trait impls that name it are all
    /// among the graph's implementations, so a trait none of them
    /// implements for it has no impl for it in its crate (D1190).
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    implementations_read: bool,
    /// The types a crate trait's own crate implements it for, read whole
    /// (D1190).
    #[serde(default, skip_serializing_if = "crate::written::none")]
    implementors: Option<Implementors>,
}

/// The types a crate trait's own crate implements it for: the nominal type
/// each of its impls' self types names through any references, sorted, and
/// whether one impl's self type is a parameter or a projection, which may
/// be any type. Every impl of the crate is counted, so a type not listed
/// has no impl of the trait in the trait's crate unless `blanket` (D1190).
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct Implementors {
    types: Box<[identity::Definition]>,
    blanket: bool,
}

impl Implementors {
    /// The types of `types`, sorted, each once, and whether an impl may be
    /// for any type.
    #[must_use]
    pub fn new(mut types: Vec<identity::Definition>, blanket: bool) -> Self {
        types.sort_unstable();
        types.dedup();
        Self {
            types: types.into_boxed_slice(),
            blanket,
        }
    }

    /// The nominal types the trait's crate implements it for, sorted.
    pub fn types(&self) -> impl ExactSizeIterator<Item = &identity::Definition> {
        self.types.iter()
    }

    /// Whether one of the crate's impls is for a parameter or a projection,
    /// which may be any type.
    #[must_use]
    pub const fn blanket(&self) -> bool {
        self.blanket
    }
}

/// A complete normal Rust definition shape.
#[allow(
    clippy::large_enum_variant,
    reason = "canonical definition shapes remain inline in the immutable proof model"
)]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Kind {
    /// A declaration retained after its compiler shape failed closed.
    Rejected {
        /// The exact operation class recoverable from the compiler declaration.
        class: RejectedClass,
        /// Stable extraction evidence for why no usable shape exists.
        reason: super::ledger::Reason,
    },
    /// A module definition.
    Module,
    /// A struct definition with exact fields and generic evidence.
    Struct {
        /// Exact constructor form, public fields, and completeness evidence.
        fields: FieldSet,
        /// Type, lifetime, const, bound, and where-clause evidence.
        generics: Generics,
    },
    /// A union definition with exact fields and generic evidence.
    Union {
        /// Exact record form, public fields, and completeness evidence.
        fields: FieldSet,
        /// Type, lifetime, const, bound, and where-clause evidence.
        generics: Generics,
    },
    /// An enum definition with variants and discriminants.
    Enum {
        /// Ordered canonical variants.
        variants: Box<[Variant]>,
        /// Whether the enum is `#[non_exhaustive]`: outside its crate a
        /// pattern covers it only with a wildcard.
        non_exhaustive: bool,
        /// Type, lifetime, const, bound, and where-clause evidence.
        generics: Generics,
    },
    /// A constant definition.
    Const {
        /// The exact compiler type.
        ty: Type,
        /// Explicit presence or absence of a constant value.
        value: Default<Const>,
    },
    /// A static definition.
    Static {
        /// The exact compiler type.
        ty: Type,
        /// Whether mutation requires unsafe Rust access.
        mutable: bool,
        /// Whether the static is thread-local.
        thread_local: bool,
    },
    /// A type alias.
    TypeAlias {
        /// The aliased type.
        ty: Type,
        /// Type, lifetime, const, bound, and where-clause evidence.
        generics: Generics,
    },
    /// A free or associated function.
    Function {
        /// The exact callable signature.
        signature: Signature,
        /// Type, lifetime, const, bound, and where-clause evidence.
        generics: Generics,
    },
    /// A trait with supertraits and associated definitions.
    Trait {
        /// Whether implementing the trait is unsafe.
        unsafe_trait: bool,
        /// Whether the trait is automatically implemented.
        auto_trait: bool,
        /// Exact semantic supertrait predicates.
        supertraits: Box<[Predicate]>,
        /// Canonical associated definition identities.
        associated: Box<[identity::Definition]>,
        /// The associated functions with a default body, which an impl
        /// may leave to the trait.
        #[serde(default, skip_serializing_if = "crate::written::empty")]
        provided: Box<[identity::Definition]>,
        /// Type, lifetime, const, bound, and where-clause evidence.
        generics: Generics,
        /// A sysroot trait's path through public modules, as rustc prints
        /// it: `core::ops::Add` of `core::ops::arith::Add`.
        #[serde(default, skip_serializing_if = "crate::written::empty")]
        visible_path: Box<[Box<str>]>,
        /// Each trait rustc elaborates as its supertrait, through the
        /// supertraits' own, by its path as rustc prints it.
        #[serde(default, skip_serializing_if = "crate::written::empty")]
        elaborated: Box<[Box<str>]>,
    },
    /// An associated type declaration or definition.
    AssociatedType {
        /// Exact semantic predicates declared on the associated type.
        bounds: Box<[Predicate]>,
        /// Explicit presence or absence of a default type.
        default: Default<Type>,
        /// Type, lifetime, const, bound, and where-clause evidence.
        generics: Generics,
    },
    /// A compiler-shipped nominal type retained as an API-relevant leaf.
    Sysroot {
        /// rustc's exact normal type classification.
        compiler_kind: Box<str>,
        /// A sysroot trait's path through public modules, as rustc prints
        /// it: `core::convert::From`. Empty for anything else.
        #[serde(default, skip_serializing_if = "crate::written::empty")]
        visible_path: Box<[Box<str>]>,
    },
    /// A `macro_rules!` macro, which Rawr expands from its source.
    MacroRules {
        /// The definition as its crate's source writes it, from
        /// `macro_rules!` through the close of its body.
        source: Box<str>,
        /// The path segment `$crate` reads as after the dependency's root.
        krate: Box<str>,
    },
}

/// Closed operation class retained for a rejected declaration.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum RejectedClass {
    /// A nominal declaration with no directly callable operation.
    Declaration,
    /// A free function.
    Function,
    /// A free constant.
    Constant,
    /// A method with an exact receiver ownership class.
    Method(MethodReceiver),
    /// An implementation- or definition-associated function.
    AssociatedFunction,
    /// An implementation- or definition-associated constant.
    AssociatedConstant,
    /// The compiler evidence did not expose a demandable operation class.
    Unavailable,
}

/// Receiver ownership retained even when the rest of a method shape is rejected.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum MethodReceiver {
    /// `self` is consumed by value.
    Owned,
    /// `self` is borrowed immutably.
    Shared,
    /// `self` is borrowed mutably.
    Mutable,
}

/// Explicit default-value evidence without optional proof fields.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Default<T> {
    /// No default exists in the compiler definition.
    Absent,
    /// The compiler proved this exact default.
    Present(T),
}

/// One API-nameable struct, union, enum-variant, or tuple field.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct Field {
    name: Box<str>,
    index: u32,
    visibility: Visibility,
    ty: Type,
    span: Span,
}

/// Closed source grammar for a struct or enum-variant constructor.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum FieldForm {
    /// Named fields enclosed in braces.
    Record,
    /// Positional fields enclosed in parentheses.
    Tuple,
    /// No payload fields and no delimiters.
    Unit,
}

/// A struct's or variant's whole field shape: every field in declared
/// order, private ones with their restricted visibility and their type
/// (D1144.1, D1193.2), and whether every field is public, which external
/// construction needs.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct FieldSet {
    form: FieldForm,
    fields: Box<[Field]>,
    public_complete: bool,
    non_exhaustive: bool,
    /// A struct's layout, as rustc gives it without generics but
    /// lifetimes.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    layout: Option<Layout>,
    /// A struct whose tail is unsized at any arguments, as bytes'
    /// `UninitSlice([MaybeUninit<u8>])`: no value of it is held by itself.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    unsized_tail: bool,
}

/// rustc's layout of a struct, as far as a cycle of body statics of it
/// needs (D865): the offsets of its pointers' address words that may hold
/// a static's address, outside any enum variant or union, and whether
/// another is inside one.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct Layout {
    size: u64,
    pointers: Box<[u64]>,
    varied: bool,
}

/// One enum variant and optional explicit discriminant.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct Variant {
    name: Box<str>,
    fields: FieldSet,
    discriminant: Default<Const>,
    span: Span,
}

/// A complete function signature.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct Signature {
    safety: Safety,
    const_function: bool,
    async_function: bool,
    abi: Box<str>,
    variadic: bool,
    binders: Box<[Binder]>,
    receiver: Receiver,
    inputs: Box<[Type]>,
    output: Type,
    /// A borrowing method's guard output, as rustc reads it.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    guard: Option<Guard>,
}

/// A borrowing method's output that is a guard: a type holding a lifetime
/// that implements `Deref`, as `RefCell::borrow_mut` and Freya's
/// `State::write` give. `target` is rustc's normalized `Deref::Target`,
/// and `mutable` whether the output is also `DerefMut`.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct Guard {
    target: Type,
    mutable: bool,
}

impl Guard {
    pub const fn new(target: Type, mutable: bool) -> Self {
        Self { target, mutable }
    }

    /// The type the guard dereferences to.
    pub const fn target(&self) -> &Type {
        &self.target
    }

    /// Whether the guard is `DerefMut`.
    pub const fn mutable(&self) -> bool {
        self.mutable
    }
}

/// Function or implementation safety.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Safety {
    /// Safe Rust may use the item.
    Safe,
    /// The item requires an unsafe obligation.
    Unsafe,
}

/// Exact receiver evidence for a function.
#[allow(
    clippy::large_enum_variant,
    reason = "receiver type evidence is an inseparable part of the canonical signature"
)]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Receiver {
    /// No receiver is present.
    None,
    /// `self` is consumed by value.
    Value {
        /// The exact self type after substitution.
        ty: Type,
    },
    /// `self` is borrowed.
    Reference {
        /// The exact binder-aware receiver lifetime.
        lifetime: Lifetime,
        /// Shared or mutable borrow.
        mutability: Mutability,
        /// The exact self type after substitution.
        ty: Type,
    },
    /// An explicit arbitrary self type such as `Pin<&mut Self>`.
    Explicit {
        /// The compiler-resolved receiver type.
        ty: Type,
    },
}

/// Shared versus mutable access.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Mutability {
    /// Shared or immutable access.
    Shared,
    /// Mutable access.
    Mutable,
}

/// Type, lifetime, const, bound, and where-predicate evidence.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct Generics {
    parameters: Box<[Parameter]>,
    predicates: Box<[Predicate]>,
}

/// One canonical generic parameter.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct Parameter {
    owner: identity::Definition,
    index: u32,
    name: Box<str>,
    kind: ParameterKind,
    /// Whether the type that declares this lifetime is covariant (or
    /// bivariant) in it, as rustc's variance says, so its value at
    /// `'static` is one at any shorter lifetime. False for other owners
    /// and parameters.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    covariant: bool,
    /// Whether a field's boxed callable of the struct or enum that declares
    /// this type parameter gives it, as `view: Box<dyn Fn(&D) -> W>` of
    /// iced's `Lazy<'a, W, D>` gives `W`. False for other owners and
    /// parameters.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    given: bool,
}

/// The closed kinds of Rust generic parameters.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum ParameterKind {
    /// A lifetime parameter with its declared outlives bounds.
    Lifetime {
        /// Declared lifetime bounds.
        bounds: Box<[Bound]>,
    },
    /// A type parameter with bounds and explicit default evidence.
    Type {
        /// Declared bounds.
        bounds: Box<[Bound]>,
        /// Explicit default evidence.
        default: Default<Type>,
    },
    /// A const parameter with its type and explicit default evidence.
    Const {
        /// The const parameter's type.
        ty: Type,
        /// Explicit default evidence.
        default: Default<Const>,
    },
}

/// One compiler-normalized where predicate.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Predicate {
    /// A type satisfies a trait or lifetime bound.
    Bound { ty: Type, bound: Bound },
    /// A projection normalizes to a compiler type.
    ProjectionEquality { projection: Type, ty: Type },
    /// One lifetime outlives another.
    LifetimeOutlives { longer: Lifetime, shorter: Lifetime },
    /// A type outlives a lifetime.
    TypeOutlives { ty: Type, lifetime: Lifetime },
    /// A const expression is evaluatable.
    ConstEvaluatable(Const),
}

/// One trait, lifetime, or marker bound.
#[allow(
    clippy::large_enum_variant,
    reason = "trait identity and substitutions form one inline canonical bound"
)]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Bound {
    /// A trait bound with exact substitutions and polarity.
    Trait {
        /// The referenced trait definition.
        trait_id: identity::Definition,
        /// Exact generic substitutions.
        arguments: Box<[Argument]>,
        /// Whether the bound is positive or negative.
        polarity: Polarity,
        /// Higher-ranked binders introduced by the bound.
        binders: Box<[Binder]>,
    },
    /// The `?Sized` relaxation.
    MaybeSized,
}

/// One closed semantic predicate attached to a trait object.
#[allow(
    clippy::large_enum_variant,
    reason = "trait-object projection evidence remains inline in the canonical model"
)]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum ObjectBound {
    /// A principal or auto-trait bound.
    Trait(Bound),
    /// An associated type binding such as `Iterator<Item = u8>`.
    ProjectionEquality {
        associated: identity::Definition,
        arguments: Box<[Argument]>,
        ty: Type,
    },
}

/// Trait and implementation polarity.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Polarity {
    /// Positive trait evidence.
    Positive,
    /// Negative trait evidence.
    Negative,
}

/// A stable higher-ranked binder identity.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct Binder {
    owner: identity::Definition,
    depth: u32,
    index: u32,
    name: Box<str>,
}

/// A binder-aware lifetime identity.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Lifetime {
    /// The static lifetime.
    Static,
    /// An early-bound generic lifetime.
    Early {
        owner: identity::Definition,
        index: u32,
    },
    /// A late-bound higher-ranked lifetime.
    Late { binder: Binder, index: u32 },
    /// An inference-erased lifetime retained explicitly by rustc.
    Erased,
}

/// A complete compiler type shape.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Type {
    /// A compiler primitive such as `u32` or `str`.
    Primitive(Box<str>),
    /// A canonical nominal definition with exact arguments.
    Definition {
        /// The referenced nominal definition.
        id: identity::Definition,
        /// Exact lifetime/type/const substitutions.
        arguments: Box<[Argument]>,
    },
    /// A type generic parameter.
    Parameter {
        owner: identity::Definition,
        index: u32,
    },
    /// The `Self` type belonging to a canonical owner.
    SelfType(identity::Definition),
    /// A tuple, including unit as the empty tuple.
    Tuple(Box<[Type]>),
    /// A slice type.
    Slice(Box<Type>),
    /// An array type and exact const length.
    Array { element: Box<Type>, length: Const },
    /// A reference type.
    Reference {
        /// The binder-aware lifetime.
        lifetime: Lifetime,
        /// Shared or mutable borrow.
        mutability: Mutability,
        /// The referenced type.
        ty: Box<Type>,
    },
    /// A raw pointer type.
    RawPointer {
        /// Const or mutable pointer.
        mutability: Mutability,
        /// The pointed-to type.
        ty: Box<Type>,
    },
    /// A bare function pointer.
    FunctionPointer(Box<Signature>),
    /// A trait object.
    TraitObject {
        /// Exact principal, auto-trait, and associated-binding evidence.
        bounds: Box<[ObjectBound]>,
        /// Object lifetime.
        lifetime: Lifetime,
    },
    /// An opaque `impl Trait` identity and its bounds.
    ImplTrait {
        /// The compiler definition owning the opaque type.
        id: identity::Definition,
        /// Exact semantic public predicates.
        bounds: Box<[Predicate]>,
        /// Exact compiler arguments captured by this opaque type.
        captures: Box<[Argument]>,
    },
    /// An associated-type projection.
    Projection {
        /// The trait whose item is projected.
        trait_id: identity::Definition,
        /// The associated type definition.
        associated: identity::Definition,
        /// Exact substitutions.
        arguments: Box<[Argument]>,
    },
    /// The never type.
    Never,
}

/// One exact generic substitution.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Argument {
    /// A lifetime argument.
    Lifetime(Lifetime),
    /// A type argument.
    Type(Type),
    /// A const argument.
    Const(Const),
}

/// Canonical constant evidence retained from rustc.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Const {
    /// A compiler-canonical literal spelling and type.
    Literal { ty: Box<str>, value: Box<str> },
    /// A const generic parameter.
    Parameter {
        owner: identity::Definition,
        index: u32,
    },
    /// An unevaluated const item with exact substitutions.
    Unevaluated {
        /// The defining const item.
        definition: identity::Definition,
        /// Exact substitutions.
        arguments: Box<[Argument]>,
    },
}

/// One canonical inherent or trait implementation edge.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct Implementation {
    key: Box<str>,
    id: identity::Definition,
    relevance: Box<[identity::Definition]>,
    trait_ref: Trait,
    self_type: Type,
    safety: Safety,
    polarity: Polarity,
    const_impl: bool,
    default_impl: bool,
    generics: Generics,
    associated: Box<[identity::Definition]>,
    span: Span,
    origin: Origin,
}

/// One completed compiler query for a selected symbolic predicate instantiated
/// at a member of the closed representable scalar universe.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct ScalarPredicateProof {
    owner: identity::Definition,
    parameter: u32,
    trait_id: identity::Definition,
    scalar: Scalar,
    outcome: ScalarPredicateOutcome,
}

/// The versioned closed scalar universe eligible for predicate proof queries.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Scalar {
    Unit,
    Bool,
    Char,
    F64,
    I64,
}

/// Exact terminal result of one completed scalar predicate query.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum ScalarPredicateOutcome {
    Absent,
    Positive {
        implementation: identity::Definition,
    },
    Unresolved,
}

/// Exact inherent-versus-trait implementation evidence.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub enum Trait {
    /// An inherent implementation.
    Inherent,
    /// A trait implementation with substitutions.
    Trait {
        /// The implemented trait.
        id: identity::Definition,
        /// Exact trait substitutions.
        arguments: Box<[Argument]>,
    },
}

impl Span {
    /// Whether `self` and `other` are the same place in the same source.
    /// A file of Rust's own library is named by the toolchain directory it
    /// was read from (`.rustup/toolchains/<name>/lib/rustlib/src/rust/..`),
    /// and two names of one toolchain (`nightly` and the dated nightly it
    /// resolves to) read the same file under different directories, so
    /// such files compare by their path below `lib/rustlib/src/rust/`.
    pub fn same_place(&self, other: &Self) -> bool {
        const LIBRARY: &str = "/lib/rustlib/src/rust/";
        fn below_library(file: &str) -> &str {
            match file.find(LIBRARY) {
                Some(index) => &file[index..],
                None => file,
            }
        }
        below_library(&self.file) == below_library(&other.file)
            && (
                self.byte_start,
                self.byte_end,
                self.line_start,
                self.column_start,
                self.line_end,
                self.column_end,
            ) == (
                other.byte_start,
                other.byte_end,
                other.line_start,
                other.column_start,
                other.line_end,
                other.column_end,
            )
    }

    pub(super) fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        retained.string(&self.file)
    }
}

impl Origin {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        match self {
            Self::Source => Some(()),
            Self::Expansion {
                call_site,
                definition_site,
            } => {
                call_site.retain(retained)?;
                definition_site.retain(retained)
            }
            Self::Synthesized(mechanism) => retained.string(mechanism),
        }
    }
}

impl Visibility {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        match self {
            Self::Public => Some(()),
            Self::Restricted(definition) => definition.retain(retained),
        }
    }
}

impl Owner {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        match self {
            Self::Free => Some(()),
            Self::Definition(definition) | Self::Implementation(definition) => {
                definition.retain(retained)
            }
        }
    }
}

impl Definition {
    pub fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        self.id.retain(retained)?;
        retained.slice(&self.display_path)?;
        for segment in &self.display_path {
            retained.string(segment)?;
        }
        self.owner.retain(retained)?;
        self.visibility.retain(retained)?;
        self.kind.retain(retained)?;
        self.span.retain(retained)?;
        retained.slice(&self.inherent)?;
        for name in &self.inherent {
            retained.string(name)?;
        }
        if let Some(implementors) = &self.implementors {
            retained.slice(&implementors.types)?;
            for ty in &implementors.types {
                ty.retain(retained)?;
            }
        }
        self.origin.retain(retained)
    }
}

impl Kind {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.category(RetainedCategory::Kind, |retained| {
            retained.node()?;
            match self {
                Self::Rejected { reason, .. } => reason.retain(retained),
                Self::Module => Some(()),
                Self::Struct { fields, generics } | Self::Union { fields, generics } => {
                    fields.retain(retained)?;
                    generics.retain(retained)
                }
                Self::Enum {
                    variants, generics, ..
                } => {
                    retained.slice(variants)?;
                    for variant in variants {
                        variant.retain(retained)?;
                    }
                    generics.retain(retained)
                }
                Self::Const { ty, value } => {
                    ty.retain(retained)?;
                    retain_default_const(value, retained)
                }
                Self::Static { ty, .. } => ty.retain(retained),
                Self::TypeAlias { ty, generics } => {
                    ty.retain(retained)?;
                    generics.retain(retained)
                }
                Self::Function {
                    signature,
                    generics,
                } => {
                    signature.retain(retained)?;
                    generics.retain(retained)
                }
                Self::Trait {
                    supertraits,
                    associated,
                    generics,
                    ..
                } => {
                    retained.slice(supertraits)?;
                    for predicate in supertraits {
                        predicate.retain(retained)?;
                    }
                    retained.slice(associated)?;
                    for definition in associated {
                        definition.retain(retained)?;
                    }
                    generics.retain(retained)
                }
                Self::AssociatedType {
                    bounds,
                    default,
                    generics,
                } => {
                    retained.slice(bounds)?;
                    for predicate in bounds {
                        predicate.retain(retained)?;
                    }
                    retain_default_type(default, retained)?;
                    generics.retain(retained)
                }
                Self::Sysroot {
                    compiler_kind,
                    visible_path,
                } => {
                    retained.string(compiler_kind)?;
                    visible_path
                        .iter()
                        .try_for_each(|segment| retained.string(segment))
                }
                Self::MacroRules { source, krate } => {
                    retained.string(source)?;
                    retained.string(krate)
                }
            }
        })
    }
}

impl Field {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        retained.string(&self.name)?;
        self.visibility.retain(retained)?;
        self.ty.retain(retained)?;
        self.span.retain(retained)
    }
}

impl FieldSet {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        retained.slice(&self.fields)?;
        for field in &self.fields {
            field.retain(retained)?;
        }
        if let Some(layout) = &self.layout {
            retained.slice(&layout.pointers)?;
        }
        Some(())
    }
}

impl Variant {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        retained.string(&self.name)?;
        self.fields.retain(retained)?;
        retain_default_const(&self.discriminant, retained)?;
        self.span.retain(retained)
    }
}

impl Signature {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        retained.string(&self.abi)?;
        retained.slice(&self.binders)?;
        for binder in &self.binders {
            binder.retain(retained)?;
        }
        self.receiver.retain(retained)?;
        retained.slice(&self.inputs)?;
        for input in &self.inputs {
            input.retain(retained)?;
        }
        self.output.retain(retained)?;
        match &self.guard {
            Some(guard) => guard.target.retain(retained),
            None => Some(()),
        }
    }
}

impl Receiver {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        match self {
            Self::None => Some(()),
            Self::Value { ty } | Self::Explicit { ty } => ty.retain(retained),
            Self::Reference { lifetime, ty, .. } => {
                lifetime.retain(retained)?;
                ty.retain(retained)
            }
        }
    }
}

impl Generics {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.category(RetainedCategory::Generic, |retained| {
            retained.node()?;
            retained.slice(&self.parameters)?;
            for parameter in &self.parameters {
                parameter.retain(retained)?;
            }
            retained.slice(&self.predicates)?;
            for predicate in &self.predicates {
                predicate.retain(retained)?;
            }
            Some(())
        })
    }
}

impl Parameter {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        self.owner.retain(retained)?;
        retained.string(&self.name)?;
        self.kind.retain(retained)
    }
}

impl ParameterKind {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        match self {
            Self::Lifetime { bounds } => retain_bounds(bounds, retained),
            Self::Type { bounds, default } => {
                retain_bounds(bounds, retained)?;
                retain_default_type(default, retained)
            }
            Self::Const { ty, default } => {
                ty.retain(retained)?;
                retain_default_const(default, retained)
            }
        }
    }
}

impl Predicate {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.category(RetainedCategory::Predicate, |retained| {
            retained.node()?;
            match self {
                Self::Bound { ty, bound } => {
                    ty.retain(retained)?;
                    bound.retain(retained)
                }
                Self::ProjectionEquality { projection, ty } => {
                    projection.retain(retained)?;
                    ty.retain(retained)
                }
                Self::LifetimeOutlives { longer, shorter } => {
                    longer.retain(retained)?;
                    shorter.retain(retained)
                }
                Self::TypeOutlives { ty, lifetime } => {
                    ty.retain(retained)?;
                    lifetime.retain(retained)
                }
                Self::ConstEvaluatable(value) => value.retain(retained),
            }
        })
    }
}

impl Bound {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.category(RetainedCategory::Predicate, |retained| {
            retained.node()?;
            match self {
                Self::Trait {
                    trait_id,
                    arguments,
                    binders,
                    ..
                } => {
                    trait_id.retain(retained)?;
                    retain_arguments(arguments, retained)?;
                    retained.slice(binders)?;
                    for binder in binders {
                        binder.retain(retained)?;
                    }
                    Some(())
                }
                Self::MaybeSized => Some(()),
            }
        })
    }
}

impl ObjectBound {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.category(RetainedCategory::Predicate, |retained| {
            retained.node()?;
            match self {
                Self::Trait(bound) => bound.retain(retained),
                Self::ProjectionEquality {
                    associated,
                    arguments,
                    ty,
                } => {
                    associated.retain(retained)?;
                    retain_arguments(arguments, retained)?;
                    ty.retain(retained)
                }
            }
        })
    }
}

impl Binder {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        self.owner.retain(retained)?;
        retained.string(&self.name)
    }
}

impl Lifetime {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        match self {
            Self::Static | Self::Erased => Some(()),
            Self::Early { owner, .. } => owner.retain(retained),
            Self::Late { binder, .. } => binder.retain(retained),
        }
    }
}

impl Type {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.category(RetainedCategory::Type, |retained| {
            retained.node()?;
            match self {
                Self::Primitive(name) => retained.string(name),
                Self::Definition { id, arguments } => {
                    id.retain(retained)?;
                    retain_arguments(arguments, retained)
                }
                Self::Parameter { owner, .. } | Self::SelfType(owner) => owner.retain(retained),
                Self::Tuple(elements) => {
                    retained.slice(elements)?;
                    for element in elements {
                        element.retain(retained)?;
                    }
                    Some(())
                }
                Self::Slice(ty) | Self::RawPointer { ty, .. } => {
                    retained.boxed::<Type>()?;
                    ty.retain(retained)
                }
                Self::Array { element, length } => {
                    retained.boxed::<Type>()?;
                    element.retain(retained)?;
                    length.retain(retained)
                }
                Self::Reference { lifetime, ty, .. } => {
                    lifetime.retain(retained)?;
                    retained.boxed::<Type>()?;
                    ty.retain(retained)
                }
                Self::FunctionPointer(signature) => {
                    retained.boxed::<Signature>()?;
                    signature.retain(retained)
                }
                Self::TraitObject { bounds, lifetime } => {
                    retained.slice(bounds)?;
                    for bound in bounds {
                        bound.retain(retained)?;
                    }
                    lifetime.retain(retained)
                }
                Self::ImplTrait {
                    id,
                    bounds,
                    captures,
                } => {
                    id.retain(retained)?;
                    retained.slice(bounds)?;
                    for predicate in bounds {
                        predicate.retain(retained)?;
                    }
                    retain_arguments(captures, retained)
                }
                Self::Projection {
                    trait_id,
                    associated,
                    arguments,
                } => {
                    trait_id.retain(retained)?;
                    associated.retain(retained)?;
                    retain_arguments(arguments, retained)
                }
                Self::Never => Some(()),
            }
        })
    }
}

impl Argument {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.category(RetainedCategory::Instantiation, |retained| {
            retained.node()?;
            match self {
                Self::Lifetime(lifetime) => lifetime.retain(retained),
                Self::Type(ty) => ty.retain(retained),
                Self::Const(value) => value.retain(retained),
            }
        })
    }
}

impl Const {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.category(RetainedCategory::Instantiation, |retained| {
            retained.node()?;
            match self {
                Self::Literal { ty, value } => {
                    retained.string(ty)?;
                    retained.string(value)
                }
                Self::Parameter { owner, .. } => owner.retain(retained),
                Self::Unevaluated {
                    definition,
                    arguments,
                } => {
                    definition.retain(retained)?;
                    retain_arguments(arguments, retained)
                }
            }
        })
    }
}

impl Implementation {
    pub fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        retained.string(&self.key)?;
        self.id.retain(retained)?;
        retained.slice(&self.relevance)?;
        for definition in &self.relevance {
            definition.retain(retained)?;
        }
        self.trait_ref.retain(retained)?;
        self.self_type.retain(retained)?;
        self.generics.retain(retained)?;
        retained.slice(&self.associated)?;
        for definition in &self.associated {
            definition.retain(retained)?;
        }
        self.span.retain(retained)?;
        self.origin.retain(retained)
    }
}

impl ScalarPredicateProof {
    pub fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        self.owner.retain(retained)?;
        self.trait_id.retain(retained)?;
        match &self.outcome {
            ScalarPredicateOutcome::Positive { implementation } => implementation.retain(retained),
            ScalarPredicateOutcome::Absent | ScalarPredicateOutcome::Unresolved => Some(()),
        }
    }
}

impl Trait {
    fn retain(&self, retained: &mut Retained) -> Option<()> {
        retained.node()?;
        match self {
            Self::Inherent => Some(()),
            Self::Trait { id, arguments } => {
                id.retain(retained)?;
                retain_arguments(arguments, retained)
            }
        }
    }
}

fn retain_arguments(arguments: &[Argument], retained: &mut Retained) -> Option<()> {
    retained.category(RetainedCategory::Instantiation, |retained| {
        retained.slice(arguments)?;
        for argument in arguments {
            argument.retain(retained)?;
        }
        Some(())
    })
}

fn retain_bounds(bounds: &[Bound], retained: &mut Retained) -> Option<()> {
    retained.slice(bounds)?;
    for bound in bounds {
        bound.retain(retained)?;
    }
    Some(())
}

fn retain_default_type(value: &Default<Type>, retained: &mut Retained) -> Option<()> {
    retained.node()?;
    match value {
        Default::Absent => Some(()),
        Default::Present(ty) => ty.retain(retained),
    }
}

fn retain_default_const(value: &Default<Const>, retained: &mut Retained) -> Option<()> {
    retained.node()?;
    match value {
        Default::Absent => Some(()),
        Default::Present(value) => value.retain(retained),
    }
}

/// A span's path as it is read: the last path read on this thread, shared,
/// when it is that path again, as the spans of one file follow one another
/// in a graph's ledgers.
fn shared_path<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<std::sync::Arc<str>, D::Error> {
    std::thread_local! {
        static LAST: std::cell::RefCell<Option<std::sync::Arc<str>>> =
            const { std::cell::RefCell::new(None) };
    }
    /// Reads a path as text, borrowed or not.
    struct Path;

    impl serde::de::Visitor<'_> for Path {
        type Value = std::sync::Arc<str>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a file's path")
        }

        fn visit_str<E: serde::de::Error>(self, path: &str) -> Result<Self::Value, E> {
            Ok(LAST.with_borrow_mut(|last| match last {
                Some(last) if **last == *path => std::sync::Arc::clone(last),
                _ => std::sync::Arc::clone(last.insert(std::sync::Arc::from(path))),
            }))
        }
    }

    deserializer.deserialize_str(Path)
}

impl Span {
    pub fn retained_bytes(&self) -> usize {
        self.file.len()
    }

    pub fn new(
        file: Box<str>,
        byte_start: u32,
        byte_end: u32,
        line_start: u32,
        column_start: u32,
        line_end: u32,
        column_end: u32,
    ) -> Self {
        Self::shared(
            file.into(),
            byte_start,
            byte_end,
            line_start,
            column_start,
            line_end,
            column_end,
        )
    }

    /// [`Self::new`] of a path other spans of the file share.
    pub fn shared(
        file: std::sync::Arc<str>,
        byte_start: u32,
        byte_end: u32,
        line_start: u32,
        column_start: u32,
        line_end: u32,
        column_end: u32,
    ) -> Self {
        Self {
            file,
            byte_start,
            byte_end,
            line_start,
            column_start,
            line_end,
            column_end,
        }
    }

    /// The compiler metadata diagnostic filename.
    pub fn file(&self) -> &str {
        &self.file
    }

    /// The half-open byte range.
    pub const fn byte_range(&self) -> std::ops::Range<u32> {
        self.byte_start..self.byte_end
    }

    /// The one-based line and zero-based column endpoints.
    pub const fn positions(&self) -> ((u32, u32), (u32, u32)) {
        (
            (self.line_start, self.column_start),
            (self.line_end, self.column_end),
        )
    }
}

impl ScalarPredicateProof {
    pub const fn new(
        owner: identity::Definition,
        parameter: u32,
        trait_id: identity::Definition,
        scalar: Scalar,
        outcome: ScalarPredicateOutcome,
    ) -> Self {
        Self {
            owner,
            parameter,
            trait_id,
            scalar,
            outcome,
        }
    }

    #[must_use]
    pub const fn owner(&self) -> &identity::Definition {
        &self.owner
    }

    #[must_use]
    pub const fn parameter(&self) -> u32 {
        self.parameter
    }

    #[must_use]
    pub const fn trait_id(&self) -> &identity::Definition {
        &self.trait_id
    }

    #[must_use]
    pub const fn scalar(&self) -> Scalar {
        self.scalar
    }

    #[must_use]
    pub const fn outcome(&self) -> &ScalarPredicateOutcome {
        &self.outcome
    }
}

impl Definition {
    /// Whether two extractions of one definition differ only in display path,
    /// which each fragment spells relative to its own selected crate.
    pub fn same_except_display_path(&self, other: &Self) -> bool {
        self.id == other.id
            && self.owner == other.owner
            && self.visibility == other.visibility
            && self.kind == other.kind
            && self.span.same_place(&other.span)
            && self.origin.same_place(&other.origin)
            && self.inherent == other.inherent
            && self.implementations_read == other.implementations_read
            && self.implementors == other.implementors
    }

    pub fn new(
        id: identity::Definition,
        display_path: Box<[Box<str>]>,
        owner: Owner,
        visibility: Visibility,
        kind: Kind,
        span: Span,
        origin: Origin,
    ) -> Self {
        Self {
            id,
            display_path,
            owner,
            visibility,
            kind,
            span,
            origin,
            inherent: Box::default(),
            implementations_read: false,
            implementors: None,
        }
    }

    /// This definition with the names of its public inherent items.
    #[must_use]
    pub fn with_inherent(mut self, inherent: Box<[Box<str>]>) -> Self {
        self.inherent = inherent;
        self
    }

    /// The names of a struct, enum or union's public inherent items,
    /// sorted: those a check knows the type has though no item of one was
    /// read.
    pub fn inherent(&self) -> &[Box<str>] {
        &self.inherent
    }

    /// This definition, whose own crate's trait impls that name it are all
    /// among the graph's implementations.
    #[must_use]
    pub fn with_implementations_read(mut self) -> Self {
        self.implementations_read = true;
        self
    }

    /// Whether every trait impl of the definition's own crate that names it
    /// is among the graph's implementations, so one the graph lacks is no
    /// impl of its crate's (D1190).
    #[must_use]
    pub const fn implementations_read(&self) -> bool {
        self.implementations_read
    }

    /// This trait definition, with the types its own crate implements it
    /// for, when they were read.
    #[must_use]
    pub fn with_implementors(mut self, implementors: Option<Implementors>) -> Self {
        self.implementors = implementors;
        self
    }

    /// The types a crate trait's own crate implements it for, or `None`
    /// when they were not read whole (D1190).
    #[must_use]
    pub const fn implementors(&self) -> Option<&Implementors> {
        self.implementors.as_ref()
    }

    /// The canonical rustc definition identity.
    pub const fn id(&self) -> &identity::Definition {
        &self.id
    }

    /// The compiler display path retained as evidence, never identity.
    pub fn display_path(&self) -> impl ExactSizeIterator<Item = &str> {
        self.display_path.iter().map(AsRef::as_ref)
    }

    /// The exact normal-build item shape.
    pub const fn kind(&self) -> &Kind {
        &self.kind
    }

    /// The item's source evidence.
    pub const fn span(&self) -> &Span {
        &self.span
    }

    /// The definition's free, item, or implementation owner.
    pub const fn owner(&self) -> &Owner {
        &self.owner
    }

    /// Effective compiler visibility.
    pub const fn visibility(&self) -> &Visibility {
        &self.visibility
    }

    /// Compiler source or expansion origin.
    pub const fn origin(&self) -> &Origin {
        &self.origin
    }

    pub fn for_each_reference(&self, references: &mut dyn FnMut(&identity::Definition)) {
        let mut reference = |candidate: &identity::Definition| {
            if candidate != &self.id {
                references(candidate);
            }
        };
        self.kind.collect_references(&mut reference);
        match &self.owner {
            Owner::Definition(owner) => reference(owner),
            Owner::Free | Owner::Implementation(_) => {}
        }
        if let Visibility::Restricted(scope) = &self.visibility {
            reference(scope);
        }
    }
}

impl Kind {
    fn collect_references(&self, references: &mut dyn FnMut(&identity::Definition)) {
        match self {
            Self::Rejected { .. } | Self::Module => {}
            Self::Struct { fields, generics } | Self::Union { fields, generics } => {
                fields
                    .fields
                    .iter()
                    .for_each(|field| field.collect_references(references));
                generics.collect_references(references);
            }
            Self::Enum {
                variants, generics, ..
            } => {
                variants
                    .iter()
                    .for_each(|variant| variant.collect_references(references));
                generics.collect_references(references);
            }
            Self::Const { ty, value } => {
                ty.collect_references(references);
                if let Default::Present(value) = value {
                    value.collect_references(references);
                }
            }
            Self::Static { ty, .. } => ty.collect_references(references),
            Self::TypeAlias { ty, generics } => {
                ty.collect_references(references);
                generics.collect_references(references);
            }
            Self::Function {
                signature,
                generics,
            } => {
                signature.collect_references(references);
                generics.collect_references(references);
            }
            Self::Trait {
                supertraits,
                associated,
                generics,
                ..
            } => {
                supertraits
                    .iter()
                    .for_each(|predicate| predicate.collect_references(references));
                associated.iter().for_each(&mut *references);
                generics.collect_references(references);
            }
            Self::AssociatedType {
                bounds,
                default,
                generics,
            } => {
                bounds
                    .iter()
                    .for_each(|predicate| predicate.collect_references(references));
                if let Default::Present(ty) = default {
                    ty.collect_references(references);
                }
                generics.collect_references(references);
            }
            Self::Sysroot { .. } | Self::MacroRules { .. } => {}
        }
    }
}

impl Field {
    pub fn new(name: Box<str>, index: u32, visibility: Visibility, ty: Type, span: Span) -> Self {
        Self {
            name,
            index,
            visibility,
            ty,
            span,
        }
    }

    fn collect_references(&self, references: &mut dyn FnMut(&identity::Definition)) {
        self.ty.collect_references(references);
    }

    /// The source field name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The compiler field index.
    pub const fn index(&self) -> u32 {
        self.index
    }

    /// Effective compiler visibility.
    pub const fn visibility(&self) -> &Visibility {
        &self.visibility
    }

    /// The exact compiler field type.
    pub const fn ty(&self) -> &Type {
        &self.ty
    }

    /// The compiler metadata diagnostic position.
    pub const fn span(&self) -> &Span {
        &self.span
    }
}

impl FieldSet {
    /// The field set of `fields`, every field in declared order, where
    /// `public_complete` says that each is public.
    pub fn new(
        form: FieldForm,
        fields: Box<[Field]>,
        public_complete: bool,
        non_exhaustive: bool,
    ) -> Self {
        Self {
            form,
            fields,
            public_complete,
            non_exhaustive,
            layout: None,
            unsized_tail: false,
        }
    }

    /// The field set of a struct whose tail is unsized when `unsized_tail`.
    pub const fn with_unsized(mut self, unsized_tail: bool) -> Self {
        self.unsized_tail = unsized_tail;
        self
    }

    /// Whether the struct's tail is unsized at any arguments.
    pub const fn is_unsized(&self) -> bool {
        self.unsized_tail
    }

    /// The field set of a struct rustc lays out as `layout`.
    pub fn with_layout(mut self, layout: Option<Layout>) -> Self {
        self.layout = layout;
        self
    }

    /// The struct's layout, when rustc gives one without generics but
    /// lifetimes.
    pub const fn layout(&self) -> Option<&Layout> {
        self.layout.as_ref()
    }

    /// Exact record, tuple, or unit constructor grammar.
    pub const fn form(&self) -> FieldForm {
        self.form
    }

    /// Every field in declared order, public and private, each with its
    /// visibility: the shape a place projects (D1193.2).
    pub const fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// The public fields, in declared order.
    pub fn public_fields(&self) -> impl Iterator<Item = &Field> + Clone {
        self.fields
            .iter()
            .filter(|field| matches!(field.visibility, Visibility::Public))
    }

    /// Whether the public fields are the complete physical field set.
    pub const fn public_complete(&self) -> bool {
        self.public_complete
    }

    /// Whether Rust forbids external exhaustive construction.
    pub const fn non_exhaustive(&self) -> bool {
        self.non_exhaustive
    }
}

impl Layout {
    pub const fn new(size: u64, pointers: Box<[u64]>, varied: bool) -> Self {
        Self {
            size,
            pointers,
            varied,
        }
    }

    /// The struct's size in bytes.
    pub const fn size(&self) -> u64 {
        self.size
    }

    /// The offsets of its pointer words outside any enum variant or union.
    pub const fn pointers(&self) -> &[u64] {
        &self.pointers
    }

    /// Whether a pointer that may hold a static's address is inside an
    /// enum variant or a union.
    pub const fn varied(&self) -> bool {
        self.varied
    }
}

impl Variant {
    pub fn new(name: Box<str>, fields: FieldSet, discriminant: Default<Const>, span: Span) -> Self {
        Self {
            name,
            fields,
            discriminant,
            span,
        }
    }

    fn collect_references(&self, references: &mut dyn FnMut(&identity::Definition)) {
        self.fields
            .fields
            .iter()
            .for_each(|field| field.collect_references(references));
        if let Default::Present(value) = &self.discriminant {
            value.collect_references(references);
        }
    }

    /// The source variant name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Ordered variant fields.
    pub fn fields(&self) -> impl ExactSizeIterator<Item = &Field> {
        self.fields.fields.iter()
    }

    /// Exact constructor form and public-completeness evidence.
    pub const fn field_set(&self) -> &FieldSet {
        &self.fields
    }

    /// Explicit compiler discriminant evidence.
    pub const fn discriminant(&self) -> &Default<Const> {
        &self.discriminant
    }

    /// The compiler metadata diagnostic position.
    pub const fn span(&self) -> &Span {
        &self.span
    }
}

impl Signature {
    #[allow(
        clippy::too_many_arguments,
        reason = "the proof-bundle constructor requires every closed signature field at once"
    )]
    pub fn new(
        safety: Safety,
        const_function: bool,
        async_function: bool,
        abi: Box<str>,
        variadic: bool,
        binders: Box<[Binder]>,
        receiver: Receiver,
        inputs: Box<[Type]>,
        output: Type,
    ) -> Self {
        Self {
            safety,
            const_function,
            async_function,
            abi,
            variadic,
            binders,
            receiver,
            inputs,
            output,
            guard: None,
        }
    }

    /// The signature with `guard` as its output's guard evidence.
    #[must_use]
    pub fn with_guard(mut self, guard: Option<Guard>) -> Self {
        self.guard = guard;
        self
    }

    /// The signature with `binders` as its own late-bound lifetimes.
    #[must_use]
    pub fn with_binders(mut self, binders: Box<[Binder]>) -> Self {
        self.binders = binders;
        self
    }

    fn collect_references(&self, references: &mut dyn FnMut(&identity::Definition)) {
        match &self.receiver {
            Receiver::None => {}
            Receiver::Value { ty } | Receiver::Reference { ty, .. } | Receiver::Explicit { ty } => {
                ty.collect_references(references)
            }
        }
        self.inputs
            .iter()
            .for_each(|ty| ty.collect_references(references));
        self.output.collect_references(references);
        if let Some(guard) = &self.guard {
            guard.target.collect_references(references);
        }
    }

    /// Safe or unsafe callable evidence.
    pub const fn safety(&self) -> Safety {
        self.safety
    }

    /// Whether this is a `const fn`.
    pub const fn const_function(&self) -> bool {
        self.const_function
    }

    /// Whether this is an `async fn` before return-type normalization.
    pub const fn async_function(&self) -> bool {
        self.async_function
    }

    /// The exact compiler ABI spelling.
    pub fn abi(&self) -> &str {
        &self.abi
    }

    /// Whether the function is variadic.
    pub const fn variadic(&self) -> bool {
        self.variadic
    }

    /// Ordered higher-ranked binders.
    pub fn binders(&self) -> impl ExactSizeIterator<Item = &Binder> {
        self.binders.iter()
    }

    /// Exact receiver evidence.
    pub const fn receiver(&self) -> &Receiver {
        &self.receiver
    }

    /// Ordered input types.
    pub fn inputs(&self) -> impl ExactSizeIterator<Item = &Type> {
        self.inputs.iter()
    }

    /// The exact output type.
    pub const fn output(&self) -> &Type {
        &self.output
    }

    /// The output's guard evidence, for a borrowing method whose output
    /// dereferences to a type.
    pub const fn guard(&self) -> Option<&Guard> {
        self.guard.as_ref()
    }
}

impl Generics {
    pub fn new(parameters: Box<[Parameter]>, predicates: Box<[Predicate]>) -> Self {
        Self {
            parameters,
            predicates,
        }
    }

    fn collect_references(&self, references: &mut dyn FnMut(&identity::Definition)) {
        self.parameters
            .iter()
            .for_each(|parameter| parameter.collect_references(references));
        self.predicates
            .iter()
            .for_each(|predicate| predicate.collect_references(references));
    }

    /// Ordered lifetime, type, and const parameters.
    pub fn parameters(&self) -> impl ExactSizeIterator<Item = &Parameter> {
        self.parameters.iter()
    }

    /// Canonically ordered where predicates.
    pub fn predicates(&self) -> impl ExactSizeIterator<Item = &Predicate> {
        self.predicates.iter()
    }

    /// Join exact parent-implementation and item-owned generics in rustc index
    /// order for one associated invocation template.
    // Plain `pub` since the vocabulary left the model's crate; its callers
    // read only whether the join failed, so the unit error moved as it was.
    #[allow(clippy::result_unit_err)]
    pub fn inherited(parent: &Self, item: &Self) -> Result<Self, ()> {
        let parameter_count = parent
            .parameters
            .len()
            .checked_add(item.parameters.len())
            .ok_or(())?;
        let predicate_count = parent
            .predicates
            .len()
            .checked_add(item.predicates.len())
            .ok_or(())?;
        let mut parameters = Vec::new();
        parameters
            .try_reserve_exact(parameter_count)
            .map_err(|_| ())?;
        parameters.extend(parent.parameters.iter().cloned());
        parameters.extend(item.parameters.iter().cloned());
        if parameters
            .windows(2)
            .any(|pair| pair[0].index() >= pair[1].index())
        {
            return Err(());
        }
        let mut predicates = Vec::new();
        predicates
            .try_reserve_exact(predicate_count)
            .map_err(|_| ())?;
        predicates.extend(parent.predicates.iter().cloned());
        predicates.extend(item.predicates.iter().cloned());
        Ok(Self::new(
            parameters.into_boxed_slice(),
            predicates.into_boxed_slice(),
        ))
    }
}

impl Parameter {
    /// The parameter, with whether its type is covariant in it.
    #[must_use]
    pub const fn with_covariant(mut self, covariant: bool) -> Self {
        self.covariant = covariant;
        self
    }

    /// Whether the type that declares this lifetime is covariant in it.
    #[must_use]
    pub const fn covariant(&self) -> bool {
        self.covariant
    }

    /// The parameter, with whether a field's boxed callable of its type
    /// gives it.
    #[must_use]
    pub const fn with_given(mut self, given: bool) -> Self {
        self.given = given;
        self
    }

    /// Whether a field's boxed callable of the type that declares this
    /// type parameter gives it.
    #[must_use]
    pub const fn given(&self) -> bool {
        self.given
    }

    pub fn new(
        owner: identity::Definition,
        index: u32,
        name: Box<str>,
        kind: ParameterKind,
    ) -> Self {
        Self {
            owner,
            index,
            name,
            kind,
            covariant: false,
            given: false,
        }
    }

    fn collect_references(&self, references: &mut dyn FnMut(&identity::Definition)) {
        match &self.kind {
            ParameterKind::Lifetime { bounds } => bounds
                .iter()
                .for_each(|bound| bound.collect_references(references)),
            ParameterKind::Type { bounds, default } => {
                bounds
                    .iter()
                    .for_each(|bound| bound.collect_references(references));
                if let Default::Present(ty) = default {
                    ty.collect_references(references);
                }
            }
            ParameterKind::Const { ty, default } => {
                ty.collect_references(references);
                if let Default::Present(value) = default {
                    value.collect_references(references);
                }
            }
        }
    }

    /// The canonical definition owning this parameter.
    pub const fn owner(&self) -> &identity::Definition {
        &self.owner
    }

    /// The compiler generic index.
    pub const fn index(&self) -> u32 {
        self.index
    }

    /// The source parameter name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Lifetime, type, or const parameter evidence.
    pub const fn kind(&self) -> &ParameterKind {
        &self.kind
    }
}

impl Predicate {
    fn collect_references(&self, references: &mut dyn FnMut(&identity::Definition)) {
        match self {
            Self::Bound { ty, bound } => {
                ty.collect_references(references);
                bound.collect_references(references);
            }
            Self::ProjectionEquality { projection, ty } => {
                projection.collect_references(references);
                ty.collect_references(references);
            }
            Self::LifetimeOutlives { longer, shorter } => {
                longer.collect_references(references);
                shorter.collect_references(references);
            }
            Self::TypeOutlives { ty, lifetime } => {
                ty.collect_references(references);
                lifetime.collect_references(references);
            }
            Self::ConstEvaluatable(value) => value.collect_references(references),
        }
    }
}

impl Bound {
    fn collect_references(&self, references: &mut dyn FnMut(&identity::Definition)) {
        match self {
            Self::Trait {
                trait_id,
                arguments,
                ..
            } => {
                references(trait_id);
                arguments
                    .iter()
                    .for_each(|argument| argument.collect_references(references));
            }
            Self::MaybeSized => {}
        }
    }
}

impl ObjectBound {
    fn collect_references(&self, references: &mut dyn FnMut(&identity::Definition)) {
        match self {
            Self::Trait(bound) => bound.collect_references(references),
            Self::ProjectionEquality {
                associated,
                arguments,
                ty,
            } => {
                references(associated);
                arguments
                    .iter()
                    .for_each(|argument| argument.collect_references(references));
                ty.collect_references(references);
            }
        }
    }
}

impl Lifetime {
    fn collect_references(&self, _references: &mut dyn FnMut(&identity::Definition)) {
        match self {
            Self::Static | Self::Erased => {}
            Self::Early { .. } | Self::Late { .. } => {}
        }
    }
}

impl Binder {
    /// The canonical definition owning this binder.
    pub const fn owner(&self) -> &identity::Definition {
        &self.owner
    }

    /// The higher-ranked binder depth.
    pub const fn depth(&self) -> u32 {
        self.depth
    }

    /// The binder-local compiler index.
    pub const fn index(&self) -> u32 {
        self.index
    }

    /// The source binder name.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Type {
    fn collect_references(&self, references: &mut dyn FnMut(&identity::Definition)) {
        match self {
            Self::Primitive(_) | Self::Never => {}
            Self::Definition { id, arguments } => {
                references(id);
                arguments
                    .iter()
                    .for_each(|argument| argument.collect_references(references));
            }
            Self::Parameter { .. } | Self::SelfType(_) => {}
            Self::Tuple(types) => types
                .iter()
                .for_each(|ty| ty.collect_references(references)),
            Self::Slice(ty) => ty.collect_references(references),
            Self::Array { element, length } => {
                element.collect_references(references);
                length.collect_references(references);
            }
            Self::Reference { lifetime, ty, .. } => {
                lifetime.collect_references(references);
                ty.collect_references(references);
            }
            Self::RawPointer { ty, .. } => ty.collect_references(references),
            Self::FunctionPointer(signature) => signature.collect_references(references),
            Self::TraitObject { bounds, lifetime } => {
                bounds
                    .iter()
                    .for_each(|bound| bound.collect_references(references));
                lifetime.collect_references(references);
            }
            Self::ImplTrait {
                bounds, captures, ..
            } => {
                bounds
                    .iter()
                    .for_each(|predicate| predicate.collect_references(references));
                captures
                    .iter()
                    .for_each(|argument| argument.collect_references(references));
            }
            Self::Projection {
                trait_id,
                associated,
                arguments,
            } => {
                references(trait_id);
                references(associated);
                arguments
                    .iter()
                    .for_each(|argument| argument.collect_references(references));
            }
        }
    }
}

impl Argument {
    fn collect_references(&self, references: &mut dyn FnMut(&identity::Definition)) {
        match self {
            Self::Lifetime(lifetime) => lifetime.collect_references(references),
            Self::Type(ty) => ty.collect_references(references),
            Self::Const(value) => value.collect_references(references),
        }
    }
}

impl Const {
    fn collect_references(&self, references: &mut dyn FnMut(&identity::Definition)) {
        match self {
            Self::Literal { .. } => {}
            Self::Parameter { .. } => {}
            Self::Unevaluated {
                definition,
                arguments,
            } => {
                references(definition);
                arguments
                    .iter()
                    .for_each(|argument| argument.collect_references(references));
            }
        }
    }
}

impl Implementation {
    #[allow(
        clippy::too_many_arguments,
        reason = "the proof-bundle constructor requires every canonical implementation field"
    )]
    pub fn new(
        key: Box<str>,
        id: identity::Definition,
        relevance: Box<[identity::Definition]>,
        trait_ref: Trait,
        self_type: Type,
        safety: Safety,
        polarity: Polarity,
        const_impl: bool,
        default_impl: bool,
        generics: Generics,
        associated: Box<[identity::Definition]>,
        span: Span,
        origin: Origin,
    ) -> Self {
        Self {
            key,
            id,
            relevance,
            trait_ref,
            self_type,
            safety,
            polarity,
            const_impl,
            default_impl,
            generics,
            associated,
            span,
            origin,
        }
    }

    /// Whether two observations describe the same immutable rustc
    /// implementation. Relevance and demanded associated identities are
    /// intentionally excluded because independent fragments prove subsets of
    /// those two canonical sets.
    pub fn same_structure(&self, other: &Self) -> bool {
        self.key == other.key
            && self.id == other.id
            && self.trait_ref == other.trait_ref
            && self.self_type == other.self_type
            && self.safety == other.safety
            && self.polarity == other.polarity
            && self.const_impl == other.const_impl
            && self.default_impl == other.default_impl
            && self.generics == other.generics
            && self.span.same_place(&other.span)
            && self.origin.same_place(&other.origin)
    }

    /// Consume the set-valued evidence from another structurally identical
    /// observation into this canonical implementation owner.
    pub fn join_evidence<E>(
        &mut self,
        other: &mut Self,
        mut reserve: impl FnMut(&mut Vec<identity::Definition>, usize) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut relevance = std::mem::take(&mut self.relevance).into_vec();
        let mut incoming_relevance = std::mem::take(&mut other.relevance).into_vec();
        reserve(&mut relevance, incoming_relevance.len())?;
        relevance.append(&mut incoming_relevance);
        relevance.sort_unstable();
        relevance.dedup();

        let mut associated = std::mem::take(&mut self.associated).into_vec();
        let mut incoming_associated = std::mem::take(&mut other.associated).into_vec();
        reserve(&mut associated, incoming_associated.len())?;
        associated.append(&mut incoming_associated);
        associated.sort_unstable();
        associated.dedup();

        self.relevance = relevance.into_boxed_slice();
        self.associated = associated.into_boxed_slice();
        Ok(())
    }

    /// The canonical rustc-derived implementation identity.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The compiler definition identity of the implementation itself.
    pub const fn id(&self) -> &identity::Definition {
        &self.id
    }

    /// Complete sorted semantic endpoints through which this implementation is relevant.
    pub fn relevance(&self) -> impl ExactSizeIterator<Item = &identity::Definition> {
        self.relevance.iter()
    }

    /// Inherent or exact trait-reference evidence.
    pub const fn trait_ref(&self) -> &Trait {
        &self.trait_ref
    }

    /// The exact implemented self type.
    pub const fn self_type(&self) -> &Type {
        &self.self_type
    }

    /// Safe or unsafe implementation evidence.
    pub const fn safety(&self) -> Safety {
        self.safety
    }

    /// Positive or negative implementation polarity.
    pub const fn polarity(&self) -> Polarity {
        self.polarity
    }

    /// Whether this is a const-trait implementation.
    pub const fn const_impl(&self) -> bool {
        self.const_impl
    }

    /// Whether specialization marks this implementation as default.
    pub const fn default_impl(&self) -> bool {
        self.default_impl
    }

    /// Exact implementation generics and predicates.
    pub const fn generics(&self) -> &Generics {
        &self.generics
    }

    /// Canonical associated definition identities.
    pub fn associated(&self) -> impl ExactSizeIterator<Item = &identity::Definition> {
        self.associated.iter()
    }

    pub const fn associated_slice(&self) -> &[identity::Definition] {
        &self.associated
    }

    pub fn retains_associated_owner(&self, definition: &Definition) -> bool {
        match definition.owner() {
            Owner::Implementation(owner) => owner == self.id(),
            Owner::Definition(owner) => {
                matches!(self.trait_ref(), Trait::Trait { id, .. } if id == owner)
            }
            Owner::Free => false,
        }
    }

    /// The compiler metadata diagnostic position.
    pub const fn span(&self) -> &Span {
        &self.span
    }

    /// Source, expansion, or compiler-synthesized implementation provenance.
    pub const fn origin(&self) -> &Origin {
        &self.origin
    }

    pub fn for_each_reference(&self, references: &mut dyn FnMut(&identity::Definition)) {
        if let Trait::Trait { id, arguments } = &self.trait_ref {
            references(id);
            arguments
                .iter()
                .for_each(|argument| argument.collect_references(references));
        }
        self.self_type.collect_references(references);
        self.generics.collect_references(references);
        self.associated.iter().for_each(references);
    }
}

impl Binder {
    pub fn new(owner: identity::Definition, depth: u32, index: u32, name: Box<str>) -> Self {
        Self {
            owner,
            depth,
            index,
            name,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Span;

    fn at(file: &str) -> Span {
        Span::new(file.into(), 15704, 15800, 436, 0, 436, 96)
    }

    #[test]
    fn a_library_file_is_one_place_under_two_names_of_its_toolchain() {
        let dated = at("/home/.rustup/toolchains/nightly-2026-07-11-aarch64-apple-darwin/lib/rustlib/src/rust/library/alloc/src/vec/mod.rs");
        let channel = at("/home/.rustup/toolchains/nightly-aarch64-apple-darwin/lib/rustlib/src/rust/library/alloc/src/vec/mod.rs");
        assert!(
            dated.same_place(&channel),
            "one std file read through two toolchain names"
        );
        assert_ne!(
            dated, channel,
            "the spans keep the path they were read from"
        );
        let other = at("/home/.rustup/toolchains/nightly-aarch64-apple-darwin/lib/rustlib/src/rust/library/alloc/src/vec/into_iter.rs");
        assert!(!dated.same_place(&other), "another file is another place");
        assert!(
            !at("/src/a.rs").same_place(&at("/src/b.rs")),
            "files outside the library compare whole"
        );
    }
}
