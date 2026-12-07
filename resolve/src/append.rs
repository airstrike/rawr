//! A compile's checked admission of function fragments into a program it
//! already assembled (D1187.3): a template the reveal first needs
//! mid-compile, fetched from its crate's source and resolved in its
//! crate module's scope, joins the program here. The per-item passes run
//! over the new items alone, and a fragment the program can't take
//! publishes nothing.

use std::collections::BTreeMap;

use super::{item, Error, LocatedError, Program};
use rawr_runtime::resolved;
use rawr_runtime::{program, type_def, ImmutableString, Span};

/// One function item a compile resolved after its program was assembled,
/// as its unit's resolution leaves it, with the paths its body names
/// through a module, by where each is in its source.
#[derive(Clone, Debug)]
pub struct Fragment {
    /// The function's shell: its id is the program's to give.
    pub shell: item::Shell,
    pub qualified_functions: BTreeMap<(program::source::Id, Span), rawr_runtime::item::Key>,
    pub qualified_owners: BTreeMap<(program::source::Id, Span), type_def::Identity>,
    pub qualified_aliases: BTreeMap<(program::source::Id, Span), resolved::Alias>,
    pub qualified_pattern_owners: BTreeMap<(program::source::Id, Span), type_def::Identity>,
    pub qualified_rust: BTreeMap<(program::source::Id, Span), Box<[ImmutableString]>>,
    pub qualified_traits: BTreeMap<(program::source::Id, Span), ImmutableString>,
}

impl Fragment {
    /// The fragment of `shell` alone, whose body names no path through a
    /// module.
    pub fn of(shell: item::Shell) -> Self {
        Self {
            shell,
            qualified_functions: BTreeMap::new(),
            qualified_owners: BTreeMap::new(),
            qualified_aliases: BTreeMap::new(),
            qualified_pattern_owners: BTreeMap::new(),
            qualified_rust: BTreeMap::new(),
            qualified_traits: BTreeMap::new(),
        }
    }
}

impl Program {
    /// Admit `fragments` into the program, each a function item by its key
    /// alone: the functions pass and the storage check run over them, and
    /// the paths their bodies name join the program's. Each takes the next
    /// item id, and the program gives back where each is among its items,
    /// in the order given.
    ///
    /// Only a function joins: an impl, a trait or a type would change what
    /// the program's earlier lookups found. A fragment whose key the program
    /// or another fragment holds, or whose paths sit where the program's
    /// own do, is refused too. On a refusal the program is as it was.
    pub fn append(&mut self, fragments: Vec<Fragment>) -> Result<Vec<usize>, LocatedError> {
        let mut keys = self
            .items
            .iter()
            .filter_map(|shell| shell.key.as_ref().map(|key| (key.clone(), shell)))
            .collect::<BTreeMap<_, _>>();
        for fragment in &fragments {
            let shell = &fragment.shell;
            if !matches!(shell.kind, item::Kind::Function(_)) {
                return Err(LocatedError::primary(
                    shell.source,
                    Error::UnsupportedNominalSyntax {
                        construct: "an item other than a function joining a compiled program"
                            .into(),
                        source: shell.span,
                    },
                ));
            }
            let Some(key) = shell.key.as_ref() else {
                return Err(LocatedError::primary(
                    shell.source,
                    Error::UnsupportedNominalSyntax {
                        construct: "a function with no key joining a compiled program".into(),
                        source: shell.span,
                    },
                ));
            };
            if let Some(previous) = keys.insert(key.clone(), shell) {
                return Err(LocatedError::related(
                    shell.source,
                    previous.source,
                    Error::DuplicateItem {
                        name: key.name().into(),
                        declaration: shell.span,
                        previous_declaration: previous.span,
                    },
                ));
            }
        }
        for fragment in &fragments {
            let overlaps = overlapping(&self.qualified_functions, &fragment.qualified_functions)
                .or_else(|| overlapping(&self.qualified_owners, &fragment.qualified_owners))
                .or_else(|| overlapping(&self.qualified_aliases, &fragment.qualified_aliases))
                .or_else(|| {
                    overlapping(
                        &self.qualified_pattern_owners,
                        &fragment.qualified_pattern_owners,
                    )
                })
                .or_else(|| overlapping(&self.qualified_rust, &fragment.qualified_rust))
                .or_else(|| overlapping(&self.qualified_traits, &fragment.qualified_traits));
            if let Some((source, span)) = overlaps {
                return Err(LocatedError::primary(
                    source,
                    Error::UnsupportedNominalSyntax {
                        construct: "a function whose paths sit where the program's own do \
                                    joining a compiled program"
                            .into(),
                        source: span,
                    },
                ));
            }
        }
        let next = self
            .items
            .iter()
            .map(|shell| shell.id.index())
            .max()
            .map_or(0, |index| index + 1);
        let mut shells = fragments
            .iter()
            .enumerate()
            .map(|(offset, fragment)| item::Shell {
                id: rawr_runtime::item::Id::from_index(next + offset),
                ..fragment.shell.clone()
            })
            .collect::<Vec<_>>();
        super::resolve_functions(&mut shells)?;
        shells.iter().try_for_each(super::invocation_storage)?;
        let first = self.items.len();
        let mut items = std::mem::take(&mut self.items).into_vec();
        items.extend(shells);
        self.items = items.into_boxed_slice();
        for fragment in fragments {
            self.qualified_functions
                .extend(fragment.qualified_functions);
            self.qualified_owners.extend(fragment.qualified_owners);
            self.qualified_aliases.extend(fragment.qualified_aliases);
            self.qualified_pattern_owners
                .extend(fragment.qualified_pattern_owners);
            self.qualified_rust.extend(fragment.qualified_rust);
            self.qualified_traits.extend(fragment.qualified_traits);
        }
        Ok((first..self.items.len()).collect())
    }
}

/// The first place `added` holds that `held` holds already.
fn overlapping<V>(
    held: &BTreeMap<(program::source::Id, Span), V>,
    added: &BTreeMap<(program::source::Id, Span), V>,
) -> Option<(program::source::Id, Span)> {
    added.keys().find(|at| held.contains_key(at)).copied()
}

#[cfg(test)]
mod tests;
