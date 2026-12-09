//! A kept resolution's source ids, read against the compile that holds
//! them (D1167.4, #2698).
//!
//! A source's id is its place in one compile's load order, so a module
//! opened before it moves it. What a compile keeps holds the ids of the
//! compile that resolved it, beside that compile's [`Sources`]; a later
//! compile reads them through a [`Rebase`], which finds each source by its
//! identity, the path it is kept at.
//!
//! A compile reads every kept result of an earlier compile through that
//! compile's one [`Rebase`], made the first time one is read: a save that
//! opens a module costs each kept result its own size, never the
//! program's (#2698).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use super::{Context, Export};
use crate::source;
use rawr_runtime::{diagnostic, program, ImmutableString};

/// Each source of one compile by its identity, at its id's index.
#[derive(Clone)]
pub(super) struct Sources(Arc<[ImmutableString]>);

#[cfg(feature = "rust-import")]
thread_local! {
    /// The sources a file read so far, each list once, so the kept
    /// results of one compile share one list as they did when it kept
    /// them (`read_sources_done`).
    static READ: RefCell<Vec<Sources>> = const { RefCell::new(Vec::new()) };
}

/// Forget the sources the file read: the next read shares none of them.
#[cfg(feature = "rust-import")]
pub(super) fn read_sources_done() {
    READ.with_borrow_mut(Vec::clear);
}

#[cfg(feature = "rust-import")]
impl serde::Serialize for Sources {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

#[cfg(feature = "rust-import")]
impl<'de> serde::Deserialize<'de> for Sources {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let read = Vec::<ImmutableString>::deserialize(deserializer)?;
        Ok(READ.with_borrow_mut(|sources| {
            if let Some(found) = sources.iter().find(|sources| *sources.0 == *read) {
                return found.clone();
            }
            let new = Self(read.into());
            sources.push(new.clone());
            new
        }))
    }
}

/// The id the current compile gives each source of an earlier one, by its
/// identity: `None` for one the current compile no longer has.
pub(super) struct Rebase(Box<[Option<source::Id>]>);

/// Each source of the current compile by its identity.
pub(super) struct Identities {
    sources: Sources,
    ids: BTreeMap<ImmutableString, source::Id>,
    /// The rebase from each earlier compile's sources a kept result was
    /// read with, by those sources.
    rebases: RefCell<Vec<(Sources, Arc<Rebase>)>>,
}

impl Sources {
    /// Whether `self` and `other` are one compile's sources, or sources
    /// each of the same identity at the same id.
    pub(super) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// The identity of `source`, when it is one of these.
    pub(super) fn identity(&self, source: source::Id) -> Option<&ImmutableString> {
        self.0.get(source.index())
    }

    /// Each source's identity at its id's index, as a digest writes a
    /// source id by (`program::source::named`).
    pub(super) fn names(&self) -> std::rc::Rc<[Box<str>]> {
        self.0
            .iter()
            .map(|identity| Box::from(identity.as_str()))
            .collect()
    }
}

impl Identities {
    /// The identities of `evidence`, each source of the current compile at
    /// its id's index, with the module `modules` gives it: the inline
    /// modules of one file share its path, and each is a unit of its own.
    /// `earlier`, the last compile's, stands for them when each source is
    /// where it was.
    pub(super) fn new(
        evidence: &[diagnostic::Source],
        modules: impl Fn(source::Id) -> Option<String>,
        earlier: Option<&Sources>,
    ) -> Self {
        let now = evidence
            .iter()
            .enumerate()
            .map(|(index, source)| {
                match modules(source::Id::from_index(index)).filter(|path| !path.is_empty()) {
                    Some(path) => format!("{}#{path}", source.identity()).into(),
                    None => ImmutableString::from(source.identity()),
                }
            })
            .collect::<Arc<[_]>>();
        let sources = match earlier {
            Some(earlier) if *earlier.0 == *now => earlier.clone(),
            _ => Sources(now),
        };
        let ids = sources
            .0
            .iter()
            .enumerate()
            .map(|(index, identity)| (identity.clone(), source::Id::from_index(index)))
            .collect();
        Self {
            sources,
            ids,
            rebases: RefCell::new(Vec::new()),
        }
    }

    pub(super) const fn sources(&self) -> &Sources {
        &self.sources
    }

    /// The identity of the current compile's `source`.
    pub(super) fn identity(&self, source: source::Id) -> ImmutableString {
        self.sources.identity(source).cloned().unwrap_or_default()
    }

    /// The rebase of ids `earlier` gives to the current compile's, or
    /// `None` when they are the same ids. Each earlier compile's is made
    /// once and shared by every kept result it gave.
    pub(super) fn rebase(&self, earlier: &Sources) -> Option<Arc<Rebase>> {
        if earlier.same(&self.sources) {
            return None;
        }
        let mut rebases = self.rebases.borrow_mut();
        if let Some((_, rebase)) = rebases.iter().find(|(sources, _)| sources.same(earlier)) {
            return Some(Arc::clone(rebase));
        }
        let rebase = Arc::new(Rebase(
            earlier
                .0
                .iter()
                .map(|identity| self.ids.get(identity).copied())
                .collect(),
        ));
        rebases.push((earlier.clone(), Arc::clone(&rebase)));
        Some(rebase)
    }
}

impl Rebase {
    /// The current compile's id of the earlier compile's `source`.
    pub(super) fn source(&self, source: source::Id) -> Option<source::Id> {
        self.0.get(source.index()).copied().flatten()
    }

    /// The current compile's id of the earlier compile's program source
    /// `source`, which is a graph source's index.
    pub(super) fn program(&self, source: program::source::Id) -> Option<program::source::Id> {
        self.source(source::Id::from_index(source.index()))
            .map(|source| program::source::Id::from_index(source.index()))
    }
}

/// A kept value whose source ids an earlier compile gave.
pub(super) trait Rebased: Sized {
    /// The value with the current compile's ids, when each source it holds
    /// is one the current compile has.
    fn rebased(self, rebase: &Rebase) -> Option<Self>;
}

impl Rebased for Context {
    fn rebased(self, rebase: &Rebase) -> Option<Self> {
        Some(Self {
            source: rebase.source(self.source)?,
            ..self
        })
    }
}

impl Rebased for Export {
    fn rebased(self, rebase: &Rebase) -> Option<Self> {
        Some(Self {
            source: rebase.source(self.source)?,
            context: self.context.rebased(rebase)?,
            ..self
        })
    }
}

impl<T: Rebased> Rebased for Option<T> {
    fn rebased(self, rebase: &Rebase) -> Option<Self> {
        match self {
            Some(value) => value.rebased(rebase).map(Some),
            None => Some(None),
        }
    }
}

impl Rebased for Vec<ImmutableString> {
    fn rebased(self, _: &Rebase) -> Option<Self> {
        Some(self)
    }
}

impl<V> Rebased for BTreeMap<(program::source::Id, rawr_runtime::Span), V> {
    fn rebased(self, rebase: &Rebase) -> Option<Self> {
        self.into_iter()
            .map(|((source, span), value)| Some(((rebase.program(source)?, span), value)))
            .collect()
    }
}
