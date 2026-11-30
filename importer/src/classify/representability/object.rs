//! A trait object of a crate's trait behind a pointer, as tracing-core's
//! `Identifier(&'static dyn Callsite)` holds one: `&'static dyn Trait`,
//! `&'a dyn Trait` or `Box<dyn Trait>`, with its auto traits (D872).
//!
//! Native code makes the object. A program's value coerced to one crosses
//! tagged with the type it was coerced from ([`tag`]); the runner's adapter
//! finds that type among the crate's impls of the trait and coerces its
//! value, as rustc coerces it.

use serde::{Deserialize, Serialize};

use super::convert::Type;

/// The pointer an object is behind.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Pointer {
    /// `&'static dyn Trait`: a static's place, or an object native code
    /// gave, which lives as long as the program.
    Lasting,
    /// `&'a dyn Trait`, lent for a call.
    Shared,
    /// `&'a mut dyn Trait`, lent for a call, as iced lends a widget's
    /// `operate` its `&mut dyn Operation`.
    Mutable,
    /// `Box<dyn Trait>`, which owns its value.
    Boxed,
    /// `Pin<Box<dyn Trait>>`: a [`Pointer::Boxed`] with a pin tag, as
    /// futures's `BoxStream` is (D1142.2). Native code makes and pins it;
    /// the runner moves only the box, never its value, and never pins a
    /// box again.
    Pinned,
    /// `Rc<dyn Trait>`, which shares its value (#1304).
    Rc,
    /// `Arc<dyn Trait>`, which shares its value across threads (#1304).
    Arc,
    /// The runner's one stand-in for the trait, a sized type that owns a
    /// program's value of any type and implements the trait by calling
    /// the value's impl: what a crate's `T: Trait` is where the program's
    /// value fills it, so no runner is built for the value's type (#2698).
    StandIn,
}

impl Pointer {
    /// Whether the object owns its value, as a `Box`, `Rc` or `Arc` does,
    /// rather than borrowing it.
    #[must_use]
    pub const fn owns(self) -> bool {
        matches!(
            self,
            Self::Boxed | Self::Pinned | Self::Rc | Self::Arc | Self::StandIn
        )
    }
}

/// An auto trait an object names beside its trait.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Auto {
    Send,
    Sync,
}

impl Auto {
    /// Its Rust path.
    #[must_use]
    pub const fn rust_path(self) -> &'static str {
        match self {
            Self::Send => "::core::marker::Send",
            Self::Sync => "::core::marker::Sync",
        }
    }
}

/// An associated type an object binds, as `Item = T` of `dyn Stream<Item =
/// T>`: the associated type's name and the type it is.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Binding {
    name: Box<str>,
    ty: Type,
}

impl Binding {
    #[must_use]
    pub const fn new(name: Box<str>, ty: Type) -> Self {
        Self { name, ty }
    }

    /// The associated type's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The type it is bound to.
    #[must_use]
    pub const fn ty(&self) -> &Type {
        &self.ty
    }
}

/// `dyn Trait<arguments, bindings> + auto` behind `pointer`.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Object {
    pointer: Pointer,
    principal: crate::surface::identity::Definition,
    arguments: Box<[Type]>,
    /// The associated types it binds, by name (D1142.4).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    bindings: Box<[Binding]>,
    auto: Box<[Auto]>,
    /// What a program's function or closure fills the trait with, when the
    /// crate implements it for every callable of one signature, as iced's
    /// `impl<T: Fn(Input, &Theme) -> Style> Highlighter<Input, Theme> for
    /// T` (#1981).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    call: Option<Box<Call>>,
}

/// One method of a trait's vtable, each of the trait's parameters by
/// position: what the runner's stand-in for the trait implements, at an
/// object's arguments, by calling the program's impl (#2698).
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Method {
    name: Box<str>,
    receiver: crate::surface::instance::ImplReceiver,
    inputs: Box<[Type]>,
    output: Type,
    /// Whether the trait gives the method a body, which a program's impl
    /// that writes none runs.
    provided: bool,
    /// The inputs, by position, borrowed at the receiver's lifetime where
    /// the output names it, as iced's `overlay<'b>(&'b mut self, tree:
    /// &'b mut Tree, ..)` takes its tree: the output borrows them as long
    /// as it borrows the receiver.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    kept: Box<[u32]>,
}

impl Method {
    #[must_use]
    pub(crate) fn new(
        name: Box<str>,
        receiver: crate::surface::instance::ImplReceiver,
        inputs: Box<[Type]>,
        output: Type,
        provided: bool,
    ) -> Self {
        Self {
            name,
            receiver,
            inputs,
            output,
            provided,
            kept: Box::new([]),
        }
    }

    /// The method, whose output borrows the inputs at `kept` as long as it
    /// borrows the receiver.
    #[must_use]
    pub(crate) fn with_kept(self, kept: Box<[u32]>) -> Self {
        Self { kept, ..self }
    }

    /// The inputs, by position, its output borrows as long as it borrows
    /// the receiver.
    #[must_use]
    pub fn kept(&self) -> &[u32] {
        &self.kept
    }

    /// The method's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How it takes `self`.
    #[must_use]
    pub const fn receiver(&self) -> crate::surface::instance::ImplReceiver {
        self.receiver
    }

    /// Its inputs after `self`, in order.
    #[must_use]
    pub fn inputs(&self) -> &[Type] {
        &self.inputs
    }

    #[must_use]
    pub const fn output(&self) -> &Type {
        &self.output
    }

    /// Whether the trait gives it a body.
    #[must_use]
    pub const fn provided(&self) -> bool {
        self.provided
    }

    /// The method with each `Parameter(index)` of its trait's replaced by
    /// what `given` gives for it, or `None` when it gives nothing for one.
    #[must_use]
    pub fn with_parameters(&self, given: &impl Fn(u32) -> Option<Type>) -> Option<Self> {
        Some(Self {
            inputs: self
                .inputs
                .iter()
                .map(|input| input.with_parameters(given))
                .collect::<Option<_>>()?,
            output: self.output.with_parameters(given)?,
            ..self.clone()
        })
    }
}

/// A supertrait of a trait whose vtable the runner's stand-in implements
/// (#2698), as iced's `Widget` has `widget::Meta`: its identity, the path
/// the runner names it by through the crate that defines it, and its
/// methods, which name no type but `Self`.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Supertrait {
    #[serde(with = "crate::hex")]
    identity: [u8; 32],
    path: Box<str>,
    methods: Box<[Method]>,
}

impl Supertrait {
    #[must_use]
    pub(crate) const fn new(identity: [u8; 32], path: Box<str>, methods: Box<[Method]>) -> Self {
        Self {
            identity,
            path,
            methods,
        }
    }

    /// The supertrait's identity.
    #[must_use]
    pub const fn identity(&self) -> &[u8; 32] {
        &self.identity
    }

    /// Its Rust path, through the crate that defines it.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Its methods.
    #[must_use]
    pub fn methods(&self) -> &[Method] {
        &self.methods
    }

    /// The key the stand-in calls the value's impl of its method `name`
    /// by, the supertrait at `position` among its trait's: the method's
    /// name after the position, as no method of the trait's own is.
    #[must_use]
    pub fn key(position: usize, name: &str) -> String {
        format!("{position}::{name}")
    }
}

/// The inputs and output of the `Fn` bound of a trait's one impl for every
/// callable, at the object's arguments: a program's callable coerced to
/// the object runs with these, as the impl's methods call it.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Call {
    inputs: Box<[Type]>,
    output: Type,
}

impl Call {
    #[must_use]
    pub const fn new(inputs: Box<[Type]>, output: Type) -> Self {
        Self { inputs, output }
    }

    /// The callable's inputs, in order.
    #[must_use]
    pub fn inputs(&self) -> &[Type] {
        &self.inputs
    }

    /// The callable's output.
    #[must_use]
    pub const fn output(&self) -> &Type {
        &self.output
    }
}

impl Object {
    /// The object of the trait `principal` at `arguments`.
    #[must_use]
    pub fn new(
        pointer: Pointer,
        principal: crate::surface::identity::Definition,
        arguments: Box<[Type]>,
        mut auto: Vec<Auto>,
    ) -> Self {
        auto.sort_unstable();
        auto.dedup();
        Self {
            pointer,
            principal,
            arguments,
            bindings: Box::default(),
            auto: auto.into_boxed_slice(),
            call: None,
        }
    }

    /// This object, which binds `bindings`, in their names' order.
    #[must_use]
    pub fn with_bindings(self, mut bindings: Vec<Binding>) -> Self {
        bindings.sort_unstable();
        Self {
            bindings: bindings.into_boxed_slice(),
            ..self
        }
    }

    /// This object, which a program's callable fills by `call`.
    #[must_use]
    pub fn with_call(self, call: Option<Call>) -> Self {
        Self {
            call: call.map(Box::new),
            ..self
        }
    }

    /// This object behind `pointer`.
    #[must_use]
    pub fn behind(&self, pointer: Pointer) -> Self {
        Self {
            pointer,
            ..self.clone()
        }
    }

    /// This object with each of its trait's arguments mapped by `map`.
    pub(crate) fn try_map<E>(
        &self,
        mut map: impl FnMut(&Type) -> Result<Type, E>,
    ) -> Result<Self, E> {
        let call = match &self.call {
            Some(call) => Some(Box::new(Call {
                inputs: call.inputs.iter().map(&mut map).collect::<Result<_, _>>()?,
                output: map(&call.output)?,
            })),
            None => None,
        };
        Ok(Self {
            pointer: self.pointer,
            principal: self.principal,
            arguments: self
                .arguments
                .iter()
                .map(&mut map)
                .collect::<Result<_, _>>()?,
            bindings: self
                .bindings
                .iter()
                .map(|binding| {
                    Ok(Binding {
                        name: binding.name.clone(),
                        ty: map(&binding.ty)?,
                    })
                })
                .collect::<Result<_, _>>()?,
            auto: self.auto.clone(),
            call,
        })
    }

    #[must_use]
    pub const fn pointer(&self) -> Pointer {
        self.pointer
    }

    /// The trait's identity.
    #[must_use]
    pub const fn principal(&self) -> &crate::surface::identity::Definition {
        &self.principal
    }

    /// The trait's type arguments.
    #[must_use]
    pub fn arguments(&self) -> &[Type] {
        &self.arguments
    }

    /// The associated types it binds, by name.
    #[must_use]
    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    #[must_use]
    pub fn auto(&self) -> &[Auto] {
        &self.auto
    }

    /// What a program's callable fills the trait with, when one does.
    #[must_use]
    pub fn call(&self) -> Option<&Call> {
        self.call.as_deref()
    }

    /// Each type the object names: its trait's arguments, its bindings,
    /// and the inputs and output of its call.
    pub fn types(&self) -> impl Iterator<Item = &Type> {
        self.arguments
            .iter()
            .chain(self.bindings.iter().map(|binding| &binding.ty))
            .chain(
                self.call
                    .iter()
                    .flat_map(|call| call.inputs.iter().chain([&call.output])),
            )
    }
}

/// The tag of the program's function or closure coerced to an object of a
/// trait the crate implements for every callable ([`Object::call`]): the
/// adapter makes a Rust closure that calls it, which the impl takes.
pub const CALLABLE: &str = "fn";

/// The tag of a program's value of any type coerced to an object of a
/// crate's trait: the runner's one stand-in for the trait holds it and
/// calls its impl (`Object::methods`, #2698).
pub const PROGRAM: &str = "program";

/// The tag of the program's `format_args!` coerced to an object, core's
/// `fmt::Arguments<'_>`, which the adapter formats where the call runs.
pub const ARGUMENTS: &str = "fmt::Arguments";

/// The tag a program's value coerced to an object crosses with: the type
/// it was coerced from, a number, `bool` or `char` by its Rust name,
/// `format_args!` as [`ARGUMENTS`], a crate type with no parameters by its
/// identity. `None` for another type, which no impl the adapter knows is
/// for.
#[must_use]
pub fn tag(ty: &Type) -> Option<String> {
    use std::fmt::Write as _;
    match ty {
        // The program's `format_args!` (#1561).
        Type::Builtin(super::convert::Builtin::Arguments) => Some(ARGUMENTS.to_owned()),
        Type::Builtin(builtin) => builtin.rust_name().map(str::to_owned),
        Type::Nominal {
            definition,
            arguments,
        } if arguments.is_empty() => {
            let mut text = String::from("#");
            for byte in definition.as_bytes() {
                write!(text, "{byte:02x}").ok()?;
            }
            Some(text)
        }
        _ => None,
    }
}
