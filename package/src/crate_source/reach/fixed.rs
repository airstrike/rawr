//! The instances of generic types the configuration fixes, and the impls
//! that join at them (D1121.8 (a′), D1130.2).
//!
//! A parameter's default, and a parameterless alias of a generic type,
//! name a generic type at arguments no program chooses: iced's
//! `Element<.., Renderer = crate::Renderer>` names
//! `fallback::Renderer<iced_wgpu::Renderer, iced_tiny_skia::Renderer>`
//! through two aliases, and `Rectangle<T = f32>` is `Rectangle<f32>`. A
//! body that runs from source at those arguments calls the members of
//! each impl of the type that applies there natively, so the prepared set
//! holds each such member at the instance: every member of a trait impl,
//! as native code may call any through a bound, and the members of an
//! inherent impl that a call or a path names.

use std::collections::{BTreeMap, BTreeSet};

use super::{Node, Walk};
use crate::crate_source::index::package::Kind;
use crate::crate_source::index::scope::{Canonical, ImplId, ItemId, ModuleId, Resolved};
use rawr_resolve::project::polyglot::{self, Token};

/// What starts the key of a trait object's plan among a module's impls
/// (`dyn#Operation`), which no `impl#N` does.
pub(crate) const DYN: &str = "dyn#";

/// The primitive types an argument may be, which name no item.
const PRIMITIVES: [&str; 17] = [
    "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64",
    "i128", "isize", "f32", "f64",
];

/// The unit type, as a written path of one segment no identifier is.
const UNIT: &str = "()";

/// How many aliases a fixed type is read through before it is left open.
const DEPTH: usize = 8;

/// A type whose every argument is fixed: a primitive, or an item of the
/// graph or of std at fixed arguments.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Fixed {
    Primitive(String),
    Item(Canonical, Vec<Fixed>),
    /// A type of std's crates by its public path, as rustc writes it:
    /// `std::string::String`, which iced_core's `InputMethod<T = String>`
    /// defaults to and a body's touch of it names.
    Std(String, Vec<Fixed>),
    /// `&str`, which a body's touch of a type names, as iced_core's
    /// `Input::input_method` builds an `InputMethod<&str>`: the runner
    /// holds it at `'static`, as every borrow of a string it keeps.
    Str,
    /// The runner's class: a parameter of the body that touches a field,
    /// which a program's value fills where the body runs from source, as
    /// iced_core's `Shell<'a, Message>` at the program's `Message`
    /// (D1159.3).
    Class,
    /// A closure slot (D1131.2): the callable a recorded call passes where
    /// its callee takes an `impl Fn(..)`, whatever callable it is.
    Callable,
}

/// The members of one impl at one fixed instance of its type: the impl
/// by its module and `impl#N`, each of its parameters with the fixed type
/// it takes, and the members the instance reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Instanced {
    pub(crate) package: usize,
    pub(crate) module: Vec<String>,
    pub(crate) impl_: String,
    pub(crate) arguments: Vec<(String, Fixed)>,
    pub(crate) members: BTreeSet<String>,
    /// Each generic member of a trait impl at each set of its own
    /// arguments a recorded call fixes (D1131.2), by its `impl#N::name`:
    /// its explicit parameters first, then each argument-position `impl
    /// Trait`, as rustc orders them.
    pub(crate) generic: BTreeMap<String, BTreeSet<Vec<Fixed>>>,
    /// Each member a recorded call names that the impl's trait provides
    /// and the impl doesn't write, by its `impl#N::name`: the trait's
    /// declaration of it, then each of the trait's type parameters with
    /// its default, empty for none ([`crate::crate_source::bound::PROVIDED`]).
    pub(crate) provided: BTreeMap<String, Vec<(String, String)>>,
}

/// A generic struct or enum at an instance the configuration fixes: the
/// type by its package, module and name, and each of its own parameters
/// with the fixed type it takes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FixedType {
    pub(crate) package: usize,
    pub(crate) module: Vec<String>,
    pub(crate) name: String,
    pub(crate) arguments: Vec<(String, Fixed)>,
}

/// A recorded call of a crate's free generic function at fixed types,
/// closed under resident types, which the floor holds natively as it holds
/// a trait impl member's (D1157.2): iced_widget's `log::trace!` calls
/// log's `__private_api::log` at `[(), GlobalLogger]`. The function by its
/// package, module and name, and each of its own type arguments.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct CalledFunction {
    pub(crate) package: usize,
    pub(crate) module: Vec<String>,
    pub(crate) name: String,
    pub(crate) arguments: Vec<Fixed>,
}

/// One touch of a type's structure (D1157.1) at a fixed instance of the
/// type: the type by its package, module and name, each of its own
/// parameters with the fixed type it takes (none for a type that isn't
/// generic), what the touch does and the field's or variant's name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Touched {
    pub(crate) package: usize,
    pub(crate) module: Vec<String>,
    pub(crate) name: String,
    pub(crate) arguments: Vec<(String, Fixed)>,
    pub(crate) kind: String,
    pub(crate) member: String,
}

/// A recorded call of a trait's member, or of the type's own member, at a
/// concrete type no source the crate index reads declares, as one a
/// `macro_rules!` writes: iced_core's `bitflags!` writes `Modifiers`,
/// whose derived `Default` and plain `impl Modifiers { fn shift }`
/// iced_widget's scrollable calls. The floor binds `<Modifiers as
/// Default>::default` through the trait, and `Modifiers::shift` by the
/// type, from the record alone (D1157.2), in a module that re-exports the
/// type by name, else the one rustc's path puts it in, so a body run from
/// source finds it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Traited {
    pub(crate) package: usize,
    pub(crate) module: Vec<String>,
    pub(crate) name: String,
    /// The trait: a crate's by its item, std's by its path; `None` for a
    /// member of an inherent impl of the type, beside it in its module.
    pub(crate) trait_: Option<Result<Canonical, String>>,
    pub(crate) member: String,
    /// The member's declaration, keyed by nothing, then each of the
    /// trait's type parameters with its default, as
    /// [`crate::crate_source::bound::PROVIDED`]'s set holds them.
    pub(crate) declared: Vec<(String, String)>,
}

/// A recorded call in a trait impl's body of an inherent member of a
/// crate's generic type, each of whose arguments is one of the impl's
/// parameters that its trait's arguments name: what the floor holds at
/// the class (D1157.2), which the program's adapters hold at each instance
/// of the trait the start holds (D1159.1). iced_widget's `Widget for
/// Scrollable` calls `overlay::Element::new` at its `Message, Theme,
/// Renderer`, the trait's three arguments, so a start holding `Widget`'s
/// stand-in at `(Message, Theme, Renderer)` holds `Element::new` there.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct HeldCall {
    /// The trait the caller's impl implements.
    pub(crate) trait_: Canonical,
    /// The callee's impl's type.
    pub(crate) owner: Canonical,
    /// The callee's name.
    pub(crate) member: String,
    /// For each of the callee's type arguments, the index of the trait's
    /// argument it is.
    pub(crate) positions: Vec<usize>,
}

/// A field of a crate's generic type that a method of one of its inherent
/// impls touches, where a trait impl's body calls a member of that impl
/// at arguments its trait's arguments name ([`HeldCall`]): the program's
/// adapters hold the row wherever they hold the call (D1159.3, D1157.2).
/// iced_widget's `Widget for TextInput` calls `Input::new` at its
/// `Renderer`, so a start holding `Widget`'s stand-in at the program's
/// renderer holds `Input`'s `secure` there, which `Input::update` borrows.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct HeldField {
    /// The trait the caller's impl implements.
    pub(crate) trait_: Canonical,
    /// The type whose field it is.
    pub(crate) owner: Canonical,
    /// The field's name.
    pub(crate) field: String,
    /// For each of the type's arguments, the index of the trait's
    /// argument it is.
    pub(crate) positions: Vec<usize>,
}

/// A crate's struct or enum whose borrow a crate's body coerces to a crate
/// trait's object (D874, D1157.2): the runner holds each call it holds at
/// the object at each instance of the type it holds too, as only code
/// compiled for the type makes its vtable (D1159.1). iced_widget's
/// `ComboBox::operate` passes its `text::Input<Renderer>` to
/// `Operation::focusable`'s `&mut dyn Focusable`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Objected {
    /// The type.
    pub(crate) owner: Coerced,
    /// The object's trait.
    pub(crate) trait_: Canonical,
}

/// The type an [`Objected`] coercion is of.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Coerced {
    /// A crate's struct or enum, at whatever arguments the runner holds.
    Declared(Canonical),
    /// `String`, a number, `bool` or `char`, by its name, which every
    /// runner holds, as iced_widget's menu lends an option's `String` to
    /// `Operation::text` as a `&mut dyn Text`.
    Plain(String),
}

/// One recorded call by its caller, as a crate's cell of calls holds it:
/// the caller's crate by its package's index, the caller's and the
/// callee's paths, and the callee's generic arguments as the caller's
/// crate writes them.
pub(crate) type CalledBy = (usize, String, String, Vec<String>);

/// Into `called`, each row of a crate's cell of calls, `text`, whose
/// crate is the package at `package`, by its caller ([`CalledBy`]).
pub(crate) fn called_by(text: &str, package: usize, called: &mut Vec<CalledBy>) {
    for line in calls(text) {
        let mut fields = line.split('\t');
        let (Some(caller), Some(callee), Some(arguments)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let path = |at: &str| at.split_once('@').map_or(at, |(path, _)| path).to_owned();
        called.push((package, path(caller), path(callee), top_level(arguments)));
    }
}

/// The calls rustc's type check recorded in the generic bodies of the
/// linked crates (D1131.1), by their callee's path: each call's crate,
/// by its package's index, and the generic arguments it gives the callee,
/// as the caller crate's visible paths write them.
pub(crate) type Typed = BTreeMap<String, Vec<(usize, Vec<String>)>>;

/// Into `typed`, each row of a crate's cell of calls, `text`, whose
/// crate is the package at `package`: its caller, callee, arguments,
/// receiver and opaques, apart by tabs, the callee's place after an `@`.
pub(crate) fn typed_calls(text: &str, package: usize, typed: &mut Typed) {
    for line in calls(text) {
        let mut fields = line.split('\t');
        let (Some(_), Some(callee), Some(arguments)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let callee = callee.split_once('@').map_or(callee, |(path, _)| path);
        typed
            .entry(callee.to_owned())
            .or_default()
            .push((package, top_level(arguments)));
    }
}

/// By the opaque type's path (`iced_core::layout::{impl#0}::iter::{opaque#0}`),
/// the members the recorded calls of a crate's cell of calls, `text`, make
/// on a value of an opaque type with no other argument of their own
/// (D1131.3): `next` of `Iterator::next` on `&mut impl Iterator<..>`.
pub(crate) type Opaques = BTreeMap<String, BTreeSet<String>>;

/// Into `opaques`, each row of `text` whose receiver is the opaque type
/// its last field names and whose callee takes no generic argument but
/// its `Self`.
pub(crate) fn opaque_receivers(text: &str, opaques: &mut Opaques) {
    for line in calls(text) {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [_, callee, arguments, receiver, opaque, ..] = fields[..] else {
            continue;
        };
        let receiver = receiver
            .trim_start_matches('&')
            .trim_start_matches("mut ")
            .trim_start();
        let opaque = opaque.split_once('@').map_or(opaque, |(path, _)| path);
        let callee = callee.split_once('@').map_or(callee, |(path, _)| path);
        if !receiver.starts_with("impl ")
            || top_level(arguments).len() != 1
            || !opaque.ends_with("}")
            || !opaque.contains("::{opaque#")
        {
            continue;
        }
        let Some((_, member)) = callee.rsplit_once("::") else {
            continue;
        };
        opaques
            .entry(opaque.to_owned())
            .or_default()
            .insert(member.to_owned());
    }
}

/// The rows of a crate's cell of calls, `text`, that record a call, never
/// a touch of a type's structure ([`touches`]).
fn calls(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter(|line| {
        !line
            .strip_prefix(rawr_import_model::record::TOUCH)
            .is_some_and(|rest| rest.starts_with('\t'))
    })
}

/// One touch of a type's structure a crate's generic body makes (D1157.1):
/// what it does (`field`, `construct`, `variant`, `match` or
/// `discriminant`), the type's definition by its path from its crate's
/// root, as it is declared, its generic arguments as the body writes them,
/// and the field's or variant's name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Touch {
    /// The generic body that touches it, as rustc's path writes it.
    pub(crate) caller: String,
    /// Where that body starts, as rustc's record writes it: its file from
    /// its package's directory, its line and its column
    /// (`src/text/input.rs:140:9`), empty where the record writes none.
    pub(crate) at: String,
    pub(crate) kind: String,
    pub(crate) ty: String,
    pub(crate) arguments: Vec<String>,
    pub(crate) member: String,
}

/// Each touch row of a crate's cell of calls, `text`: `+`, the caller,
/// the kind, the type's definition and place, its arguments and the
/// member, apart by tabs. A call of a concrete tuple struct's
/// constructor is a touch of its literal.
pub(crate) fn touches(text: &str) -> BTreeSet<Touch> {
    let mut touched = BTreeSet::new();
    for line in text.lines() {
        let fields = line.split('\t').collect::<Vec<_>>();
        // A concrete tuple struct's literal is only a call of its
        // constructor in rustc's record, as iced_core's
        // `Tag(TypeId::of::<T>())`: a touch of the struct's literal. A
        // generic one's has a touch of its own.
        if let [caller, callee, "", ..] = fields[..]
            && let Some((ty, _)) = callee
                .split_once('@')
                .map_or(callee, |(path, _)| path)
                .split_once("::{constructor#")
        {
            touched.insert(Touch {
                caller: caller
                    .split_once('@')
                    .map_or(caller, |(path, _)| path)
                    .to_owned(),
                at: place(caller),
                kind: "construct".to_owned(),
                ty: ty.to_owned(),
                arguments: Vec::new(),
                member: String::new(),
            });
            continue;
        }
        let [marker, caller, kind, ty, arguments, member] = fields[..] else {
            continue;
        };
        if marker != rawr_import_model::record::TOUCH {
            continue;
        }
        touched.insert(Touch {
            caller: caller
                .split_once('@')
                .map_or(caller, |(path, _)| path)
                .to_owned(),
            at: place(caller),
            kind: kind.to_owned(),
            ty: ty.split_once('@').map_or(ty, |(path, _)| path).to_owned(),
            arguments: top_level(arguments),
            member: member.to_owned(),
        });
    }
    touched
}

/// Whether the function named `name` that `text` starts with, its
/// header first, declares `parameter` among its own generics with no
/// bound in its list or its `where` clause ([`Walk::own_unbounded`]).
pub(super) fn own_generic_unbounded(text: &str, name: &str, parameter: &str) -> bool {
    let tokens = polyglot::placed(text);
    let Some(at) = tokens.windows(2).position(|window| {
        matches!(
            window,
            [(Token::Ident("fn", _), _), (Token::Ident(named, _), _)] if *named == name
        )
    }) else {
        return false;
    };
    let header = &tokens[at + 2..];
    if !matches!(header.first(), Some((Token::Punct(b'<'), _))) {
        return false;
    }
    let mut depth = 0_usize;
    let mut declared = None;
    let mut entry_start = true;
    let mut end = header.len();
    for (index, (token, _)) in header.iter().enumerate() {
        match token {
            Token::Punct(b'<') => {
                depth += 1;
                entry_start = depth == 1;
                continue;
            }
            Token::Punct(b'>') if index == 0 || header[index - 1].0 != Token::Punct(b'-') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end = index + 1;
                    break;
                }
            }
            Token::Punct(b',') if depth == 1 => {
                entry_start = true;
                continue;
            }
            Token::Ident(named, _) if entry_start && depth == 1 && *named == parameter => {
                let bounded = matches!(
                    header.get(index + 1..index + 3),
                    Some([(Token::Punct(b':'), _), (next, _)]) if *next != Token::Punct(b':')
                );
                declared = Some(bounded);
            }
            _ => {}
        }
        entry_start = false;
    }
    if declared != Some(false) {
        return false;
    }
    // The rest of the header, to its body or its end: a `where` clause
    // that names the parameter bounds it.
    let rest = header[end..]
        .iter()
        .take_while(|(token, _)| !matches!(token, Token::Punct(b'{' | b';')))
        .map(|(token, _)| token)
        .collect::<Vec<_>>();
    match rest
        .iter()
        .position(|token| matches!(token, Token::Ident("where", _)))
    {
        Some(at) => !rest[at..]
            .iter()
            .any(|token| matches!(token, Token::Ident(named, _) if *named == parameter)),
        None => true,
    }
}

/// The place a recorded path writes after its `@`
/// (`src/text/input.rs:140:9`), or nothing where it writes none.
fn place(recorded: &str) -> String {
    recorded
        .split_once('@')
        .map_or_else(String::new, |(_, at)| at.to_owned())
}

/// The entries of `list`, apart at its top-level commas, each trimmed: a
/// comma inside `<..>`, `(..)` or `[..]` is an entry's own.
pub(crate) fn top_level(list: &str) -> Vec<String> {
    let mut entries = Vec::new();
    let mut depth = 0_usize;
    let mut start = 0;
    let bytes = list.as_bytes();
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' if at > 0 && bytes[at - 1] == b'-' => {}
            b'>' | b')' | b']' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                entries.push(list[start..at].trim().to_owned());
                start = at + 1;
            }
            _ => {}
        }
    }
    let last = list[start..].trim();
    if !last.is_empty() {
        entries.push(last.to_owned());
    }
    entries
}

/// The type and const parameters the function `name` that `header` starts
/// declares in its generic list, in order.
fn own_generics<'t>(header: &'t str, name: &str) -> Vec<&'t str> {
    let tokens = polyglot::placed(header);
    let Some(at) = tokens
        .iter()
        .position(|(token, _)| matches!(token, Token::Ident(found, _) if *found == name))
    else {
        return Vec::new();
    };
    if tokens.get(at + 1).map(|(token, _)| *token) != Some(Token::Punct(b'<')) {
        return Vec::new();
    }
    let Some((ranges, _)) = arguments(&tokens, at + 1) else {
        return Vec::new();
    };
    ranges
        .into_iter()
        .filter_map(|range| match tokens.get(range.start)? {
            (_, at) if lifetime_at(header, *at) => None,
            (Token::Ident(name, _), _) => Some(*name),
            _ => None,
        })
        .collect()
}

/// Whether `argument`, a type a recorded row writes, is a callable: a
/// closure, a parameter of the caller's bounded as one, or a borrow of a
/// callable's object.
fn callable(argument: &str) -> bool {
    let argument = argument.trim_start_matches('&');
    argument.starts_with("{closure")
        || ["impl ", "dyn "].iter().any(|kind| {
            argument.strip_prefix(kind).is_some_and(|bound| {
                let path = bound.split_once('(').map_or(bound, |(path, _)| path);
                matches!(path.rsplit("::").next(), Some("Fn" | "FnMut" | "FnOnce"))
            })
        })
}

/// Whether `argument`, a type a recorded row writes, is a parameter
/// alone, as a body's own `Message` is.
fn parameter(argument: &str) -> bool {
    let tokens = polyglot::placed(argument);
    matches!(
        written(argument, &tokens),
        Written::Path(segments, arguments)
            if arguments.is_empty()
                && matches!(&segments[..], [only] if only != UNIT && !PRIMITIVES.contains(&only.as_str()))
    )
}

/// The parameter, the trait's path and the name of `argument`, a type a
/// recorded row writes, when it is an associated type of a parameter
/// alone, `<R as crate::text::Renderer>::Editor`, of a trait written with
/// no arguments.
fn projection(argument: &str) -> Option<(&str, &str, &str)> {
    let (qualified, name) = argument.strip_prefix('<')?.rsplit_once(">::")?;
    let (base, trait_path) = qualified.split_once(" as ")?;
    let plain = |text: &str| {
        !text.is_empty()
            && text
                .split("::")
                .all(|segment| segment.chars().all(|c| c.is_alphanumeric() || c == '_'))
    };
    (parameter(base) && plain(trait_path) && plain(name) && !name.contains("::"))
        .then_some((base, trait_path, name))
}

/// A type as written: a path with its arguments, or anything else.
#[derive(Debug)]
enum Written {
    Path(Vec<String>, Vec<Written>),
    Other,
}

impl Written {
    /// Whether it names a parameter at any depth, as a recorded row writes
    /// one: a path of one segment that is no primitive.
    fn names_parameter(&self) -> bool {
        match self {
            Self::Path(segments, arguments) => {
                matches!(&segments[..], [only] if only != UNIT && !PRIMITIVES.contains(&only.as_str()))
                    || arguments.iter().any(Self::names_parameter)
            }
            Self::Other => false,
        }
    }
}

/// A type resolved: a primitive, or an item at its arguments, fixed or
/// not, or a type of std's crates by its public path at its arguments.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Type {
    Primitive(String),
    Item(ItemId, Vec<Type>),
    Std(String, Vec<Type>),
}

impl Walk<'_> {
    /// Each generic type at each instance a reached item's parameter
    /// default or a reached parameterless alias fixes, as `Rectangle` named
    /// alone is `Rectangle<f32>`.
    fn fixed_instances(&self) -> BTreeSet<(ItemId, Vec<Type>)> {
        let mut instances = BTreeSet::new();
        for node in &self.reached {
            let Node::Item(item) = *node else {
                continue;
            };
            for fixed in self.fixed_by(item) {
                collect(&fixed, &mut instances);
            }
        }
        instances
    }

    /// Each generic struct or enum of a package the walk reads at each
    /// instance the configuration fixes ([`Walk::fixed_instances`]), by
    /// its package, module and name and each of its parameters with the
    /// type it takes there: where its derives bind (D1158.2).
    pub(super) fn fixed_types(&self) -> Vec<FixedType> {
        self.fixed_instances()
            .into_iter()
            .filter(|(item, _)| self.reads(item.module.package))
            .filter_map(|(item, arguments)| {
                let package = self.crates.package(item.module.package);
                let declared = &package.modules[item.module.module].items[item.item];
                if !matches!(declared.kind, Kind::Struct | Kind::Enum)
                    || declared.parameters.len() != arguments.len()
                {
                    return None;
                }
                let canonical = self.crates.canonical(item);
                Some(FixedType {
                    package: item.module.package,
                    module: canonical.module,
                    name: canonical.name,
                    arguments: declared
                        .parameters
                        .iter()
                        .cloned()
                        .zip(arguments.iter().map(|ty| self.canonical_type(ty)))
                        .collect(),
                })
            })
            .collect()
    }

    /// Each impl of a package the walk reads at each instance a reached
    /// item's parameter default or a reached parameterless alias fixes.
    pub(super) fn instanced(&self) -> Vec<Instanced> {
        let instances = self.fixed_instances();
        // The impls of each type by the type, of the packages read.
        let mut impls = BTreeMap::<ItemId, Vec<ImplId>>::new();
        for &index in &self.touched {
            if !self.reads(index) {
                continue;
            }
            for header in self.crates.headers(index).iter() {
                if let Some(self_type) = header.self_type
                    && !header.blanket
                {
                    impls.entry(self_type).or_default().push(header.id);
                }
            }
        }
        let mut found = self.dyn_plans();
        for (item, arguments) in instances {
            for &impl_ in impls.get(&item).into_iter().flatten() {
                if let Some(instanced) = self.joined(impl_, item, &arguments) {
                    found.push(instanced);
                }
            }
        }
        found.extend(self.called_inherent());
        found.extend(self.called_trait_members());
        found
    }

    /// Each member of a concrete trait impl that a recorded call of its
    /// trait's member names at the impl's own types (D1157.2, D1158.2), of
    /// a package the walk reads: the call's first argument is the impl's
    /// self type, and the next its trait's arguments, each read from the
    /// caller's crate root. Such a member is a native instance closed
    /// under resident types, as log's `lvl <= STATIC_MAX_LEVEL` in
    /// iced_widget's `scrollable` calls `<Level as
    /// PartialOrd<LevelFilter>>::le`, whose impl writes only `partial_cmp`.
    /// A call whose `Self` is an associated type of its caller's parameter
    /// names the member at each concrete type an impl gives that type
    /// ([`Self::projected_values`]).
    /// A member the impl doesn't write is held only where its binding can
    /// call it through one the impl does
    /// ([`crate::crate_source::bound::PROVIDED`]).
    fn called_trait_members(&self) -> Vec<Instanced> {
        let mut found = Vec::new();
        let Some(typed) = self.typed.as_ref() else {
            return found;
        };
        // Each associated type a `Self` writes, by its caller's package,
        // with the concrete types it is ([`Self::projected_values`]).
        let mut projected = BTreeMap::<(usize, &str), Vec<Type>>::new();
        // The concrete types each trait's members are called at through an
        // associated type, by the trait's path.
        let mut through = BTreeMap::<&str, BTreeSet<Type>>::new();
        for (callee, calls) in typed {
            if callee.contains('{') {
                continue;
            }
            let Some((trait_path, _)) = callee.rsplit_once("::") else {
                continue;
            };
            for (caller, arguments) in calls {
                let Some(first) = arguments
                    .iter()
                    .find(|argument| !argument.starts_with('\''))
                    .filter(|first| projection(first).is_some())
                else {
                    continue;
                };
                let values = projected
                    .entry((*caller, first.as_str()))
                    .or_insert_with(|| self.projected_values(*caller, first));
                through
                    .entry(trait_path)
                    .or_default()
                    .extend(values.iter().cloned());
            }
        }
        for (callee, calls) in typed {
            // A trait's member is a path through the trait, never through
            // an impl (`{impl#N}`) or a function's own items.
            if callee.contains('{') {
                continue;
            }
            let Some((trait_path, member)) = callee.rsplit_once("::") else {
                continue;
            };
            let Some(trait_name) = trait_path.rsplit("::").next() else {
                continue;
            };
            let std_trait = ["core", "alloc", "std"]
                .iter()
                .any(|krate| trait_path.starts_with(&format!("{krate}::")));
            for (caller, arguments) in calls {
                let root = self.crates.root_of(*caller);
                let mut arguments = arguments
                    .iter()
                    .filter(|argument| !argument.starts_with('\''));
                let Some(first) = arguments.next() else {
                    continue;
                };
                // A provided member, as `Iterator::map` of a closure or
                // `Iterator::take`, may run from its trait's body, which
                // calls the members the impl writes.
                if let Some(self_type @ Type::Item(..)) = self.recorded(root, first) {
                    found.extend(self.provided_through(&self_type, trait_path, member));
                }
                let Some(rest) = arguments
                    .map(|argument| self.recorded(root, argument))
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                // A `Self` that is an associated type of the caller's
                // parameter, as iced_core's `Input<R>::update` calls
                // `Editor::cursor` at `<R as text::Renderer>::Editor`, is
                // each concrete type an impl of that trait gives it, which
                // the configuration fixes, as iced_wgpu's renderer gives
                // iced_graphics' `text::Editor` (D1158.2). Such a type may
                // be declared in a crate the walk doesn't read: the record
                // names its member all the same.
                let (selves, projected_self) = match self.recorded(root, first) {
                    Some(self_type) => (vec![self_type], false),
                    // A `Self` that is a parameter of the caller's own, as
                    // the `fn apply(editor: &mut impl Editor, ..)` nested in
                    // `Input<R>::update` calls `Editor::perform` at the
                    // `R::Editor` it is given: each type the trait's members
                    // are called at through an associated type.
                    None if parameter(first) || first.starts_with("impl ") => (
                        through
                            .get(trait_path)
                            .into_iter()
                            .flatten()
                            .cloned()
                            .collect(),
                        true,
                    ),
                    None => (
                        projected
                            .entry((*caller, first.as_str()))
                            .or_insert_with(|| self.projected_values(*caller, first))
                            .clone(),
                        true,
                    ),
                };
                for self_type in selves {
                    let headers = match &self_type {
                        Type::Item(item, own)
                            if own.is_empty()
                                && (projected_self || self.reads(item.module.package)) =>
                        {
                            self.crates
                                .headers(item.module.package)
                                .iter()
                                .filter(|header| header.self_type == Some(*item) && !header.blanket)
                                .map(|header| (header.id, header.trait_item))
                                .collect::<Vec<_>>()
                        }
                        Type::Primitive(name) if !projected_self => {
                            self.primitive_impls(*caller, trait_path, std_trait, name, &rest)
                        }
                        _ => continue,
                    };
                    for (impl_, trait_item) in headers {
                        let traited = match trait_item {
                            Some(trait_item) => {
                                self.def_path(trait_item).as_deref() == Some(trait_path)
                            }
                            None => std_trait,
                        };
                        let called = Called {
                            trait_item,
                            trait_path,
                            trait_name,
                            member,
                        };
                        // At a type only an associated type names, a member
                        // the impl writes: the adapter can't run a provided
                        // body such as `Editor::text`'s, which calls
                        // `lines`, from source there.
                        let written = || {
                            let package = self.crates.package(impl_.module.package);
                            package.modules[impl_.module.module].impls[impl_.impl_]
                                .members
                                .iter()
                                .any(|declared| {
                                    declared.kind == Kind::Fn && declared.name == member
                                })
                        };
                        let lendable = !projected_self
                            || (written() && self.declaration(&called, false).is_some());
                        if traited
                            && lendable
                            && let Some(instanced) =
                                self.trait_member(impl_, &called, &self_type, &rest)
                        {
                            found.push(instanced);
                        }
                    }
                }
            }
        }
        found
    }

    /// Each member a concrete impl of the trait at `trait_path` for
    /// `self_type` writes, where the impl leaves `member` to the trait: the
    /// trait's body of it runs from source or as rawr's own std, and calls
    /// the members the impl writes, as `Iterator::map` of a closure steps
    /// the iterator's `next` (D1157.2, D1158.2). The type may be of a
    /// crate the walk doesn't read: the record names it all the same.
    fn provided_through(&self, self_type: &Type, trait_path: &str, member: &str) -> Vec<Instanced> {
        let mut found = Vec::new();
        let Type::Item(item, own) = self_type else {
            return found;
        };
        let Some(trait_name) = trait_path.rsplit("::").next() else {
            return found;
        };
        if !own.is_empty() {
            return found;
        }
        let std_trait = ["core", "alloc", "std"]
            .iter()
            .any(|krate| trait_path.starts_with(&format!("{krate}::")));
        for header in self.crates.headers(item.module.package).iter() {
            if header.self_type != Some(*item) || header.blanket {
                continue;
            }
            let traited = match header.trait_item {
                Some(trait_item) => self.def_path(trait_item).as_deref() == Some(trait_path),
                None => std_trait,
            };
            if !traited {
                continue;
            }
            let package = self.crates.package(header.id.module.package);
            let block = &package.modules[header.id.module.module].impls[header.id.impl_];
            let written = |name: &str| {
                block
                    .members
                    .iter()
                    .any(|declared| declared.kind == Kind::Fn && declared.name == name)
            };
            if written(member) {
                continue;
            }
            for declared in &block.members {
                if declared.kind != Kind::Fn || declared.generic {
                    continue;
                }
                let called = Called {
                    trait_item: header.trait_item,
                    trait_path,
                    trait_name,
                    member: &declared.name,
                };
                if let Some(instanced) = self.trait_member(header.id, &called, self_type, &[]) {
                    found.push(instanced);
                }
            }
        }
        found
    }

    /// Each impl, with its trait, of the trait at `trait_path`, read as the
    /// caller's package `caller` writes it, for the primitive `name`. No
    /// crate declares a primitive, so a crate trait's impl is in the
    /// trait's own crate, as unicode_segmentation's `impl
    /// UnicodeSegmentation for str`, and a std trait's is in the crate of
    /// an item among the trait's arguments `rest` (the orphan rule), as
    /// iced_core's `impl From<Pixels> for f32`.
    fn primitive_impls(
        &self,
        caller: usize,
        trait_path: &str,
        std_trait: bool,
        name: &str,
        rest: &[Type],
    ) -> Vec<(ImplId, Option<ItemId>)> {
        let (packages, trait_item) = if std_trait {
            let packages = rest
                .iter()
                .filter_map(|argument| match argument {
                    Type::Item(item, _) if self.reads(item.module.package) => {
                        Some(item.module.package)
                    }
                    _ => None,
                })
                .collect::<BTreeSet<_>>();
            (packages, None)
        } else {
            let within = self.within.clone().unwrap_or_default();
            let Some(trait_item) = self.recorded_trait(&within, caller, trait_path) else {
                return Vec::new();
            };
            (
                BTreeSet::from([trait_item.module.package]),
                Some(trait_item),
            )
        };
        let mut found = Vec::new();
        for package in packages {
            for header in self.crates.headers(package).iter() {
                if header.trait_item != trait_item || header.self_type.is_some() || header.blanket {
                    continue;
                }
                let module = &self.crates.package(package).modules[header.id.module.module];
                let block = &module.impls[header.id.impl_];
                let Some(text) = self.crates.text(package, &module.file) else {
                    continue;
                };
                let Some(written) = text.get(block.header.clone()) else {
                    continue;
                };
                let tokens = polyglot::placed(written);
                if matches!(
                    impl_self(written, &tokens),
                    Some((_, Written::Path(segments, arguments)))
                        if arguments.is_empty() && segments == [name]
                ) {
                    found.push((header.id, header.trait_item));
                }
            }
        }
        found
    }

    /// The package at `package` and each package that depends on it, at
    /// any depth: the ones whose impls may implement its traits.
    fn dependents(&self, package: usize) -> BTreeSet<usize> {
        let graph = self.crates.graph();
        let indices = graph
            .package_ids()
            .filter_map(|id| graph.index_of(id))
            .collect::<Vec<_>>();
        let mut found = BTreeSet::from([package]);
        let mut grown = true;
        while grown {
            grown = false;
            for &index in &indices {
                if !found.contains(&index)
                    && graph
                        .dependencies_of(index)
                        .any(|(_, dependency)| found.contains(&dependency))
                {
                    found.insert(index);
                    grown = true;
                }
            }
        }
        found
    }

    /// Each concrete type an impl gives the associated type `argument`
    /// writes of a caller's parameter, `<R as
    /// crate::text::Renderer>::Editor`, its trait read as the caller's
    /// package `caller` writes it: of each impl of the trait, in its crate
    /// or one that depends on it, whose value of it names no parameter, as
    /// iced_wgpu's `type Editor = Editor` names iced_graphics'
    /// `text::Editor`. An impl whose value is another associated type, as
    /// iced's fallback renderer's `type Editor = A::Editor`, gives one of
    /// these.
    fn projected_values(&self, caller: usize, argument: &str) -> Vec<Type> {
        let mut found = Vec::new();
        let Some((_, trait_path, name)) = projection(argument) else {
            return found;
        };
        let within = self.within.clone().unwrap_or_default();
        let Some(trait_item) = self.recorded_trait(&within, caller, trait_path) else {
            return found;
        };
        for index in self.dependents(trait_item.module.package) {
            for header in self.crates.headers(index).iter() {
                if header.trait_item != Some(trait_item) {
                    continue;
                }
                let module = &self.crates.package(index).modules[header.id.module.module];
                let block = &module.impls[header.id.impl_];
                let Some(member) = block
                    .members
                    .iter()
                    .find(|member| member.kind == Kind::Type && member.name == name)
                else {
                    continue;
                };
                let Some(declared) = self
                    .crates
                    .text(index, &module.file)
                    .and_then(|text| text.get(member.bytes.clone()).map(str::to_owned))
                else {
                    continue;
                };
                let Some((_, value)) = declared.split_once('=') else {
                    continue;
                };
                let value = value.trim().trim_end_matches(';').trim();
                let tokens = polyglot::placed(value);
                if let Some(ty) = self.resolved(header.id.module, &written(value, &tokens), DEPTH)
                    && !found.contains(&ty)
                {
                    found.push(ty);
                }
            }
        }
        found
    }

    /// The member `called` names of `impl_`, a concrete impl of its trait
    /// for `self_type`, when the impl's trait takes `rest` as its
    /// arguments: a trait written with none takes its `Self` for each, as
    /// `PartialOrd` is `PartialOrd<Self>`. A member the impl doesn't write
    /// is held with the trait's declaration of it ([`Self::provided_declaration`]).
    fn trait_member(
        &self,
        impl_: ImplId,
        called: &Called<'_>,
        self_type: &Type,
        rest: &[Type],
    ) -> Option<Instanced> {
        let Called {
            trait_name, member, ..
        } = *called;
        let package = self.crates.package(impl_.module.package);
        let module = &package.modules[impl_.module.module];
        let block = &module.impls[impl_.impl_];
        if block.generic
            || block.trait_path.as_ref()?.last().map(String::as_str) != Some(trait_name)
        {
            return None;
        }
        let written = block.members.iter().any(|declared| {
            declared.kind == Kind::Fn && !declared.generic && declared.name == member
        });
        let provided = if written {
            None
        } else {
            Some(self.provided_declaration(called)?)
        };
        let text = self.crates.text(impl_.module.package, &module.file)?;
        let header = text.get(block.header.clone())?;
        let tokens = polyglot::placed(header);
        let Written::Path(_, written_arguments) = impl_trait(header, &tokens)? else {
            return None;
        };
        let taken = if written_arguments.is_empty() {
            rest.iter().all(|argument| argument == self_type)
        } else {
            written_arguments.len() == rest.len()
                && written_arguments
                    .iter()
                    .zip(rest)
                    .all(|(written, fixed)| match written {
                        Written::Path(segments, inner)
                            if inner.is_empty() && segments.len() == 1 && segments[0] == "Self" =>
                        {
                            fixed == self_type
                        }
                        written => {
                            self.resolved(impl_.module, written, DEPTH).as_ref() == Some(fixed)
                        }
                    })
        };
        if !taken {
            return None;
        }
        let canonical = self.crates.member_canonical(impl_, member);
        let (impl_name, _) = canonical.name.split_once("::")?;
        Some(Instanced {
            package: impl_.module.package,
            module: canonical.module.clone(),
            impl_: impl_name.to_owned(),
            arguments: Vec::new(),
            members: BTreeSet::from([canonical.name.clone()]),
            generic: BTreeMap::new(),
            provided: provided
                .map(|declared| (canonical.name.clone(), declared))
                .into_iter()
                .collect(),
        })
    }

    /// The declaration of the member `called` names when its trait
    /// provides it, then each of the trait's type parameters with its
    /// default, empty for none: a crate trait's from its text, and std's
    /// from rawr's table of std, as `core::cmp::PartialOrd::le` is `fn
    /// le(&self, other: &Rhs) -> bool` with `Rhs = Self`. `None` for a
    /// member the trait doesn't provide, or one with type parameters of
    /// its own, which `generic_members` holds.
    fn provided_declaration(&self, called: &Called<'_>) -> Option<Vec<(String, String)>> {
        self.declaration(called, true)
    }

    /// The declaration of the member `called` names, then each of the
    /// trait's type parameters with its default, as
    /// [`Self::provided_declaration`] gives it, of a member the trait
    /// provides only where `provided`.
    fn declaration(&self, called: &Called<'_>, provided: bool) -> Option<Vec<(String, String)>> {
        let wanted = provided;
        let (declaration, parameters) = match called.trait_item {
            Some(trait_item) => {
                let package = self.crates.package(trait_item.module.package);
                let module = &package.modules[trait_item.module.module];
                let declared = &module.items[trait_item.item];
                let provided = declared.members.iter().find(|provided| {
                    provided.kind == Kind::Fn
                        && (provided.provided || !wanted)
                        && !provided.generic
                        && provided.name == called.member
                })?;
                let text = self.crates.text(trait_item.module.package, &module.file)?;
                let written = text.get(provided.bytes.start..provided.signature)?;
                let declaration = written.get(written.find("fn ")?..)?.trim().to_owned();
                let header = text.get(declared.bytes.start..declared.signature)?;
                let tokens = polyglot::placed(header);
                let defaults = parameter_list(header, &tokens, &declared.name).unwrap_or_default();
                let defaults = defaults.into_iter().filter(|parameter| !parameter.lifetime);
                let parameters = declared
                    .parameters
                    .iter()
                    .cloned()
                    .zip(defaults.map(|parameter| match parameter.default {
                        Some(Written::Path(segments, arguments))
                            if arguments.is_empty() && segments == ["Self"] =>
                        {
                            "Self".to_owned()
                        }
                        _ => String::new(),
                    }))
                    .collect::<Vec<_>>();
                (declaration, parameters)
            }
            None => {
                let provided = rawr_runtime::std_table::item(&format!(
                    "{}::{}",
                    called.trait_path, called.member
                ))
                .filter(|item| item.provided() || !wanted)?;
                let parameters = rawr_runtime::std_table::item(called.trait_path)?
                    .generics()
                    .filter(|parameter| {
                        parameter.kind == rawr_runtime::std_table::ParameterKind::Type
                    })
                    .map(|parameter| {
                        (
                            parameter.name.to_owned(),
                            parameter.default.unwrap_or_default().to_owned(),
                        )
                    })
                    .collect::<Vec<_>>();
                (provided.declaration().to_owned(), parameters)
            }
        };
        // A member with type parameters of its own is no instance here.
        let after = declaration.strip_prefix("fn ")?.trim_start();
        let name_end = after
            .find(|character: char| !(character.is_alphanumeric() || character == '_'))
            .unwrap_or(after.len());
        if after[name_end..].trim_start().starts_with('<') {
            return None;
        }
        Some(
            std::iter::once((String::new(), declaration))
                .chain(parameters)
                .collect(),
        )
    }

    /// Each inherent impl of a package the walk reads at each instance a
    /// recorded call of one of its members fixes (D1131.2, D1157.2): the
    /// call's first arguments are the impl's parameters, and the rest the
    /// member's own, as rustc orders them, each read from the caller's
    /// crate root. A member with arguments of its own is held at each set
    /// of them; one without, at the impl's instance. A member's own
    /// argument may be a caller's parameter where the member bounds it by
    /// nothing, held at the class, an associated type of one, held at each
    /// type an impl gives it, or a callable an `impl Fn(..)` takes, held at
    /// a closure slot, as iced_core's `Input<R>::update<Message>` calls
    /// `editor::State::update::<Message>(&R::Editor, .., key_binding)`. Any
    /// other argument fixes none: the call runs from source with its
    /// caller, or at a stand-in (rule C).
    fn called_inherent(&self) -> Vec<Instanced> {
        let mut found = Vec::new();
        let Some(typed) = self.typed.as_ref() else {
            return found;
        };
        for (callee, calls) in typed {
            let Some((impl_, member)) = self.inherent_member(callee) else {
                continue;
            };
            let package = self.crates.package(impl_.module.package);
            let block = &package.modules[impl_.module.module].impls[impl_.impl_];
            let Some(declared) = block
                .members
                .iter()
                .find(|declared| declared.kind == Kind::Fn && declared.name == member)
            else {
                continue;
            };
            let canonical = self.crates.member_canonical(impl_, member);
            let Some((impl_name, _)) = canonical.name.split_once("::") else {
                continue;
            };
            let text = self.crates.text(
                impl_.module.package,
                &package.modules[impl_.module.module].file,
            );
            let header = text
                .as_ref()
                .and_then(|text| text.get(declared.bytes.start..declared.signature))
                .unwrap_or_default();
            for (caller, arguments) in calls {
                let root = self.crates.root_of(*caller);
                let written = arguments
                    .iter()
                    .filter(|argument| !argument.starts_with('\''))
                    .collect::<Vec<_>>();
                let Some((own, rest)) = written.split_at_checked(block.parameters.len()) else {
                    continue;
                };
                let Some(own) = own
                    .iter()
                    .map(|argument| {
                        self.recorded(root, argument)
                            .map(|ty| self.canonical_type(&ty))
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                // Each set of the member's own arguments, one per type an
                // associated type among them is.
                let mut sets = vec![Vec::new()];
                for (position, argument) in rest.iter().enumerate() {
                    let taken = self.own_argument(*caller, argument, header, member, position);
                    sets = sets
                        .iter()
                        .flat_map(|set: &Vec<Fixed>| {
                            taken.iter().map(move |fixed| {
                                let mut set = set.clone();
                                set.push(fixed.clone());
                                set
                            })
                        })
                        .collect();
                }
                let Some(rest) = sets.first().cloned() else {
                    continue;
                };
                let mut instanced = Instanced {
                    package: impl_.module.package,
                    module: canonical.module.clone(),
                    impl_: impl_name.to_owned(),
                    arguments: block.parameters.iter().cloned().zip(own).collect(),
                    members: BTreeSet::new(),
                    generic: BTreeMap::new(),
                    provided: BTreeMap::new(),
                };
                if declared.generic && !rest.is_empty() {
                    instanced
                        .generic
                        .entry(canonical.name.clone())
                        .or_default()
                        .extend(sets);
                } else if !declared.generic && rest.is_empty() {
                    instanced.members.insert(canonical.name.clone());
                } else {
                    continue;
                }
                found.push(instanced);
            }
        }
        found
    }

    /// What `argument`, the one at `position` of a recorded call's own
    /// arguments of the member `member` that `header` declares, holds the
    /// member at ([`Self::called_inherent`]): none where it fixes nothing.
    fn own_argument(
        &self,
        caller: usize,
        argument: &str,
        header: &str,
        member: &str,
        position: usize,
    ) -> Vec<Fixed> {
        if let Some(ty) = self.recorded(self.crates.root_of(caller), argument) {
            return vec![self.canonical_type(&ty)];
        }
        // The member's explicit parameters come first, then each `impl
        // Trait` it takes.
        match own_generics(header, member).get(position) {
            Some(own) if parameter(argument) && own_generic_unbounded(header, member, own) => {
                vec![Fixed::Class]
            }
            None if callable(argument) => vec![Fixed::Callable],
            _ => self
                .projected_values(caller, argument)
                .iter()
                .map(|ty| self.canonical_type(ty))
                .collect(),
        }
    }

    /// Each free generic function of a crate at each set of its own
    /// arguments a recorded call fixes, each read from the caller's crate
    /// root ([`CalledFunction`], D1157.2): log's `__private_api::log` at
    /// `[(), GlobalLogger]`, which iced_widget's `log::trace!` calls. The
    /// function's crate may be one the walk doesn't read: the record names
    /// it all the same, as log is iced_widget's. A call that gives it a
    /// caller's parameter, a closure or a program's type fixes none: it
    /// runs from source with its caller, or at a stand-in (rule C).
    pub(super) fn called_functions(&self) -> Vec<CalledFunction> {
        let mut found = BTreeSet::new();
        let Some(typed) = self.typed.as_ref() else {
            return Vec::new();
        };
        let crates = (0..self.crates.graph().package_ids().count())
            .filter(|index| !self.crates.is_program(*index))
            .collect::<BTreeSet<_>>();
        for (callee, calls) in typed {
            // A free function's path goes through no impl (`{impl#N}`) and
            // no function's own items.
            if callee.contains('{') {
                continue;
            }
            let Some(item) = self.declared_as(&crates, callee, |kind| *kind == Kind::Fn) else {
                continue;
            };
            let declared = &self.crates.package(item.module.package).modules[item.module.module]
                .items[item.item];
            if !declared.generic {
                continue;
            }
            let canonical = self.crates.canonical(item);
            for (caller, arguments) in calls {
                let root = self.crates.root_of(*caller);
                let Some(fixed) = arguments
                    .iter()
                    .filter(|argument| !argument.starts_with('\''))
                    .map(|argument| {
                        self.recorded(root, argument)
                            .map(|ty| self.canonical_type(&ty))
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                // The callee's module binds the call, so a set naming a type
                // of a crate the callee's crate doesn't depend on, as a
                // caller's own theme, fixes none: it runs from source with
                // its caller.
                if fixed.is_empty()
                    || !fixed
                        .iter()
                        .all(|ty| self.nameable_from(item.module.package, ty))
                {
                    continue;
                }
                found.insert(CalledFunction {
                    package: item.module.package,
                    module: canonical.module.clone(),
                    name: canonical.name.clone(),
                    arguments: fixed,
                });
            }
        }
        found.into_iter().collect()
    }

    /// Whether every item `ty` names is of the package `from` or of one
    /// it depends on, directly or through its dependencies.
    fn nameable_from(&self, from: usize, ty: &Fixed) -> bool {
        match ty {
            Fixed::Primitive(_) | Fixed::Str | Fixed::Class | Fixed::Callable => true,
            Fixed::Std(_, arguments) => arguments
                .iter()
                .all(|argument| self.nameable_from(from, argument)),
            Fixed::Item(canonical, arguments) => {
                let graph = self.crates.graph();
                graph.index_of(&canonical.package).is_some_and(|package| {
                    let mut seen = BTreeSet::from([from]);
                    let mut next = vec![from];
                    while let Some(at) = next.pop() {
                        for (_, dependency) in graph.dependencies_of(at) {
                            if seen.insert(dependency) {
                                next.push(dependency);
                            }
                        }
                    }
                    seen.contains(&package)
                }) && arguments
                    .iter()
                    .all(|argument| self.nameable_from(from, argument))
            }
        }
    }

    /// Each of `called`, a recorded call of a package of `within`, that is
    /// a [`HeldCall`]: its caller is a member of a trait impl and its
    /// callee an inherent member of a generic type, at arguments that are
    /// each a parameter of the caller's impl its trait's arguments name.
    pub(super) fn held_calls(
        &self,
        within: &BTreeSet<usize>,
        called: &[CalledBy],
    ) -> BTreeSet<HeldCall> {
        let mut found = BTreeSet::new();
        for (_, caller, callee, arguments) in called {
            let arguments = arguments
                .iter()
                .filter(|argument| !argument.starts_with('\''))
                .collect::<Vec<_>>();
            if arguments.is_empty() || !arguments.iter().all(|argument| parameter(argument)) {
                continue;
            }
            let Some((callee_impl, member)) = self.inherent_member_in(within, callee) else {
                continue;
            };
            let Some(trait_arguments) = self.caller_trait(within, caller) else {
                continue;
            };
            let (trait_item, named) = trait_arguments;
            let Some(positions) = arguments
                .iter()
                .map(|argument| named.iter().position(|name| name == argument.as_str()))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            let package = self.crates.package(callee_impl.module.package);
            let block = &package.modules[callee_impl.module.module].impls[callee_impl.impl_];
            let Some(Resolved::Item(owner)) = block.self_path.as_ref().and_then(|path| {
                self.crates.resolve(
                    callee_impl.module,
                    path,
                    crate::crate_source::index::package::Namespace::Type,
                )
            }) else {
                continue;
            };
            found.insert(HeldCall {
                trait_: self.crates.canonical(trait_item),
                owner: self.crates.canonical(owner),
                member: member.to_owned(),
                positions,
            });
        }
        found
    }

    /// Each field `touches` reads, lends or sets in a method of an
    /// inherent impl that a call of `called` the program's adapters hold
    /// ([`Walk::held_calls`]) is a member of, at the impl's parameters
    /// ([`HeldField`]): the rows those adapters hold beside the call.
    pub(super) fn held_fields(
        &self,
        within: &BTreeSet<usize>,
        called: &[CalledBy],
        touches: &[(usize, Touch)],
    ) -> BTreeSet<HeldField> {
        // Each impl a held call is a member of, with its trait and, for
        // each of the impl's parameters, the trait's argument it is.
        let mut held = BTreeMap::<ImplId, BTreeSet<(ItemId, Vec<usize>)>>::new();
        for (_, caller, callee, arguments) in called {
            let arguments = arguments
                .iter()
                .filter(|argument| !argument.starts_with('\''))
                .collect::<Vec<_>>();
            if arguments.is_empty() || !arguments.iter().all(|argument| parameter(argument)) {
                continue;
            }
            let Some((callee_impl, _)) = self.inherent_member_in(within, callee) else {
                continue;
            };
            let Some((trait_item, named)) = self.caller_trait(within, caller) else {
                continue;
            };
            let block = &self.crates.package(callee_impl.module.package).modules
                [callee_impl.module.module]
                .impls[callee_impl.impl_];
            // The impl's own parameters come first in the callee's.
            let Some(positions) = arguments
                .get(..block.parameters.len())
                .and_then(|arguments| {
                    arguments
                        .iter()
                        .map(|argument| named.iter().position(|name| name == argument.as_str()))
                        .collect::<Option<Vec<_>>>()
                })
            else {
                continue;
            };
            held.entry(callee_impl)
                .or_default()
                .insert((trait_item, positions));
        }
        let mut found = BTreeSet::new();
        for (_, touch) in touches {
            if touch.kind != "field" || touch.arguments.is_empty() {
                continue;
            }
            let Some((impl_, _)) = self.inherent_member_in(within, &touch.caller) else {
                continue;
            };
            let Some(traits) = held.get(&impl_) else {
                continue;
            };
            let Some(item) = self.declared_at(within, &touch.ty) else {
                continue;
            };
            let block = &self.crates.package(impl_.module.package).modules[impl_.module.module]
                .impls[impl_.impl_];
            if block
                .self_path
                .as_ref()
                .and_then(|path| path.last())
                .map(String::as_str)
                != touch.ty.rsplit("::").next()
            {
                continue;
            }
            // Each of the type's arguments, as the impl's parameter it is.
            let Some(at) = touch
                .arguments
                .iter()
                .map(|argument| {
                    block
                        .parameters
                        .iter()
                        .position(|parameter| parameter == argument)
                })
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            for (trait_item, positions) in traits {
                let Some(positions) = at
                    .iter()
                    .map(|at| positions.get(*at).copied())
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                found.insert(HeldField {
                    trait_: self.crates.canonical(*trait_item),
                    owner: self.crates.canonical(item),
                    field: touch.member.clone(),
                    positions,
                });
            }
        }
        found
    }

    /// Each of `touches` that coerces a `&` or `&mut` borrow of a struct or
    /// enum of a package of `within`, or of a [`Coerced::Plain`] type, to the object of a trait of one
    /// ([`Objected`]), at whatever arguments the body writes.
    pub(super) fn unsized_to_objects(
        &self,
        within: &BTreeSet<usize>,
        touches: &[(usize, Touch)],
    ) -> BTreeSet<Objected> {
        touches
            .iter()
            .filter(|(_, touch)| touch.kind == "unsize")
            .filter_map(|(_, touch)| {
                let (pointer, trait_path) = touch.member.split_once(' ')?;
                if !matches!(pointer, "&" | "&mut") {
                    return None;
                }
                let owner = match touch.ty.as_str() {
                    "alloc::string::String" => Coerced::Plain("String".to_owned()),
                    name if PRIMITIVES.contains(&name) => Coerced::Plain(name.to_owned()),
                    path => {
                        Coerced::Declared(self.crates.canonical(self.declared_at(within, path)?))
                    }
                };
                let trait_ = self.declared_as(within, trait_path, |kind| *kind == Kind::Trait)?;
                Some(Objected {
                    owner,
                    trait_: self.crates.canonical(trait_),
                })
            })
            .collect()
    }

    /// The trait the trait impl whose member `caller`, as rustc writes it,
    /// is implements, and each of its arguments as the impl's header
    /// writes it, by name where it is one of the impl's parameters: of
    /// `iced_widget::scrollable::{impl#6}::overlay`, `Widget` and
    /// `[Message, Theme, Renderer]`. rustc's `impl#N` counts impls macros
    /// and derives write too, so the impl is the trait impl of the module
    /// that declares the member, `N` telling two apart.
    fn caller_trait(
        &self,
        within: &BTreeSet<usize>,
        caller: &str,
    ) -> Option<(ItemId, Vec<String>)> {
        let (path, rest) = caller.split_once("::{impl#")?;
        let (at, member) = rest.split_once("}::")?;
        if member.contains("::") {
            return None;
        }
        let at = at.parse::<usize>().ok()?;
        let mut segments = path.split("::");
        let krate = segments.next()?;
        let module_path = segments.collect::<Vec<_>>();
        let package = within.iter().copied().find(|index| {
            self.crates
                .graph()
                .library(*index)
                .is_some_and(|(library, _)| library == krate)
        })?;
        let indexed = self.crates.package(package);
        let index = indexed.modules.iter().position(|declared| {
            declared
                .path
                .iter()
                .map(String::as_str)
                .eq(module_path.iter().copied())
        })?;
        let module = &indexed.modules[index];
        let declaring = module
            .impls
            .iter()
            .enumerate()
            .filter(|(_, block)| {
                block.trait_path.is_some()
                    && block
                        .members
                        .iter()
                        .any(|declared| declared.kind == Kind::Fn && declared.name == member)
            })
            .map(|(impl_, _)| impl_)
            .collect::<Vec<_>>();
        let impl_ = match declaring[..] {
            [only] => only,
            _ => *declaring.iter().find(|impl_| **impl_ == at)?,
        };
        let block = &module.impls[impl_];
        let text = self.crates.text(package, &module.file)?;
        let header = text.get(block.header.clone())?;
        let tokens = polyglot::placed(header);
        let Written::Path(trait_path, trait_arguments) = impl_trait(header, &tokens)? else {
            return None;
        };
        let Some(Resolved::Item(trait_item)) = self.crates.resolve(
            ModuleId {
                package,
                module: index,
            },
            &trait_path,
            crate::crate_source::index::package::Namespace::Type,
        ) else {
            return None;
        };
        let named = trait_arguments
            .iter()
            .map(|argument| match argument {
                Written::Path(segments, arguments)
                    if arguments.is_empty()
                        && segments.len() == 1
                        && block.parameters.contains(&segments[0]) =>
                {
                    segments[0].clone()
                }
                _ => String::new(),
            })
            .collect();
        Some((trait_item, named))
    }

    /// The trait `path` names, as a recorded row of the package `caller`
    /// writes it: from the package's root (`crate::text::Renderer`), else
    /// from its crate's root, a package of `within` or a dependency of
    /// `caller` (`parts::edited::Renderer`).
    fn recorded_trait(
        &self,
        within: &BTreeSet<usize>,
        caller: usize,
        path: &str,
    ) -> Option<ItemId> {
        let segments = path.split("::").map(str::to_owned).collect::<Vec<_>>();
        if let Some(Resolved::Item(item)) = self.crates.resolve(
            self.crates.root_of(caller),
            &segments,
            crate::crate_source::index::package::Namespace::Type,
        ) {
            let package = self.crates.package(item.module.package);
            let declared = &package.modules[item.module.module].items[item.item];
            return (declared.kind == Kind::Trait).then_some(item);
        }
        let krate = segments.first()?;
        let package = within
            .iter()
            .copied()
            .find(|index| {
                self.crates
                    .graph()
                    .library(*index)
                    .is_some_and(|(library, _)| library == krate)
            })
            .or_else(|| self.crates.graph().dependency_named(caller, krate))?;
        self.declared_as(&BTreeSet::from([package]), path, |kind| {
            *kind == Kind::Trait
        })
    }

    /// The inherent impl and member a recorded callee's path names, as
    /// rustc writes it: `iced_core::layout::limits::{impl#0}::width`, of a
    /// package the walk reads.
    fn inherent_member<'p>(&self, callee: &'p str) -> Option<(ImplId, &'p str)> {
        self.inherent_member_in(self.within.as_ref()?, callee)
    }

    /// [`Self::inherent_member`], of a package of `within`.
    fn inherent_member_in<'p>(
        &self,
        within: &BTreeSet<usize>,
        callee: &'p str,
    ) -> Option<(ImplId, &'p str)> {
        let (module, at, member) = self.member_of_impl(within, callee)?;
        let indexed = self.crates.package(module.package);
        let index = module.module;
        // rustc's `impl#N` counts the impls macros and derives write too,
        // which the module's text doesn't hold: the impl is the inherent
        // one that declares the member, rustc's place telling two apart. A
        // trait impl's members are held through the trait's
        // (`generic_members`).
        let declaring = indexed.modules[index]
            .impls
            .iter()
            .enumerate()
            .filter(|(_, block)| {
                block.trait_path.is_none()
                    && block
                        .members
                        .iter()
                        .any(|declared| declared.kind == Kind::Fn && declared.name == member)
            })
            .map(|(impl_, _)| impl_)
            .collect::<Vec<_>>();
        let impl_ = match declaring[..] {
            [only] => only,
            _ => *declaring.iter().find(|impl_| **impl_ == at)?,
        };
        Some((ImplId { module, impl_ }, member))
    }

    /// The module, rustc's `impl#N` and the member's name a recorded
    /// callee's path names, as rustc writes it:
    /// `iced_widget::scrollable::{impl#17}::perform`, in a package of
    /// `within`.
    fn member_of_impl<'p>(
        &self,
        within: &BTreeSet<usize>,
        callee: &'p str,
    ) -> Option<(ModuleId, usize, &'p str)> {
        let (path, rest) = callee.split_once("::{impl#")?;
        let (at, member) = rest.split_once("}::")?;
        if member.contains("::") {
            return None;
        }
        let at = at.parse::<usize>().ok()?;
        let mut segments = path.split("::");
        let krate = segments.next()?;
        let module = segments.collect::<Vec<_>>();
        let package = within.iter().copied().find(|index| {
            self.crates
                .graph()
                .library(*index)
                .is_some_and(|(library, _)| library == krate)
        })?;
        let index = self
            .crates
            .package(package)
            .modules
            .iter()
            .position(|declared| {
                declared
                    .path
                    .iter()
                    .map(String::as_str)
                    .eq(module.iter().copied())
            })?;
        Some((
            ModuleId {
                package,
                module: index,
            },
            at,
            member,
        ))
    }

    /// Each trait impl of the type named `touched` that the module a
    /// recorded callee's path names writes and that declares the callee's
    /// member, as iced_widget's two `From` impls for `Action<Message>` each
    /// declare `from`: rustc's `impl#N` counts the impls derives write, so
    /// the member's name alone tells which impls the callee may be.
    fn trait_members_in(
        &self,
        within: &BTreeSet<usize>,
        callee: &str,
        touched: &str,
    ) -> Vec<ImplId> {
        let Some((module, _, member)) = self.member_of_impl(within, callee) else {
            return Vec::new();
        };
        self.crates.package(module.package).modules[module.module]
            .impls
            .iter()
            .enumerate()
            .filter(|(_, block)| {
                block.trait_path.is_some()
                    && block
                        .self_path
                        .as_ref()
                        .and_then(|path| path.last())
                        .map(String::as_str)
                        == Some(touched)
                    && block
                        .members
                        .iter()
                        .any(|declared| declared.kind == Kind::Fn && declared.name == member)
            })
            .map(|(impl_, _)| ImplId { module, impl_ })
            .collect()
    }

    /// Each of `touches`, a touch a generic body of the package by its
    /// index makes (D1157.1), of a struct or enum of a package of
    /// `within` at fixed arguments: each argument written in the body's
    /// own crate, read from its root, and the type's own defaults filling
    /// the rest. A touch at a body's own parameter or a program's type
    /// fixes no instance, but a touch of a field, a variant or a match at
    /// a parameter alone that nothing bounds fixes the class there
    /// ([`Fixed::Class`]), as iced_widget's private
    /// `Action::perform` matches `Action<Message>` at the program's
    /// `Message` (D1157.2), and as iced_core's `Input::update<Message>`
    /// and the `fn apply<Message>` nested in it match
    /// `editor::Update<Message>` at a parameter of their own.
    pub(super) fn touched(
        &self,
        within: &BTreeSet<usize>,
        touches: &[(usize, Touch)],
    ) -> BTreeSet<Touched> {
        let mut found = BTreeSet::new();
        for (caller, touch) in touches {
            // A call touches no structure ([`Self::traited`]), and neither
            // does an unsizing ([`Self::unsized_to_objects`]).
            if matches!(touch.kind.as_str(), "trait" | "inherent" | "unsize") {
                continue;
            }
            let Some(item) = self.declared_at(within, &touch.ty) else {
                continue;
            };
            let package = self.crates.package(item.module.package);
            let declared = &package.modules[item.module.module].items[item.item];
            let root = self.crates.root_of(*caller);
            let Some(mut fixed) = touch
                .arguments
                .iter()
                .filter(|argument| !argument.starts_with('\''))
                .map(|argument| match self.recorded(root, argument) {
                    Some(ty) => Some(self.canonical_type(&ty)),
                    None if argument == "&str" => Some(Fixed::Str),
                    None if matches!(touch.kind.as_str(), "field" | "match" | "variant")
                        && parameter(argument)
                        && (self.unbounded(within, touch, argument)
                            || self.own_unbounded(*caller, touch, argument)) =>
                    {
                        Some(Fixed::Class)
                    }
                    None => None,
                })
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            if fixed.len() < declared.parameters.len() {
                let Some(own) = self.defaulted(item) else {
                    continue;
                };
                fixed.extend(
                    own.iter()
                        .skip(fixed.len())
                        .map(|ty| self.canonical_type(ty)),
                );
            }
            if fixed.len() != declared.parameters.len() {
                continue;
            }
            let canonical = self.crates.canonical(item);
            found.insert(Touched {
                package: item.module.package,
                module: canonical.module,
                name: canonical.name,
                arguments: declared.parameters.iter().cloned().zip(fixed).collect(),
                kind: touch.kind.clone(),
                member: touch.member.clone(),
            });
        }
        found
    }

    /// Each of `touches` that a method of an inherent impl of the type it
    /// touches makes at the impl's own parameters, at each instance of
    /// that impl the walk holds in `instances`, the parameters substituted
    /// (D1157.2): the runner holds iced_core's `Input<R>` natively where
    /// the floor binds its `new` and `layout`, so the private `secure` that
    /// a from-source `Input::update` borrows is held there too.
    pub(super) fn touched_where_held(
        &self,
        within: &BTreeSet<usize>,
        touches: &[(usize, Touch)],
        instances: &[Instanced],
    ) -> BTreeSet<Touched> {
        let mut found = BTreeSet::new();
        for (_, touch) in touches {
            if !matches!(
                touch.kind.as_str(),
                "field" | "match" | "variant" | "construct"
            ) {
                continue;
            }
            let Some(item) = self.declared_at(within, &touch.ty) else {
                continue;
            };
            let Some(touched) = touch.ty.rsplit("::").next() else {
                continue;
            };
            let Some((impl_, member)) = self.inherent_member_in(within, &touch.caller) else {
                continue;
            };
            let block = &self.crates.package(impl_.module.package).modules[impl_.module.module]
                .impls[impl_.impl_];
            if block
                .self_path
                .as_ref()
                .and_then(|path| path.last())
                .map(String::as_str)
                != Some(touched)
                || touch.arguments.is_empty()
            {
                continue;
            }
            let canonical = self.crates.member_canonical(impl_, member);
            let Some((impl_name, _)) = canonical.name.split_once("::") else {
                continue;
            };
            let declared = &self.crates.package(item.module.package).modules[item.module.module]
                .items[item.item];
            // A type with a lifetime parameter, as iced_core's `Span<'a,
            // Link>`, binds no row: the row names it at no lifetime.
            if touch
                .arguments
                .iter()
                .any(|argument| argument.starts_with('\''))
                || touch.arguments.len() != declared.parameters.len()
            {
                continue;
            }
            let written = touch.arguments.iter().collect::<Vec<_>>();
            let type_canonical = self.crates.canonical(item);
            for instanced in instances.iter().filter(|instanced| {
                instanced.package == impl_.module.package
                    && instanced.module == canonical.module
                    && instanced.impl_ == impl_name
            }) {
                let Some(fixed) = written
                    .iter()
                    .map(|argument| {
                        instanced
                            .arguments
                            .iter()
                            .find(|(parameter, _)| parameter == *argument)
                            .map(|(_, fixed)| fixed.clone())
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                found.insert(Touched {
                    package: item.module.package,
                    module: type_canonical.module.clone(),
                    name: type_canonical.name.clone(),
                    arguments: declared.parameters.iter().cloned().zip(fixed).collect(),
                    kind: touch.kind.clone(),
                    member: touch.member.clone(),
                });
            }
        }
        found
    }

    /// Each of `touches` that a method of an inherent impl of the type it
    /// touches makes at the impl's own parameters, at each instance of the
    /// type `fixed` touches: a body that builds a value of the type there
    /// may hand it to those methods, which run from source where the floor
    /// binds none of them (D1157.2). iced_core's `Input::input_method`
    /// builds an `InputMethod<&str>`, whose `to_owned` matches it. A type
    /// that one holds in a field at its own parameters is held there too,
    /// as the `Preedit<&str>` of an `InputMethod<&str>`, whose `to_owned`
    /// reads its fields.
    pub(super) fn touched_where_built(
        &self,
        within: &BTreeSet<usize>,
        touches: &[(usize, Touch)],
        fixed: &BTreeSet<Touched>,
    ) -> BTreeSet<Touched> {
        let mut instances = BTreeMap::<_, BTreeSet<_>>::new();
        let items = touches
            .iter()
            .filter_map(|(_, touch)| self.declared_at(within, &touch.ty))
            .map(|item| {
                let canonical = self.crates.canonical(item);
                (
                    (item.module.package, canonical.module, canonical.name),
                    item,
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut pending = Vec::new();
        for touched in fixed {
            if !touched.arguments.is_empty()
                && !touched
                    .arguments
                    .iter()
                    .any(|(_, argument)| *argument == Fixed::Class)
            {
                let key = (
                    touched.package,
                    touched.module.clone(),
                    touched.name.clone(),
                );
                if let Some(item) = items.get(&key) {
                    pending.push((*item, touched.arguments.clone()));
                }
            }
        }
        while let Some((item, arguments)) = pending.pop() {
            if !instances.entry(item).or_default().insert(arguments.clone()) {
                continue;
            }
            for (held, names) in self.held_at_parameters(item) {
                let declared = &self.crates.package(held.module.package).modules
                    [held.module.module]
                    .items[held.item];
                let filled = names
                    .iter()
                    .filter_map(|name| arguments.iter().find(|(parameter, _)| parameter == name))
                    .map(|(_, fixed)| fixed.clone())
                    .collect::<Vec<_>>();
                if filled.len() == declared.parameters.len() {
                    let arguments = declared.parameters.iter().cloned().zip(filled).collect();
                    pending.push((held, arguments));
                }
            }
        }
        let mut found = BTreeSet::new();
        for (_, touch) in touches {
            if !matches!(
                touch.kind.as_str(),
                "field" | "match" | "variant" | "construct"
            ) || touch.arguments.is_empty()
                || !touch.arguments.iter().all(|argument| parameter(argument))
                || touch.arguments.iter().collect::<BTreeSet<_>>().len() != touch.arguments.len()
            {
                continue;
            }
            let Some(item) = self.declared_at(within, &touch.ty) else {
                continue;
            };
            let canonical = self.crates.canonical(item);
            let Some(instances) = instances.get(&item) else {
                continue;
            };
            let Some((impl_, _)) = self.inherent_member_in(within, &touch.caller) else {
                continue;
            };
            let block = &self.crates.package(impl_.module.package).modules[impl_.module.module]
                .impls[impl_.impl_];
            if block.self_path.as_ref().and_then(|path| path.last()) != Some(&canonical.name)
                || !touch
                    .arguments
                    .iter()
                    .all(|argument| block.parameters.contains(argument))
            {
                continue;
            }
            found.extend(instances.iter().map(|arguments| Touched {
                package: item.module.package,
                module: canonical.module.clone(),
                name: canonical.name.clone(),
                arguments: arguments.clone(),
                kind: touch.kind.clone(),
                member: touch.member.clone(),
            }));
        }
        found
    }

    /// Each `trait` or `inherent` touch of `touches` ([`Traited`]): a call
    /// of a trait's member, or of the type's own, at a concrete type of a
    /// package of `within` that no item of the crate index declares, in a
    /// module the index holds.
    pub(super) fn traited(
        &self,
        within: &BTreeSet<usize>,
        touches: &[(usize, Touch)],
    ) -> BTreeSet<Traited> {
        let mut found = BTreeSet::new();
        for (_, touch) in touches {
            if !matches!(touch.kind.as_str(), "trait" | "inherent")
                || !touch.arguments.is_empty()
                || self.declared_at(within, &touch.ty).is_some()
            {
                continue;
            }
            let segments = touch.ty.split("::").collect::<Vec<_>>();
            let Some((name, module)) = segments.split_last() else {
                continue;
            };
            let Some((krate, module)) = module.split_first() else {
                continue;
            };
            let Some(package) = within.iter().copied().find(|index| {
                self.crates
                    .graph()
                    .library(*index)
                    .is_some_and(|(library, _)| library == *krate)
            }) else {
                continue;
            };
            let indexed = self.crates.package(package);
            let Some(home) = indexed.modules.iter().position(|declared| {
                declared
                    .path
                    .iter()
                    .map(String::as_str)
                    .eq(module.iter().copied())
            }) else {
                continue;
            };
            // A module that re-exports the type publicly by name, as
            // iced_core's `keyboard` does `pub use modifiers::Modifiers`
            // of its private module, where other crates name it; else the
            // type's own module.
            let home = ModuleId {
                package,
                module: home,
            };
            let at = (0..indexed.modules.len())
                .find(|&index| {
                    let reexporting = ModuleId {
                        package,
                        module: index,
                    };
                    indexed.modules[index].imports.iter().any(|import| {
                        import.visibility == crate::crate_source::index::package::Visibility::Public
                            && import.bound.as_deref() == Some(*name)
                            && import.path.last().map(String::as_str) == Some(*name)
                            && matches!(
                                self.crates.resolve(
                                    reexporting,
                                    &import.path[..import.path.len() - 1],
                                    crate::crate_source::index::package::Namespace::Type,
                                ),
                                Some(Resolved::Module(found)) if found == home
                            )
                    })
                })
                .unwrap_or(home.module);
            let module = indexed.modules[at].path.clone();
            if touch.kind == "inherent" {
                if let Some(declared) = self.inherent_declaration(home, name, &touch.member) {
                    found.insert(Traited {
                        package,
                        module,
                        name: (*name).to_owned(),
                        trait_: None,
                        member: touch.member.clone(),
                        declared,
                    });
                }
                continue;
            }
            let Some((trait_path, member)) = touch.member.rsplit_once("::") else {
                continue;
            };
            let Some(trait_name) = trait_path.rsplit("::").next() else {
                continue;
            };
            let std_trait = ["core", "alloc", "std"]
                .iter()
                .any(|krate| trait_path.starts_with(&format!("{krate}::")));
            let trait_item = if std_trait {
                None
            } else {
                let Some(item) =
                    self.declared_as(within, trait_path, |kind| matches!(kind, Kind::Trait))
                else {
                    continue;
                };
                Some(item)
            };
            let called = Called {
                trait_item,
                trait_path,
                trait_name,
                member,
            };
            let Some(declared) = self.declaration(&called, false) else {
                continue;
            };
            found.insert(Traited {
                package,
                module,
                name: (*name).to_owned(),
                trait_: Some(
                    trait_item
                        .map(|item| self.crates.canonical(item))
                        .ok_or_else(|| trait_path.to_owned()),
                ),
                member: member.to_owned(),
                declared,
            });
        }
        found
    }

    /// The declaration of `member`, a public function with no type
    /// parameter of the type `name`'s own impl that `home` writes, as
    /// iced_core's `impl Modifiers { pub fn shift(self) -> bool }` beside
    /// the `bitflags!` that writes `Modifiers`, keyed by nothing, as a
    /// [`Traited`] set holds it.
    fn inherent_declaration(
        &self,
        home: ModuleId,
        name: &str,
        member: &str,
    ) -> Option<Vec<(String, String)>> {
        let module = &self.crates.package(home.package).modules[home.module];
        let declared = module
            .impls
            .iter()
            .filter(|block| {
                block.trait_path.is_none()
                    && !block.generic
                    && block
                        .self_path
                        .as_ref()
                        .and_then(|path| path.last())
                        .is_some_and(|last| last == name)
            })
            .flat_map(|block| &block.members)
            .find(|declared| {
                declared.kind == Kind::Fn
                    && declared.public
                    && !declared.generic
                    && declared.name == member
            })?;
        let text = self.crates.text(home.package, &module.file)?;
        // Its signature with its doc comments and attributes left out, whose
        // text may say `fn ` too.
        let written = text
            .get(declared.bytes.start..declared.signature)?
            .lines()
            .filter(|line| {
                let line = line.trim_start();
                !line.starts_with("//") && !line.starts_with("#[")
            })
            .collect::<Vec<_>>()
            .join("\n");
        let declaration = written.get(written.find("fn ")?..)?.trim().to_owned();
        Some(vec![(String::new(), declaration)])
    }

    /// Whether `touch`'s caller, a method of the type it touches, of a
    /// package of `within`, leaves its impl's parameter `parameter` free of
    /// any bound, so a program's value, as the class, may fill it where the
    /// body runs (D1159.1): iced_core's `impl<'a, Message> Shell<'a,
    /// Message>`, and never softbuffer's `impl<D: HasDisplayHandle, W>
    /// Surface<D, W>`. A trait impl's method leaves it free when every
    /// trait impl of the type that declares the method does, as
    /// iced_widget's `impl<Message> From<Message> for Action<Message>` and
    /// its `From<Option<Message>>` beside it.
    fn unbounded(&self, within: &BTreeSet<usize>, touch: &Touch, parameter: &str) -> bool {
        let Some(touched) = touch.ty.rsplit("::").next() else {
            return false;
        };
        let impls = match self.inherent_member_in(within, &touch.caller) {
            Some((impl_, _)) => vec![impl_],
            None => self.trait_members_in(within, &touch.caller, touched),
        };
        !impls.is_empty()
            && impls
                .iter()
                .all(|impl_| self.leaves_free(*impl_, touched, parameter))
    }

    /// Whether `touch`'s caller, a function of the package at `package`,
    /// declares `parameter` among its own generics and bounds it nowhere,
    /// so a program's value, as the class, may fill it where the body runs
    /// (D1159.1): iced_core's `Input::update<Message>` and the `fn
    /// apply<Message>` nested in it, read from the header at the caller's
    /// place. A parameter with a bound, in its list or a `where` clause,
    /// stays unclassed.
    fn own_unbounded(&self, package: usize, touch: &Touch, parameter: &str) -> bool {
        let Some(name) = touch.caller.rsplit("::").next() else {
            return false;
        };
        let mut parts = touch.at.rsplitn(3, ':');
        let (Some(_), Some(line), Some(file)) = (parts.next(), parts.next(), parts.next()) else {
            return false;
        };
        let Ok(line) = line.parse::<usize>() else {
            return false;
        };
        let path = self.crates.graph().package(package).directory.join(file);
        let Some(text) = self.crates.text(package, &path) else {
            return false;
        };
        let start = text
            .split_inclusive('\n')
            .take(line.saturating_sub(1))
            .map(str::len)
            .sum::<usize>();
        own_generic_unbounded(&text[start..], name, parameter)
    }

    /// Whether `impl_`, an impl of the type named `touched`, leaves its
    /// parameter `parameter` free of any bound ([`Self::unbounded`]).
    fn leaves_free(&self, impl_: ImplId, touched: &str, parameter: &str) -> bool {
        let package = self.crates.package(impl_.module.package);
        let module = &package.modules[impl_.module.module];
        // rustc's `impl#N` counts impls a derive writes, so a trait impl's
        // member may name an inherent impl of another type: the impl is of
        // the touched type only.
        if module.impls[impl_.impl_]
            .self_path
            .as_ref()
            .and_then(|path| path.last())
            .map(String::as_str)
            != Some(touched)
        {
            return false;
        }
        let Some(text) = self.crates.text(impl_.module.package, &module.file) else {
            return false;
        };
        let Some(header) = text.get(module.impls[impl_.impl_].header.clone()) else {
            return false;
        };
        let tokens = polyglot::placed(header);
        if tokens
            .iter()
            .any(|(token, _)| matches!(token, Token::Ident("where", _)))
        {
            return false;
        }
        !tokens.windows(3).any(|window| {
            matches!(
                window,
                [(Token::Ident(name, _), _), (Token::Punct(b':'), _), (next, _)]
                    if *name == parameter && *next != Token::Punct(b':')
            )
        })
    }

    /// The struct or enum a definition's path from its crate's root names,
    /// as rustc declares it (`iced_core::widget::tree::Tree`), in one of
    /// the packages `within`.
    fn declared_at(&self, within: &BTreeSet<usize>, path: &str) -> Option<ItemId> {
        self.declared_as(within, path, |kind| {
            matches!(kind, Kind::Struct | Kind::Enum)
        })
    }

    /// The item of a package of `within` whose path from its crate's root,
    /// as rustc writes it, is `path`, when `kind` takes its kind.
    fn declared_as(
        &self,
        within: &BTreeSet<usize>,
        path: &str,
        kind: impl Fn(&Kind) -> bool,
    ) -> Option<ItemId> {
        let segments = path.split("::").collect::<Vec<_>>();
        let (name, module) = segments.split_last()?;
        let (krate, module) = module.split_first()?;
        let package = within.iter().copied().find(|index| {
            self.crates
                .graph()
                .library(*index)
                .is_some_and(|(library, _)| library == *krate)
        })?;
        let indexed = self.crates.package(package);
        let at = indexed.modules.iter().position(|declared| {
            declared
                .path
                .iter()
                .map(String::as_str)
                .eq(module.iter().copied())
        })?;
        let item = indexed.modules[at]
            .items
            .iter()
            .position(|item| item.name == *name && kind(&item.kind))?;
        Some(ItemId {
            module: ModuleId {
                package,
                module: at,
            },
            item,
        })
    }

    /// A plan of each trait object a reached signature of a package the
    /// walk reads names at fixed arguments (D1121.6): a `dyn Operation`
    /// at its trait's default `T = ()`, with each method it can call
    /// through the object, by `dyn#Trait::name`.
    fn dyn_plans(&self) -> Vec<Instanced> {
        let mut plans = BTreeMap::<(ItemId, Vec<Type>), ()>::new();
        for node in &self.reached {
            let (module, file, bytes) = match *node {
                Node::Item(item) => {
                    let package = self.crates.package(item.module.package);
                    let module = &package.modules[item.module.module];
                    let declared = &module.items[item.item];
                    if declared.kind != Kind::Fn {
                        continue;
                    }
                    (
                        item.module,
                        module.file.clone(),
                        declared.bytes.start..declared.signature,
                    )
                }
                Node::Member(impl_, index) => {
                    let package = self.crates.package(impl_.module.package);
                    let module = &package.modules[impl_.module.module];
                    let member = &module.impls[impl_.impl_].members[index];
                    (
                        impl_.module,
                        module.file.clone(),
                        member.bytes.start..member.signature,
                    )
                }
                Node::Provided(item, index) => {
                    let package = self.crates.package(item.module.package);
                    let module = &package.modules[item.module.module];
                    let member = &module.items[item.item].members[index];
                    (
                        item.module,
                        module.file.clone(),
                        member.bytes.start..member.signature,
                    )
                }
                Node::Impl(_) | Node::Header(_) => continue,
            };
            if !self.reads(module.package) {
                continue;
            }
            let Some(text) = self.crates.text(module.package, &file) else {
                continue;
            };
            let Some(written_) = text.get(bytes) else {
                continue;
            };
            let tokens = polyglot::placed(written_);
            for (at, (token, _)) in tokens.iter().enumerate() {
                if !matches!(token, Token::Ident("dyn", _)) {
                    continue;
                }
                let end = path_end(&tokens, at + 1);
                let Written::Path(segments, arguments) = written(written_, &tokens[at + 1..end])
                else {
                    continue;
                };
                if let Some(plan) = self.trait_at(module, &segments, &arguments) {
                    plans.insert(plan, ());
                }
            }
        }
        plans
            .into_keys()
            .filter_map(|(trait_item, arguments)| self.dyn_plan(trait_item, &arguments))
            .collect()
    }

    /// The trait `segments` names in `module`, at `arguments` and its own
    /// defaults for the rest, when every one is fixed.
    fn trait_at(
        &self,
        module: ModuleId,
        segments: &[String],
        arguments: &[Written],
    ) -> Option<(ItemId, Vec<Type>)> {
        let Some(Resolved::Item(item)) = self.crates.resolve(
            module,
            segments,
            crate::crate_source::index::package::Namespace::Type,
        ) else {
            return None;
        };
        let package = self.crates.package(item.module.package);
        let declared = &package.modules[item.module.module].items[item.item];
        if declared.kind != Kind::Trait || !self.reads(item.module.package) {
            return None;
        }
        let mut fixed = arguments
            .iter()
            .map(|argument| self.resolved(module, argument, DEPTH))
            .collect::<Option<Vec<_>>>()?;
        if fixed.len() < declared.parameters.len() {
            let own = self.defaulted(item)?;
            fixed.extend(own.into_iter().skip(fixed.len()));
        }
        (fixed.len() == declared.parameters.len()).then_some((item, fixed))
    }

    /// The plan of `trait_item`'s object at `arguments`: each method with
    /// a receiver and no parameters of its own that doesn't need `Self:
    /// Sized`.
    fn dyn_plan(&self, trait_item: ItemId, arguments: &[Type]) -> Option<Instanced> {
        let package = self.crates.package(trait_item.module.package);
        let module = &package.modules[trait_item.module.module];
        let declared = &module.items[trait_item.item];
        let text = self.crates.text(trait_item.module.package, &module.file)?;
        let key = format!("{DYN}{}", declared.name);
        let members = declared
            .members
            .iter()
            .filter(|member| member.kind == Kind::Fn && !member.generic)
            .filter(|member| {
                text.get(member.bytes.start..member.signature)
                    .is_some_and(|signature| {
                        let receiver = signature
                            .split_once('(')
                            .map(|(_, rest)| rest.trim_start())
                            .is_some_and(|rest| {
                                rest.starts_with("&self")
                                    || rest.starts_with("&mut self")
                                    || rest.starts_with("self")
                                    || rest.starts_with("&'")
                            });
                        receiver && !signature.contains("Self: Sized")
                    })
            })
            .map(|member| format!("{key}::{}", member.name))
            .collect::<BTreeSet<_>>();
        if members.is_empty() {
            return None;
        }
        Some(Instanced {
            package: trait_item.module.package,
            module: self.crates.canonical(trait_item).module,
            impl_: key,
            arguments: declared
                .parameters
                .iter()
                .cloned()
                .zip(arguments.iter().map(|ty| self.canonical_type(ty)))
                .collect(),
            members,
            generic: BTreeMap::new(),
            provided: BTreeMap::new(),
        })
    }

    /// The fixed types `item` names: its parameters' defaults, and its
    /// value when it is an alias with no parameters.
    fn fixed_by(&self, item: ItemId) -> Vec<Type> {
        let package = self.crates.package(item.module.package);
        let module = &package.modules[item.module.module];
        let declared = &module.items[item.item];
        if !matches!(
            declared.kind,
            Kind::Struct | Kind::Enum | Kind::Union | Kind::Trait | Kind::Type | Kind::Fn
        ) {
            return Vec::new();
        }
        let Some(text) = self.crates.text(item.module.package, &module.file) else {
            return Vec::new();
        };
        let Some(written) = text.get(declared.bytes.start..declared.signature) else {
            return Vec::new();
        };
        let tokens = polyglot::placed(written);
        let Some((defaults, value)) = declaration(written, &tokens, &declared.name) else {
            return Vec::new();
        };
        let mut fixed = defaults
            .iter()
            .filter_map(|default| self.resolved(item.module, default, DEPTH))
            .collect::<Vec<_>>();
        if declared.kind == Kind::Type
            && declared.parameters.is_empty()
            && let Some(value) = value
            && let Some(value) = self.resolved(item.module, &value, DEPTH)
        {
            fixed.push(value);
        }
        // A type whose every parameter has a default is at those defaults
        // when it is named alone, as `Rectangle` is `Rectangle<f32>`.
        if matches!(declared.kind, Kind::Struct | Kind::Enum | Kind::Union)
            && !declared.parameters.is_empty()
            && let Some(own) = self.defaulted(item)
        {
            fixed.push(Type::Item(item, own));
        }
        fixed
    }

    /// The type a recorded row's `argument` fixes, read from its caller's
    /// crate root at `root`. rustc writes every item by its full path from
    /// a crate, so a bare name that is no primitive is the caller's own
    /// parameter, which fixes none, even where the root has an item of
    /// that name: lyon_path's `FromPolyline::<Iter>::new` in its impl over
    /// `Iter` is no call at its root's `Iter`.
    fn recorded(&self, root: ModuleId, argument: &str) -> Option<Type> {
        let tokens = polyglot::placed(argument);
        let written = written(argument, &tokens);
        if written.names_parameter() {
            return None;
        }
        self.resolved(root, &written, DEPTH)
    }

    /// `written`, read in `module`, when every argument it holds is
    /// fixed, through at most `depth` aliases.
    fn resolved(&self, module: ModuleId, written: &Written, depth: usize) -> Option<Type> {
        let Written::Path(segments, arguments) = written else {
            return None;
        };
        if let [only] = &segments[..]
            && arguments.is_empty()
            && (PRIMITIVES.contains(&only.as_str()) || only == UNIT)
        {
            return Some(Type::Primitive(only.clone()));
        }
        let Some(Resolved::Item(item)) = self
            .crates
            .resolve(
                module,
                segments,
                crate::crate_source::index::package::Namespace::Type,
            )
            .or_else(|| self.through_loader(module.package, segments))
        else {
            return self.std_resolved(module, segments, arguments, depth);
        };
        let package = self.crates.package(item.module.package);
        let declared = &package.modules[item.module.module].items[item.item];
        match declared.kind {
            Kind::Type if declared.parameters.is_empty() && arguments.is_empty() => {
                let depth = depth.checked_sub(1)?;
                let value = self.alias_value(item)?;
                self.resolved(item.module, &value, depth)
            }
            Kind::Struct | Kind::Enum | Kind::Union => {
                let mut fixed = arguments
                    .iter()
                    .map(|argument| self.resolved(module, argument, depth))
                    .collect::<Option<Vec<_>>>()?;
                if fixed.len() < declared.parameters.len() {
                    let own = self.defaulted(item)?;
                    fixed.extend(own.into_iter().skip(fixed.len()));
                }
                (fixed.len() == declared.parameters.len()).then_some(Type::Item(item, fixed))
            }
            _ => None,
        }
    }

    /// What `segments`, a path a recorded call writes in the package
    /// `package`, names where rustc writes a crate the package reaches
    /// only through its dependencies: by the crate that loaded it, then
    /// the crate's own name, which names no item there, as iced_widget's
    /// record writes `iced_renderer::iced_core::Background` and
    /// iced_renderer reaches iced_core through iced_graphics. The crate
    /// is the one of that name among the loader's dependencies, nearest
    /// first.
    fn through_loader(&self, package: usize, segments: &[String]) -> Option<Resolved> {
        let [loader, name, rest @ ..] = segments else {
            return None;
        };
        if rest.is_empty() {
            return None;
        }
        let graph = self.crates.graph();
        let loader = graph.dependency_named(package, loader)?;
        let mut seen = BTreeSet::from([loader]);
        let mut next = std::collections::VecDeque::from([loader]);
        while let Some(at) = next.pop_front() {
            for (_, dependency) in graph.dependencies_of(at) {
                if !seen.insert(dependency) {
                    continue;
                }
                if graph
                    .library(dependency)
                    .is_some_and(|(library, _)| library == name)
                {
                    return self
                        .crates
                        .resolve(
                            self.crates.root_of(dependency),
                            rest,
                            crate::crate_source::index::package::Namespace::Type,
                        )
                        .or_else(|| self.through_loader(dependency, rest));
                }
                next.push_back(dependency);
            }
        }
        None
    }

    /// The written value of the alias `item`.
    fn alias_value(&self, item: ItemId) -> Option<Written> {
        let package = self.crates.package(item.module.package);
        let module = &package.modules[item.module.module];
        let declared = &module.items[item.item];
        let text = self.crates.text(item.module.package, &module.file)?;
        let written = text.get(declared.bytes.start..declared.signature)?;
        let tokens = polyglot::placed(written);
        declaration(written, &tokens, &declared.name)?.1
    }

    /// The type `item`'s own parameters' defaults, each fixed, when every
    /// one has one.
    fn defaulted(&self, item: ItemId) -> Option<Vec<Type>> {
        let package = self.crates.package(item.module.package);
        let module = &package.modules[item.module.module];
        let declared = &module.items[item.item];
        let text = self.crates.text(item.module.package, &module.file)?;
        let written = text.get(declared.bytes.start..declared.signature)?;
        let tokens = polyglot::placed(written);
        let list = parameter_list(written, &tokens, &declared.name)?;
        let types = list
            .into_iter()
            .filter(|parameter| !parameter.lifetime)
            .map(|parameter| {
                let default = parameter.default?;
                self.resolved(item.module, &default, DEPTH)
            })
            .collect::<Option<Vec<_>>>()?;
        (types.len() == declared.parameters.len()).then_some(types)
    }

    /// The members of `impl_`, an impl of `item`, at the instance
    /// `arguments`, when its header's arguments take them: each of its
    /// parameters a written argument of its self type, and each other
    /// written argument the instance's.
    fn joined(&self, impl_: ImplId, item: ItemId, arguments: &[Type]) -> Option<Instanced> {
        let package = self.crates.package(impl_.module.package);
        let module = &package.modules[impl_.module.module];
        let block = &module.impls[impl_.impl_];
        let header = self.crates.header(impl_)?;
        // A trait impl joins when its trait is the graph's and reached, or
        // a std trait's, as `From<(T, T)>`; a destructor is never called
        // (E0040).
        if let Some(trait_item) = header.trait_item
            && !self.traits.contains(&trait_item)
        {
            return None;
        }
        if block
            .trait_path
            .as_ref()
            .and_then(|path| path.last())
            .is_some_and(|last| last == "Drop")
        {
            return None;
        }
        let text = self.crates.text(impl_.module.package, &module.file)?;
        let written = text.get(block.header.clone())?;
        let tokens = polyglot::placed(written);
        let (lifetimes, written_self) = impl_self(written, &tokens)?;
        if lifetimes {
            return None;
        }
        let Written::Path(_, written_arguments) = written_self else {
            return None;
        };
        // A self type written with fewer arguments takes its own defaults
        // for the rest, as `impl Size` is `impl Size<f32>`.
        if written_arguments.len() > arguments.len() {
            return None;
        }
        if written_arguments.len() < arguments.len() {
            let own = self.defaulted(item)?;
            if own.get(written_arguments.len()..) != arguments.get(written_arguments.len()..) {
                return None;
            }
        }
        let mut taken = BTreeMap::<String, Type>::new();
        for (written, fixed) in written_arguments.iter().zip(arguments) {
            match written {
                Written::Path(segments, inner)
                    if inner.is_empty()
                        && segments.len() == 1
                        && block.parameters.contains(&segments[0]) =>
                {
                    if taken
                        .insert(segments[0].clone(), fixed.clone())
                        .is_some_and(|known| known != *fixed)
                    {
                        return None;
                    }
                }
                written => {
                    if self.resolved(impl_.module, written, DEPTH).as_ref() != Some(fixed) {
                        return None;
                    }
                }
            }
        }
        if block
            .parameters
            .iter()
            .any(|parameter| !taken.contains_key(parameter))
        {
            return None;
        }
        let inherent = block.trait_path.is_none();
        let members = block
            .members
            .iter()
            .filter(|member| matches!(member.kind, Kind::Fn | Kind::Const) && !member.generic)
            .filter(|member| {
                !inherent
                    || self.called.contains(&member.name)
                    || self.wanted.contains(&(item, member.name.clone()))
            })
            .map(|member| self.crates.member_canonical(impl_, &member.name).name)
            .collect::<BTreeSet<_>>();
        let generic = header
            .trait_item
            .map(|trait_item| self.generic_members(impl_, trait_item))
            .unwrap_or_default();
        let impl_name = members
            .first()
            .or_else(|| generic.keys().next())?
            .split_once("::")?
            .0
            .to_owned();
        let canonical = self.crates.member_canonical(impl_, "impl");
        Some(Instanced {
            package: impl_.module.package,
            module: canonical.module,
            impl_: impl_name,
            arguments: taken
                .into_iter()
                .map(|(parameter, ty)| (parameter, self.canonical_type(&ty)))
                .collect(),
            members,
            generic,
            provided: BTreeMap::new(),
        })
    }

    /// Each generic method of `impl_`, an impl of `trait_item`, at each
    /// set of its own arguments a recorded call of the trait's method
    /// fixes (D1131.2): the call's arguments after `Self` and the trait's
    /// own, each read from its crate's root. A call that gives one a
    /// caller's parameter or a program's type fixes none.
    fn generic_members(
        &self,
        impl_: ImplId,
        trait_item: ItemId,
    ) -> BTreeMap<String, BTreeSet<Vec<Fixed>>> {
        let mut generic = BTreeMap::<String, BTreeSet<Vec<Fixed>>>::new();
        let Some(typed) = self.typed.as_ref() else {
            return generic;
        };
        let Some(trait_path) = self.def_path(trait_item) else {
            return generic;
        };
        let package = self.crates.package(trait_item.module.package);
        let own = package.modules[trait_item.module.module].items[trait_item.item]
            .parameters
            .len();
        let block = &self.crates.package(impl_.module.package).modules[impl_.module.module].impls
            [impl_.impl_];
        for member in block
            .members
            .iter()
            .filter(|member| member.kind == Kind::Fn && member.generic)
        {
            let Some(calls) = typed.get(&format!("{trait_path}::{}", member.name)) else {
                continue;
            };
            for (caller, arguments) in calls {
                let root = self.crates.root_of(*caller);
                let fixed = arguments
                    .iter()
                    .filter(|argument| !argument.starts_with('\''))
                    .skip(1 + own)
                    .map(|argument| {
                        self.recorded(root, argument)
                            .map(|ty| self.canonical_type(&ty))
                    })
                    .collect::<Option<Vec<_>>>();
                if let Some(fixed) = fixed.filter(|fixed| !fixed.is_empty()) {
                    generic
                        .entry(self.crates.member_canonical(impl_, &member.name).name)
                        .or_default()
                        .insert(fixed);
                }
            }
        }
        generic
    }

    /// The path rustc's `def_path_str` names `item` by: its crate's
    /// library name, its module and its name.
    fn def_path(&self, item: ItemId) -> Option<String> {
        let (library, _) = self.crates.graph().library(item.module.package)?;
        let canonical = self.crates.canonical(item);
        Some(
            std::iter::once(library)
                .chain(canonical.module.iter().map(String::as_str))
                .chain(std::iter::once(canonical.name.as_str()))
                .collect::<Vec<_>>()
                .join("::"),
        )
    }

    /// The type of std's crates `segments` names in `module`, at
    /// `arguments` read there: a path through `std`, `core` or `alloc`, or
    /// a name std's prelude gives every module, as `String`. Its path is
    /// the shortest stable one through `std`, as rustc writes it.
    fn std_resolved(
        &self,
        module: ModuleId,
        segments: &[String],
        arguments: &[Written],
        depth: usize,
    ) -> Option<Type> {
        let written = segments.join("::");
        let found = match segments {
            [only] => rawr_runtime::std_table::path(
                &format!("std::prelude::v1::{only}"),
                rawr_runtime::std_table::Namespace::Type,
            ),
            [root, ..] if matches!(root.as_str(), "std" | "core" | "alloc") => {
                rawr_runtime::std_table::path(&written, rawr_runtime::std_table::Namespace::Type)
            }
            _ => None,
        }?;
        if !matches!(found.kind, "struct" | "enum" | "union") {
            return None;
        }
        let path = rawr_runtime::std_table::public_path(found.definition)?;
        let fixed = arguments
            .iter()
            .map(|argument| self.resolved(module, argument, depth))
            .collect::<Option<Vec<_>>>()?;
        Some(Type::Std(path.to_owned(), fixed))
    }

    fn canonical_type(&self, ty: &Type) -> Fixed {
        match ty {
            Type::Primitive(name) => Fixed::Primitive(name.clone()),
            Type::Std(path, arguments) => Fixed::Std(
                path.clone(),
                arguments
                    .iter()
                    .map(|argument| self.canonical_type(argument))
                    .collect(),
            ),
            Type::Item(item, arguments) => Fixed::Item(
                self.crates.canonical(*item),
                arguments
                    .iter()
                    .map(|argument| self.canonical_type(argument))
                    .collect(),
            ),
        }
    }
}

/// Into `instances`, `ty` when it is a generic type at its arguments, and
/// each such type among its arguments.
fn collect(ty: &Type, instances: &mut BTreeSet<(ItemId, Vec<Type>)>) {
    if let Type::Std(_, arguments) = ty {
        for argument in arguments {
            collect(argument, instances);
        }
        return;
    }
    if let Type::Item(item, arguments) = ty
        && !arguments.is_empty()
    {
        for argument in arguments {
            collect(argument, instances);
        }
        instances.insert((*item, arguments.clone()));
    }
}

/// One parameter of a generic list.
struct Parameter {
    lifetime: bool,
    default: Option<Written>,
}

/// The parameters of the generic list after the declaration of `name` in
/// `text`, whose tokens are `tokens`. `None` when it has none.
fn parameter_list(text: &str, tokens: &[(Token<'_>, usize)], name: &str) -> Option<Vec<Parameter>> {
    let at = tokens
        .iter()
        .position(|(token, _)| matches!(token, Token::Ident(found, _) if *found == name))?;
    if tokens.get(at + 1).map(|(token, _)| *token) != Some(Token::Punct(b'<')) {
        return None;
    }
    let (ranges, _) = arguments(tokens, at + 1)?;
    Some(
        ranges
            .into_iter()
            .map(|range| {
                let parameter = &tokens[range];
                let lifetime = parameter
                    .first()
                    .is_some_and(|(_, at)| lifetime_at(text, *at));
                let default = parameter
                    .iter()
                    .position(|(token, _)| *token == Token::Punct(b'='))
                    .map(|equals| written(text, &parameter[equals + 1..]));
                Parameter { lifetime, default }
            })
            .collect(),
    )
}

/// The defaults of the generic list of the declaration of `name`, and its
/// value when it is an alias (`type Name = Value;`).
fn declaration(
    text: &str,
    tokens: &[(Token<'_>, usize)],
    name: &str,
) -> Option<(Vec<Written>, Option<Written>)> {
    let at = tokens
        .iter()
        .position(|(token, _)| matches!(token, Token::Ident(found, _) if *found == name))?;
    let defaults = parameter_list(text, tokens, name)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|parameter| parameter.default)
        .collect();
    let alias = tokens[..at]
        .iter()
        .any(|(token, _)| matches!(token, Token::Ident("type", _)));
    let value = alias
        .then(|| {
            let equals = tokens[at..]
                .iter()
                .enumerate()
                .scan(0_isize, |depth, (index, (token, _))| {
                    match token {
                        Token::Punct(b'<') => *depth += 1,
                        Token::Punct(b'>') => *depth -= 1,
                        _ => {}
                    }
                    Some((index, *depth, *token))
                })
                .find(|(_, depth, token)| *depth == 0 && *token == Token::Punct(b'='))?
                .0;
            let rest = &tokens[at + equals + 1..];
            let end = rest
                .iter()
                .position(|(token, _)| *token == Token::Punct(b';'))
                .unwrap_or(rest.len());
            Some(written(text, &rest[..end]))
        })
        .flatten();
    Some((defaults, value))
}

/// Whether an impl header has a lifetime parameter, and its self type.
/// `text` and `tokens` are the header's, from its first attribute.
fn impl_self(text: &str, tokens: &[(Token<'_>, usize)]) -> Option<(bool, Written)> {
    let at = tokens
        .iter()
        .position(|(token, _)| matches!(token, Token::Ident("impl", _)))?;
    let mut rest = at + 1;
    let mut lifetimes = false;
    if tokens.get(rest).map(|(token, _)| *token) == Some(Token::Punct(b'<')) {
        let (ranges, close) = arguments(tokens, rest)?;
        lifetimes = ranges.iter().any(|range| {
            tokens
                .get(range.start)
                .is_some_and(|(_, at)| lifetime_at(text, *at))
        });
        rest = close + 1;
    }
    let mut end = tokens.len();
    let mut depth = 0_isize;
    let mut start = rest;
    for (index, (token, _)) in tokens.iter().enumerate().skip(rest) {
        match token {
            Token::Punct(b'<' | b'(' | b'[') => depth += 1,
            Token::Punct(b'>' | b')' | b']') => depth -= 1,
            Token::Ident("for", _) if depth == 0 => start = index + 1,
            Token::Ident("where", _) if depth == 0 => {
                end = index;
                break;
            }
            Token::Punct(b'{') if depth == 0 => {
                end = index;
                break;
            }
            _ => {}
        }
    }
    Some((lifetimes, written(text, &tokens[start..end])))
}

/// A recorded call of a trait's member: the trait, when it is one of the
/// graph's, its path as rustc writes it, its name, and the member's name.
#[derive(Clone, Copy)]
struct Called<'p> {
    trait_item: Option<ItemId>,
    trait_path: &'p str,
    trait_name: &'p str,
    member: &'p str,
}

/// The trait an impl's header `text`, whose tokens are `tokens`, writes,
/// with its arguments: `PartialOrd<LevelFilter>` of `impl
/// PartialOrd<LevelFilter> for Level`. `None` for an inherent impl.
fn impl_trait(text: &str, tokens: &[(Token<'_>, usize)]) -> Option<Written> {
    let at = tokens
        .iter()
        .position(|(token, _)| matches!(token, Token::Ident("impl", _)))?;
    let mut start = at + 1;
    if tokens.get(start).map(|(token, _)| *token) == Some(Token::Punct(b'<')) {
        let (_, close) = arguments(tokens, start)?;
        start = close + 1;
    }
    let mut depth = 0_isize;
    for (index, (token, _)) in tokens.iter().enumerate().skip(start) {
        match token {
            Token::Punct(b'<' | b'(' | b'[') => depth += 1,
            Token::Punct(b'>' | b')' | b']') => depth -= 1,
            Token::Ident("for", _) if depth == 0 => {
                return Some(written(text, &tokens[start..index]));
            }
            Token::Ident("where", _) | Token::Punct(b'{') if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// The ranges of a generic list's entries, which opens at `open`, and the
/// index of its closing `>`.
fn arguments(
    tokens: &[(Token<'_>, usize)],
    open: usize,
) -> Option<(Vec<std::ops::Range<usize>>, usize)> {
    let mut depth = 0_usize;
    let mut ranges = Vec::new();
    let mut start = open + 1;
    for index in open..tokens.len() {
        let arrow = index > 0 && tokens[index - 1].0 == Token::Punct(b'-');
        match tokens[index].0 {
            Token::Punct(b'<' | b'(' | b'[') => depth += 1,
            Token::Punct(b'>') if arrow => {}
            Token::Punct(b'>' | b')' | b']') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    if start < index {
                        ranges.push(start..index);
                    }
                    return Some((ranges, index));
                }
            }
            Token::Punct(b',') if depth == 1 => {
                ranges.push(start..index);
                start = index + 1;
            }
            _ => {}
        }
    }
    None
}

/// The index past the path that starts at `from`: its segments, each
/// with its generic list.
fn path_end(tokens: &[(Token<'_>, usize)], from: usize) -> usize {
    let mut index = from;
    if tokens.get(index).map(|(token, _)| *token) == Some(Token::Punct(b':')) {
        index += 2;
    }
    while let Some((Token::Ident(..), _)) = tokens.get(index) {
        index += 1;
        if tokens.get(index).map(|(token, _)| *token) == Some(Token::Punct(b'<')) {
            match arguments(tokens, index) {
                Some((_, close)) => index = close + 1,
                None => return index,
            }
        }
        match (tokens.get(index), tokens.get(index + 1)) {
            (Some((Token::Punct(b':'), _)), Some((Token::Punct(b':'), _))) => index += 2,
            _ => break,
        }
    }
    index
}

/// Whether the identifier at byte `at` of `text` is a lifetime's.
fn lifetime_at(text: &str, at: usize) -> bool {
    at.checked_sub(1)
        .is_some_and(|before| text.as_bytes()[before] == b'\'')
}

/// The type `tokens` write, all of them.
fn written(text: &str, tokens: &[(Token<'_>, usize)]) -> Written {
    if let [(Token::Punct(b'('), _), (Token::Punct(b')'), _)] = tokens {
        return Written::Path(vec![UNIT.to_owned()], Vec::new());
    }
    let mut segments = Vec::new();
    let mut index = 0;
    if tokens.first().map(|(token, _)| *token) == Some(Token::Punct(b':')) {
        segments.push(String::new());
        index = 2;
    }
    let mut arguments_ = Vec::new();
    while let Some((token, at)) = tokens.get(index) {
        let Token::Ident(name, _) = token else {
            return Written::Other;
        };
        if lifetime_at(text, *at) || matches!(*name, "dyn" | "impl" | "fn" | "mut") {
            return Written::Other;
        }
        segments.push((*name).to_owned());
        index += 1;
        if tokens.get(index).map(|(token, _)| *token) == Some(Token::Punct(b'<')) {
            let Some((ranges, close)) = arguments(tokens, index) else {
                return Written::Other;
            };
            arguments_.clear();
            for range in ranges {
                let entry = &tokens[range];
                if entry.first().is_some_and(|(_, at)| lifetime_at(text, *at)) {
                    continue;
                }
                match written(text, entry) {
                    Written::Other => return Written::Other,
                    path => arguments_.push(path),
                }
            }
            index = close + 1;
        }
        match (tokens.get(index), tokens.get(index + 1)) {
            (None, _) => break,
            (Some((Token::Punct(b':'), _)), Some((Token::Punct(b':'), _))) => index += 2,
            _ => return Written::Other,
        }
    }
    if segments.iter().all(String::is_empty) {
        return Written::Other;
    }
    Written::Path(segments, arguments_)
}

#[cfg(test)]
mod tests {
    use super::{written, Written};
    use rawr_resolve::project::polyglot;

    /// A written type is read as a path with its arguments, its lifetimes
    /// left out, and a reference or a trait object is no path.
    #[test]
    fn a_written_type_is_a_path_with_its_arguments() {
        let text = "crate::fallback::Renderer<'a, iced_wgpu::Renderer, Vec<f32>>";
        let Written::Path(segments, arguments) = written(text, &polyglot::placed(text)) else {
            panic!("no path");
        };
        assert_eq!(segments, ["crate", "fallback", "Renderer"]);
        assert_eq!(arguments.len(), 2);
        for other in ["&'a T", "dyn Fn()", "(A, B)", "Box<dyn Fn()>"] {
            assert!(
                matches!(written(other, &polyglot::placed(other)), Written::Other),
                "{other}"
            );
        }
    }

    /// A recorded row writes every item by its full path, so a bare name
    /// that is no primitive, at any depth, is its caller's parameter, as
    /// lyon_path's `Iter` of `impl<Iter> FromPolyline<Iter>` is, though its
    /// root has an `Iter` of its own.
    #[test]
    fn a_recorded_bare_name_is_a_callers_parameter() {
        for parameter in ["Iter", "std::vec::Vec<T>", "crate::Pair<u8, Iter>"] {
            assert!(
                written(parameter, &polyglot::placed(parameter)).names_parameter(),
                "{parameter}"
            );
        }
        for fixed in ["u8", "()", "crate::path::Iter<'_>", "std::vec::Vec<f32>"] {
            assert!(
                !written(fixed, &polyglot::placed(fixed)).names_parameter(),
                "{fixed}"
            );
        }
    }

    /// A recorded call on an opaque value with no generic argument but its
    /// `Self` plans that member for the opaque type (D1131.3); one with
    /// arguments of its own, or on a value of a named type, plans none.
    #[test]
    fn a_call_on_an_opaque_receiver_plans_its_member() {
        let opaque = "impl std::iter::Iterator<Item = (Layout, &Tree)>";
        let at = "iced_core::layout::{impl#0}::iter::{opaque#0}@src/layout.rs:65:10";
        let text = format!(
            "draw@a\tcore::iter::traits::iterator::Iterator::next@b\t{opaque}\t&mut {opaque}\t{at}\n\
             draw@a\tcore::iter::traits::iterator::Iterator::zip@b\t{opaque}, U\t{opaque}\t{at}\n\
             draw@a\tcore::iter::traits::iterator::Iterator::next@b\tstd::vec::IntoIter<u8>\t&mut std::vec::IntoIter<u8>\t\n"
        );
        let mut opaques = super::Opaques::new();
        super::opaque_receivers(&text, &mut opaques);
        let planned = opaques
            .get("iced_core::layout::{impl#0}::iter::{opaque#0}")
            .unwrap_or_else(|| panic!("{opaques:?}"));
        assert_eq!(planned.iter().collect::<Vec<_>>(), ["next"], "{opaques:?}");
        assert_eq!(opaques.len(), 1, "{opaques:?}");
    }
}
