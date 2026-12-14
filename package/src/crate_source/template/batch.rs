//! A round's batch (D1188.2): what the crate code a round's needs run
//! from source calls, by the typed call edges rustc's record keeps in each
//! item's template row (D1131.1), so a chain of crate generics joins the
//! compile in one batch rather than one instance round per link.
//!
//! Each edge names its callee by its canonical identity and its generic
//! arguments in the caller's own parameters. A callee no facade holds
//! runs from source at every instance, as the round that reads its
//! caller's instance finds (`Import::CrateSource`). A callee the build
//! holds runs where the verdict says, at the caller's instance types put
//! for its parameters. What the edges can't say, a trait's member, a std
//! call, an argument that is no plain parameter or a crate with no
//! record, is left to the rounds, so the batch is a subset of what they
//! would append.

use std::collections::BTreeSet;

use rawr_import_vocabulary::classify::representability::convert::Type;
use rawr_lower::Need;
use rawr_resolve::imported_use::ImportedUse;
use rawr_runtime::{ImmutableString, Span};

use super::erased::{Edge, Held};
use super::{Place, Target, Templates};
use crate::crate_source::fetch::{Configuration, Fetched};
use crate::crate_source::index::package::Kind;

/// A crate item a batch walks from: what it is, and its instance's types
/// where they are known.
pub(crate) struct Reached {
    pub(crate) item: Fetched,
    pub(crate) typed: Option<Typed>,
}

/// An instance's types, in its item's parameter order, and the source of
/// the program's use that reached it, whose program's impls cross with
/// them (`interpreted::Boundary::source`).
#[derive(Clone)]
pub(crate) struct Typed {
    types: Box<[Type]>,
    source: rawr_runtime::program::source::Id,
}

impl Typed {
    /// The types of `using`, a use a round runs from source, where the
    /// use passes nothing a callee's use at the same types might not: no
    /// function, closure, slot or const, and none of its types is left
    /// open or asks what a class can't answer. Its callees' uses are then
    /// made at its types alone, as a batch makes them.
    pub(crate) fn of(using: &ImportedUse) -> Option<Self> {
        let plain = using.constants.is_empty()
            && using.functions.is_empty()
            && using.mappers.is_empty()
            && using.slots.is_empty()
            && using.fillers.is_empty()
            && !using.callable
            && !using.open
            && !using.beyond_class
            && !using.unlent;
        plain.then(|| Self {
            types: using.types.clone(),
            source: using.source,
        })
    }
}

/// An edge by what it names, owned past its row's borrow.
enum Callee {
    Function(Target),
    Member { owner: Target, name: String },
}

impl Callee {
    fn of(edge: Edge<'_>) -> Self {
        match edge {
            Edge::Function(target) => Self::Function(target.clone()),
            Edge::Member { owner, name } => Self::Member {
                owner: owner.clone(),
                name: name.to_owned(),
            },
        }
    }

    /// The crate item it names, and the path the build binds it at.
    fn fetched(&self, configuration: &Configuration) -> Option<(Fetched, String)> {
        match self {
            Self::Function(target) => {
                let place = &target.place;
                let item =
                    configuration.function_at(&target.package, &place.module, &place.name)?;
                let path = configuration
                    .program_module_at(&target.package, &place.module)?
                    .item(&place.name);
                Some((item, path))
            }
            Self::Member { owner, name } => {
                let place = &owner.place;
                let item =
                    configuration.member_at(&owner.package, &place.module, (&place.name, name))?;
                let path = configuration
                    .program_module_at(&owner.package, &place.module)?
                    .item(&format!("{}::{name}", place.name));
                Some((item, path))
            }
        }
    }
}

/// What `roots`' crate code calls by its rows' typed edges, each callee
/// by the need a round would find for it, kept where `runs` says the
/// round would append it, and walked in turn. `registry` is the build's.
/// The needs come by depth, each depth in the order a round appends its
/// needs, so the batch appends in the order the rounds would.
pub(crate) fn walk(
    templates: &mut Templates,
    configuration: &Configuration,
    registry: &rawr_runtime::host::Registry,
    roots: Vec<Reached>,
    runs: &mut dyn FnMut(&Need) -> bool,
) -> Vec<Need> {
    let mut seen = roots
        .iter()
        .map(|root| root.item.canonical.clone())
        .collect::<BTreeSet<_>>();
    let mut level = roots;
    let mut batch = Vec::new();
    while !level.is_empty() {
        let mut found = Vec::new();
        let mut walked = Vec::new();
        for reached in level {
            let Some(called) = calls(templates, configuration, &reached) else {
                continue;
            };
            let named = reached
                .typed
                .as_ref()
                .and_then(|typed| named(configuration, &reached.item, typed));
            for (callee, arguments) in called {
                let Some((fetched, path)) = callee.fetched(configuration) else {
                    continue;
                };
                if !fetched.from_source
                    || fetched.kind != Kind::Fn
                    || seen.contains(&fetched.canonical)
                {
                    continue;
                }
                let types =
                    named
                        .as_deref()
                        .zip(reached.typed.as_ref())
                        .and_then(|(named, typed)| {
                            Some(Typed {
                                types: instance(named, &arguments, configuration, &fetched)?,
                                source: typed.source,
                            })
                        });
                let next = Reached {
                    item: fetched,
                    typed: types,
                };
                let held = if crate::crate_source::interpreted::holds_value(&path, registry) {
                    Held::Native
                } else {
                    Held::Source
                };
                let need = match (&callee, held) {
                    // A function of its caller's module the build doesn't
                    // hold is its caller's piece's (`interpreted::Closure`):
                    // it needs no piece of its own, and its calls are found
                    // once its instance is, a depth later.
                    (Callee::Function(_), Held::Source)
                        if next.item.module == reached.item.module =>
                    {
                        seen.insert(next.item.canonical.clone());
                        walked.push(next);
                        continue;
                    }
                    (_, Held::Source) => Need::Path(path.into()),
                    // A held member's use names its owner's instance, which
                    // the edge doesn't give: the rounds decide it.
                    (Callee::Member { .. }, Held::Native) => continue,
                    (Callee::Function(_), Held::Native) => {
                        let Some(using) = next
                            .typed
                            .as_ref()
                            .and_then(|typed| used(&path, typed, registry))
                        else {
                            continue;
                        };
                        Need::Use(Box::new(using))
                    }
                };
                if runs(&need) {
                    seen.insert(next.item.canonical.clone());
                    found.push((need, next));
                }
            }
        }
        found.sort_by(|(one, _), (other, _)| one.cmp(other));
        level = walked;
        for (need, next) in found {
            batch.push(need);
            level.push(next);
        }
    }
    batch
}

/// `typed`'s types by the names of `item`'s parameters, which list them.
/// `None` where they don't, as an argument-position `impl Trait` adds one.
fn named(
    configuration: &Configuration,
    item: &Fetched,
    typed: &Typed,
) -> Option<Vec<(String, Type)>> {
    let parameters = configuration.parameters(item)?;
    (parameters.len() == typed.types.len()).then(|| {
        parameters
            .into_iter()
            .zip(typed.types.iter().cloned())
            .collect()
    })
}

/// Each call `reached`'s row keeps that names a crate item, with the
/// arguments it passes. `None` where it has no row, or its crate no
/// record.
fn calls(
    templates: &mut Templates,
    configuration: &Configuration,
    reached: &Reached,
) -> Option<Vec<(Callee, Vec<String>)>> {
    let item = &reached.item;
    let place = Place {
        module: item.canonical.module.clone(),
        name: item.canonical.name.clone(),
    };
    let row = templates.row(configuration.crates(), item.module.package, &place)?;
    // A crate with no record says nothing of its calls.
    let facts = row.erased.as_ref()?;
    if facts.edges().len() != row.calls.len() {
        return None;
    }
    Some(
        facts
            .edges()
            .zip(&row.calls)
            .filter_map(|(edge, called)| Some((Callee::of(edge?), called.arguments.clone())))
            .collect(),
    )
}

/// The types `fetched`, a callee, takes where its caller's call passes
/// `arguments`, each the name of one of the caller's parameters, which
/// `named` gives the caller's instance types for. `None` where an
/// argument is anything else, or the callee takes another count.
fn instance(
    named: &[(String, Type)],
    arguments: &[String],
    configuration: &Configuration,
    fetched: &Fetched,
) -> Option<Box<[Type]>> {
    if configuration.parameters(fetched)?.len() != arguments.len() {
        return None;
    }
    arguments
        .iter()
        .map(|argument| {
            named
                .iter()
                .find(|(name, _)| name == argument.trim())
                .map(|(_, ty)| ty.clone())
        })
        .collect()
}

/// The use of the crate function the build holds at `path` at `typed`'s
/// types, as a round's reading of its caller's instance makes it: its one
/// imported identity, and nothing passed beyond its types ([`Typed::of`]).
fn used(path: &str, typed: &Typed, registry: &rawr_runtime::host::Registry) -> Option<ImportedUse> {
    let items = match registry.entry(path)? {
        rawr_runtime::host::Entry::Item(items) | rawr_runtime::host::Entry::ModuleItem(items) => {
            items
        }
        _ => return None,
    };
    let mut selectors = items.iter().filter_map(|item| item.imported_identity());
    let selector = selectors.next()?.clone();
    if selectors.next().is_some() {
        return None;
    }
    Some(ImportedUse {
        source: typed.source,
        path: ImmutableString::from(path),
        definition: None,
        selector,
        types: typed.types.clone(),
        open: false,
        beyond_class: false,
        unlent: false,
        constants: Box::default(),
        functions: Box::default(),
        mappers: Box::default(),
        callable: false,
        slots: Box::default(),
        fillers: Box::default(),
        application: None,
        stand_in_row: false,
        span: Span::NONE,
    })
}
