//! Typed callable signatures in static host facades.

use crate::{capability, host, ImmutableString, Shared};

/// A validated callable signature before facade path resolution.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Definition {
    type_parameters: Box<[(host::path::Path, capability::Set)]>,
    /// Each type parameter's index in `type_parameters`, in the order the
    /// item declares them (`fn f<T, R>` is `T`, then `R`).
    declared: Box<[u32]>,
    parameters: Box<[host::type_ref::Type]>,
    output: host::type_ref::Type,
    /// What the item's bounds tie between its type parameters.
    relations: Box<[Relation]>,
    /// Its callable parameters take a script function as a slot (D594).
    crossing: bool,
    /// The inputs, by position, that only a script function's own slot
    /// fills: a function pointer input, which no closure coerces to.
    slotted: Box<[u32]>,
    /// The receiver's type a method's impl fixes, in the item's type
    /// parameters, as iced's `impl<T> Task<Option<T>>` fixes `Task<Option<T>>`
    /// for its `and_then`: a receiver of another type takes another form.
    instance: Option<Box<host::type_ref::Type>>,
    /// The declared parameters that are const lengths, as `N` of
    /// `with_children<const N: usize>([Slot; N])`: a call's argument gives
    /// each, and an instance has it as a constant, never a type (#1330).
    lengths: Box<[ImmutableString]>,
    /// How rustc spells each type parameter the importer names, as `impl
    /// Into<Size>` or `<S as Future>::Output`, by its name: what a message
    /// shows.
    shown: Box<[(ImmutableString, ImmutableString)]>,
    /// The lifetime each type parameter whose one bound but `Sized` is an
    /// outlives bound outlives, by its name (`Outlived`).
    #[cfg_attr(feature = "rust-import", serde(default))]
    outlived: Box<[(ImmutableString, Outlived)]>,
}

/// The lifetime a type parameter's one bound but `Sized` makes it
/// outlive, as `Message: 'a` of `plaque<'a, Message: 'a>`: rustc's next
/// solver blames that bound first when nothing infers the parameter, as
/// E0284 "cannot satisfy `_: '_`".
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Outlived {
    /// `T: 'static`.
    Static,
    /// A lifetime parameter of the item's, as `T: 'a`.
    Parameter,
}

impl Outlived {
    /// The lifetime as rustc writes it in the bound it can't satisfy:
    /// `'static`, or `'_` for a lifetime parameter, which inference
    /// stands in for.
    #[must_use]
    pub const fn written(self) -> &'static str {
        match self {
            Self::Static => "'static",
            Self::Parameter => "'_",
        }
    }
}

/// A bound `R: Trait<A..>` on an imported generic item's type parameter
/// `R`, with the trait's implementations the importer could name. rand's
/// `random_range` has `R: SampleRange<T>`, and rand implements
/// `SampleRange<T>` for `Range<T>`. When an argument fills `R` with one
/// case's self type, the case's trait arguments are `A..`, as rustc's
/// trait selection infers them: `random_range(0.5..1.0)` gives the `T` of
/// the range's floats.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Relation {
    parameter: ImmutableString,
    arguments: Box<[Pattern]>,
    /// Shared by every relation whose source names an equal list, and
    /// written once in a file of stored values (`stored::cases`).
    #[cfg_attr(
        feature = "rust-import",
        serde(
            serialize_with = "crate::stored::cases::serialize_relation",
            deserialize_with = "crate::stored::cases::deserialize_relation"
        )
    )]
    cases: Shared<[Case]>,
    /// The bound's trait, by its definition identity, whose impl headers
    /// fix what no case does (D604).
    trait_identity: Option<[u8; 32]>,
    /// The associated type a projection's parameter stands for, by its
    /// trait's definition identity and its name, as `P::State` of iced's
    /// `Application<P>::subscription`: an opaque type that fills `P` gives
    /// it from its own bound.
    associated: Option<([u8; 32], ImmutableString)>,
    /// The bound's trait by its std path, as `core::convert::AsRef`, when
    /// std declares it: std's impls, from the std table, are its cases.
    std_trait: Option<ImmutableString>,
    /// Whether the cases are every impl of the trait for the bound's
    /// arguments, so an argument no case takes satisfies no impl.
    #[cfg_attr(feature = "rust-import", serde(default))]
    exhaustive: bool,
}

/// One implementation of a [`Relation`]'s trait.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Case {
    this: Pattern,
    arguments: Box<[Pattern]>,
    projections: Box<[Projection]>,
}

/// A bound `<ty as Trait>::Name == value` of a [`Case`]'s implementation,
/// with each type `ty` may be and the associated type it gives there.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Projection {
    pub(crate) ty: Pattern,
    pub(crate) value: Pattern,
    /// Shared by every projection whose source names an equal list, and
    /// written once in a file of stored values (`stored::cases`).
    #[cfg_attr(
        feature = "rust-import",
        serde(
            serialize_with = "crate::stored::cases::serialize_projection",
            deserialize_with = "crate::stored::cases::deserialize_projection"
        )
    )]
    pub(crate) cases: Shared<[(Pattern, Pattern)]>,
    /// The associated type the bound names, by its trait's definition
    /// identity and its name, where an opaque type that is `ty` gives it
    /// from its own bound.
    #[cfg_attr(feature = "rust-import", serde(default))]
    pub(crate) associated: Option<([u8; 32], ImmutableString)>,
}

#[cfg(feature = "rust-import")]
impl Projection {
    /// A bound that fixes an associated type of a signature's type.
    pub fn new(
        ty: Pattern,
        value: Pattern,
        cases: Shared<[(Pattern, Pattern)]>,
        associated: Option<([u8; 32], ImmutableString)>,
    ) -> Self {
        Self {
            ty,
            value,
            cases,
            associated,
        }
    }
}

#[cfg(feature = "rust-import")]
impl Projection {
    /// The type whose associated type the bound fixes.
    pub fn ty(&self) -> &Pattern {
        &self.ty
    }

    /// The associated type's value.
    pub fn value(&self) -> &Pattern {
        &self.value
    }

    /// Each case's type and the value it gives.
    pub fn cases(&self) -> &[(Pattern, Pattern)] {
        &self.cases
    }

    /// The associated type the bound names, by its trait's definition
    /// identity and its name.
    pub fn associated(&self) -> Option<&([u8; 32], ImmutableString)> {
        self.associated.as_ref()
    }
}

/// A type in a [`Relation`]: the item's type parameter, an
/// implementation's own type parameter, or a type made of them.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Pattern {
    /// The item's type parameter by name.
    Parameter(ImmutableString),
    /// An implementation's type parameter, by its index.
    Variable(u32),
    /// `()`.
    Unit,
    /// A builtin.
    Builtin(host::type_ref::Builtin),
    /// `Range<T>` of a float.
    Range(Box<Pattern>),
    /// `Option<T>`.
    Option(Box<Pattern>),
    /// `(A, B, ..)`.
    Tuple(Box<[Pattern]>),
    /// A type without variables, as Freya's `Fill` or `Color` is.
    Type(host::type_ref::Type),
    /// An imported type that names an implementation's type parameters,
    /// as iced's `From<Text<'a, Theme, Renderer>> for Element<'a, Message,
    /// Theme, Renderer>` does: each is the parameter [`case_variable`]
    /// names.
    Generic(host::type_ref::Type),
}

/// The name an implementation's type parameter `index` has in a
/// [`Pattern::Generic`].
#[must_use]
pub fn case_variable(index: u32) -> String {
    format!("__RawrCase{index}")
}

/// The implementation's type parameter `name` stands for in a
/// [`Pattern::Generic`], when it is one.
pub fn case_index(name: &str) -> Option<u32> {
    name.strip_prefix("__RawrCase")?.parse().ok()
}

impl Relation {
    /// A bound on `parameter` whose trait arguments are `arguments`.
    #[must_use]
    pub fn new(
        parameter: impl Into<ImmutableString>,
        arguments: Box<[Pattern]>,
        cases: Shared<[Case]>,
    ) -> Self {
        Self {
            parameter: parameter.into(),
            arguments,
            cases,
            trait_identity: None,
            associated: None,
            std_trait: None,
            exhaustive: false,
        }
    }

    /// The relation of the std trait whose path is `path`.
    #[must_use]
    pub fn of_std(mut self, path: Option<ImmutableString>) -> Self {
        self.std_trait = path;
        self
    }

    #[cfg(feature = "rust-import")]
    pub fn std_trait(&self) -> Option<&str> {
        self.std_trait.as_deref()
    }

    /// The relation whose cases are every impl of its trait for its
    /// arguments, when `exhaustive`.
    #[must_use]
    pub const fn of_exhaustive(mut self, exhaustive: bool) -> Self {
        self.exhaustive = exhaustive;
        self
    }

    #[cfg(feature = "rust-import")]
    pub const fn is_exhaustive(&self) -> bool {
        self.exhaustive
    }

    /// The relation of a projection's parameter, which stands for the
    /// associated type `name` of the trait whose identity is `identity`.
    #[must_use]
    pub fn of_associated(mut self, associated: Option<([u8; 32], ImmutableString)>) -> Self {
        self.associated = associated;
        self
    }

    #[cfg(feature = "rust-import")]
    pub const fn associated(&self) -> Option<&([u8; 32], ImmutableString)> {
        self.associated.as_ref()
    }

    /// The relation of the trait whose definition identity is `identity`.
    #[must_use]
    pub const fn of_trait(mut self, identity: Option<[u8; 32]>) -> Self {
        self.trait_identity = identity;
        self
    }

    #[cfg(feature = "rust-import")]
    pub const fn trait_identity(&self) -> Option<[u8; 32]> {
        self.trait_identity
    }

    pub fn parameter(&self) -> &str {
        &self.parameter
    }

    pub fn arguments(&self) -> &[Pattern] {
        &self.arguments
    }

    pub fn cases(&self) -> &[Case] {
        &self.cases
    }
}

impl Case {
    /// An implementation for `this` with the trait arguments `arguments`.
    #[must_use]
    pub fn new(this: Pattern, arguments: Box<[Pattern]>) -> Self {
        Self {
            this,
            arguments,
            projections: Box::new([]),
        }
    }

    /// The case with its implementation's bounds that fix an associated
    /// type.
    #[must_use]
    pub fn with_projections(mut self, projections: Box<[Projection]>) -> Self {
        self.projections = projections;
        self
    }

    pub const fn this(&self) -> &Pattern {
        &self.this
    }

    pub fn arguments(&self) -> &[Pattern] {
        &self.arguments
    }

    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub fn projections(&self) -> &[Projection] {
        &self.projections
    }
}

/// A deterministic exact structural signature proof.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Fingerprint {
    type_parameters: Box<[(ImmutableString, capability::Set)]>,
    parameters: Box<[host::type_ref::Type]>,
    output: host::type_ref::Type,
}

/// Builds one structural host callable signature.
#[derive(Clone, Debug, Default)]
pub struct Builder {
    type_parameters: Vec<(host::path::Path, capability::Set)>,
    declared: Vec<u32>,
    parameters: Vec<host::type_ref::Type>,
    output: Option<host::type_ref::Type>,
    relations: Vec<Relation>,
    crossing: bool,
    slotted: Vec<u32>,
    instance: Option<host::type_ref::Type>,
    lengths: Vec<ImmutableString>,
    shown: Vec<(ImmutableString, ImmutableString)>,
    outlived: Vec<(ImmutableString, Outlived)>,
}

impl Builder {
    /// Create an empty signature whose output defaults to `()`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            type_parameters: Vec::new(),
            declared: Vec::new(),
            parameters: Vec::new(),
            output: None,
            relations: Vec::new(),
            crossing: false,
            slotted: Vec::new(),
            instance: None,
            lengths: Vec::new(),
            shown: Vec::new(),
            outlived: Vec::new(),
        }
    }

    /// Mark the item's callable parameters as taking a script function as a
    /// slot (D594).
    #[cfg(feature = "rust-import")]
    pub fn crossing(&mut self) -> &mut Self {
        self.crossing = true;
        self
    }

    /// Mark the input at `position` as one only a script function's own
    /// slot fills.
    #[cfg(feature = "rust-import")]
    pub fn slotted(&mut self, position: u32) -> &mut Self {
        self.slotted.push(position);
        self
    }

    /// Declare a type parameter and its exact capability requirements.
    pub fn type_parameter(
        &mut self,
        name: impl Into<ImmutableString>,
        requirements: &[capability::Kind],
    ) -> Result<&mut Self, host::Error> {
        let name = name.into();
        let path = host::path::Path::parse(name.clone())?;
        if path.segments().len() != 1 {
            return Err(host::Error::InvalidTypeParameter(name));
        }
        let requirements = capability::Set::from_explicit(requirements.iter().copied());
        host::type_def::validate_capabilities(&name, requirements)?;
        let index = match self
            .type_parameters
            .binary_search_by(|(candidate, _)| candidate.cmp(&path))
        {
            Ok(_) => {
                return Err(host::Error::DuplicateTypeParameter {
                    item: None,
                    parameter: name,
                });
            }
            Err(index) => index,
        };
        self.type_parameters
            .try_reserve(1)
            .map_err(|_| host::Error::Allocation)?;
        self.declared
            .try_reserve(1)
            .map_err(|_| host::Error::Allocation)?;
        self.type_parameters.insert(index, (path, requirements));
        let index = u32::try_from(index).map_err(|_| host::Error::Allocation)?;
        for position in &mut self.declared {
            if *position >= index {
                *position += 1;
            }
        }
        self.declared.push(index);
        Ok(self)
    }

    /// Mark the declared parameter `name` as a const length (#1330).
    #[cfg(feature = "rust-import")]
    pub fn length(&mut self, name: ImmutableString) -> Result<&mut Self, host::Error> {
        self.lengths
            .try_reserve(1)
            .map_err(|_| host::Error::Allocation)?;
        self.lengths.push(name);
        Ok(self)
    }

    /// Append one positional parameter type.
    pub fn parameter(&mut self, ty: host::type_ref::Type) -> &mut Self {
        self.parameters.push(ty);
        self
    }

    #[cfg(feature = "rust-import")]
    pub fn try_parameter(&mut self, ty: host::type_ref::Type) -> Result<&mut Self, host::Error> {
        self.parameters
            .try_reserve(1)
            .map_err(|_| host::Error::Allocation)?;
        self.parameters.push(ty);
        Ok(self)
    }

    /// Show the declared parameter `name` as rustc spells it, `shown`.
    #[cfg(feature = "rust-import")]
    pub fn shown(
        &mut self,
        name: ImmutableString,
        shown: ImmutableString,
    ) -> Result<&mut Self, host::Error> {
        self.shown
            .try_reserve(1)
            .map_err(|_| host::Error::Allocation)?;
        self.shown.push((name, shown));
        Ok(self)
    }

    /// Mark the declared parameter `name` as one whose one bound but
    /// `Sized` makes it outlive `outlived`.
    #[cfg(feature = "rust-import")]
    pub fn outlived(
        &mut self,
        name: ImmutableString,
        outlived: Outlived,
    ) -> Result<&mut Self, host::Error> {
        self.outlived
            .try_reserve(1)
            .map_err(|_| host::Error::Allocation)?;
        self.outlived.push((name, outlived));
        Ok(self)
    }

    /// Set the callable output type.
    pub fn output(&mut self, ty: host::type_ref::Type) -> &mut Self {
        self.output = Some(ty);
        self
    }

    /// Fix the receiver's type a method's impl fixes.
    #[cfg(feature = "rust-import")]
    pub fn instance(&mut self, ty: host::type_ref::Type) -> &mut Self {
        self.instance = Some(ty);
        self
    }

    /// Add what a bound ties between the type parameters.
    pub fn relation(&mut self, relation: Relation) -> Result<&mut Self, host::Error> {
        self.relations
            .try_reserve(1)
            .map_err(|_| host::Error::Allocation)?;
        self.relations.push(relation);
        Ok(self)
    }

    /// Finish the local signature proof.
    #[must_use]
    pub fn finish(self) -> Definition {
        Definition {
            type_parameters: self.type_parameters.into_boxed_slice(),
            declared: self.declared.into_boxed_slice(),
            parameters: self.parameters.into_boxed_slice(),
            output: self.output.unwrap_or_else(host::type_ref::Type::unit),
            relations: self.relations.into_boxed_slice(),
            crossing: self.crossing,
            slotted: self.slotted.into_boxed_slice(),
            instance: self.instance.map(Box::new),
            lengths: self.lengths.into_boxed_slice(),
            shown: self.shown.into_boxed_slice(),
            outlived: self.outlived.into_boxed_slice(),
        }
    }
}

impl Definition {
    #[cfg(feature = "rust-import")]
    pub(crate) fn retained_bytes(&self) -> Option<usize> {
        let type_parameters = self
            .type_parameters
            .iter()
            .try_fold(0_usize, |bytes, (path, _)| {
                bytes.checked_add(path.retained_bytes()?)
            })?;
        let parameters = self
            .parameters
            .iter()
            .try_fold(0_usize, |bytes, ty| bytes.checked_add(ty.retained_bytes()?))?;
        let output = self
            .output
            .retained_bytes()?
            .checked_sub(std::mem::size_of::<host::type_ref::Type>())?;
        std::mem::size_of::<Self>()
            .checked_add(type_parameters)?
            .checked_add(parameters)?
            .checked_add(output)?
            .checked_add(std::mem::size_of_val::<[u32]>(&self.slotted))
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn fingerprint_retained_bytes(&self) -> Option<usize> {
        let type_parameters = self.type_parameters.iter().try_fold(
            self.type_parameters
                .len()
                .checked_mul(std::mem::size_of::<(ImmutableString, capability::Set)>())?,
            |bytes, (name, _)| bytes.checked_add(name.name().len()),
        )?;
        let parameters = self
            .parameters
            .iter()
            .try_fold(0_usize, |bytes, ty| bytes.checked_add(ty.retained_bytes()?))?;
        let output = self
            .output
            .retained_bytes()?
            .checked_sub(std::mem::size_of::<host::type_ref::Type>())?;
        std::mem::size_of::<Fingerprint>()
            .checked_add(type_parameters)?
            .checked_add(parameters)?
            .checked_add(output)
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn try_clone(&self) -> Result<Self, host::Error> {
        let mut type_parameters = Vec::new();
        type_parameters
            .try_reserve_exact(self.type_parameters.len())
            .map_err(|_| host::Error::Allocation)?;
        for (path, requirements) in &self.type_parameters {
            type_parameters.push((path.try_clone()?, *requirements));
        }
        let mut parameters = Vec::new();
        parameters
            .try_reserve_exact(self.parameters.len())
            .map_err(|_| host::Error::Allocation)?;
        for parameter in &self.parameters {
            parameters.push(parameter.try_clone()?);
        }
        let mut declared = Vec::new();
        declared
            .try_reserve_exact(self.declared.len())
            .map_err(|_| host::Error::Allocation)?;
        declared.extend_from_slice(&self.declared);
        Ok(Self {
            type_parameters: type_parameters.into_boxed_slice(),
            declared: declared.into_boxed_slice(),
            parameters: parameters.into_boxed_slice(),
            output: self.output.try_clone()?,
            relations: self.relations.clone(),
            crossing: self.crossing,
            slotted: self.slotted.clone(),
            instance: self
                .instance
                .as_ref()
                .map(|ty| ty.try_clone().map(Box::new))
                .transpose()?,
            lengths: self.lengths.clone(),
            shown: self.shown.clone(),
            outlived: self.outlived.clone(),
        })
    }

    /// Whether a script function fills a callable parameter as a slot
    /// (D594).
    #[cfg(feature = "rust-import")]
    pub const fn crossing(&self) -> bool {
        self.crossing
    }

    /// The inputs, by position, that only a script function's own slot
    /// fills.
    #[cfg(feature = "rust-import")]
    pub fn slotted(&self) -> &[u32] {
        &self.slotted
    }

    /// How rustc spells the type parameter `name`: `name` itself, unless
    /// the importer names it, as an argument's `impl Trait`.
    #[cfg(feature = "rust-import")]
    pub fn shown<'a>(&'a self, name: &'a str) -> &'a str {
        self.shown
            .iter()
            .find(|(declared, _)| declared.as_str() == name)
            .map_or(name, |(_, shown)| shown.as_str())
    }

    /// The lifetime the type parameter `name` outlives, where that is its
    /// one bound but `Sized`.
    #[must_use]
    pub fn outlived(&self, name: &str) -> Option<Outlived> {
        self.outlived
            .iter()
            .find(|(declared, _)| declared.as_str() == name)
            .map(|(_, outlived)| *outlived)
    }

    /// What the item's bounds tie between its type parameters.
    pub fn relations(&self) -> &[Relation] {
        &self.relations
    }

    /// Return the positional parameter types.
    #[must_use]
    pub const fn parameters(&self) -> &[host::type_ref::Type] {
        &self.parameters
    }

    /// Return the output type.
    #[must_use]
    pub const fn output(&self) -> &host::type_ref::Type {
        &self.output
    }

    /// Whether a parameter is a callable, as a closure argument is.
    #[cfg(feature = "rust-import")]
    pub fn takes_callable(&self) -> bool {
        self.parameters
            .iter()
            .any(|parameter| match parameter.shape() {
                host::type_ref::Shape::Callable { .. } => true,
                // An `Option` of a closure, as `on_toggle_maybe(Option<F>)`,
                // or a borrow of one, as a borrowed callable's object is read
                // (`&mut dyn FnMut(..)` of iced's `Operation::traverse`).
                host::type_ref::Shape::Option(inner)
                | host::type_ref::Shape::Reference { target: inner, .. } => {
                    matches!(inner.shape(), host::type_ref::Shape::Callable { .. })
                }
                _ => false,
            })
    }

    /// Return the requirements attached to a declared type parameter.
    #[must_use]
    pub fn requirements(&self, parameter: &str) -> Option<capability::Set> {
        let parameter = host::path::Path::parse(parameter).ok()?;
        self.type_parameters
            .binary_search_by(|(candidate, _)| candidate.cmp(&parameter))
            .ok()
            .map(|index| self.type_parameters[index].1)
    }

    /// The type parameters' names in the order the item declares them,
    /// the order of a turbofish and of an imported instance's types.
    pub fn declared_type_parameters(&self) -> impl Iterator<Item = ImmutableString> + '_ {
        self.declared_parameters()
            .filter(|name| !self.lengths.contains(name))
    }

    /// The const length parameters' names in the order the item declares
    /// them, the order of an imported instance's constants (#1330).
    #[cfg(feature = "rust-import")]
    pub fn declared_length_parameters(&self) -> impl Iterator<Item = ImmutableString> + '_ {
        self.declared_parameters()
            .filter(|name| self.lengths.contains(name))
    }

    fn declared_parameters(&self) -> impl Iterator<Item = ImmutableString> + '_ {
        self.declared.iter().filter_map(|index| {
            self.type_parameters
                .get(*index as usize)
                .map(|(name, _)| name.to_string().into())
        })
    }

    pub fn type_parameters(
        &self,
    ) -> impl ExactSizeIterator<Item = (ImmutableString, capability::Set)> + '_ {
        self.type_parameters
            .iter()
            .map(|(name, requirements)| (name.to_string().into(), *requirements))
    }

    pub fn same_inputs(&self, other: &Self) -> Result<bool, host::Error> {
        if self.parameters.len() != other.parameters.len() {
            return Ok(false);
        }
        let mut mappings = Vec::new();
        for (left, right) in self.parameters.iter().zip(&other.parameters) {
            if !same_input_type(
                left,
                right,
                &self.type_parameters,
                &other.type_parameters,
                &mut mappings,
            )? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Produce this signature's deterministic exact structural proof.
    #[must_use]
    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint {
            type_parameters: self
                .type_parameters
                .iter()
                .map(|(name, capabilities)| (name.to_string().into(), *capabilities))
                .collect(),
            parameters: self.parameters.clone(),
            output: self.output.clone(),
        }
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn try_fingerprint(&self) -> Result<Fingerprint, host::Error> {
        let mut type_parameters = Vec::new();
        type_parameters
            .try_reserve_exact(self.type_parameters.len())
            .map_err(|_| host::Error::Allocation)?;
        for (name, capabilities) in &self.type_parameters {
            type_parameters.push((name.name_owned(), *capabilities));
        }
        let mut parameters = Vec::new();
        parameters
            .try_reserve_exact(self.parameters.len())
            .map_err(|_| host::Error::Allocation)?;
        for parameter in &self.parameters {
            parameters.push(parameter.try_clone()?);
        }
        Ok(Fingerprint {
            type_parameters: type_parameters.into_boxed_slice(),
            parameters: parameters.into_boxed_slice(),
            output: self.output.try_clone()?,
        })
    }

    pub(crate) fn resolve(
        &self,
        root: &host::path::Path,
        declared: &dyn host::declared::Declared,
        item: &host::path::Path,
    ) -> Result<Self, host::Error> {
        let mut parameters = Vec::new();
        parameters
            .try_reserve_exact(self.parameters.len())
            .map_err(|_| host::Error::Allocation)?;
        for ty in &self.parameters {
            parameters.push(ty.resolve(root, declared, &self.type_parameters, item)?);
        }
        let output = self
            .output
            .resolve(root, declared, &self.type_parameters, item)?;
        #[cfg(feature = "rust-import")]
        let type_parameters = {
            let mut parameters = Vec::new();
            parameters
                .try_reserve_exact(self.type_parameters.len())
                .map_err(|_| host::Error::Allocation)?;
            for (name, requirements) in &self.type_parameters {
                parameters.push((
                    name.try_clone().map_err(|_| host::Error::Allocation)?,
                    *requirements,
                ));
            }
            parameters.into_boxed_slice()
        };
        #[cfg(not(feature = "rust-import"))]
        let type_parameters = self.type_parameters.clone();
        let instance = self
            .instance
            .as_ref()
            .map(|ty| {
                ty.resolve(root, declared, &self.type_parameters, item)
                    .map(Box::new)
            })
            .transpose()?;
        Ok(Self {
            type_parameters,
            declared: self.declared.clone(),
            parameters: parameters.into_boxed_slice(),
            output,
            relations: self.relations.clone(),
            crossing: self.crossing,
            slotted: self.slotted.clone(),
            instance,
            lengths: self.lengths.clone(),
            shown: self.shown.clone(),
            outlived: self.outlived.clone(),
        })
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn resolve_imported<A: host::ImportAllocation + ?Sized>(
        mut self,
        root: &host::path::Path,
        declared: &dyn host::declared::Declared,
        item: &host::path::Path,
        allocation: &mut A,
    ) -> Result<Self, host::Error> {
        for ty in &mut self.parameters {
            ty.resolve_imported(root, declared, &self.type_parameters, item, allocation)?;
        }
        self.output
            .resolve_imported(root, declared, &self.type_parameters, item, allocation)?;
        if let Some(instance) = &mut self.instance {
            instance.resolve_imported(root, declared, &self.type_parameters, item, allocation)?;
        }
        Ok(self)
    }

    /// The receiver's type a method's impl fixes, when it does.
    #[cfg(feature = "rust-import")]
    pub fn instance(&self) -> Option<&host::type_ref::Type> {
        self.instance.as_deref()
    }

    pub(crate) fn external_types(&self) -> Vec<&host::type_def::Export> {
        let mut exports = Vec::new();
        for parameter in &self.parameters {
            parameter.collect_exports(&mut exports);
        }
        self.output.collect_exports(&mut exports);
        if let Some(instance) = &self.instance {
            instance.collect_exports(&mut exports);
        }
        exports
    }
}

fn same_input_type(
    left: &host::type_ref::Type,
    right: &host::type_ref::Type,
    left_parameters: &[(host::path::Path, capability::Set)],
    right_parameters: &[(host::path::Path, capability::Set)],
    mappings: &mut Vec<(usize, usize)>,
) -> Result<bool, host::Error> {
    use host::type_ref::Shape;

    fn same_types(
        left: &[host::type_ref::Type],
        right: &[host::type_ref::Type],
        left_parameters: &[(host::path::Path, capability::Set)],
        right_parameters: &[(host::path::Path, capability::Set)],
        mappings: &mut Vec<(usize, usize)>,
    ) -> Result<bool, host::Error> {
        if left.len() != right.len() {
            return Ok(false);
        }
        for (left, right) in left.iter().zip(right) {
            if !same_input_type(left, right, left_parameters, right_parameters, mappings)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    Ok(match (left.shape(), right.shape()) {
        (Shape::Unit, Shape::Unit) => true,
        (Shape::Builtin(left), Shape::Builtin(right)) => left == right,
        (Shape::Tuple(left), Shape::Tuple(right)) => {
            same_types(left, right, left_parameters, right_parameters, mappings)?
        }
        (Shape::Keyed(left_kind, left), Shape::Keyed(right_kind, right)) => {
            left_kind == right_kind
                && same_types(left, right, left_parameters, right_parameters, mappings)?
        }
        (Shape::Cell(left_kind, left), Shape::Cell(right_kind, right)) => {
            left_kind == right_kind
                && same_input_type(left, right, left_parameters, right_parameters, mappings)?
        }
        (Shape::Counted(left_arc, left), Shape::Counted(right_arc, right))
        | (Shape::Weak(left_arc, left), Shape::Weak(right_arc, right)) => {
            left_arc == right_arc
                && same_input_type(left, right, left_parameters, right_parameters, mappings)?
        }
        (Shape::Option(left), Shape::Option(right))
        | (Shape::Iter(left), Shape::Iter(right))
        | (Shape::Boxed(left), Shape::Boxed(right))
        | (Shape::JoinHandle(left), Shape::JoinHandle(right))
        | (Shape::Range(left), Shape::Range(right))
        | (Shape::RangeInclusive(left), Shape::RangeInclusive(right)) => {
            same_input_type(left, right, left_parameters, right_parameters, mappings)?
        }
        (
            Shape::Reference {
                mutable: left_mutable,
                target: left,
            },
            Shape::Reference {
                mutable: right_mutable,
                target: right,
            },
        ) => {
            left_mutable == right_mutable
                && same_input_type(left, right, left_parameters, right_parameters, mappings)?
        }
        (Shape::Result(left_ok, left_err), Shape::Result(right_ok, right_err)) => {
            same_input_type(
                left_ok,
                right_ok,
                left_parameters,
                right_parameters,
                mappings,
            )? && same_input_type(
                left_err,
                right_err,
                left_parameters,
                right_parameters,
                mappings,
            )?
        }
        (
            Shape::Array {
                element: left,
                sequence: left_sequence,
            },
            Shape::Array {
                element: right,
                sequence: right_sequence,
            },
        ) => {
            left_sequence == right_sequence
                && same_input_type(left, right, left_parameters, right_parameters, mappings)?
        }
        (
            Shape::Callable {
                input: left_input,
                output: left_output,
            },
            Shape::Callable {
                input: right_input,
                output: right_output,
            },
        ) => {
            if !same_input_type(
                left_input,
                right_input,
                left_parameters,
                right_parameters,
                mappings,
            )? {
                false
            } else {
                same_input_type(
                    left_output,
                    right_output,
                    left_parameters,
                    right_parameters,
                    mappings,
                )?
            }
        }
        #[cfg(feature = "rust-import")]
        (
            Shape::ImportedFunctionItem {
                input: left_input,
                output: left_output,
            },
            Shape::ImportedFunctionItem {
                input: right_input,
                output: right_output,
            },
        ) => {
            if !same_input_type(
                left_input,
                right_input,
                left_parameters,
                right_parameters,
                mappings,
            )? {
                false
            } else {
                same_input_type(
                    left_output,
                    right_output,
                    left_parameters,
                    right_parameters,
                    mappings,
                )?
            }
        }
        (
            Shape::Registered {
                path: left_path,
                arguments: left_arguments,
            },
            Shape::Registered {
                path: right_path,
                arguments: right_arguments,
            },
        ) => {
            left_path == right_path
                && same_types(
                    left_arguments,
                    right_arguments,
                    left_parameters,
                    right_parameters,
                    mappings,
                )?
        }
        #[cfg(feature = "rust-import")]
        (
            Shape::Imported {
                identity: left_identity,
                arguments: left_arguments,
            },
            Shape::Imported {
                identity: right_identity,
                arguments: right_arguments,
            },
        ) => {
            left_identity == right_identity
                && same_types(
                    left_arguments,
                    right_arguments,
                    left_parameters,
                    right_parameters,
                    mappings,
                )?
        }
        (
            Shape::External {
                export: left_export,
                arguments: left_arguments,
            },
            Shape::External {
                export: right_export,
                arguments: right_arguments,
            },
        ) => {
            left_export == right_export
                && same_types(
                    left_arguments,
                    right_arguments,
                    left_parameters,
                    right_parameters,
                    mappings,
                )?
        }
        (Shape::Parameter(left), Shape::Parameter(right)) => {
            let left_index = left_parameters
                .binary_search_by(|(candidate, _)| candidate.cmp(left))
                .ok();
            let right_index = right_parameters
                .binary_search_by(|(candidate, _)| candidate.cmp(right))
                .ok();
            let (Some(left_index), Some(right_index)) = (left_index, right_index) else {
                return Ok(false);
            };
            if left_parameters[left_index].1 != right_parameters[right_index].1 {
                return Ok(false);
            }
            if let Some((_, mapped)) = mappings.iter().find(|(left, _)| *left == left_index) {
                return Ok(*mapped == right_index);
            }
            if mappings.iter().any(|(_, right)| *right == right_index) {
                return Ok(false);
            }
            mappings
                .try_reserve(1)
                .map_err(|_| host::Error::Allocation)?;
            mappings.push((left_index, right_index));
            true
        }
        _ => false,
    })
}

impl Fingerprint {
    #[cfg(feature = "rust-import")]
    pub(crate) fn retained_bytes(&self) -> Option<usize> {
        let type_parameters = self.type_parameters.iter().try_fold(
            self.type_parameters
                .len()
                .checked_mul(std::mem::size_of::<(ImmutableString, capability::Set)>())?,
            |bytes, (name, _)| bytes.checked_add(name.len()),
        )?;
        let parameters = self
            .parameters
            .iter()
            .try_fold(0_usize, |bytes, ty| bytes.checked_add(ty.retained_bytes()?))?;
        let output = self
            .output
            .retained_bytes()?
            .checked_sub(std::mem::size_of::<host::type_ref::Type>())?;
        std::mem::size_of::<Self>()
            .checked_add(type_parameters)?
            .checked_add(parameters)?
            .checked_add(output)
    }
}

impl crate::digest::Write for Fingerprint {
    fn write(&self, writer: &mut crate::digest::Writer) -> Result<(), crate::digest::Error> {
        use crate::digest::write_slice;

        writer.tag(0x2400);
        writer.tag(0x2401);
        writer.count(self.type_parameters.len());
        for (name, capabilities) in &self.type_parameters {
            writer.tag(0x2410);
            writer.tag(0x2411);
            writer.text(name);
            writer.tag(0x2412);
            capabilities.write(writer)?;
        }
        writer.tag(0x2402);
        write_slice(writer, &self.parameters)?;
        writer.tag(0x2403);
        self.output.write(writer)?;
        Ok(())
    }
}
