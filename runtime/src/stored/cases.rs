//! Relation and projection case lists a file of stored values writes once.
//!
//! A relation's cases are every impl of its trait, and a case's projection
//! holds every impl of the projection's trait. Each signature that names
//! the trait shares one list in memory, and written whole beside each
//! signature those lists were nearly all of a kept install's bytes: a large
//! workspace's file was 2.2 GB, rayon's `try_for_each` methods alone each
//! carrying the same lists, and a read gave every signature a list of its
//! own. Inside [`Table::within`], a list is written whole where a write
//! first names it and as its place there after, and a read gives every
//! signature that names one place the same allocation. A place is the
//! list's turn among those written, so one table serves every value of a
//! file, read in the order they were written. Outside a table, and in a
//! digest, a list is written and read whole.

use crate::host::signature::{Case, Pattern};
use crate::Shared;
use serde::de::Error as _;
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::cell::RefCell;
use std::collections::HashMap;

/// One projection case: a type the projected type may be, with the
/// associated type there.
type Pair = (Pattern, Pattern);

thread_local! {
    /// The table of the write or read under way (`Table::within`).
    static TABLE: RefCell<Option<Table>> = const { RefCell::new(None) };
}

/// The lists one file's values name, by place.
#[derive(Default)]
pub struct Table {
    relations: Places<Case>,
    projections: Places<Pair>,
}

/// The lists of one kind, in the order they were written whole. A list is
/// found by its allocation, which the table holds, so none is freed and
/// its address taken by another while the table lives.
struct Places<E> {
    lists: Vec<Shared<[E]>>,
    by_allocation: HashMap<*const [E], u32>,
}

impl<E> Default for Places<E> {
    fn default() -> Self {
        Self {
            lists: Vec::new(),
            by_allocation: HashMap::new(),
        }
    }
}

impl<E> Places<E> {
    /// The place `list` has, when it was written whole already.
    fn place(&self, list: &Shared<[E]>) -> Option<u32> {
        self.by_allocation.get(&Shared::as_ptr(list)).copied()
    }

    /// Give `list`, just written or read whole, the next place.
    fn keep(&mut self, list: &Shared<[E]>) -> Result<(), TooMany> {
        let place = u32::try_from(self.lists.len()).map_err(|_| TooMany)?;
        self.lists.push(Shared::clone(list));
        self.by_allocation.insert(Shared::as_ptr(list), place);
        Ok(())
    }
}

/// A file names more lists than a place counts.
#[derive(Debug, thiserror::Error)]
#[error("a file of stored values names 2^32 case lists")]
struct TooMany;

/// A list as a write inside a table gives it.
#[derive(Serialize)]
enum Written<'a, E> {
    /// The list, at the first signature that names it.
    Whole(&'a [E]),
    /// The place of a list written whole before.
    Placed(u32),
}

/// What [`Written`] reads back as.
#[derive(Deserialize)]
#[serde(bound(deserialize = "Shared<[E]>: Deserialize<'de>"))]
enum Read<E> {
    Whole(Shared<[E]>),
    Placed(u32),
}

impl Table {
    /// What `f` gives, writing and reading each case list by this table.
    /// The table that was current comes back as `f` ends or unwinds.
    pub fn within<R>(&mut self, f: impl FnOnce() -> R) -> R {
        /// Takes the table back from the thread, and puts the earlier one
        /// there.
        struct Restore<'a> {
            table: &'a mut Table,
            earlier: Option<Table>,
        }

        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                if let Some(table) = TABLE.replace(self.earlier.take()) {
                    *self.table = table;
                }
            }
        }

        let earlier = TABLE.replace(Some(std::mem::take(self)));
        let _restore = Restore {
            table: self,
            earlier,
        };
        f()
    }
}

/// Write `cases` by the places `kind` picks of the table under way.
fn serialize<E: Serialize, S: Serializer>(
    cases: &Shared<[E]>,
    kind: fn(&mut Table) -> &mut Places<E>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if super::is_digesting() {
        return cases.serialize(serializer);
    }
    // No borrow of the table is held while a list is written: its own
    // cases' lists take places in it meanwhile.
    let placed = TABLE.with_borrow_mut(|table| Some(kind(table.as_mut()?).place(cases)));
    match placed {
        None => cases.serialize(serializer),
        Some(Some(place)) => Written::<E>::Placed(place).serialize(serializer),
        Some(None) => {
            let written = Written::Whole(&**cases).serialize(serializer)?;
            TABLE
                .with_borrow_mut(|table| table.as_mut().map(|table| kind(table).keep(cases)))
                .transpose()
                .map_err(S::Error::custom)?;
            Ok(written)
        }
    }
}

/// Read a list [`serialize`] wrote, by the places `kind` picks of the
/// table under way.
fn deserialize<'de, E, D: Deserializer<'de>>(
    kind: fn(&mut Table) -> &mut Places<E>,
    deserializer: D,
) -> Result<Shared<[E]>, D::Error>
where
    Shared<[E]>: Deserialize<'de>,
{
    if TABLE.with_borrow(Option::is_none) {
        return Shared::<[E]>::deserialize(deserializer);
    }
    match Read::<E>::deserialize(deserializer)? {
        Read::Whole(list) => {
            TABLE
                .with_borrow_mut(|table| table.as_mut().map(|table| kind(table).keep(&list)))
                .transpose()
                .map_err(D::Error::custom)?;
            Ok(list)
        }
        Read::Placed(place) => TABLE
            .with_borrow_mut(|table| {
                let lists = &kind(table.as_mut()?).lists;
                lists.get(usize::try_from(place).ok()?).cloned()
            })
            .ok_or_else(|| D::Error::custom(format!("no case list has place {place}"))),
    }
}

/// The `serde(serialize_with)` form of a relation's cases.
pub(crate) fn serialize_relation<S: Serializer>(
    cases: &Shared<[Case]>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serialize(cases, |table| &mut table.relations, serializer)
}

/// The `serde(deserialize_with)` form of a relation's cases.
pub(crate) fn deserialize_relation<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Shared<[Case]>, D::Error> {
    deserialize(|table| &mut table.relations, deserializer)
}

/// The `serde(serialize_with)` form of a projection's cases.
pub(crate) fn serialize_projection<S: Serializer>(
    cases: &Shared<[Pair]>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serialize(cases, |table| &mut table.projections, serializer)
}

/// The `serde(deserialize_with)` form of a projection's cases.
pub(crate) fn deserialize_projection<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Shared<[Pair]>, D::Error> {
    deserialize(|table| &mut table.projections, deserializer)
}

#[cfg(test)]
mod tests {
    use super::Table;
    use crate::host::signature::{Case, Pattern, Projection, Relation};
    use crate::Shared;

    /// Two relations of one trait, as two signatures that name it hold
    /// them: one list of cases, whose projection's list they share too.
    fn relations() -> Vec<Relation> {
        let pairs = Shared::<[(Pattern, Pattern)]>::from([(Pattern::Unit, Pattern::Variable(0))]);
        let projection =
            |ty| Projection::new(ty, Pattern::Variable(1), Shared::clone(&pairs), None);
        let cases =
            Shared::<[Case]>::from([Case::new(Pattern::Unit, Box::new([Pattern::Variable(0)]))
                .with_projections(Box::new([
                    projection(Pattern::Variable(0)),
                    projection(Pattern::Variable(2)),
                ]))]);
        ["T", "R"]
            .into_iter()
            .map(|parameter| Relation::new(parameter, Box::new([]), Shared::clone(&cases)))
            .collect()
    }

    /// A list two signatures share is written once inside a table, and a
    /// read gives both the same allocation; the values of a file written
    /// one after another read back so through one table. Outside a table
    /// each list is written whole, as before.
    #[test]
    fn a_list_two_signatures_share_is_written_once_and_read_shared() {
        let relations = relations();
        let whole = serde_json::to_string(&relations).expect("the relations write whole");
        let mut writing = Table::default();
        let values = relations
            .iter()
            .map(|relation| writing.within(|| serde_json::to_string(relation)))
            .collect::<Result<Vec<_>, _>>()
            .expect("the relations write by place");
        assert!(
            values[0].len() > values[1].len(),
            "the second names a place"
        );
        assert!(values.concat().len() < whole.len());
        let mut reading = Table::default();
        let read = values
            .iter()
            .map(|value| reading.within(|| serde_json::from_str::<Relation>(value)))
            .collect::<Result<Vec<_>, _>>()
            .expect("the relations read by place");
        assert_eq!(read, relations);
        assert!(std::ptr::eq(read[0].cases(), read[1].cases()));
        let projections = read[0].cases()[0].projections();
        assert!(std::ptr::eq(projections[0].cases(), projections[1].cases()));
        // No table is left on the thread.
        assert_eq!(
            serde_json::to_string(&relations).expect("the relations write whole"),
            whole
        );
        let apart = serde_json::from_str::<Vec<Relation>>(&whole).expect("the relations read");
        assert_eq!(apart, relations);
        assert!(!std::ptr::eq(apart[0].cases(), apart[1].cases()));
    }
}
