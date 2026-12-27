//! Resolved, deliberately non-executable item shells.

use rawr_runtime::resolved;
use rawr_runtime::{item, type_def, Span};

/// A generic trait's name and its type arguments: `(Convert, [i64])` of
/// `Convert<i64>`.
pub type TraitArgument = (rawr_runtime::ImmutableString, Box<[resolved::Type]>);

/// An associated type equality of a bound, as `(trait, name, type)`:
/// `(Iterator, Item, Self::For)` of `Iterator<Item = Self::For>`.
pub type Equality = (
    rawr_runtime::ImmutableString,
    rawr_runtime::item::Name,
    resolved::Type,
);

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Shell {
    pub id: item::Id,
    pub source: rawr_runtime::program::source::Id,
    pub key: Option<item::Key>,
    pub span: Span,
    pub kind: Kind,
    /// The declarations of the facade traits the item names through its
    /// scope (`use iced::widget::Component;`, `component::Component`).
    pub facades: Box<[rawr_runtime::ImmutableString]>,
}

impl Shell {
    /// The block the item is declared in, or `None` for a module's item.
    pub const fn scope(&self) -> Option<Span> {
        match &self.kind {
            Kind::Use(item) => item.header.scope,
            Kind::Struct(item) => item.header.scope,
            Kind::Enum(item) => item.header.scope,
            Kind::Impl(item) => item.header.scope,
            Kind::Trait(item) => item.header.scope,
            Kind::Function(item) => item.header.scope,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Kind {
    Use(Use),
    Struct(Struct),
    Enum(Enum),
    Impl(Impl),
    Trait(Trait),
    Function(Function),
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Use {
    pub header: rawr_runtime::item::Header,
    pub bindings: Box<[Binding]>,
    /// The crate traits the import puts in scope, by the names the
    /// lowering knows them by: one it names, renames, names `as _` or
    /// reaches through a glob. A trait's methods are callable only where
    /// the trait is in scope.
    pub traits: Box<[rawr_runtime::ImmutableString]>,
    pub span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Binding {
    pub name: rawr_runtime::item::Name,
    pub qualified: rawr_runtime::ImmutableString,
    pub target: Import,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Import {
    Module,
    ModuleItem {
        definitions: Box<[rawr_runtime::host::item::Definition]>,
        owner: Option<rawr_runtime::host::facade::Dependency>,
    },
    ScriptType {
        definition: type_def::Id,
        identity: type_def::Identity,
    },
    ScriptItem {
        key: item::Key,
    },
    Type {
        definition: rawr_runtime::host::type_def::Definition,
        owner: Option<rawr_runtime::host::facade::Dependency>,
    },
    Item {
        definitions: Box<[rawr_runtime::host::item::Definition]>,
        owner: Option<rawr_runtime::host::facade::Dependency>,
    },
    /// A type alias, which the importing module's types name.
    Alias,
    /// A variant of a crate enum, as `use Shape::Circle;` or one name of
    /// `use Shape::*;` binds it: the name is the variant in patterns and
    /// expressions.
    Variant {
        definition: type_def::Id,
        identity: type_def::Identity,
    },
    /// A variant of `std::cmp::Ordering`: `use std::cmp::Ordering::*;`.
    OrderingVariant,
    /// A variant of a Rust crate's enum, as `use iced::Alignment::Center;`
    /// or the re-exported `use iced::Center;` binds it: `owner` is the
    /// enum's path, as its facade spells it.
    HostVariant {
        owner: rawr_runtime::ImmutableString,
    },
    /// A crate's derive macro and nothing else at its path, as serde's
    /// `Deserialize` when the program names no trait of that name: only a
    /// `#[derive(..)]` reads the name.
    Derive,
    /// A dependency's function-like macro the crates' facades hold no item
    /// at, as `use rust_decimal_macros::dec;` binds a proc macro: a call by
    /// the name is rustc's to expand (#2149).
    CrateMacro,
    /// A crate's generic function the crates' facades hold no item at,
    /// which the crates' index names (D1186.2): no build holds native code
    /// for it, so every call of it runs from its source.
    CrateSource,
}

/// The Rust namespace a name is bound in. A module, a type or a trait is
/// in the type namespace and a function in the value namespace, so a
/// module `badge` and a function `badge` are two names, as rustc binds
/// `use badge::{self, badge};`. A variant, a module with a function of its
/// name, or a declaration whose kind the import table doesn't keep, is in
/// both. A crate's macro is in the macro namespace, apart from both.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Namespace {
    Type,
    Value,
    Both,
    Macro,
}

impl Namespace {
    /// The namespace as rustc names it: `type`, `value` or `macro`.
    pub const fn noun(self) -> &'static str {
        match self {
            Self::Type | Self::Both => "type",
            Self::Value => "value",
            Self::Macro => "macro",
        }
    }

    /// The namespaces this one covers, each `Type` or `Value`.
    pub const fn sides(self) -> &'static [Self] {
        match self {
            Self::Type => &[Self::Type],
            Self::Value => &[Self::Value],
            Self::Both => &[Self::Type, Self::Value],
            Self::Macro => &[Self::Macro],
        }
    }
}

impl Import {
    /// What the import of `qualified` binds in `side`, one of its
    /// namespaces, as rustc's E0252 names it: a `module`, a `trait` or a
    /// `type`, a `value` or a `macro`. A std path binds as a module here,
    /// and std says what it names.
    pub fn kind(&self, side: Namespace, qualified: &str) -> &'static str {
        match (side, self) {
            (Namespace::Type, Self::Module) => {
                match rawr_runtime::std_table::path(
                    qualified,
                    rawr_runtime::std_table::Namespace::Type,
                )
                .map(|found| found.kind)
                {
                    None | Some("mod") => "module",
                    Some("trait") => "trait",
                    Some(_) => "type",
                }
            }
            (side, _) => side.noun(),
        }
    }

    /// The namespace the import binds its name in. A crate's item that is
    /// a macro alone, as `pub use crate::text_macro as text;` re-exports a
    /// `macro_rules!`, is in the macro namespace, beside a function of its
    /// name, as rustc binds it.
    pub fn namespace(&self) -> Namespace {
        match self {
            Self::Item { definitions, .. }
                if !definitions.is_empty()
                    && definitions
                        .iter()
                        .all(|definition| definition.kind().is_macro()) =>
            {
                Namespace::Macro
            }
            Self::Module | Self::ScriptType { .. } | Self::Type { .. } | Self::Alias => {
                Namespace::Type
            }
            // A derive macro is in the macro namespace, beside a type of its
            // name, as thiserror's `Error` is beside a crate's own `Error`
            // enum (#2904).
            Self::Derive => Namespace::Macro,
            Self::ScriptItem { .. } | Self::Item { .. } | Self::CrateSource => Namespace::Value,
            Self::ModuleItem { .. }
            | Self::Variant { .. }
            | Self::OrderingVariant
            | Self::HostVariant { .. } => Namespace::Both,
            Self::CrateMacro => Namespace::Macro,
        }
    }
}

impl Binding {
    /// One binding for a module and the function of its name, which two
    /// imports bound in their own namespaces: a crate's module and item
    /// read as the module item `use widget::text` binds, whose paths go
    /// through the module. A script function is known by its key, so the
    /// module's binding stands for the name.
    pub fn join(self, other: Self) -> Self {
        let (module, value) = match (&self.target, &other.target) {
            (Import::Module, _) => (self, other),
            (_, Import::Module) => (other, self),
            _ => return other,
        };
        match value.target {
            Import::Item { definitions, owner } => Self {
                target: Import::ModuleItem { definitions, owner },
                ..module
            },
            _ => module,
        }
    }
}

/// A generic type parameter and its bounds: built-in derivable traits as
/// capabilities, user traits by name.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Generic {
    pub name: rawr_runtime::item::Name,
    pub bounds: rawr_runtime::capability::Set,
    /// Where each of `bounds` is written, as rustc's "required by this
    /// bound" marks it: `Display` of `T: Display`.
    pub written: Box<[(rawr_runtime::capability::Kind, rawr_runtime::Span)]>,
    pub traits: Box<[rawr_runtime::item::Name]>,
    /// Where each of `traits` the program writes is written, its path
    /// whole, as rustc's "required by this bound" marks it: `io::Write`
    /// of `W: io::Write`. A trait's name in `traits` is its last segment.
    pub written_traits: Box<[(rawr_runtime::ImmutableString, Span)]>,
    /// Associated type equalities of the bounds: `Output = i64` of
    /// `T: Shape<Output = i64>`.
    /// Each is `(trait, name, type)`: `(Shape, Output, i64)`.
    pub projections: Box<
        [(
            rawr_runtime::item::Name,
            rawr_runtime::item::Name,
            resolved::Type,
        )],
    >,
    /// The type arguments of each generic trait among `traits`: `i64` of
    /// `T: Convert<i64>`, as `(trait, arguments)`.
    pub trait_arguments: Box<[TraitArgument]>,
    /// A trait parameter's default type: `Self` of `trait Add<Rhs = Self>`.
    pub default: Option<resolved::Type>,
    /// The function's signature names this parameter inside a host type
    /// (`Element<'static, Message>`). The function then takes the
    /// parameter's runtime type as a hidden witness, which its host
    /// operations instantiate their proofs with.
    pub host: bool,
    /// Each bound naming a dependency's trait, as the opaque type `impl
    /// Trait<..>` is (`impl iced::Widget<Message>`). rawr compiles the
    /// function per instantiation (D629), and the trait's defaults and the
    /// crate's impls fix what a caller's type leaves open (D604).
    pub crate_bounds: Box<[resolved::Type]>,
    /// The path of each crate trait a bound names, as
    /// `iced::widget::container::Catalog` of `Theme: Catalog`, whose
    /// associated types the parameter's projections may name
    /// (`Theme::Class<'a>`).
    #[cfg_attr(feature = "rust-import", serde(default))]
    pub native_traits: Box<[rawr_runtime::ImmutableString]>,
    /// An argument-position `impl Trait`, which a turbofish doesn't name.
    pub lifted: bool,
    /// A const parameter's value type: `usize` of `const N: usize`. Its
    /// argument is a value (`Ty::Const`), which the item takes as its
    /// hidden witness and its body reads as `N`.
    pub constant: Option<resolved::Type>,
    /// The type a function's `where` bound on a type other than its
    /// parameters bounds (`Vec<T>` of `where Vec<T>: Debug`), which this
    /// lifted parameter is: a call checks the bounds of the type, and the
    /// body assumes them.
    pub fixed: Option<resolved::Type>,
    /// The default of each position a function's signature writes this
    /// parameter bare at, read through the alias declaring it there, as
    /// `Theme` of `fn text<'a, Theme>(..) -> Text<'a, Theme>` takes
    /// `crate::Theme` from iced_widget's `type Text<'a, Theme =
    /// crate::Theme, ..>` (D1121.8). A default may name another parameter.
    #[cfg_attr(feature = "rust-import", serde(default))]
    pub position_defaults: Box<[resolved::Type]>,
}

impl Generic {
    /// Where the bound `name` of `traits` is written, its path whole.
    pub fn trait_bound(&self, name: &item::Name) -> Span {
        self.written_traits
            .iter()
            .find(|(written, _)| *written == name.text)
            .map_or(name.span, |(_, bound)| *bound)
    }
}

/// A trait declaration. `Self` in its signatures is the generic parameter
/// `Self`; provided functions keep their default bodies, which each impl
/// that does not override them receives as its own method.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Trait {
    pub header: rawr_runtime::item::Header,
    pub name: rawr_runtime::item::Name,
    pub functions: Box<[Function]>,
    pub provided: Box<[bool]>,
    /// Associated types each impl names: `type Output;`.
    pub associated: Box<[rawr_runtime::item::Name]>,
    /// The bounds of each of `associated` (`type Output: Clone + Shape;`):
    /// its capabilities and user traits.
    pub associated_bounds: Box<
        [(
            rawr_runtime::capability::Set,
            Box<[rawr_runtime::item::Name]>,
        )],
    >,
    /// The type arguments of each generic trait among each of
    /// `associated_bounds`, in this trait's parameters and `Self`:
    /// `String` of `type Item: Into<String>;`.
    pub associated_bound_arguments: Box<[Box<[TraitArgument]>]>,
    /// The associated type equalities among each of `associated_bounds`,
    /// in this trait's parameters and `Self`: `(Iterator, Item, Self::For)`
    /// of `type Fore: Iterator<Item = Self::For>;`, as `(trait, name,
    /// type)`.
    pub associated_equalities: Box<[Box<[Equality]>]>,
    /// Supertraits (`trait Named: Shape + Clone`): their capabilities and
    /// user traits. Every impl of this trait needs them, and a bound by it
    /// implies them.
    pub supertraits: (
        rawr_runtime::capability::Set,
        Box<[rawr_runtime::item::Name]>,
    ),
    /// The type arguments of each generic trait among `supertraits`, in
    /// this trait's parameters and `Self`: `T` of `trait Both<T>:
    /// Convert<T>`, `Self` of `trait Ord2: PartialOrd2<Self>`; made
    /// transitive and substituted by elaboration.
    pub supertrait_arguments: Box<[TraitArgument]>,
    /// `trait Space: Sized`: `dyn Space` is not a type (E0038).
    pub sized: bool,
    /// The impls of this trait for references (`impl<T: For + Copy> For
    /// for &T`) whose every item forwards to the referent's impl
    /// (`super::forward`): a reference has its referent's impl.
    pub reference_forwards: Box<[ReferenceForward]>,
    /// The trait's own type parameters: `T` of `trait Convert<T>`.
    pub generics: Box<[Generic]>,
    /// How many lifetime parameters the trait declares: one of `trait
    /// IntoView<'a, Message>`, which rustc writes `'_` in a bound's
    /// name.
    pub lifetimes: usize,
    /// The declaration of a facade trait (iced's `canvas::Program`), whose
    /// text its default bodies span.
    pub declaration: Option<rawr_runtime::ImmutableString>,
    /// A std trait's definition, `core::str::traits::FromStr`, whose
    /// declaration is std's (D711 step 2).
    #[cfg_attr(feature = "rust-import", serde(with = "std_definition"))]
    pub std: StdDefinition,
}

/// `impl<T: Trait + ..> Trait for &T` (or `&mut T`) whose every item
/// forwards to `T`'s impl: `&T` implements the trait when `T` does and has
/// these bounds besides.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct ReferenceForward {
    /// The impl is for `&mut T`.
    pub mutable: bool,
    /// `Copy` of `impl<T: For + Copy> For for &T`.
    pub bounds: rawr_runtime::capability::Set,
    /// The referent's trait bounds other than the trait itself.
    pub traits: Box<[rawr_runtime::item::Name]>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Struct {
    pub header: rawr_runtime::item::Header,
    pub definition: type_def::Id,
    pub key: type_def::Key,
    pub name: rawr_runtime::item::Name,
    pub generics: Box<[Generic]>,
    /// The parameters lifted for its `where` bounds on other types
    /// (`Vec<T>: Debug`), which building a value checks.
    pub where_bounds: Box<[Generic]>,
    /// How many lifetime parameters it declares.
    pub lifetimes: usize,
    pub regions: TypeRegions,
    /// Each type its fields name by one segment with no lifetime argument,
    /// with where its name is: E0106 if it declares one.
    pub unnamed: Box<[(type_def::Id, Span)]>,
    pub fields: Box<[Field]>,
    pub form: rawr_runtime::item::StructForm,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Field {
    pub name: rawr_runtime::item::Name,
    pub ty: resolved::Type,
    pub span: Span,
    /// The field is written `&str`, which `ty` reads as `String`: `Copy`,
    /// as a shared reference is.
    pub shared_str: bool,
    /// The field's attributes as written, as `#[serde(default)]`.
    pub attributes: Box<[rawr_runtime::item::Attribute]>,
    /// The field's `pub` marker, when it has one.
    pub visibility: Option<rawr_runtime::item::Visibility>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Enum {
    pub header: rawr_runtime::item::Header,
    pub definition: type_def::Id,
    pub key: type_def::Key,
    pub name: rawr_runtime::item::Name,
    pub generics: Box<[Generic]>,
    /// The parameters lifted for its `where` bounds on other types
    /// (`Vec<T>: Debug`), which building a value checks.
    pub where_bounds: Box<[Generic]>,
    /// How many lifetime parameters it declares.
    pub lifetimes: usize,
    pub regions: TypeRegions,
    /// Each type its fields name by one segment with no lifetime argument,
    /// with where its name is: E0106 if it declares one.
    pub unnamed: Box<[(type_def::Id, Span)]>,
    pub variants: Box<[Variant]>,
}

/// What the borrow checker reads of a crate type's lifetimes (T127): its
/// lifetime parameters by name, in order, the lifetimes written in its
/// fields' types by where they are written, and the outlives bounds it
/// declares on them: `('b, 'a)` for `'b: 'a`, and `(T, 'a)` for `T: 'a`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct TypeRegions {
    pub params: Box<[rawr_runtime::ImmutableString]>,
    pub written: Lifetimes,
    pub bounds: Box<[(rawr_runtime::ImmutableString, rawr_runtime::ImmutableString)]>,
}

impl TypeRegions {
    /// A type's, from its declared lifetimes and its fields' types.
    pub fn of<'a>(
        lifetimes: &rawr_runtime::item::Lifetimes,
        fields: impl IntoIterator<Item = &'a rawr_runtime::item::type_ref::Type>,
    ) -> Self {
        let mut written = Lifetimes::default();
        for ty in fields {
            written.name(ty);
        }
        Self {
            params: lifetimes
                .params
                .iter()
                .map(|name| name.text.clone())
                .collect(),
            written,
            bounds: lifetimes
                .bounds
                .iter()
                .map(|(longer, shorter)| (longer.text.clone(), shorter.text.clone()))
                .collect(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Variant {
    pub name: rawr_runtime::item::Name,
    pub payload: Box<[resolved::Type]>,
    /// A struct variant's field names, one per payload type.
    pub fields: Option<Box<[rawr_runtime::item::Name]>>,
    /// `#[default]`: the variant a derived `Default` builds.
    pub default: Option<Span>,
    /// `V = 5`: the explicit discriminant an `as` cast reads.
    pub discriminant: Option<rawr_runtime::INT>,
    pub span: Span,
    /// The variant's attributes as written, as `#[serde(rename = "all")]`.
    pub attributes: Box<[rawr_runtime::item::Attribute]>,
    /// Each payload field's attributes as written, one list per payload.
    pub field_attributes: Box<[Box<[rawr_runtime::item::Attribute]>]>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Impl {
    pub header: rawr_runtime::item::Header,
    pub generics: Box<[Generic]>,
    pub trait_: Option<TraitImpl>,
    pub owner: resolved::Type,
    /// The owner is written with `'static` (`impl Copy for Foo<'static>`):
    /// what the impl gives needs a value's borrows to be `'static`.
    pub statics: bool,
    pub functions: Box<[Function]>,
    /// Associated types: `type Output = i64;`.
    pub associated: Box<[(rawr_runtime::item::Name, resolved::Type)]>,
    /// std's impl, of the std trait this defines, for one of std's own
    /// types (`std_trait::impls`); `None` for the program's.
    #[cfg_attr(feature = "rust-import", serde(with = "std_definition"))]
    pub std: StdDefinition,
}

/// The trait of `impl Trait for Type`.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum TraitImpl {
    /// `impl Trait for Owner` of a trait declared in the crate or the
    /// prelude (`From<T>`), with the trait's type arguments: `i64`
    /// of `impl Convert<i64> for Owner`.
    User {
        name: rawr_runtime::item::Name,
        arguments: Box<[resolved::Type]>,
    },
    /// `impl canvas::Program<Message> for Arc` of a dependency's trait, by
    /// its path from the crate's root (`iced::widget::canvas::Program`),
    /// with the type arguments the header writes. Native code calls the
    /// impl's functions through the runner's proxy of the owner (D594).
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    Native {
        path: rawr_runtime::ImmutableString,
        name: rawr_runtime::item::Name,
        arguments: Box<[resolved::Type]>,
        /// The lifetime arguments the header writes before the types, as
        /// `'a` of `impl<'a, M> Component<'a, M> for C`.
        lifetimes: usize,
        /// Those lifetime arguments by name, as `'a`.
        lifetime_names: Box<[rawr_runtime::ImmutableString]>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Function {
    pub header: rawr_runtime::item::Header,
    pub name: rawr_runtime::item::Name,
    /// The function's own generic parameters; an impl's are on the impl.
    pub generics: Box<[Generic]>,
    /// What the borrow checker reads of the signature's lifetimes.
    pub lifetimes: Lifetimes,
    pub receiver: Option<rawr_runtime::item::Receiver>,
    pub parameters: Box<[Parameter]>,
    pub output: Option<resolved::Type>,
    pub body: Body,
    /// Each type parameter of a dependency's trait method that native code
    /// fills, which the signature and body name as an opaque type (#593).
    pub opaque: Box<[OpaqueGeneric]>,
    /// Each `impl Bounds` its output writes of program or std traits, as
    /// the type parameter its opaque type is (D1109), named by the text
    /// rustc prints for it (`impl Shape`): filled by the body alone and
    /// known elsewhere by its bounds.
    pub opaque_outputs: Box<[(resolved::Opaque, OpaqueOutput)]>,
    /// The parameter written `&mut fmt::Formatter`, through any path to
    /// it, whose body writes into it as a `fmt` body does.
    pub formatter: Option<rawr_runtime::ImmutableString>,
    /// `Self` of `where Self: Sized`: a trait's method that `dyn Trait`
    /// does not have.
    pub sized_self: Option<Span>,
}

impl Function {
    /// This function's instance named `name`, compiled for one
    /// instantiation of its generic parameters (D629): `types` gives each
    /// parameter by name its type there, at which its signature is
    /// written, and the instance has no generic parameters of its own. Its
    /// body reads them as those types.
    #[cfg(feature = "rust-import")]
    pub fn instance(
        &self,
        name: rawr_runtime::ImmutableString,
        types: &[(rawr_runtime::ImmutableString, resolved::Type)],
    ) -> Self {
        let mut instance = self.clone();
        instance.name.text = name;
        instance.generics = Box::default();
        // The signature says what each parameter borrows, as the template
        // writes it (`Lifetimes::written_parameters`).
        if instance.lifetimes.written_parameters.is_none() {
            instance.lifetimes.written_parameters = Some(
                self.parameters
                    .iter()
                    .map(|parameter| parameter.ty.clone())
                    .collect(),
            );
        }
        for parameter in instance.parameters.iter_mut() {
            parameter.ty = resolved::substitute_parameters(&parameter.ty, types);
        }
        instance.output = instance
            .output
            .as_ref()
            .map(|output| resolved::substitute_parameters(output, types));
        // Elision reads the template's output, as rustc reads the generic
        // signature (`method::Definition::instance`).
        if instance.lifetimes.written_output.is_none() {
            instance.lifetimes.written_output = self.output.clone().map(Box::new);
        }
        instance.lifetimes.bounds = instance
            .lifetimes
            .bounds
            .iter()
            .filter(|(bounded, _)| !types.iter().any(|(name, _)| name == bounded))
            .cloned()
            .collect();
        instance
    }
}

/// An `impl Bounds` a function's output writes (D1109): the type parameter
/// its opaque type is, and the type parameters in scope it captures, its
/// function's and its impl's, in the order its type's arguments fill them
/// (`impl Into<T>` of `fn conv<T>` is one type per `T`).
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct OpaqueOutput {
    pub bounds: Generic,
    pub captured: Box<[rawr_runtime::ImmutableString]>,
}

/// A type parameter of a dependency's trait method that an impl's function
/// has, which native code fills (`resolve::opaque_generics`): its name, as
/// the runner's impl writes it, and its bounds.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct OpaqueGeneric {
    pub name: rawr_runtime::ImmutableString,
    /// The host path of its opaque type.
    pub path: rawr_runtime::ImmutableString,
    pub bounds: Box<[OpaqueBound]>,
}

/// One bound of an [`OpaqueGeneric`]: the trait's path from the crate's
/// root, the lifetimes it takes by name, and its type arguments.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct OpaqueBound {
    pub path: rawr_runtime::ImmutableString,
    pub lifetimes: Box<[rawr_runtime::ImmutableString]>,
    pub arguments: Box<[resolved::Type]>,
}

/// What the borrow checker reads of a signature's lifetimes (D572.4): the
/// name of each lifetime written in its types, by where it is written (a
/// resolved type keeps only that), the receiver's, the outlives bounds, and
/// for a method the impl's owner, which `self` is.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Lifetimes {
    pub names: std::collections::BTreeMap<Span, rawr_runtime::ImmutableString>,
    /// `'a` of `&'a self`.
    pub receiver: Option<rawr_runtime::ImmutableString>,
    /// `('b, 'a)` for `'b: 'a`, and `(T, 'a)` for `T: 'a`.
    pub bounds: Box<[(rawr_runtime::ImmutableString, rawr_runtime::ImmutableString)]>,
    /// The impl's owner, for a method: `S<'a>` of `impl<'a> S<'a>`.
    pub owner: Option<Box<resolved::Type>>,
    /// The output as written, once `lower_nominal::reveal` has named the
    /// hidden type of an `impl Trait` in it: the signature says what the
    /// output borrows, and the hidden type does not (rustc's E0106 and
    /// edition 2024 capture rules read the `impl Trait`).
    pub written_output: Option<Box<resolved::Type>>,
    /// An instance's parameters as its template writes them: the signature
    /// says what each borrows, as rustc reads the generic signature, and a
    /// type argument written without its lifetimes, as `Content<M>` for
    /// `impl IntoView<'a, M> + 'a`, does not.
    pub written_parameters: Option<Box<[resolved::Type]>>,
    /// Each lifetime parameter the function and its impl declare, by name,
    /// and where: rustc's lifetime errors mark it.
    pub declared: Box<[(rawr_runtime::ImmutableString, Span)]>,
    /// The function's own first lifetime parameter, which rustc's
    /// suggestion of a named lifetime reuses.
    pub first: Option<rawr_runtime::ImmutableString>,
    /// Where that suggestion declares a new one otherwise.
    pub introduced: Option<Introduced>,
}

/// Where rustc's suggestion of a named lifetime declares it on a function
/// that has none.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Introduced {
    /// Before the function's first generic parameter, or after its name.
    pub at: Span,
    /// It has generic parameters: `'a, ` goes before the first, and
    /// `<'a>` after its name otherwise.
    pub listed: bool,
}

impl Lifetimes {
    /// A function's, from its parsed signature.
    pub fn of(function: &rawr_runtime::item::Function) -> Self {
        let mut lifetimes = Self {
            receiver: function
                .receiver_lifetime
                .as_ref()
                .map(|name| name.text.clone()),
            ..Self::default()
        };
        for parameter in &function.parameters {
            lifetimes.name(&parameter.ty);
        }
        if let Some(output) = &function.output {
            lifetimes.name(output);
        }
        lifetimes.bound(&function.lifetimes);
        lifetimes.declare(&function.lifetimes);
        lifetimes.first = function
            .lifetimes
            .params
            .first()
            .map(|param| param.text.clone());
        lifetimes.introduced = Some(Introduced::of(function));
        lifetimes
    }

    /// The lifetimes written in `ty`.
    pub fn of_type(ty: &rawr_runtime::item::type_ref::Type) -> Self {
        let mut lifetimes = Self::default();
        lifetimes.name(ty);
        lifetimes
    }

    /// A method's, with its impl's lifetimes and owner.
    pub fn within(
        &mut self,
        lifetimes: &rawr_runtime::item::Lifetimes,
        written: &rawr_runtime::item::type_ref::Type,
        owner: &resolved::Type,
    ) {
        self.name(written);
        self.bound(lifetimes);
        self.declare(lifetimes);
        self.owner = Some(Box::new(owner.clone()));
    }

    fn declare(&mut self, lifetimes: &rawr_runtime::item::Lifetimes) {
        let mut declared = self.declared.to_vec();
        // A parameter's name is after its apostrophe.
        declared.extend(lifetimes.params.iter().map(|param| {
            let mut start = param.span.start();
            if start.position().is_some_and(|column| column > 1) {
                start.rewind();
            }
            (param.text.clone(), Span::new(start, param.span.end()))
        }));
        self.declared = declared.into_boxed_slice();
    }

    fn bound(&mut self, lifetimes: &rawr_runtime::item::Lifetimes) {
        let mut bounds = self.bounds.to_vec();
        bounds.extend(
            lifetimes
                .bounds
                .iter()
                .map(|(longer, shorter)| (longer.text.clone(), shorter.text.clone())),
        );
        self.bounds = bounds.into_boxed_slice();
    }

    /// Each lifetime written in `ty`, by its span.
    fn name(&mut self, ty: &rawr_runtime::item::type_ref::Type) {
        use rawr_runtime::item::type_ref::{Argument, Type};
        match ty {
            Type::Unit(_) => {}
            Type::Tuple { members, .. } => members.iter().for_each(|member| self.name(member)),
            Type::Reference {
                lifetime, target, ..
            } => {
                if let Some(lifetime) = lifetime {
                    self.names.insert(lifetime.span, lifetime.name.text.clone());
                }
                self.name(target);
            }
            Type::Path(path) => {
                for argument in path.segments.iter().flat_map(|segment| &segment.arguments) {
                    match argument {
                        Argument::Type(ty) => self.name(ty),
                        Argument::Lifetime(lifetime) => {
                            self.names.insert(lifetime.span, lifetime.name.text.clone());
                        }
                    }
                }
            }
        }
    }
}

impl Introduced {
    /// `function`'s.
    fn of(function: &rawr_runtime::item::Function) -> Self {
        // A lifetime parameter's span is after its apostrophe.
        let lifetimes = function.lifetimes.params.iter().map(|param| {
            let mut start = param.span.start();
            start.rewind();
            start
        });
        let first = function
            .generics
            .iter()
            .filter(|generic| !generic.lifted)
            .map(|generic| generic.name.span.start())
            .chain(lifetimes)
            .min();
        match first {
            Some(at) => Self {
                at: Span::new(at, at),
                listed: true,
            },
            None => {
                let end = function.name.span.end();
                Self {
                    at: Span::new(end, end),
                    listed: false,
                }
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Parameter {
    pub name: rawr_runtime::item::Name,
    pub ty: resolved::Type,
    pub span: Span,
    pub pattern: Option<rawr_runtime::item::ParameterPattern>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Body {
    pub span: Span,
    pub lowering: Lowering,
    pub syntax: rawr_runtime::item::BodySyntax,
    pub constant: bool,
    /// A `static` item: a `constant` that is one place, which no use moves
    /// out of and every thread shares.
    pub static_item: bool,
    /// A key `thread_local!` declares: a `constant` of `LocalKey<T>`, `T`
    /// the declared output, whose value each thread makes at its first
    /// access.
    pub thread_local: bool,
    /// `async fn`: the body runs as an `async move` block.
    pub asynchronous: bool,
    /// The text `span` selects when Rawr wrote the body itself; `None`
    /// for a body in its source.
    pub text: Option<rawr_runtime::ImmutableString>,
    /// Source within `span` the body leaves out, as blanks: the application
    /// entry at the end of `main`, whose statements before it run once.
    pub elide: Option<Span>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Lowering {
    Unavailable,
    NominalFunction,
    NominalMethod(crate::method::Id),
}

/// A std trait's definition, `core::str::traits::FromStr`, as the std
/// table holds it. A file keeps it as its text, which reads back as the
/// table's own (#2736); its type is named apart, so a derive that reads it
/// back borrows nothing for its `'static`.
pub type StdDefinition = Option<&'static str>;

/// A std trait's definition, written as its text and read back as the std
/// table's own, which a kept resolution a file holds names (#2736).
#[cfg(feature = "rust-import")]
mod std_definition {
    pub(super) fn serialize<S: serde::Serializer>(
        definition: &Option<&'static str>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(definition, serializer)
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<&'static str>, D::Error> {
        let Some(text) = <Option<String> as serde::Deserialize>::deserialize(deserializer)? else {
            return Ok(None);
        };
        rawr_runtime::std_table::item(&text)
            .map(|item| Some(item.definition))
            .ok_or_else(|| <D::Error as serde::de::Error>::custom("a std trait the table lacks"))
    }
}
