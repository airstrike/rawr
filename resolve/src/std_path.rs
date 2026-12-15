//! std, core and alloc paths as rustc resolves them, from the std table
//! (`rawr_runtime::std_table`, D711 step 1).
//!
//! A path into std resolves when std has it, through every re-export and
//! glob, and is refused in rustc's words when it doesn't (E0432, E0433,
//! E0425) or names an unstable item (E0658). An item std has and rawr
//! can't run yet fails where it is used, with "rawr doesn't run `X` yet"
//! (D712.1).

use super::Error;
use rawr_runtime::std_table::{self, Missing, Namespace, Resolved, Stability};
use rawr_runtime::types::never;
use rawr_runtime::{ImmutableString, Span};
use std::collections::HashMap;
use std::sync::OnceLock;

/// The edition whose prelude a program sees.
pub const EDITION: &str = "2024";

/// The std types rawr represents with its own, by definition, and rawr's
/// name for each: D711's binding table for types. A std type that isn't
/// here resolves, and is "not yet" where it is used.
const TYPES: &[(&str, &str)] = &[
    ("core::option::Option", "Option"),
    ("core::result::Result", "Result"),
    ("alloc::vec::Vec", "Vec"),
    ("alloc::boxed::Box", "Box"),
    ("alloc::string::String", "String"),
    ("alloc::rcs::rc::Rc", "Rc"),
    ("alloc::rcs::arc::Arc", "Arc"),
    ("alloc::rcs::rc::Weak", "Weak"),
    ("alloc::rcs::arc::Weak", "SyncWeak"),
    ("std::collections::hash::map::HashMap", "HashMap"),
    ("std::collections::hash::set::HashSet", "HashSet"),
    ("alloc::collections::btree::map::BTreeMap", "BTreeMap"),
    ("alloc::collections::btree::set::BTreeSet", "BTreeSet"),
    ("core::cmp::Reverse", "Reverse"),
    ("alloc::borrow::Cow", "Cow"),
    ("core::cmp::Ordering", "Ordering"),
    ("core::cell::RefCell", "RefCell"),
    ("core::cell::Cell", "Cell"),
    ("core::ops::range::RangeInclusive", "RangeInclusive"),
    ("core::ops::range::Range", "Range"),
    ("core::ops::range::RangeFrom", "RangeFrom"),
    ("core::ops::range::RangeTo", "RangeTo"),
    ("core::ops::range::RangeToInclusive", "RangeToInclusive"),
    ("core::ops::range::RangeFull", "RangeFull"),
    ("core::marker::PhantomData", "PhantomData"),
    ("core::time::Duration", "Duration"),
    ("std::time::Instant", "Instant"),
    ("core::num::error::ParseIntError", "ParseIntError"),
    ("core::num::float_parse::ParseFloatError", "ParseFloatError"),
    ("core::str::error::ParseBoolError", "ParseBoolError"),
    ("core::char::convert::ParseCharError", "ParseCharError"),
    ("alloc::string::FromUtf8Error", "FromUtf8Error"),
    ("core::num::error::TryFromIntError", "TryFromIntError"),
    ("alloc::collections::vec_deque::VecDeque", "VecDeque"),
    // A `Formatter` is Rawr's `String`, and `fmt::Result` its `Result`.
    ("core::fmt::Formatter", "String"),
    ("core::fmt::Result", "Result"),
];

/// What a std iterator struct's `Item` is, of its type arguments.
#[derive(Clone, Copy, Debug)]
pub enum Item {
    /// The argument at this index: `T` of `vec::IntoIter<T>`.
    Argument(usize),
    /// A shared reference to the argument at this index: `&'a T` of
    /// `slice::Iter<'a, T>`.
    Borrowed(usize),
    /// A mutable reference to the argument at this index: `&'a mut T` of
    /// `slice::IterMut<'a, T>`.
    Mutable(usize),
    /// The first two arguments as a pair, borrowed when `borrowed`:
    /// `(&'a K, &'a V)` of `btree_map::Iter<'a, K, V>`, `(K, V)` of
    /// `btree_map::IntoIter<K, V>`.
    Entry { borrowed: bool },
    /// The position and the `Item` of the iterator at this index:
    /// `(usize, I::Item)` of `Enumerate<I>`.
    Enumerated(usize),
    /// `char`, of `str::Chars<'a>`.
    Char,
    /// The `Item` of the iterator at this index: `I::Item` of
    /// `Peekable<I>`.
    Inner(usize),
}

/// std's iterator structs rawr holds as its iterator value, by definition,
/// each with its `Item` (D711's binding for them, #760). An adapter whose
/// item a closure gives (`Map<I, F>`) isn't here.
const ITERATORS: &[(&str, Item)] = &[
    ("alloc::vec::into_iter::IntoIter", Item::Argument(0)),
    (
        "alloc::collections::vec_deque::into_iter::IntoIter",
        Item::Argument(0),
    ),
    ("core::slice::iter::Iter", Item::Borrowed(0)),
    ("core::slice::iter::IterMut", Item::Mutable(0)),
    ("alloc::vec::drain::Drain", Item::Argument(0)),
    (
        "alloc::collections::btree::map::Iter",
        Item::Entry { borrowed: true },
    ),
    (
        "alloc::collections::btree::map::Range",
        Item::Entry { borrowed: true },
    ),
    (
        "alloc::collections::btree::map::IntoIter",
        Item::Entry { borrowed: false },
    ),
    (
        "core::iter::adapters::enumerate::Enumerate",
        Item::Enumerated(0),
    ),
    ("core::str::iter::Chars", Item::Char),
    (PEEKABLE, Item::Inner(0)),
    ("core::iter::adapters::rev::Rev", Item::Inner(0)),
    ("core::iter::adapters::skip::Skip", Item::Inner(0)),
    ("core::iter::adapters::take::Take", Item::Inner(0)),
    ("core::iter::adapters::step_by::StepBy", Item::Inner(0)),
    ("core::iter::adapters::fuse::Fuse", Item::Inner(0)),
    ("core::iter::adapters::cycle::Cycle", Item::Inner(0)),
];

/// std's `Peekable`, whose value has `peek`.
pub const PEEKABLE: &str = "core::iter::adapters::peekable::Peekable";

/// The std iterator struct `resolved` names, with its `Item`: `None` for
/// any other path.
pub fn iterator(resolved: Resolved) -> Option<(&'static str, Item)> {
    let Resolved::Path(path) = resolved else {
        return None;
    };
    ITERATORS
        .iter()
        .find(|(definition, _)| *definition == path.definition)
        .copied()
}

/// The std iterator struct the std path `path` names, with its `Item`:
/// `None` for any other path.
pub fn iterator_at(path: &str) -> Option<(&'static str, Item)> {
    let segments = std_segments(path)?;
    iterator(std_table::resolve(&segments, Namespace::Type).ok()?)
}

/// The std definition rawr's builtin type `name` is, as `alloc::vec::Vec`
/// for `Vec`.
fn definition_of(name: &str) -> Option<&'static str> {
    TYPES
        .iter()
        .find(|(_, rawr)| *rawr == name)
        .map(|(definition, _)| *definition)
}

/// The key std's impls file gives rawr's builtin type `name`: a
/// primitive's own name, else the std definition it stands for
/// (`alloc::string::String` for `String`).
pub fn builtin_key(name: &str) -> Option<&'static str> {
    const PRIMITIVES: [&str; 5] = ["bool", "char", "i64", "i128", "f64"];
    PRIMITIVES
        .into_iter()
        .find(|primitive| *primitive == name)
        .or_else(|| definition_of(name))
}

/// The name a std type Rawr represents goes by, which Rawr's spellings
/// read: `BTreeMap` for `alloc::collections::BTreeMap`. `std::fmt`'s
/// `Formatter` and `Result` keep their paths, which Rawr reads as such.
pub fn spelling(resolved: Resolved) -> Option<&'static str> {
    let Resolved::Path(path) = resolved else {
        return None;
    };
    (path.is_type()
        && !path.definition.starts_with("core::fmt::")
        && TYPES.iter().any(|(known, _)| *known == path.definition))
    .then(|| {
        path.definition
            .rsplit("::")
            .next()
            .unwrap_or(path.definition)
    })
}

/// The path the std spelling helpers read (`crate::std_canonical`)
/// for the std path `path` to a type Rawr represents, written through any
/// of std's modules: `std::collections::HashMap` for
/// `std::collections::hash_map::HashMap`.
pub fn canonical(path: &str) -> Option<&'static str> {
    let segments = std_segments(path)?;
    let resolved = std_table::resolve(&segments, Namespace::Type).ok()?;
    spelling(resolved).and_then(crate::std_canonical)
}

/// The type arity a path to rawr's builtin `name` may write, from std's
/// declaration: its parameters with no default, and every one stable Rust
/// may name. `HashMap` is `(2, 3)`: `K`, `V` and `S = RandomState`.
pub fn arity(name: &str) -> Option<(usize, usize)> {
    std_table::item(definition_of(name)?).map(|item| item.type_arity())
}

/// rustc's E0107 for `actual` type arguments of rawr's builtin `name`,
/// when std's declaration takes fewer or more, its unstable parameters
/// counted: `Vec<T, A>` takes at most 2. `None` when it takes `actual`.
pub fn wrong_arity(name: &str, actual: usize, reference: Span) -> Option<Error> {
    let item = std_table::item(definition_of(name)?)?;
    let parameters = item
        .generics()
        .filter(|parameter| parameter.kind == std_table::ParameterKind::Type)
        .collect::<Vec<_>>();
    let required = parameters
        .iter()
        .filter(|parameter| parameter.default.is_none())
        .count();
    let total = parameters.len();
    let (bound, expected, named) = if actual < required {
        let bound = if required < total { "at least " } else { "" };
        (bound, required, required)
    } else if actual > total {
        let bound = if required < total { "at most " } else { "" };
        (bound, total, total)
    } else {
        return None;
    };
    let plural = |count: usize, noun: &str| {
        if count == 1 {
            format!("{count} {noun}")
        } else {
            format!("{count} {noun}s")
        }
    };
    let kind = item.kind;
    let message = if actual == 0 {
        format!("missing generics for {kind} `{name}`")
    } else {
        let supplied = if actual == 1 { "was" } else { "were" };
        format!(
            "{kind} takes {bound}{} but {} {supplied} supplied",
            plural(expected, "generic argument"),
            plural(actual, "generic argument"),
        )
    };
    let names = parameters[..named]
        .iter()
        .map(|parameter| format!("`{}`", parameter.name))
        .collect::<Vec<_>>()
        .join(", ");
    Some(Error::StdPath {
        code: "E0107",
        message: message.into(),
        label: Some(format!("expected {bound}{}", plural(expected, "generic argument")).into()),
        note: Some(
            format!(
                "{kind} defined here, with {bound}{}: {names}",
                plural(expected, "generic parameter")
            )
            .into(),
        ),
        reference,
    })
}

/// rustc's E0658 for a type argument at `index` of rawr's builtin `name`
/// that fills an unstable parameter, as `Vec`'s second fills `A`
/// (`allocator_api`).
pub fn unstable_argument(name: &str, index: usize, reference: Span) -> Option<Error> {
    let parameter = std_table::item(definition_of(name)?)?
        .generics()
        .filter(|parameter| parameter.kind == std_table::ParameterKind::Type)
        .nth(index)?;
    unstable(parameter.stability, reference)
}

/// rustc's E0658 for naming an item with `stability`, when it is unstable.
pub fn unstable(stability: Stability, reference: Span) -> Option<Error> {
    let Stability::Unstable {
        feature,
        issue,
        reason,
    } = stability
    else {
        return None;
    };
    let message = match reason {
        Some(reason) => format!("use of unstable library feature `{feature}`: {reason}"),
        None => format!("use of unstable library feature `{feature}`"),
    };
    Some(Error::StdPath {
        code: "E0658",
        message: message.into(),
        label: None,
        note: issue.map(|issue| {
            format!(
                "see issue #{issue} <https://github.com/rust-lang/rust/issues/{issue}> for more information"
            )
            .into()
        }),
        reference,
    })
}

/// rustc's E0658 for the never type `!` written where only a function's
/// output may name it on stable Rust: a `let`'s type, a parameter's, a
/// field's or a type argument.
pub fn experimental_never(reference: Span) -> Error {
    Error::StdPath {
        code: never::CODE,
        message: never::MESSAGE.into(),
        label: None,
        note: Some(never::NOTE.into()),
        reference,
    }
}

/// The segments of `path` when it is a path into std, core or alloc the
/// table covers.
fn std_segments(path: &str) -> Option<Vec<&str>> {
    let segments = path.split("::").collect::<Vec<_>>();
    (segments
        .first()
        .is_some_and(|root| std_table::is_root(root))
        && !std_table::target_specific(path))
    .then_some(segments)
}

/// A `use` of `path`. `Ok(None)` when it isn't a path into std, core or
/// alloc the table covers; else what it names, or rustc's E0432 (std has
/// no such path) or E0658 (an unstable item).
pub fn import(path: &str, reference: Span) -> Result<Option<Resolved>, Error> {
    resolve_import(path, reference, true)
}

/// A `use` group's prefix `path`, which names the module its members are
/// in: as `import`, but std's miss of its last segment is a module's.
pub fn import_prefix(path: &str, reference: Span) -> Result<Option<Resolved>, Error> {
    resolve_import(path, reference, false)
}

/// A `use` of `path`, the whole import's path when `leaf`.
fn resolve_import(path: &str, reference: Span, leaf: bool) -> Result<Option<Resolved>, Error> {
    let Some(segments) = std_segments(path) else {
        return Ok(None);
    };
    // `use std;` and `use std::{..}` name the crate.
    if segments.len() == 1 {
        return Ok(std_table::any(path).map(Resolved::Path));
    }
    match std_table::resolve(&segments, Namespace::Type) {
        Ok(resolved) => match unstable(resolved.stability(), reference) {
            Some(error) => Err(error),
            None => Ok(Some(resolved)),
        },
        Err(missing) => Err(unresolved_import(&missing, reference, leaf)),
    }
}

/// rustc's E0432 for a `use` std doesn't have, the whole import's when
/// `leaf`. rustc names the module from its crate's root: `fs`,
/// `collections::hash_map`, or `std` for the root itself.
fn unresolved_import(missing: &Missing, reference: Span, leaf: bool) -> Error {
    let parent = match &missing.found[..] {
        [root] => root.clone(),
        found => found.get(1..).unwrap_or_default().join("::"),
    };
    let mut through = missing.found.clone();
    through.push(missing.segment.clone());
    // A whole import's miss is marked where its `use` writes the segment
    // (`whole_import`): its last, an item the module lacks, or a module
    // missing on the way.
    if leaf {
        return Error::UnknownImport {
            path: through.join("::").into(),
            reference,
            missing: if missing.last {
                super::Unresolved::Item {
                    module: parent.into(),
                    segment: reference,
                }
            } else {
                super::Unresolved::Module(parent.into())
            },
        };
    }
    Error::StdPath {
        code: "E0432",
        message: format!("unresolved import `{}`", through.join("::")).into(),
        label: Some(format!("could not find `{}` in `{parent}`", missing.segment).into()),
        note: None,
        reference,
    }
}

/// A path into std written in a type or an expression, as
/// `core::time::Instant` or `std::thread::sleep`: what it names, `None`
/// when it isn't one the table covers, or rustc's error for it (E0433
/// through a module std doesn't have, E0425 for an item it doesn't have,
/// E0405 for a trait, E0658 for an unstable one). `kind` is what the use
/// reads its last segment as: `type`, `trait`, `function` or `value`.
pub fn check(
    path: &str,
    namespace: Namespace,
    kind: &str,
    reference: Span,
) -> Result<Option<Resolved>, Error> {
    let Some(segments) = std_segments(path) else {
        return Ok(None);
    };
    if segments.len() < 2 {
        return Ok(None);
    }
    match std_table::resolve(&segments, namespace) {
        Ok(resolved) => match unstable(resolved.stability(), reference) {
            Some(error) => Err(error),
            None => Ok(Some(resolved)),
        },
        Err(missing) if missing.last => {
            let module = missing.found.join("::");
            Err(Error::StdPath {
                code: if kind == "trait" { "E0405" } else { "E0425" },
                message: format!(
                    "cannot find {kind} `{}` in module `{module}`",
                    missing.segment
                )
                .into(),
                label: Some(format!("not found in `{module}`").into()),
                note: None,
                reference,
            })
        }
        Err(missing) => {
            let parent = missing.found.last().map_or("", String::as_str);
            Err(Error::StdPath {
                code: "E0433",
                message: format!("cannot find `{}` in `{parent}`", missing.segment).into(),
                label: Some(format!("could not find `{}` in `{parent}`", missing.segment).into()),
                note: None,
                reference: segment_span(path, reference, missing.found.len()).unwrap_or(reference),
            })
        }
    }
}

/// The span of `path`'s segment at `index`, where `reference` is `path`
/// written on one line with no blanks, as rustc marks the segment a path
/// stops resolving at: `None` where it is written another way.
fn segment_span(path: &str, reference: Span, index: usize) -> Option<Span> {
    let advance = |mut position: rawr_runtime::Position, count: usize| {
        for _ in 0..count {
            position.advance();
        }
        position
    };
    if advance(reference.start(), path.chars().count()) != reference.end() {
        return None;
    }
    let segment = path.split("::").nth(index)?;
    let before = path
        .split("::")
        .take(index)
        .map(|segment| segment.chars().count() + 2)
        .sum();
    let start = advance(reference.start(), before);
    Some(Span::new(start, advance(start, segment.chars().count())))
}

/// The names `use module::*;` binds when `module` is a std module: every
/// public name of it stable Rust may name, in every namespace. `None` for
/// another path.
pub fn glob(module: &str) -> Option<Vec<ImmutableString>> {
    // A module of std's target-specific surface, which the portable table
    // leaves out (D717.1), as glam's `use core::arch::aarch64::*;`: its
    // glob binds no name rawr reads, and a path through it misses on its
    // own, where the glob failed though no crate's demand could give it
    // (#2698).
    if module.split("::").next().is_some_and(std_table::is_root)
        && std_table::target_specific(module)
    {
        return Some(Vec::new());
    }
    std_segments(module)?;
    if !std_table::is_module(module) {
        return None;
    }
    let mut names = std_table::children(module)
        .filter(|child| child.stability == Stability::Stable)
        .map(|child| ImmutableString::from(&child.path[module.len() + 2..]))
        .collect::<Vec<_>>();
    names.dedup();
    Some(names)
}

/// The std type or module a `use` that binds `qualified` brings in: the
/// path, which a path through the name stands for (`mpsc::Sender` after
/// `use std::sync::mpsc;` is `std::sync::mpsc::Sender`).
pub fn bound_type(qualified: &str) -> Option<ImmutableString> {
    // A std module the std facade holds (`rawr_std::sync::mpsc`) stands
    // for its std path.
    if let Some(rest) = qualified
        .strip_prefix(rawr_runtime::std_facade::ROOT)
        .and_then(|rest| rest.strip_prefix("::"))
    {
        let module = format!("std::{rest}");
        return std_table::is_module(&module).then(|| module.into());
    }
    let segments = std_segments(qualified)?;
    if std_table::is_module(qualified) {
        return Some(qualified.into());
    }
    match std_table::resolve(&segments, Namespace::Type).ok()? {
        Resolved::Path(path) if path.is_type() => Some(qualified.into()),
        _ => None,
    }
}

/// rawr's error for a use of the std path `path`, which it resolves but
/// can't run yet, or E0658 for an unstable one. `written` is the path as
/// the program names it. `None` when std has no such item.
pub fn not_yet(path: &str, written: &str, namespace: Namespace, reference: Span) -> Option<Error> {
    let segments = std_segments(path)?;
    if segments.len() < 2 {
        return None;
    }
    let resolved = std_table::resolve(&segments, namespace).ok()?;
    if let Some(error) = unstable(resolved.stability(), reference) {
        return Some(error);
    }
    // A module is no value or type of its own, a macro is no value or type
    // either (its use without `!` is E0423, see `is_macro`), and a member
    // the table doesn't list may be no member at all.
    if matches!(resolved, Resolved::Path(path) if path.kind == "mod")
        || matches!(resolved, Resolved::Path(path)
            if path.kind == "macro" && namespace != Namespace::Macro)
        || matches!(resolved, Resolved::Member { member: None, .. })
    {
        return None;
    }
    Some(Error::NotYet {
        path: written.into(),
        reference,
    })
}

/// Whether `std`, which a `use` binds to `name`, is std's module of the
/// primitive type `name`, as `core::isize` of `use core::isize;`. rustc
/// reads such a name in a type as the primitive, so `Option<isize>`
/// beside that `use` is `Option` of the primitive.
pub fn primitive_module(name: &str, std: &str) -> bool {
    const PRIMITIVES: [&str; 17] = [
        "bool", "char", "str", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32",
        "u64", "u128", "usize", "f32", "f64",
    ];
    PRIMITIVES.contains(&name)
        && std.rsplit("::").next() == Some(name)
        && std_segments(std).is_some()
        && std_table::is_module(std)
}

/// Whether `member`, after the name `name` a `use` binds to `std`, is the
/// primitive's: its own item, which rustc's legacy module repeats (`MAX`
/// of `isize::MAX` after `use core::isize;`), or one the module lacks,
/// which rustc then reads as the primitive's, as iced_widget's `f32::
/// from(height)` after `use std::f32;`.
pub fn primitive_member(name: &str, std: &str, member: &str) -> bool {
    let in_module = format!("{std}::{member}");
    primitive_module(name, std)
        && (std_table::item(&format!("{name}::{member}")).is_some()
            || std_table::path(&in_module, Namespace::Value).is_none()
                && std_table::path(&in_module, Namespace::Type).is_none())
}

/// Whether the std path `path` names a macro, as `std::prelude::rust_2024::print`.
pub fn is_macro(path: &str) -> bool {
    std_segments(path).is_some() && std_table::path(path, Namespace::Macro).is_some()
}

/// The std path a name the program writes stands for, through the `use`
/// that binds its first segment (`binding`), or std's prelude: `Mutex` after
/// `use std::sync::Mutex;` is `std::sync::Mutex`.
pub fn qualified(name: &str, binding: Option<&str>) -> Option<String> {
    let (first, rest) = match name.split_once("::") {
        Some((first, rest)) => (first, Some(rest)),
        None => (name, None),
    };
    // A primitive's name bound to std's module of that name reads as the
    // primitive, alone or before one of the primitive's own items:
    // `isize` and `isize::MAX` after `use core::isize;`.
    if let Some(binding) = binding
        && rest.is_none_or(|rest| primitive_member(first, binding, rest))
        && primitive_module(first, binding)
    {
        return None;
    }
    let base = match binding {
        Some(binding) => binding.to_owned(),
        None if std_table::is_root(first) && rest.is_some() => first.to_owned(),
        None if rest.is_none() => (*prelude_names().get(first)?).to_owned(),
        None => return None,
    };
    Some(match rest {
        Some(rest) => format!("{base}::{rest}"),
        None => base,
    })
}

/// Each name std's prelude of [`EDITION`] binds, with the first of its
/// paths that ends in it, read once: a name the program writes alone looks
/// it up for each use.
fn prelude_names() -> &'static HashMap<&'static str, &'static str> {
    static NAMES: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names = HashMap::new();
        for found in std_table::prelude(EDITION) {
            if let Some(name) = found.path.rsplit("::").next() {
                names.entry(name).or_insert(found.path);
            }
        }
        names
    })
}

/// The std trait a bound or an impl names by its path, as
/// `std::fmt::Display` or `fmt::Debug` (after `use std::fmt;`): the name it
/// is known by at the path's last segment, when it is a stable std trait
/// (D711 step 2): `std::io::Write` of `io::Write` beside `fmt::Write`.
pub fn trait_path(
    segments: &[rawr_runtime::item::type_ref::Segment],
) -> Option<rawr_runtime::item::Name> {
    let [prefix @ .., last] = segments else {
        return None;
    };
    if prefix.is_empty() || prefix.iter().any(|module| !module.arguments.is_empty()) {
        return None;
    }
    let written = segments
        .iter()
        .map(|segment| segment.name.text.as_str())
        .collect::<Vec<_>>();
    super::std_trait::by_path(&written).map(|definition| rawr_runtime::item::Name {
        text: super::std_trait::known(definition).into(),
        span: last.name.span,
    })
}
