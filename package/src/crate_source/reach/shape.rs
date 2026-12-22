//! The shape closure a structural surface is built over (D1130.3): the
//! types the walk reaches, then their field and variant types,
//! transitively, each with the entries its surface takes.

#[cfg(test)]
use std::collections::{BTreeMap, BTreeSet};

use super::Walk;
use crate::crate_source::index::package::{Kind, Namespace};
#[cfg(test)]
use crate::crate_source::index::scope::Canonical;
use crate::crate_source::index::scope::{ItemId, Resolved};
use rawr_resolve::project::polyglot::{self, Token};

/// A type a field names, with the names its argument list is
/// (`Walk::shaped`).
type Named = (ItemId, Vec<String>);

/// One type of the shape closure and the entries of its surface.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shaped {
    pub(crate) canonical: Canonical,
    pub(crate) kind: Kind,
    /// Whether it has a type or const parameter.
    pub(crate) generic: bool,
    /// Each variant's field count, one for a struct or a union.
    pub(crate) variants: Vec<usize>,
}

#[cfg(test)]
impl Shaped {
    /// How many entries its surface takes: each field's projection, shared
    /// and mutable, per variant with its construction and its consuming;
    /// an enum's discriminant read too. A union's are refused.
    pub(crate) fn entries(&self) -> usize {
        if self.kind == Kind::Union {
            return 0;
        }
        let variants = self
            .variants
            .iter()
            .map(|fields| 2 * fields + 2)
            .sum::<usize>();
        variants + usize::from(self.kind == Kind::Enum)
    }
}

impl Walk<'_> {
    /// The shape closure: each struct, enum and union the walk reaches,
    /// then each one a field or a variant of one names, transitively.
    #[cfg(test)]
    pub(crate) fn shapes(&self) -> Vec<Shaped> {
        let mut pending = self
            .types
            .iter()
            .copied()
            .filter(|item| self.crates.item_kind(*item) != Kind::Trait)
            .collect::<Vec<_>>();
        let mut seen = pending.iter().copied().collect::<BTreeSet<_>>();
        let mut shapes = BTreeMap::new();
        while let Some(item) = pending.pop() {
            let Some((variants, named)) = self.shaped(item) else {
                continue;
            };
            for (next, _) in named {
                if seen.insert(next) {
                    pending.push(next);
                }
            }
            let declared = &self.crates.package(item.module.package).modules[item.module.module]
                .items[item.item];
            shapes.insert(
                item,
                Shaped {
                    canonical: self.crates.canonical(item),
                    kind: declared.kind,
                    generic: declared.generic,
                    variants,
                },
            );
        }
        shapes.into_values().collect()
    }

    /// Each struct, enum or union a field of `item` names at parameters of
    /// `item`'s own, with them in order: iced_core's `InputMethod<T>` holds
    /// a `Preedit<T>`.
    pub(super) fn held_at_parameters(&self, item: ItemId) -> Vec<(ItemId, Vec<String>)> {
        let parameters = &self.crates.package(item.module.package).modules[item.module.module]
            .items[item.item]
            .parameters;
        let Some((_, named)) = self.shaped(item) else {
            return Vec::new();
        };
        named
            .into_iter()
            .filter(|(_, arguments)| {
                !arguments.is_empty()
                    && arguments
                        .iter()
                        .all(|argument| parameters.contains(argument))
            })
            .collect()
    }

    /// Each variant of `item`'s field count, one for a struct or a union,
    /// and the types its fields name, each with the names its argument list
    /// is, when it is a struct, an enum or a union.
    fn shaped(&self, item: ItemId) -> Option<(Vec<usize>, Vec<Named>)> {
        let package = self.crates.package(item.module.package);
        let module = &package.modules[item.module.module];
        let declared = &module.items[item.item];
        if !matches!(declared.kind, Kind::Struct | Kind::Enum | Kind::Union) {
            return None;
        }
        let text = self.crates.text(item.module.package, &module.file)?;
        let written = text.get(declared.bytes.clone())?;
        let tokens = polyglot::placed(written);
        let at = tokens.iter().position(
            |(token, _)| matches!(token, Token::Ident(name, _) if *name == declared.name),
        )?;
        // The body: the first `{` or `(` past the name's generic list.
        let mut depth = 0_isize;
        let mut open = None;
        for (index, (token, _)) in tokens.iter().enumerate().skip(at + 1) {
            match token {
                Token::Punct(b'<') => depth += 1,
                Token::Punct(b'>') => depth -= 1,
                Token::Punct(b'{' | b'(') if depth == 0 => {
                    open = Some(index);
                    break;
                }
                Token::Punct(b';') if depth == 0 => break,
                _ => {}
            }
        }
        let mut named = Vec::new();
        let variants = match open {
            None => vec![0],
            Some(open) => {
                let listed = entries(&tokens, open);
                if declared.kind == Kind::Enum {
                    listed
                        .iter()
                        .map(|variant| {
                            let inner = variant.clone().find(|&index| {
                                matches!(tokens[index].0, Token::Punct(b'{' | b'('))
                            });
                            inner.map_or(0, |inner| {
                                let fields = entries(&tokens, inner);
                                for field in &fields {
                                    self.field_types(item, &tokens, field.clone(), &mut named);
                                }
                                fields.len()
                            })
                        })
                        .collect()
                } else {
                    for field in &listed {
                        self.field_types(item, &tokens, field.clone(), &mut named);
                    }
                    vec![listed.len()]
                }
            }
        };
        Some((variants, named))
    }

    /// Into `named`, each struct, enum or union the field at `range` of
    /// `tokens` names in its type, read in `item`'s module, with its
    /// arguments when each is one name ([`names`]).
    fn field_types(
        &self,
        item: ItemId,
        tokens: &[(Token<'_>, usize)],
        range: std::ops::Range<usize>,
        named: &mut Vec<(ItemId, Vec<String>)>,
    ) {
        let mut index = range.start;
        while index < range.end {
            let Token::Ident(first, _) = tokens[index].0 else {
                index += 1;
                continue;
            };
            let mut path = vec![first.to_owned()];
            let mut end = index + 1;
            while end + 2 < range.end + 1
                && tokens.get(end).map(|(token, _)| *token) == Some(Token::Punct(b':'))
                && tokens.get(end + 1).map(|(token, _)| *token) == Some(Token::Punct(b':'))
            {
                let Some((Token::Ident(segment, _), _)) = tokens.get(end + 2) else {
                    break;
                };
                path.push((*segment).to_owned());
                end += 3;
            }
            if let Some(Resolved::Item(found)) =
                self.crates.resolve(item.module, &path, Namespace::Type)
                && matches!(
                    self.crates.item_kind(found),
                    Kind::Struct | Kind::Enum | Kind::Union
                )
            {
                named.push((found, names(tokens, end)));
            }
            index = end;
        }
    }
}

/// The arguments of the list `<A, B>` that opens at `open`, when each is
/// one name; none when no list opens there or an argument is more.
fn names(tokens: &[(Token<'_>, usize)], open: usize) -> Vec<String> {
    if tokens.get(open).map(|(token, _)| *token) != Some(Token::Punct(b'<')) {
        return Vec::new();
    }
    entries(tokens, open)
        .into_iter()
        .map(|range| match tokens[range] {
            [(Token::Ident(name, _), _)] => Some(name.to_owned()),
            _ => None,
        })
        .collect::<Option<_>>()
        .unwrap_or_default()
}

/// The ranges of the entries of the list that opens at `open`, apart by
/// its top-level commas.
fn entries(tokens: &[(Token<'_>, usize)], open: usize) -> Vec<std::ops::Range<usize>> {
    let mut depth = 0_usize;
    let mut ranges = Vec::new();
    let mut start = open + 1;
    for index in open..tokens.len() {
        match tokens[index].0 {
            Token::Punct(b'{' | b'(' | b'[' | b'<') => depth += 1,
            Token::Punct(b'>') if index > 0 && tokens[index - 1].0 == Token::Punct(b'-') => {}
            Token::Punct(b'}' | b')' | b']' | b'>') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if start < index {
                        ranges.push(start..index);
                    }
                    return ranges;
                }
            }
            Token::Punct(b',') if depth == 1 => {
                if start < index {
                    ranges.push(start..index);
                }
                start = index + 1;
            }
            _ => {}
        }
    }
    ranges
}
