//! The forwarders of a crate module's concrete items that its crate's
//! visibility keeps from other crates (D1120.3): `pub fn`s of the module's
//! generated child `__rawr` (`crate_source::canonical`) that call each
//! one where rustc lets them be called. A child module sees its parent's
//! private items, so the crate's own visibility stays as written. A
//! function is forwarded under its own name, an inherent method as
//! `Type__method`, a private field as its shared and mutable accessors, a
//! struct with a private field as its literal and as one literal per field
//! that takes the others from a base (`crate_source::field`, `literal`,
//! `updated`), and a private static as a static of its name that lends
//! it, `&'static T`, which the importer reads as the place of the crate's
//! one static.
//!
//! A value of a private type crosses as its wrapper: the child declares
//! `#[repr(transparent)] pub struct T(super::T);` under the type's name
//! for each private type a forwarder takes or gives, and the forwarder
//! converts at `T`, `&T` and `&mut T`. The wrapper's methods are the
//! type's own, each calling the type's. The crate's own code only ever
//! sees its own type, and a forwarder that holds the type any other way
//! is left out.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use super::{attribute_close, closing, first, ident, public, raw, split, top_colon, Bound, Owner};
use rawr_resolve::project::polyglot::{self, ModuleItem, Token};

mod minted;
mod placed;

pub(in crate::crate_source) use placed::places;

/// The private types of a module that a forwarder may take or give as
/// their wrappers, and those the forwarders written so far do.
struct Private<'t> {
    /// The module's concrete private structs and enums, by name, each with
    /// its `cfg`s, which its wrapper holds too. One with lifetime
    /// parameters has no wrapper a forwarder can spell.
    types: BTreeMap<&'t str, String>,
    /// Those a forwarder takes or gives, each wrapped.
    wrapped: BTreeSet<String>,
    /// The wrapper's methods of each private type, its own methods'.
    methods: BTreeMap<String, String>,
    /// Each type name the module declares more than once, under `cfg`s
    /// that choose one, as pulldown-cmark's `struct LookupTable` beside
    /// `type LookupTable = [bool; 256]`: a copy every configuration shares
    /// can't spell its value, so no forwarder takes or gives one.
    unsettled: BTreeSet<&'t str>,
}

/// How a forwarder's value of a private type crosses as its wrapper.
#[derive(Clone, Copy)]
enum Crossing {
    Owned,
    Shared,
    Mutable,
}

impl<'t> Private<'t> {
    /// The concrete private structs and enums among `items`.
    fn of(text: &str, tokens: &[(Token<'_>, usize)], items: &[ModuleItem<'t>]) -> Self {
        let types = items
            .iter()
            .filter(|item| matches!(item.keyword, "struct" | "enum") && !item.generic)
            .filter(|item| !public(tokens, item))
            .filter(|item| {
                !tokens[item.header.clone()]
                    .iter()
                    .any(|(token, _)| *token == Token::Punct(b'<'))
            })
            .filter_map(|item| {
                let name = item.name.filter(|name| !raw(name))?;
                Some((name, cfgs(text, tokens, item)))
            })
            .collect();
        let mut declared = BTreeSet::new();
        let unsettled = items
            .iter()
            .filter(|item| matches!(item.keyword, "struct" | "enum" | "union" | "type"))
            .filter_map(|item| item.name)
            .filter(|name| !declared.insert(*name))
            .collect();
        Self {
            types,
            wrapped: BTreeSet::new(),
            methods: BTreeMap::new(),
            unsettled,
        }
    }

    /// How a value of the type `ty`, as the child spells it, crosses: as
    /// itself (`Some(None)`), or as the wrapper of the private type it is
    /// or borrows. `None` when it holds a private type any other way.
    fn crossing<'a>(&self, ty: &'a str) -> Option<Option<(Crossing, &'a str)>> {
        let ty = ty.trim();
        let (crossing, rest) = match ty.strip_prefix('&') {
            Some(rest) => {
                let rest = rest.trim_start();
                // A lifetime, as `&'a T`.
                let rest = match rest.strip_prefix('\'') {
                    Some(lifetime) => lifetime
                        .trim_start_matches(|character: char| {
                            character.is_alphanumeric() || character == '_'
                        })
                        .trim_start(),
                    None => rest,
                };
                match rest.strip_prefix("mut ") {
                    Some(rest) => (Crossing::Mutable, rest.trim()),
                    None => (Crossing::Shared, rest.trim()),
                }
            }
            None => (Crossing::Owned, ty),
        };
        if ty
            .split(|character: char| !(character.is_alphanumeric() || character == '_'))
            .any(|word| self.unsettled.contains(word))
        {
            return None;
        }
        if self.types.contains_key(rest) {
            return Some(Some((crossing, rest)));
        }
        let names_one = ty
            .split(|character: char| !(character.is_alphanumeric() || character == '_'))
            .any(|word| self.types.contains_key(word));
        (!names_one).then_some(None)
    }

    /// Whether `written`, a type or a bound, names one of the private
    /// types a forwarder takes or gives as its wrapper.
    fn names_one(&self, written: &str) -> bool {
        written
            .split(|character: char| !(character.is_alphanumeric() || character == '_'))
            .any(|word| self.types.contains_key(word) || self.unsettled.contains(word))
    }

    /// `argument`, of the type `ty` the forwarder takes, as the crate's
    /// own code takes it, its private type unwrapped. `None` when it
    /// can't cross.
    fn argument(&mut self, argument: &str, ty: &str) -> Option<String> {
        Some(match self.crossing(ty)? {
            None => argument.to_owned(),
            Some((crossing, name)) => {
                self.wrapped.insert(name.to_owned());
                match crossing {
                    Crossing::Owned => format!("{argument}.0"),
                    Crossing::Shared => format!("&{argument}.0"),
                    Crossing::Mutable => format!("&mut {argument}.0"),
                }
            }
        })
    }

    /// `value`, of the type `ty` the forwarder gives, as the forwarder
    /// gives it, its private type wrapped. `None` when it can't cross.
    fn output(&mut self, value: &str, ty: &str) -> Option<String> {
        Some(match self.crossing(ty)? {
            None => value.to_owned(),
            Some((crossing, name)) => {
                self.wrapped.insert(name.to_owned());
                match crossing {
                    Crossing::Owned => format!("{name}({value})"),
                    Crossing::Shared => format!("{name}::__rawr_of({value})"),
                    Crossing::Mutable => format!("{name}::__rawr_of_mut({value})"),
                }
            }
        })
    }

    /// The wrapper of each private type a forwarder takes or gives, with
    /// its methods.
    fn wrappers(&self, written: &mut String) {
        for name in &self.wrapped {
            let cfgs = self.types.get(name.as_str()).map_or("", String::as_str);
            let _ = write!(
                written,
                "{cfgs}#[repr(transparent)]\npub struct {name}(super::{name});\n\
                 {cfgs}impl {name} {{\n\
                 fn __rawr_of(value: &super::{name}) -> &Self {{ unsafe {{ &*(value as *const super::{name} as *const Self) }} }}\n\
                 fn __rawr_of_mut(value: &mut super::{name}) -> &mut Self {{ unsafe {{ &mut *(value as *mut super::{name} as *mut Self) }} }}\n\
                 {}}}\n",
                self.methods.get(name).map_or("", String::as_str)
            );
        }
    }
}

/// The forwarders of the module items `tokens` holds, a module's text or
/// an inline module's body, each with its item's `cfg`s, its paths
/// written from the generated child it is in, and the wrappers of the
/// private types they take or give.
pub(in crate::crate_source) fn forwarders(text: &str, tokens: &[(Token<'_>, usize)]) -> String {
    let items = polyglot::module_items(text, tokens);
    let bound = Bound::new(text, tokens, &items);
    let mut private = Private::of(text, tokens, &items);
    let interpreted = crate::crate_source::private::Touches::of(tokens, &items);
    let interpreted = interpreted.interpreted();
    let mut written = String::new();
    for item in &items {
        // A function that gives an `impl Trait` is called through its
        // plan (D1131.3), not forwarded.
        let cfgs = cfgs(text, tokens, item);
        identity(&mut written, &private, text, tokens, item, &cfgs);
        // A generic struct's private fields, over its parameters, which
        // the runner binds at each instance a recorded touch names
        // (`bound::TOUCH`, D1157.2).
        if let ("struct", Some(name), true) = (item.keyword, item.name, item.generic)
            && !raw(name)
        {
            fields(&mut written, &mut private, text, tokens, item, &cfgs);
        }
        if item.generic || item.keyword == "fn" && super::returns_opaque(tokens, item) {
            continue;
        }
        let public = public(tokens, item);
        match (item.keyword, item.name) {
            ("fn", Some(name)) if !public && !raw(name) => {
                if let Some(binding) = bound.binding(tokens, item, None) {
                    forward(
                        &mut written,
                        &mut private,
                        &cfgs,
                        &super::spelled(name),
                        &binding,
                        &format!("super::{}", super::spelled(name)),
                    );
                }
            }
            // An unnamed `const _` is no item a path names.
            ("const", Some(name)) if !public && !raw(name) && name != "_" => {
                if let Some(ty) = constant_type(text, tokens, item)
                    && let Some(None) = private.crossing(&deeper(&ty))
                {
                    let _ = writeln!(
                        written,
                        "{cfgs}pub const {name}: {ty} = super::{name};",
                        ty = deeper(&ty)
                    );
                }
            }
            ("static", Some(name)) if !public && !raw(name) && name != "mut" => {
                if let Some(ty) = constant_type(text, tokens, item) {
                    let ty = deeper(&ty);
                    let lent = match private.crossing(&ty) {
                        Some(None) => format!("&super::{name}"),
                        Some(Some((Crossing::Owned, wrapped))) => {
                            private.wrapped.insert(wrapped.to_owned());
                            format!(
                                "unsafe {{ &*(&super::{name} as *const super::{wrapped} as *const {wrapped}) }}"
                            )
                        }
                        _ => continue,
                    };
                    let _ = writeln!(written, "{cfgs}pub static {name}: &'static {ty} = {lent};");
                }
            }
            ("struct", Some(name)) if !raw(name) => {
                fields(&mut written, &mut private, text, tokens, item, &cfgs);
            }
            // A private enum native code holds, which its module's
            // from-source code builds and reads through its wrapper; one
            // only that code holds runs from source as itself (D1143.1).
            ("enum", Some(name))
                if !raw(name)
                    && private.types.contains_key(name)
                    && !interpreted.contains(name) =>
            {
                let drops = items.iter().any(|other| {
                    other.keyword == "impl"
                        && bound
                            .impl_owner(tokens, other)
                            .is_some_and(|owner| owner.drops() && owner.ty.trim() == name)
                });
                variants(&mut written, &mut private, text, tokens, item, &cfgs, drops);
            }
            ("impl", _) => {
                if let Some(owner) = bound.impl_owner(tokens, item) {
                    methods(
                        &mut written,
                        &mut private,
                        &bound,
                        tokens,
                        item,
                        &owner,
                        &cfgs,
                    );
                }
            }
            _ => {}
        }
    }
    private.wrappers(&mut written);
    written
}

/// The forwarder that gives the real `TypeId` of `item` when it is a
/// struct, enum or union, public or private: the floor's export of its id,
/// which a body run from source reads as the type's own, so its id is the
/// one native code has (D1191.2). A generic one's is generic over its
/// parameters, with their bounds and its `where` clause, and the runner
/// binds it at each instance an identity site names
/// (`bound::IDENTITY`). A type with a lifetime parameter has none, nor
/// does a name the module declares more than once.
fn identity(
    written: &mut String,
    private: &Private<'_>,
    text: &str,
    tokens: &[(Token<'_>, usize)],
    item: &ModuleItem<'_>,
    cfgs: &str,
) {
    let (Some(name), "struct" | "enum" | "union") = (item.name, item.keyword) else {
        return;
    };
    if raw(name) || private.unsettled.contains(name) {
        return;
    }
    // A bound that names a private type names its wrapper in the child
    // (`fields`), which no bound means.
    let Some(generics) = Generics::of(text, tokens, item).filter(|generics| {
        !generics.lifetimes
            && !generics
                .declared
                .iter()
                .copied()
                .chain(generics.predicates)
                .any(|written| private.names_one(written))
    }) else {
        return;
    };
    let forwarder = rawr_lower::type_id_of(name);
    if generics.names.is_empty() {
        let _ = writeln!(
            written,
            "{cfgs}pub fn {forwarder}() -> ::core::any::TypeId {{ ::core::any::TypeId::of::<super::{name}>() }}",
        );
        return;
    }
    let ty = format!("super::{name}<{}>", generics.names.join(", "));
    let predicates = generics
        .predicates
        .map(|predicates| format!("{predicates}, "))
        .unwrap_or_default();
    let _ = writeln!(
        written,
        "{cfgs}pub fn {forwarder}<{}>() -> ::core::any::TypeId where {predicates}{ty}: 'static {{ ::core::any::TypeId::of::<{ty}>() }}",
        generics.declared.join(", "),
    );
}

/// A type's parameters as a function over it declares them: each with its
/// bounds and without its default, and its `where` clause's predicates.
struct Generics<'t> {
    /// Each parameter as declared, `'a`, `P: Paragraph` or `const N:
    /// usize`.
    declared: Vec<&'t str>,
    /// Each parameter's name, in order, a lifetime's with its quote.
    names: Vec<&'t str>,
    /// The `where` clause's predicates, when it has one.
    predicates: Option<&'t str>,
    /// Whether a parameter is a lifetime, which no `TypeId` names.
    lifetimes: bool,
}

impl<'t> Generics<'t> {
    /// The generics of the struct, enum or union `item` of `text`.
    fn of(text: &'t str, tokens: &[(Token<'_>, usize)], item: &ModuleItem<'_>) -> Option<Self> {
        let header = &tokens[item.header.clone()];
        let mut declared = Vec::new();
        let mut names = Vec::new();
        let mut lifetimes = false;
        let mut after = item.header.start;
        if let Some((Token::Punct(b'<'), _)) = header.first() {
            let close = closing(header, 0, b'<', b'>')?;
            for part in split(header, 1, close) {
                // A lifetime's quote is no token of its own: the parameter
                // starts at it.
                let start = text[..part.start]
                    .trim_end()
                    .strip_suffix('\'')
                    .map_or(part.start, str::len);
                lifetimes |= text[start..].starts_with('\'');
                let written = without_default(text[start..part.end].trim());
                let bare = written.strip_prefix("const ").unwrap_or(written);
                let end = bare
                    .find(|character: char| character == ':' || character.is_whitespace())
                    .unwrap_or(bare.len());
                declared.push(written);
                names.push(&bare[..end]);
            }
            after = item.header.start + close + 1;
        }
        // The `where` clause, before the body's `{` or the item's `;`: a
        // tuple struct's follows its fields.
        let mut depth = 0_usize;
        let mut predicates = None;
        for at in after..item.end {
            match tokens[at].0 {
                Token::Punct(b'(' | b'[') => depth += 1,
                Token::Punct(b')' | b']') => depth = depth.saturating_sub(1),
                Token::Punct(b'{') if depth == 0 => break,
                Token::Ident("where", _) if depth == 0 => {
                    let start = tokens.get(at + 1)?.1;
                    let end = (at + 1..=item.end)
                        .find(|end| matches!(tokens[*end].0, Token::Punct(b'{' | b';')))
                        .map_or(text.len(), |end| tokens[end].1);
                    let written = text[start..end].trim().trim_end_matches(',').trim_end();
                    predicates = (!written.is_empty()).then_some(written);
                    break;
                }
                _ => {}
            }
        }
        Some(Self {
            declared,
            names,
            predicates,
            lifetimes,
        })
    }

    /// The list a function or an impl over the type declares, `<'a, P:
    /// Paragraph>`, its paths written from the generated child: empty for
    /// a type with no parameter.
    fn declared(&self) -> String {
        if self.declared.is_empty() {
            return String::new();
        }
        format!("<{}>", deeper(&self.declared.join(", ")))
    }

    /// The type `name` over its own parameters, written from the
    /// generated child: `super::Shell<'a, Message>`.
    fn of_type(&self, name: &str) -> String {
        if self.names.is_empty() {
            return format!("super::{name}");
        }
        format!("super::{name}<{}>", self.names.join(", "))
    }

    /// The `where` clause a function or an impl over the type writes, a
    /// space before it: empty for a type with none.
    fn clause(&self) -> String {
        self.predicates
            .map(|predicates| format!(" where {}", deeper(predicates)))
            .unwrap_or_default()
    }
}

/// The generic parameter `written` without its default, as a function's
/// parameter declares it: `T = f32` is `T`. A bound's `Item = u8` is no
/// default.
fn without_default(written: &str) -> &str {
    let bytes = written.as_bytes();
    let mut depth = 0_usize;
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' if at > 0 && bytes[at - 1] == b'-' => {}
            b'>' | b')' | b']' => depth = depth.saturating_sub(1),
            b'=' if depth == 0 => return written[..at].trim_end(),
            _ => {}
        }
    }
    written
}

/// The `#[cfg(..)]` attributes of `item`, each on a line of its own, so a
/// forwarder is compiled where its item is: a `#[test]` is `#[cfg(test)]`.
pub(in crate::crate_source) fn cfgs(
    text: &str,
    tokens: &[(Token<'_>, usize)],
    item: &ModuleItem<'_>,
) -> String {
    let mut written = String::new();
    let mut index = first(tokens, item);
    while let Some((Token::Punct(b'#'), start)) = tokens.get(index) {
        let Some(close) = attribute_close(tokens, index) else {
            break;
        };
        let attribute = &text[*start..=tokens[close].1];
        let inner = attribute
            .trim_start_matches('#')
            .trim_start()
            .trim_start_matches('[')
            .trim_start();
        if inner
            .strip_prefix("cfg")
            .is_some_and(|rest| rest.trim_start().starts_with('('))
        {
            written.push_str(attribute);
            written.push('\n');
        }
        // A `#[test]` function is compiled only under `--test`, as if it
        // were `#[cfg(test)]`.
        if inner
            .strip_prefix("test")
            .is_some_and(|rest| rest.trim() == "]")
        {
            written.push_str("#[cfg(test)]\n");
        }
        index = close + 1;
    }
    written
}

/// `ty` with each `Self` written as `name`.
fn named_self(ty: &str, name: &str) -> String {
    let mut named = String::with_capacity(ty.len());
    let mut rest = ty;
    while let Some(at) = rest.find("Self") {
        let before = rest[..at].chars().last();
        let after = rest[at + 4..].chars().next();
        let word = |character: Option<char>| {
            character.is_some_and(|character| character.is_alphanumeric() || character == '_')
        };
        named.push_str(&rest[..at]);
        named.push_str(if word(before) || word(after) {
            "Self"
        } else {
            name
        });
        rest = &rest[at + 4..];
    }
    named.push_str(rest);
    named
}

/// `written`, a path or type of a module's text, as its generated child
/// writes it: `self::` is the child's `super::`, and `super::` its
/// `super::super::`.
fn deeper(written: &str) -> String {
    let mut deeper = String::with_capacity(written.len());
    let mut rest = written;
    while !rest.is_empty() {
        let boundary = deeper
            .chars()
            .last()
            .is_none_or(|before| !(before.is_alphanumeric() || before == '_'));
        if boundary && let Some(after) = rest.strip_prefix("self::") {
            deeper.push_str("super::");
            rest = after;
        } else if boundary && let Some(after) = rest.strip_prefix("super::") {
            deeper.push_str("super::super::");
            // A run of `super::` is one step deeper, not one per segment.
            let mut after = after;
            while let Some(more) = after.strip_prefix("super::") {
                deeper.push_str("super::");
                after = more;
            }
            rest = after;
        } else {
            let character = rest.chars().next().unwrap_or_default();
            deeper.push(character);
            rest = &rest[character.len_utf8()..];
        }
    }
    deeper
}

/// A forwarder named `name` of the call `binding` describes, of `path`,
/// written from the generated child: a `pub fn`, its private types
/// crossing as their wrappers. None when one can't cross.
fn forward(
    written: &mut String,
    private: &mut Private<'_>,
    cfgs: &str,
    name: &str,
    binding: &super::Binding,
    path: &str,
) {
    if let Some(forwarder) = forwarder(private, name, binding, path, false) {
        let _ = writeln!(written, "{cfgs}{forwarder}");
    }
}

/// The text of the forwarder [`forward`] writes, or with `method` its
/// wrapper's method, which takes the receiver as `self`.
fn forwarder(
    private: &mut Private<'_>,
    name: &str,
    binding: &super::Binding,
    path: &str,
    method: bool,
) -> Option<String> {
    if binding.discarded {
        return None;
    }
    let mut parameters = Vec::new();
    let mut arguments = Vec::new();
    for (index, (parameter, argument)) in binding
        .parameters
        .iter()
        .zip(&binding.arguments)
        .enumerate()
    {
        let parameter = deeper(parameter);
        match binding.receiver {
            Some(borrow) if method && index == 0 => {
                // A receiver keeps the lifetime its binding takes it at:
                // one the output names, or one the crate declares, as
                // crossbeam's `SeqLock::write(&'static self)`, whose guard
                // holds the `&'static` borrow.
                let lifetime = parameter
                    .split_once(": &'")
                    .and_then(|(_, rest)| rest.split_once(' '))
                    .map(|(name, _)| name);
                let named = match (borrow.strip_prefix('&'), lifetime) {
                    (Some(rest), Some(name)) => format!("&'{name} {rest}"),
                    _ => borrow.to_owned(),
                };
                parameters.push(format!("{named}self"));
                arguments.push(format!("{borrow}self.0"));
            }
            _ => {
                let (_, ty) = parameter.split_once(": ")?;
                arguments.push(private.argument(argument, ty)?);
                parameters.push(parameter.clone());
            }
        }
    }
    let call = format!("{path}({})", arguments.join(", "));
    let (output, value) = if binding.output.is_empty() {
        (String::new(), call)
    } else {
        let output = deeper(&binding.output);
        let value = private.output(&call, &output)?;
        (format!(" -> {output}"), value)
    };
    Some(format!(
        "pub fn {name}{}({}){output} {{ {value} }}",
        binding.lifetimes,
        parameters.join(", "),
    ))
}

/// The forwarders of the methods of the inherent impl `item` of `owner`
/// that aren't `pub`, as `Type__method`, or of every method of a private
/// type, as its wrapper's.
fn methods(
    written: &mut String,
    private: &mut Private<'_>,
    bound: &Bound<'_>,
    tokens: &[(Token<'_>, usize)],
    item: &ModuleItem<'_>,
    owner: &Owner,
    cfgs: &str,
) {
    let Some(ident) = ident(&owner.ty) else {
        return;
    };
    if owner.qualified.is_some() {
        return;
    }
    let wrapped = owner.ty.trim() == ident && private.types.contains_key(ident);
    let body = &tokens[item.header.end + 1..item.end];
    for method in polyglot::module_items(bound.text, body) {
        let Some(name) = method.name.filter(|name| !raw(name)) else {
            continue;
        };
        if method.keyword != "fn"
            || method.generic
            || super::returns_opaque(body, &method)
            || (!wrapped && public(body, &method))
        {
            continue;
        }
        let Some(binding) = bound.binding(body, &method, Some(owner)) else {
            continue;
        };
        let cfgs = format!("{cfgs}{}", self::cfgs(bound.text, body, &method));
        if wrapped {
            let path = format!("super::{ident}::{name}");
            if let Some(forwarder) = forwarder(private, name, &binding, &path, true) {
                let methods = private.methods.entry(ident.to_owned()).or_default();
                let _ = writeln!(methods, "{cfgs}{forwarder}");
            }
        } else {
            let path = deeper(&binding.path);
            forward(
                written,
                private,
                &cfgs,
                &format!("{ident}__{name}"),
                &binding,
                &path,
            );
        }
    }
}

/// The accessors of the struct `item`'s fields that aren't `pub`, shared
/// and mutable, and its literal when it has one. A tuple struct's fields
/// are named by index, as `Tag { 0: id }` writes them. A private struct's
/// take and give its wrapper. A generic struct's are functions generic
/// over its parameters, with their bounds and its `where` clause, as
/// `__rawr_field__Shell__event_status<'a, Message>(this: &super::Shell<'a,
/// Message>)`, and so are its literal and updates.
fn fields(
    written: &mut String,
    private: &mut Private<'_>,
    text: &str,
    tokens: &[(Token<'_>, usize)],
    item: &ModuleItem<'_>,
    cfgs: &str,
) {
    let Some(name) = item.name else {
        return;
    };
    if private.unsettled.contains(name) {
        return;
    }
    let Some(generics) = Generics::of(text, tokens, item) else {
        return;
    };
    let Some((declared_fields, tuple)) = declared_fields(tokens, item) else {
        return;
    };
    // The type as the child's code names it, the list its forwarders
    // declare and their `where` clause: a concrete struct's are its name
    // and none.
    let own = if generics.names.is_empty() {
        name.to_owned()
    } else {
        generics.of_type(name)
    };
    let declared = generics.declared();
    let clause = generics.clause();
    // A generic struct whose bounds name one of the module's private types
    // has none: the child names that type's wrapper, which no bound
    // means, as futures-util's `PollStateBomb<'a, F: FnOnce(&SharedPollState)
    // -> u8>`.
    let generic = !generics.names.is_empty();
    if generic
        && generics
            .declared
            .iter()
            .copied()
            .chain(generics.predicates)
            .any(|written| private.names_one(written))
    {
        return;
    }
    // A packed struct's field has no aligned place a borrow can take, as
    // aho-corasick's `#[repr(packed)] struct Transition`: rustc refuses
    // `&self.next` (E0793), and reads a field by copy.
    let packed = packed(text, tokens, item);
    let copied = derives_copy(text, tokens, item);
    let wrapped = private.types.contains_key(name);
    let inner = if wrapped { ".0" } else { "" };
    let mut parameters = Vec::new();
    let mut literal = Vec::new();
    let mut accessors = Vec::new();
    let mut every = Vec::new();
    // A struct whose last field is unsized, as bytes' `UninitSlice([u8])`,
    // has no value a literal builds, nor does one with a parameter that may
    // be unsized, as pin-project-lite's `AlwaysUnpin<T: ?Sized>`, whose
    // field of type `T` no function takes by value.
    let mut sized = !generics
        .declared
        .iter()
        .copied()
        .chain(generics.predicates)
        .any(|written| written.contains("?Sized"));
    for field in declared_fields {
        // Its attributes, the first of which the split leaves its `#` out
        // of, so a tuple field's own `[T]` is no attribute. A `cfg` among
        // them would leave the literal unsure: such a struct has no
        // forwarders.
        let mut attributed = !tuple || text[..field.start].trim_end().ends_with('#');
        let mut declared = text[field].trim();
        while let Some(rest) = declared.strip_prefix('[').filter(|_| attributed) {
            let Some(close) = rest.find(']') else {
                return;
            };
            if rest[..close].trim_start().starts_with("cfg") {
                return;
            }
            declared = rest[close + 1..].trim_start();
            if let Some(rest) = declared.strip_prefix('#') {
                declared = rest.trim_start();
            } else {
                attributed = !tuple;
            }
        }
        let (field_name, public, ty) = if tuple {
            let (public, ty) = visibility(declared);
            (literal.len().to_string(), public, ty)
        } else {
            let Some(colon) = top_colon(declared) else {
                return;
            };
            let head = declared[..colon].trim();
            let Some(field_name) = head.split_whitespace().last() else {
                return;
            };
            let public = head
                .strip_prefix("pub")
                .is_some_and(|rest| rest.starts_with(char::is_whitespace));
            (field_name.to_owned(), public, &declared[colon + 1..])
        };
        // A field's `Self` is the struct, which a forwarder outside its
        // impl names by its name (tracing-core's `AtomicPtr<Self>`).
        let ty = named_self(&deeper(ty.trim()), &own);
        if !public {
            if raw(&field_name) {
                return;
            }
            accessors.push((field_name.clone(), ty.clone()));
        }
        // Nor does one with a field of a private type, whose wrapper a
        // forwarder over its parameters would take or give.
        if generic && private.names_one(&ty) {
            return;
        }
        sized &= !dynamically_sized(&ty);
        let argument = format!("__a{}", literal.len());
        let Some(value) = private.argument(&argument, &ty) else {
            return;
        };
        parameters.push(format!("{argument}: {ty}"));
        literal.push(format!("{field_name}: {value}"));
        let Some(updated) = private.argument("value", &ty) else {
            return;
        };
        every.push((field_name, ty, updated));
    }
    if accessors.is_empty() {
        return;
    }
    if wrapped {
        private.wrapped.insert(name.to_owned());
    }
    // Each accessor is a method, whose output borrows its receiver: of the
    // wrapper of a private struct, else of the struct, in an impl the
    // child may write, as its crate's own.
    let mut methods = String::new();
    for (field_name, ty) in accessors {
        // A generic struct's are functions over its parameters, which the
        // runner holds only at the instances its bindings name, never as
        // methods the importer holds at each instance of the type it holds:
        // the generator can't lend a field at one whose arguments borrow
        // for a region, as iced_widget's `Wrapping<Element<'_, ..>>`.
        if generic {
            let accessor =
                |mutable| crate::crate_source::field(&format!("{name}__{field_name}"), mutable);
            if packed {
                if copied || copy_type(&ty) {
                    let _ = writeln!(
                        written,
                        "{cfgs}pub fn {}{declared}(this: &{own}) -> {ty}{clause} {{ this.{field_name} }}",
                        accessor(false),
                    );
                }
                continue;
            }
            // The borrow its output takes, named: the struct's own
            // lifetimes leave elision none to pick, as log's
            // `RecordBuilder<'a>`'s `&Record<'a>`.
            let declared = declared.replacen('<', "<'__rawr_this, ", 1);
            let declared = if declared.is_empty() {
                "<'__rawr_this>".to_owned()
            } else {
                declared
            };
            let _ = writeln!(
                written,
                "{cfgs}pub fn {}{declared}(this: &'__rawr_this {own}) -> &'__rawr_this {ty}{clause} {{ &this.{field_name} }}\n\
                 {cfgs}pub fn {}{declared}(this: &'__rawr_this mut {own}) -> &'__rawr_this mut {ty}{clause} {{ &mut this.{field_name} }}",
                accessor(false),
                accessor(true),
            );
            // Its store, which takes the value, as `self.event_status =
            // Captured` sets it: a call no output borrows from, as a
            // `&mut` accessor's place is.
            if sized && !dynamically_sized(&ty) {
                let _ = writeln!(
                    written,
                    "{cfgs}pub fn {}{declared}(this: &'__rawr_this mut {own}, value: {ty}){clause} {{ this.{field_name} = value; }}",
                    rawr_lower::setter(&format!("{name}__{field_name}")),
                );
                // Its copy, which a read takes where the field's type is
                // `Copy`: a `&` accessor's output borrows its argument,
                // which a free function's call can't lend. The bound's
                // binder keeps rustc from proving it where the copy is
                // written, so a type that isn't `Copy` has a copy no call
                // can make.
                let bound = format!("for<'__rawr_copy> {ty}: ::core::marker::Copy");
                // A `&mut` is never `Copy`, and rustc's borrow check reads
                // its copy as a borrow through the `&` it is behind.
                let exclusive = ty.strip_prefix('&').is_some_and(|rest| {
                    let rest = rest.trim_start();
                    let rest = match rest.strip_prefix('\'') {
                        Some(lifetime) => lifetime
                            .trim_start_matches(|character: char| {
                                character.is_alphanumeric() || character == '_'
                            })
                            .trim_start(),
                        None => rest,
                    };
                    rest.starts_with("mut ") || rest.starts_with("mut[")
                });
                // Nor has a struct with only lifetime parameters: its copy
                // takes no type, so the floor links it as a concrete item,
                // which rustc writes no code for where the bound fails.
                let typed = generics.names.iter().any(|name| !name.starts_with('\''));
                if exclusive || !typed {
                    continue;
                }
                let clause = if clause.is_empty() {
                    format!(" where {bound}")
                } else {
                    format!("{clause}, {bound}")
                };
                let _ = writeln!(
                    written,
                    "{cfgs}pub fn {}{declared}(this: &'__rawr_this {own}) -> {ty}{clause} {{ this.{field_name} }}",
                    rawr_lower::copier(&format!("{name}__{field_name}")),
                );
            }
            continue;
        }
        // A packed struct's `Copy` field is read by value, and has no
        // `&mut` accessor; another of its fields has none at all.
        if packed {
            let value = (copied || copy_type(&ty))
                .then(|| private.output(&format!("self{inner}.{field_name}"), &ty))
                .flatten();
            let Some(value) = value else {
                if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
                    eprintln!(
                        "rawr: a binding is left out: the field `{field_name}` of the packed \
                         struct `{name}` is no `Copy` type, so no accessor can read it"
                    );
                }
                continue;
            };
            let _ = writeln!(
                methods,
                "{cfgs}pub fn {}(&self) -> {ty} {{ {value} }}",
                crate::crate_source::field(&field_name, false),
            );
            continue;
        }
        let shared = private.output(&format!("&self{inner}.{field_name}"), &format!("&{ty}"));
        let mutable = private.output(
            &format!("&mut self{inner}.{field_name}"),
            &format!("&mut {ty}"),
        );
        let (Some(shared), Some(mutable)) = (shared, mutable) else {
            continue;
        };
        let _ = writeln!(
            methods,
            "{cfgs}pub fn {}(&self) -> &{ty} {{ {shared} }}\n\
             {cfgs}pub fn {}(&mut self) -> &mut {ty} {{ {mutable} }}",
            crate::crate_source::field(&field_name, false),
            crate::crate_source::field(&field_name, true),
        );
    }
    if wrapped {
        private
            .methods
            .entry(name.to_owned())
            .or_default()
            .push_str(&methods);
    } else if !methods.is_empty() {
        let _ = writeln!(
            written,
            "{cfgs}impl{declared} {}{clause} {{\n{methods}}}",
            generics.of_type(name),
        );
    }
    let wrap = |built: String| {
        if wrapped {
            format!("{name}({built})")
        } else {
            built
        }
    };
    if !sized {
        return;
    }
    let names = every
        .iter()
        .map(|(field, ..)| field.as_str())
        .collect::<Vec<_>>();
    let _ = writeln!(
        written,
        "{cfgs}pub fn {}{declared}({}) -> {own}{clause} {{ {} }}",
        rawr_lower::literal(name, &names),
        parameters.join(", "),
        wrap(format!("super::{name} {{ {} }}", literal.join(", "))),
    );
    // A literal that takes its other fields from a base, one field at a
    // time, as `Style { tint, ..self }` writes: the field set on the base,
    // which a struct with a `Drop` impl allows, as its `..base` doesn't.
    for (field_name, ty, value) in &every {
        let _ = writeln!(
            written,
            "{cfgs}pub fn {}{declared}(mut base: {own}, value: {ty}) -> {own}{clause} {{ base{inner}.{field_name} = {value}; base }}",
            rawr_lower::updated(name, field_name),
        );
    }
}

/// The byte ranges of the fields the struct `item` declares, and whether
/// it is a tuple struct, whose header holds them (`struct Tag(TypeId);`),
/// past its generics and before its `where` clause: `None` for a unit
/// struct.
fn declared_fields(
    tokens: &[(Token<'_>, usize)],
    item: &ModuleItem<'_>,
) -> Option<(Vec<std::ops::Range<usize>>, bool)> {
    let whole = &tokens[item.header.clone()];
    let header = match whole.first() {
        Some((Token::Punct(b'<'), _)) => &whole[closing(whole, 0, b'<', b'>')? + 1..],
        _ => whole,
    };
    let clause = |rest: &[(Token<'_>, usize)]| {
        rest.first()
            .is_none_or(|(token, _)| matches!(token, Token::Ident("where", _)))
    };
    if clause(header) {
        if item.header.end >= item.end {
            return None;
        }
        let body = &tokens[item.header.end..=item.end];
        return (body.first().map(|(token, _)| *token) == Some(Token::Punct(b'{')))
            .then(|| (split(body, 1, body.len() - 1), false));
    }
    let close = closing(header, 0, b'(', b')')?;
    (header[0].0 == Token::Punct(b'(') && clause(&header[close + 1..]))
        .then(|| (split(header, 1, close), true))
}

/// Whether the type `ty` is unsized: a slice, `str` or a trait object.
fn dynamically_sized(ty: &str) -> bool {
    let ty = ty.trim();
    ty == "str"
        || ty.starts_with("dyn ")
        || ty
            .strip_prefix('[')
            .and_then(|inner| inner.strip_suffix(']'))
            .is_some_and(|inner| !top_level_semicolon(inner))
}

/// Whether `inner`, an array's or a slice's brackets' text, has a `;`
/// outside its nested brackets, so an array's length.
fn top_level_semicolon(inner: &str) -> bool {
    let mut depth = 0_usize;
    for byte in inner.bytes() {
        match byte {
            b'(' | b'[' | b'{' | b'<' => depth += 1,
            b')' | b']' | b'}' | b'>' => depth = depth.saturating_sub(1),
            b';' if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// Whether the tuple struct's field `declared` is `pub`, and its type:
/// `pub(crate) u8` is no `pub` field, as `pub (u8, u8)` is.
fn visibility(declared: &str) -> (bool, &str) {
    let Some(rest) = declared.strip_prefix("pub") else {
        return (false, declared);
    };
    let restricted = rest.trim_start().strip_prefix('(').and_then(|scope| {
        let close = scope.find(')')?;
        let first = scope[..close].split_whitespace().next()?;
        matches!(first, "crate" | "self" | "super" | "in").then(|| &scope[close + 1..])
    });
    match restricted {
        Some(ty) => (false, ty),
        None if rest.starts_with(char::is_whitespace) || rest.starts_with('(') => (true, rest),
        None => (false, declared),
    }
}

/// The structural surface of the private enum `item` that native code
/// holds (D1130.3), so its module's from-source code builds and reads it
/// through its wrapper: each tuple variant's constructor, `Enum__Variant`,
/// and each unit variant's constant of that name; then the wrapper's
/// methods, its discriminant read, whose name spells its variants
/// (`crate_source::discriminant`), each variant's test of it
/// (`crate_source::tested`),
/// each variant field's projection as a place, shared and mutable
/// (`crate_source::variant_field`), and, with no `drops`, each variant's
/// consuming into its fields (`crate_source::taken`). An enum whose
/// variant or field has an attribute rawr can't be sure of has none, and
/// an entry that holds a field that can't cross is left out.
fn variants(
    written: &mut String,
    private: &mut Private<'_>,
    text: &str,
    tokens: &[(Token<'_>, usize)],
    item: &ModuleItem<'_>,
    cfgs: &str,
    drops: bool,
) {
    let Some(name) = item.name else {
        return;
    };
    if !tokens[item.header.clone()].is_empty() || item.header.end >= item.end {
        return;
    }
    let body = &tokens[item.header.end..=item.end];
    if body.first().map(|(token, _)| *token) != Some(Token::Punct(b'{')) {
        return;
    }
    let mut declared = Vec::new();
    for variant in split(body, 1, body.len() - 1) {
        let Some(variant) = Variant::of(&text[variant], name) else {
            return;
        };
        declared.push(variant);
    }
    // An enum of no variants, as chrono's `Void`, has no value to match,
    // and `match &self.0 {}` is no exhaustive match of a reference to it.
    if declared.is_empty() {
        return;
    }
    let mut surface = String::new();
    let mut methods = String::new();
    for variant in &declared {
        let built = format!("super::{name}::{}", variant.name);
        let spelled = format!("{name}__{}", variant.name);
        match &variant.fields {
            Fields::Unit => {
                let _ = writeln!(
                    surface,
                    "{cfgs}pub const {spelled}: {name} = {name}({built});"
                );
            }
            Fields::Tuple(types) => {
                let mut parameters = Vec::new();
                let mut arguments = Vec::new();
                for (index, ty) in types.iter().enumerate() {
                    let argument = format!("__a{index}");
                    parameters.push(format!("{argument}: {ty}"));
                    arguments.extend(private.argument(&argument, ty));
                }
                // A field that can't cross leaves the variant unbuilt.
                if arguments.len() == types.len() {
                    let _ = writeln!(
                        surface,
                        "{cfgs}pub fn {spelled}({}) -> {name} {{ {name}({built}({})) }}",
                        parameters.join(", "),
                        arguments.join(", "),
                    );
                }
            }
            // A named variant's literal is built when a body needs it.
            Fields::Named(_) => {}
        }
        let _ = writeln!(
            methods,
            "{cfgs}pub fn {}(&self) -> bool {{ matches!(self.0, {built} {{ .. }}) }}",
            crate::crate_source::tested(&variant.name),
        );
        let fields = variant.fields();
        // Each field's projection, `None` at another variant (D1144.2).
        for (key, ty) in &fields {
            for mutable in [false, true] {
                let (borrow, reference) = if mutable {
                    ("&mut ", "&mut self.0")
                } else {
                    ("&", "&self.0")
                };
                let Some(lent) = private.output("field", &format!("{borrow}{ty}")) else {
                    continue;
                };
                let _ = writeln!(
                    methods,
                    "{cfgs}pub fn {}({borrow}self) -> Option<{borrow}{ty}> {{ match {reference} {{ {built} {{ {key}: field, .. }} => Some({lent}), _ => None }} }}",
                    crate::crate_source::variant_field(&variant.name, key, mutable),
                );
            }
        }
        // The variant's fields lent mutably together, as disjoint places
        // of one borrow, which separate projections can't lend at once
        // (D1144.2).
        let lent = fields
            .iter()
            .enumerate()
            .map(|(index, (_, ty))| private.output(&format!("__a{index}"), &format!("&mut {ty}")))
            .collect::<Option<Vec<_>>>();
        if fields.len() > 1
            && let Some(lent) = lent
        {
            let _ = writeln!(
                methods,
                "{cfgs}pub fn {}(&mut self) -> Option<({})> {{ match &mut self.0 {{ {built} {{ {} }} => Some(({})), _ => None }} }}",
                crate::crate_source::variant_fields_mut(&variant.name),
                fields
                    .iter()
                    .map(|(_, ty)| format!("&mut {ty},"))
                    .collect::<String>(),
                fields
                    .iter()
                    .enumerate()
                    .map(|(index, (key, _))| format!("{key}: __a{index}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                lent.iter().map(|value| format!("{value},")).collect::<String>(),
            );
        }
        if !drops && !fields.is_empty() {
            let mut outputs = Vec::new();
            let mut bindings = Vec::new();
            let mut values = Vec::new();
            for (index, (key, ty)) in fields.iter().enumerate() {
                let binding = format!("__a{index}");
                outputs.push(format!("{ty},"));
                bindings.push(format!("{key}: {binding}"));
                values.extend(
                    private
                        .output(&binding, ty)
                        .map(|value| format!("{value},")),
                );
            }
            if values.len() == fields.len() {
                let _ = writeln!(
                    methods,
                    "{cfgs}pub fn {}(self) -> ({}) {{ match self.0 {{ {built} {{ {} }} => ({}), _ => unreachable!() }} }}",
                    crate::crate_source::taken(&variant.name),
                    outputs.concat(),
                    bindings.join(", "),
                    values.concat(),
                );
            }
        }
    }
    let names = declared
        .iter()
        .map(|variant| variant.name.as_str())
        .collect::<Vec<_>>();
    let arms = declared
        .iter()
        .enumerate()
        .map(|(index, variant)| format!("super::{name}::{} {{ .. }} => {index}", variant.name))
        .collect::<Vec<_>>();
    let _ = writeln!(
        methods,
        "{cfgs}pub fn {}(&self) -> usize {{ match &self.0 {{ {} }} }}",
        crate::crate_source::discriminant(&names),
        arms.join(", "),
    );
    private.wrapped.insert(name.to_owned());
    private
        .methods
        .entry(name.to_owned())
        .or_default()
        .push_str(&methods);
    written.push_str(&surface);
}

/// One variant of an enum, as its module writes it.
struct Variant {
    name: String,
    fields: Fields,
}

/// A variant's fields, each type as the module's generated child writes
/// it.
enum Fields {
    Unit,
    Tuple(Vec<String>),
    Named(Vec<(String, String)>),
}

impl Variant {
    /// The variant `declared` writes, its discriminant aside, of the enum
    /// `owner`, which its fields' `Self` names: `None` when a `cfg` is on
    /// it, an attribute on a field, or it can't be read. Its comments, as
    /// a field's doc, are no part of it.
    fn of(declared: &str, owner: &str) -> Option<Self> {
        let uncommented = super::uncommented(declared);
        let mut declared = uncommented.trim();
        // Its attributes, as `#[default]`, whose `#` the split leaves out;
        // a `cfg` among them, or one on a field, leaves the surface unsure.
        while let Some(rest) = declared.strip_prefix('[') {
            let close = rest.find(']')?;
            if rest[..close].trim_start().starts_with("cfg") {
                return None;
            }
            declared = rest[close + 1..]
                .trim_start()
                .trim_start_matches('#')
                .trim_start();
        }
        if declared.contains('#') {
            return None;
        }
        let open = declared.find(['(', '{']);
        let name = declared[..open.unwrap_or(declared.len())]
            .split('=')
            .next()?
            .trim()
            .to_owned();
        if name.is_empty() || raw(&name) || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return None;
        }
        let Some(open) = open else {
            return Some(Self {
                name,
                fields: Fields::Unit,
            });
        };
        let close = if declared[open..].starts_with('(') {
            ')'
        } else {
            '}'
        };
        let inner = declared[open + 1..].trim_end();
        let inner = inner.strip_suffix(close)?;
        let parts = top_level(inner);
        let fields = if close == ')' {
            Fields::Tuple(
                parts
                    .into_iter()
                    .map(|ty| named_self(&deeper(ty), owner))
                    .collect(),
            )
        } else {
            let mut named = Vec::new();
            for part in parts {
                let colon = top_colon(part)?;
                named.push((
                    part[..colon].trim().to_owned(),
                    named_self(&deeper(part[colon + 1..].trim()), owner),
                ));
            }
            Fields::Named(named)
        };
        Some(Self { name, fields })
    }

    /// Each field by the key a pattern names it with, an index for a
    /// tuple variant's, and its type.
    fn fields(&self) -> Vec<(String, String)> {
        match &self.fields {
            Fields::Unit => Vec::new(),
            Fields::Tuple(types) => types
                .iter()
                .enumerate()
                .map(|(index, ty)| (index.to_string(), ty.clone()))
                .collect(),
            Fields::Named(named) => named.clone(),
        }
    }
}

/// Whether `item`'s attributes derive `Copy`, so each of its fields is one.
fn derives_copy(text: &str, tokens: &[(Token<'_>, usize)], item: &ModuleItem<'_>) -> bool {
    let start = first(tokens, item);
    tokens[start..item.header.start].windows(3).any(|window| {
        matches!(
            window,
            [(Token::Ident("derive", _), _), (Token::Punct(b'('), open), _]
                if text[*open..].split(')').next().is_some_and(|inner| {
                    inner.split([',', '(', ' ']).any(|word| word.trim().rsplit("::").next() == Some("Copy"))
                })
        )
    })
}

/// Whether `ty`, as written, is a type every crate's `Copy`: a number,
/// `bool`, `char` or a shared reference.
fn copy_type(ty: &str) -> bool {
    let ty = ty.trim();
    matches!(
        ty,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "f32"
            | "f64"
            | "bool"
            | "char"
    ) || ty.strip_prefix('&').is_some_and(|rest| {
        let rest = rest.trim_start();
        // A lifetime, as `&'a T`.
        let rest = match rest.strip_prefix('\'') {
            Some(named) => named
                .split_once(' ')
                .map_or("", |(_, rest)| rest.trim_start()),
            None => rest,
        };
        !rest.starts_with("mut ")
    })
}

/// Whether `item`'s attributes make it `#[repr(packed)]`, alone or among
/// other representations, as `#[repr(C, packed(2))]`.
fn packed(text: &str, tokens: &[(Token<'_>, usize)], item: &ModuleItem<'_>) -> bool {
    let start = first(tokens, item);
    tokens[start..item.header.start].windows(3).any(|window| {
        matches!(
            window,
            [(Token::Ident("repr", _), _), (Token::Punct(b'('), open), _]
                if text[*open..].split(')').next().is_some_and(|inner| inner.contains("packed"))
        )
    })
}

/// The parts of `written` apart by its top-level commas, each trimmed,
/// with no empty one.
fn top_level(written: &str) -> Vec<&str> {
    let bytes = written.as_bytes();
    let mut parts = Vec::new();
    let mut depth = 0_usize;
    // A type's generic arguments, opened right after a name or a `::`: a
    // shift in an array's length (`[i16; 1 << LOOKAHEAD]`) opens none.
    let mut angle = 0_usize;
    let mut start = 0;
    for (at, byte) in bytes.iter().enumerate() {
        let before = at.checked_sub(1).map(|before| bytes[before]);
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b'<' if before.is_some_and(|before| {
                before.is_ascii_alphabetic() || before == b'_' || before == b':'
            }) =>
            {
                angle += 1;
            }
            b'>' if before == Some(b'-') => {}
            b'>' if angle > 0 => angle -= 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 && angle == 0 => {
                parts.push(written[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(written[start..].trim());
    parts.retain(|part| !part.is_empty());
    parts
}

/// The type of the constant `item`, as written.
fn constant_type(
    text: &str,
    tokens: &[(Token<'_>, usize)],
    item: &ModuleItem<'_>,
) -> Option<String> {
    let header = &tokens[item.header.clone()];
    let (_, colon) = header
        .first()
        .filter(|(token, _)| *token == Token::Punct(b':'))?;
    let (_, equals) = header
        .iter()
        .find(|(token, _)| *token == Token::Punct(b'='))?;
    Some(text[colon + 1..*equals].trim().to_owned())
}
