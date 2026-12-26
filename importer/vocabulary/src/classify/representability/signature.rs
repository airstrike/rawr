//! Admitted declared generic and callable signature vocabulary.

use std::sync::Arc;

use rawr_identity::signature::Scope;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Parameter {
    index: u32,
    name: Box<str>,
    kind: Kind,
    /// A type's defaulted parameter (`Hsl<S = Srgb>`): what a type written
    /// without the argument takes.
    default: Option<super::convert::Type>,
    /// The derivable std traits its bounds name (`T: Clone`): the script
    /// type that fills it must implement them, as rustc requires of the
    /// type it erases to `Value` (review 3).
    bounds: Box<[Box<str>]>,
    /// An argument's `impl Trait` other than a callable, as Freya's
    /// `width(impl Into<Size>)` takes: its name is [`argument_impl_name`],
    /// the call's argument fills it, and no turbofish names it (E0632).
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    argument_impl: bool,
    /// A `&str` fills it only at `'static`, as rustc requires of a literal
    /// passed to iced's `title(impl Title<State>)`, which iced implements
    /// for `&'static str`: by its `T: 'static` bound, or because its
    /// trait's impl for a string reference is at `'static`. The string
    /// lives for the program, as a literal does.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    static_str: bool,
    /// The lifetime its one bound but `Sized` makes it outlive, as
    /// `Message: 'a` of events' `plaque<'a, Message: 'a>`: rustc's next
    /// solver blames that bound first when nothing infers it (E0284).
    #[serde(default, skip_serializing_if = "crate::written::none")]
    outlived: Option<Outlived>,
    /// How rustc spells a parameter Rawr names for it, as `impl Into<Size>`
    /// or `<S as Future>::Output`: what a message shows, where `name` is
    /// what a signature declares.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    shown: Option<Box<str>>,
}

/// The name a signature declares an argument's `impl Trait` by. rustc names
/// it by its bounds, which two arguments can share and no path can spell.
/// It is reserved, as Rawr's generated names are, so no crate's own
/// parameter is named the same.
#[must_use]
pub fn argument_impl_name(index: u32) -> Box<str> {
    format!("{RESERVED}impl_{index}").into_boxed_str()
}

/// The index of the parameter [`argument_impl_name`] names `name`, when
/// it is such a name.
#[must_use]
pub fn argument_impl_index(name: &str) -> Option<u32> {
    name.strip_prefix(RESERVED)?
        .strip_prefix("impl_")?
        .parse()
        .ok()
}

/// The name a signature declares a borrowed trait-object input's own
/// parameter by ([`OBJECT_INPUT`]), apart from a declared `impl Trait`'s:
/// the object, which is unsized, may fill it.
#[must_use]
pub fn object_input_name(index: u32) -> Box<str> {
    format!("{RESERVED}object_{index}").into_boxed_str()
}

/// Whether `name` is a borrowed trait-object input's own parameter's
/// ([`object_input_name`]).
#[must_use]
pub fn is_object_input(name: &str) -> bool {
    name.strip_prefix(RESERVED)
        .and_then(|rest| rest.strip_prefix("object_"))
        .is_some_and(|index| index.parse::<u32>().is_ok())
}

/// The name a signature declares the synthetic parameter `identity`
/// ([`projection_output`]) by: its parameter's index and its ordinal. It
/// is reserved, as [`argument_impl_name`]'s is, so a crate's own `SOutput`
/// beside its future parameter `S` is no second `S::Output`.
#[must_use]
pub fn synthetic_name(identity: u32) -> Box<str> {
    let parameter = identity & PROJECTED_PARAMETER;
    let ordinal = (identity & !FUTURE_OUTPUT) >> 20;
    format!("{RESERVED}projected_{parameter}_{ordinal}").into_boxed_str()
}

/// The name a type's facade gives the `Output` of the future that fills
/// its type parameter at `position`, as `T::Output` of tokio's `impl<T:
/// Future> Future for Timeout<T>` names it: reserved, as
/// [`synthetic_name`]'s is.
#[must_use]
pub fn awaited_name(position: usize) -> Box<str> {
    format!("{RESERVED}awaited_{position}").into_boxed_str()
}

/// A type's `parameters` and, after them, the [`future_output`] of each,
/// by its [`awaited_name`]: what the `Output` of the type's own `impl
/// Future` may name.
#[must_use]
pub fn with_awaited(parameters: &[Parameter]) -> Vec<Parameter> {
    let awaited = parameters.iter().enumerate().map(|(position, parameter)| {
        Parameter::new(
            future_output(parameter.index()),
            awaited_name(position),
            Kind::Type,
        )
    });
    parameters.iter().cloned().chain(awaited).collect()
}

/// What each synthetic parameter's name starts with, as Rawr's generated
/// names do, which no crate writes.
const RESERVED: &str = "__rawr_";

/// The bits of a synthetic parameter's identity that are its parameter's
/// index.
const PROJECTED_PARAMETER: u32 = (1 << 20) - 1;

/// The std traits a type parameter's bound names that a script type
/// implements or not, and an imported type reports: what an erased
/// parameter's bounds keep.
pub const DERIVABLE: [&str; 7] = [
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "PartialEq",
    "Eq",
    "Hash",
];

/// The lifetime a type parameter's bound makes it outlive
/// ([`Parameter::outlived`]).
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Outlived {
    /// `T: 'static`.
    Static,
    /// A lifetime parameter of the item's, as `T: 'a`.
    Parameter,
}

/// One admitted generic substitution kind.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Kind {
    Type,
    Constant,
    Callable,
    /// `F: Future`: a script future fills it as `rawr::future::Script`, and
    /// the instance writes it `_` (D527). Its `F::Output` is the synthetic
    /// type parameter [`future_output`] names.
    Future,
}

/// The bit that marks a synthetic type parameter: the `Output` of the
/// future parameter in its low bits (D527).
pub const FUTURE_OUTPUT: u32 = 0x8000_0000;

/// The name's prefix of the type parameter a borrowed trait-object input
/// (`&dyn Trait`) is read as before it is renamed ([`object_input_name`]).
pub const OBJECT_INPUT: &str = "impl dyn#";

/// The synthetic parameter that stands for `F::Output` of the future
/// parameter at `index`.
#[must_use]
pub const fn future_output(index: u32) -> u32 {
    FUTURE_OUTPUT | index
}

/// The synthetic parameter that stands for the `ordinal`th associated type
/// a signature projects from the type parameter at `index`, as `P::State`
/// and `P::Message` of iced's `Application<P>::subscription`. The first is
/// [`future_output`]'s.
#[must_use]
pub const fn projection_output(index: u32, ordinal: u32) -> u32 {
    FUTURE_OUTPUT | (ordinal << 20) | index
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Signature {
    parameters: Box<[Parameter]>,
    inputs: Box<[super::convert::Type]>,
    output: super::convert::Type,
    /// What its bounds tie between its type parameters, as rustc's trait
    /// selection reads them.
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    relations: Box<[Relation]>,
    /// A method whose Rust output is a borrow guard: `output` is the type
    /// the guard dereferences to, which each call reaches only while the
    /// guard lives inside it.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    guard: Option<Guard>,
    /// A method with a `guard` whose Rust output is the reference it lends
    /// from its receiver, `&T`, rather than a guard type that dereferences
    /// to `T`, as `RefCell::borrow`'s `Ref` does: a receiver that lives as
    /// long as the runner lends its `&T` for as long.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    lent_output: bool,
    /// An item whose output borrows what the call takes, which it runs in
    /// a native scope frame (D558 tier 1).
    #[serde(default, skip_serializing_if = "crate::written::none")]
    scope: Option<Scope>,
    /// The receiver's type, for a method of an impl that fixes its type's
    /// arguments, as quick-xml's `Reader::read_event` in `impl<'a>
    /// Reader<&'a [u8]>`: the instance the bridge reaches it at.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    instance: Option<super::convert::Type>,
    /// The trait a method of a trait impl is called through, at the impl's
    /// arguments, when the impl has parameters its type doesn't name, as
    /// `Renderer` of `impl<.., Renderer> Widget<Message, Theme, Renderer>
    /// for Button<..>`: the method's own type can't fix them, and the trait
    /// path names them, as `<_ as Widget<Part>>::map` does.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    through: Option<super::convert::Type>,
    /// The std path of `through`'s trait, as `core::convert::From`, when
    /// std declares it: no facade names it, and half's `bf16` has `From::
    /// from` beside num-traits' `NumCast::from` (#2698).
    #[serde(default, skip_serializing_if = "crate::written::none")]
    through_std: Option<Box<str>>,
    /// The inputs, by position, taken by value at a type whose arguments
    /// name `'static`, as futures' `spawn_obj(FutureObj<'static, ()>)`:
    /// only a value that lives as long as the runner fills it, never one of
    /// a scope frame's region.
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    lasting: Box<[u32]>,
    /// The associated types each opaque `impl Trait` type the output names
    /// binds, as `application(..)`'s `impl Program<State = S, Message =
    /// M>` binds `State` and `Message`: each is one of the opaque type's
    /// arguments, after the ones it captures.
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    opaques: Box<[Opaque]>,
    /// The inputs, by position, whose borrows the output keeps for as long
    /// as it lives, as `view<'a>(items: &'a [Item]) -> impl Show + 'a`
    /// keeps `items`: a shared reference to crate values at a lifetime the
    /// output names.
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    lends: Box<[u32]>,
    /// The inputs, by position, written as a shared reference at
    /// `'static`, as `State::new(blocks: &'static [Block])` takes one: only
    /// a value that lives as long as the runner fills it.
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    statics: Box<[u32]>,
    /// The inputs, by position, that borrow a crate value at a type whose
    /// every lifetime is `'static`, as iced_wgpu's `configure_surface`
    /// takes `&mut wgpu::Surface<'static>`: the adapter writes the type at
    /// `'static`, as a `&mut` lends it invariantly.
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    static_lent: Box<[u32]>,
    /// The inputs, by position, that borrow a crate value at lifetime
    /// arguments the call picks, as tracing-core's `Event::dispatch(..,
    /// fields: &ValueSet<'_>)` takes one: a value a scope frame's region
    /// holds fills it there (#1591), where one at `'static`, as
    /// `&Metadata<'static>`, takes only the arena's.
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    regional: Box<[u32]>,
    /// The inputs, by position, each a `&mut` of a value that keeps the
    /// receiver borrowed for as long as it lives, as `draw<'a>(&'a self,
    /// pass: &mut RenderPass<'a>)` takes `pass`: the receiver stays shared
    /// while that value lives.
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    keep_receiver: Box<[u32]>,
    /// A `&self` method's opaque output captures the receiver's lifetime,
    /// as `Controls::view(&self) -> impl Widget<..>` does under edition
    /// 2024's rules, or with `+ '_` or `use<'_>`: the output keeps the
    /// receiver borrowed for as long as it lives.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    lends_receiver: bool,
    /// A method's receiver is `&'static self`: only a static fills it.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    lasting_receiver: bool,
    /// A method that borrows its receiver gives a future that holds none
    /// of the call's borrows, as wgpu's `request_device(&self, ..) -> impl
    /// Future<..>` does: the call makes the future, as a free function's.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    detached_future: bool,
    /// A function that changes its first input in place, as a crate's
    /// `impl AddAssign<Turn> for f32` changes its `&mut self`: the call
    /// takes the number by value, lends the impl's function a `&mut` of
    /// it, and gives it back changed.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    assigns: bool,
    /// A method whose receiver is `self: Pin<&mut Self>`, as
    /// `Future::poll`'s is: the call lends the receiver `&mut` where its
    /// slot holds it, pinned there, since a lease doesn't move it.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    pinned_receiver: bool,
}

/// The associated types an opaque `impl Trait` type binds, each at the
/// position of the type's argument that is its value.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Opaque {
    #[serde(with = "crate::hex")]
    definition: [u8; 32],
    associated: Box<[(Associated, u32)]>,
    /// Its traits besides auto traits, at the bound's arguments after
    /// `Self`, as `Show` of `impl Show + 'a`: what the proxy a value of it
    /// is held through bounds, where it borrows what its call takes (#846,
    /// #849).
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    traits: Box<[super::convert::Type]>,
    /// How the value held through the proxy implements its one trait and
    /// each of the trait's supertraits, by calling the methods of the value
    /// inside (#856), as a crate call that takes the value by value needs.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    forwards: Option<Forwarding>,
}

/// The impls of a value held through the proxy (`Opaque::forwards`): the
/// opaque type's trait and each of its supertraits, as iced's `Widget<
/// Message, Theme, Renderer>` has `Meta`, each with every method a value
/// of the trait has.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Forwarding {
    /// The opaque type's trait first, at the opaque type's arguments, then
    /// each supertrait, at arguments written in the first's.
    traits: Box<[Implemented]>,
    methods: Box<[Forward]>,
}

/// The opaque outputs of a trait's methods, as `fn shape(&self) -> impl
/// Shape<T> + 'a` gives one, each with the traits it is bounded by and how a value behind a box of the
/// runner's own implements them (#2013). A program's impl of the trait
/// whose body reveals a type no Rust signature names gives that box. The
/// traits' arguments name the trait's type parameters other than `Self`
/// by position (`convert::Type::Parameter`), and each parameter has its
/// default, as an impl that writes no argument for it takes.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Outputs {
    defaults: Box<[Option<super::convert::Type>]>,
    methods: Box<[(Box<str>, Opaque)]>,
    /// Each method of the trait's vtable, each parameter by position, when
    /// the trait is object safe and the runner can write each: a program's
    /// value of any type crosses as the trait's one stand-in, which calls
    /// the value's impl through them (#2698).
    #[serde(default, skip_serializing_if = "crate::written::none")]
    object: Option<Box<[super::object::Method]>>,
    /// The supertraits whose vtables the stand-in implements too.
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    supertraits: Box<[super::object::Supertrait]>,
}

impl Outputs {
    pub fn new(
        defaults: Box<[Option<super::convert::Type>]>,
        methods: Box<[(Box<str>, Opaque)]>,
    ) -> Self {
        Self {
            defaults,
            methods,
            object: None,
            supertraits: Box::default(),
        }
    }

    /// These outputs, of a trait whose vtable holds `object`, beside its
    /// `supertraits`'.
    #[must_use]
    pub fn with_object(
        self,
        object: Option<Box<[super::object::Method]>>,
        supertraits: Box<[super::object::Supertrait]>,
    ) -> Self {
        Self {
            object,
            supertraits,
            ..self
        }
    }

    /// The supertraits whose vtables the trait's stand-in implements.
    #[must_use]
    pub fn supertraits(&self) -> &[super::object::Supertrait] {
        &self.supertraits
    }

    /// The methods of the trait's vtable, each parameter by position, when
    /// the runner's stand-in for the trait can implement each.
    #[must_use]
    pub fn object(&self) -> Option<&[super::object::Method]> {
        self.object.as_deref()
    }

    /// The default of each of the trait's type parameters other than
    /// `Self`, by position.
    #[must_use]
    pub fn defaults(&self) -> &[Option<super::convert::Type>] {
        &self.defaults
    }

    /// The opaque output of the method `name`, when it gives one.
    #[must_use]
    pub fn method(&self, name: &str) -> Option<&Opaque> {
        self.methods
            .iter()
            .find(|(method, _)| **method == *name)
            .map(|(_, opaque)| opaque)
    }
}

/// One trait a value held through the proxy implements (`Forwarding`).
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Implemented {
    #[serde(with = "crate::hex")]
    definition: [u8; 32],
    /// Its arguments after `Self`, each written in the arguments of the
    /// opaque type's trait (`Written::Parameter`).
    arguments: Box<[Written]>,
    /// The crate implements it for every type its bounds admit, as
    /// iced_widget's `Widget` is for every `core::Widget`: the value has it
    /// by that impl, and none of its methods is forwarded.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    blanket: bool,
}

/// One method a value held through the proxy forwards to the value inside
/// (`Forwarding`), with its signature as the trait writes it, lifetimes
/// and all, as `overlay<'a>(&'a mut self, tree: &'a mut Tree, ..) ->
/// Vec<overlay::Element<'a, ..>>` borrows its receiver for its output.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Forward {
    /// The trait that declares it, by its index in `Forwarding::traits`.
    owner: u32,
    name: Box<str>,
    receiver: Receiver,
    /// How many lifetimes the method names (`Lifetime::Named`).
    lifetimes: u32,
    inputs: Box<[Written]>,
    output: Written,
}

/// How a forwarded method takes `self`: `&self` or `&mut self`, at a
/// lifetime.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Receiver {
    pub mutable: bool,
    pub lifetime: Lifetime,
}

/// A type in a forwarded method's signature (`Forward`), as Rust writes
/// it there.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Written {
    /// A type that names no lifetime and no parameter, as Rawr reads it.
    Converted(super::convert::Type),
    /// A primitive, as `str` behind a reference.
    Primitive(Box<str>),
    /// The type argument of the opaque type's trait at this index.
    Parameter(u32),
    Reference {
        lifetime: Lifetime,
        mutable: bool,
        ty: Box<Written>,
    },
    /// A crate's type at its lifetimes and type arguments, as `Layout<'a>`.
    Nominal {
        #[serde(with = "crate::hex")]
        definition: [u8; 32],
        lifetimes: Box<[Lifetime]>,
        arguments: Box<[Written]>,
    },
    /// core's or alloc's type by its path, as `::std::vec::Vec`.
    Std {
        path: Box<str>,
        arguments: Box<[Written]>,
    },
    /// A trait object of a crate's trait, as `dyn Operation + 'a`.
    Object {
        #[serde(with = "crate::hex")]
        definition: [u8; 32],
        arguments: Box<[Written]>,
        lifetime: Lifetime,
    },
    Tuple(Box<[Written]>),
    Slice(Box<Written>),
}

/// A lifetime in a forwarded method's signature (`Written`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Lifetime {
    Static,
    /// One Rust infers, written `'_`.
    Elided,
    /// The method's own lifetime at this index.
    Named(u32),
}

impl Forwarding {
    pub const fn new(traits: Box<[Implemented]>, methods: Box<[Forward]>) -> Self {
        Self { traits, methods }
    }

    /// The opaque type's trait, then each supertrait.
    #[must_use]
    pub const fn traits(&self) -> &[Implemented] {
        &self.traits
    }

    /// Each method of each trait.
    #[must_use]
    pub const fn methods(&self) -> &[Forward] {
        &self.methods
    }
}

impl Implemented {
    pub const fn new(definition: [u8; 32], arguments: Box<[Written]>, blanket: bool) -> Self {
        Self {
            definition,
            arguments,
            blanket,
        }
    }

    /// Whether the crate implements it for every type its bounds admit.
    #[must_use]
    pub const fn blanket(&self) -> bool {
        self.blanket
    }

    /// The trait, by its definition identity.
    #[must_use]
    pub const fn definition(&self) -> &[u8; 32] {
        &self.definition
    }

    /// Its arguments after `Self`.
    #[must_use]
    pub const fn arguments(&self) -> &[Written] {
        &self.arguments
    }
}

impl Forward {
    pub const fn new(
        owner: u32,
        name: Box<str>,
        receiver: Receiver,
        lifetimes: u32,
        inputs: Box<[Written]>,
        output: Written,
    ) -> Self {
        Self {
            owner,
            name,
            receiver,
            lifetimes,
            inputs,
            output,
        }
    }

    /// The trait that declares it, by its index in `Forwarding::traits`.
    #[must_use]
    pub const fn owner(&self) -> u32 {
        self.owner
    }

    /// The method's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How it takes `self`.
    #[must_use]
    pub const fn receiver(&self) -> Receiver {
        self.receiver
    }

    /// How many lifetimes the method names.
    #[must_use]
    pub const fn lifetimes(&self) -> u32 {
        self.lifetimes
    }

    /// The types it takes after its receiver.
    #[must_use]
    pub const fn inputs(&self) -> &[Written] {
        &self.inputs
    }

    /// The type it gives.
    #[must_use]
    pub const fn output(&self) -> &Written {
        &self.output
    }
}

impl Receiver {
    /// Whether it is `&mut self`, else `&self`.
    #[must_use]
    pub const fn mutable(self) -> bool {
        self.mutable
    }

    /// Its lifetime.
    #[must_use]
    pub const fn lifetime(self) -> Lifetime {
        self.lifetime
    }
}

impl Opaque {
    pub const fn new(
        definition: [u8; 32],
        associated: Box<[(Associated, u32)]>,
        traits: Box<[super::convert::Type]>,
        forwards: Option<Forwarding>,
    ) -> Self {
        Self {
            definition,
            associated,
            traits,
            forwards,
        }
    }

    /// How the value held through the proxy implements its one trait,
    /// when it can.
    #[must_use]
    pub const fn forwards(&self) -> Option<&Forwarding> {
        self.forwards.as_ref()
    }

    /// Its traits besides auto traits, at the bound's arguments after
    /// `Self`.
    #[must_use]
    pub fn traits(&self) -> &[super::convert::Type] {
        &self.traits
    }

    /// The opaque type, by its definition identity.
    #[must_use]
    pub const fn definition(&self) -> &[u8; 32] {
        &self.definition
    }

    /// Each associated type it binds, with the position of the argument
    /// that is its value.
    #[must_use]
    pub const fn associated(&self) -> &[(Associated, u32)] {
        &self.associated
    }
}

/// How a method's guard output is reached: read through `Deref`, as
/// `State::read` gives, or also written through `DerefMut`, as
/// `State::write` and `RefCell::borrow_mut` give.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Guard {
    Shared,
    Mutable,
    /// An `Option<&T>` a method lends from its receiver, as iced's pane_grid
    /// `State::get(&self, pane)` gives: a copy of the target, or `None`.
    OptionShared,
    /// An `Option<&mut T>` a method lends from its receiver, as iced's pane_grid
    /// `State::get_mut(&mut self, pane)` gives: `Some` of a place each
    /// read and store reaches by calling the method again with copies of
    /// its inputs, or `None`.
    OptionMutable,
}

/// The bit that marks a pattern variable of a [`Case`]: the impl's own
/// type parameter at its low bits.
pub const IMPL_PARAMETER: u32 = 0x4000_0000;

/// A bound `R: Trait<A..>` on the type parameter `R`, with the trait's
/// implementations whose self types Rawr can name. rand's `random_range`
/// has `R: SampleRange<T>`, and rand implements `SampleRange<T>` for
/// `Range<T>`. A call whose argument fills `R` with one case's self type
/// gives that case's trait arguments to `A..`, so `random_range(0.5..1.0)`
/// gives the `T` of the range's floats, as rustc infers it.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Relation {
    parameter: u32,
    arguments: Box<[super::convert::Type]>,
    /// Shared by every relation of the trait at the same arguments, and
    /// written once in a classified layer (`cases`).
    #[serde(
        serialize_with = "super::cases::serialize_relation",
        deserialize_with = "super::cases::deserialize_relation"
    )]
    cases: Arc<[Case]>,
    /// The bound's trait, by its definition identity, when its impls'
    /// headers may fix what no case does (D604): `W: Widget<M, T, R>`
    /// where `W` is `Column<Element<M, Theme, R>>` and the impl for
    /// `Column<W>` has its own `W: Widget<M, T, R>`.
    #[serde(
        default,
        skip_serializing_if = "crate::written::none",
        with = "crate::hex::option"
    )]
    trait_identity: Option<[u8; 32]>,
    /// The associated type a projection's synthetic parameter stands for,
    /// as `P::State` of iced's `Application<P>::subscription`: an opaque
    /// type that fills `P` gives it from its own bound (`State = S`).
    #[serde(default, skip_serializing_if = "crate::written::none")]
    associated: Option<Associated>,
    /// The bound's trait by its std path, as `core::convert::AsRef`, when
    /// std declares it: std's impls, which no crate's graph lists, are
    /// its cases, as `impl<T> AsRef<[T]> for Vec<T>` gives `L` of
    /// `impl AsRef<[Span<'a, L>]>` from a `Vec<Span<'static, ()>>`.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    std_trait: Option<Box<str>>,
    /// Whether the cases are every impl of the trait for the bound's
    /// arguments: none was left out for a generic source or a type Rawr
    /// can't name, so an argument no case takes is rustc's E0277.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    exhaustive: bool,
}

/// An associated type of a trait, by the trait's definition identity and
/// the associated type's name: `Program::State`.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Associated {
    #[serde(with = "crate::hex")]
    trait_identity: [u8; 32],
    name: Box<str>,
}

impl Associated {
    pub const fn new(trait_identity: [u8; 32], name: Box<str>) -> Self {
        Self {
            trait_identity,
            name,
        }
    }

    /// The trait, by its definition identity.
    #[must_use]
    pub const fn trait_identity(&self) -> [u8; 32] {
        self.trait_identity
    }

    /// The associated type's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// One implementation of a [`Relation`]'s trait: its self type and its
/// trait arguments, with the impl's parameters as [`IMPL_PARAMETER`]
/// variables, and the bounds of its where-clause that fix an associated
/// type.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Case {
    this: super::convert::Type,
    arguments: Box<[super::convert::Type]>,
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    projections: Box<[Projection]>,
}

/// A bound `<ty as Trait>::Name == value` of a [`Case`]'s implementation,
/// as `Renderer: image::Renderer<Handle = Handle>` of iced's `From<Image<
/// Handle>> for Element`: each case is a type `ty` may be, with the
/// associated type the crate's impls give it there, so the bound fixes
/// `value` once `ty` is known, as rustc's projection does.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Projection {
    ty: super::convert::Type,
    value: super::convert::Type,
    /// Shared by every projection of the associated type, and written once
    /// in a classified layer (`cases`).
    #[serde(
        serialize_with = "super::cases::serialize_projection",
        deserialize_with = "super::cases::deserialize_projection"
    )]
    cases: Arc<[(super::convert::Type, super::convert::Type)]>,
    /// The associated type the bound names, where an opaque type that is
    /// `ty` gives it from its own bound, as an impl that forwards it to
    /// its parameter's, `type Out = S::Out`, reads it (`projection_
    /// relations`).
    #[serde(default, skip_serializing_if = "crate::written::none")]
    associated: Option<Associated>,
}

impl Projection {
    pub const fn new(
        ty: super::convert::Type,
        value: super::convert::Type,
        cases: Arc<[(super::convert::Type, super::convert::Type)]>,
    ) -> Self {
        Self {
            ty,
            value,
            cases,
            associated: None,
        }
    }

    /// The bound of the associated type `associated`, which an opaque type
    /// that is `ty` gives from its own bound.
    pub fn of_associated(mut self, associated: Associated) -> Self {
        self.associated = Some(associated);
        self
    }

    /// The associated type the bound names, where it is known.
    #[must_use]
    pub const fn associated(&self) -> Option<&Associated> {
        self.associated.as_ref()
    }

    /// The type whose associated type the bound names.
    #[must_use]
    pub const fn ty(&self) -> &super::convert::Type {
        &self.ty
    }

    /// The type the associated type is.
    #[must_use]
    pub const fn value(&self) -> &super::convert::Type {
        &self.value
    }

    /// Each type `ty` may be, with its associated type there.
    #[must_use]
    pub fn cases(&self) -> &[(super::convert::Type, super::convert::Type)] {
        &self.cases
    }

    /// [`Self::cases`] as the allocation every equal list shares.
    #[must_use]
    pub const fn shared_cases(&self) -> &Arc<[(super::convert::Type, super::convert::Type)]> {
        &self.cases
    }
}

impl Relation {
    pub const fn new(
        parameter: u32,
        arguments: Box<[super::convert::Type]>,
        cases: Arc<[Case]>,
    ) -> Self {
        Self {
            parameter,
            arguments,
            cases,
            trait_identity: None,
            associated: None,
            std_trait: None,
            exhaustive: false,
        }
    }

    /// The relation of the trait whose definition identity is `identity`.
    pub const fn of_trait(mut self, identity: [u8; 32]) -> Self {
        self.trait_identity = Some(identity);
        self
    }

    /// The relation of the std trait whose path is `path`.
    pub fn of_std(mut self, path: Option<Box<str>>) -> Self {
        self.std_trait = path;
        self
    }

    /// The relation of a projection's synthetic parameter, which stands
    /// for `associated` of the parameter.
    pub fn of_associated(mut self, associated: Associated) -> Self {
        self.associated = Some(associated);
        self
    }

    /// The associated type a projection's synthetic parameter stands for.
    #[must_use]
    pub const fn associated(&self) -> Option<&Associated> {
        self.associated.as_ref()
    }

    /// The bound's trait, by its definition identity, when known.
    #[must_use]
    pub const fn trait_identity(&self) -> Option<[u8; 32]> {
        self.trait_identity
    }

    /// The bound's trait by its std path, when std declares it.
    #[must_use]
    pub fn std_trait(&self) -> Option<&str> {
        self.std_trait.as_deref()
    }

    /// The relation whose cases are every impl of its trait for its
    /// arguments.
    pub const fn exhaustive(mut self) -> Self {
        self.exhaustive = true;
        self
    }

    /// Whether the cases are every impl of the trait for the bound's
    /// arguments.
    #[must_use]
    pub const fn is_exhaustive(&self) -> bool {
        self.exhaustive
    }

    /// The type parameter the bound is on.
    #[must_use]
    pub const fn parameter(&self) -> u32 {
        self.parameter
    }

    /// The trait's arguments in the item's terms.
    #[must_use]
    pub const fn arguments(&self) -> &[super::convert::Type] {
        &self.arguments
    }

    /// The trait's implementations.
    #[must_use]
    pub fn cases(&self) -> &[Case] {
        &self.cases
    }

    /// [`Self::cases`] as the allocation every equal list shares.
    #[must_use]
    pub const fn shared_cases(&self) -> &Arc<[Case]> {
        &self.cases
    }
}

impl Case {
    pub fn new(this: super::convert::Type, arguments: Box<[super::convert::Type]>) -> Self {
        Self {
            this,
            arguments,
            projections: Box::new([]),
        }
    }

    /// The case with its implementation's bounds that fix an associated
    /// type.
    pub fn with_projections(mut self, projections: Box<[Projection]>) -> Self {
        self.projections = projections;
        self
    }

    /// The implementation's self type.
    #[must_use]
    pub const fn this(&self) -> &super::convert::Type {
        &self.this
    }

    /// The implementation's trait arguments.
    #[must_use]
    pub const fn arguments(&self) -> &[super::convert::Type] {
        &self.arguments
    }

    /// The implementation's bounds that fix an associated type.
    #[must_use]
    pub const fn projections(&self) -> &[Projection] {
        &self.projections
    }
}

impl Parameter {
    /// A type parameter at `index`, named `name`.
    #[must_use]
    pub fn new(index: u32, name: Box<str>, kind: Kind) -> Self {
        Self {
            index,
            name,
            kind,
            default: None,
            bounds: Box::new([]),
            argument_impl: false,
            static_str: false,
            outlived: None,
            shown: None,
        }
    }

    /// The synthetic type parameter `identity` ([`projection_output`]),
    /// which rustc spells `shown`, as `<S as Future>::Output`: its name is
    /// [`synthetic_name`]'s, which no crate's own parameter has.
    #[must_use]
    pub fn synthetic(identity: u32, shown: Box<str>) -> Self {
        Self {
            shown: Some(shown),
            ..Self::new(identity, synthetic_name(identity), Kind::Type)
        }
    }

    /// This parameter, which rustc spells `shown` when Rawr names it.
    pub fn with_shown(mut self, shown: Option<Box<str>>) -> Self {
        self.shown = shown;
        self
    }

    /// How rustc spells this parameter when Rawr names it, which a message
    /// shows in place of its name.
    #[must_use]
    pub fn renamed(&self) -> Option<&str> {
        self.shown.as_deref()
    }

    /// This parameter, which a `&str` fills only at `'static` when
    /// `static_str`.
    pub const fn with_static_str(mut self, static_str: bool) -> Self {
        self.static_str = static_str;
        self
    }

    /// Whether a `&str` fills it only at `'static`.
    #[must_use]
    pub const fn static_str(&self) -> bool {
        self.static_str
    }

    /// This parameter, whose one bound but `Sized` makes it outlive
    /// `outlived`.
    pub const fn with_outlived(mut self, outlived: Option<Outlived>) -> Self {
        self.outlived = outlived;
        self
    }

    /// The lifetime its one bound but `Sized` makes it outlive.
    #[must_use]
    pub const fn outlived(&self) -> Option<Outlived> {
        self.outlived
    }

    /// This parameter as an argument's `impl Trait`, renamed so a
    /// signature can declare it: rustc's own name, as `impl Into<Size>`,
    /// is what a message shows.
    pub fn into_argument_impl(mut self) -> Self {
        let object = self
            .shown
            .as_deref()
            .unwrap_or(&self.name)
            .starts_with(OBJECT_INPUT);
        let name = if object {
            object_input_name(self.index)
        } else {
            argument_impl_name(self.index)
        };
        let written = std::mem::replace(&mut self.name, name);
        self.shown.get_or_insert(written);
        self.argument_impl = true;
        self
    }

    /// Whether this is an argument's `impl Trait` other than a callable.
    #[must_use]
    pub const fn is_argument_impl(&self) -> bool {
        self.argument_impl
    }

    pub fn with_bounds(mut self, bounds: Box<[Box<str>]>) -> Self {
        self.bounds = bounds;
        self
    }

    /// The derivable std traits its bounds name.
    #[must_use]
    pub fn bounds(&self) -> &[Box<str>] {
        &self.bounds
    }

    pub fn with_default(mut self, default: Option<super::convert::Type>) -> Self {
        self.default = default;
        self
    }

    #[must_use]
    pub const fn index(&self) -> u32 {
        self.index
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub const fn kind(&self) -> Kind {
        self.kind
    }

    /// The type a type written without this argument takes.
    #[must_use]
    pub const fn default(&self) -> Option<&super::convert::Type> {
        self.default.as_ref()
    }

    pub fn mark_callable(&mut self) {
        self.kind = Kind::Callable;
    }

    pub fn mark_future(&mut self) {
        self.kind = Kind::Future;
    }

    /// Whether this is the synthetic `F::Output` of a future parameter.
    #[must_use]
    pub const fn is_future_output(&self) -> bool {
        self.index & FUTURE_OUTPUT != 0
    }
}

impl Signature {
    pub fn new(
        parameters: Box<[Parameter]>,
        inputs: Box<[super::convert::Type]>,
        output: super::convert::Type,
    ) -> Self {
        Self {
            parameters,
            inputs,
            output,
            relations: Box::new([]),
            guard: None,
            scope: None,
            instance: None,
            through: None,
            through_std: None,
            lasting: Box::new([]),
            opaques: Box::new([]),
            lends: Box::new([]),
            statics: Box::new([]),
            static_lent: Box::new([]),
            regional: Box::new([]),
            keep_receiver: Box::new([]),
            lends_receiver: false,
            lent_output: false,
            lasting_receiver: false,
            detached_future: false,
            assigns: false,
            pinned_receiver: false,
        }
    }

    pub fn with_opaques(mut self, opaques: Box<[Opaque]>) -> Self {
        self.opaques = opaques;
        self
    }

    /// The associated types each opaque type the output names binds.
    #[must_use]
    pub const fn opaques(&self) -> &[Opaque] {
        &self.opaques
    }

    pub fn with_through(mut self, through: Option<super::convert::Type>) -> Self {
        self.through = through;
        self
    }

    /// The trait the method is called through, as a nominal type of the
    /// trait's identity and its arguments other than `Self`, when its impl
    /// has parameters its type doesn't name.
    #[must_use]
    pub const fn through(&self) -> Option<&super::convert::Type> {
        self.through.as_ref()
    }

    pub fn with_through_std(mut self, path: Option<Box<str>>) -> Self {
        self.through_std = path;
        self
    }

    /// The std path of `through`'s trait, when std declares it.
    #[must_use]
    pub fn through_std(&self) -> Option<&str> {
        self.through_std.as_deref()
    }

    pub fn with_lasting(mut self, lasting: Box<[u32]>) -> Self {
        self.lasting = lasting;
        self
    }

    /// The inputs, by position, taken by value at a type that names
    /// `'static`.
    #[must_use]
    pub fn lasting(&self) -> &[u32] {
        &self.lasting
    }

    pub fn with_instance(mut self, instance: Option<super::convert::Type>) -> Self {
        self.instance = instance;
        self
    }

    /// The receiver's type, when the method's impl fixes its type's
    /// arguments.
    #[must_use]
    pub const fn instance(&self) -> Option<&super::convert::Type> {
        self.instance.as_ref()
    }

    /// This signature with the parameters at `indices` inferred at the
    /// call, as an implementation's parameter its type doesn't name is
    /// (`Renderer` of `impl<.., Renderer> Widget<Message, Theme, Renderer>
    /// for Button<..>`): no turbofish names one, as none names an
    /// argument's `impl Trait`. Among the first `container` parameters, the
    /// implementation's, they follow the ones its type names, which a path
    /// to the type gives.
    pub(crate) fn with_inferred(mut self, indices: &[u32], container: usize) -> Self {
        let mut parameters = std::mem::take(&mut self.parameters).into_vec();
        let container = container.min(parameters.len());
        parameters[..container].sort_by_key(|parameter| indices.contains(&parameter.index()));
        self.parameters = parameters
            .into_iter()
            .map(|parameter| {
                if indices.contains(&parameter.index()) {
                    parameter.into_argument_impl()
                } else {
                    parameter
                }
            })
            .collect();
        self
    }

    pub fn with_scope(mut self, scope: Option<Scope>) -> Self {
        self.scope = scope;
        self
    }

    /// How the output borrows what the call takes, when it does.
    #[must_use]
    pub const fn scope(&self) -> Option<Scope> {
        self.scope
    }

    pub fn with_lends(mut self, lends: Box<[u32]>) -> Self {
        self.lends = lends;
        self
    }

    /// The inputs, by position, whose borrows the output keeps.
    #[must_use]
    pub fn lends(&self) -> &[u32] {
        &self.lends
    }

    pub fn with_statics(mut self, statics: Box<[u32]>) -> Self {
        self.statics = statics;
        self
    }

    /// The inputs, by position, that borrow at `'static`.
    #[must_use]
    pub fn statics(&self) -> &[u32] {
        &self.statics
    }

    pub fn with_static_lent(mut self, lent: Box<[u32]>) -> Self {
        self.static_lent = lent;
        self
    }

    /// The inputs, by position, that borrow a type at `'static`
    /// lifetimes.
    #[must_use]
    pub fn static_lent(&self) -> &[u32] {
        &self.static_lent
    }

    pub fn with_regional(mut self, regional: Box<[u32]>) -> Self {
        self.regional = regional;
        self
    }

    /// The inputs, by position, that a region's value may fill.
    #[must_use]
    pub fn regional(&self) -> &[u32] {
        &self.regional
    }

    pub fn with_keep_receiver(mut self, keep: Box<[u32]>) -> Self {
        self.keep_receiver = keep;
        self
    }

    /// The inputs, by position, whose `&mut` value keeps the receiver
    /// borrowed for as long as it lives.
    #[must_use]
    pub fn keep_receiver(&self) -> &[u32] {
        &self.keep_receiver
    }

    pub fn with_lends_receiver(mut self, lends: bool) -> Self {
        self.lends_receiver = lends;
        self
    }

    /// Whether the output, an opaque type, keeps the `&self` receiver
    /// borrowed for as long as it lives.
    #[must_use]
    pub const fn lends_receiver(&self) -> bool {
        self.lends_receiver
    }

    pub fn with_lent_output(mut self, lent: bool) -> Self {
        self.lent_output = lent;
        self
    }

    /// Whether the method's guard output is the reference it lends, `&T`,
    /// not a guard type.
    #[must_use]
    pub const fn lent_output(&self) -> bool {
        self.lent_output
    }

    pub fn with_lasting_receiver(mut self, lasting: bool) -> Self {
        self.lasting_receiver = lasting;
        self
    }

    /// Whether the method takes `&'static self`, as tracing's
    /// `DefaultCallsite::interest` does: only a static fills it.
    #[must_use]
    pub const fn lasting_receiver(&self) -> bool {
        self.lasting_receiver
    }

    pub fn with_detached_future(mut self, detached: bool) -> Self {
        self.detached_future = detached;
        self
    }

    /// Whether a method that borrows its receiver gives a future that
    /// holds none of the call's borrows, which the call makes.
    #[must_use]
    pub const fn detached_future(&self) -> bool {
        self.detached_future
    }

    pub fn with_pinned_receiver(mut self, pinned: bool) -> Self {
        self.pinned_receiver = pinned;
        self
    }

    /// Whether the method's receiver is `self: Pin<&mut Self>`.
    #[must_use]
    pub const fn pinned_receiver(&self) -> bool {
        self.pinned_receiver
    }

    pub fn with_assigns(mut self, assigns: bool) -> Self {
        self.assigns = assigns;
        self
    }

    /// Whether the function changes its first input in place, which the
    /// call gives back as its output.
    #[must_use]
    pub const fn assigns(&self) -> bool {
        self.assigns
    }

    pub fn with_guard(mut self, guard: Option<Guard>) -> Self {
        self.guard = guard;
        self
    }

    /// How the output is reached when the Rust output is a borrow guard.
    #[must_use]
    pub const fn guard(&self) -> Option<Guard> {
        self.guard
    }

    pub fn with_relations(mut self, relations: Box<[Relation]>) -> Self {
        self.relations = relations;
        self
    }

    /// What its bounds tie between its type parameters.
    #[must_use]
    pub const fn relations(&self) -> &[Relation] {
        &self.relations
    }

    #[must_use]
    pub const fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    #[must_use]
    pub const fn inputs(&self) -> &[super::convert::Type] {
        &self.inputs
    }

    #[must_use]
    pub const fn output(&self) -> &super::convert::Type {
        &self.output
    }
}
