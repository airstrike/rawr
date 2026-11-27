//! The forwarders of a crate module's concrete items that its crate's
//! visibility keeps from other crates (D1120.3): `pub fn`s of the module's
//! generated child `__rawr` (`crate_source::canonical`) that call each
//! one where rustc lets them be called. A child module sees its parent's
//! private items, so the crate's own visibility stays as written. A
//! function is forwarded under its own name, an inherent method as
//! `Type__method`, a private field as the accessor `Type__field` and a
//! struct with a private field as the literal `Type__new`. A private type
//! has no forwarder: a value of it can't cross its crate.

use std::fmt::Write as _;

use super::{attribute_close, first, ident, public, raw, split, top_colon, Bound, Owner};
use crate::package::polyglot::{self, ModuleItem, Token};

/// The forwarders of the module items `tokens` holds, a module's text or
/// an inline module's body, each with its item's `cfg`s, its paths
/// written from the generated child it is in.
pub(in crate::package::crate_source) fn forwarders(
    text: &str,
    tokens: &[(Token<'_>, usize)],
) -> String {
    let bound = Bound {
        text,
        written: String::new(),
        count: 0,
    };
    let mut written = String::new();
    for item in polyglot::module_items(text, tokens) {
        if item.generic {
            continue;
        }
        let cfgs = cfgs(text, tokens, &item);
        let public = public(tokens, &item);
        match (item.keyword, item.name) {
            ("fn", Some(name)) if !public && !raw(name) => {
                if let Some(binding) = bound.binding(tokens, &item, None) {
                    forward(
                        &mut written,
                        &cfgs,
                        name,
                        &binding,
                        &format!("super::{name}"),
                    );
                }
            }
            ("const", Some(name)) if !public && !raw(name) => {
                if let Some(ty) = constant_type(text, tokens, &item) {
                    let _ = writeln!(
                        written,
                        "{cfgs}pub const {name}: {ty} = super::{name};",
                        ty = deeper(&ty)
                    );
                }
            }
            ("struct", Some(name)) if !raw(name) => {
                fields(&mut written, text, tokens, &item, &cfgs)
            }
            ("impl", _) => {
                if let Some(owner) = bound.impl_owner(tokens, &item) {
                    methods(&mut written, &bound, tokens, &item, &owner, &cfgs);
                }
            }
            _ => {}
        }
    }
    written
}

/// The `#[cfg(..)]` attributes of `item`, each on a line of its own, so a
/// forwarder is compiled where its item is.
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
        index = close + 1;
    }
    written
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
/// written from the generated child.
fn forward(written: &mut String, cfgs: &str, name: &str, binding: &super::Binding, path: &str) {
    if binding.discarded {
        return;
    }
    let output = if binding.output.is_empty() {
        String::new()
    } else {
        format!(" -> {}", deeper(&binding.output))
    };
    let parameters = binding
        .parameters
        .iter()
        .map(|parameter| deeper(parameter))
        .collect::<Vec<_>>();
    let _ = writeln!(
        written,
        "{cfgs}pub fn {name}{}({}){output} {{ {path}({}) }}",
        binding.lifetimes,
        parameters.join(", "),
        binding.arguments.join(", "),
    );
}

/// The forwarders of the methods of the inherent impl `item` of `owner`
/// that aren't `pub`, as `Type__method`.
fn methods(
    written: &mut String,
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
    let body = &tokens[item.header.end + 1..item.end];
    for method in polyglot::module_items(bound.text, body) {
        let Some(name) = method.name.filter(|name| !raw(name)) else {
            continue;
        };
        if method.keyword != "fn" || method.generic || public(body, &method) {
            continue;
        }
        let Some(binding) = bound.binding(body, &method, Some(owner)) else {
            continue;
        };
        let cfgs = format!("{cfgs}{}", self::cfgs(bound.text, body, &method));
        let path = deeper(&binding.path);
        forward(written, &cfgs, &format!("{ident}__{name}"), &binding, &path);
    }
}

/// The accessors of the named-field struct `item`'s fields that aren't
/// `pub`, and its literal when it has one, of a concrete struct.
fn fields(
    written: &mut String,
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
    let mut parameters = Vec::new();
    let mut literal = Vec::new();
    let mut accessors = String::new();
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
        let ty = deeper(declared[colon + 1..].trim());
        let public = head
            .strip_prefix("pub")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace));
        if !public {
            if raw(field_name) {
                return;
            }
            let _ = writeln!(
                accessors,
                "{cfgs}pub fn {name}__{field_name}(value: &{name}) -> &{ty} {{ &value.{field_name} }}"
            );
        }
        let argument = format!("__a{}", literal.len());
        parameters.push(format!("{argument}: {ty}"));
        literal.push(format!("{field_name}: {argument}"));
    }
    if accessors.is_empty() {
        return;
    }
    written.push_str(&accessors);
    let _ = writeln!(
        written,
        "{cfgs}pub fn {name}__new({}) -> {name} {{ {name} {{ {} }} }}",
        parameters.join(", "),
        literal.join(", "),
    );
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
