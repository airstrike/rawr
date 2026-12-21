//! How a message names a std type, as rustc's trimmed paths do: by its
//! name alone where no other type the program sees has that name, else by
//! its std path. rustc writes `Vec`, `Option` and `RangeTo` bare, but
//! `std::ops::Range`, since core also has `core::range::Range`, and
//! `std::rc::Weak`, beside `std::sync::Weak`.

use super::models::Models;
use rawr_resolve::Program;
use rawr_runtime::std_table;
use rawr_runtime::ImmutableString;
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

/// Whether rustc writes a std type named `name` by its name alone: no
/// other type of std's crates has the name, nor any type or trait of the
/// program, nor any name the program reads through a glob import of a std
/// module (`glob_names`).
pub(super) fn unique(name: &str, models: &Models) -> bool {
    std_table::sole_type(name).is_some()
        && !models
            .by_definition
            .values()
            .any(|nominal| nominal.name() == name)
        && !models.traits.contains_key(name)
        && !models.glob_names.contains(name)
}

/// How a message names the std type defined at `definition`
/// (`core::ops::range::Range`): by its name alone where it is `unique`,
/// else by its shortest public std path, `std::ops::Range`.
pub(super) fn std_name(definition: &'static str, models: &Models) -> Cow<'static, str> {
    let name = definition.rsplit("::").next().unwrap_or(definition);
    if unique(name, models) {
        return Cow::Borrowed(name);
    }
    Cow::Borrowed(public_path(definition).unwrap_or(name))
}

/// The type at the facade path `path`, when it is one of Rawr's std's, as
/// rustc names std's own: by its name alone where it is `unique`, else by
/// its std path, as `std::fmt::Alignment` is beside `std::mem::Alignment`,
/// and `std::path::PathBuf` beside the program's own `PathBuf`. `None` for
/// any other type. A type std's alias names is named as the type it
/// names, as rustc names an `AtomicUsize` `Atomic<usize>`.
pub(super) fn std_type_name(path: &str, models: &Models) -> Option<String> {
    let rest = path
        .strip_prefix(rawr_runtime::std_facade::ROOT)?
        .strip_prefix("::")?;
    let std = format!("std::{rest}");
    let (std, arguments) = match std_table::aliased(&std) {
        Some(target) => target.split_at(target.find('<').unwrap_or(target.len())),
        None => (std.as_str(), ""),
    };
    let name = std.rsplit("::").next().unwrap_or(std);
    Some(if unique(name, models) {
        format!("{name}{arguments}")
    } else {
        format!("{std}{arguments}")
    })
}

/// How a message names the trait a bound names `name` by, as rustc's
/// trimmed paths do: a std trait the program knows by its last segment
/// (`Error`, `Read`) by that name where it is `unique`, else by its std
/// path, `std::error::Error` beside `fmt::Error` and `std::io::Read`
/// beside `Shutdown::Read`. The program's own trait, a std trait known by
/// its path already, and `Display`, which each message spells
/// `std::fmt::Display` itself, keep `name`.
pub(super) fn trait_name(name: ImmutableString, models: &Models) -> ImmutableString {
    let program = models
        .traits
        .get(&name)
        .is_some_and(|(_, declared)| declared.std.is_none());
    // `unique` of a std trait, which the program's traits hold too.
    let unique = std_table::sole_type(&name).is_some()
        && !models
            .by_definition
            .values()
            .any(|nominal| nominal.name() == name)
        && !models.glob_names.contains(&name);
    if name.contains("::") || name == "Display" || program || unique {
        return name;
    }
    match rawr_resolve::std_trait::anywhere(&name).and_then(public_path) {
        Some(path) => path.into(),
        None => name,
    }
}

/// The std type defined at `definition` as rustc's E0599 names it where no
/// method of the name is found on any of the type's instances: with its
/// definition's parameters, defaults and all, `std::ops::Range<Idx>`,
/// `HashMap<K, V, S, A>`, `std::slice::Iter<'a, T>`.
pub(super) fn declared(definition: &'static str, models: &Models) -> String {
    let name = std_name(definition, models);
    let Some(item) = std_table::item(definition) else {
        return name.into_owned();
    };
    let parameters: Vec<String> = item
        .generics()
        .map(|parameter| match parameter.kind {
            std_table::ParameterKind::Lifetime => format!("'{}", parameter.name),
            _ => parameter.name.to_owned(),
        })
        .collect();
    if parameters.is_empty() {
        return name.into_owned();
    }
    format!("{name}<{}>", parameters.join(", "))
}

/// The std type defined at `definition` as rustc names a value of it whose
/// parameters are all lifetimes, each elided: `Chars<'_>`. `None` for one
/// with a type or const parameter, whose arguments a value has.
pub(super) fn elided(definition: &'static str, models: &Models) -> Option<String> {
    let item = std_table::item(definition)?;
    let mut lifetimes = 0;
    for parameter in item.generics() {
        if parameter.kind != std_table::ParameterKind::Lifetime {
            return None;
        }
        lifetimes += 1;
    }
    let name = std_name(definition, models);
    if lifetimes == 0 {
        return Some(name.into_owned());
    }
    Some(format!("{name}<{}>", vec!["'_"; lifetimes].join(", ")))
}

/// The shortest stable public std path of `definition`, read once per
/// definition: rustc's visible path of a std type.
fn public_path(definition: &'static str) -> Option<&'static str> {
    use std::collections::HashMap;
    use std::sync::{LazyLock, PoisonError, RwLock};
    type Paths = HashMap<&'static str, Option<&'static str>>;
    static PATHS: LazyLock<RwLock<Paths>> = LazyLock::new(RwLock::default);
    // Each write inserts one whole entry, so a panic elsewhere leaves the
    // table whole.
    let known = PATHS.read().unwrap_or_else(PoisonError::into_inner);
    if let Some(path) = known.get(definition) {
        return *path;
    }
    drop(known);
    let path = std_table::public_path(definition);
    PATHS
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(definition, path);
    path
}

/// The names of std's modules a source's glob imports bring in that the
/// source writes, which rustc never writes a std type by alone (its
/// `glob_map`): `RangeTo`, where a program with `use std::ops::*;` writes
/// `RangeTo`. A name the source never writes, as `RangeTo` of `..1`, is
/// read through no import. What a text the last call read writes of the
/// names its globs bring in is read from what that call found: each round
/// of a save builds the models again over the same texts (D1152.2).
pub(super) fn glob_names(program: &Program) -> BTreeSet<ImmutableString> {
    thread_local! {
        /// The names each text the last call read writes, by the text and
        /// the names its globs bring in.
        static FOUND: std::cell::RefCell<HashMap<Globbed, Box<[ImmutableString]>>> =
            std::cell::RefCell::default();
    }
    FOUND.with_borrow_mut(|found| {
        let mut kept = HashMap::with_capacity(found.len());
        let mut names = BTreeSet::new();
        for (source, imports) in program.lexical() {
            let globbed = imports
                .iter()
                .filter_map(|used| match &used.tree {
                    rawr_runtime::item::UseTree::Glob { prefix, .. } => {
                        let segments: Vec<&str> = prefix
                            .segments
                            .iter()
                            .map(|segment| segment.name.text.as_str())
                            .collect();
                        rawr_resolve::std_path::glob(&segments.join("::"))
                    }
                    _ => None,
                })
                .flatten()
                .collect::<Box<[_]>>();
            if globbed.is_empty() {
                continue;
            }
            let key = Globbed {
                text: Box::from(program.source().text_at(*source)),
                names: globbed,
            };
            let written = match found.remove_entry(&key) {
                Some((key, written)) => kept.entry(key).or_insert(written),
                None => {
                    let words: BTreeSet<&str> = key
                        .text
                        .split(|character: char| !(character.is_alphanumeric() || character == '_'))
                        .collect();
                    let written = key
                        .names
                        .iter()
                        .filter(|name| words.contains(name.as_str()))
                        .cloned()
                        .collect();
                    kept.entry(key).or_insert(written)
                }
            };
            names.extend(written.iter().cloned());
        }
        *found = kept;
        names
    })
}

/// A source's text and the names its glob imports of std's modules bring
/// in (`glob_names`).
#[derive(Eq, Hash, PartialEq)]
struct Globbed {
    text: Box<str>,
    names: Box<[ImmutableString]>,
}
