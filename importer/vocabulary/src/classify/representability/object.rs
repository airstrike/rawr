//! A trait object of a crate's trait behind a pointer, as tracing-core's
//! `Identifier(&'static dyn Callsite)` holds one: `&'static dyn Trait`,
//! `&'a dyn Trait` or `Box<dyn Trait>`, with its auto traits (D872).
//!
//! Native code makes the object. A program's value coerced to one crosses
//! tagged with the type it was coerced from ([`tag`]); the runner's adapter
//! finds that type among the crate's impls of the trait and coerces its
//! value, as rustc coerces it.

use rawr_identity::object::{Auto, Pointer};
use serde::{Deserialize, Serialize};

use super::convert::Type;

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
    principal: rawr_identity::Definition,
    arguments: Box<[Type]>,
    /// The associated types it binds, by name (D1142.4).
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    bindings: Box<[Binding]>,
    auto: Box<[Auto]>,
    /// What a program's function or closure fills the trait with, when the
    /// crate implements it for every callable of one signature, as iced's
    /// `impl<T: Fn(Input, &Theme) -> Style> Highlighter<Input, Theme> for
    /// T` (#1981).
    #[serde(default, skip_serializing_if = "crate::written::none")]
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
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    kept: Box<[u32]>,
    /// The method's own early-bound lifetime parameters, by name, as
    /// iced's `Widget::_boxed<'a>(self) where Self: Sized + 'a` declares
    /// `'a`: the impl's method declares them too, or rustc says E0195.
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    lifetimes: Box<[Box<str>]>,
    /// The method's own `where` clauses that bind those lifetimes early
    /// or bound `Self`, which the impl's method writes as the trait does.
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    clauses: Box<[Clause]>,
}

/// One `where` clause of a trait's method a stand-in's impl writes as the
/// trait does (`Method::clauses`). A lifetime is its name, `static` for
/// `'static`.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Clause {
    /// `Self: Sized`.
    SelfSized,
    /// `Self: 'lifetime`.
    SelfOutlives(Box<str>),
    /// `'longer: 'shorter`.
    Outlives { longer: Box<str>, shorter: Box<str> },
}

impl Method {
    #[must_use]
    pub fn new(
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
            lifetimes: Box::new([]),
            clauses: Box::new([]),
        }
    }

    /// The method, declaring its own early-bound `lifetimes` and writing
    /// its `clauses` as the trait does.
    #[must_use]
    pub fn with_generics(self, lifetimes: Box<[Box<str>]>, clauses: Box<[Clause]>) -> Self {
        Self {
            lifetimes,
            clauses,
            ..self
        }
    }

    /// Its own early-bound lifetime parameters, by name.
    #[must_use]
    pub fn lifetimes(&self) -> &[Box<str>] {
        &self.lifetimes
    }

    /// Its own `where` clauses, as the trait writes them.
    #[must_use]
    pub fn clauses(&self) -> &[Clause] {
        &self.clauses
    }

    /// The method, whose output borrows the inputs at `kept` as long as it
    /// borrows the receiver.
    #[must_use]
    pub fn with_kept(self, kept: Box<[u32]>) -> Self {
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
    pub const fn new(identity: [u8; 32], path: Box<str>, methods: Box<[Method]>) -> Self {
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
        principal: rawr_identity::Definition,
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
    pub fn try_map<E>(&self, mut map: impl FnMut(&Type) -> Result<Type, E>) -> Result<Self, E> {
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
    pub const fn principal(&self) -> &rawr_identity::Definition {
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
/// `format_args!` as [`ARGUMENTS`], a crate type by its identity, at its
/// arguments where it is generic, as `#..<class, #..>` (`spelled`). `None`
/// for another type, which no impl the adapter knows is for.
#[must_use]
pub fn tag(ty: &Type) -> Option<String> {
    match ty {
        // The program's `format_args!` (#1561).
        Type::Builtin(super::convert::Builtin::Arguments) => Some(ARGUMENTS.to_owned()),
        Type::Builtin(builtin) => builtin.rust_name().map(str::to_owned),
        Type::Nominal { .. } => spelled(ty),
        _ => None,
    }
}

/// The class a program's type is held as where native code takes it,
/// whatever its path and arguments (D1125.1), as a generic type's tag
/// spells it.
pub const CLASS: &str = "class";

/// `ty` as a tag spells it, one text per type: a crate type by its
/// identity and its arguments, a program's type as [`CLASS`], and std's
/// types and primitives as Rust writes them. `None` for a type no runner
/// names, as a parameter, an inferred type or an object.
fn spelled(ty: &Type) -> Option<String> {
    use super::convert::Builtin;
    use std::fmt::Write as _;
    let all = |types: &[Type]| {
        types
            .iter()
            .map(spelled)
            .collect::<Option<Vec<_>>>()
            .map(|spelled| spelled.join(", "))
    };
    Some(match ty {
        Type::Unit => "()".to_owned(),
        Type::Builtin(Builtin::String) => "String".to_owned(),
        Type::Builtin(Builtin::Str) => "&str".to_owned(),
        Type::Builtin(Builtin::StaticStr) => "&'static str".to_owned(),
        Type::Builtin(builtin) => builtin.rust_name()?.to_owned(),
        Type::Nominal {
            definition,
            arguments,
        } => {
            let mut text = String::from("#");
            for byte in definition.as_bytes() {
                write!(text, "{byte:02x}").ok()?;
            }
            if !arguments.is_empty() {
                write!(text, "<{}>", all(arguments)?).ok()?;
            }
            text
        }
        Type::Script { .. } => CLASS.to_owned(),
        Type::Option(inner) => format!("Option<{}>", spelled(inner)?),
        Type::Result(ok, err) => format!("Result<{}, {}>", spelled(ok)?, spelled(err)?),
        Type::Sequence {
            element,
            length: Some(length),
            ..
        } => format!("[{}; {length}]", spelled(element)?),
        Type::Sequence { element, .. } => format!("Vec<{}>", spelled(element)?),
        Type::Tuple(members) => format!("({})", all(members)?),
        Type::Borrowed { mutable: true, ty } => format!("&mut {}", spelled(ty)?),
        Type::Borrowed { mutable: false, ty } => format!("&{}", spelled(ty)?),
        Type::Constant(value) => value.to_string(),
        _ => return None,
    })
}

/// A native type whose value a trait's stand-in holds as the trait's
/// object (D1200.2), as iced's `Column<'_, Message>` where a view's output
/// crosses at `Widget`'s stand-in: the runner makes the stand-in of such a
/// value by a generic row of its own, one per type.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Row {
    stand_in: Object,
    hidden: Type,
    tag: String,
}

impl Row {
    /// The row that holds a value of `hidden` in `stand_in`, a stand-in
    /// object. `None` where `hidden` is no native type, as a program's type
    /// is, which the stand-in holds as the program's value, or a type no
    /// tag spells.
    #[must_use]
    pub fn new(stand_in: &Object, hidden: &Type) -> Option<Self> {
        if stand_in.pointer() != Pointer::StandIn || !matches!(hidden, Type::Nominal { .. }) {
            return None;
        }
        Some(Self {
            stand_in: stand_in.clone(),
            hidden: hidden.clone(),
            tag: tag(hidden)?,
        })
    }

    /// The stand-in that holds the value.
    #[must_use]
    pub const fn stand_in(&self) -> &Object {
        &self.stand_in
    }

    /// The native type of the value it holds.
    #[must_use]
    pub const fn hidden(&self) -> &Type {
        &self.hidden
    }

    /// The tag a value of the type crosses with ([`tag`]).
    #[must_use]
    pub fn tag(&self) -> &str {
        &self.tag
    }
}

/// The rows a runner holds for the instances it holds, each an item's
/// selector and its type arguments: each type argument of a use at a
/// position where an instance of the same item holds a stand-in, its other
/// type arguments as the use has them. The floor holds the instance at the
/// stand-in because the use's (D1156.3), so the use's type is one whose
/// value a save may give the instance (D1200.2).
#[must_use]
pub fn rows<'a>(
    instances: impl IntoIterator<Item = (&'a [u8; 32], &'a [Type])>,
) -> std::collections::BTreeSet<Row> {
    let standing =
        |ty: &Type| matches!(ty, Type::Object(object) if object.pointer() == Pointer::StandIn);
    let mut items = std::collections::BTreeMap::<&[u8; 32], Vec<&[Type]>>::new();
    for (selector, types) in instances {
        items.entry(selector).or_default().push(types);
    }
    let mut found = std::collections::BTreeSet::new();
    for instances in items.values() {
        for held in instances.iter().filter(|held| held.iter().any(standing)) {
            for used in instances {
                let paired = used.len() == held.len()
                    && held
                        .iter()
                        .zip(*used)
                        .all(|(held, used)| standing(held) || held == used);
                if !paired {
                    continue;
                }
                for (held, used) in held.iter().zip(*used) {
                    if let Type::Object(object) = held
                        && let Some(row) = Row::new(object, used)
                    {
                        found.insert(row);
                    }
                }
            }
        }
    }
    found
}

/// A row the running build lacks (D1200.2): its stand-in can't hold a
/// value of its native type, so a save that gives one is refused at the
/// operation with the previous generation running, as a missing structural
/// row is (D1157.3).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Unheld(Row);

impl Unheld {
    #[must_use]
    pub const fn new(row: Row) -> Self {
        Self(row)
    }

    /// The row it lacks.
    #[must_use]
    pub const fn row(&self) -> &Row {
        &self.0
    }
}

impl std::fmt::Display for Unheld {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "holding a value of `{}` as its trait's stand-in",
            self.0.tag
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Object, Row, Type};
    use rawr_identity::object::Pointer;
    use rawr_identity::Definition;

    fn nominal(byte: u8, arguments: Vec<Type>) -> Type {
        Type::Nominal {
            definition: Definition::authenticated([byte; 32]),
            arguments: arguments.into_boxed_slice(),
        }
    }

    fn message() -> Type {
        Type::Script {
            path: "app::Message".into(),
            arguments: Box::default(),
            holder: super::super::convert::Holder::Proxy,
        }
    }

    /// A generic crate type's tag spells its arguments, a program's type
    /// among them as the class, so the lowering's tag and the runner's
    /// agree whatever the program names its type.
    #[test]
    fn a_generic_types_tag_spells_a_programs_type_as_the_class() {
        let column = nominal(1, vec![message(), nominal(2, Vec::new())]);
        let tag = super::tag(&column).expect("a crate type at its arguments has a tag");
        assert_eq!(
            tag,
            format!("#{}<class, #{}>", "01".repeat(32), "02".repeat(32))
        );
        assert_eq!(
            super::tag(&nominal(1, Vec::new())),
            Some(format!("#{}", "01".repeat(32)))
        );
        assert_eq!(super::tag(&nominal(1, vec![Type::Inferred])), None);
    }

    /// A use of an item at a native widget gives a row of the stand-in the
    /// item is held at beside it, and a program's type or an item held at
    /// other arguments gives none.
    #[test]
    fn a_use_beside_an_instance_at_a_stand_in_gives_its_row() {
        let stand_in = Object::new(
            Pointer::StandIn,
            Definition::authenticated([9; 32]),
            Box::new([message()]),
            Vec::new(),
        );
        let standing = Type::Object(Box::new(stand_in.clone()));
        let column = nominal(1, vec![message()]);
        let boxed = [7; 32];
        let other = [8; 32];
        let held = [message(), standing.clone()];
        let used = [message(), column.clone()];
        let program = [message(), message()];
        let elsewhere = [nominal(3, Vec::new()), nominal(4, Vec::new())];
        let rows = super::rows([
            (&boxed, &held[..]),
            (&boxed, &used[..]),
            (&boxed, &program[..]),
            (&boxed, &elsewhere[..]),
            (&other, &[message(), nominal(5, Vec::new())][..]),
        ]);
        assert_eq!(
            rows.into_iter().collect::<Vec<_>>(),
            vec![Row::new(&stand_in, &column).expect("a crate type's row")]
        );
    }
}
