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

use super::{attribute_close, first, ident, public, raw, split, top_colon, Bound, Owner};
use crate::package::polyglot::{self, ModuleItem, Token};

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
        Self {
            types,
            wrapped: BTreeSet::new(),
            methods: BTreeMap::new(),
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
        if self.types.contains_key(rest) {
            return Some(Some((crossing, rest)));
        }
        let names_one = ty
            .split(|character: char| !(character.is_alphanumeric() || character == '_'))
            .any(|word| self.types.contains_key(word));
        (!names_one).then_some(None)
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
pub(in crate::package::crate_source) fn forwarders(
    text: &str,
    tokens: &[(Token<'_>, usize)],
) -> String {
    let items = polyglot::module_items(text, tokens);
    let bound = Bound::new(text, tokens, &items);
    let mut private = Private::of(text, tokens, &items);
    let mut written = String::new();
    for item in &items {
        // A function that gives an `impl Trait` is called through its
        // plan (D1131.3), not forwarded.
        if item.generic || item.keyword == "fn" && super::returns_opaque(tokens, item) {
            continue;
        }
        let cfgs = cfgs(text, tokens, item);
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

/// The `#[cfg(..)]` attributes of `item`, each on a line of its own, so a
/// forwarder is compiled where its item is: a `#[test]` is `#[cfg(test)]`.
pub(in crate::package::crate_source) fn cfgs(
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
                // A receiver whose lifetime the output names keeps it.
                let named = match borrow.strip_prefix('&') {
                    Some(rest) if parameter.contains(super::SELF_LIFETIME) => {
                        format!("&{} {rest}", super::SELF_LIFETIME)
                    }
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

/// The accessors of the named-field struct `item`'s fields that aren't
/// `pub`, shared and mutable, and its literal when it has one, of a
/// concrete struct. A private struct's take and give its wrapper.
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
    if !tokens[item.header.clone()].is_empty() || item.header.end >= item.end {
        return;
    }
    let body = &tokens[item.header.end..=item.end];
    if body.first().map(|(token, _)| *token) != Some(Token::Punct(b'{')) {
        return;
    }
    let wrapped = private.types.contains_key(name);
    let inner = if wrapped { ".0" } else { "" };
    let mut parameters = Vec::new();
    let mut literal = Vec::new();
    let mut accessors = Vec::new();
    let mut every = Vec::new();
    for field in split(body, 1, body.len() - 1) {
        let mut declared = text[field].trim();
        // Its attributes, which a `cfg` among would leave the literal
        // unsure: such a struct has no forwarders.
        while let Some(rest) = declared.strip_prefix('[') {
            let Some(close) = rest.find(']') else {
                return;
            };
            if rest[..close].trim_start().starts_with("cfg") {
                return;
            }
            declared = rest[close + 1..].trim_start();
        }
        let Some(colon) = top_colon(declared) else {
            return;
        };
        let head = declared[..colon].trim();
        let Some(field_name) = head.split_whitespace().last() else {
            return;
        };
        // A field's `Self` is the struct, which a forwarder outside its
        // impl names by its name (tracing-core's `AtomicPtr<Self>`).
        let ty = named_self(&deeper(declared[colon + 1..].trim()), name);
        let public = head
            .strip_prefix("pub")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace));
        if !public {
            if raw(field_name) {
                return;
            }
            accessors.push((field_name, ty.clone()));
        }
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
    for (field_name, ty) in accessors {
        let shared = private.output(&format!("&value{inner}.{field_name}"), &format!("&{ty}"));
        let mutable = private.output(
            &format!("&mut value{inner}.{field_name}"),
            &format!("&mut {ty}"),
        );
        let (Some(shared), Some(mutable)) = (shared, mutable) else {
            continue;
        };
        let _ = writeln!(
            written,
            "{cfgs}pub fn {}(value: &{name}) -> &{ty} {{ {shared} }}\n\
             {cfgs}pub fn {}(value: &mut {name}) -> &mut {ty} {{ {mutable} }}",
            crate::package::crate_source::field(name, field_name, false),
            crate::package::crate_source::field(name, field_name, true),
        );
    }
    let wrap = |built: String| {
        if wrapped {
            format!("{name}({built})")
        } else {
            built
        }
    };
    let names = every.iter().map(|(field, ..)| *field).collect::<Vec<_>>();
    let _ = writeln!(
        written,
        "{cfgs}pub fn {}({}) -> {name} {{ {} }}",
        crate::package::crate_source::literal(name, &names),
        parameters.join(", "),
        wrap(format!("super::{name} {{ {} }}", literal.join(", "))),
    );
    // A literal that takes its other fields from a base, one field at a
    // time, as `Style { tint, ..self }` writes: the field set on the base,
    // which a struct with a `Drop` impl allows, as its `..base` doesn't.
    for (field_name, ty, value) in &every {
        let _ = writeln!(
            written,
            "{cfgs}pub fn {}(mut base: {name}, value: {ty}) -> {name} {{ base{inner}.{field_name} = {value}; base }}",
            crate::package::crate_source::updated(name, field_name),
        );
    }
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
