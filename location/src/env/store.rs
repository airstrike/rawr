//! The store entries a wheel's fields name under Rawr's home (D1153.1):
//! the rawr half of a crate unit, which stays where each store keeps it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::Fields;

/// One store entry under Rawr's home.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Entry {
    /// A file written whole by one rename: a cell's edges or calls, or a
    /// crate index.
    File(PathBuf),
    /// A directory published under the guard `.lock-<key>` beside it in
    /// `store`: a table's bindings, an inventory entry or a crate's
    /// classification records.
    Guarded { store: PathBuf, key: Box<str> },
    /// A directory with no guard: a canonical copy of a source tree.
    Tree(PathBuf),
}

/// Each crate's cell of edges, by its cell key (D1126.2).
pub(super) const EDGES: &str = "edges";
/// Each linked crate's cell of calls, by its cell key (D1132.2).
pub(super) const CALLS: &str = "calls";
/// The canonical copies of source trees (D1120.3).
pub(super) const CANONICAL: &str = "canonical";
/// Each runner's prepared set, by its key, with its refusals beside it as
/// `<key>.<build>.refused`.
pub(super) const PREPARED: &str = "prepared";
/// Each extraction protocol's stores.
pub(super) const FORMATS: &str = "formats";
/// A protocol's shared tables, by extraction key.
pub(super) const BINDINGS: &str = "bindings";
/// A protocol's shared inventory entries, by their key.
pub(super) const INVENTORIES: &str = "inventories";
/// A protocol's classification records, by version, then records key.
pub(super) const CLASSIFIED: &str = "classified";
/// A protocol's crate indexes, by index key.
pub(super) const CRATE_INDEX: &str = "crate-index";

impl Entry {
    /// The entry's path.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        match self {
            Self::File(path) | Self::Tree(path) => path.clone(),
            Self::Guarded { store, key } => store.join(&**key),
        }
    }
}

impl Fields {
    /// The store entries under Rawr's home `home` these fields name:
    /// - `edges` and `calls` by the cell key and the crate's name;
    /// - bindings and inventories by the extraction and inventory keys,
    ///   under each protocol the fields cover;
    /// - classification records by the records key, under each protocol
    ///   and each records and facade version the fields cover;
    /// - the crate index and the canonical copy by their keys.
    ///
    /// An entry named here may not exist.
    #[must_use]
    pub fn entries(&self, home: &Path) -> BTreeSet<Entry> {
        let named = |field| named(self, field);
        let formats = |format: &str| {
            named("format")
                .filter_map(|value| value.split_once(' '))
                .filter(move |(name, _)| *name == format)
                .map(|(_, value)| value)
                .collect::<Vec<_>>()
        };
        let protocols: Vec<PathBuf> = formats("protocol")
            .into_iter()
            .map(|protocol| home.join(FORMATS).join(protocol))
            .collect();
        let versions: Vec<&str> = formats("records")
            .into_iter()
            .chain(formats("facade"))
            .collect();
        let mut entries = BTreeSet::new();
        for cell in named("cell") {
            for name in named("name") {
                for (store, extension) in [(EDGES, "edges"), (CALLS, "calls")] {
                    let file = format!("{name}-{cell}.{extension}");
                    entries.insert(Entry::File(home.join(store).join(file)));
                }
            }
        }
        for canonical in named("canonical") {
            entries.insert(Entry::Tree(home.join(CANONICAL).join(canonical)));
        }
        for protocol in &protocols {
            for index in named("index") {
                entries.insert(Entry::File(protocol.join(CRATE_INDEX).join(index)));
            }
            let guarded = |store: PathBuf, key: &str| Entry::Guarded {
                store,
                key: key.into(),
            };
            for key in named("extraction") {
                entries.insert(guarded(protocol.join(BINDINGS), key));
            }
            for key in named("inventory") {
                entries.insert(guarded(protocol.join(INVENTORIES), key));
            }
            for key in named("records") {
                for version in &versions {
                    entries.insert(guarded(protocol.join(CLASSIFIED).join(version), key));
                }
            }
        }
        entries
    }
}

/// The values of the field `field` among `fields`.
fn named<'a>(fields: &'a Fields, field: &'a str) -> impl Iterator<Item = &'a str> {
    fields
        .iter()
        .filter(move |(name, _)| *name == field)
        .map(|(_, value)| value)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::super::Fields;
    use super::Entry;

    /// Each field names its entry in its store, under each protocol and
    /// version the fields cover, and nothing else.
    #[test]
    fn fields_name_their_store_entries() {
        let home = Path::new("/home");
        let mut fields = Fields::default();
        for (name, value) in [
            ("cell", "c0"),
            ("name", "serde"),
            ("extraction", "e1"),
            ("inventory", "v1"),
            ("records", "serde-r1"),
            ("index", "serde-00ff.index"),
            ("canonical", "serde-1.0.228-00aa"),
            ("format", "protocol 77"),
            ("format", "records 1-2-3-4"),
            ("format", "facade facade-5-6"),
            ("format", "cell 4"),
        ] {
            fields.insert(name, value);
        }
        let entries = fields.entries(home);
        let guarded = |store: &str, key: &str| Entry::Guarded {
            store: home.join(store),
            key: key.into(),
        };
        let expected = [
            Entry::File(home.join("edges/serde-c0.edges")),
            Entry::File(home.join("calls/serde-c0.calls")),
            Entry::Tree(home.join("canonical/serde-1.0.228-00aa")),
            Entry::File(home.join("formats/77/crate-index/serde-00ff.index")),
            guarded("formats/77/bindings", "e1"),
            guarded("formats/77/inventories", "v1"),
            guarded("formats/77/classified/1-2-3-4", "serde-r1"),
            guarded("formats/77/classified/facade-5-6", "serde-r1"),
        ];
        assert_eq!(entries.len(), expected.len(), "{entries:#?}");
        for entry in expected {
            assert!(entries.contains(&entry), "{entry:?} in {entries:#?}");
        }
        assert_eq!(
            guarded("formats/77/bindings", "e1").path(),
            home.join("formats/77/bindings/e1")
        );
        fields.insert("format", "protocol 78");
        assert_eq!(fields.entries(home).len(), 2 + 1 + 2 * 5);
    }
}
