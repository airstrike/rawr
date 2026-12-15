//! Source promoted into a resolved program.

use crate::{diagnostic, source, Shared};
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A dense source identity local to one resolved program.
#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Id(usize);

std::thread_local! {
    /// The name of each source at its id's index while this thread writes
    /// ids `named`.
    static NAMES: std::cell::RefCell<Option<std::rc::Rc<[Box<str>]>>> =
        const { std::cell::RefCell::new(None) };
}

/// Run `write` with each source id's `Debug` writing `names`' entry at
/// its index, its source's name, in place of the index: what a digest
/// writes then reads the same however the program orders its sources,
/// as a kept result's key does (D1167.4, #2698).
#[cfg(feature = "rust-import")]
pub fn named<T>(names: std::rc::Rc<[Box<str>]>, write: impl FnOnce() -> T) -> T {
    /// Puts back how ids were written before, as `write` ends or unwinds.
    struct Restore(Option<std::rc::Rc<[Box<str>]>>);

    impl Drop for Restore {
        fn drop(&mut self) {
            NAMES.set(self.0.take());
        }
    }

    let _restore = Restore(NAMES.replace(Some(names)));
    write()
}

impl fmt::Debug for Id {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        NAMES.with_borrow(
            |names| match names.as_deref().and_then(|names| names.get(self.0)) {
                Some(name) => formatter.debug_tuple("Id").field(name).finish(),
                None => formatter.debug_tuple("Id").field(&self.0).finish(),
            },
        )
    }
}

/// An opaque source key bound to exactly one compiled source table.
#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Key {
    table: TableId,
    index: usize,
}

#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
struct TableId(usize);

/// One immutable table of exact source snapshots retained by an executable.
#[derive(Clone)]
pub struct Table(Shared<TableData>);

struct TableData {
    id: TableId,
    sources: Box<[diagnostic::Source]>,
}

/// A source key did not belong to the table asked to resolve it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    ForeignTable,
    MissingSource,
}

/// Source text belonging to a successfully resolved program.
///
/// A source receives this type only as part of the complete resolver
/// transformation.
///
/// ```compile_fail
/// let map = rawr_runtime::source::Map::new("40 + 2");
/// let _ = rawr_runtime::program::Source(map);
/// ```
#[derive(Clone)]
pub struct Source {
    entry: Id,
    maps: Box<[source::Map]>,
    table: Table,
    aggregate: bool,
}

impl Id {
    pub const ROOT: Self = Self(0);

    pub const fn from_index(index: usize) -> Self {
        Self(index)
    }

    pub const fn index(self) -> usize {
        self.0
    }
}

impl Source {
    pub fn from_resolved(map: source::Map, evidence: diagnostic::Source) -> Self {
        Self {
            entry: Id::ROOT,
            maps: vec![map].into_boxed_slice(),
            table: Table::new(vec![evidence].into_boxed_slice()),
            aggregate: false,
        }
    }

    pub fn from_graph(
        entry: Id,
        maps: Box<[source::Map]>,
        evidence: Box<[diagnostic::Source]>,
    ) -> Self {
        assert_eq!(
            maps.len(),
            evidence.len(),
            "the graph gives each source its map and its evidence"
        );
        Self {
            entry,
            maps,
            table: Table::new(evidence),
            aggregate: true,
        }
    }

    /// Access the resolved program's original source text.
    #[must_use]
    pub fn text(&self) -> &str {
        self.maps[self.entry.index()].text()
    }

    /// These sources with `map` joined as a new source, whose diagnostics
    /// are `evidence`: its id is the next index. The table keeps its
    /// identity, so a key an earlier source issued still resolves in it.
    #[must_use]
    pub fn appended(&self, map: source::Map, evidence: diagnostic::Source) -> (Self, Id) {
        let id = Id(self.maps.len());
        let mut maps = self.maps.to_vec();
        maps.push(map);
        let mut sources = self.table.0.sources.to_vec();
        sources.push(evidence);
        let table = Table(Shared::new(TableData {
            id: self.table.0.id,
            sources: sources.into_boxed_slice(),
        }));
        let appended = Self {
            entry: self.entry,
            maps: maps.into_boxed_slice(),
            table,
            aggregate: self.aggregate,
        };
        (appended, id)
    }

    pub fn text_at(&self, id: Id) -> &str {
        self.maps[id.index()].text()
    }

    /// The identity of the source `id`, as its diagnostics name it.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub fn identity_at(&self, id: Id) -> &str {
        self.table.0.sources[id.index()].identity()
    }

    /// How many sources there are.
    pub fn len(&self) -> usize {
        self.maps.len()
    }

    /// Whether there is no source.
    pub fn is_empty(&self) -> bool {
        self.maps.is_empty()
    }

    /// Each source's text.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        self.maps.iter().map(source::Map::text)
    }

    /// [`Self::texts`] as the sources hold them, which a clone of the
    /// sources, or of one appended to, shares.
    pub fn shared_texts(&self) -> impl Iterator<Item = &crate::ImmutableString> {
        self.maps.iter().map(source::Map::shared_text)
    }

    pub const fn entry(&self) -> Id {
        self.entry
    }

    pub const fn is_aggregate(&self) -> bool {
        self.aggregate
    }

    // Only a rust-import build reads a source key.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub fn key(&self, id: Id) -> Key {
        self.table.key(id.index())
    }

    pub const fn table(&self) -> &Table {
        &self.table
    }

    /// Each derive's expansion with the source its item is in and where
    /// the derive is there: the expansion's items are the item's module's,
    /// as rustc reads them, so they name what that source does (#593), and
    /// what the blocks around the derive do.
    pub fn expansions(&self) -> Vec<(Id, Id, crate::Span)> {
        let sources = &self.table.0.sources;
        sources
            .iter()
            .enumerate()
            .filter_map(|(index, source)| {
                let origin = source.origin()?;
                let item = sources.iter().position(|candidate| {
                    candidate.origin().is_none() && candidate.identity() == origin.source.identity()
                })?;
                Some((Id(index), Id(item), origin.span))
            })
            .collect()
    }
}

impl TableId {
    fn issue() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(1);

        #[allow(deprecated)] // MSRV 1.91 predates `AtomicUsize::try_update`.
        let issued = NEXT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .expect("Rawr source-table identifiers cannot be exhausted");
        Self(issued)
    }
}

impl Table {
    fn new(sources: Box<[diagnostic::Source]>) -> Self {
        Self(Shared::new(TableData {
            id: TableId::issue(),
            sources,
        }))
    }

    pub fn key(&self, index: usize) -> Key {
        assert!(
            index < self.0.sources.len(),
            "a key names a source of its own table"
        );
        Key {
            table: self.0.id,
            index,
        }
    }

    pub fn resolve(&self, key: Key) -> Result<&diagnostic::Source, Error> {
        if key.table != self.0.id {
            return Err(Error::ForeignTable);
        }
        self.0.sources.get(key.index).ok_or(Error::MissingSource)
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SourceKey(<private>)")
    }
}

impl fmt::Debug for Table {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SourceTable(<private>)")
    }
}

impl fmt::Debug for Source {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Source")
            .field("source_count", &self.maps.len())
            .field("evidence", &"<private>")
            .field("aggregate", &self.aggregate)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, Table};

    fn source(identity: &str, text: &str) -> crate::diagnostic::Source {
        crate::diagnostic::Source::new(identity, text).unwrap()
    }

    #[test]
    fn keys_resolve_only_against_the_table_that_issued_them() {
        let first = Table::new(vec![source("first.rs", "first")].into_boxed_slice());
        let second = Table::new(vec![source("second.rs", "second")].into_boxed_slice());
        let key = first.key(0);

        assert_eq!(first.resolve(key).unwrap().text(), "first");
        assert_eq!(second.resolve(key), Err(Error::ForeignTable));
    }

    #[test]
    fn debug_output_never_enumerates_source_identity_or_text() {
        let table =
            Table::new(vec![source("secret-identity.rs", "secret source text")].into_boxed_slice());
        let rendered = format!("{table:?} {:?}", table.key(0));

        assert!(!rendered.contains("secret-identity"));
        assert!(!rendered.contains("secret source text"));
    }
}
