//! Static host type declarations.

use crate::{capability, host, ImmutableString, Shared};
use std::any::TypeId;
use std::collections::BTreeSet;

#[cfg(feature = "rust-import")]
/// Exact symbolic operation selected from an imported Rust contract.
pub type ImportedSelector = rawr_identity::Selector;

#[cfg(not(feature = "rust-import"))]
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// Uninhabited symbolic selector when Rust import support is disabled.
pub enum ImportedSelector {}

pub mod implemented;
pub mod import;
pub mod layout;
pub mod native;

/// Stable compile identity for a linked or symbolic imported host type.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Identity {
    /// A native type whose runtime identity is linked into this process.
    Linked(native::Identity),
    /// A symbolic imported type with no runtime identity in this process.
    Imported(import::Identity),
}

/// Compiler metadata for one registered host type.
#[derive(Clone, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Definition {
    path: host::path::Path,
    identity: Identity,
    parameters: Box<[ImmutableString]>,
    capabilities: capability::Set,
    storage: Storage,
    role: Role,
    usage: host::usage::Policy,
    visibility: Visibility,
    shape: Option<Shared<Shape>>,
    projections: Box<[Projection]>,
    exact_arity: bool,
    /// The parameters' defaults, the associated types an opaque type
    /// binds and a crate type's inherent names. Few types have any of them,
    /// so they share one box, and the field is `None` when a type has none.
    generics: Option<Box<Generics>>,
}

/// A definition hashes as its path and its identity, which tell it apart
/// within its registry. Its shape, which equality also compares, can be as
/// large as a crate's whole type, so hashing it is left out (#2698).
impl std::hash::Hash for Definition {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.path.hash(state);
        self.identity.hash(state);
    }
}

/// A definition is written whole, or as its path and its identity alone
/// while this thread writes definitions [`briefly`].
impl std::fmt::Debug for Definition {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            path,
            identity,
            parameters,
            capabilities,
            storage,
            role,
            usage,
            visibility,
            shape,
            projections,
            exact_arity,
            generics,
        } = self;
        let mut written = formatter.debug_struct("Definition");
        written.field("path", path).field("identity", identity);
        if BRIEF.get() {
            return written.finish_non_exhaustive();
        }
        written
            .field("parameters", parameters)
            .field("capabilities", capabilities)
            .field("storage", storage)
            .field("role", role)
            .field("usage", usage)
            .field("visibility", visibility)
            .field("shape", shape)
            .field("projections", projections)
            .field("exact_arity", exact_arity)
            .field("generics", generics)
            .finish()
    }
}

std::thread_local! {
    /// Whether this thread writes definitions by their path and identity
    /// alone (`briefly`).
    static BRIEF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What `write` gives, each definition this thread writes by `Debug`
/// meanwhile written as its path and its identity alone, which tell it
/// apart within its registry, as it hashes: a digest of what an item
/// declares then grows with the item's text, not with the shapes of the
/// crate types it names, which a crate's whole type and its layout make
/// large and which each use writes again (#2736).
#[cfg(feature = "rust-import")]
pub fn briefly<T>(write: impl FnOnce() -> T) -> T {
    /// Puts back how definitions were written before, as `write` ends or
    /// unwinds.
    struct Restore(bool);

    impl Drop for Restore {
        fn drop(&mut self) {
            BRIEF.set(self.0);
        }
    }

    let _restore = Restore(BRIEF.replace(true));
    write()
}

/// The rarely present parts of a [`Definition`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
struct Generics {
    /// Each parameter's default (`Hsl<S = Srgb, T = f32>`), which a type
    /// written without the argument takes. Empty when none has one.
    defaults: Box<[Option<host::type_ref::Type>]>,
    /// Each associated type an opaque `impl Trait` type binds, by its
    /// trait's definition identity and its name, with the position of the
    /// parameter that is its value: `application(..)`'s `impl Program<State
    /// = S>` gives `P::State` to a call its value fills `P` of.
    associated: Box<[Associated]>,
    /// The `Output` of the crate's `impl Future` for the type, over its
    /// parameters, as `Result<T, JoinError>` of tokio's `JoinHandle<T>`:
    /// what `.await` on a value of it gives.
    future: Option<host::type_ref::Type>,
    /// How many type arguments a path may write that the type drops, as
    /// `canvas::Geometry<Renderer>` writes the defaulted parameter of an
    /// alias whose type names none of them.
    dropped: usize,
    /// rustc's `type_name` of the type an alias that is its only name
    /// names, which rawr names by the alias.
    #[cfg_attr(feature = "rust-import", serde(default))]
    spelled: Option<ImmutableString>,
    /// The names of a crate type's public inherent items, sorted, which a
    /// check knows though no level read an item of one (D1127.2).
    #[cfg_attr(feature = "rust-import", serde(default))]
    inherent: Box<[ImmutableString]>,
    /// The traits a crate type's own crate implements for it, when its
    /// crate's impls that name it were read whole (D1190).
    #[cfg_attr(feature = "rust-import", serde(default))]
    implemented: Option<implemented::Implemented>,
}

/// An associated type an opaque type binds: its trait's definition
/// identity, its name, and the position of the type's parameter that is
/// its value.
pub type Associated = ([u8; 32], ImmutableString, usize);

/// The exact structural contract of one facade type.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Contract {
    path: host::path::Path,
    identity: Identity,
    parameters: Box<[ImmutableString]>,
    capabilities: capability::Set,
    storage: Storage,
    role: Role,
    usage: host::usage::Policy,
    visibility: Visibility,
    shape: Option<Shared<Shape>>,
}

/// Truthful compiler-visible structure for one host type.
#[derive(Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Shape {
    /// No field or variant operations are promised.
    #[default]
    Opaque,
    /// Exact source-visible struct fields.
    Struct {
        /// Exact Rust constructor grammar.
        form: Form,
        /// Exact imported constructor selector, when construction is proven.
        constructor: Option<ImportedSelector>,
        /// Exact source-visible fields in declaration order.
        fields: Box<[Field]>,
        /// Whether every field required to construct the value is visible.
        constructible: bool,
        /// The first public field rawr can't hold, which a literal names.
        unsupported: Option<Box<Unsupported>>,
        /// rustc's layout of the struct, when the import driver gave one:
        /// what a cycle of statics of it needs (D865).
        layout: Option<Box<layout::Layout>>,
        /// What its fields' places need beyond the fields (D1193).
        places: Places,
    },
    /// Exact source-visible enum variants.
    Enum {
        /// The variants in declaration order.
        variants: Box<[Variant]>,
        /// The enum is `#[non_exhaustive]`: a program's pattern covers it
        /// only with a wildcard, as rustc's does outside the enum's crate.
        non_exhaustive: bool,
    },
    /// A trait script types may implement: its Rust declaration.
    Trait(ImmutableString),
}

/// What a struct's fields' places need beyond the fields themselves
/// (D1193.1, D1193.4).
#[derive(Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Places {
    /// The names of the fields its crate keeps private whose type rawr
    /// holds no value of: a program that names one gets rustc's E0616 all
    /// the same.
    pub withheld: Box<[ImmutableString]>,
    /// Whether the struct carries a lifetime, so its value and its fields'
    /// frames are lent under its own family rather than its type's one
    /// `Fixed` family.
    pub borrowing: bool,
}

/// Closed source constructor grammar for compiler-visible structure.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Form {
    /// A bare unit constructor.
    Unit,
    /// An ordered parenthesized constructor.
    Tuple,
    /// A named-field brace constructor.
    Record,
}

/// One readable struct or enum field: an imported type's, or a linked
/// enum's variant's, as std's `io::SeekFrom::End(i64)`.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Field {
    name: ImmutableString,
    ty: host::type_ref::Type,
    /// The bridge's selector of an imported type's field. A linked
    /// variant's field has none: the facade's reader of the variant's
    /// name gives it.
    imported: Option<ImportedSelector>,
    #[cfg(feature = "rust-import")]
    imported_fingerprint: Option<[u8; 32]>,
    /// Who may name the field (D1193.1).
    #[cfg_attr(feature = "rust-import", serde(default))]
    visibility: FieldVisibility,
    /// The family the field's place is lent under (D1193.4).
    #[cfg_attr(feature = "rust-import", serde(default))]
    family: Family,
}

/// Who may name a field of an imported struct (D1193.1, D1144.2): a
/// program only a public one; a body of the struct's own crate run from
/// source any, as rustc compiled that crate.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum FieldVisibility {
    /// `pub`: any code may name it.
    #[default]
    Public,
    /// Restricted to its crate or a module of it: code outside the crate
    /// that names it is rustc's E0616.
    Private,
}

/// The family a field's place is lent under (D1193.4): its own value, or
/// a pointer whose referent is a place of its own, which `scope::deref`
/// reaches as rustc reaches `(*(*self).bus)`.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Family {
    /// A value held in the field itself.
    #[default]
    Fixed,
    /// `&T`: the slot, and a referent read through it.
    Ref,
    /// `&mut T`: the slot, and a referent written through it.
    Mut,
    /// `Box<T>`: the slot, and the referent it owns.
    Boxed,
}

impl Family {
    /// Whether the field is a pointer whose referent is a place of its
    /// own.
    #[must_use]
    pub const fn points(self) -> bool {
        !matches!(self, Self::Fixed)
    }
}

/// One source-visible enum variant: an imported enum's, or a linked
/// enum's, as std's `fmt::Alignment::Left`.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Variant {
    name: ImmutableString,
    fields: Box<[Field]>,
    constructible: bool,
    /// The bridge's selector of an imported enum's variant. A linked
    /// enum's variant has none: its value is the facade's associated value
    /// of the variant's name, and a pattern tests it by `==`.
    imported: Option<ImportedSelector>,
    #[cfg(feature = "rust-import")]
    imported_fingerprint: Option<[u8; 32]>,
    unsupported: Option<Box<Unsupported>>,
}

/// A public field of an imported struct or variant whose type rawr can't
/// hold, as the crate writes it: why a literal can't build the value.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Unsupported {
    /// The field's name.
    pub field: ImmutableString,
    /// The field's type, as the crate writes it.
    pub ty: ImmutableString,
}

/// Whether a facade type may be named by checked Rawr source.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Visibility {
    /// The type is part of the facade's source-visible contract.
    #[default]
    Public,
    /// The type is available only to compiler inference and host metadata.
    Private,
}

/// Where a facade-authenticated value may exist in checked source.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Storage {
    /// An ordinary owned value may follow its proven capabilities.
    #[default]
    Owned,
    /// A host-issued value may exist only in one checked invocation scope.
    Invocation,
}

/// Compiler-authenticated semantic role of one facade type.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Role {
    /// An ordinary facade-owned value type.
    #[default]
    Ordinary,
    /// A trait source names only as `impl Trait<..>`, which is its one
    /// projection's target: every implementor is that type (iced's `impl
    /// Widget<Message>` is an `Element<Message>`).
    Trait,
}

/// An opaque exported facade-type proof for authenticated dependencies.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Export {
    facade_root: host::path::Path,
    facade: host::facade::Fingerprint,
    contract: Contract,
}

/// One validated direct structural projection owned by its source type.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Projection {
    target: Target,
    arguments: Box<[Argument]>,
}

/// One exact target argument in a direct facade projection.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Argument {
    /// Substitute one named parameter from the source type.
    Source(ImmutableString),
    /// Infer a fresh target parameter independently at each projection site.
    Fresh,
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
enum Target {
    Local(Contract),
    External(Export),
}

impl Definition {
    #[cfg(feature = "rust-import")]
    pub fn retained_bytes(&self) -> Option<usize> {
        let path = self
            .path
            .retained_bytes()?
            .checked_sub(std::mem::size_of::<host::path::Path>())?;
        let parameters = self.parameters.iter().try_fold(
            self.parameters
                .len()
                .checked_mul(std::mem::size_of::<ImmutableString>())?,
            |bytes, parameter| bytes.checked_add(parameter.len()),
        )?;
        let projections = self
            .projections
            .iter()
            .try_fold(0_usize, |bytes, projection| {
                bytes.checked_add(projection.retained_bytes()?)
            })?;
        let generics = match &self.generics {
            None => 0,
            Some(generics) => std::mem::size_of::<Generics>()
                .checked_add(
                    generics
                        .defaults
                        .len()
                        .checked_mul(std::mem::size_of::<Option<host::type_ref::Type>>())?,
                )?
                .checked_add(
                    generics
                        .associated
                        .len()
                        .checked_mul(std::mem::size_of::<Associated>())?,
                )?
                .checked_add(
                    generics
                        .inherent
                        .len()
                        .checked_mul(std::mem::size_of::<ImmutableString>())?,
                )?
                .checked_add(
                    generics
                        .implemented
                        .as_ref()
                        .map_or(Some(0), |implemented| {
                            implemented.traits().len().checked_mul(32)
                        })?,
                )?,
        };
        std::mem::size_of::<Self>()
            .checked_add(path)?
            .checked_add(parameters)?
            .checked_add(projections)?
            .checked_add(generics)
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn fingerprint_retained_bytes(&self) -> Option<usize> {
        let contract = std::mem::size_of::<Contract>()
            .checked_add(
                self.path
                    .retained_bytes()?
                    .checked_sub(std::mem::size_of::<host::path::Path>())?,
            )?
            .checked_add(
                self.parameters.iter().try_fold(
                    self.parameters
                        .len()
                        .checked_mul(std::mem::size_of::<ImmutableString>())?,
                    |bytes, parameter| bytes.checked_add(parameter.len()),
                )?,
            )?;
        let projections = self
            .projections
            .iter()
            .try_fold(0_usize, |bytes, projection| {
                bytes.checked_add(projection.retained_bytes()?)
            })?;
        std::mem::size_of::<host::facade::TypeProof>()
            .checked_add(contract.checked_sub(std::mem::size_of::<Contract>())?)?
            .checked_add(projections)
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn try_clone(&self) -> Result<Self, host::Error> {
        let mut parameters = Vec::new();
        parameters
            .try_reserve_exact(self.parameters.len())
            .map_err(|_| host::Error::Allocation)?;
        parameters.extend(self.parameters.iter().cloned());
        let mut projections = Vec::new();
        projections
            .try_reserve_exact(self.projections.len())
            .map_err(|_| host::Error::Allocation)?;
        for projection in &self.projections {
            projections.push(projection.try_clone()?);
        }
        Ok(Self {
            path: self.path.try_clone()?,
            identity: self.identity.clone(),
            parameters: parameters.into_boxed_slice(),
            capabilities: self.capabilities,
            storage: self.storage,
            role: self.role,
            usage: self.usage,
            visibility: self.visibility,
            shape: self.shape.clone(),
            projections: projections.into_boxed_slice(),
            exact_arity: self.exact_arity,
            generics: self.generics.clone(),
        })
    }

    pub(crate) fn declared<T: 'static>(
        path: host::path::Path,
        parameters: &[&str],
        capabilities: &[capability::Kind],
        storage: Storage,
        role: Role,
        usage: host::usage::Policy,
        visibility: Visibility,
    ) -> Result<Self, host::Error> {
        let mut names = BTreeSet::new();
        let mut resolved = Vec::with_capacity(parameters.len());
        for parameter in parameters {
            let parameter_path = host::path::Path::parse(*parameter)?;
            if parameter_path.segments().len() != 1 {
                return Err(host::Error::InvalidTypeParameter((*parameter).into()));
            }
            if !names.insert(parameter_path.clone()) {
                return Err(host::Error::DuplicateTypeParameter {
                    item: Some(path.to_string().into()),
                    parameter: (*parameter).into(),
                });
            }
            resolved.push((*parameter).into());
        }
        let capabilities = capability::Set::from_explicit(capabilities.iter().copied());
        validate_capabilities(&path.to_string(), capabilities)?;
        Ok(Self {
            path,
            identity: Identity::Linked(native::Identity::of::<T>()),
            parameters: resolved.into_boxed_slice(),
            capabilities,
            storage,
            role,
            usage,
            visibility,
            shape: None,
            projections: Box::default(),
            exact_arity: true,
            generics: None,
        })
    }

    pub(crate) fn legacy(path: host::path::Path, identity: TypeId) -> Self {
        Self {
            path,
            identity: Identity::Linked(native::Identity::from_type_id(identity)),
            parameters: Box::default(),
            capabilities: capability::Set::new(),
            storage: Storage::Owned,
            role: Role::Ordinary,
            usage: host::usage::Policy::Ordinary,
            visibility: Visibility::Public,
            shape: None,
            projections: Box::default(),
            exact_arity: false,
            generics: None,
        }
    }

    /// Return this type's canonical qualified facade path.
    #[must_use]
    pub fn path(&self) -> String {
        self.path.to_string()
    }

    pub const fn path_ref(&self) -> &host::path::Path {
        &self.path
    }

    #[cfg(feature = "rust-import")]
    pub fn imported(
        path: host::path::Path,
        identity: import::Identity,
        implemented: &[capability::Kind],
        parameters: Box<[ImmutableString]>,
        defaults: Box<[Option<host::type_ref::Type>]>,
        shape: Shared<Shape>,
    ) -> Result<Self, host::Error> {
        validate_parameters(&path, &parameters)?;
        let copy = implemented.contains(&capability::Kind::Copy);
        Ok(Self {
            path,
            identity: Identity::Imported(identity),
            parameters,
            capabilities: capability::Set::from_explicit(
                implemented
                    .iter()
                    .copied()
                    // A `Copy` type is `Clone`, as Rust requires.
                    .chain(copy.then_some(capability::Kind::Clone))
                    // A handle is plain data, and cargo check holds the
                    // Rust type to the `Send` an iced Message needs.
                    .chain([capability::Kind::Send, capability::Kind::Static]),
            ),
            storage: Storage::Owned,
            role: Role::Ordinary,
            usage: host::usage::Policy::Ordinary,
            visibility: Visibility::Public,
            shape: (!matches!(shape.as_ref(), Shape::Opaque)).then_some(shape),
            projections: Box::default(),
            exact_arity: true,
            generics: (!defaults.is_empty()).then(|| {
                Box::new(Generics {
                    defaults,
                    associated: Box::default(),
                    future: None,
                    dropped: 0,
                    spelled: None,
                    inherent: Box::default(),
                    implemented: None,
                })
            }),
        })
    }

    /// Return the stable compile identity attached to this host type.
    #[must_use]
    pub const fn identity(&self) -> &Identity {
        &self.identity
    }

    /// Return native runtime evidence only for a linked host type.
    #[must_use]
    pub const fn native_identity(&self) -> Option<TypeId> {
        self.identity.native()
    }

    #[cfg(feature = "rust-import")]
    pub fn imported_declaration(&self) -> Option<ImportedSelector> {
        self.identity
            .imported()
            .map(|_| ImportedSelector::Declaration)
    }

    #[cfg(feature = "rust-import")]
    pub fn imported_constructor(&self) -> Option<&ImportedSelector> {
        match self.shape() {
            Shape::Struct { constructor, .. } => constructor.as_ref(),
            Shape::Opaque | Shape::Enum { .. } | Shape::Trait(_) => None,
        }
    }

    /// The selector of the literal of a struct its crate keeps a field
    /// private of, which only its crate's body writes and the runner builds
    /// at rustc's recorded layout (D1197.3): every field, in declaration
    /// order, as iced_core's `Tag(TypeId)`. `None` for a struct a program
    /// may construct, one with a field whose type rawr holds no value of
    /// (`Places::withheld`) or with a field that has no selector.
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub fn private_constructor(&self) -> Option<ImportedSelector> {
        let Shape::Struct {
            form,
            fields,
            constructible: false,
            places,
            ..
        } = self.shape()
        else {
            return None;
        };
        if !places.withheld.is_empty() {
            return None;
        }
        let named = fields
            .iter()
            .map(|field| match field.imported_identity()? {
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

    /// Return the declared structural type parameters in order.
    #[must_use]
    pub const fn parameters(&self) -> &[ImmutableString] {
        &self.parameters
    }

    /// Return each parameter's default type, by position. A parameter past
    /// the end has none.
    #[must_use]
    pub fn defaults(&self) -> &[Option<host::type_ref::Type>] {
        self.generics
            .as_ref()
            .map_or(&[], |generics| &generics.defaults)
    }

    /// Return the capabilities explicitly promised by the host.
    #[must_use]
    pub const fn capabilities(&self) -> capability::Set {
        self.capabilities
    }

    /// Return the checked source storage class promised by the facade.
    #[must_use]
    pub const fn storage(&self) -> Storage {
        self.storage
    }

    /// Return the compiler-authenticated semantic role of this facade type.
    #[must_use]
    pub const fn role(&self) -> Role {
        self.role
    }

    /// Return the value's discarded-expression policy.
    #[must_use]
    pub const fn usage(&self) -> host::usage::Policy {
        self.usage
    }

    /// Return whether checked source may name this facade type.
    #[must_use]
    pub const fn visibility(&self) -> Visibility {
        self.visibility
    }

    /// Return exact imported structure, or opaque linked structure.
    #[must_use]
    pub fn shape(&self) -> &Shape {
        self.shape.as_deref().unwrap_or(&Shape::Opaque)
    }

    /// Return the direct structural projections declared by this type's facade.
    #[must_use]
    pub const fn projections(&self) -> &[Projection] {
        &self.projections
    }

    /// The type, with the `dropped` type arguments a path may write that it
    /// drops.
    #[cfg(feature = "rust-import")]
    pub fn with_dropped(mut self, dropped: usize) -> Self {
        if dropped != 0 {
            self.generics.get_or_insert_default().dropped = dropped;
        }
        self
    }

    /// The type, with rustc's `type_name` of what the alias that is its
    /// only name names.
    #[cfg(feature = "rust-import")]
    pub fn with_spelled(mut self, spelled: Option<ImmutableString>) -> Self {
        if spelled.is_some() {
            self.generics.get_or_insert_default().spelled = spelled;
        }
        self
    }

    /// The type, with the names of its public inherent items, sorted.
    #[cfg(feature = "rust-import")]
    pub fn with_inherent(mut self, inherent: Box<[ImmutableString]>) -> Self {
        if !inherent.is_empty() {
            self.generics.get_or_insert_default().inherent = inherent;
        }
        self
    }

    /// Whether `name` is a public inherent item's name of the crate type,
    /// whether or not an item of it was read: a trait's item of the name is
    /// never the call's (D1127.2).
    #[cfg(feature = "rust-import")]
    pub fn inherent(&self, name: &str) -> bool {
        self.inherent_names()
            .binary_search_by(|held| held.as_str().cmp(name))
            .is_ok()
    }

    /// The type, with the traits its own crate implements for it, when its
    /// crate's impls that name it were read whole.
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub fn with_implemented(mut self, implemented: Option<implemented::Implemented>) -> Self {
        if implemented.is_some() {
            self.generics.get_or_insert_default().implemented = implemented;
        }
        self
    }

    /// The traits the crate type's own crate implements for it, or `None`
    /// when its crate's impls of it may not all have been read, so no trait
    /// is proven unimplemented by it (D1190).
    #[must_use]
    pub fn implemented(&self) -> Option<&implemented::Implemented> {
        self.generics
            .as_ref()
            .and_then(|generics| generics.implemented.as_ref())
    }

    /// The names of the crate type's public inherent items, sorted.
    fn inherent_names(&self) -> &[ImmutableString] {
        self.generics
            .as_ref()
            .map_or(&[], |generics| &generics.inherent)
    }

    /// How many type arguments a path may write that the type drops: an
    /// alias's defaulted parameters the type it names names none of.
    pub fn dropped(&self) -> usize {
        self.generics
            .as_ref()
            .map_or(0, |generics| generics.dropped)
    }

    /// rustc's `type_name` of the type, where rawr names it by the alias
    /// that is its only name.
    pub fn spelled(&self) -> Option<&ImmutableString> {
        self.generics
            .as_ref()
            .and_then(|generics| generics.spelled.as_ref())
    }

    #[cfg(feature = "rust-import")]
    pub fn with_associated(mut self, associated: Box<[Associated]>) -> Self {
        if !associated.is_empty() {
            self.generics.get_or_insert_default().associated = associated;
        }
        self
    }

    #[cfg(feature = "rust-import")]
    pub fn with_future(mut self, future: Option<host::type_ref::Type>) -> Self {
        if future.is_some() {
            self.generics.get_or_insert_default().future = future;
        }
        self
    }

    /// The `Output` of the crate's `impl Future` for the type, over its
    /// parameters, when the type is a future.
    #[cfg(feature = "rust-import")]
    pub fn future(&self) -> Option<&host::type_ref::Type> {
        self.generics.as_ref()?.future.as_ref()
    }

    /// The parameter that is the value of the associated type `name` of
    /// the trait whose definition identity is `trait_identity`, when this
    /// opaque type binds it.
    #[cfg(feature = "rust-import")]
    pub fn associated(&self, trait_identity: &[u8; 32], name: &str) -> Option<usize> {
        self.generics
            .as_ref()?
            .associated
            .iter()
            .find(|(identity, known, _)| identity == trait_identity && known.as_str() == name)
            .map(|(_, _, position)| *position)
    }

    /// The parameter that is the value of the associated type `name` this
    /// opaque type binds, when exactly one of its bound's traits binds a
    /// type of that name: what `P::Message` names of an `impl
    /// Program<Message = M>`, as rustc finds a shorthand projection's trait
    /// among a parameter's bounds and refuses two (E0221).
    #[cfg(feature = "rust-import")]
    pub fn binding(&self, name: &str) -> Option<usize> {
        let mut named = self
            .generics
            .as_ref()?
            .associated
            .iter()
            .filter(|(_, known, _)| known.as_str() == name);
        match (named.next(), named.next()) {
            (Some((_, _, position)), None) => Some(*position),
            _ => None,
        }
    }

    /// rustc's layout of the type, when the import driver gave one.
    #[must_use]
    pub fn layout(&self) -> Option<&layout::Layout> {
        match self.shape() {
            Shape::Struct { layout, .. } => layout.as_deref(),
            Shape::Opaque | Shape::Enum { .. } | Shape::Trait(_) => None,
        }
    }

    pub(crate) fn with_shape(mut self, shape: Shape) -> Self {
        self.shape = (!matches!(shape, Shape::Opaque)).then(|| shape.into());
        self
    }

    pub const fn exact_arity(&self) -> bool {
        self.exact_arity
    }

    /// Whether `other`, a path to the same type, agrees with this one.
    ///
    /// Each path names the type's parameters for its own declaration, so
    /// only their count is the type's: an opaque type a trait method gives
    /// names its parameters after the call it is declared beside, as
    /// `Widget::__rawr_self::explain` names `Message` where `Text::explain`
    /// names it `__rawr_impl_1`, and both are iced_widget's one `explain`
    /// output (#1660).
    pub(crate) fn same_identity_contract(&self, other: &Self) -> bool {
        self.identity == other.identity
            && self.parameters.len() == other.parameters.len()
            && self.capabilities == other.capabilities
            && self.storage == other.storage
            && self.role == other.role
            && self.usage == other.usage
            && self.visibility == other.visibility
            && self.shape == other.shape
            && self.projections == other.projections
            && self.exact_arity == other.exact_arity
            && self.defaults() == other.defaults()
            && self.dropped() == other.dropped()
            && self.spelled() == other.spelled()
            && self.inherent_names() == other.inherent_names()
            && self.implemented() == other.implemented()
    }

    pub fn contract(&self) -> Contract {
        Contract {
            path: self.path.clone(),
            identity: self.identity.clone(),
            parameters: self.parameters.clone(),
            capabilities: self.capabilities,
            storage: self.storage,
            role: self.role,
            usage: self.usage,
            visibility: self.visibility,
            shape: self.shape.clone(),
        }
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn try_contract(&self) -> Result<Contract, host::Error> {
        let mut parameters = Vec::new();
        parameters
            .try_reserve_exact(self.parameters.len())
            .map_err(|_| host::Error::Allocation)?;
        parameters.extend(self.parameters.iter().cloned());
        Ok(Contract {
            path: self.path.try_clone()?,
            identity: self.identity.clone(),
            parameters: parameters.into_boxed_slice(),
            capabilities: self.capabilities,
            storage: self.storage,
            role: self.role,
            usage: self.usage,
            visibility: self.visibility,
            shape: self.shape.clone(),
        })
    }

    pub(crate) fn set_projections(&mut self, projections: Box<[Projection]>) {
        self.projections = projections;
    }
}

impl Contract {
    #[cfg(feature = "rust-import")]
    pub(crate) fn retained_bytes(&self) -> Option<usize> {
        let path = self
            .path
            .retained_bytes()?
            .checked_sub(std::mem::size_of::<host::path::Path>())?;
        let parameters = self.parameters.iter().try_fold(
            self.parameters
                .len()
                .checked_mul(std::mem::size_of::<ImmutableString>())?,
            |bytes, parameter| bytes.checked_add(parameter.len()),
        )?;
        std::mem::size_of::<Self>()
            .checked_add(path)?
            .checked_add(parameters)
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn try_clone(&self) -> Result<Self, host::Error> {
        let mut parameters = Vec::new();
        parameters
            .try_reserve_exact(self.parameters.len())
            .map_err(|_| host::Error::Allocation)?;
        parameters.extend(self.parameters.iter().cloned());
        Ok(Self {
            path: self.path.try_clone()?,
            identity: self.identity.clone(),
            parameters: parameters.into_boxed_slice(),
            capabilities: self.capabilities,
            storage: self.storage,
            role: self.role,
            usage: self.usage,
            visibility: self.visibility,
            shape: self.shape.clone(),
        })
    }

    /// Return the target type's canonical qualified path.
    #[must_use]
    pub fn path(&self) -> String {
        self.path.to_string()
    }

    /// Return the target type's structural parameter names.
    #[must_use]
    pub const fn parameters(&self) -> &[ImmutableString] {
        &self.parameters
    }

    /// Return the capabilities explicitly promised by the target facade type.
    #[must_use]
    pub const fn capabilities(&self) -> capability::Set {
        self.capabilities
    }

    /// Return the exported type's checked source storage class.
    #[must_use]
    pub const fn storage(&self) -> Storage {
        self.storage
    }

    /// Return the compiler-authenticated semantic role of this type contract.
    #[must_use]
    pub const fn role(&self) -> Role {
        self.role
    }

    /// Return the exported type's discarded-expression policy.
    #[must_use]
    pub const fn usage(&self) -> host::usage::Policy {
        self.usage
    }

    /// Return whether checked source may name this facade type.
    #[must_use]
    pub const fn visibility(&self) -> Visibility {
        self.visibility
    }

    /// Return exact imported structure, or opaque linked structure.
    #[must_use]
    pub fn shape(&self) -> &Shape {
        self.shape.as_deref().unwrap_or(&Shape::Opaque)
    }

    pub(crate) const fn path_ref(&self) -> &host::path::Path {
        &self.path
    }

    pub(crate) const fn runtime_identity(&self) -> Option<TypeId> {
        self.identity.native()
    }
}

impl Shape {}

impl Export {}

impl Projection {}

impl Export {
    #[cfg(feature = "rust-import")]
    pub(crate) fn retained_bytes(&self) -> Option<usize> {
        let root = self
            .facade_root
            .retained_bytes()?
            .checked_sub(std::mem::size_of::<host::path::Path>())?;
        // The facade is named by its fingerprint, a handle on the contract
        // that facade retains once: an export never re-walks it (#1309).
        let contract = self
            .contract
            .retained_bytes()?
            .checked_sub(std::mem::size_of::<Contract>())?;
        std::mem::size_of::<Self>()
            .checked_add(root)?
            .checked_add(contract)
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn try_clone(&self) -> Result<Self, host::Error> {
        Ok(Self {
            facade_root: self.facade_root.try_clone()?,
            facade: self.facade.try_clone()?,
            contract: self.contract.try_clone()?,
        })
    }

    pub fn new(
        facade_root: host::path::Path,
        facade: host::facade::Fingerprint,
        contract: Contract,
    ) -> Self {
        Self {
            facade_root,
            facade,
            contract,
        }
    }

    /// Return the exported type's canonical qualified path.
    #[must_use]
    pub fn path(&self) -> String {
        self.contract.path()
    }

    /// Return the exported type's structural parameter names.
    #[must_use]
    pub const fn parameters(&self) -> &[ImmutableString] {
        self.contract.parameters()
    }

    /// Return the exported type's checked source storage class.
    #[must_use]
    pub const fn storage(&self) -> Storage {
        self.contract.storage()
    }

    pub(crate) const fn facade_root(&self) -> &host::path::Path {
        &self.facade_root
    }

    pub(crate) const fn facade(&self) -> &host::facade::Fingerprint {
        &self.facade
    }

    pub const fn contract(&self) -> &Contract {
        &self.contract
    }

    pub fn dependency(&self) -> host::facade::Dependency {
        host::facade::Dependency::new(&self.facade_root, self.facade.clone())
    }
}

impl Projection {
    #[cfg(feature = "rust-import")]
    pub(crate) fn retained_bytes(&self) -> Option<usize> {
        let target = match &self.target {
            Target::Local(contract) => contract
                .retained_bytes()?
                .checked_sub(std::mem::size_of::<Contract>())?,
            Target::External(export) => export
                .retained_bytes()?
                .checked_sub(std::mem::size_of::<Export>())?,
        };
        let arguments = self.arguments.iter().try_fold(
            self.arguments
                .len()
                .checked_mul(std::mem::size_of::<Argument>())?,
            |bytes, argument| match argument {
                Argument::Source(name) => bytes.checked_add(name.len()),
                Argument::Fresh => Some(bytes),
            },
        )?;
        std::mem::size_of::<Self>()
            .checked_add(target)?
            .checked_add(arguments)
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn try_clone(&self) -> Result<Self, host::Error> {
        let target = match &self.target {
            Target::Local(contract) => Target::Local(contract.try_clone()?),
            Target::External(export) => Target::External(export.try_clone()?),
        };
        let mut arguments = Vec::new();
        arguments
            .try_reserve_exact(self.arguments.len())
            .map_err(|_| host::Error::Allocation)?;
        arguments.extend(self.arguments.iter().cloned());
        Ok(Self {
            target,
            arguments: arguments.into_boxed_slice(),
        })
    }

    pub(crate) fn local(target: Contract, arguments: Box<[Argument]>) -> Self {
        Self {
            target: Target::Local(target),
            arguments,
        }
    }

    pub(crate) fn external(target: Export, arguments: Box<[Argument]>) -> Self {
        Self {
            target: Target::External(target),
            arguments,
        }
    }

    /// Return the canonical target type path.
    #[must_use]
    pub fn target(&self) -> String {
        self.target_contract().path()
    }

    /// Return the exact target-argument substitutions.
    #[must_use]
    pub const fn arguments(&self) -> &[Argument] {
        &self.arguments
    }

    pub const fn target_contract(&self) -> &Contract {
        match &self.target {
            Target::Local(contract) => contract,
            Target::External(export) => export.contract(),
        }
    }

    pub(crate) const fn external_target(&self) -> Option<&Export> {
        match &self.target {
            Target::Local(_) => None,
            Target::External(export) => Some(export),
        }
    }

    pub fn target_dependency(&self) -> Option<host::facade::Dependency> {
        self.external_target().map(Export::dependency)
    }
}

impl Argument {
    /// Name one source parameter to substitute into the target.
    pub fn source(name: impl Into<ImmutableString>) -> Result<Self, host::Error> {
        let name = name.into();
        let path = host::path::Path::parse(name.clone())?;
        if path.segments().len() != 1 {
            return Err(host::Error::InvalidTypeParameter(name));
        }
        Ok(Self::Source(name))
    }

    /// Request one fresh target parameter at each projection use site.
    #[must_use]
    pub const fn fresh() -> Self {
        Self::Fresh
    }
}

impl Identity {
    /// Borrow symbolic imported identity when this type is not linked.
    #[must_use]
    pub const fn imported(&self) -> Option<&import::Identity> {
        match self {
            Self::Linked(_) => None,
            Self::Imported(identity) => Some(identity),
        }
    }

    /// Return native runtime evidence only for a linked identity.
    #[must_use]
    pub const fn native(&self) -> Option<TypeId> {
        match self {
            Self::Linked(identity) => Some(identity.type_id()),
            Self::Imported(_) => None,
        }
    }
}

// Selector::Hash already writes its canonical SHA-256 fingerprint. Retain that
// exact value with the immutable selector instead of recomputing it on every
// traversal of a shared facade. All other fields keep their original hash order.
impl std::hash::Hash for Field {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(&self.name, state);
        std::hash::Hash::hash(&self.ty, state);
        #[cfg(feature = "rust-import")]
        std::hash::Hash::hash(&self.imported_fingerprint, state);
        #[cfg(not(feature = "rust-import"))]
        std::hash::Hash::hash(&self.imported, state);
    }
}

impl std::hash::Hash for Variant {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(&self.name, state);
        std::hash::Hash::hash(&self.fields, state);
        std::hash::Hash::hash(&self.constructible, state);
        #[cfg(feature = "rust-import")]
        std::hash::Hash::hash(&self.imported_fingerprint, state);
        #[cfg(not(feature = "rust-import"))]
        std::hash::Hash::hash(&self.imported, state);
    }
}

impl Field {
    /// A public field `name` of type `ty`, whose place is its own value.
    #[cfg(feature = "rust-import")]
    pub fn new(
        name: ImmutableString,
        ty: host::type_ref::Type,
        imported: rawr_identity::Selector,
    ) -> Self {
        let imported_fingerprint = Some(imported.fingerprint());
        Self {
            name,
            ty,
            imported: Some(imported),
            imported_fingerprint,
            visibility: FieldVisibility::Public,
            family: Family::Fixed,
        }
    }

    /// The field, named by `visibility`, its place lent under `family`.
    #[must_use]
    pub const fn with_place(mut self, visibility: FieldVisibility, family: Family) -> Self {
        self.visibility = visibility;
        self.family = family;
        self
    }

    /// The field `name` of a linked enum's variant, of type `ty`.
    #[must_use]
    pub(crate) fn linked(name: ImmutableString, ty: host::type_ref::Type) -> Self {
        Self {
            name,
            ty,
            imported: None,
            #[cfg(feature = "rust-import")]
            imported_fingerprint: None,
            visibility: FieldVisibility::Public,
            family: Family::Fixed,
        }
    }

    /// Return the unchanged Rust field name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Return the exact symbolic field type.
    #[must_use]
    pub const fn ty(&self) -> &host::type_ref::Type {
        &self.ty
    }

    /// Who may name the field.
    #[must_use]
    pub const fn visibility(&self) -> FieldVisibility {
        self.visibility
    }

    /// Whether code outside the field's crate may name it.
    #[must_use]
    pub const fn public(&self) -> bool {
        matches!(self.visibility, FieldVisibility::Public)
    }

    /// The family the field's place is lent under.
    #[must_use]
    pub const fn family(&self) -> Family {
        self.family
    }

    /// The bridge's selector of an imported type's field; `None` for a
    /// linked variant's.
    #[cfg(feature = "rust-import")]
    pub const fn imported_identity(&self) -> Option<&ImportedSelector> {
        self.imported.as_ref()
    }
}

impl Variant {
    #[cfg(feature = "rust-import")]
    pub fn new(
        name: ImmutableString,
        fields: Box<[Field]>,
        constructible: bool,
        imported: rawr_identity::Selector,
    ) -> Self {
        let imported_fingerprint = Some(imported.fingerprint());
        Self {
            name,
            fields,
            constructible,
            imported: Some(imported),
            imported_fingerprint,
            unsupported: None,
        }
    }

    /// A variant of a linked enum. A unit variant is the facade's
    /// associated value `name` of the enum. A tuple variant's constructor
    /// is the facade's function `name`, beside the shared reader of that
    /// name which gives its field when the value is that variant.
    #[must_use]
    pub(crate) fn linked(name: ImmutableString, fields: Box<[Field]>) -> Self {
        Self {
            name,
            fields,
            constructible: true,
            imported: None,
            #[cfg(feature = "rust-import")]
            imported_fingerprint: None,
            unsupported: None,
        }
    }

    /// The variant, with `unsupported` as its first public field rawr
    /// can't hold.
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub fn with_unsupported(mut self, unsupported: Option<Unsupported>) -> Self {
        self.unsupported = unsupported.map(Box::new);
        self
    }

    /// The first public field rawr can't hold.
    #[must_use]
    pub fn unsupported(&self) -> Option<&Unsupported> {
        self.unsupported.as_deref()
    }

    /// Return the unchanged Rust variant name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Return exact source-visible variant fields.
    #[must_use]
    pub const fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// Return whether every field required for construction is visible.
    #[must_use]
    pub const fn constructible(&self) -> bool {
        self.constructible
    }

    /// The bridge's selector of an imported enum's variant; `None` for a
    /// linked enum's.
    #[cfg(feature = "rust-import")]
    pub const fn imported_identity(&self) -> Option<&ImportedSelector> {
        self.imported.as_ref()
    }
}

impl crate::digest::Write for Contract {
    fn write(&self, writer: &mut crate::digest::Writer) -> Result<(), crate::digest::Error> {
        writer.tag(0x2600);
        writer.tag(0x2601);
        writer.text(&self.path.to_string());
        writer.tag(0x2602);
        writer.count(self.parameters.len());
        for parameter in &self.parameters {
            writer.text(parameter);
        }
        writer.tag(0x2603);
        self.capabilities.write(writer)?;
        writer.tag(0x2604);
        writer.bool(matches!(self.storage, Storage::Invocation));
        writer.tag(0x2605);
        writer.bool(matches!(self.usage, host::usage::Policy::Required));
        writer.tag(0x2606);
        writer.tag(match self.role {
            Role::Ordinary => 0x2611,
            Role::Trait => 0x2613,
        });
        writer.tag(0x2607);
        writer.bool(matches!(self.visibility, Visibility::Private));
        if let Identity::Imported(identity) = &self.identity {
            writer.tag(0x2608);
            writer.bytes(identity.as_bytes());
        }
        writer.tag(0x2609);
        match self.shape() {
            Shape::Opaque => writer.tag(0x2621),
            Shape::Struct {
                form,
                fields,
                constructible,
                ..
            } => {
                writer.tag(0x2622);
                writer.tag(match form {
                    Form::Unit => 0x2631,
                    Form::Tuple => 0x2632,
                    Form::Record => 0x2633,
                });
                writer.bool(*constructible);
                writer.count(fields.len());
                for field in fields {
                    writer.text(field.name());
                    field.ty().write(writer)?;
                    writer.bool(!field.public());
                }
            }
            Shape::Trait(declaration) => {
                writer.tag(0x2624);
                writer.text(declaration);
            }
            Shape::Enum {
                variants,
                non_exhaustive,
            } => {
                writer.tag(0x2623);
                writer.bool(*non_exhaustive);
                writer.count(variants.len());
                for variant in variants {
                    writer.text(variant.name());
                    writer.bool(variant.constructible());
                    writer.count(variant.fields().len());
                    for field in variant.fields() {
                        writer.text(field.name());
                        field.ty().write(writer)?;
                    }
                }
            }
        }
        Ok(())
    }
}

impl crate::digest::Write for Export {
    fn write(&self, writer: &mut crate::digest::Writer) -> Result<(), crate::digest::Error> {
        writer.tag(0x2700);
        writer.tag(0x2701);
        writer.text(&self.facade_root.to_string());
        writer.tag(0x2702);
        self.facade.write(writer)?;
        writer.tag(0x2703);
        self.contract.write(writer)?;
        Ok(())
    }
}

impl crate::digest::Write for Projection {
    fn write(&self, writer: &mut crate::digest::Writer) -> Result<(), crate::digest::Error> {
        writer.tag(0x2800);
        writer.tag(0x2801);
        match &self.target {
            Target::Local(contract) => {
                writer.tag(0x2811);
                contract.write(writer)?;
            }
            Target::External(export) => {
                writer.tag(0x2812);
                export.write(writer)?;
            }
        }
        writer.tag(0x2802);
        writer.count(self.arguments.len());
        for argument in &self.arguments {
            match argument {
                Argument::Source(parameter) => {
                    writer.tag(0x2821);
                    writer.text(parameter);
                }
                Argument::Fresh => writer.tag(0x2822),
            }
        }
        Ok(())
    }
}

pub(crate) fn validate_capabilities(
    declaration: &str,
    capabilities: capability::Set,
) -> Result<(), host::Error> {
    for (capability, required) in [
        (capability::Kind::Copy, capability::Kind::Clone),
        (capability::Kind::Eq, capability::Kind::PartialEq),
    ] {
        if capabilities.contains(capability) && !capabilities.contains(required) {
            return Err(host::Error::InvalidCapabilitySet {
                declaration: declaration.into(),
                capability: capability.name(),
                required: required.name(),
            });
        }
    }
    Ok(())
}

#[cfg(feature = "rust-import")]
fn validate_parameters(
    path: &host::path::Path,
    parameters: &[ImmutableString],
) -> Result<(), host::Error> {
    let mut names = Vec::new();
    names
        .try_reserve_exact(parameters.len())
        .map_err(|_| host::Error::Allocation)?;
    for parameter in parameters {
        let parameter_path = host::path::Path::parse(parameter.clone())?;
        if parameter_path.segments().len() != 1 {
            return Err(host::Error::InvalidTypeParameter(parameter.clone()));
        }
        match names.binary_search(&parameter_path) {
            Ok(_) => {
                return Err(host::Error::DuplicateTypeParameter {
                    item: Some(path.to_string().into()),
                    parameter: parameter.clone(),
                });
            }
            Err(index) => names.insert(index, parameter_path),
        }
    }
    Ok(())
}

#[cfg(test)]
mod layout_tests {
    use super::{Contract, Definition, Shape};
    use crate::Shared;
    use std::mem::size_of;

    #[test]
    fn imported_shape_metadata_stays_compact() {
        assert_eq!(size_of::<Option<Shared<Shape>>>(), size_of::<usize>());
        assert_eq!(size_of::<Definition>(), 112);
        assert!(size_of::<Contract>() <= 88);
    }
}

#[cfg(all(test, feature = "rust-import"))]
mod selector_hash_tests {
    use super::{Field, Variant};
    use crate::host::type_ref::{Builtin, Type};
    use rawr_identity::{Form, Selector};
    use std::hash::{Hash, Hasher};

    #[derive(Default)]
    struct Writes(Vec<Vec<u8>>);

    impl Hasher for Writes {
        fn finish(&self) -> u64 {
            0
        }
        fn write(&mut self, bytes: &[u8]) {
            self.0.push(bytes.to_vec());
        }
    }

    fn writes(value: &impl Hash) -> Vec<Vec<u8>> {
        let mut output = Writes::default();
        value.hash(&mut output);
        output.0
    }

    #[derive(Hash)]
    struct OriginalField<'a> {
        name: &'a crate::ImmutableString,
        ty: &'a Type,
        imported: Option<&'a Selector>,
    }

    #[derive(Hash)]
    struct OriginalVariant<'a> {
        name: &'a crate::ImmutableString,
        fields: &'a [Field],
        constructible: bool,
        imported: Option<&'a Selector>,
    }

    #[test]
    fn retained_selector_hash_preserves_original_writes_and_order() {
        let named: rawr_identity::Field =
            serde_json::from_str(r#"{"index":3,"name":"named🦀"}"#).expect("field fixture");
        let selectors = [
            Selector::StructField(named.clone()),
            Selector::StructConstructor(Form::Named {
                fields: Box::from([named.clone()]),
            }),
            Selector::EnumVariant {
                index: 2,
                name: "Named".into(),
                form: Form::Named {
                    fields: Box::from([named]),
                },
            },
            Selector::Declaration,
            Selector::Unavailable,
            Selector::StructConstructor(Form::Unit),
            Selector::StructConstructor(Form::Tuple { arity: 2 }),
            Selector::EnumVariant {
                index: 0,
                name: "First".into(),
                form: Form::Unit,
            },
            Selector::EnumVariant {
                index: 7,
                name: "Other🦀".into(),
                form: Form::Tuple { arity: 1 },
            },
        ];
        let mut fields = Vec::new();
        let mut variants = Vec::new();
        for (index, selector) in selectors.into_iter().enumerate() {
            let mut field = Field::new(
                format!("field{index}").into(),
                Type::builtin(Builtin::I64),
                selector.clone(),
            );
            for ty in [Builtin::I64, Builtin::Bool] {
                // A field's type may change, but not its immutable imported
                // selector.
                field.ty = Type::builtin(ty);
                let expected = writes(&OriginalField {
                    name: &field.name,
                    ty: &field.ty,
                    imported: field.imported.as_ref(),
                });
                assert_eq!(writes(&field), expected);
                assert_eq!(writes(&field.clone()), expected);
            }
            let variant = Variant::new(
                format!("Variant{index}").into(),
                Box::from([field.clone()]),
                index % 2 == 0,
                selector,
            );
            let expected = writes(&OriginalVariant {
                name: &variant.name,
                fields: &variant.fields,
                constructible: variant.constructible,
                imported: variant.imported.as_ref(),
            });
            assert_eq!(writes(&variant), expected);
            assert_eq!(writes(&variant.clone()), expected);
            assert_eq!(
                variant.imported_fingerprint,
                variant.imported.as_ref().map(Selector::fingerprint)
            );
            variants.push(variant);
            fields.push(field);
        }
        for left in &variants {
            for right in &variants {
                assert_eq!(
                    left.cmp(right),
                    (&left.name, &left.fields, left.constructible, &left.imported).cmp(&(
                        &right.name,
                        &right.fields,
                        right.constructible,
                        &right.imported
                    ))
                );
            }
        }
        for left in &fields {
            for right in &fields {
                assert_eq!(
                    left.cmp(right),
                    (&left.name, &left.ty, &left.imported).cmp(&(
                        &right.name,
                        &right.ty,
                        &right.imported
                    ))
                );
            }
        }
    }
}

#[cfg(all(test, feature = "rust-import"))]
mod binding_tests {
    use super::{import, Definition, Shape};
    use crate::host::path::Path;
    use crate::Shared;

    fn opaque(associated: &[([u8; 32], &str, usize)]) -> Definition {
        let path = Path::parse("builder::__rawr_opaque_builder").expect("the path parses");
        Definition::imported(
            path,
            import::Identity::new([1; 32]),
            &[],
            ["M".into(), "S".into()].into(),
            [None, None].into(),
            Shared::new(Shape::Opaque),
        )
        .expect("the opaque type is declared")
        .with_associated(
            associated
                .iter()
                .map(|(identity, name, position)| (*identity, (*name).into(), *position))
                .collect(),
        )
    }

    /// `P::Message` of an `impl Program<Message = M, State = S>` is the
    /// parameter its binding names, whichever trait binds it.
    #[test]
    fn a_shorthand_projection_reads_the_one_binding_of_its_name() {
        let definition = opaque(&[([2; 32], "Message", 0), ([2; 32], "State", 1)]);
        assert_eq!(definition.binding("Message"), Some(0));
        assert_eq!(definition.binding("State"), Some(1));
        assert_eq!(definition.binding("Theme"), None);
    }

    /// Two traits of the bound that each bind `Message` leave the shorthand
    /// ambiguous, as rustc's E0221 does.
    #[test]
    fn two_bindings_of_one_name_are_no_binding() {
        let definition = opaque(&[([2; 32], "Message", 0), ([3; 32], "Message", 1)]);
        assert_eq!(definition.binding("Message"), None);
    }
}
