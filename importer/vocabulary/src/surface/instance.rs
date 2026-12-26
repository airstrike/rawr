//! Canonical concrete substitutions selected by checked Rawr use.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::classify::representability::{self, convert};

/// One normalized higher-ranked input binder retained by a callable instance.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Binder {
    depth: u32,
    index: u32,
}

/// A bounded, fully concrete set of native surface arguments.
pub struct Arguments {
    types: Box<[convert::Type]>,
    constants: Box<[convert::Constant]>,
    binders: Box<[Binder]>,
    callable: Option<super::callable::Class>,
    functions: Box<[FunctionItem]>,
    mappers: Box<[EventMapper]>,
    predicates: Box<[super::identity::Implementation]>,
    slots: Box<[Slot]>,
    impls: Box<[ScriptImpl]>,
}

/// A script function that fills a callable parameter of the item as a
/// slot (D594): a function item the runner generates, which calls the
/// script function in the generation current where native code calls it.
/// Its key names the script function, so two functions are two slots, of
/// two Rust types, as two Rust functions are.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Slot {
    position: u32,
    #[serde(with = "crate::hex")]
    key: [u8; 32],
}

impl Slot {
    /// The slot for the script function named `name` at the call's input
    /// `position`.
    #[must_use]
    pub fn new(position: u32, name: &str) -> Self {
        use sha2::{Digest as _, Sha256};
        let mut digest = Sha256::new();
        digest.update(b"rawr.instance.slot/v1");
        digest.update(name.as_bytes());
        Self {
            position,
            key: digest.finalize().into(),
        }
    }

    /// The slot a script closure that captures fills at the call's input
    /// `position`: a Rust closure holding what it captured, which the call
    /// takes as a value, so every closure there shares one instance.
    #[must_use]
    pub fn closure(position: u32) -> Self {
        Self {
            position,
            key: closure_key(),
        }
    }

    /// The slot as a universe runner keys it (`crate::universe`): it
    /// serves programs whose functions it never saw, so a script
    /// function's slot is its place alone, and holds whichever function a
    /// program passes there. Elsewhere, and for a closure that captures or
    /// a crate's callable, the slot itself.
    #[must_use]
    pub fn served(self) -> Self {
        if !crate::universe::enabled() || self.is_closure() || self.is_native() {
            return self;
        }
        Self {
            position: self.position,
            key: served_key(),
        }
    }

    /// Whether a closure that captures fills the slot ([`Slot::closure`]).
    #[must_use]
    pub fn is_closure(&self) -> bool {
        self.key == closure_key()
    }

    /// The slot a crate's own callable value fills at the call's input
    /// `position`, as the `impl Fn(B) -> O` iced's `Function::with` gives:
    /// the boxed value the runner made of it, which the call takes as
    /// itself.
    #[must_use]
    pub fn native(position: u32) -> Self {
        Self {
            position,
            key: native_key(),
        }
    }

    /// Whether a crate's callable value fills the slot ([`Slot::native`]).
    #[must_use]
    pub fn is_native(&self) -> bool {
        self.key == native_key()
    }

    /// The input the slot fills.
    #[must_use]
    pub const fn position(&self) -> u32 {
        self.position
    }

    /// The digest of the script function's name.
    #[must_use]
    pub const fn key(&self) -> &[u8; 32] {
        &self.key
    }
}

fn closure_key() -> [u8; 32] {
    use sha2::{Digest as _, Sha256};
    Sha256::digest(b"rawr.instance.slot.closure/v1").into()
}

fn served_key() -> [u8; 32] {
    use sha2::{Digest as _, Sha256};
    Sha256::digest(b"rawr.instance.slot.served/v1").into()
}

fn native_key() -> [u8; 32] {
    use sha2::{Digest as _, Sha256};
    Sha256::digest(b"rawr.instance.slot.native/v1").into()
}

pub(super) struct Parts {
    pub(super) types: Box<[convert::Type]>,
    pub(super) constants: Box<[convert::Constant]>,
    pub(super) binders: Box<[Binder]>,
    pub(super) callable: Option<super::callable::Class>,
    pub(super) functions: Box<[FunctionItem]>,
    pub(super) mappers: Box<[EventMapper]>,
    pub(super) predicates: Box<[super::identity::Implementation]>,
    pub(super) slots: Box<[Slot]>,
    pub(super) impls: Box<[ScriptImpl]>,
}

/// A script's impl of a trait that crosses into native code with its owner
/// (D594): `impl canvas::Program<Message> for Arc`, of a dependency's trait
/// for a script type, or `impl From<Color> for iced::Color`, of a std trait
/// between a script type and a crate's. The runner writes it for the
/// proxies, and each function calls the script's own in the generation
/// current where native code calls it.
///
/// Types are as an instance's are, with each of the impl's own type
/// parameters a [`convert::Type::Parameter`] at its index in `generics`.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct ScriptImpl {
    owner: convert::Type,
    trait_path: Box<str>,
    arguments: Box<[convert::Type]>,
    generics: Box<[Box<str>]>,
    associated: Box<[(Box<str>, convert::Type)]>,
    functions: Box<[ScriptImplFunction]>,
    /// The trait's lifetime arguments, which the header writes `'_`.
    #[serde(default)]
    lifetimes: u32,
    /// Those lifetime arguments by name, as the impl writes them (`'de`),
    /// which a generic function's bounds may name (#593).
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    lifetime_names: Box<[Box<str>]>,
}

/// One function of a [`ScriptImpl`].
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct ScriptImplFunction {
    name: Box<str>,
    member: Box<str>,
    receiver: ImplReceiver,
    inputs: Box<[convert::Type]>,
    output: convert::Type,
    /// The method's own type parameters native code fills (#593), each an
    /// opaque type in `inputs` and `output`
    /// (`surface::opaque::parameter_path`).
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    generics: Box<[ImplGeneric]>,
    /// The input, by position after `self`, that is the trait method's
    /// `&mut fmt::Formatter`, as `Display::fmt` and serde's `expecting`
    /// take: the script writes Rawr's string, which is written into the
    /// formatter after the call, and the output is `fmt::Result`.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    formatter: Option<u32>,
    /// The inputs, by position after `self`, the output borrows as long as
    /// it borrows the `&mut self` receiver, as iced's `overlay<'b>(&'b mut
    /// self, tree: &'b mut Tree, ..)` takes its tree (#2698).
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    kept: Box<[u32]>,
}

/// A type parameter of a [`ScriptImplFunction`]: its name and its bounds,
/// as the runner's impl writes them.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct ImplGeneric {
    name: Box<str>,
    bounds: Box<[ImplBound]>,
}

/// One bound of an [`ImplGeneric`]: the trait's Rust path, its lifetime
/// arguments by name, and its type arguments.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct ImplBound {
    path: Box<str>,
    lifetimes: Box<[Box<str>]>,
    arguments: Box<[convert::Type]>,
}

impl ImplGeneric {
    /// The parameter `name` with `bounds`.
    #[must_use]
    pub const fn new(name: Box<str>, bounds: Box<[ImplBound]>) -> Self {
        Self { name, bounds }
    }

    /// The parameter's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its bounds.
    #[must_use]
    pub fn bounds(&self) -> &[ImplBound] {
        &self.bounds
    }
}

impl ImplBound {
    /// The bound of the trait at `path`, at `lifetimes` and `arguments`.
    #[must_use]
    pub const fn new(
        path: Box<str>,
        lifetimes: Box<[Box<str>]>,
        arguments: Box<[convert::Type]>,
    ) -> Self {
        Self {
            path,
            lifetimes,
            arguments,
        }
    }

    /// The trait's Rust path.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The trait's lifetime arguments, by name.
    #[must_use]
    pub fn lifetimes(&self) -> &[Box<str>] {
        &self.lifetimes
    }

    /// The trait's type arguments.
    #[must_use]
    pub fn arguments(&self) -> &[convert::Type] {
        &self.arguments
    }
}

/// How a [`ScriptImplFunction`] takes `self`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum ImplReceiver {
    /// An associated function, as `From::from`.
    None,
    /// `&self`.
    Shared,
    /// `&mut self`.
    Mutable,
    /// `self`.
    Owned,
}

impl ScriptImpl {
    /// The impl of the trait at `trait_path` (the Rust path the runner
    /// writes, `iced::widget::canvas::Program` or `From`), with the type
    /// arguments the header writes, for `owner`.
    #[must_use]
    pub fn new(
        owner: convert::Type,
        trait_path: Box<str>,
        arguments: Box<[convert::Type]>,
        generics: Box<[Box<str>]>,
        associated: Box<[(Box<str>, convert::Type)]>,
        functions: Box<[ScriptImplFunction]>,
    ) -> Self {
        Self {
            owner,
            trait_path,
            arguments,
            generics,
            associated,
            functions,
            lifetimes: 0,
            lifetime_names: Box::default(),
        }
    }

    /// This impl with its trait's lifetime arguments named `names`.
    #[must_use]
    pub fn with_lifetime_names(mut self, names: Box<[Box<str>]>) -> Self {
        self.lifetime_names = names;
        self
    }

    /// The trait's lifetime arguments by name, as the impl writes them.
    #[must_use]
    pub fn lifetime_names(&self) -> &[Box<str>] {
        &self.lifetime_names
    }

    /// This impl of a trait with `lifetimes` lifetime arguments before its
    /// types, as iced's `Component<'a, Message>`.
    #[must_use]
    pub const fn with_lifetimes(mut self, lifetimes: u32) -> Self {
        self.lifetimes = lifetimes;
        self
    }

    /// The trait's lifetime arguments.
    #[must_use]
    pub const fn lifetimes(&self) -> u32 {
        self.lifetimes
    }

    /// The type the impl is for.
    #[must_use]
    pub const fn owner(&self) -> &convert::Type {
        &self.owner
    }

    /// The trait's Rust path.
    #[must_use]
    pub fn trait_path(&self) -> &str {
        &self.trait_path
    }

    /// The trait's type arguments as the header writes them.
    #[must_use]
    pub fn arguments(&self) -> &[convert::Type] {
        &self.arguments
    }

    /// The impl's own type parameters, by name.
    #[must_use]
    pub fn generics(&self) -> &[Box<str>] {
        &self.generics
    }

    /// The associated types the impl gives, by name.
    #[must_use]
    pub fn associated(&self) -> &[(Box<str>, convert::Type)] {
        &self.associated
    }

    /// The impl's functions.
    #[must_use]
    pub fn functions(&self) -> &[ScriptImplFunction] {
        &self.functions
    }
}

impl ScriptImplFunction {
    /// The function `name`, which the script's program holds as its
    /// owner's `member` (`Program<Message>::draw`).
    #[must_use]
    pub fn new(
        name: Box<str>,
        member: Box<str>,
        receiver: ImplReceiver,
        inputs: Box<[convert::Type]>,
        output: convert::Type,
    ) -> Self {
        Self {
            name,
            member,
            receiver,
            inputs,
            output,
            generics: Box::default(),
            formatter: None,
            kept: Box::default(),
        }
    }

    /// This function, whose output borrows the inputs at `kept` as long as
    /// it borrows its receiver.
    #[must_use]
    pub fn with_kept(mut self, kept: Box<[u32]>) -> Self {
        self.kept = kept;
        self
    }

    /// The inputs its output borrows as long as it borrows its receiver.
    #[must_use]
    pub fn kept(&self) -> &[u32] {
        &self.kept
    }

    /// This function, whose input at `position` is the trait method's
    /// `&mut fmt::Formatter`.
    #[must_use]
    pub const fn with_formatter(mut self, position: Option<u32>) -> Self {
        self.formatter = position;
        self
    }

    /// The input that is the trait method's `&mut fmt::Formatter`.
    #[must_use]
    pub const fn formatter(&self) -> Option<u32> {
        self.formatter
    }

    /// This function with its own type parameters `generics`.
    #[must_use]
    pub fn with_generics(mut self, generics: Box<[ImplGeneric]>) -> Self {
        self.generics = generics;
        self
    }

    /// Its own type parameters native code fills.
    #[must_use]
    pub fn generics(&self) -> &[ImplGeneric] {
        &self.generics
    }

    /// The function's Rust name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The member the script's program holds it as.
    #[must_use]
    pub fn member(&self) -> &str {
        &self.member
    }

    /// How it takes `self`.
    #[must_use]
    pub const fn receiver(&self) -> ImplReceiver {
        self.receiver
    }

    /// Its inputs after `self`.
    #[must_use]
    pub fn inputs(&self) -> &[convert::Type] {
        &self.inputs
    }

    /// Its output.
    #[must_use]
    pub const fn output(&self) -> &convert::Type {
        &self.output
    }
}

/// One exact public imported function item consumed at a direct formal.
/// It names the item and the formal, never where the program writes it:
/// an edit that moves the use builds the same runner (D553).
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct FunctionItem {
    position: u32,
    identity: Box<super::identity::Identity>,
}

/// One exact script mapper accepted only by the authenticated profile event
/// lane. Its seal names the mapper, never where the program writes it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct EventMapper {
    position: u32,
    seal: [u8; 16],
    projection: Option<EventProjection>,
}

/// One private compiler/profile proof that a single mapped invocation may be
/// converted by the closed profile replay. It grants no facade projection.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct EventProjection {
    #[serde(with = "crate::hex")]
    profile: [u8; 32],
    profile_version: u32,
    #[serde(with = "crate::hex")]
    profile_rules: [u8; 32],
    #[serde(with = "crate::hex")]
    profile_source: [u8; 32],
    #[serde(with = "crate::hex")]
    profile_projection: [u8; 32],
    source: rawr_identity::Definition,
    target: rawr_identity::Definition,
    widget: super::identity::Implementation,
    #[serde(with = "crate::hex")]
    message: [u8; 32],
    #[serde(with = "crate::hex")]
    invocation: [u8; 32],
    #[serde(with = "crate::hex")]
    selector: [u8; 32],
}

impl Arguments {
    /// Transform checked inference results into a finite surface instance.
    pub fn new(
        types: Box<[convert::Type]>,
        constants: Box<[convert::Constant]>,
        binders: Box<[Binder]>,
        callable: Option<super::callable::Class>,
        limits: &crate::limits::Limits,
    ) -> Result<Self, crate::Error> {
        for ty in &types {
            concrete_type(ty, 0, limits.depth)?;
        }
        Ok(Self {
            types,
            constants,
            binders,
            callable,
            functions: Box::default(),
            mappers: Box::default(),
            predicates: Box::default(),
            slots: Box::default(),
            impls: Box::default(),
        })
    }

    /// Attach the script's impls that cross into native code with the
    /// script types among the instance's arguments (D594).
    #[must_use]
    pub fn with_impls(mut self, impls: Box<[ScriptImpl]>) -> Self {
        self.impls = impls;
        self
    }

    /// Attach the script functions that fill the item's callable
    /// parameters as slots (D594).
    pub fn with_slots(mut self, slots: Box<[Slot]>) -> Result<Self, crate::Error> {
        if !slots
            .windows(2)
            .all(|pair| pair[0].position < pair[1].position)
        {
            return Err(crate::Error::InstanceMismatch);
        }
        self.slots = slots;
        Ok(self)
    }

    /// Attach the exact compile-time function items selected by checked Rawr source.
    pub fn with_function_items(
        mut self,
        functions: Box<[FunctionItem]>,
    ) -> Result<Self, crate::Error> {
        if !functions
            .windows(2)
            .all(|pair| pair[0].position < pair[1].position)
        {
            return Err(crate::Error::InstanceMismatch);
        }
        self.functions = functions;
        Ok(self)
    }

    /// Attach exact non-authoritative script event-mapper seals selected by
    /// checked Rawr source. They remain disjoint from imported function items.
    pub fn with_event_mappers(mut self, mappers: Box<[EventMapper]>) -> Result<Self, crate::Error> {
        if !mappers
            .windows(2)
            .all(|pair| pair[0].position < pair[1].position)
            || self.functions.iter().any(|function| {
                mappers
                    .iter()
                    .any(|mapper| mapper.position == function.position)
            })
        {
            return Err(crate::Error::InstanceMismatch);
        }
        self.mappers = mappers;
        Ok(self)
    }

    /// Seal an input-only callable instance, including normalized late-bound
    /// input binders that cannot escape through output or storage.
    pub fn borrowed(
        types: Box<[convert::Type]>,
        constants: Box<[convert::Constant]>,
        binders: Box<[Binder]>,
        limits: &crate::limits::Limits,
    ) -> Result<Self, crate::Error> {
        let proof = super::callable::borrowed::Proof::input_only(!binders.is_empty());
        Self::new(
            types,
            constants,
            binders,
            Some(super::callable::Class::Borrowed(proof)),
            limits,
        )
    }

    /// Seal an owned immutable `'static` callable for one native scope.
    pub fn shared(
        types: Box<[convert::Type]>,
        constants: Box<[convert::Constant]>,
        binders: Box<[Binder]>,
        scope: super::callable::shared::Scope,
        limits: &crate::limits::Limits,
    ) -> Result<Self, crate::Error> {
        let proof = super::callable::shared::Proof::static_owned(scope);
        Self::new(
            types,
            constants,
            binders,
            Some(super::callable::Class::Shared(proof)),
            limits,
        )
    }

    /// Seal an owned mutable `'static` callable retired with its epoch.
    pub fn mutable(
        types: Box<[convert::Type]>,
        constants: Box<[convert::Constant]>,
        binders: Box<[Binder]>,
        limits: &crate::limits::Limits,
    ) -> Result<Self, crate::Error> {
        Self::new(
            types,
            constants,
            binders,
            Some(super::callable::Class::Mutable(
                super::callable::mutable::Proof::static_owned(),
            )),
            limits,
        )
    }

    /// Seal an owned one-shot callable with explicit consumed state.
    pub fn once(
        types: Box<[convert::Type]>,
        constants: Box<[convert::Constant]>,
        binders: Box<[Binder]>,
        limits: &crate::limits::Limits,
    ) -> Result<Self, crate::Error> {
        Self::new(
            types,
            constants,
            binders,
            Some(super::callable::Class::Once(
                super::callable::once::Proof::static_owned(),
            )),
            limits,
        )
    }

    /// The form of a generic item's plan this instance takes
    /// (`callable::Item::form`): the one a value fills when it passes no
    /// script closure, script function or crate function.
    pub fn form<'plan>(
        &self,
        representability: &'plan representability::Representability,
    ) -> Option<&'plan representability::callable::Item> {
        let item = match representability {
            representability::Representability::FunctionItem(item) => item,
            representability::Representability::Invocation(plan) => plan.item(),
            _ => return None,
        };
        Some(item.form(
            self.callable,
            !self.slots.is_empty(),
            !self.functions.is_empty(),
        ))
    }

    pub fn matches(
        &self,
        representability: &representability::Representability,
    ) -> Result<(), crate::Error> {
        use representability::signature::Kind;
        let form = self.form(representability);
        let parameters = match (form, representability) {
            (Some(item), _) => item.signature().parameters(),
            // A generic struct made at an instance other than its defaulted
            // one, as iced's `Size<Length>`.
            (_, representability::Representability::Struct(plan))
                if !self.types.is_empty()
                    && self.constants.is_empty()
                    && self.binders.is_empty()
                    && self.callable.is_none()
                    && self.slots.is_empty() =>
            {
                plan.parameters()
            }
            // A generic enum's variant matched at the instance its value
            // has, as iced's `Key<&str>` from `Key::as_ref`.
            (_, representability::Representability::Enum(plan))
                if !self.types.is_empty()
                    && self.constants.is_empty()
                    && self.binders.is_empty()
                    && self.callable.is_none()
                    && self.slots.is_empty() =>
            {
                plan.parameters()
            }
            _ if self.types.is_empty()
                && self.constants.is_empty()
                && self.binders.is_empty()
                && self.callable.is_none() =>
            {
                return Ok(())
            }
            _ => return Err(crate::Error::InstanceMismatch),
        };
        // A struct's or an enum's instance is its arguments in order, as
        // Rust writes them: a const parameter's is its value, as `3` of
        // `Dial<3>`. A function's types fill its type parameters, and its
        // constants its const parameters.
        let structural = form.is_none();
        if structural
            && (parameters.len() != self.types.len()
                || !parameters.iter().zip(&self.types).all(|(parameter, ty)| {
                    match parameter.kind() {
                        Kind::Type => !matches!(ty, convert::Type::Constant(_)),
                        Kind::Constant => matches!(ty, convert::Type::Constant(_)),
                        Kind::Callable | Kind::Future => false,
                    }
                }))
        {
            return Err(crate::Error::InstanceMismatch);
        }
        let argument = |index: u32| {
            parameters
                .iter()
                .filter(|parameter| structural || parameter.kind() == Kind::Type)
                .position(|parameter| parameter.index() == index)
                .and_then(|position| self.types.get(position))
        };
        // A member whose values the bridge can't write at these types is
        // no member at them, as rangemap's `IntoIter<K, V>::next` gives a
        // `Range<K>`, which no Rawr value is at the runner's class (#2778).
        let written = |ty: &convert::Type| ranges_written(ty, &argument);
        let held = match (form, representability) {
            (Some(item), _) => {
                let signature = item.signature();
                signature.inputs().iter().all(written) && written(signature.output())
            }
            (_, representability::Representability::Struct(plan)) => {
                plan.fields().iter().all(|field| written(field.ty()))
            }
            (_, representability::Representability::Enum(plan)) => plan
                .variants()
                .iter()
                .flat_map(representability::enumeration::Variant::fields)
                .all(|field| written(field.ty())),
            _ => true,
        };
        if !held {
            return Err(crate::Error::InstanceMismatch);
        }
        if structural {
            return Ok(());
        }
        let type_parameters = parameters
            .iter()
            .filter(|parameter| parameter.kind() == Kind::Type)
            .count();
        let constant_parameters = parameters
            .iter()
            .filter(|parameter| parameter.kind() == Kind::Constant)
            .count();
        // A call whose callables are slots needs each parameter to cross.
        // A crate's own callable value fills the one callable parameter a
        // script closure would as itself, as `Function::with`'s `impl Fn`
        // fills `Widget::map`'s `F`.
        if !self.slots.is_empty() {
            let crossings = form.map_or(&[][..], |item| item.crossings());
            let native = form.is_some_and(|item| item.call().is_some())
                && self.slots.iter().all(Slot::is_native);
            return if type_parameters == self.types.len()
                && constant_parameters == self.constants.len()
                && self.callable.is_none()
                && (!crossings.is_empty() || native)
            {
                Ok(())
            } else {
                Err(crate::Error::InstanceMismatch)
            };
        }
        if type_parameters == self.types.len()
            && constant_parameters == self.constants.len()
            && parameters
                .first()
                .map(|_| {
                    form.is_none_or(|item| {
                        item.class() == self.callable && item.binders() == self.binders.as_ref()
                    })
                })
                .unwrap_or(self.callable.is_none() && self.binders.is_empty())
        {
            Ok(())
        } else {
            Err(crate::Error::InstanceMismatch)
        }
    }

    pub const fn types(&self) -> &[convert::Type] {
        &self.types
    }

    pub(crate) const fn constants(&self) -> &[convert::Constant] {
        &self.constants
    }

    pub(crate) const fn binders(&self) -> &[Binder] {
        &self.binders
    }

    /// Inspect the closed callable ownership class selected by checked use.
    #[must_use]
    pub const fn callable_class(&self) -> Option<super::callable::Class> {
        self.callable
    }

    pub(super) fn into_parts(self) -> Parts {
        Parts {
            types: self.types,
            constants: self.constants,
            binders: self.binders,
            callable: self.callable,
            functions: self.functions,
            mappers: self.mappers,
            predicates: self.predicates,
            slots: self.slots,
            impls: self.impls,
        }
    }

    pub const fn function_items(&self) -> &[FunctionItem] {
        &self.functions
    }

    pub const fn event_mappers(&self) -> &[EventMapper] {
        &self.mappers
    }

    pub(crate) const fn predicate_proofs(&self) -> &[super::identity::Implementation] {
        &self.predicates
    }

    pub fn seal_predicates(&mut self, predicates: Box<[super::identity::Implementation]>) {
        self.predicates = predicates;
    }

    /// An instance of type arguments alone that no program's use made,
    /// its predicates not yet proven: one the floor holds at the class
    /// (`stand_in::configured`, D1156.3).
    pub fn configured(types: Box<[convert::Type]>) -> Self {
        Self {
            types,
            constants: Box::default(),
            binders: Box::default(),
            callable: None,
            functions: Box::default(),
            mappers: Box::default(),
            predicates: Box::default(),
            slots: Box::default(),
            impls: Box::default(),
        }
    }

    /// The instance `identity`, a use a demand holds, is made at, its
    /// predicates not yet proven.
    #[must_use]
    pub fn of(identity: &super::identity::Identity) -> Self {
        Self {
            types: identity.types().into(),
            constants: identity.constants().into(),
            binders: identity.binders().into(),
            callable: identity.callable(),
            functions: identity.function_items().into(),
            mappers: identity.event_mappers().into(),
            predicates: Box::default(),
            slots: identity.slots().into(),
            impls: identity.impls().into(),
        }
    }

    /// This instance with the type argument at `position` filled by a
    /// trait's stand-in, `stand_in`, its predicates not yet proven, for
    /// an instance whose arguments are types alone (D1156.3). `None` for
    /// one that passes a callable, a crate function, an event mapper or
    /// a slot, whose shape a stand-in may change.
    pub fn standing_in(&self, position: usize, stand_in: convert::Type) -> Option<Self> {
        if self.callable.is_some()
            || !self.functions.is_empty()
            || !self.mappers.is_empty()
            || !self.slots.is_empty()
        {
            return None;
        }
        let mut types = self.types.clone();
        *types.get_mut(position)? = stand_in;
        Some(Self {
            types,
            constants: self.constants.clone(),
            binders: self.binders.clone(),
            callable: None,
            functions: Box::default(),
            mappers: Box::default(),
            predicates: Box::default(),
            slots: Box::default(),
            impls: self.impls.clone(),
        })
    }

    /// This instance with the type argument at `position`, a trait's
    /// stand-in, filled by `hidden`, a native type a program callable's
    /// output crosses as the stand-in, its predicates not yet proven: the
    /// instance beside the stand-in's that the runner holds the stand-in's
    /// row of `hidden` by (D1200.2). Its slots and callable stay.
    #[must_use]
    pub fn holding(&self, position: usize, hidden: convert::Type) -> Option<Self> {
        let mut types = self.types.clone();
        *types.get_mut(position)? = hidden;
        Some(Self {
            types,
            constants: self.constants.clone(),
            binders: self.binders.clone(),
            callable: self.callable,
            functions: self.functions.clone(),
            mappers: self.mappers.clone(),
            predicates: Box::default(),
            slots: self.slots.clone(),
            impls: self.impls.clone(),
        })
    }

    /// This instance with the type argument at `position`, the output of
    /// the callable it passes at the input `input`, filled by a trait's
    /// stand-in, `stand_in`, its predicates not yet proven (D1200.1): the
    /// program's function or closure there gives its value as the stand-in.
    /// `None` unless a script function's slot or a script closure fills
    /// that input, or where the instance passes a crate function or an
    /// event mapper, whose output a stand-in doesn't change.
    pub fn output_standing_in(
        &self,
        position: usize,
        stand_in: convert::Type,
        input: u32,
    ) -> Option<Self> {
        // A script function's slot at the input, or else the script
        // closure the item's one callable takes.
        let script = match self.slots.iter().find(|slot| slot.position() == input) {
            Some(slot) => !slot.is_native(),
            None => self.callable.is_some(),
        };
        if !script || !self.functions.is_empty() || !self.mappers.is_empty() {
            return None;
        }
        let mut types = self.types.clone();
        *types.get_mut(position)? = stand_in;
        Some(Self {
            types,
            constants: self.constants.clone(),
            binders: self.binders.clone(),
            callable: self.callable,
            functions: Box::default(),
            mappers: Box::default(),
            predicates: Box::default(),
            slots: self.slots.clone(),
            impls: self.impls.clone(),
        })
    }
}

impl FunctionItem {
    /// The function item `identity` names, passed at the formal
    /// `position`. It proves nothing: a demand admits it only through its
    /// contract's checks, and the model makes one from a selector its
    /// contract accepted (`surface::Accepted::into_function_item`).
    #[must_use]
    pub fn new(position: u32, identity: super::identity::Identity) -> Self {
        Self {
            position,
            identity: Box::new(identity),
        }
    }

    #[must_use]
    pub const fn position(&self) -> u32 {
        self.position
    }

    #[must_use]
    pub const fn identity(&self) -> &super::identity::Identity {
        &self.identity
    }
}

impl EventMapper {
    /// Transform one checked symbolic mapper at the formal `position` into
    /// a non-authoritative instance proof.
    pub fn selected(position: u32, seal: [u8; 16]) -> Result<Self, crate::Error> {
        if seal == [0; 16] {
            return Err(crate::Error::InstanceMismatch);
        }
        Ok(Self {
            position,
            seal,
            projection: None,
        })
    }

    #[must_use]
    pub const fn position(&self) -> u32 {
        self.position
    }

    #[must_use]
    pub const fn seal(&self) -> &[u8; 16] {
        &self.seal
    }

    pub const fn projection(&self) -> Option<&EventProjection> {
        self.projection.as_ref()
    }
}

impl EventProjection {
    pub const fn profile(&self) -> &[u8; 32] {
        &self.profile
    }

    pub const fn profile_version(&self) -> u32 {
        self.profile_version
    }

    pub const fn profile_rules(&self) -> &[u8; 32] {
        &self.profile_rules
    }

    pub const fn profile_source(&self) -> &[u8; 32] {
        &self.profile_source
    }

    pub const fn profile_projection(&self) -> &[u8; 32] {
        &self.profile_projection
    }

    pub const fn source(&self) -> rawr_identity::Definition {
        self.source
    }

    pub const fn target(&self) -> rawr_identity::Definition {
        self.target
    }

    pub(crate) const fn selector(&self) -> &[u8; 32] {
        &self.selector
    }
}

impl Binder {
    /// Retain a rustc-normalized de Bruijn binder identity.
    #[must_use]
    pub const fn normalized(depth: u32, index: u32) -> Self {
        Self { depth, index }
    }

    /// Return the normalized de Bruijn depth.
    #[must_use]
    pub const fn depth(self) -> u32 {
        self.depth
    }

    /// Return the binder-local index.
    #[must_use]
    pub const fn index(self) -> u32 {
        self.index
    }
}

/// Whether each `Range` `ty` holds is of an element the bridge writes
/// where `argument` gives the type filling a parameter by its index: a
/// number or a `char`, as Rawr's ranges are. A parameter `argument`
/// doesn't fill stays as the plan classified it.
fn ranges_written<'a>(
    ty: &convert::Type,
    argument: &dyn Fn(u32) -> Option<&'a convert::Type>,
) -> bool {
    let written = |ty: &convert::Type| ranges_written(ty, argument);
    match ty {
        convert::Type::Range(element) => {
            let filled = match element.as_ref() {
                convert::Type::Parameter(index) => argument(*index),
                _ => None,
            };
            filled.is_none_or(|element| {
                matches!(element, convert::Type::Builtin(builtin)
                    if builtin.is_number() || *builtin == convert::Builtin::Char)
            })
        }
        convert::Type::Option(element)
        | convert::Type::Borrowed { ty: element, .. }
        | convert::Type::Sequence { element, .. }
        | convert::Type::ConstArray { element, .. }
        | convert::Type::ProfileMessage {
            payload: element, ..
        }
        | convert::Type::Projection { base: element, .. } => written(element),
        convert::Type::Result(ok, err) => written(ok) && written(err),
        convert::Type::FunctionItem { input, output } => written(input) && written(output),
        convert::Type::Tuple(members) => members.iter().all(written),
        convert::Type::Nominal { arguments, .. } | convert::Type::Script { arguments, .. } => {
            arguments.iter().all(written)
        }
        convert::Type::Object(object) => object.types().all(written),
        convert::Type::Unit
        | convert::Type::Never
        | convert::Type::Builtin(_)
        | convert::Type::Parameter(_)
        | convert::Type::Inferred
        | convert::Type::Constant(_) => true,
    }
}

fn concrete_type(ty: &convert::Type, depth: usize, limit: usize) -> Result<(), crate::Error> {
    let actual = depth.checked_add(1).ok_or(crate::Error::Limit {
        resource: "surface type depth",
        limit,
        actual: usize::MAX,
    })?;
    if actual > limit {
        return Err(crate::Error::Limit {
            resource: "surface type depth",
            limit,
            actual,
        });
    }
    match ty {
        convert::Type::Parameter(_) => Err(crate::Error::UnconstrainedGeneric),
        convert::Type::FunctionItem { .. } => Err(crate::Error::InstanceMismatch),
        convert::Type::Nominal { arguments, .. } | convert::Type::Script { arguments, .. } => {
            arguments
                .iter()
                .try_for_each(|argument| concrete_type(argument, actual, limit))
        }
        convert::Type::Tuple(members) => members
            .iter()
            .try_for_each(|member| concrete_type(member, actual, limit)),
        convert::Type::Option(element)
        | convert::Type::Borrowed { ty: element, .. }
        | convert::Type::Range(element)
        | convert::Type::Sequence { element, .. }
        | convert::Type::ProfileMessage {
            payload: element, ..
        }
        | convert::Type::Projection { base: element, .. } => concrete_type(element, actual, limit),
        // Its length is the instance's constant, never one of its types.
        convert::Type::ConstArray { .. } => Err(crate::Error::InstanceMismatch),
        convert::Type::Result(ok, err) => {
            concrete_type(ok, actual, limit)?;
            concrete_type(err, actual, limit)
        }
        convert::Type::Inferred
        | convert::Type::Unit
        | convert::Type::Never
        | convert::Type::Builtin(_)
        | convert::Type::Constant(_) => Ok(()),
        convert::Type::Object(object) => object
            .types()
            .try_for_each(|ty| concrete_type(ty, actual, limit)),
    }
}

/// The key of one instance of a generic imported item: a digest of its
/// type arguments in the item's declared order, as the runner holds them
/// ([`classed`]). Rawr keys a call by it, and the generated runner binds
/// the instance's adapter by it: what the runner binds at the class, as
/// the prepared set's `Shell<'_, __RawrClassed>`, is what a save finds at
/// `Shell<'_, Message>` of any such `Message` (D1159.3, D1193.3).
#[must_use]
pub fn key(types: &[convert::Type]) -> [u8; 32] {
    use sha2::{Digest as _, Sha256};
    let mut digest = Sha256::new();
    digest.update(b"rawr.instance.key/v1");
    digest.update(serde_json::to_vec(&classed(types)).unwrap_or_default());
    digest.finalize().into()
}

/// `types` as the runner holds them: each program type it holds by its
/// proxy written as its one class (D1125.1), a script type of no path and
/// no arguments, so an instance built at one program type is the instance
/// at another. A mirror is a Rust type of its own.
#[must_use]
pub fn classed(types: &[convert::Type]) -> Cow<'_, [convert::Type]> {
    if types.iter().any(names_class) {
        Cow::Owned(types.iter().map(as_held).collect())
    } else {
        Cow::Borrowed(types)
    }
}

/// Whether `ty` names a program type the runner holds as its class.
fn names_class(ty: &convert::Type) -> bool {
    match ty {
        convert::Type::Script {
            holder, arguments, ..
        } => holder.is_proxy() || arguments.iter().any(names_class),
        convert::Type::Nominal { arguments, .. } | convert::Type::Tuple(arguments) => {
            arguments.iter().any(names_class)
        }
        convert::Type::Option(element)
        | convert::Type::Range(element)
        | convert::Type::Borrowed { ty: element, .. }
        | convert::Type::Sequence { element, .. }
        | convert::Type::ConstArray { element, .. }
        | convert::Type::ProfileMessage {
            payload: element, ..
        }
        | convert::Type::Projection { base: element, .. } => names_class(element),
        convert::Type::Result(ok, err)
        | convert::Type::FunctionItem {
            input: ok,
            output: err,
        } => names_class(ok) || names_class(err),
        // A trait object's types are its own key (`crossing::Object`).
        convert::Type::Object(_)
        | convert::Type::Unit
        | convert::Type::Never
        | convert::Type::Builtin(_)
        | convert::Type::Parameter(_)
        | convert::Type::Constant(_)
        | convert::Type::Inferred => false,
    }
}

/// `ty` with each program type the runner holds as its class written as
/// the class ([`classed`]).
#[must_use]
pub fn as_held(ty: &convert::Type) -> convert::Type {
    let all = |types: &[convert::Type]| types.iter().map(as_held).collect();
    let boxed = |ty: &convert::Type| Box::new(as_held(ty));
    match ty {
        convert::Type::Script {
            holder: convert::Holder::Proxy,
            ..
        } => convert::Type::Script {
            path: Box::default(),
            arguments: Box::default(),
            holder: convert::Holder::Proxy,
        },
        convert::Type::Script {
            path,
            arguments,
            holder,
        } => convert::Type::Script {
            path: path.clone(),
            arguments: all(arguments),
            holder: holder.clone(),
        },
        convert::Type::Nominal {
            definition,
            arguments,
        } => convert::Type::Nominal {
            definition: *definition,
            arguments: all(arguments),
        },
        convert::Type::Tuple(members) => convert::Type::Tuple(all(members)),
        convert::Type::Option(element) => convert::Type::Option(boxed(element)),
        convert::Type::Range(element) => convert::Type::Range(boxed(element)),
        convert::Type::Borrowed { mutable, ty } => convert::Type::Borrowed {
            mutable: *mutable,
            ty: boxed(ty),
        },
        convert::Type::Sequence {
            element,
            owned,
            length,
        } => convert::Type::Sequence {
            element: boxed(element),
            owned: *owned,
            length: *length,
        },
        convert::Type::ConstArray { element, parameter } => convert::Type::ConstArray {
            element: boxed(element),
            parameter: *parameter,
        },
        convert::Type::ProfileMessage { mapper, payload } => convert::Type::ProfileMessage {
            mapper: *mapper,
            payload: boxed(payload),
        },
        convert::Type::Result(ok, err) => convert::Type::Result(boxed(ok), boxed(err)),
        convert::Type::FunctionItem { input, output } => convert::Type::FunctionItem {
            input: boxed(input),
            output: boxed(output),
        },
        ty => ty.clone(),
    }
}

/// [`key`] of an instance whose callables are the script functions
/// `slots` (D594): each function is an instance of its own, as each Rust
/// function is a type of its own.
#[must_use]
pub fn key_with_slots(types: &[convert::Type], slots: &[Slot]) -> [u8; 32] {
    if slots.is_empty() {
        return key(types);
    }
    use sha2::{Digest as _, Sha256};
    let mut digest = Sha256::new();
    digest.update(key(types));
    for slot in slots {
        digest.update(slot.position.to_le_bytes());
        digest.update(slot.key);
    }
    digest.finalize().into()
}

/// [`key_with_slots`] of an instance whose const parameters are
/// `constants`, as an array's length gives `N` (#1330): each length is an
/// instance of its own, as each Rust array length is a type of its own.
#[must_use]
pub fn key_with_constants(
    types: &[convert::Type],
    constants: &[convert::Constant],
    slots: &[Slot],
) -> [u8; 32] {
    let key = key_with_slots(types, slots);
    if constants.is_empty() {
        return key;
    }
    use sha2::{Digest as _, Sha256};
    let mut digest = Sha256::new();
    digest.update(key);
    digest.update(b"rawr.instance.constants/v1");
    digest.update(serde_json::to_vec(constants).unwrap_or_default());
    digest.finalize().into()
}

/// [`key_with_constants`] of an instance whose callable parameters crate
/// functions fill, each by its input's position and its selector's
/// fingerprint, as `.style(theme::text::base)` passes one: each function
/// is an instance of its own, as each Rust function is a type of its own.
#[must_use]
pub fn key_with_items(
    types: &[convert::Type],
    constants: &[convert::Constant],
    slots: &[Slot],
    items: &[(u32, [u8; 32])],
) -> [u8; 32] {
    let key = key_with_constants(types, constants, slots);
    if items.is_empty() {
        return key;
    }
    use sha2::{Digest as _, Sha256};
    let mut digest = Sha256::new();
    digest.update(key);
    digest.update(b"rawr.instance.items/v1");
    for (position, selector) in items {
        digest.update(position.to_le_bytes());
        digest.update(selector);
    }
    digest.finalize().into()
}

#[cfg(test)]
mod tests {
    use crate::classify::representability::convert;

    /// A member whose value holds a `Range` of its parameter is no member
    /// at the runner's class, whose range Rawr can't write, as rangemap's
    /// `IntoIter<K, V>::next` gives `Option<(Range<K>, V)>`; at a number it
    /// is (#2778).
    #[test]
    fn a_range_of_the_class_is_no_member() {
        use crate::classify::representability::{callable, signature, Representability};
        let next = Representability::FunctionItem(callable::Item::new(
            signature::Signature::new(
                Box::new([signature::Parameter::new(
                    0,
                    "K".into(),
                    signature::Kind::Type,
                )]),
                Box::default(),
                convert::Type::Option(Box::new(convert::Type::Tuple(Box::new([
                    convert::Type::Range(Box::new(convert::Type::Parameter(0))),
                    convert::Type::Unit,
                ])))),
            ),
            None,
            None,
            Box::default(),
            Box::default(),
        ));
        let standard = crate::limits::Limits::standard();
        let at = |ty| {
            super::Arguments::new(
                Box::new([ty]),
                Box::default(),
                Box::default(),
                None,
                &standard,
            )
            .expect("the arguments are bounded")
            .matches(&next)
        };
        let class = convert::Type::Script {
            path: Box::default(),
            arguments: Box::default(),
            holder: convert::Holder::Proxy,
        };
        assert!(matches!(at(class), Err(crate::Error::InstanceMismatch)));
        assert!(at(convert::Type::Builtin(convert::Builtin::U32)).is_ok());
    }

    /// A struct's instance is its arguments in order, a const parameter's
    /// as its value, as `Dial<3>` of `struct Dial<const STEPS: u32>` is
    /// (#2210). A type where the const goes, or a value where a type goes,
    /// is no instance of it.
    #[test]
    fn a_structs_instance_holds_its_const_argument_in_order() {
        use crate::classify::representability::{signature, structure, Representability};
        let dial = Representability::Struct(structure::Plan::new(
            None,
            Box::new([
                signature::Parameter::new(0, "T".into(), signature::Kind::Type),
                signature::Parameter::new(1, "STEPS".into(), signature::Kind::Constant),
            ]),
            crate::api::model::FieldForm::Record,
            Box::default(),
            false,
            true,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
        ));
        let standard = crate::limits::Limits::standard();
        let at = |types: Box<[convert::Type]>| {
            super::Arguments::new(types, Box::default(), Box::default(), None, &standard)
                .expect("the arguments are bounded")
                .matches(&dial)
        };
        let number = || convert::Type::Builtin(convert::Builtin::U32);
        let three = || convert::Type::Constant("3".into());
        assert!(at(Box::new([number(), three()])).is_ok());
        assert!(matches!(
            at(Box::new([three(), number()])),
            Err(crate::Error::InstanceMismatch)
        ));
        assert!(matches!(
            at(Box::new([number()])),
            Err(crate::Error::InstanceMismatch)
        ));
    }

    /// A structural row at the class serves each program type the runner
    /// holds as its class, as the prepared set's `__RawrClassed` and the
    /// program's `Message` are, and a mirror is its own type (D1193.3).
    #[test]
    fn a_proxy_held_program_type_keys_as_the_class() {
        let script = |path: &str, holder| convert::Type::Script {
            path: path.into(),
            arguments: Box::default(),
            holder,
        };
        let key = |ty| super::key(&[convert::Type::Option(Box::new(ty))]);
        assert_eq!(
            key(script("app::__RawrClassed", convert::Holder::Proxy)),
            key(script("app::Message", convert::Holder::Proxy)),
        );
        assert_ne!(
            key(script("app::Message", convert::Holder::Mirror)),
            key(script("app::Message", convert::Holder::Proxy)),
        );
    }

    /// An instance seals with its exact arguments and attaches function items.
    #[test]
    fn instance_arguments_are_sealed() {
        let types: Box<[convert::Type]> = Box::new([convert::Type::Unit, convert::Type::Unit]);
        let standard = crate::limits::Limits::standard();
        let arguments =
            super::Arguments::new(types, Box::default(), Box::default(), None, &standard)
                .expect("arguments seal");
        assert_eq!(arguments.types.len(), 2);
        let functions = arguments
            .with_function_items(Box::default())
            .expect("function items attach");
        assert!(functions.functions.is_empty());
    }
}
