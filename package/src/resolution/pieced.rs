//! The bindings a crate module's pieces share (D1187.2, D1167.2): each
//! piece of a module holds the module's `use`s at their places in its
//! file, so a later piece binds them as an earlier one did while what
//! binding them read is as it was.
//!
//! Binding them reads the tables' names and the native roots, each kept
//! with what it found (`Trace`), the crate modules that run from source,
//! of which pieces only add more (`graph::roots::Asked`), and which of the
//! names they bind the module itself declares. A piece adds names to the tables, so each read
//! is asked again before the bindings are shared. What the bindings hold
//! of the piece itself is its source, which each piece writes as its own.

use std::collections::{BTreeMap, BTreeSet};

use super::kept::Trace;
use super::{item, path_segments, resolved, use_paths, Bound, Context, Failure, Resolver};
use crate::source;
use rawr_runtime::item::{Parsed, UseTree};
use rawr_runtime::{ImmutableString, Span};

/// The names a module's scope binds so far, as `Resolver::bind_uses` adds
/// to them.
#[derive(Clone, PartialEq)]
pub(super) struct Names {
    pub(super) types: BTreeMap<ImmutableString, resolved::Target>,
    pub(super) bound: Bound,
    pub(super) occupied: BTreeMap<ImmutableString, (source::Id, Span)>,
}

/// What binding a module's `use`s gave a piece of it, and what it read.
pub(super) struct Bindings {
    /// The module's `use`s, in their order.
    written: Vec<rawr_runtime::item::Use>,
    /// What they asked of the crate modules that run from source.
    roots: crate::graph::roots::Asked,
    /// Each name the `use`s bind or a glob among them gives, with how the
    /// module itself bound it before.
    asked: BTreeMap<ImmutableString, Declared>,
    trace: Trace,
    /// The names they added, each place in the piece's own source.
    added: Names,
    uses: Vec<Option<item::Use>>,
}

/// How a module's own declarations bind a name its `use`s bind too.
#[derive(Debug, Eq, PartialEq)]
struct Declared {
    sides: Vec<item::Namespace>,
    typed: bool,
}

impl Names {
    /// How these bind `name`.
    fn declared(&self, name: &ImmutableString) -> Declared {
        Declared {
            sides: [
                item::Namespace::Type,
                item::Namespace::Value,
                item::Namespace::Both,
                item::Namespace::Macro,
            ]
            .into_iter()
            .filter(|side| self.bound.contains_key(&(name.clone(), *side)))
            .collect(),
            typed: self.types.contains_key(name),
        }
    }

    /// What these bind that `before` didn't, or bound otherwise.
    fn beyond(&self, before: &Self) -> Self {
        fn beyond<K: Clone + Ord, V: Clone + PartialEq>(
            now: &BTreeMap<K, V>,
            before: &BTreeMap<K, V>,
        ) -> BTreeMap<K, V> {
            now.iter()
                .filter(|(key, value)| before.get(*key) != Some(*value))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        }
        Self {
            types: beyond(&self.types, &before.types),
            bound: beyond(&self.bound, &before.bound),
            occupied: beyond(&self.occupied, &before.occupied),
        }
    }

    /// Add `added`, which a piece at the source `was` added, as the piece
    /// at `now` adds it.
    fn extend(&mut self, added: &Self, was: source::Id, now: source::Id) {
        let here = |source: source::Id| if source == was { now } else { source };
        self.types.extend(added.types.clone());
        self.bound.extend(
            added.bound.iter().map(|(key, (source, span, import))| {
                (key.clone(), (here(*source), *span, *import))
            }),
        );
        self.occupied.extend(
            added
                .occupied
                .iter()
                .map(|(name, (source, span))| (name.clone(), (here(*source), *span))),
        );
    }
}

/// A piece's `use`s bound, with the source it binds them in.
pub(super) struct Shared {
    source: source::Id,
    bindings: Bindings,
}

impl Resolver<'_> {
    /// [`Resolver::bind_uses`] of the module `context`'s own `use`s, at
    /// `members` among `parsed_items`: what an earlier piece of the module
    /// bound, while binding them again gives the same.
    pub(super) fn bind_module_uses(
        &self,
        context: &Context,
        parsed_items: &[Parsed],
        members: &[usize],
        names: &mut Names,
        uses: &mut [Option<item::Use>],
    ) -> Result<(), Failure> {
        // The load's own units keep their whole resolutions
        // (`Resolver::reused`): only a piece's source is past theirs.
        if self.evidence.get(context.source.index()).is_some() {
            return self.bind_uses(context, parsed_items, members, None, names, uses);
        }
        let places = members
            .iter()
            .copied()
            .filter(|index| matches!(parsed_items[*index], Parsed::Use(_)))
            .collect::<Vec<_>>();
        let written = || {
            places
                .iter()
                .filter_map(|index| match &parsed_items[*index] {
                    Parsed::Use(used) => Some(used),
                    _ => None,
                })
        };
        if let Some(shared) = self.pieced.borrow().get(context.namespace.modules()) {
            let kept = &shared.bindings;
            if self
                .tables
                .crate_source_answers(context.package, &kept.roots)
                && kept.written.iter().eq(written())
                && kept
                    .asked
                    .iter()
                    .all(|(name, declared)| names.declared(name) == *declared)
                && self.replayed(&kept.trace).is_ok()
            {
                let again = checked().then(|| {
                    let (mut names, mut uses) = (names.clone(), uses.to_vec());
                    let bound =
                        self.bind_uses(context, parsed_items, members, None, &mut names, &mut uses);
                    (bound.is_ok(), names, uses)
                });
                #[cfg(test)]
                SHARED.set(SHARED.get() + 1);
                names.extend(&kept.added, shared.source, context.source);
                for (index, used) in places.iter().zip(&kept.uses) {
                    uses[*index].clone_from(used);
                }
                if let Some((bound, fresh, fresh_uses)) = again {
                    assert!(
                        bound && fresh == *names && fresh_uses == uses,
                        "the bindings an earlier piece of `{}` made are those this piece makes: a \
                         rawr bug",
                        context.namespace.modules().join("::")
                    );
                }
                return Ok(());
            }
        }
        let before = names.clone();
        let ((bound, trace), roots) = self.tables.crate_source_asking(context.package, || {
            self.traced(|| {
                self.bind_uses(context, parsed_items, members, None, names, uses)?;
                Ok(self.names_asked(context, written()))
            })
        });
        let asked = bound?;
        if trace.missed() {
            return Ok(());
        }
        let bindings = Bindings {
            written: written().cloned().collect(),
            roots,
            asked: asked
                .into_iter()
                .map(|name| {
                    let declared = before.declared(&name);
                    (name, declared)
                })
                .collect(),
            trace,
            added: names.beyond(&before),
            uses: places.iter().map(|index| uses[*index].clone()).collect(),
        };
        self.pieced.borrow_mut().insert(
            context.namespace.modules().into(),
            Shared {
                source: context.source,
                bindings,
            },
        );
        Ok(())
    }

    /// Each name `written`, a module's `use`s, bind, and each a glob among
    /// them gives, which `Resolver::bind_uses` asks the module's scope for.
    fn names_asked<'u>(
        &self,
        context: &Context,
        written: impl Iterator<Item = &'u rawr_runtime::item::Use>,
    ) -> BTreeSet<ImmutableString> {
        let mut asked = BTreeSet::new();
        for used in written {
            asked.extend(use_paths(used).into_iter().map(|(name, _)| name.text));
            if let UseTree::Glob { prefix, .. } = &used.tree
                && let Some(segments) = self.glob_prefix(context, path_segments(prefix))
            {
                asked.extend(self.glob_names(context, &segments).into_iter().flatten());
            }
        }
        asked
    }
}

#[cfg(test)]
thread_local! {
    /// How many times a piece on this thread took an earlier one's
    /// bindings.
    static SHARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times a piece on this thread took an earlier one's bindings
/// since the last call.
#[cfg(test)]
pub(crate) fn shared() -> usize {
    SHARED.take()
}

/// Whether bindings a piece shares are bound again and compared: under
/// test, and where `RAWR_KEPT_CHECK=1` asks.
fn checked() -> bool {
    cfg!(test) || rawr_resolve::miss::checks_kept()
}
