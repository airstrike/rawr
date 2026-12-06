//! The items a classification of one graph may take records of, and a
//! records layer read for them alone.
//!
//! A crate's entry keeps every record any classification on the machine
//! made of its items: each path to them from every project's roots, up to
//! four reads each. `core`'s entry holds paths to its items through every
//! crate that re-exports one, gigabytes for a program that reads a few
//! thousand. A classification looks a record up only by the identity of an
//! item its graph holds, so a layer read for a graph keeps those alone, and
//! skips the rest as it parses.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::marker::PhantomData;

use serde::de::{self, Deserialize, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};

use super::api;
use super::items::Items;

/// The definitions and exports of a graph: the items whose records a
/// classification of it may take.
#[derive(Default)]
pub struct Wanted {
    definitions: BTreeSet<rawr_import_vocabulary::api::identity::Definition>,
    exports: BTreeSet<rawr_import_vocabulary::api::identity::Export>,
    /// The definitions as a facade's kept contribution names the one its
    /// path reaches, and the paths that reach none as it names them: a
    /// contribution of another graph's outcome is skipped as it is parsed.
    targets: BTreeSet<rawr_identity::Definition>,
    unnamed: BTreeSet<Box<str>>,
}

impl Wanted {
    /// The items of `graph` these lack.
    pub fn missing(&self, graph: &api::Graph) -> Self {
        let definitions = graph
            .definition_ids()
            .filter(|id| !self.definitions.contains(*id))
            .collect::<Vec<_>>();
        let exports = graph
            .export_keys()
            .filter(|export| !self.exports.contains(*export))
            .collect::<Vec<_>>();
        Self {
            targets: definitions
                .iter()
                .map(|id| rawr_import_vocabulary::surface::identity::of(id))
                .collect(),
            unnamed: exports
                .iter()
                .filter_map(|export| crate::surface::facade::unnamed(export).ok())
                .collect(),
            definitions: definitions.into_iter().cloned().collect(),
            exports: exports.into_iter().cloned().collect(),
        }
    }

    /// Whether a contribution kept for the definition `target`, or for the
    /// path `unnamed` that reaches none, is of one of these items.
    pub fn holds_contribution(
        &self,
        target: Option<&rawr_identity::Definition>,
        unnamed: Option<&str>,
    ) -> bool {
        match (target, unnamed) {
            (Some(target), _) => self.targets.contains(target),
            (None, Some(unnamed)) => self.unnamed.contains(unnamed),
            (None, None) => false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.definitions.is_empty() && self.exports.is_empty()
    }

    /// The definitions these hold.
    pub fn definitions(
        &self,
    ) -> impl Iterator<Item = &rawr_import_vocabulary::api::identity::Definition> {
        self.definitions.iter()
    }

    /// Whether these hold the export `export`.
    pub fn holds_export(&self, export: &rawr_import_vocabulary::api::identity::Export) -> bool {
        self.exports.contains(export)
    }

    /// The reader of a records layer that keeps the records of these
    /// items alone.
    pub const fn read(&self) -> Read<'_> {
        Read(self)
    }

    /// Add `other`'s items to these.
    pub fn extend(&mut self, other: Self) {
        self.definitions.extend(other.definitions);
        self.exports.extend(other.exports);
        self.targets.extend(other.targets);
        self.unnamed.extend(other.unnamed);
    }
}

/// [`Items`] as their layer writes them, with the records of `wanted`'s
/// items alone. Every key stays: a record's premises are places in them.
pub struct Read<'w>(&'w Wanted);

impl<'de> DeserializeSeed<'de> for Read<'_> {
    type Value = Items;

    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<Items, D::Error> {
        deserializer.deserialize_struct(
            "Items",
            &["keys", "definitions", "exports", "implementations"],
            self,
        )
    }
}

impl<'de> Visitor<'de> for Read<'_> {
    type Value = Items;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a layer's records")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Items, A::Error> {
        let mut items = Items::default();
        let mut sets = BTreeMap::new();
        while let Some(field) = map.next_key::<Box<str>>()? {
            match &*field {
                "keys" => items.keys = map.next_value()?,
                "definitions" => {
                    items.definitions = map.next_value_seed(Selection::new(&self.0.definitions))?;
                }
                "exports" => {
                    items.exports = map.next_value_seed(Selection::new(&self.0.exports))?;
                }
                // The sets the records read name, written after them.
                "implementations" => {
                    sets = map.next_value_seed(Selection::new(&items.named_sets()))?;
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        items.resolve(sets);
        Ok(items)
    }
}

/// A map written as the sequence of its entries, of the keys `wanted`
/// holds: another key's value is skipped, never built.
struct Selection<'w, K, V> {
    wanted: &'w BTreeSet<K>,
    value: PhantomData<V>,
}

impl<'w, K, V> Selection<'w, K, V> {
    const fn new(wanted: &'w BTreeSet<K>) -> Self {
        Self {
            wanted,
            value: PhantomData,
        }
    }
}

impl<K, V> Clone for Selection<'_, K, V> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<K, V> Copy for Selection<'_, K, V> {}

impl<'de, K: Deserialize<'de> + Ord, V: Deserialize<'de>> DeserializeSeed<'de>
    for Selection<'_, K, V>
{
    type Value = BTreeMap<K, V>;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_seq(self)
    }
}

impl<'de, K: Deserialize<'de> + Ord, V: Deserialize<'de>> Visitor<'de> for Selection<'_, K, V> {
    type Value = BTreeMap<K, V>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a sequence of entries")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut entries: A) -> Result<Self::Value, A::Error> {
        let mut map = BTreeMap::new();
        while let Some(entry) = entries.next_element_seed(Pair(self))? {
            if let Some((key, value)) = entry {
                map.insert(key, value);
            }
        }
        Ok(map)
    }
}

/// One entry, a key and its value: the value when `wanted` holds the key.
struct Pair<'w, K, V>(Selection<'w, K, V>);

impl<'de, K: Deserialize<'de> + Ord, V: Deserialize<'de>> DeserializeSeed<'de> for Pair<'_, K, V> {
    type Value = Option<(K, V)>;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_tuple(2, self)
    }
}

impl<'de, K: Deserialize<'de> + Ord, V: Deserialize<'de>> Visitor<'de> for Pair<'_, K, V> {
    type Value = Option<(K, V)>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a key and its value")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut pair: A) -> Result<Self::Value, A::Error> {
        let key: K = pair
            .next_element()?
            .ok_or_else(|| de::Error::invalid_length(0, &self))?;
        if self.0.wanted.contains(&key) {
            let value = pair
                .next_element()?
                .ok_or_else(|| de::Error::invalid_length(1, &self))?;
            Ok(Some((key, value)))
        } else {
            pair.next_element::<IgnoredAny>()?
                .ok_or_else(|| de::Error::invalid_length(1, &self))?;
            Ok(None)
        }
    }
}
