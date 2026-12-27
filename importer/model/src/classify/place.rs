//! The items a classification holds and the paths its outcomes are read at
//! (D1207.4, D1208.1).
//!
//! A classification holds each item a binding resolves to once, keyed by
//! what the binding resolves to ([`ItemKey`]), at no path. The paths the
//! bindings spell from each root alias's roots are spelled here and
//! nowhere else in classification: each path reads its item there
//! ([`Place`]), and a path whose segments Rawr code can't name rejects
//! its item and every item under it there.

use std::collections::BTreeMap;
use std::sync::Arc;

use rawr_import_vocabulary::api::{identity, ledger, model};
use serde::{Deserialize, Serialize};

use super::{sets, Error, OutcomeRecord};
use crate::api;

/// What a binding resolves to: the key its item is held by (D1208.1).
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum ItemKey {
    /// A definition, or the variant of an enum a binding names
    /// (`pub use Alignment::Center;`).
    Definition {
        definition: identity::Definition,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variant: Option<Box<str>>,
    },
    /// A binding that names no definition, by the module it binds in, its
    /// name and its namespace.
    Binding {
        module: identity::Definition,
        name: Box<str>,
        namespace: identity::Namespace,
    },
}

impl ItemKey {
    /// The key of what `binding` names.
    #[must_use]
    pub fn of(binding: &ledger::Binding) -> Self {
        match binding.target() {
            ledger::Bound::Definition(definition) => Self::Definition {
                definition: definition.clone(),
                variant: binding.variant().map(Box::from),
            },
            ledger::Bound::Unsupported { .. } | ledger::Bound::Unavailable { .. } => {
                Self::binding(binding)
            }
        }
    }

    /// The key of `binding` itself, whatever it names: a binding with no
    /// definition, or one the configuration excludes (D1208.2).
    #[must_use]
    pub fn binding(binding: &ledger::Binding) -> Self {
        Self::Binding {
            module: binding.module().clone(),
            name: binding.name().into(),
            namespace: binding.namespace(),
        }
    }

    /// The key of the binding at `index` of `graph`'s `bindings`: its
    /// own when the configuration excludes it, which is an item apart from
    /// what it names.
    fn at(graph: &api::Graph, bindings: &[&ledger::Binding], index: u32) -> Self {
        let binding = bindings[index as usize];
        match graph.exclusion(index as usize) {
            Some(_) => Self::binding(binding),
            None => Self::of(binding),
        }
    }

    /// The definition whose crate holds the item: its own, or the module
    /// its binding is in.
    #[must_use]
    pub const fn owner(&self) -> &identity::Definition {
        match self {
            Self::Definition { definition, .. } => definition,
            Self::Binding { module, .. } => module,
        }
    }

    /// How many bytes the key holds beside itself.
    pub(super) fn retained_bytes(&self) -> Option<usize> {
        match self {
            Self::Definition {
                definition,
                variant,
            } => definition
                .retained_bytes()?
                .checked_add(variant.as_deref().map_or(0, str::len)),
            Self::Binding { module, name, .. } => module.retained_bytes()?.checked_add(name.len()),
        }
    }
}

/// The paths a graph's bindings spell from its roots, and the items they
/// reach, each once.
#[derive(Default)]
pub(crate) struct Spelled {
    /// Each item, by key, with the first binding, by its graph index, that
    /// names it.
    pub(super) items: Box<[(ItemKey, u32)]>,
    /// Each path in key order, with its binding's graph index and its
    /// item's index.
    pub(super) paths: Box<[(identity::Export, u32, u32)]>,
}

impl Spelled {
    /// Each binding a path reads, by its graph index, with its item's
    /// index, in graph order: one record per binding.
    pub(super) fn bindings(&self) -> Vec<(u32, u32)> {
        let mut bindings = self
            .paths
            .iter()
            .map(|(_, binding, item)| (*binding, *item))
            .collect::<Vec<_>>();
        bindings.sort_unstable();
        bindings.dedup();
        bindings
    }
}

/// The paths `graph`'s bindings spell from each root alias's roots, in
/// their order, and the items they reach. A passage is an edge the walk
/// took, and an anonymous import binds no name: neither is a path. A
/// binding the configuration excludes is an item of its own.
pub(crate) fn spell(graph: &api::Graph) -> Spelled {
    let bindings = graph.bindings().collect::<Vec<_>>();
    let roots = graph.roots().collect::<Vec<_>>();
    let edges = bindings
        .iter()
        .map(|binding| api::spelling::Edge {
            module: binding.module().def_path_hash(),
            name: binding.name(),
            opens: binding.opens().map(identity::Definition::def_path_hash),
        })
        .collect::<Vec<_>>();
    let mut paths = Vec::new();
    let mut start = 0;
    while start < roots.len() {
        let alias = roots[start].root_alias();
        let end = start
            + roots[start..]
                .iter()
                .take_while(|root| root.root_alias() == alias)
                .count();
        let walked = roots[start..end]
            .iter()
            .map(|root| {
                (
                    root.path().map(str::to_owned).collect::<Vec<_>>(),
                    root.module().def_path_hash(),
                )
            })
            .collect::<Vec<_>>();
        let spelled = api::spelling::spell(&walked, &edges);
        for (index, at) in spelled.bindings.into_iter().enumerate() {
            let binding = bindings[index];
            let Some((path, _)) = at else {
                continue;
            };
            if binding.passage() || binding.anonymous() {
                continue;
            }
            let Ok(index) = u32::try_from(index) else {
                continue;
            };
            paths.push((
                identity::Export::new(
                    alias.into(),
                    path.into_iter().map(String::into_boxed_str).collect(),
                    binding.namespace(),
                ),
                index,
            ));
        }
        start = end;
    }
    // Of two bindings spelled at one path, the first in graph order is it.
    paths.sort_unstable();
    paths.dedup_by(|later, first| later.0 == first.0);
    let mut items = BTreeMap::<ItemKey, u32>::new();
    for (_, binding) in &paths {
        let key = ItemKey::at(graph, &bindings, *binding);
        let first = items.entry(key).or_insert(*binding);
        *first = (*first).min(*binding);
    }
    let items = items.into_iter().collect::<Box<[_]>>();
    let paths = paths
        .into_iter()
        .filter_map(|(export, binding)| {
            let key = ItemKey::at(graph, &bindings, binding);
            let item = items.binary_search_by(|(held, _)| held.cmp(&key)).ok()?;
            Some((export, binding, u32::try_from(item).ok()?))
        })
        .collect();
    Spelled { items, paths }
}

/// A path the bindings spell, where the outcome of the item it reaches is
/// read: the path, its binding's position, the item, and the items of it
/// the path rejects as unnameable.
#[derive(Debug)]
pub(crate) struct Place {
    pub(super) export: identity::Export,
    pub(super) source: model::Span,
    pub(super) item: u32,
    pub(super) rejected: Arc<sets::Rejections>,
}

/// The places a classification's outcomes are read at, in key order, and
/// each item's first.
#[derive(Debug, Default)]
pub(crate) struct Places {
    pub(super) places: Box<[Place]>,
    pub(super) first: Box<[u32]>,
}

impl Places {
    /// The places of `spelled`, `graph`'s, whose items are `items`.
    pub(super) fn new(
        graph: &api::Graph,
        spelled: &Spelled,
        items: &[OutcomeRecord],
    ) -> Result<Self, Error> {
        let bindings = api::reads::paused(|| graph.bindings().collect::<Vec<_>>());
        let mut first = vec![u32::MAX; items.len()];
        let mut unnameable = BTreeMap::<u32, Arc<sets::Rejections>>::new();
        let nameable = Arc::new(sets::Rejections::default());
        let mut places = Vec::new();
        places
            .try_reserve_exact(spelled.paths.len())
            .map_err(|_| Error::Allocation)?;
        for (position, (export, binding, item)) in spelled.paths.iter().enumerate() {
            let record = items.get(*item as usize).ok_or(Error::Cardinality)?;
            let binding = bindings.get(*binding as usize).ok_or(Error::Cardinality)?;
            let slot = &mut first[*item as usize];
            if *slot == u32::MAX {
                *slot = u32::try_from(position).map_err(|_| Error::IndexOverflow)?;
            }
            let rejected = if super::path_nameable(export) {
                Arc::clone(&nameable)
            } else {
                match unnameable.get(item) {
                    Some(rejected) => Arc::clone(rejected),
                    None => {
                        let rejected = Arc::new(rejected_whole(record)?);
                        unnameable.insert(*item, Arc::clone(&rejected));
                        rejected
                    }
                }
            };
            places.push(Place {
                export: export.clone(),
                source: binding.span().clone(),
                item: *item,
                rejected,
            });
        }
        if first.contains(&u32::MAX) {
            return Err(Error::Cardinality);
        }
        Ok(Self {
            places: places.into_boxed_slice(),
            first: first.into_boxed_slice(),
        })
    }
}

/// `item` and each item under it rejected as unnameable, as a path Rawr
/// code can't name reads them. An item with no declaration keeps its own
/// rejection.
fn rejected_whole(item: &OutcomeRecord) -> Result<sets::Rejections, Error> {
    let mut rejected = Vec::new();
    let mut reject = |place: u32, item: &OutcomeRecord| {
        if let Some(origin) = &item.origin {
            rejected.push(sets::Rejection {
                place,
                representability: sets::unnameable(origin.declaration()),
            });
        }
        Ok(())
    };
    reject(0, item)?;
    sets::walk(&item.implementations, &mut 0, &mut reject)?;
    Ok(sets::Rejections::new(rejected))
}
