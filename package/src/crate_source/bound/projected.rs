//! The projections a module's concrete trait impls normalize, as rustc
//! normalizes `<T as Trait<A>>::Name` on a concrete impl to the type that
//! impl gives: half's `impl Add<&bf16> for bf16` has `type Output = <bf16
//! as Add<bf16>>::Output`, which `impl Add for bf16`'s `type Output = Self`
//! makes `bf16`. A binding's signature then names the type, never a
//! projection rawr's check would have to read through the crate.

use rawr_resolve::project::polyglot::{ModuleItem, Token};

/// How many projections deep a value is normalized: each step replaces a
/// projection with an impl's value, which may be a projection again.
const DEPTH: usize = 8;

/// An associated type a concrete trait impl of the module gives.
struct Projection {
    /// The impl's type, as written with no whitespace.
    ty: String,
    /// The last segment of the impl's trait.
    trait_name: String,
    /// The trait's arguments, each with no whitespace, the trait's
    /// defaults filled in.
    arguments: Vec<String>,
    /// The associated type's name.
    name: String,
    /// What the impl gives it, `Self` written as the impl's type.
    value: String,
}

/// The module's own traits' defaults, by name.
type Own = Vec<(String, Vec<Option<String>>)>;

/// The module's concrete trait impls' associated types, and its own
/// traits' defaults.
#[derive(Default)]
pub(super) struct Projections {
    impls: Vec<Projection>,
    own: Own,
}

impl Projections {
    /// The associated types the concrete trait impls among `items` give,
    /// each with no lifetime parameter of its own.
    pub(super) fn of(
        bound: &super::Bound<'_>,
        tokens: &[(Token<'_>, usize)],
        items: &[ModuleItem<'_>],
    ) -> Self {
        let own = items
            .iter()
            .filter(|item| item.keyword == "trait")
            .filter_map(|item| {
                Some((
                    item.name?.to_owned(),
                    own_defaults(item, bound.text, tokens),
                ))
            })
            .collect::<Own>();
        let mut projections = Vec::new();
        for item in items
            .iter()
            .filter(|item| item.keyword == "impl" && !item.generic)
        {
            let Some(owner) = bound.impl_owner(tokens, item) else {
                continue;
            };
            let Some(path) = owner.qualified.as_deref().and_then(|qualified| {
                qualified
                    .strip_prefix(&format!("<{} as ", owner.ty))?
                    .strip_suffix('>')
            }) else {
                continue;
            };
            let Some((trait_name, arguments)) = trait_arguments(path, &owner.ty, &own) else {
                continue;
            };
            for associated in owner
                .associated
                .iter()
                .filter(|associated| associated.parameters.is_empty())
            {
                projections.push(Projection {
                    ty: compact(&owner.ty),
                    trait_name: trait_name.clone(),
                    arguments: arguments.clone(),
                    name: associated.name.clone(),
                    value: self_written(&associated.value, &owner.ty),
                });
            }
        }
        Self {
            impls: projections,
            own,
        }
    }

    /// `written` with each projection a concrete impl of the module gives
    /// a value for written as that value, as rustc normalizes it. One no
    /// impl of the module gives, as a trait of another crate's, is left as
    /// it is.
    pub(super) fn normalize(&self, written: &mut String) {
        if self.impls.is_empty() {
            return;
        }
        for _ in 0..DEPTH {
            let mut changed = false;
            let mut at = 0;
            while let Some(found) = written[at..].find('<') {
                let start = at + found;
                at = start + 1;
                let Some(close) = super::matching_angle(&written[start..]) else {
                    break;
                };
                let close = start + close;
                let Some((ty, path)) = top_level_as(&written[start + 1..close]) else {
                    continue;
                };
                let Some(rest) = written[close + 1..].strip_prefix("::") else {
                    continue;
                };
                let name_length = rest
                    .find(|character: char| !(character.is_alphanumeric() || character == '_'))
                    .unwrap_or(rest.len());
                let name = &rest[..name_length];
                let Some((trait_name, arguments)) =
                    trait_arguments(path.trim(), ty.trim(), &self.own)
                else {
                    continue;
                };
                let ty = compact(ty);
                let Some(projection) = self.impls.iter().find(|projection| {
                    projection.ty == ty
                        && projection.trait_name == trait_name
                        && projection.arguments == arguments
                        && projection.name == name
                }) else {
                    continue;
                };
                let end = close + 1 + 2 + name_length;
                written.replace_range(start..end, &projection.value);
                at = start + projection.value.len();
                changed = true;
            }
            if !changed {
                return;
            }
        }
    }
}

/// `text` with no whitespace, which two spellings of one type agree on.
fn compact(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}

/// `value` with each `Self` written as `ty`.
fn self_written(value: &str, ty: &str) -> String {
    let mut written = String::new();
    let mut rest = value;
    while let Some(found) = rest.find("Self") {
        let before = rest[..found].chars().next_back();
        let after = rest[found + 4..].chars().next();
        let word = |character: Option<char>| {
            character.is_some_and(|character| character.is_alphanumeric() || character == '_')
        };
        written.push_str(&rest[..found]);
        if word(before) || word(after) {
            written.push_str("Self");
        } else {
            written.push_str(ty);
        }
        rest = &rest[found + 4..];
    }
    written.push_str(rest);
    written
}

/// `ty` and the trait path of `inside`, a qualified path's `ty as Trait`.
fn top_level_as(inside: &str) -> Option<(&str, &str)> {
    let mut depth = 0_usize;
    let bytes = inside.as_bytes();
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' if at > 0 && bytes[at - 1] == b'-' => {}
            b'>' | b')' | b']' => depth = depth.saturating_sub(1),
            b' ' if depth == 0 && inside[at..].starts_with(" as ") => {
                return Some((&inside[..at], &inside[at + 4..]));
            }
            _ => {}
        }
    }
    None
}

/// The arguments of the generic list `list` (its text between `<` and
/// `>`), split at its top level.
fn split_arguments(list: &str) -> Vec<String> {
    let mut arguments = Vec::new();
    let mut depth = 0_usize;
    let mut start = 0;
    let bytes = list.as_bytes();
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' if at > 0 && bytes[at - 1] == b'-' => {}
            b'>' | b')' | b']' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                arguments.push(compact(&list[start..at]));
                start = at + 1;
            }
            _ => {}
        }
    }
    let last = compact(&list[start..]);
    if !last.is_empty() {
        arguments.push(last);
    }
    arguments
}

/// The last segment of the trait `path` names, and its arguments with the
/// trait's defaults filled in at the type `ty`, as rustc reads `Add` as
/// `Add<Self>`. `None` when the trait has a lifetime argument, or a
/// missing argument whose default isn't known.
fn trait_arguments(path: &str, ty: &str, own: &Own) -> Option<(String, Vec<String>)> {
    let (written, mut arguments) = match path.find('<') {
        Some(open) => {
            let list = path[open + 1..].strip_suffix('>')?;
            (path[..open].trim(), split_arguments(list))
        }
        None => (path.trim(), Vec::new()),
    };
    if arguments.iter().any(|argument| argument.starts_with('\'')) {
        return None;
    }
    let name = written.rsplit("::").next()?.trim().to_owned();
    let defaults = defaults(written, &name, own);
    if arguments.len() < defaults.len() {
        for default in &defaults[arguments.len()..] {
            arguments.push(compact(&self_written(default.as_deref()?, ty)));
        }
    }
    Some((name, arguments))
}

/// The defaults of the type parameters of the trait `written` names, whose
/// last segment is `name`: the module's own trait's, else std's, as the
/// module's scope names a std trait by its name. Empty for a trait whose
/// parameters aren't known.
fn defaults(written: &str, name: &str, own: &Own) -> Vec<Option<String>> {
    if let Some((_, defaults)) = own.iter().find(|(own, _)| own == name) {
        return defaults.clone();
    }
    let definition = if written.contains("::") {
        let path = written.replacen("core::", "std::", 1);
        rawr_runtime::std_table::stable_trait(&path)
    } else {
        rawr_resolve::std_trait::anywhere(name)
    };
    definition
        .and_then(rawr_runtime::std_table::item)
        .map(|item| {
            item.generics()
                .filter(|parameter| {
                    parameter.kind == rawr_runtime::std_table::ParameterKind::Type
                        && parameter.name != "Self"
                })
                .map(|parameter| parameter.default.map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// The defaults of the type parameters of the module's own trait `item`.
fn own_defaults(
    item: &ModuleItem<'_>,
    text: &str,
    tokens: &[(Token<'_>, usize)],
) -> Vec<Option<String>> {
    let Some(start) = tokens.get(item.header.start).map(|(_, at)| *at) else {
        return Vec::new();
    };
    let end = tokens
        .get(item.header.end)
        .map_or(text.len(), |(_, at)| *at);
    let header = &text[start..end];
    let Some(open) = header.find('<') else {
        return Vec::new();
    };
    let Some(close) = super::matching_angle(&header[open..]) else {
        return Vec::new();
    };
    split_arguments(&header[open + 1..open + close])
        .into_iter()
        .filter(|parameter| !parameter.starts_with('\'') && !parameter.starts_with("const"))
        .map(|parameter| {
            parameter
                .split_once('=')
                .map(|(_, default)| default.to_owned())
        })
        .collect()
}
