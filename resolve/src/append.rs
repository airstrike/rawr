//! A compile's checked admission of function fragments into a program it
//! already assembled (D1187.3): a template the reveal first needs
//! mid-compile, fetched from its crate's source and resolved in its
//! crate module's scope, joins the program here. A piece may bring a
//! type with its impls as one batch (D1186.3, D1186 (d)). The per-item
//! passes run over the new items alone, and a fragment the program can't
//! take publishes nothing.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;

use super::{item, Error, LocatedError, Program};
use rawr_runtime::resolved;
use rawr_runtime::{host, program, type_def, ImmutableString, Span};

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

impl Fragment {
    /// This fragment without its bodies' tokens, which its piece's text
    /// writes (`Program::append_piece`).
    fn untokenized(&self) -> Self {
        let mut fragment = self.clone();
        let functions = match &mut fragment.shell.kind {
            item::Kind::Function(function) => std::slice::from_mut(function),
            item::Kind::Impl(implementation) => &mut implementation.functions[..],
            item::Kind::Trait(declaration) => &mut declaration.functions[..],
            item::Kind::Use(_) | item::Kind::Struct(_) | item::Kind::Enum(_) => &mut [],
        };
        for function in functions {
            function.body.syntax = rawr_runtime::item::BodySyntax::default();
        }
        fragment
    }
}

/// A new piece of a crate module's program module that joins a compiled
/// program (D1186.3, D1187.3): its own source, the next after the
/// program's, holding the module's `use` items and the functions the
/// compile needs at their places in the module's file, resolved in the
/// module's scope, and the types it first uses there with their impls.
pub struct Piece {
    pub source: program::source::Id,
    pub map: rawr_runtime::source::Map,
    pub evidence: rawr_runtime::diagnostic::Source,
    pub edition: rawr_runtime::edition::Edition,
    /// The module the piece is of.
    pub namespace: super::Namespace,
    pub lexical: Box<[rawr_runtime::item::Use]>,
    pub placement: Option<rawr_runtime::Position>,
    /// The type aliases the piece names, by name.
    pub aliases: BTreeMap<ImmutableString, resolved::Alias>,
    /// The statements outside its items: none in a crate module.
    pub statements: String,
    /// Its `use` items' shells.
    pub uses: Vec<item::Shell>,
    /// Its functions, and its types and their impls.
    pub fragments: Vec<Fragment>,
    /// The types its fragments declare, each by the id the compile gave
    /// it, which no type of the program holds.
    pub declarations: Vec<type_def::Declaration>,
    /// The `macro_rules!` macros of dependencies its bodies call that no
    /// facade holds, each at the program's path to it, read from its
    /// crate's source (`Program::source_macro`).
    pub macros: Vec<host::item::Definition>,
}

/// The digest of what a piece's content writes (`Program::append_piece`).
struct Content(rawr_identity::Framed);

impl std::fmt::Write for Content {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.0.fixed(text.as_bytes());
        Ok(())
    }
}

/// Each of a program's items by its key, of its items before `through`,
/// and the id past theirs: what [`Program::append`] keys a batch against.
/// The first append of a compile makes it, and each later one indexes
/// only the items added since, so an append costs its batch's size, never
/// the program's (#2698).
#[derive(Default)]
pub(crate) struct Keyed {
    places: HashMap<rawr_runtime::item::Key, usize>,
    through: usize,
    next: usize,
}

impl Keyed {
    /// Index the items of `items` past those indexed.
    fn extend(&mut self, items: &[item::Shell]) {
        for (at, shell) in items.iter().enumerate().skip(self.through) {
            if let Some(key) = &shell.key {
                self.places.insert(key.clone(), at);
            }
            self.next = self.next.max(shell.id.index() + 1);
        }
        self.through = self.through.max(items.len());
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
        self.admit(fragments, None)
    }

    /// Admit `piece`, a new piece of a crate module's program module
    /// (D1186.3): its source joins the program's as the next one, with its
    /// imports, its aliases and its statements, and its `use` items and
    /// functions join as [`Self::append`] admits functions. Its types join
    /// with their impls as one checked batch, the definitions and methods
    /// passes run over the batch alone against `host`, the build's
    /// registry, and its methods number on past the program's: no earlier
    /// lookup changes, so a batch with an impl for a type it doesn't
    /// declare, unless of a trait a piece declares, or a std trait the
    /// program never named is refused (D1187.4). A piece's trait joins as
    /// its types do (D1197.2). A piece whose source isn't the next one is
    /// refused too, and a refusal publishes nothing.
    pub fn append_piece(
        &mut self,
        piece: Piece,
        host: &host::Registry,
    ) -> Result<Vec<usize>, LocatedError> {
        let Piece {
            source,
            map,
            evidence,
            edition,
            namespace,
            lexical,
            placement,
            aliases,
            statements,
            uses,
            fragments,
            declarations,
            macros,
        } = piece;
        use std::fmt::Write as _;
        // Everything the program holds of the piece, which its stamp is
        // of: a later compile that joins it as it is keeps its stamp. A
        // crate type is written by its path and its identity, and the
        // facade that owns it by its root, as a unit's stamp writes them:
        // their shapes and proofs are the registry's, whose digest stands
        // for them.
        let mut content = Content(rawr_identity::Framed::new(b"rawr.piece/v2"));
        let untokenized = fragments
            .iter()
            .map(Fragment::untokenized)
            .collect::<Vec<_>>();
        host::facade::Fingerprint::rooted(|| {
            host::type_def::briefly(|| {
                write!(
                    content,
                    "{:?}|{source:?}|{}|{edition:?}|{namespace:?}|{lexical:?}|{placement:?}|\
                     {aliases:?}|{statements}|{uses:?}|{untokenized:?}|{declarations:?}|{:?}",
                    host.declared(),
                    map.text(),
                    macros
                        .iter()
                        .map(|definition| definition.path())
                        .collect::<Vec<_>>()
                )
            })
        })
        .expect("a digest takes every write, and no value's `Debug` fails");
        if source.index() != self.source.len() {
            return Err(LocatedError::primary(
                source,
                Error::UnsupportedNominalSyntax {
                    construct: "loading dependency source out of order (this is a bug in rawr)"
                        .into(),
                    source: Span::NONE,
                },
            ));
        }
        let admitted = uses
            .into_iter()
            .map(Fragment::of)
            .chain(fragments)
            .collect();
        let at = self.admit(
            admitted,
            Some(Admitting {
                source,
                declarations,
                host,
            }),
        )?;
        let (appended, id) = self.source.appended(map, evidence);
        assert_eq!(
            id, source,
            "the source was admitted under the id it is appended at"
        );
        self.source = appended;
        if !self.editions.is_empty() {
            let mut editions = std::mem::take(&mut self.editions).into_vec();
            editions.push(edition);
            self.editions = editions.into_boxed_slice();
        }
        self.lexical.insert(source, lexical);
        if let Some(placement) = placement {
            self.placements.insert(source, placement);
        }
        self.aliases.extend(
            aliases
                .into_iter()
                .map(|(name, alias)| ((source, name), alias)),
        );
        let mut scripts = std::mem::take(&mut self.scripts).into_vec();
        scripts.push(super::Script::new(source, namespace, statements));
        self.scripts = scripts.into_boxed_slice();
        // What the program holds of the piece holds while its content is
        // as it was, as a resolved unit's does while its stamp holds: a
        // later round's interface, and a later save's that joins the same
        // piece, keeps what it read of it (#2698).
        for definition in macros {
            self.source_macros
                .entry(definition.path().into())
                .or_insert(definition);
        }
        self.resolutions
            .insert(source, super::stamp::Stamp::of_piece(content.0.finish()));
        self.piece_sources.insert(source);
        Ok(at)
    }

    /// [`Self::append`], with the `use` items, the types and the impls of
    /// `piece`, a new source, admitted beside the functions.
    fn admit(
        &mut self,
        fragments: Vec<Fragment>,
        piece: Option<Admitting<'_>>,
    ) -> Result<Vec<usize>, LocatedError> {
        let refused = |shell: &item::Shell, construct: &str| {
            LocatedError::primary(
                shell.source,
                Error::UnsupportedNominalSyntax {
                    construct: construct.to_owned().into(),
                    source: shell.span,
                },
            )
        };
        let source = piece.as_ref().map(|piece| piece.source);
        self.keyed.extend(&self.items);
        let mut batch = BTreeMap::new();
        for fragment in &fragments {
            let shell = &fragment.shell;
            let pieced = Some(shell.source) == source;
            match &shell.kind {
                item::Kind::Use(_) if pieced => continue,
                item::Kind::Function(_) => {}
                // A piece's type joins with its impls (D1186 (d)), and a
                // piece's trait as a type does, as log's `KVs` of a private
                // module that no floor names (D1197.2).
                item::Kind::Struct(_)
                | item::Kind::Enum(_)
                | item::Kind::Impl(_)
                | item::Kind::Trait(_)
                    if pieced => {}
                _ => {
                    return Err(refused(
                        shell,
                        "an item other than a function joining a compiled program",
                    ));
                }
            }
            let Some(key) = shell.key.as_ref() else {
                // A trait is keyed by its name, which `trait_table` refuses
                // to see twice.
                if matches!(shell.kind, item::Kind::Impl(_) | item::Kind::Trait(_)) {
                    continue;
                }
                return Err(refused(
                    shell,
                    "an item with no key joining a compiled program",
                ));
            };
            let previous = match self.keyed.places.get(key) {
                Some(&at) => Some(&self.items[at]),
                None => batch.insert(key, shell),
            };
            if let Some(previous) = previous {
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
        let next = self.keyed.next;
        let mut shells = fragments
            .iter()
            .enumerate()
            .map(|(offset, fragment)| item::Shell {
                id: rawr_runtime::item::Id::from_index(next + offset),
                ..fragment.shell.clone()
            })
            .collect::<Vec<_>>();
        let typed = shells.iter().any(|shell| {
            matches!(
                shell.kind,
                item::Kind::Struct(_)
                    | item::Kind::Enum(_)
                    | item::Kind::Impl(_)
                    | item::Kind::Trait(_)
            )
        });
        // A piece's function whose bounds name a std trait the program
        // never named, as `outline::tint`'s `impl Into<Tint>`, declares it
        // as a batch with types does: a function brings no std impl, so no
        // lookup the program made changes.
        let named = match &piece {
            Some(Admitting { host, .. }) if !typed => {
                let mut named = super::std_trait::declarations(&shells, host);
                named.retain(|name, _| !self.std_traits.contains_key(name));
                named
            }
            _ => BTreeMap::new(),
        };
        let batch = match piece {
            Some(Admitting {
                declarations, host, ..
            }) if typed => Some(self.batch(&mut shells, declarations, host, next)?),
            _ => None,
        };
        super::elided_lifetimes(&shells)?;
        super::resolve_functions(&mut shells)?;
        shells.iter().try_for_each(super::invocation_storage)?;
        let first = self.items.len();
        let mut items = std::mem::take(&mut self.items).into_vec();
        items.extend(shells);
        self.items = items.into_boxed_slice();
        self.std_traits.extend(named);
        self.piece_traits
            .extend(
                self.items[first..]
                    .iter()
                    .filter_map(|shell| match &shell.kind {
                        item::Kind::Trait(declared) => Some(declared.name.text.clone()),
                        _ => None,
                    }),
            );
        if let Some(Batch {
            definitions,
            defined,
            std_traits,
        }) = batch
        {
            self.std_traits.extend(std_traits);
            let mut types = std::mem::take(&mut self.types).into_vec();
            types.extend(definitions);
            self.types = types.into_boxed_slice();
            let mut methods = std::mem::take(&mut self.methods).into_vec();
            methods.extend(defined.methods);
            self.methods = methods.into_boxed_slice();
            let mut builtin_methods = std::mem::take(&mut self.builtin_methods).into_vec();
            builtin_methods.extend(defined.builtin_methods);
            self.builtin_methods = builtin_methods.into_boxed_slice();
        }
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

    /// The definitions and methods of `shells`, a piece's batch numbered
    /// from `next`, whose types `declarations` declare (D1186 (d)): each
    /// type numbered as its item is, and defined; the batch's methods,
    /// each facade trait it first names joining `shells`. Refused when a
    /// type's id is one of the program's, or the methods pass refuses.
    fn batch(
        &self,
        shells: &mut Vec<item::Shell>,
        declarations: Vec<type_def::Declaration>,
        host: &host::Registry,
        next: usize,
    ) -> Result<Batch, LocatedError> {
        let items = shells
            .iter()
            .filter_map(|shell| match &shell.kind {
                item::Kind::Struct(own) => Some((own.definition, shell)),
                item::Kind::Enum(own) => Some((own.definition, shell)),
                _ => None,
            })
            .collect::<BTreeMap<_, _>>();
        let held = self
            .types
            .iter()
            .map(type_def::Definition::id)
            .collect::<BTreeSet<_>>();
        let mut numbered = Vec::with_capacity(declarations.len());
        for declaration in declarations {
            let Some(shell) = items.get(&declaration.id()) else {
                continue;
            };
            if held.contains(&declaration.id()) {
                return Err(LocatedError::primary(
                    shell.source,
                    Error::UnsupportedNominalSyntax {
                        construct: "declaring a type that is already in the compiled program"
                            .into(),
                        source: shell.span,
                    },
                ));
            }
            numbered.push(declaration.numbered(shell.id));
        }
        if let Some((_, shell)) = items
            .iter()
            .find(|(id, _)| !numbered.iter().any(|declaration| declaration.id() == **id))
        {
            return Err(LocatedError::primary(
                shell.source,
                Error::UnsupportedNominalSyntax {
                    construct: "a type no declaration numbers joining a compiled program".into(),
                    source: shell.span,
                },
            ));
        }
        let declared = numbered
            .iter()
            .map(type_def::Declaration::id)
            .collect::<BTreeSet<_>>();
        // A field of a type an earlier piece declared derives from that
        // type's capabilities, as `internals::Bar`'s `Axis` of
        // iced_widget's `scrollable`.
        let earlier = self
            .types
            .iter()
            .map(|definition| (definition.id(), definition.capabilities()))
            .collect();
        let definitions = super::assembly::finish_definitions(
            numbered,
            shells,
            host,
            &super::derive::Expanded::new(),
            false,
            &earlier,
        )?;
        let known = self
            .types
            .iter()
            .chain(&definitions)
            .cloned()
            .collect::<Vec<_>>();
        let batch = shells.len();
        let (defined, std_traits) =
            super::appended_methods(self, shells, (&declared, &known), host)?;
        // Each impl is for a type the batch declares, or of a trait at
        // one, so its members are new: asserted, not assumed, as an
        // overlap would answer a lookup the program made already.
        let keys = self
            .methods
            .iter()
            .chain(self.builtin_methods.iter())
            .map(crate::method::Definition::key)
            .collect::<BTreeSet<_>>();
        if let Some(overlap) = defined
            .methods
            .iter()
            .chain(&defined.builtin_methods)
            .find(|method| keys.contains(method.key()))
        {
            return Err(LocatedError::primary(
                overlap.source(),
                Error::UnsupportedNominalSyntax {
                    construct: format!(
                        "a member `{}` the compiled program declares already joining it",
                        overlap.key().name()
                    )
                    .into(),
                    source: Span::NONE,
                },
            ));
        }
        // A facade trait the batch first names joins after it.
        for (offset, shell) in shells[batch..].iter_mut().enumerate() {
            shell.id = rawr_runtime::item::Id::from_index(next + batch + offset);
        }
        Ok(Batch {
            definitions,
            defined,
            std_traits,
        })
    }
}

/// What a piece that brings types admits beside its source
/// ([`Program::append_piece`]).
struct Admitting<'h> {
    source: program::source::Id,
    declarations: Vec<type_def::Declaration>,
    host: &'h host::Registry,
}

/// A piece's types, defined, the methods of its impls, and the std
/// traits it first names.
struct Batch {
    definitions: Vec<type_def::Definition>,
    defined: super::Defined,
    std_traits: BTreeMap<ImmutableString, item::Trait>,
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
