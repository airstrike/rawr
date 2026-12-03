//! Resolved item-header type references.

use super::Error;
use crate::item;
use crate::{host, type_def, ImmutableString, Span};
use std::collections::BTreeMap;

// Large through a path's `Target::Host`; see `Target` for why it stays unboxed.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(crate) enum Type {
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

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(crate) struct Path {
    pub name: ImmutableString,
    pub target: Target,
    pub arguments: Box<[Argument]>,
    pub span: Span,
}

// Boxing `Host` would rewrite its ~70 construction and match sites; header
// types are built while resolving, not per call.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(crate) enum Target {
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
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(crate) struct Opaque {
    source: crate::program::source::Id,
    function: Span,
    index: usize,
}

impl Opaque {
    /// The `index`th opaque output of the function whose name is at
    /// `function` in `source`.
    pub(crate) const fn new(
        source: crate::program::source::Id,
        function: Span,
        index: usize,
    ) -> Self {
        Self {
            source,
            function,
            index,
        }
    }

    /// The source of its function, and where its name is there.
    pub(crate) const fn function(&self) -> (crate::program::source::Id, Span) {
        (self.source, self.function)
    }

    /// Its source's index, the line and column its function's name starts
    /// at there, and its index: the numbers the generated text tells it by.
    pub(crate) fn numbers(&self) -> [usize; 4] {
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
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(crate) struct Alias {
    pub params: Box<[ImmutableString]>,
    pub target: Option<Box<Type>>,
    /// Each parameter's default, by position, as a crate alias's `Theme =
    /// Plain` has; empty when none has one. A default may name the
    /// parameters before it.
    pub defaults: Box<[Option<Type>]>,
}

impl Alias {
    /// A facade's alias of the builtin `name`, as iced's `markdown::Uri` is
    /// `String` (`host::Entry::Builtin`).
    pub(crate) fn builtin(name: &str, span: Span) -> Self {
        Self {
            params: Box::default(),
            target: Some(Box::new(Type::Path(Path {
                name: name.into(),
                target: Target::Builtin,
                arguments: Box::default(),
                span,
            }))),
            defaults: Box::default(),
        }
    }

    /// rawr's builtin `name` of one type parameter, as `use std::rc::Weak`
    /// names `Weak<T>`.
    pub(crate) fn generic_builtin(name: &str, span: Span) -> Self {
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
        }
    }

    /// A crate's type alias (`host::Entry::TypeAlias`), as `iced::Result`
    /// is `Result<(), iced::Error>`. `None` when a header cannot name what
    /// it names.
    pub(crate) fn host(
        alias: &host::facade::TypeAlias,
        host: &host::Registry,
        span: Span,
    ) -> Option<Self> {
        let params = alias.parameters();
        let owner = host.type_owner(&alias.path().to_string()).cloned();
        let parameters = params
            .iter()
            .map(|name| {
                Type::Path(Path {
                    name: name.clone(),
                    target: Target::Parameter,
                    arguments: Box::default(),
                    span,
                })
            })
            .collect::<Vec<_>>();
        let named = |ty: &host::type_ref::Type| {
            host_type(ty, params, &parameters, owner.as_ref(), None, host, span)
        };
        Some(Self {
            params: params.into(),
            target: Some(Box::new(named(alias.target())?)),
            defaults: alias
                .defaults()
                .iter()
                .map(|default| match default {
                    Some(default) => named(default).map(Some),
                    None => Some(None),
                })
                .collect::<Option<_>>()?,
        })
    }

    /// `arguments` with each parameter not written filled by its default,
    /// as `Element<'a, Message>` leaves `Theme` to its default. `None` when
    /// they don't fill the parameters.
    pub(crate) fn complete(&self, arguments: Vec<Type>, span: Span) -> Option<Vec<Type>> {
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

    /// The alias's target with `arguments` for its parameters, written at
    /// `span`.
    pub(crate) fn expand(&self, arguments: &[Type], span: Span) -> Option<Type> {
        let mut ty = (**self.target.as_ref()?).clone();
        substitute(&mut ty, &self.params, arguments, span);
        Some(ty)
    }
}

/// Replace each parameter of `params` in `ty` with its argument, and give
/// every node the span where the alias is written.
fn substitute(ty: &mut Type, params: &[ImmutableString], arguments: &[Type], at: Span) {
    match ty {
        Type::Unit(span) => *span = at,
        Type::Tuple { members, span } => {
            *span = at;
            for member in members.iter_mut() {
                substitute(member, params, arguments, at);
            }
        }
        Type::Reference { target, span, .. } => {
            *span = at;
            substitute(target, params, arguments, at);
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
                substitute(base, params, arguments, at);
            }
            for argument in path.arguments.iter_mut() {
                match argument {
                    Argument::Type(ty) => substitute(ty, params, arguments, at),
                    Argument::Lifetime(span) => *span = at,
                }
            }
        }
    }
}

// Large through a path's `Target::Host`; see `Target` for why it stays unboxed.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(crate) enum Argument {
    Type(Type),
    Lifetime(Span),
}

/// The builtin path name of `dyn Trait` is `dyn Trait`: a trait object,
/// which at runtime is the value itself.
pub(crate) const DYN_PREFIX: &str = "dyn ";

/// The marks a crate's object a crate alias names carries among its
/// bindings, as futures's `BoxStream` is `Pin<Box<dyn Stream<Item = T> +
/// Send>>`: `+ Send`, `+ Sync`, and the pin of its box (D1142.4). No
/// associated type has such a name.
pub(crate) const OBJECT_SEND: &str = "+Send";
pub(crate) const OBJECT_SYNC: &str = "+Sync";
pub(crate) const OBJECT_PINNED: &str = "+Pin";

/// The builtin name of the unsized `str` a `&mut str` borrows.
pub(crate) const UNSIZED_STR: &str = "str";

/// The builtin path name of a return type's `impl Trait` of an imported
/// trait, until its function's body reveals the hidden type it stands for
/// (`lower_nominal::reveal`): `opaque freya::prelude::IntoElement`. No Rust
/// path spells it.
#[cfg(feature = "rust-import")]
pub(crate) const OPAQUE_PREFIX: &str = "opaque ";

pub(super) fn resolve(
    parsed: item::type_ref::Type,
    types: &BTreeMap<ImmutableString, Target>,
    host: &host::Registry,
    #[cfg(feature = "rust-import")] native: Option<super::native::Site<'_>>,
) -> Result<Type, Error> {
    match parsed {
        item::type_ref::Type::Unit(span) => Ok(Type::Unit(span)),
        item::type_ref::Type::Tuple { members, span } => Ok(Type::Tuple {
            members: members
                .into_vec()
                .into_iter()
                .map(|member| {
                    resolve(
                        member,
                        types,
                        host,
                        #[cfg(feature = "rust-import")]
                        native,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?
                .into_boxed_slice(),
            span,
        }),
        item::type_ref::Type::Path(path) => {
            let path = std_reexported(through_scope(path, types)?, host);
            let written = path
                .segments
                .iter()
                .map(|segment| segment.name.text.as_str())
                .collect::<Vec<_>>()
                .join("::");
            // `PhantomData<T>` holds nothing: the unit type.
            if super::std_phantom(&written) {
                return Ok(Type::Unit(path.span));
            }
            // `Pin<P>` is the pointer it pins, as a body's `Pin` is: crate
            // code's where a runner holds native values, as futures's
            // `BoxStream` is `Pin<Box<dyn Stream ..>>`, and a program's own,
            // as `Pin<Box<dyn Future<Output = T>>>` of an async body's
            // future is. Naming it is no use; an operation rawr can't run
            // through it is refused where it is used (D1142.3). rawr never
            // moves a value a pointer holds, and code without `unsafe`
            // can't observe its address (D1142.6).
            if super::std_pin(&written)
                && let [.., last] = &path.segments[..]
                && let [item::type_ref::Argument::Type(pointer)] = &last.arguments[..]
            {
                return resolve(
                    pointer.clone(),
                    types,
                    host,
                    #[cfg(feature = "rust-import")]
                    native,
                );
            }
            // A bare `str`, as `AsRef<str>` writes it, is the text a `&str`
            // is: Rawr's `String` marked borrowed (`Type::is_str`).
            if written == "str"
                && path.segments[0].arguments.is_empty()
                && !types.contains_key("str")
            {
                return Ok(Type::Path(Path {
                    name: "String".into(),
                    target: Target::Builtin,
                    arguments: Box::new([Argument::Lifetime(path.span)]),
                    span: path.span,
                }));
            }
            // `fmt::Error`, which a `fmt::Result` holds, is `()`: Rawr's
            // formatter never fails.
            if matches!(
                written.as_str(),
                "fmt::Error" | "std::fmt::Error" | "core::fmt::Error"
            ) && path
                .segments
                .iter()
                .all(|segment| segment.arguments.is_empty())
            {
                return Ok(Type::Unit(path.span));
            }
            // A crate's type alias written by its path, as `iced::Result`.
            let host_alias = (!types.contains_key(written.as_str()))
                .then(|| match host.entry(&super::std_reexport(&written, host)) {
                    Some(host::Entry::TypeAlias(alias)) => {
                        Alias::host(alias, host, path.span).map(Target::Alias)
                    }
                    _ => None,
                })
                .flatten();
            #[cfg(feature = "rust-import")]
            let host_alias = host_alias.or_else(|| parameter_projection(&written, types, host));
            if let Some(Target::Alias(alias)) = host_alias.as_ref().or(types.get(written.as_str()))
            {
                let span = path.span;
                let mut arguments = Vec::new();
                for segment in path.segments {
                    for argument in segment.arguments {
                        if let item::type_ref::Argument::Type(ty) = argument {
                            arguments.push(resolve(
                                ty,
                                types,
                                host,
                                #[cfg(feature = "rust-import")]
                                native,
                            )?);
                        }
                    }
                }
                let written_count = arguments.len();
                let Some(arguments) = alias.complete(arguments, span) else {
                    return Err(Error::InvalidTypeArguments {
                        ty: written.into(),
                        expected: alias.params.len(),
                        actual: written_count,
                        reference: span,
                    });
                };
                return alias.expand(&arguments, span).ok_or(Error::UnknownType {
                    name: written.into(),
                    reference: span,
                    path: false,
                    imports: Box::default(),
                });
            }
            resolve_path(
                path,
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )
            .map(Type::Path)
        }
        // `&str` is Rawr's `String`, which every string value is. The path
        // keeps the reference's lifetime, at its `&` when none is written,
        // which marks the text borrowed (`Type::is_str`): a `&str` is
        // `Copy`, where a `String` moves.
        item::type_ref::Type::Reference {
            mutable: false,
            lifetime,
            target,
            span,
        } if matches!(&*target, item::type_ref::Type::Path(path)
            if path.segments.len() == 1
                && path.segments[0].name.text == "str"
                && path.segments[0].arguments.is_empty()) =>
        {
            Ok(Type::Path(Path {
                name: "String".into(),
                target: Target::Builtin,
                arguments: Box::new([Argument::Lifetime(
                    lifetime.map_or(span, |lifetime| lifetime.span),
                )]),
                span,
            }))
        }
        // `&mut str`: a mutable borrow of the unsized `str`, which no
        // `String` path stands for, as a `&str`'s does.
        item::type_ref::Type::Reference {
            mutable: true,
            lifetime,
            target,
            span,
        } if matches!(&*target, item::type_ref::Type::Path(path)
            if path.segments.len() == 1
                && path.segments[0].name.text == "str"
                && path.segments[0].arguments.is_empty()
                && !types.contains_key("str")) =>
        {
            let written = match &*target {
                item::type_ref::Type::Path(path) => path.span,
                _ => span,
            };
            Ok(Type::Reference {
                mutable: true,
                lifetime: lifetime.map(|lifetime| lifetime.span),
                target: Box::new(Type::Path(Path {
                    name: UNSIZED_STR.into(),
                    target: Target::Builtin,
                    arguments: Box::new([]),
                    span: written,
                })),
                span,
            })
        }
        item::type_ref::Type::Reference {
            mutable,
            lifetime,
            target,
            span,
        } => Ok(Type::Reference {
            mutable,
            lifetime: lifetime.map(|lifetime| lifetime.span),
            target: Box::new(resolve(
                *target,
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )?),
            span,
        }),
    }
}

/// Each of `parameters` that `parsed` writes bare at a position of a type
/// alias whose declaration defaults that position, with the default at the
/// arguments written before it (D1121.8): `Theme` of `fn text<'a,
/// Theme>(..) -> Text<'a, Theme>` takes `crate::Theme` from iced_widget's
/// `type Text<'a, Theme = crate::Theme, ..>`. A default that names an
/// argument still open names that parameter.
pub(super) fn alias_position_defaults(
    parsed: &item::type_ref::Type,
    parameters: &[ImmutableString],
    (types, host): (&BTreeMap<ImmutableString, Target>, &host::Registry),
    #[cfg(feature = "rust-import")] native: Option<super::native::Site<'_>>,
    found: &mut Vec<(ImmutableString, Type)>,
) {
    let path = match parsed {
        item::type_ref::Type::Unit(_) => return,
        item::type_ref::Type::Tuple { members, .. } => {
            for member in members.iter() {
                alias_position_defaults(
                    member,
                    parameters,
                    (types, host),
                    #[cfg(feature = "rust-import")]
                    native,
                    found,
                );
            }
            return;
        }
        item::type_ref::Type::Reference { target, .. } => {
            return alias_position_defaults(
                target,
                parameters,
                (types, host),
                #[cfg(feature = "rust-import")]
                native,
                found,
            );
        }
        item::type_ref::Type::Path(path) => path,
    };
    let written_arguments = path
        .segments
        .iter()
        .flat_map(|segment| segment.arguments.iter())
        .filter_map(|argument| match argument {
            item::type_ref::Argument::Type(ty) => Some(ty),
            item::type_ref::Argument::Lifetime(_) => None,
        })
        .collect::<Vec<_>>();
    for argument in &written_arguments {
        alias_position_defaults(
            argument,
            parameters,
            (types, host),
            #[cfg(feature = "rust-import")]
            native,
            found,
        );
    }
    let Ok(scoped) = through_scope(path.clone(), types) else {
        return;
    };
    let scoped = std_reexported(scoped, host);
    let written = scoped
        .segments
        .iter()
        .map(|segment| segment.name.text.as_str())
        .collect::<Vec<_>>()
        .join("::");
    let host_alias = (!types.contains_key(written.as_str()))
        .then(|| match host.entry(&super::std_reexport(&written, host)) {
            Some(host::Entry::TypeAlias(alias)) => Alias::host(alias, host, path.span),
            _ => None,
        })
        .flatten();
    let alias = match (&host_alias, types.get(written.as_str())) {
        (Some(alias), _) | (None, Some(Target::Alias(alias))) => alias,
        _ => return,
    };
    for (index, argument) in written_arguments.iter().enumerate() {
        let item::type_ref::Type::Path(argument) = argument else {
            continue;
        };
        let [segment] = &*argument.segments else {
            continue;
        };
        if argument.global
            || !segment.arguments.is_empty()
            || !parameters.contains(&segment.name.text)
        {
            continue;
        }
        let Some(Some(default)) = alias.defaults.get(index) else {
            continue;
        };
        let Ok(before) = written_arguments[..index]
            .iter()
            .map(|ty| {
                resolve(
                    (*ty).clone(),
                    types,
                    host,
                    #[cfg(feature = "rust-import")]
                    native,
                )
            })
            .collect::<Result<Vec<_>, _>>()
        else {
            continue;
        };
        let mut default = default.clone();
        substitute(&mut default, &alias.params[..index], &before, path.span);
        found.push((segment.name.text.clone(), default));
    }
}

/// `S::Ok` where `S` is a dependency's trait method's type parameter, which
/// names the opaque type native code fills it with (`resolve::
/// opaque_generics`): the opaque type of its associated type (#593).
#[cfg(feature = "rust-import")]
fn parameter_projection(
    written: &str,
    types: &BTreeMap<ImmutableString, Target>,
    host: &host::Registry,
) -> Option<Target> {
    let (base, associated) = written.rsplit_once("::")?;
    let Some(Target::Alias(Alias {
        params,
        target: Some(target),
        ..
    })) = types.get(base)
    else {
        return None;
    };
    let Type::Path(Path {
        name,
        target: Target::Host { .. },
        span,
        ..
    }) = &**target
    else {
        return None;
    };
    if !params.is_empty() {
        return None;
    }
    let path = rawr_import::surface::opaque::parameter_projection(name, associated)?;
    let definition = host.source_type(&path)?;
    Some(Target::Alias(Alias {
        params: Box::default(),
        target: Some(Box::new(Type::Path(Path {
            name: path.as_str().into(),
            target: Target::Host {
                definition: definition.clone(),
                owner: host.type_owner(&path).cloned(),
            },
            arguments: Box::default(),
            span: *span,
        }))),
        defaults: Box::default(),
    }))
}

/// std's iterator struct `definition`, written `parsed`, as rawr's
/// iterator of its `item`: `vec::IntoIter<T>` is an iterator of `T`, and
/// `Peekable<I>` one of `I::Item` that has `peek` (#760).
fn iterator_path(
    definition: &str,
    items: super::std_path::Item,
    parsed: item::type_ref::Path,
    types: &BTreeMap<ImmutableString, Target>,
    host: &host::Registry,
    #[cfg(feature = "rust-import")] native: Option<super::native::Site<'_>>,
) -> Result<Path, Error> {
    let span = parsed.span;
    let mut arguments = Vec::new();
    for argument in parsed
        .segments
        .into_vec()
        .into_iter()
        .flat_map(|segment| segment.arguments.into_vec())
    {
        if let item::type_ref::Argument::Type(ty) = argument {
            arguments.push(resolve(
                ty,
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )?);
        }
    }
    let argument = |index: usize| {
        arguments
            .get(index)
            .cloned()
            .ok_or(Error::InvalidTypeArguments {
                ty: definition.rsplit("::").next().unwrap_or(definition).into(),
                expected: index + 1,
                actual: arguments.len(),
                reference: span,
            })
    };
    let item = match items {
        super::std_path::Item::Argument(index) => argument(index)?,
        super::std_path::Item::Borrowed(index) => Type::Reference {
            mutable: false,
            lifetime: None,
            target: Box::new(argument(index)?),
            span,
        },
        super::std_path::Item::Mutable(index) => Type::Reference {
            mutable: true,
            lifetime: None,
            target: Box::new(argument(index)?),
            span,
        },
        super::std_path::Item::Char => primitive("char", span),
        super::std_path::Item::Inner(index) => inner_item(argument(index)?, span),
        super::std_path::Item::Entry { borrowed } => {
            let member = |index: usize| {
                let ty = argument(index)?;
                Ok::<_, Error>(if borrowed {
                    Type::Reference {
                        mutable: false,
                        lifetime: None,
                        target: Box::new(ty),
                        span,
                    }
                } else {
                    ty
                })
            };
            Type::Tuple {
                members: Box::new([member(0)?, member(1)?]),
                span,
            }
        }
        super::std_path::Item::Enumerated(index) => Type::Tuple {
            members: Box::new([primitive("usize", span), inner_item(argument(index)?, span)]),
            span,
        },
    };
    let name = if definition == super::std_path::PEEKABLE {
        item::type_ref::PEEKABLE_TYPE
    } else {
        item::type_ref::ITER_TYPE
    };
    Ok(Path {
        name: name.into(),
        target: Target::Builtin,
        arguments: Box::new([Argument::Type(item)]),
        span,
    })
}

/// The builtin primitive type `name`, written at `span`.
fn primitive(name: &str, span: Span) -> Type {
    Type::Path(Path {
        name: name.into(),
        target: Target::Builtin,
        arguments: Box::default(),
        span,
    })
}

/// The `Item` of the iterator type `inner`: its item when it is rawr's
/// iterator, else the projection `<inner as Iterator>::Item`.
fn inner_item(inner: Type, span: Span) -> Type {
    match inner.iterator_item() {
        Some((item, _)) => item.clone(),
        None => Type::Path(Path {
            name: "Item".into(),
            target: Target::Projection(Box::new(inner), Some("Iterator".into())),
            arguments: Box::default(),
            span,
        }),
    }
}

fn resolve_path(
    parsed: item::type_ref::Path,
    types: &BTreeMap<ImmutableString, Target>,
    host: &host::Registry,
    #[cfg(feature = "rust-import")] native: Option<super::native::Site<'_>>,
) -> Result<Path, Error> {
    let span = parsed.span;
    // `::image::ImageError` names the crate `image`, never a type or
    // generic parameter of this program.
    if parsed.global
        && let Some(first) = parsed.segments.first()
        && (matches!(
            first.name.text.as_str(),
            "crate" | "self" | "super" | "Self"
        ) || parsed.segments.len() == 1
            || matches!(
                types.get(first.name.text.as_str()),
                Some(Target::Script { .. } | Target::Parameter | Target::Alias(_))
            ))
    {
        let first = &first.name.text;
        return Err(super::not_a_crate(first, span));
    }
    // A crate's re-export of a std type is that type, as serde's
    // `__private::Formatter` is `core::fmt::Formatter` (#593).
    if let Some(std) = std_alias_path(&parsed, types, host) {
        return resolve_path(
            std,
            types,
            host,
            #[cfg(feature = "rust-import")]
            native,
        );
    }
    if let Some(path) = std_fmt_type(&parsed) {
        return Ok(path);
    }
    if let [segment] = &parsed.segments[..]
        && segment.name.text == item::type_ref::IMPL_TYPE
    {
        return resolve_impl(
            parsed,
            types,
            host,
            #[cfg(feature = "rust-import")]
            native,
        );
    }
    // `dyn Trait` parses as the path `dyn::Trait`; the trait is checked
    // against the crate's declarations once every item is resolved.
    if let [first, rest @ ..] = &parsed.segments[..]
        && first.name.text.as_str() == item::type_ref::DYN_SEGMENT
        && !rest.is_empty()
    {
        // `dyn Future<Output = T>` of std's `Future` is the core's future
        // of `T`, as `impl Future<Output = T>` is (D511.3): an async
        // body's future is the one value of the trait rawr runs.
        if std_object_trait(rest, types).is_some_and(|definition| definition == STD_FUTURE)
            && let Some(definition) = host.type_(CORE_FUTURE)
        {
            let output = binding(&rest[rest.len() - 1], "Output");
            let output = match output {
                Some(output) => resolve(
                    output.clone(),
                    types,
                    host,
                    #[cfg(feature = "rust-import")]
                    native,
                )?,
                None => Type::Unit(span),
            };
            return Ok(Path {
                target: Target::Host {
                    definition: definition.clone(),
                    owner: host.type_owner(CORE_FUTURE).cloned(),
                },
                name: CORE_FUTURE.into(),
                arguments: Box::new([Argument::Type(output)]),
                span,
            });
        }
        // Traits are crate-wide by name; a native trait is its full path,
        // as the resolver writes it (`package::write_native_trait_objects`).
        let last = &rest[rest.len() - 1];
        let name = native_trait(rest, host).unwrap_or_else(|| {
            // `dyn std::fmt::Debug`: a std trait the program names by a
            // path, by the name it is known by (`dyn io::Write` is
            // `std::io::Write`'s).
            if rest.len() > 1 {
                let segments = rest
                    .iter()
                    .map(|segment| segment.name.text.as_str())
                    .collect::<Vec<_>>();
                if let Some(definition) = super::std_trait::by_path(&segments) {
                    return super::std_trait::known(definition).into();
                }
            }
            last.name.text.clone()
        });
        // `Output = i64` bindings, kept as the arguments `=Output<i64>`.
        let mut arguments = Vec::new();
        for argument in &last.arguments {
            // `dyn Convert<i64>`: a generic trait's argument, kept in order
            // before the bindings.
            let positional = match argument {
                item::type_ref::Argument::Type(item::type_ref::Type::Path(binding)) => {
                    !matches!(&binding.segments[..], [segment]
                        if segment.name.text.starts_with(item::type_ref::BINDING_PREFIX))
                }
                item::type_ref::Argument::Type(_) => true,
                item::type_ref::Argument::Lifetime(_) => false,
            };
            if positional && let item::type_ref::Argument::Type(ty) = argument {
                arguments.push(Argument::Type(resolve(
                    ty.clone(),
                    types,
                    host,
                    #[cfg(feature = "rust-import")]
                    native,
                )?));
                continue;
            }
            let item::type_ref::Argument::Type(item::type_ref::Type::Path(binding)) = argument
            else {
                continue;
            };
            let [segment] = &binding.segments[..] else {
                continue;
            };
            let (true, [item::type_ref::Argument::Type(ty)]) = (
                segment
                    .name
                    .text
                    .starts_with(item::type_ref::BINDING_PREFIX),
                &segment.arguments[..],
            ) else {
                continue;
            };
            let ty = resolve(
                ty.clone(),
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )?;
            arguments.push(Argument::Type(Type::Path(Path {
                name: segment.name.text.clone(),
                target: Target::Builtin,
                arguments: Box::new([Argument::Type(ty)]),
                span: binding.span,
            })));
        }
        #[cfg(feature = "rust-import")]
        defaulted_trait_arguments(&name, &mut arguments, host, span);
        return Ok(Path {
            name: format!("{DYN_PREFIX}{name}").into(),
            target: Target::Builtin,
            arguments: arguments.into_boxed_slice(),
            span,
        });
    }
    // `<T as Trait>::Name`, parsed as `T::as<Trait>::Name`. The last `as`
    // is the path's own, and what comes before it its base, so `<<T as
    // Tr>::A as Tr2>::B` is `B` of the projection `<T as Tr>::A`.
    if let Some(index) = parsed
        .segments
        .iter()
        .rposition(|segment| segment.name.text == item::type_ref::QUALIFIED_SEGMENT)
    {
        let segments = &parsed.segments;
        // A crate trait is known by its path, which two of a parameter's
        // bounds' traits may end alike (`text::Catalog` and
        // `container::Catalog`); a program's trait by its name.
        let trait_name = match &segments[index].arguments[..] {
            [item::type_ref::Argument::Type(item::type_ref::Type::Path(path)), ..] => {
                let written = path
                    .segments
                    .iter()
                    .map(|segment| segment.name.text.as_str())
                    .collect::<Vec<_>>()
                    .join("::");
                if path.segments.len() > 1 && super::crate_trait_identity(host, &written).is_some()
                {
                    Some(written.into())
                } else {
                    path.segments
                        .last()
                        .map(|segment| segment.name.text.clone())
                }
            }
            _ => None,
        };
        let (Some(trait_name), [last]) = (trait_name, &segments[index + 1..]) else {
            return Err(Error::UnsupportedNominalSyntax {
                construct: "a qualified path other than `<T as Trait>::Name`".into(),
                source: span,
            });
        };
        // `<() as Pick<8>>::T`: a self type that is no path is the `as`
        // segment's second argument, and no segment comes before it.
        let base = match &segments[index].arguments[..] {
            [_, item::type_ref::Argument::Type(base)] if index == 0 => resolve(
                base.clone(),
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )?,
            _ => Type::Path(resolve_path(
                item::type_ref::Path {
                    segments: segments[..index].to_vec().into_boxed_slice(),
                    span: Span::new(span.start(), segments[index].span.start()),
                    global: parsed.global,
                },
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )?),
        };
        return Ok(Path {
            name: last.name.text.clone(),
            target: Target::Projection(Box::new(base), Some(trait_name)),
            arguments: Box::default(),
            span,
        });
    }
    let name: ImmutableString = parsed
        .segments
        .iter()
        .map(|segment| segment.name.text.as_str())
        .collect::<Vec<_>>()
        .join("::")
        .into();
    // A path into std, core or alloc is std's, as rustc resolves it: one std
    // doesn't have, or an unstable item, is refused here (D711). A path
    // through a module a `use` binds by std's name, as iced's `use
    // crate::core;`, is the module's, which the scope holds it by.
    let std = match parsed.segments.first() {
        Some(first)
            if !parsed.global
                && !types.contains_key(first.name.text.as_str())
                && !types.contains_key(name.as_str()) =>
        {
            super::std_path::check(&name, crate::std_table::Namespace::Type, "type", span)?
        }
        _ => None,
    };
    // The path whole, which the std types below are read from: a name a
    // `use` binds is its std path by now (`through_scope`), and a name
    // nothing binds is no std type. A std path Rawr represents reads as
    // the path the helpers know (`std_canonical`).
    let written = std
        .and_then(super::std_path::spelling)
        .and_then(super::std_canonical)
        .map_or_else(|| name.clone(), ImmutableString::from);
    // A std type Rawr represents reads as its own name: `alloc::vec::Vec`
    // is `Vec`, and `std::sync::Weak` is `SyncWeak`.
    let name = match std.and_then(super::std_path::spelling) {
        _ if let Some(weak) = super::lower_nominal::counted::std_weak(&name) => weak.into(),
        Some(spelling) => ImmutableString::from(spelling),
        None => name,
    };

    // `T::Output`, `Self::Output` or `Shape::Output`: an associated type of a
    // generic parameter or a script type. A generic associated type's
    // lifetimes, as `Theme::Class<'a>` of iced's `Container` names, are
    // erased as every lifetime is.
    if let [prefix @ .., last] = &parsed.segments[..]
        && !prefix.is_empty()
        && last
            .arguments
            .iter()
            .all(|argument| matches!(argument, item::type_ref::Argument::Lifetime(_)))
        && declared(types, name.as_str()).is_none()
    {
        let base_name = prefix
            .iter()
            .map(|segment| segment.name.text.as_str())
            .collect::<Vec<_>>()
            .join("::");
        if matches!(
            types.get(base_name.as_str()),
            Some(Target::Parameter | Target::Script { .. })
        ) {
            let base = resolve_path(
                item::type_ref::Path {
                    segments: prefix.to_vec().into_boxed_slice(),
                    span: Span::new(span.start(), prefix[prefix.len() - 1].span.end()),
                    global: parsed.global,
                },
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )?;
            return Ok(Path {
                name: last.name.text.clone(),
                target: Target::Projection(Box::new(Type::Path(base)), None),
                arguments: Box::default(),
                span,
            });
        }
    }

    // `std::num::ParseIntError` and kin.
    if let Some(error) = super::std_parse_error(&written) {
        return Ok(Path {
            name: error.into(),
            target: Target::Builtin,
            arguments: Box::default(),
            span,
        });
    }
    // `std::time::Duration` names iced's where iced's `time` re-exports it,
    // and else Rawr's `Duration`, unless the crate names one.
    let name: ImmutableString = super::std_reexport(&name, host);
    if let Some(time) = super::std_time(&written) {
        return Ok(Path {
            name: time.into(),
            target: Target::Builtin,
            arguments: Box::default(),
            span,
        });
    }
    // `std::cmp::Ordering`.
    if super::std_ordering(&written) {
        return Ok(Path {
            name: "Ordering".into(),
            target: Target::Builtin,
            arguments: Box::default(),
            span,
        });
    }
    // `std::collections::HashMap` and its kin, `std::cmp::Reverse`, the
    // cells, the pointers, the thread types and the ranges: Rawr's builtin
    // of that name.
    let builtin = super::std_collection(&written)
        .or_else(|| super::std_reverse(&written).then_some("Reverse"))
        .or_else(|| super::std_cell(&written).then_some("RefCell"))
        .or_else(|| super::std_vec_deque(&written).then_some("VecDeque"))
        .or_else(|| super::std_plain_cell(&written).then_some("Cell"))
        .or_else(|| super::std_pointer(&written))
        .or_else(|| super::std_thread_type(&written))
        .or_else(|| super::std_range(&written));
    let name = builtin.map_or(name, ImmutableString::from);
    // A std path to `Option`, `Result`, `Box`, `Vec` or `Cow` is that
    // type, by Rawr's name for it.
    let target = if builtin.is_some()
        || std.is_some() && matches!(name.as_str(), "Option" | "Result" | "Box" | "Cow" | "Vec")
    {
        Target::Builtin
    } else if let Some(target) = declared(types, name.as_str()) {
        target.clone()
    } else if host.is_builtin(name.as_str())
        || prelude_arity(&parsed).is_some()
        || super::lower_nominal::counted::std_weak(&written).is_some()
        || name.as_str() == item::type_ref::ITER_TYPE
    {
        Target::Builtin
    } else if let Some(definition) = host.source_type(name.as_str()) {
        Target::Host {
            definition: definition.clone(),
            owner: host.type_owner(name.as_str()).cloned(),
        }
    } else {
        // A std iterator struct: rawr's iterator of its item (#760).
        if let Some((definition, item)) = std.and_then(super::std_path::iterator) {
            return iterator_path(
                definition,
                item,
                parsed,
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            );
        }
        // A std type Rawr doesn't represent yet.
        if std.is_some() {
            return Err(Error::NotYet {
                path: written,
                reference: span,
            });
        }
        #[cfg(feature = "rust-import")]
        let missing =
            native.filter(|site| parsed.segments.len() > 1 && site.missing_binding(host, &name));
        // rustc marks a one-segment path's name, not its arguments.
        let reference = match &parsed.segments[..] {
            [only] => {
                let mut end = only.name.span.start();
                for _ in only.name.text.chars() {
                    end.advance();
                }
                Span::new(only.name.span.start(), end.max(only.name.span.end()))
            }
            _ => span,
        };
        let error = Error::UnknownType {
            name,
            reference,
            path: false,
            imports: Box::default(),
        };
        #[cfg(feature = "rust-import")]
        if let Some(native) = missing {
            native.record(&error);
        }
        return Err(error);
    };

    let mut arguments = Vec::new();

    // A builtin's arity is std's (D711), its defaults included: rawr's
    // `HashMap` takes `K` and `V`, and `S = RandomState` too.
    let arity = match (&target, name.as_str()) {
        (Target::Builtin, item::type_ref::ITER_TYPE | item::type_ref::INTO_ITER_TYPE) => {
            Some((1, 1))
        }
        (Target::Builtin, name)
            if name == item::type_ref::SLICE_TYPE
                || item::type_ref::array_length(name).is_some() =>
        {
            Some((1, 1))
        }
        (Target::Builtin, name) => super::std_path::arity(name),
        _ => None,
    };
    // `Box<str>`, `Rc<str>` and `Arc<str>` point at the unsized `str`,
    // which no `&str` stands for.
    let pointer = target == Target::Builtin && matches!(name.as_str(), "Box" | "Rc" | "Arc");
    let mut position = 0;
    for segment in parsed.segments {
        for argument in segment.arguments {
            match argument {
                item::type_ref::Argument::Type(item::type_ref::Type::Path(path))
                    if pointer
                        && path.segments.len() == 1
                        && path.segments[0].name.text == UNSIZED_STR
                        && path.segments[0].arguments.is_empty()
                        && !types.contains_key(UNSIZED_STR) =>
                {
                    arguments.push(Argument::Type(Type::Path(Path {
                        name: UNSIZED_STR.into(),
                        target: Target::Builtin,
                        arguments: Box::default(),
                        span: path.span,
                    })));
                    position += 1;
                }
                item::type_ref::Argument::Type(ty) => {
                    let resolved = resolve(
                        ty,
                        types,
                        host,
                        #[cfg(feature = "rust-import")]
                        native,
                    );
                    match (resolved, arity) {
                        (Ok(ty), _) => arguments.push(Argument::Type(ty)),
                        // A defaulted parameter's argument Rawr has no
                        // representation for, as a map's hasher: Rawr's own
                        // stands in for it.
                        (Err(Error::NotYet { .. }), Some((required, _)))
                            if position >= required =>
                        {
                            arguments.push(Argument::Type(Type::Unit(span)));
                        }
                        (Err(error), _) => return Err(error),
                    }
                    position += 1;
                }
                item::type_ref::Argument::Lifetime(lifetime) => {
                    arguments.push(Argument::Lifetime(lifetime.span));
                }
            }
        }
    }

    if let Some((required, stable)) = arity {
        let actual = arguments
            .iter()
            .filter(|argument| matches!(argument, Argument::Type(_)))
            .count();
        // Fewer or more arguments than std's declaration takes (E0107).
        if let Some(error) = super::std_path::wrong_arity(&name, actual, span) {
            return Err(error);
        }
        // An argument for an unstable parameter, as `Vec<T, A>`'s `A`.
        if actual > stable
            && let Some(error) = super::std_path::unstable_argument(&name, stable, span)
        {
            return Err(error);
        }
        if actual < required || actual > stable {
            return Err(Error::InvalidTypeArguments {
                ty: name,
                expected: if actual < required { required } else { stable },
                actual,
                reference: span,
            });
        }
        // Rawr's value of the type is the same whatever its defaulted
        // parameters are: it takes the required ones.
        let mut kept = 0;
        arguments.retain(|argument| match argument {
            Argument::Type(_) => {
                kept += 1;
                kept <= required
            }
            Argument::Lifetime(_) => true,
        });
    }

    if target == Target::Parameter && !arguments.is_empty() {
        return Err(Error::InvalidTypeArguments {
            ty: name,
            expected: 0,
            actual: arguments.len(),
            reference: span,
        });
    }

    if let Target::Host { definition, owner } = &target {
        if definition.role() == host::type_def::Role::Trait {
            return Err(Error::UnsupportedNominalSyntax {
                construct: format!("the trait `{name}` as a type (write `impl {name}<..>`)").into(),
                source: span,
            });
        }
        // An alias's defaulted parameters its type names none of, as
        // `canvas::Geometry<Renderer>` writes: the type is the same with
        // them or without, as builtins drop defaulted arguments.
        let written = arguments
            .iter()
            .filter(|argument| matches!(argument, Argument::Type(_)))
            .count();
        if written <= definition.dropped() {
            arguments.retain(|argument| !matches!(argument, Argument::Type(_)));
        }
        defaulted_arguments(definition, owner.as_ref(), &mut arguments, host, span);
        let actual = arguments
            .iter()
            .filter(|argument| matches!(argument, Argument::Type(_)))
            .count();
        if definition.exact_arity() && definition.parameters().len() != actual {
            return Err(Error::InvalidTypeArguments {
                ty: name,
                expected: definition.parameters().len(),
                actual,
                reference: span,
            });
        }
    }

    Ok(Path {
        name,
        target,
        arguments: arguments.into_boxed_slice(),
        span,
    })
}

/// The defaulted arguments a type is written without, as rustc fills them:
/// `palette::Hsl` is `Hsl<Srgb, f32>`. Nothing is filled unless every
/// missing argument has a default Rawr can name.
fn defaulted_arguments(
    definition: &host::type_def::Definition,
    owner: Option<&host::facade::Dependency>,
    arguments: &mut Vec<Argument>,
    host: &host::Registry,
    span: Span,
) {
    let mut filled = arguments
        .iter()
        .filter_map(|argument| match argument {
            Argument::Type(ty) => Some(ty.clone()),
            Argument::Lifetime(_) => None,
        })
        .collect::<Vec<_>>();
    let written = filled.len();
    for index in written..definition.parameters().len() {
        let Some(Some(default)) = definition.defaults().get(index) else {
            return;
        };
        let parameters = &definition.parameters()[..index];
        let Some(ty) = host_type(
            default,
            parameters,
            &filled,
            owner,
            Some(definition),
            host,
            span,
        ) else {
            return;
        };
        filled.push(ty);
    }
    arguments.extend(filled.drain(written..).map(Argument::Type));
}

/// The defaulted arguments a native trait's object is written without, as
/// rustc fills them: `dyn Operation` is `dyn Operation<()>`, as the crate's
/// signatures name it. `arguments` holds the written ones first, then the
/// `=Name<T>` bindings. Nothing is filled unless every missing argument
/// has a default Rawr can name.
#[cfg(feature = "rust-import")]
fn defaulted_trait_arguments(
    trait_name: &str,
    arguments: &mut Vec<Argument>,
    host: &host::Registry,
    span: Span,
) {
    if !is_native_trait(trait_name) {
        return;
    }
    let Some(header) = host::path::Path::parse(trait_name)
        .ok()
        .and_then(|path| host.trait_header(&path))
    else {
        return;
    };
    let bound = |argument: &Argument| {
        matches!(argument, Argument::Type(Type::Path(binding))
            if binding.name.starts_with(item::type_ref::BINDING_PREFIX))
    };
    let mut filled = arguments
        .iter()
        .filter_map(|argument| match argument {
            Argument::Type(ty) if !bound(argument) => Some(ty.clone()),
            Argument::Type(_) | Argument::Lifetime(_) => None,
        })
        .collect::<Vec<_>>();
    let written = filled.len();
    let owner = host.type_owner(trait_name);
    for index in written..header.parameters.len() {
        let Some(Some(default)) = header.defaults.get(index) else {
            return;
        };
        let parameters = &header.parameters[..index];
        let Some(ty) = host_type(default, parameters, &filled, owner, None, host, span) else {
            return;
        };
        filled.push(ty);
    }
    let at = arguments.iter().position(bound).unwrap_or(arguments.len());
    arguments.splice(at..at, filled.drain(written..).map(Argument::Type));
}

/// A host signature type as a header names it, with `parameters` read as
/// `arguments`. `None` when the header cannot name it.
fn host_type(
    ty: &host::type_ref::Type,
    parameters: &[ImmutableString],
    arguments: &[Type],
    owner: Option<&host::facade::Dependency>,
    originating: Option<&host::type_def::Definition>,
    host: &host::Registry,
    span: Span,
) -> Option<Type> {
    use host::type_ref::Shape;
    // Only an imported type reads the definition it is named from.
    #[cfg(not(feature = "rust-import"))]
    let _ = originating;
    let convert = |types: &[host::type_ref::Type], owner: Option<&host::facade::Dependency>| {
        types
            .iter()
            .map(|ty| host_type(ty, parameters, arguments, owner, originating, host, span))
            .map(|ty| ty.map(Argument::Type))
            .collect::<Option<Box<[_]>>>()
    };
    let path = |name: &str, target: Target, arguments: Box<[Argument]>| {
        Type::Path(Path {
            name: name.into(),
            target,
            arguments,
            span,
        })
    };
    Some(match ty.shape() {
        Shape::Unit => Type::Unit(span),
        Shape::Tuple(members) => Type::Tuple {
            members: members
                .iter()
                .map(|member| {
                    host_type(
                        member,
                        parameters,
                        arguments,
                        owner,
                        originating,
                        host,
                        span,
                    )
                })
                .collect::<Option<_>>()?,
            span,
        },
        Shape::Builtin(crate::host::type_ref::Builtin::Duration) => {
            path("Duration", Target::Builtin, Box::default())
        }
        Shape::Builtin(crate::host::type_ref::Builtin::Instant) => {
            path("Instant", Target::Builtin, Box::default())
        }
        Shape::Builtin(builtin) => path(builtin.name()?, Target::Builtin, Box::default()),
        Shape::Option(element) => path(
            "Option",
            Target::Builtin,
            convert(std::slice::from_ref(element.as_ref()), owner)?,
        ),
        Shape::Result(ok, err) => path(
            "Result",
            Target::Builtin,
            convert(&[ok.as_ref().clone(), err.as_ref().clone()], owner)?,
        ),
        // std's types a crate's alias names, as `pub type Names =
        // Vec<String>;`, as Rawr writes each.
        Shape::Array { element, sequence } => {
            let name = match sequence {
                host::type_ref::Sequence::Vec => "Vec".into(),
                host::type_ref::Sequence::Slice => item::type_ref::SLICE_TYPE.into(),
                host::type_ref::Sequence::Array(length) => item::type_ref::array_name(*length),
                #[cfg(feature = "rust-import")]
                host::type_ref::Sequence::Length(_) => return None,
            };
            path(
                &name,
                Target::Builtin,
                convert(std::slice::from_ref(element.as_ref()), owner)?,
            )
        }
        Shape::Boxed(element) => path(
            "Box",
            Target::Builtin,
            convert(std::slice::from_ref(element.as_ref()), owner)?,
        ),
        Shape::Counted(atomic, element) => path(
            if *atomic { "Arc" } else { "Rc" },
            Target::Builtin,
            convert(std::slice::from_ref(element.as_ref()), owner)?,
        ),
        Shape::Keyed(name, types) => path(name, Target::Builtin, convert(types, owner)?),
        Shape::Cell(name, element) => path(
            name,
            Target::Builtin,
            convert(std::slice::from_ref(element.as_ref()), owner)?,
        ),
        // A `dyn Fn(A..) -> B` a crate's alias boxes, as iced_core's
        // `text::StyleFn<'a, Theme>` is `Box<dyn Fn(&Theme) -> Style +
        // 'a>`: the function type the program writes so, its inputs then
        // its output.
        Shape::Callable { input, output } => {
            let inputs = match input.shape() {
                Shape::Unit => Vec::new(),
                Shape::Tuple(members) => members.to_vec(),
                _ => vec![input.as_ref().clone()],
            };
            let mut types = convert(&inputs, owner)?.into_vec();
            types.extend(convert(std::slice::from_ref(output.as_ref()), owner)?);
            path(
                item::type_ref::FN_TYPE,
                Target::Builtin,
                types.into_boxed_slice(),
            )
        }
        Shape::Reference { mutable, target } => Type::Reference {
            mutable: *mutable,
            lifetime: None,
            target: Box::new(host_type(
                target,
                parameters,
                arguments,
                owner,
                originating,
                host,
                span,
            )?),
            span,
        },
        Shape::Parameter(name) => {
            let name = name.to_string();
            let index = parameters.iter().position(|parameter| *parameter == name)?;
            arguments.get(index)?.clone()
        }
        Shape::Registered {
            path: registered,
            arguments: inner,
        } => {
            let name = registered.to_string();
            let definition = host.type_(&name)?.clone();
            let owner = host.type_owner(&name).cloned();
            let inner = convert(inner, owner.as_ref())?;
            path(&name, Target::Host { definition, owner }, inner)
        }
        #[cfg(feature = "rust-import")]
        Shape::Imported {
            identity,
            arguments: inner,
        } => {
            let imported = host.imported_type(identity, owner?, originating)?;
            let definition = imported.definition.clone();
            let owner = imported.owner.cloned();
            let inner = convert(inner, owner.as_ref())?;
            path(
                &definition.path(),
                Target::Host { definition, owner },
                inner,
            )
        }
        // A crate's trait object an alias names, as futures's `BoxStream<'a,
        // T>` is `Pin<Box<dyn Stream<Item = T> + Send + 'a>>`: the object
        // the program writes so, behind its pointer, its bindings kept as
        // a written one's are (D1142). A pin is the pointer it pins, as a
        // program's is, and its pin and auto traits are marks among the
        // bindings, which a crate's type argument of it names (D1142.4).
        #[cfg(feature = "rust-import")]
        Shape::Object(object) => {
            let crate::host::type_ref::Object {
                pointer,
                identity,
                arguments: inner,
                bound,
                auto,
            } = &**object;
            use rawr_import::classify::representability::object::Pointer;
            let name = host.trait_name(identity)?;
            let positional = inner.len().checked_sub(bound.len())?;
            let mut written = Vec::new();
            for (at, argument) in convert(inner, owner)?.into_iter().enumerate() {
                match at.checked_sub(positional).and_then(|at| bound.get(at)) {
                    Some(binding) => written.push(Argument::Type(path(
                        &format!("{}{binding}", item::type_ref::BINDING_PREFIX),
                        Target::Builtin,
                        Box::new([argument]),
                    ))),
                    None => written.push(argument),
                }
            }
            use rawr_import::classify::representability::object::Auto;
            let marks = [
                (auto.contains(&Auto::Send), OBJECT_SEND),
                (auto.contains(&Auto::Sync), OBJECT_SYNC),
                (*pointer == Pointer::Pinned, OBJECT_PINNED),
            ];
            for (_, mark) in marks.into_iter().filter(|(marked, _)| *marked) {
                written.push(Argument::Type(path(
                    &format!("{}{mark}", item::type_ref::BINDING_PREFIX),
                    Target::Builtin,
                    Box::new([Argument::Type(Type::Unit(span))]),
                )));
            }
            let object = path(
                &format!("{DYN_PREFIX}{name}"),
                Target::Builtin,
                written.into_boxed_slice(),
            );
            match pointer {
                Pointer::Boxed | Pointer::Pinned | Pointer::StandIn => {
                    path("Box", Target::Builtin, Box::new([Argument::Type(object)]))
                }
                Pointer::Rc | Pointer::Arc => path(
                    if *pointer == Pointer::Arc {
                        "Arc"
                    } else {
                        "Rc"
                    },
                    Target::Builtin,
                    Box::new([Argument::Type(object)]),
                ),
                Pointer::Lasting | Pointer::Shared | Pointer::Mutable => Type::Reference {
                    mutable: *pointer == Pointer::Mutable,
                    lifetime: None,
                    target: Box::new(object),
                    span,
                },
            }
        }
        // A const argument's value, as `2` of objc2's `pub type
        // AllocFamily = MethodFamily<2>;`, as Rawr writes `MethodFamily<2>`.
        #[cfg(feature = "rust-import")]
        Shape::Constant(value) => path(
            &item::type_ref::const_name(value),
            Target::Builtin,
            Box::default(),
        ),
        _ => return None,
    })
}

/// Whether a binding's `name` is a mark of a crate's object rather than
/// an associated type (`OBJECT_SEND`).
fn is_object_mark(name: &str) -> bool {
    matches!(name, OBJECT_SEND | OBJECT_SYNC | OBJECT_PINNED)
}

/// `path` as std writes it when it names a crate's re-export of a std type,
/// as serde's `__private::Result` in a derive's expansion is std's
/// `Result`: the type is std's, and the path reads as std's does.
fn std_reexported(path: item::type_ref::Path, host: &host::Registry) -> item::type_ref::Path {
    let Some(last) = path.segments.last().filter(|_| path.segments.len() > 1) else {
        return path;
    };
    let written = path
        .segments
        .iter()
        .map(|segment| segment.name.text.as_str())
        .collect::<Vec<_>>()
        .join("::");
    let std = super::std_reexport(&written, host);
    let names_std = std.as_str() != written
        && super::std_path::check(&std, crate::std_table::Namespace::Type, "type", path.span)
            .ok()
            .flatten()
            .is_some();
    if !names_std {
        return path;
    }
    let mut segments = std
        .split("::")
        .map(|segment| item::type_ref::Segment {
            name: item::Name {
                text: segment.into(),
                span: last.name.span,
            },
            arguments: Box::default(),
            span: last.span,
        })
        .collect::<Vec<_>>();
    if let Some(end) = segments.last_mut() {
        end.arguments = last.arguments.clone();
    }
    item::type_ref::Path {
        segments: segments.into_boxed_slice(),
        span: path.span,
        global: false,
    }
}

/// `path` as its scope binds its first segment: a `use` of a std type
/// makes it that type's std path (`HashMap<K, V>` after `use
/// std::collections::HashMap;` is `std::collections::HashMap<K, V>`), and a
/// std type's bare name nothing binds is rustc's error (E0425, E0433).
fn through_scope(
    path: item::type_ref::Path,
    types: &BTreeMap<ImmutableString, Target>,
) -> Result<item::type_ref::Path, Error> {
    let Some(first) = path.segments.first().filter(|_| !path.global) else {
        return Ok(path);
    };
    match types.get(first.name.text.as_str()) {
        // A primitive's name a `use` binds to std's module of that name
        // (`use core::isize;`) is the primitive in a type, as rustc reads
        // it.
        Some(Target::Std(std))
            if path.segments.len() == 1
                && super::std_path::primitive_module(&first.name.text, std) =>
        {
            Ok(path)
        }
        Some(Target::Std(std)) => {
            let mut rest = path.segments.into_vec().into_iter();
            let first = rest.next().expect("a path has a first segment");
            let mut segments = std
                .split("::")
                .map(|name| item::type_ref::Segment {
                    name: item::Name {
                        text: name.into(),
                        span: first.name.span,
                    },
                    arguments: Box::default(),
                    span: first.span,
                })
                .collect::<Vec<_>>();
            if let Some(last) = segments.last_mut() {
                last.arguments = first.arguments;
            }
            segments.extend(rest);
            Ok(item::type_ref::Path {
                segments: segments.into_boxed_slice(),
                span: path.span,
                global: false,
            })
        }
        _ => Ok(path),
    }
}

/// What the scope `types` names `name`: a type of the program or a crate's,
/// a parameter or an alias. Never a std type a `use` binds, which a path
/// through it names in full (`through_scope`).
fn declared<'t>(types: &'t BTreeMap<ImmutableString, Target>, name: &str) -> Option<&'t Target> {
    types
        .get(name)
        .filter(|target| !matches!(target, Target::Std(_)))
}

/// The full path of the native trait `dyn` names by `segments`, written
/// from a crate's root (`polyglot::page::Page`), when it is one: a trait
/// object's trait is then native, not one of the crate's own.
fn native_trait(
    segments: &[item::type_ref::Segment],
    #[cfg_attr(not(feature = "rust-import"), allow(unused_variables))] host: &host::Registry,
) -> Option<ImmutableString> {
    if segments.len() < 2 {
        return None;
    }
    #[cfg(feature = "rust-import")]
    {
        let written = segments
            .iter()
            .map(|segment| segment.name.text.as_str())
            .collect::<Vec<_>>()
            .join("::");
        let path = host::path::Path::parse(&written).ok()?;
        // One trait reached through several crates' paths is one trait
        // (D872), as tracing's `field::Value` is tracing-core's.
        let header = host.trait_header(&path)?;
        Some(
            host.trait_name(&header.identity)
                .unwrap_or_else(|| written.into()),
        )
    }
    #[cfg(not(feature = "rust-import"))]
    None
}

/// Whether the trait of the trait object `dyn {name}` is native: its name
/// is a path (`native_trait`), where a crate trait's is its own name.
pub(crate) fn is_native_trait(name: &str) -> bool {
    name.contains("::")
}

/// The facade trait a bound names (iced's `Widget<Message>`), if any.
pub(super) fn host_trait(
    bound: &item::type_ref::Path,
    types: &BTreeMap<ImmutableString, Target>,
    host: &host::Registry,
) -> Option<host::type_def::Definition> {
    let name = bound
        .segments
        .iter()
        .map(|segment| segment.name.text.as_str())
        .collect::<Vec<_>>()
        .join("::");
    let definition = match types.get(name.as_str()) {
        Some(Target::Host { definition, .. }) => definition,
        Some(_) => return None,
        None => host.source_type(&name)?,
    };
    (definition.role() == host::type_def::Role::Trait).then(|| definition.clone())
}

/// `impl Shape + Debug` of program or std traits, as a function's output
/// writes it: rustc's opaque type (D1109), a type parameter no caller
/// chooses, known by its bounds alone. Its name is the text rustc prints
/// (`impl Shape + Debug`), and `resolve_function` gives it its function.
fn opaque_output(parsed: &item::type_ref::Path) -> Path {
    Path {
        target: Target::Opaque(None),
        name: item::type_ref::opaque_text(parsed).into(),
        arguments: Box::default(),
        span: parsed.span,
    }
}

/// `impl Trait<..> + 'a` of a facade trait is the one type the trait
/// projects to, taking the trait's leading arguments: `impl Widget<Message>`
/// is `Element<Message>`. Arguments after them (iced's defaulted `Theme` and
/// `Renderer`) name the facade's own and are not checked. Other `impl Trait`
/// types are a function parameter's anonymous generic (lifted when parsed),
/// `impl Fn*` or `impl Iterator`.
fn resolve_impl(
    parsed: item::type_ref::Path,
    types: &BTreeMap<ImmutableString, Target>,
    host: &host::Registry,
    #[cfg(feature = "rust-import")] native: Option<super::native::Site<'_>>,
) -> Result<Path, Error> {
    let span = parsed.span;
    // A future is the core's future of its output (D511.3).
    if let Some(output) = future_output(&parsed)
        && let Some(definition) = host.type_(CORE_FUTURE)
    {
        let output = match output {
            Some(output) => resolve(
                output.clone(),
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )?,
            None => Type::Unit(span),
        };
        return Ok(Path {
            target: Target::Host {
                definition: definition.clone(),
                owner: host.type_owner(CORE_FUTURE).cloned(),
            },
            name: CORE_FUTURE.into(),
            arguments: Box::new([Argument::Type(output)]),
            span,
        });
    }
    let found = parsed.segments[0]
        .arguments
        .iter()
        .find_map(|argument| match argument {
            item::type_ref::Argument::Type(item::type_ref::Type::Path(bound)) => {
                host_trait(bound, types, host).map(|definition| (bound, definition))
            }
            _ => None,
        });
    let unsupported = || Error::UnsupportedNominalSyntax {
        construct: "`impl Trait` other than `impl Fn*`, `impl Iterator`, a host trait \
                    (`impl Widget<Message>`) or a dependency's trait as a return type"
            .into(),
        source: span,
    };
    let Some((bound, definition)) = found else {
        // `impl IntoElement` of an imported trait is rustc's opaque type,
        // whose hidden type is the body's: Rawr has none of the trait's
        // impls to erase it to, so the body names it (`lower_nominal::
        // reveal`). The registry holds an imported trait the program names
        // as a module of its crate (`Facade::traits`), and the bound is
        // written from the crate's root once `use`s are followed
        // (`package::qualify_opaque_bounds`). No other module is a bound.
        #[cfg(feature = "rust-import")]
        if let Some((qualified, bound)) =
            parsed.segments[0]
                .arguments
                .iter()
                .find_map(|argument| match argument {
                    item::type_ref::Argument::Type(item::type_ref::Type::Path(bound))
                        if bound.segments.len() > 1 =>
                    {
                        let qualified = bound
                            .segments
                            .iter()
                            .map(|segment| segment.name.text.as_str())
                            .collect::<Vec<_>>()
                            .join("::");
                        matches!(host.entry(&qualified), Some(host::Entry::Module))
                            .then_some((qualified, bound))
                    }
                    _ => None,
                })
        {
            // The trait's written type arguments (`Message` of `impl
            // Widget<Message>`), which with its defaults fix what the
            // crate's impls decide of the hidden type (D604).
            let mut arguments = bound
                .segments
                .last()
                .into_iter()
                .flat_map(|segment| segment.arguments.iter())
                .filter_map(|argument| match argument {
                    item::type_ref::Argument::Type(ty) => Some(ty.clone()),
                    item::type_ref::Argument::Lifetime(_) => None,
                })
                .map(|ty| resolve(ty, types, host, native).map(Argument::Type))
                .collect::<Result<Vec<_>, _>>()
                .unwrap_or_default();
            // Its associated type bindings, which the parser writes beside
            // the bounds as `=Staged=State<u32>`, kept after the arguments
            // as a trait object's are, `=State<u32>`: they fix the hidden
            // type's associated types (#2106).
            let owner = bound
                .segments
                .last()
                .map(|segment| segment.name.text.as_str())
                .unwrap_or_default();
            for argument in parsed.segments[0].arguments.iter() {
                let item::type_ref::Argument::Type(item::type_ref::Type::Path(binding)) = argument
                else {
                    continue;
                };
                let [segment] = &binding.segments[..] else {
                    continue;
                };
                let Some((written, name)) = segment
                    .name
                    .text
                    .strip_prefix(item::type_ref::BINDING_PREFIX)
                    .and_then(|rest| rest.split_once('='))
                else {
                    continue;
                };
                let [item::type_ref::Argument::Type(ty)] = &segment.arguments[..] else {
                    continue;
                };
                if written != owner {
                    continue;
                }
                let Ok(ty) = resolve(ty.clone(), types, host, native) else {
                    continue;
                };
                arguments.push(Argument::Type(Type::Path(Path {
                    name: format!("{}{name}", item::type_ref::BINDING_PREFIX).into(),
                    target: Target::Builtin,
                    arguments: Box::new([Argument::Type(ty)]),
                    span: binding.span,
                })));
            }
            return Ok(Path {
                target: Target::Builtin,
                name: format!("{OPAQUE_PREFIX}{qualified}").into(),
                arguments: arguments.into_boxed_slice(),
                span,
            });
        }
        return Ok(opaque_output(&parsed));
    };
    let [projection] = definition.projections() else {
        return Err(unsupported());
    };
    let name = bound.segments[bound.segments.len() - 1].name.text.clone();
    let written = bound
        .segments
        .iter()
        .flat_map(|segment| segment.arguments.iter())
        .filter_map(|argument| match argument {
            item::type_ref::Argument::Type(ty) => Some(ty),
            item::type_ref::Argument::Lifetime(_) => None,
        })
        .collect::<Vec<_>>();
    let parameters = definition.parameters();
    if written.len() < parameters.len() {
        return Err(Error::InvalidTypeArguments {
            ty: name,
            expected: parameters.len(),
            actual: written.len(),
            reference: bound.span,
        });
    }
    let arguments = projection
        .arguments()
        .iter()
        .map(|argument| {
            let host::type_def::Argument::Source(parameter) = argument else {
                return Err(unsupported());
            };
            let index = parameters
                .iter()
                .position(|name| name == parameter)
                .ok_or_else(unsupported)?;
            resolve(
                written[index].clone(),
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )
            .map(Argument::Type)
        })
        .collect::<Result<Box<[_]>, _>>()?;
    let target = projection.target();
    let definition = host.source_type(&target).ok_or_else(unsupported)?;
    Ok(Path {
        target: Target::Host {
            definition: definition.clone(),
            owner: host.type_owner(&target).cloned(),
        },
        name: target.into(),
        arguments,
        span,
    })
}

/// The core's future, where no host's type runs futures.
const CORE_FUTURE: &str = "rawr::future::Future";

/// The type a trait path's `segment` binds `name` to, as `Output = T`
/// binds `Output`, which the parser keeps as the argument `=Output<T>`.
fn binding<'s>(
    segment: &'s item::type_ref::Segment,
    name: &str,
) -> Option<&'s item::type_ref::Type> {
    segment.arguments.iter().find_map(|argument| {
        let item::type_ref::Argument::Type(item::type_ref::Type::Path(path)) = argument else {
            return None;
        };
        let [bound] = &path.segments[..] else {
            return None;
        };
        if bound.name.text.strip_prefix(item::type_ref::BINDING_PREFIX) != Some(name) {
            return None;
        }
        match &bound.arguments[..] {
            [item::type_ref::Argument::Type(ty)] => Some(ty),
            _ => None,
        }
    })
}

/// std's `Future` trait, by its definition.
const STD_FUTURE: &str = "core::future::future::Future";

/// The std trait a trait object's trait `segments` names, as rustc's scope
/// has it: through a `use` that binds it, a path written in full, or the
/// prelude, unless the scope declares the name itself.
fn std_object_trait(
    segments: &[item::type_ref::Segment],
    types: &BTreeMap<ImmutableString, Target>,
) -> Option<&'static str> {
    let first = segments.first()?;
    if declared(types, first.name.text.as_str()).is_some() {
        return None;
    }
    let scoped = through_scope(
        item::type_ref::Path {
            segments: segments.into(),
            span: first.span,
            global: false,
        },
        types,
    )
    .ok()?;
    let names = scoped
        .segments
        .iter()
        .map(|segment| segment.name.text.as_str())
        .collect::<Vec<_>>();
    match names[..] {
        [name] => super::std_trait::named(name, []),
        _ => super::std_trait::by_path(&names),
    }
}

/// `impl Future<Output = T>` (or `std::future::Future`): `Some(Some(T))`,
/// or `Some(None)` without its `Output`.
fn future_output(parsed: &item::type_ref::Path) -> Option<Option<&item::type_ref::Type>> {
    let arguments = &parsed.segments[0].arguments;
    let bound = arguments.iter().any(|argument| {
        matches!(argument, item::type_ref::Argument::Type(item::type_ref::Type::Path(bound))
            if bound.segments.last().is_some_and(|last| last.name.text == "Future")
                && matches!(
                    bound.segments.iter().map(|segment| segment.name.text.as_str()).collect::<Vec<_>>()[..],
                    ["Future"] | ["std" | "core", "future", "Future"]
                ))
    });
    if !bound {
        return None;
    }
    let binding = format!("{}Future=Output", item::type_ref::BINDING_PREFIX);
    Some(arguments.iter().find_map(|argument| match argument {
        item::type_ref::Argument::Type(item::type_ref::Type::Path(path)) => {
            match &path.segments[..] {
                [segment] if segment.name.text == binding.as_str() => {
                    match &segment.arguments[..] {
                        [item::type_ref::Argument::Type(ty)] => Some(ty),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
        _ => None,
    }))
}

/// `fmt::Formatter` and `fmt::Result` (also under `std::` or
/// `core::`): a hand-written `Debug` or `Display` impl writes its text into
/// the formatter, which is Rawr's `String`, and returns `Result<(), ()>`.
/// `fmt::Arguments` is the text `format_args!` formats.
/// `parsed`, a path through a crate's re-export of a std item, as the std
/// path it names, with its last segment's arguments.
fn std_alias_path(
    parsed: &item::type_ref::Path,
    types: &BTreeMap<ImmutableString, Target>,
    host: &host::Registry,
) -> Option<item::type_ref::Path> {
    let [prefix @ .., last] = &parsed.segments[..] else {
        return None;
    };
    if prefix.is_empty()
        || prefix.iter().any(|segment| !segment.arguments.is_empty())
        || types.contains_key(prefix[0].name.text.as_str())
    {
        return None;
    }
    let written = parsed
        .segments
        .iter()
        .map(|segment| segment.name.text.as_str())
        .collect::<Vec<_>>()
        .join("::");
    let std = host.std_alias(&written)?;
    if *std == *written || !crate::std_table::is_root(std.split("::").next()?) {
        return None;
    }
    let count = std.split("::").count();
    let segments = std
        .split("::")
        .enumerate()
        .map(|(index, text)| item::type_ref::Segment {
            name: crate::item::Name {
                text: text.into(),
                span: if index + 1 == count {
                    last.name.span
                } else {
                    prefix[0].name.span
                },
            },
            arguments: if index + 1 == count {
                last.arguments.clone()
            } else {
                Box::default()
            },
            span: if index + 1 == count {
                last.span
            } else {
                prefix[0].span
            },
        })
        .collect();
    Some(item::type_ref::Path {
        segments,
        span: parsed.span,
        global: false,
    })
}

fn std_fmt_type(parsed: &item::type_ref::Path) -> Option<Path> {
    let [prefix @ .., module, last] = &parsed.segments[..] else {
        return None;
    };
    if module.name.text != "fmt"
        || !module.arguments.is_empty()
        || !matches!(
            prefix,
            [] | [_] if prefix.iter().all(|root| matches!(root.name.text.as_str(), "std" | "core"))
        )
    {
        return None;
    }
    let types = |count: usize| {
        (0..count)
            .map(|_| Argument::Type(Type::Unit(parsed.span)))
            .collect::<Box<[_]>>()
    };
    let (name, arguments) = match last.name.text.as_str() {
        "Formatter"
            if last
                .arguments
                .iter()
                .all(|argument| matches!(argument, item::type_ref::Argument::Lifetime(_))) =>
        {
            ("String", types(0))
        }
        "Result" if last.arguments.is_empty() => ("Result", types(2)),
        // `fmt::Arguments<'_>`, what `format_args!` makes (`Ty::Arguments`).
        "Arguments"
            if last
                .arguments
                .iter()
                .all(|argument| matches!(argument, item::type_ref::Argument::Lifetime(_))) =>
        {
            ("Arguments", types(0))
        }
        _ => return None,
    };
    Some(Path {
        name: name.into(),
        target: Target::Builtin,
        arguments,
        span: parsed.span,
    })
}

/// `Option<T>` and `Result<T, E>`: Rust's prelude enums, builtin generics;
/// and `Vec<T>`, Rust's prelude vector; their type arity.
fn prelude_arity(parsed: &item::type_ref::Path) -> Option<usize> {
    match &parsed.segments[..] {
        [segment] if segment.name.text.as_str() == "Option" => Some(1),
        [segment] if segment.name.text.as_str() == "Vec" => Some(1),
        [segment] if segment.name.text.as_str() == item::type_ref::SLICE_TYPE => Some(1),
        [segment] if segment.name.text.as_str() == "Box" => Some(1),
        [segment] if segment.name.text.as_str() == item::type_ref::NEVER_TYPE => Some(0),
        // `4` of `Buf<4>`: a const generic argument's value.
        [segment] if item::type_ref::const_value(&segment.name.text).is_some() => Some(0),
        // `[T; N]`.
        [segment] if item::type_ref::array_length(&segment.name.text).is_some() => Some(1),
        [segment] if segment.name.text.as_str() == "Result" => Some(2),
        // `impl Iterator<Item = T>`, `impl IntoIterator<Item = T>`.
        [segment]
            if matches!(
                segment.name.text.as_str(),
                item::type_ref::ITER_TYPE | item::type_ref::INTO_ITER_TYPE
            ) =>
        {
            Some(1)
        }
        // `fn(A, ..) -> B`: its inputs, then its output.
        [segment] if item::type_ref::is_fn_type(&segment.name.text) => {
            Some(segment.arguments.len())
        }
        _ => None,
    }
}

impl Type {
    /// Where the type is written.
    pub(crate) const fn span(&self) -> Span {
        match self {
            Self::Unit(span) | Self::Tuple { span, .. } | Self::Reference { span, .. } => *span,
            Self::Path(path) => path.span,
        }
    }

    /// Each part of this type, an impl's method's output, written where
    /// `declared`, the trait's, writes an opaque output, with that opaque
    /// path: what the impl refines the trait's `impl Trait` to, which
    /// rustc accepts (RFC 3245). Positions the two types don't share are
    /// left out.
    pub(crate) fn refinements<'a>(
        &'a self,
        declared: &'a Self,
        found: &mut Vec<(&'a Self, &'a Path)>,
    ) {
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
    pub(crate) fn unrefined(&self, declared: &Self) -> Self {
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
    pub(crate) fn erased(&self) -> String {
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
    pub(crate) fn is_str(&self) -> bool {
        matches!(self, Type::Path(path)
            if matches!(path.target, Target::Builtin)
                && path.name.as_str() == "String"
                && matches!(*path.arguments, [Argument::Lifetime(_)]))
    }

    /// `T` of `Option<T>`.
    pub(crate) fn option_element(&self) -> Option<&Type> {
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
    pub(crate) fn vec_element(&self) -> Option<&Type> {
        self.builtin_element("Vec")
    }

    /// `T` of an argument-position `impl IntoIterator<Item = T>`, which a
    /// trampoline gives as the `Vec<T>` its items are drained into.
    pub(crate) fn iterated_element(&self) -> Option<&Type> {
        self.builtin_element(item::type_ref::INTO_ITER_TYPE)
    }

    /// `T` of a slice `[T]`.
    pub(crate) fn slice_element(&self) -> Option<&Type> {
        self.builtin_element(item::type_ref::SLICE_TYPE)
    }

    /// `T` of `VecDeque<T>`.
    pub(crate) fn deque_element(&self) -> Option<&Type> {
        self.builtin_element("VecDeque")
    }

    /// `T` of `Vec<T>`, `[T]` or `VecDeque<T>`: each an array of `T` at
    /// runtime.
    pub(crate) fn sequence_element(&self) -> Option<&Type> {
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
    pub(crate) fn array_element(&self) -> Option<(&Type, item::type_ref::Length<'_>)> {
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
    pub(crate) fn box_element(&self) -> Option<&Type> {
        self.pointer_element()
            .filter(|(pointer, _)| *pointer == "Box")
            .map(|(_, element)| element)
    }

    /// `T` of `Rc<T>` or `Arc<T>`, a counted pointer at runtime.
    pub(crate) fn counted_element(&self) -> Option<&Type> {
        self.pointer_element()
            .filter(|(pointer, _)| *pointer != "Box")
            .map(|(_, element)| element)
    }

    /// The name and `T` of `std::rc::Weak<T>` (`Weak`) or
    /// `std::sync::Weak<T>` (`SyncWeak`).
    pub(crate) fn weak_element(&self) -> Option<(&str, &Type)> {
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
    pub(crate) fn pointer_element(&self) -> Option<(&str, &Type)> {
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
    pub(crate) fn thread_element(&self) -> Option<(&str, &Type)> {
        let Type::Path(path) = self else {
            return None;
        };
        if !matches!(path.target, Target::Builtin)
            || !matches!(
                path.name.as_str(),
                "JoinHandle" | "LocalKey" | super::MPSC_SENDER | super::MPSC_RECEIVER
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
    pub(crate) fn cell_element(&self) -> Option<(&str, &Type)> {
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
    pub(crate) fn cow_element(&self) -> Option<&Type> {
        self.builtin_element("Cow")
    }

    /// `T` of `std::cmp::Reverse<T>`.
    pub(crate) fn reverse_element(&self) -> Option<&Type> {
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
    pub(crate) fn future_output(&self) -> Option<&Type> {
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
    pub(crate) fn iterator_item(&self) -> Option<(&Type, bool)> {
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
    pub(crate) fn keyed_arguments(&self) -> Option<(&str, Vec<&Type>)> {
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
    pub(crate) fn opaque_trait(&self) -> Option<&str> {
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
    pub(crate) fn has_opaque(&self) -> bool {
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
    pub(crate) fn dyn_trait(&self) -> Option<&str> {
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
    pub(crate) fn dyn_bindings(&self) -> Vec<(ImmutableString, &Type)> {
        self.bindings()
    }

    /// The associated type bindings of an imported trait's `impl
    /// Trait<Name = T>` output (`OPAQUE_PREFIX`): each name and type.
    #[cfg(feature = "rust-import")]
    pub(crate) fn opaque_bindings(&self) -> Vec<(ImmutableString, &Type)> {
        self.bindings()
    }

    /// The type arguments of an imported trait's `impl Trait<..>` output
    /// (`OPAQUE_PREFIX`), its bindings left out.
    #[cfg(feature = "rust-import")]
    pub(crate) fn opaque_arguments(&self) -> Vec<&Type> {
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
    pub(crate) fn dyn_marked(&self, mark: &str) -> bool {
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
    pub(crate) fn dyn_arguments(&self) -> Vec<&Type> {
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
    pub(crate) fn is_shared_call_fn(&self) -> bool {
        matches!(self, Type::Path(path)
        if matches!(path.target, Target::Builtin)
            && matches!(
                path.name.as_str(),
                item::type_ref::FN_TYPE | item::type_ref::FN_POINTER_TYPE
            ))
    }

    /// Whether this is a boxed function type whose call borrows it `&mut`
    /// through the box: `Box<dyn FnMut(..)>` or `Box<dyn FnOnce(..)>`.
    pub(crate) fn is_boxed_mutable_call_fn(&self) -> bool {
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
    pub(crate) fn fn_signature(&self) -> Option<(Vec<&Type>, &Type)> {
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
    pub(crate) fn result_elements(&self) -> Option<(&Type, &Type)> {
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
pub(crate) fn substitute_parameters(ty: &Type, types: &[(ImmutableString, Type)]) -> Type {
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

/// `ty`'s shape, each path named by its last segment and held as a
/// builtin: what a predicate of a type's shape alone reads, as
/// `unsupported_mutable_output` does, of a type written outside any
/// program, as a crate module's binding writes one (D1156.4).
pub(crate) fn shape(ty: &item::type_ref::Type) -> Type {
    match ty {
        item::type_ref::Type::Unit(span) => Type::Unit(*span),
        item::type_ref::Type::Tuple { members, span } => Type::Tuple {
            members: members.iter().map(shape).collect(),
            span: *span,
        },
        item::type_ref::Type::Reference {
            mutable,
            lifetime,
            target,
            span,
        } => Type::Reference {
            mutable: *mutable,
            lifetime: lifetime.as_ref().map(|lifetime| lifetime.span),
            target: Box::new(shape(target)),
            span: *span,
        },
        item::type_ref::Type::Path(path) => {
            let last = path.segments.last();
            Type::Path(Path {
                name: last.map_or_else(ImmutableString::new, |segment| segment.name.text.clone()),
                target: Target::Builtin,
                arguments: last
                    .map(|segment| {
                        segment
                            .arguments
                            .iter()
                            .map(|argument| match argument {
                                item::type_ref::Argument::Type(ty) => Argument::Type(shape(ty)),
                                item::type_ref::Argument::Lifetime(lifetime) => {
                                    Argument::Lifetime(lifetime.span)
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                span: path.span,
            })
        }
    }
}
