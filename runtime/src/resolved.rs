//! Resolved item-header type references.

use crate::item;
use crate::{host, type_def, ImmutableString, Span};

// Large through a path's `Target::Host`; see `Target` for why it stays unboxed.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Type {
    Unit(Span),
    Tuple {
        members: Box<[Type]>,
        span: Span,
    },
    Path(Path),
    Reference {
        mutable: bool,
        lifetime: Option<Span>,
        target: Box<Type>,
        span: Span,
    },
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Path {
    pub name: ImmutableString,
    pub target: Target,
    pub arguments: Box<[Argument]>,
    pub span: Span,
}

// Boxing `Host` would rewrite its ~70 construction and match sites; header
// types are built while resolving, not per call.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Target {
    Builtin,
    Host {
        definition: host::type_def::Definition,
        owner: Option<host::facade::Dependency>,
    },
    Script {
        definition: type_def::Id,
        identity: type_def::Identity,
    },
    /// A generic type parameter of the enclosing item: any type, erased at
    /// runtime.
    Parameter,
    /// A function's `-> impl Bounds` (D1109): a type parameter no caller
    /// chooses, which its function's body fills. `None` until
    /// `resolve_function` gives it its function, and outside an output.
    Opaque(Option<Opaque>),
    /// The associated type named by the path's name of this type, which is a
    /// generic parameter or a script type: `T::Output`, `Self::Output`, and
    /// the trait declaring it: written (`<T as Shape>::Output`) or found
    /// once every item is resolved.
    Projection(Box<Type>, Option<ImmutableString>),
    /// A type alias, which a header reads as its target.
    Alias(Alias),
    /// A std type a `use` binds: its path as the `use` names it. A path
    /// through the name is that std path, which resolves as rustc resolves
    /// it: to Rawr's type for it, or to Rawr's not-yet error (D712.1) for
    /// one it doesn't represent yet. Never a resolved path's target.
    Std(ImmutableString),
}

/// Which opaque output a [`Target::Opaque`] is: the `index`th `impl` its
/// defining function's output writes, the function named at `function` in
/// `source`.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Opaque {
    source: crate::program::source::Id,
    function: Span,
    index: usize,
}

impl Opaque {
    /// The `index`th opaque output of the function whose name is at
    /// `function` in `source`.
    pub const fn new(source: crate::program::source::Id, function: Span, index: usize) -> Self {
        Self {
            source,
            function,
            index,
        }
    }

    /// The source of its function, and where its name is there.
    pub const fn function(&self) -> (crate::program::source::Id, Span) {
        (self.source, self.function)
    }

    /// Its source's index, the line and column its function's name starts
    /// at there, and its index: the numbers the generated text tells it by.
    pub fn numbers(&self) -> [usize; 4] {
        let start = self.function.start();
        [
            self.source.index(),
            start.line().unwrap_or_default(),
            start.position().unwrap_or_default(),
            self.index,
        ]
    }
}

/// A type alias's parameters and its target, resolved once in the module
/// that declares it. The target is `None` until it resolves.
///
/// Its target and defaults hold their places as they lie from where the
/// alias is declared, or for a facade's or a builtin's, from where it is
/// named ([`Self::relative_to`]), so a line added above leaves what reads
/// it the same (D1167.2). A use expands it at its own place
/// ([`Self::expand`]), and an error in a script alias's target is reported
/// while it resolves, at its place in its source.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Alias {
    pub params: Box<[ImmutableString]>,
    pub target: Option<Box<Type>>,
    /// Each parameter's default, by position, as a crate alias's `Theme =
    /// Plain` has; empty when none has one. A default may name the
    /// parameters before it.
    pub defaults: Box<[Option<Type>]>,
    /// For each lifetime its target writes, in the order [`Self::expand`]
    /// reaches them, the place among the alias's lifetime parameters of
    /// the one it names: `0` for the `'a` of `type Key<'a> = &'a str`, and
    /// `None` for `'static` or one the alias doesn't declare.
    #[cfg_attr(feature = "rust-import", serde(default))]
    pub lifetimes: Box<[Option<u8>]>,
}

impl Alias {
    /// A facade's alias of the builtin `name`, as iced's `markdown::Uri` is
    /// `String` (`host::Entry::Builtin`).
    pub fn builtin(name: &str, span: Span) -> Self {
        let span = span.relative_to(span.start());
        Self {
            params: Box::default(),
            target: Some(Box::new(Type::Path(Path {
                name: name.into(),
                target: Target::Builtin,
                arguments: Box::default(),
                span,
            }))),
            defaults: Box::default(),
            lifetimes: Box::default(),
        }
    }

    /// rawr's builtin `name` of one type parameter, as `use std::rc::Weak`
    /// names `Weak<T>`.
    pub fn generic_builtin(name: &str, span: Span) -> Self {
        let span = span.relative_to(span.start());
        let parameter = Type::Path(Path {
            name: "T".into(),
            target: Target::Parameter,
            arguments: Box::default(),
            span,
        });
        Self {
            params: Box::new(["T".into()]),
            target: Some(Box::new(Type::Path(Path {
                name: name.into(),
                target: Target::Builtin,
                arguments: Box::new([Argument::Type(parameter)]),
                span,
            }))),
            defaults: Box::default(),
            lifetimes: Box::default(),
        }
    }

    /// The alias with each place of its target and defaults as it lies
    /// from `origin`, where the alias is declared or named
    /// ([`Type::relative_to`]).
    #[must_use]
    pub fn relative_to(self, origin: crate::Position) -> Self {
        Self {
            target: self
                .target
                .map(|target| Box::new(target.relative_to(origin))),
            defaults: self
                .defaults
                .into_iter()
                .map(|default| default.map(|default| default.relative_to(origin)))
                .collect(),
            ..self
        }
    }

    /// `arguments` with each parameter not written filled by its default,
    /// as `Element<'a, Message>` leaves `Theme` to its default. `None` when
    /// they don't fill the parameters.
    pub fn complete(&self, arguments: Vec<Type>, span: Span) -> Option<Vec<Type>> {
        let mut arguments = arguments;
        if arguments.len() > self.params.len() {
            return None;
        }
        while arguments.len() < self.params.len() {
            let mut default = self.defaults.get(arguments.len())?.clone()?;
            substitute(
                &mut default,
                &self.params[..arguments.len()],
                &arguments,
                span,
            );
            arguments.push(default);
        }
        Some(arguments)
    }

    /// The alias's target with `arguments` for its parameters and the
    /// lifetimes written at `lifetimes` for its lifetime parameters, as
    /// `Key<'a>` of `type Key<'a> = &'a str` is `&'a str` at the use's
    /// `'a`, written at `span`.
    pub fn expand(&self, arguments: &[Type], lifetimes: &[Span], span: Span) -> Option<Type> {
        let mut ty = (**self.target.as_ref()?).clone();
        let mut named = self
            .lifetimes
            .iter()
            .map(|index| index.and_then(|index| lifetimes.get(usize::from(index)).copied()));
        place(&mut ty, (&self.params, arguments), span, &mut named);
        Some(ty)
    }
}

/// Each lifetime `ty` writes, in the order [`Alias::expand`] reaches
/// them: a reference's, then what it borrows, and a path's arguments'.
pub fn each_lifetime(ty: &Type, visit: &mut impl FnMut(Span)) {
    match ty {
        Type::Unit(_) => {}
        Type::Tuple { members, .. } => {
            for member in members.iter() {
                each_lifetime(member, visit);
            }
        }
        Type::Reference {
            lifetime, target, ..
        } => {
            if let Some(lifetime) = lifetime {
                visit(*lifetime);
            }
            each_lifetime(target, visit);
        }
        Type::Path(path) => {
            if let Target::Projection(base, _) = &path.target {
                each_lifetime(base, visit);
            }
            for argument in path.arguments.iter() {
                match argument {
                    Argument::Type(ty) => each_lifetime(ty, visit),
                    Argument::Lifetime(span) => visit(*span),
                }
            }
        }
    }
}

/// Replace each parameter of `params` in `ty` with its argument, and give
/// every node the span where the alias is written.
pub fn substitute(ty: &mut Type, params: &[ImmutableString], arguments: &[Type], at: Span) {
    place(ty, (params, arguments), at, &mut std::iter::empty());
}

/// [`substitute`], with each lifetime `ty` writes, in [`each_lifetime`]'s
/// order, at the span `lifetimes` gives it where it gives one.
fn place(
    ty: &mut Type,
    (params, arguments): (&[ImmutableString], &[Type]),
    at: Span,
    lifetimes: &mut dyn Iterator<Item = Option<Span>>,
) {
    match ty {
        Type::Unit(span) => *span = at,
        Type::Tuple { members, span } => {
            *span = at;
            for member in members.iter_mut() {
                place(member, (params, arguments), at, lifetimes);
            }
        }
        Type::Reference {
            lifetime,
            target,
            span,
            ..
        } => {
            *span = at;
            if lifetime.is_some()
                && let Some(Some(written)) = lifetimes.next()
            {
                *lifetime = Some(written);
            }
            place(target, (params, arguments), at, lifetimes);
        }
        Type::Path(path) => {
            if path.target == Target::Parameter
                && path.arguments.is_empty()
                && let Some(index) = params.iter().position(|param| *param == path.name)
                && let Some(argument) = arguments.get(index)
            {
                *ty = argument.clone();
                return;
            }
            path.span = at;
            if let Target::Projection(base, _) = &mut path.target {
                place(base, (params, arguments), at, lifetimes);
            }
            for argument in path.arguments.iter_mut() {
                match argument {
                    Argument::Type(ty) => place(ty, (params, arguments), at, lifetimes),
                    Argument::Lifetime(span) => *span = lifetimes.next().flatten().unwrap_or(at),
                }
            }
        }
    }
}

// Large through a path's `Target::Host`; see `Target` for why it stays unboxed.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Argument {
    Type(Type),
    Lifetime(Span),
}

/// The builtin path name of `dyn Trait` is `dyn Trait`: a trait object,
/// which at runtime is the value itself.
pub const DYN_PREFIX: &str = "dyn ";

/// The core's future, where no host's type runs futures.
pub const CORE_FUTURE: &str = "rawr::future::Future";

/// Whether a binding's `name` is a mark of a crate's object rather than
/// an associated type (`OBJECT_SEND`).
pub(crate) fn is_object_mark(name: &str) -> bool {
    matches!(
        name,
        OBJECT_SEND | OBJECT_SYNC | OBJECT_PINNED | OBJECT_STAND_IN
    )
}

/// The marks a crate's object a crate alias names carries among its
/// bindings, as futures's `BoxStream` is `Pin<Box<dyn Stream<Item = T> +
/// Send>>`: `+ Send`, `+ Sync`, and the pin of its box (D1142.4). No
/// associated type has such a name.
pub const OBJECT_SEND: &str = "+Send";
pub const OBJECT_SYNC: &str = "+Sync";
pub const OBJECT_PINNED: &str = "+Pin";
/// The mark of the runner's one stand-in for a crate trait, which a
/// program callable's output crosses as where a resident generic takes the
/// callable (D1200.1): an instance's signature names it apart from the
/// trait's boxed object.
pub const OBJECT_STAND_IN: &str = "+StandIn";

/// The builtin name of the unsized `str` a `&mut str` borrows.
pub const UNSIZED_STR: &str = "str";

/// The builtin path name of a return type's `impl Trait` of an imported
/// trait, until its function's body reveals the hidden type it stands for
/// (`lower_nominal::reveal`): `opaque freya::prelude::IntoElement`. No Rust
/// path spells it.
#[cfg(feature = "rust-import")]
pub const OPAQUE_PREFIX: &str = "opaque ";

/// Whether the trait of the trait object `dyn {name}` is native: its name
/// is a path (`native_trait`), where a crate trait's is its own name.
pub fn is_native_trait(name: &str) -> bool {
    name.contains("::")
}

impl Type {
    /// Where the type is written.
    pub const fn span(&self) -> Span {
        match self {
            Self::Unit(span) | Self::Tuple { span, .. } | Self::Reference { span, .. } => *span,
            Self::Path(path) => path.span,
        }
    }

    /// The type with each place it holds as it lies from `origin`, the
    /// start of the item that writes it ([`Span::relative_to`]).
    #[must_use]
    pub fn relative_to(mut self, origin: crate::Position) -> Self {
        self.relate(origin);
        self
    }

    /// Write each place of the type as it lies from `origin`.
    fn relate(&mut self, origin: crate::Position) {
        match self {
            Self::Unit(span) => *span = span.relative_to(origin),
            Self::Tuple { members, span } => {
                *span = span.relative_to(origin);
                for member in members.iter_mut() {
                    member.relate(origin);
                }
            }
            Self::Reference {
                lifetime,
                target,
                span,
                ..
            } => {
                *span = span.relative_to(origin);
                if let Some(lifetime) = lifetime {
                    *lifetime = lifetime.relative_to(origin);
                }
                target.relate(origin);
            }
            Self::Path(path) => {
                path.span = path.span.relative_to(origin);
                if let Target::Projection(base, _) = &mut path.target {
                    base.relate(origin);
                }
                for argument in path.arguments.iter_mut() {
                    match argument {
                        Argument::Type(ty) => ty.relate(origin),
                        Argument::Lifetime(span) => *span = span.relative_to(origin),
                    }
                }
            }
        }
    }

    /// Each part of this type, an impl's method's output, written where
    /// `declared`, the trait's, writes an opaque output, with that opaque
    /// path: what the impl refines the trait's `impl Trait` to, which
    /// rustc accepts (RFC 3245). Positions the two types don't share are
    /// left out.
    pub fn refinements<'a>(&'a self, declared: &'a Self, found: &mut Vec<(&'a Self, &'a Path)>) {
        match (self, declared) {
            (_, Self::Path(opaque)) if matches!(opaque.target, Target::Opaque(Some(_))) => {
                found.push((self, opaque));
            }
            (
                Self::Tuple { members, .. },
                Self::Tuple {
                    members: declared, ..
                },
            ) if members.len() == declared.len() => {
                for (member, declared) in members.iter().zip(declared.iter()) {
                    member.refinements(declared, found);
                }
            }
            (
                Self::Reference { target, .. },
                Self::Reference {
                    target: declared, ..
                },
            ) => target.refinements(declared, found),
            (Self::Path(path), Self::Path(declared))
                if path.name == declared.name
                    && path.arguments.len() == declared.arguments.len() =>
            {
                for (argument, declared) in path.arguments.iter().zip(declared.arguments.iter()) {
                    if let (Argument::Type(argument), Argument::Type(declared)) =
                        (argument, declared)
                    {
                        argument.refinements(declared, found);
                    }
                }
            }
            _ => {}
        }
    }

    /// This type with each part [`Self::refinements`] finds written as
    /// the trait's opaque path, as the trait's signature writes it.
    pub fn unrefined(&self, declared: &Self) -> Self {
        match (self, declared) {
            (_, Self::Path(opaque)) if matches!(opaque.target, Target::Opaque(Some(_))) => {
                declared.clone()
            }
            (
                Self::Tuple { members, span },
                Self::Tuple {
                    members: declared, ..
                },
            ) if members.len() == declared.len() => Self::Tuple {
                members: members
                    .iter()
                    .zip(declared.iter())
                    .map(|(member, declared)| member.unrefined(declared))
                    .collect(),
                span: *span,
            },
            (
                Self::Reference {
                    mutable,
                    lifetime,
                    target,
                    span,
                },
                Self::Reference {
                    target: declared, ..
                },
            ) => Self::Reference {
                mutable: *mutable,
                lifetime: *lifetime,
                target: Box::new(target.unrefined(declared)),
                span: *span,
            },
            (Self::Path(path), Self::Path(declared))
                if path.name == declared.name
                    && path.arguments.len() == declared.arguments.len() =>
            {
                Self::Path(Path {
                    arguments: path
                        .arguments
                        .iter()
                        .zip(declared.arguments.iter())
                        .map(|(argument, declared)| match (argument, declared) {
                            (Argument::Type(argument), Argument::Type(declared)) => {
                                Argument::Type(argument.unrefined(declared))
                            }
                            (argument, _) => argument.clone(),
                        })
                        .collect(),
                    ..path.clone()
                })
            }
            _ => self.clone(),
        }
    }

    /// The type as rustc writes it with its lifetimes erased: `&i32` of
    /// `&'a i32`, `S<'_>` of `S<'a>`.
    pub fn erased(&self) -> String {
        match self {
            Self::Unit(_) => "()".to_string(),
            Self::Tuple { members, .. } => {
                let members: Vec<String> = members.iter().map(Self::erased).collect();
                match &members[..] {
                    [only] => format!("({only},)"),
                    _ => format!("({})", members.join(", ")),
                }
            }
            Self::Reference {
                mutable, target, ..
            } => format!("&{}{}", if *mutable { "mut " } else { "" }, target.erased()),
            Self::Path(_) if self.is_str() => "&str".to_string(),
            Self::Path(path) => {
                let arguments: Vec<String> = path
                    .arguments
                    .iter()
                    .map(|argument| match argument {
                        Argument::Type(ty) => ty.erased(),
                        Argument::Lifetime(_) => "'_".to_string(),
                    })
                    .collect();
                if arguments.is_empty() {
                    path.name.to_string()
                } else {
                    format!("{}<{}>", path.name, arguments.join(", "))
                }
            }
        }
    }

    /// Whether this is a written `&str`: Rawr's `String` path with the
    /// reference's lifetime (`resolve`).
    pub fn is_str(&self) -> bool {
        matches!(self, Type::Path(path)
            if matches!(path.target, Target::Builtin)
                && path.name.as_str() == "String"
                && matches!(*path.arguments, [Argument::Lifetime(_)]))
    }

    /// `T` of `Option<T>`.
    pub fn option_element(&self) -> Option<&Type> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin) || path.name.as_str() != "Option" {
            return None;
        }
        path.arguments.iter().find_map(|argument| match argument {
            Argument::Type(ty) => Some(ty),
            Argument::Lifetime(_) => None,
        })
    }

    /// `T` of `Vec<T>`.
    pub fn vec_element(&self) -> Option<&Type> {
        self.builtin_element("Vec")
    }

    /// `T` of an argument-position `impl IntoIterator<Item = T>`, which a
    /// trampoline gives as the `Vec<T>` its items are drained into.
    pub fn iterated_element(&self) -> Option<&Type> {
        self.builtin_element(item::type_ref::INTO_ITER_TYPE)
    }

    /// `T` of a slice `[T]`.
    pub fn slice_element(&self) -> Option<&Type> {
        self.builtin_element(item::type_ref::SLICE_TYPE)
    }

    /// `T` of `VecDeque<T>`.
    pub fn deque_element(&self) -> Option<&Type> {
        self.builtin_element("VecDeque")
    }

    /// `T` of `Vec<T>`, `[T]` or `VecDeque<T>`: each an array of `T` at
    /// runtime.
    pub fn sequence_element(&self) -> Option<&Type> {
        self.vec_element()
            .or_else(|| self.slice_element())
            .or_else(|| self.deque_element())
    }

    /// The one type argument of the builtin type `name`.
    fn builtin_element(&self, name: &str) -> Option<&Type> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin) || path.name.as_str() != name {
            return None;
        }
        path.arguments.iter().find_map(|argument| match argument {
            Argument::Type(ty) => Some(ty),
            Argument::Lifetime(_) => None,
        })
    }

    /// `T` and `N` of an array type `[T; N]`.
    pub fn array_element(&self) -> Option<(&Type, item::type_ref::Length<'_>)> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin) {
            return None;
        }
        let length = item::type_ref::array_length(&path.name)?;
        path.arguments.iter().find_map(|argument| match argument {
            Argument::Type(ty) => Some((ty, length)),
            Argument::Lifetime(_) => None,
        })
    }

    /// `T` of `Box<T>`, the value itself at runtime.
    pub fn box_element(&self) -> Option<&Type> {
        self.pointer_element()
            .filter(|(pointer, _)| *pointer == "Box")
            .map(|(_, element)| element)
    }

    /// `T` of `Rc<T>` or `Arc<T>`, a counted pointer at runtime.
    pub fn counted_element(&self) -> Option<&Type> {
        self.pointer_element()
            .filter(|(pointer, _)| *pointer != "Box")
            .map(|(_, element)| element)
    }

    /// The name and `T` of `std::rc::Weak<T>` (`Weak`) or
    /// `std::sync::Weak<T>` (`SyncWeak`).
    pub fn weak_element(&self) -> Option<(&str, &Type)> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin)
            || !matches!(path.name.as_str(), "Weak" | "SyncWeak")
        {
            return None;
        }
        path.arguments.iter().find_map(|argument| match argument {
            Argument::Type(ty) => Some((path.name.as_str(), ty)),
            Argument::Lifetime(_) => None,
        })
    }

    /// The pointer's name and `T` of `Box<T>`, `Rc<T>` or `Arc<T>`.
    pub fn pointer_element(&self) -> Option<(&str, &Type)> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin)
            || !matches!(path.name.as_str(), "Box" | "Rc" | "Arc")
        {
            return None;
        }
        path.arguments.iter().find_map(|argument| match argument {
            Argument::Type(ty) => Some((path.name.as_str(), ty)),
            Argument::Lifetime(_) => None,
        })
    }

    /// The builtin name and `T` of a std thread or channel type:
    /// `JoinHandle<T>`, or `std::sync::mpsc`'s `Sender<T>` or `Receiver<T>`.
    pub fn thread_element(&self) -> Option<(&str, &Type)> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin)
            || !matches!(
                path.name.as_str(),
                "JoinHandle" | "LocalKey" | MPSC_SENDER | MPSC_RECEIVER
            )
        {
            return None;
        }
        path.arguments.iter().find_map(|argument| match argument {
            Argument::Type(ty) => Some((path.name.as_str(), ty)),
            Argument::Lifetime(_) => None,
        })
    }

    /// The cell's name and `T` of `std::cell::RefCell<T>`,
    /// `std::cell::Cell<T>` or `std::sync::Mutex<T>`.
    pub fn cell_element(&self) -> Option<(&str, &Type)> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin)
            || !matches!(path.name.as_str(), "RefCell" | "Cell" | "Mutex")
        {
            return None;
        }
        path.arguments.iter().find_map(|argument| match argument {
            Argument::Type(ty) => Some((path.name.as_str(), ty)),
            Argument::Lifetime(_) => None,
        })
    }

    /// `B` of `std::borrow::Cow<'_, B>`.
    pub fn cow_element(&self) -> Option<&Type> {
        self.builtin_element("Cow")
    }

    /// `T` of `std::cmp::Reverse<T>`.
    pub fn reverse_element(&self) -> Option<&Type> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin) || path.name.as_str() != "Reverse" {
            return None;
        }
        path.arguments.iter().find_map(|argument| match argument {
            Argument::Type(ty) => Some(ty),
            Argument::Lifetime(_) => None,
        })
    }

    /// `T` of the core's future of `T`, which `impl Future<Output = T>` and
    /// an `async fn`'s output are (D511.3).
    pub fn future_output(&self) -> Option<&Type> {
        let Type::Path(path) = self else {
            return None;
        };
        if path.name.as_str() != CORE_FUTURE || !matches!(path.target, Target::Host { .. }) {
            return None;
        }
        path.arguments.iter().find_map(|argument| match argument {
            Argument::Type(ty) => Some(ty),
            Argument::Lifetime(_) => None,
        })
    }

    /// `T` of `impl Iterator<Item = T>` and `impl IntoIterator<Item = T>`,
    /// and whether it is the latter.
    pub fn iterator_item(&self) -> Option<(&Type, bool)> {
        let Type::Path(path) = self else {
            return None;
        };
        let into = match path.name.as_str() {
            item::type_ref::ITER_TYPE | item::type_ref::PEEKABLE_TYPE => false,
            item::type_ref::INTO_ITER_TYPE => true,
            _ => return None,
        };
        if !matches!(path.target, Target::Builtin) {
            return None;
        }
        path.arguments.iter().find_map(|argument| match argument {
            Argument::Type(ty) => Some((ty, into)),
            Argument::Lifetime(_) => None,
        })
    }

    /// `HashMap<K, V>`, `BTreeMap<K, V>`, `HashSet<K>`, `BTreeSet<K>`: the
    /// collection's name and its type arguments.
    pub fn keyed_arguments(&self) -> Option<(&str, Vec<&Type>)> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin)
            || !matches!(
                path.name.as_str(),
                "HashMap" | "HashSet" | "BTreeMap" | "BTreeSet"
            )
        {
            return None;
        }
        let arguments = path
            .arguments
            .iter()
            .filter_map(|argument| match argument {
                Argument::Type(ty) => Some(ty),
                Argument::Lifetime(_) => None,
            })
            .collect();
        Some((path.name.as_str(), arguments))
    }

    /// The imported trait of a return type's `impl Trait` whose hidden type
    /// is not yet revealed (`OPAQUE_PREFIX`).
    #[cfg(feature = "rust-import")]
    pub fn opaque_trait(&self) -> Option<&str> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin) {
            return None;
        }
        path.name.as_str().strip_prefix(OPAQUE_PREFIX)
    }

    /// Whether an opaque `impl Trait` is anywhere in this type.
    #[cfg(feature = "rust-import")]
    pub fn has_opaque(&self) -> bool {
        match self {
            Type::Unit(_) => false,
            Type::Tuple { members, .. } => members.iter().any(Type::has_opaque),
            Type::Reference { target, .. } => target.has_opaque(),
            Type::Path(path) => {
                self.opaque_trait().is_some()
                    || path.arguments.iter().any(|argument| match argument {
                        Argument::Type(ty) => ty.has_opaque(),
                        Argument::Lifetime(_) => false,
                    })
            }
        }
    }

    /// The trait of a trait object type `dyn Trait`.
    pub fn dyn_trait(&self) -> Option<&str> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin) {
            return None;
        }
        path.name.as_str().strip_prefix(DYN_PREFIX)
    }

    /// The associated type bindings of a trait object type
    /// `dyn Trait<Name = T>`: each name and type.
    pub fn dyn_bindings(&self) -> Vec<(ImmutableString, &Type)> {
        self.bindings()
    }

    /// The associated type bindings of an imported trait's `impl
    /// Trait<Name = T>` output (`OPAQUE_PREFIX`): each name and type.
    #[cfg(feature = "rust-import")]
    pub fn opaque_bindings(&self) -> Vec<(ImmutableString, &Type)> {
        self.bindings()
    }

    /// The type arguments of an imported trait's `impl Trait<..>` output
    /// (`OPAQUE_PREFIX`), its bindings left out.
    #[cfg(feature = "rust-import")]
    pub fn opaque_arguments(&self) -> Vec<&Type> {
        self.dyn_arguments()
    }

    /// The `Name = T` bindings a trait path's arguments keep as
    /// `=Name<T>`.
    fn bindings(&self) -> Vec<(ImmutableString, &Type)> {
        let Type::Path(path) = self else {
            return Vec::new();
        };
        path.arguments
            .iter()
            .filter_map(|argument| match argument {
                Argument::Type(Type::Path(binding)) => {
                    let name = binding.name.strip_prefix(item::type_ref::BINDING_PREFIX)?;
                    if is_object_mark(name) {
                        return None;
                    }
                    match &binding.arguments[..] {
                        [Argument::Type(ty)] => Some((ImmutableString::from(name), ty)),
                        _ => None,
                    }
                }
                _ => None,
            })
            .collect()
    }

    /// Whether a trait object of a crate alias carries `mark`
    /// (`OBJECT_SEND`, `OBJECT_SYNC` or `OBJECT_PINNED`).
    pub fn dyn_marked(&self, mark: &str) -> bool {
        let Type::Path(path) = self else {
            return false;
        };
        path.arguments.iter().any(|argument| {
            matches!(argument, Argument::Type(Type::Path(binding))
                if binding.name.strip_prefix(item::type_ref::BINDING_PREFIX) == Some(mark))
        })
    }

    /// The type arguments of a trait object's generic trait:
    /// `i64` of `dyn Convert<i64>`.
    pub fn dyn_arguments(&self) -> Vec<&Type> {
        let Type::Path(path) = self else {
            return Vec::new();
        };
        path.arguments
            .iter()
            .filter_map(|argument| match argument {
                Argument::Type(Type::Path(binding))
                    if binding.name.starts_with(item::type_ref::BINDING_PREFIX) =>
                {
                    None
                }
                Argument::Type(ty) => Some(ty),
                Argument::Lifetime(_) => None,
            })
            .collect()
    }

    /// Whether this is a function type whose call borrows it only shared:
    /// `fn(..)` or `Fn(..)`, not `FnMut` or `FnOnce`.
    pub fn is_shared_call_fn(&self) -> bool {
        matches!(self, Type::Path(path)
        if matches!(path.target, Target::Builtin)
            && matches!(
                path.name.as_str(),
                item::type_ref::FN_TYPE | item::type_ref::FN_POINTER_TYPE
            ))
    }

    /// Whether this is a boxed function type whose call borrows it `&mut`
    /// through the box: `Box<dyn FnMut(..)>` or `Box<dyn FnOnce(..)>`.
    pub fn is_boxed_mutable_call_fn(&self) -> bool {
        self.pointer_element().is_some_and(|(pointer, element)| {
            pointer == "Box"
                && matches!(element, Type::Path(path)
                if matches!(path.target, Target::Builtin)
                    && matches!(
                        path.name.as_str(),
                        item::type_ref::FN_MUT_TYPE | item::type_ref::FN_ONCE_TYPE
                    ))
        })
    }

    /// The inputs and output of a function type `fn(A, ..) -> B`.
    pub fn fn_signature(&self) -> Option<(Vec<&Type>, &Type)> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin) || !item::type_ref::is_fn_type(&path.name) {
            return None;
        }
        let mut types = path
            .arguments
            .iter()
            .filter_map(|argument| match argument {
                Argument::Type(ty) => Some(ty),
                Argument::Lifetime(_) => None,
            })
            .collect::<Vec<_>>();
        let output = types.pop()?;
        Some((types, output))
    }

    /// `T` and `E` of `Result<T, E>`.
    pub fn result_elements(&self) -> Option<(&Type, &Type)> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin) || path.name.as_str() != "Result" {
            return None;
        }
        let mut types = path.arguments.iter().filter_map(|argument| match argument {
            Argument::Type(ty) => Some(ty),
            Argument::Lifetime(_) => None,
        });
        Some((types.next()?, types.next()?))
    }
}

/// `ty` with each generic parameter `types` names replaced by its type.
pub fn substitute_parameters(ty: &Type, types: &[(ImmutableString, Type)]) -> Type {
    match ty {
        Type::Path(path) if matches!(path.target, Target::Parameter) => {
            if let Some((_, replaced)) = types.iter().find(|(name, _)| *name == path.name) {
                return replaced.clone();
            }
            ty.clone()
        }
        // `T::Output` at `T`'s type: `<u8 as Add>::Output`.
        Type::Path(
            path @ Path {
                target: Target::Projection(base, trait_name),
                ..
            },
        ) => Type::Path(Path {
            target: Target::Projection(
                Box::new(substitute_parameters(base, types)),
                trait_name.clone(),
            ),
            ..path.clone()
        }),
        Type::Path(path) => Type::Path(Path {
            arguments: path
                .arguments
                .iter()
                .map(|argument| match argument {
                    Argument::Type(ty) => Argument::Type(substitute_parameters(ty, types)),
                    lifetime @ Argument::Lifetime(_) => lifetime.clone(),
                })
                .collect(),
            ..path.clone()
        }),
        Type::Reference {
            mutable,
            lifetime,
            target,
            span,
        } => Type::Reference {
            mutable: *mutable,
            lifetime: *lifetime,
            target: Box::new(substitute_parameters(target, types)),
            span: *span,
        },
        Type::Tuple { members, span } => Type::Tuple {
            members: members
                .iter()
                .map(|member| substitute_parameters(member, types))
                .collect(),
            span: *span,
        },
        Type::Unit(span) => Type::Unit(*span),
    }
}

/// Rawr's builtin name for `std::sync::mpsc::Sender`, which no program's
/// or crate's type is named.
pub const MPSC_SENDER: &str = "MpscSender";

/// Rawr's builtin name for `std::sync::mpsc::Receiver`.
pub const MPSC_RECEIVER: &str = "MpscReceiver";

/// A type as Rust spells it, generic arguments included.
pub fn full_type_name(ty: &Type) -> String {
    type_name_of(ty, false)
}

pub fn type_name_of(ty: &Type, canonical: bool) -> String {
    let name = |ty| type_name_of(ty, canonical);
    match ty {
        Type::Unit(_) => "()".into(),
        Type::Tuple { members, .. } => format!(
            "({})",
            members.iter().map(name).collect::<Vec<_>>().join(", ")
        ),
        // `&str` is `String` marked borrowed, and a type apart from it.
        Type::Path(_) if ty.is_str() => "&str".into(),
        Type::Path(path) => {
            let arguments = path
                .arguments
                .iter()
                .filter_map(|argument| match argument {
                    Argument::Type(ty) => Some(name(ty)),
                    Argument::Lifetime(_) => None,
                })
                .collect::<Vec<_>>();
            let written = match &path.target {
                Target::Host { definition, .. } if canonical => definition.path(),
                _ => path.name.to_string(),
            };
            if let Target::Projection(base, _) = &path.target {
                format!("{}::{}", name(base), path.name)
            } else if arguments.is_empty()
                // An opaque output's arguments are the parameters it
                // captures, which it never writes (D1109).
                || matches!(path.target, Target::Opaque(_))
            {
                written
            } else {
                format!("{written}<{}>", arguments.join(", "))
            }
        }
        Type::Reference {
            mutable, target, ..
        } => format!("&{}{}", if *mutable { "mut " } else { "" }, name(target)),
    }
}
