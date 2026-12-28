//! Relation and projection case lists an encoding writes once.
//!
//! A relation's cases are every impl of its trait, and a case's projection
//! holds every impl of the projection's trait: rayon's `ParallelIterator`
//! has hundreds, and each method signature that names the trait carries
//! them all. Written whole beside each signature, those lists were nearly
//! all of a classified layer's bytes (a 69 MB record for one impl of
//! rayon's `Filter`). Inside [`write`], a relation or a projection writes
//! its list as its place in a table the caller writes once beside the
//! encoding; inside [`Lists::read`], it reads that place, and every
//! signature of one list shares one allocation. Outside both, a list is
//! written and read whole, as the canonical contract writes it. Inside
//! [`shared`], a list is read whole and every equal list read shares one
//! allocation, as the classification that wrote the contract held them.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use serde::de::{self, Error as _};
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::value::RawValue;

use super::convert::Type;
use super::signature::Case;

/// One projection case: a type the projected type may be, with the
/// associated type there.
type Pair = (Type, Type);

/// The table of the encoding under way on this thread.
enum Table {
    /// Lists take places as an encoding first names them.
    Writing {
        relations: Box<Places<[Case]>>,
        projections: Box<Places<[Pair]>>,
    },
    /// The lists of the encoding being read, by place.
    Reading(Lists),
    /// Each distinct list read whole so far.
    Sharing {
        relations: BTreeSet<Arc<[Case]>>,
        projections: BTreeSet<Arc<[Pair]>>,
    },
}

/// The list in `held` equal to `list`, held there first when none is.
fn held<T: Ord>(held: &mut BTreeSet<Arc<[T]>>, list: Arc<[T]>) -> Arc<[T]> {
    if let Some(equal) = held.get(&*list) {
        return Arc::clone(equal);
    }
    held.insert(Arc::clone(&list));
    list
}

/// The places one kind of list took, as it is written. A list is found by
/// its allocation, and an equal list in another allocation takes the same
/// place.
struct Places<T: ?Sized> {
    by_allocation: HashMap<*const T, u32>,
    by_value: BTreeMap<Arc<T>, u32>,
    /// Each distinct list, by place.
    lists: Vec<Arc<T>>,
    /// Each allocation `by_allocation` names, so none is freed and its
    /// address reused while the table lives.
    held: Vec<Arc<T>>,
}

impl<T: ?Sized + Ord> Places<T> {
    fn new() -> Self {
        Self {
            by_allocation: HashMap::new(),
            by_value: BTreeMap::new(),
            lists: Vec::new(),
            held: Vec::new(),
        }
    }

    /// The place of `list`, taken at its first.
    fn place(&mut self, list: &Arc<T>) -> Result<u32, &'static str> {
        if let Some(place) = self.by_allocation.get(&Arc::as_ptr(list)) {
            return Ok(*place);
        }
        let place = match self.by_value.get(&**list) {
            Some(place) => *place,
            None => {
                let place = u32::try_from(self.lists.len())
                    .map_err(|_| "an encoding names 2^32 case lists")?;
                self.lists.push(Arc::clone(list));
                self.by_value.insert(Arc::clone(list), place);
                place
            }
        };
        self.held.push(Arc::clone(list));
        self.by_allocation.insert(Arc::as_ptr(list), place);
        Ok(place)
    }
}

/// Every list an encoding's relations and projections name, each once, by
/// place.
#[derive(Clone, Default)]
pub struct Lists {
    relations: Box<[Arc<[Case]>]>,
    projections: Box<[Arc<[Pair]>]>,
}

/// The lists an encoding wrote, as [`write`] gives them: the projections'
/// first, as the relations' cases name them.
#[derive(Serialize)]
pub struct Written {
    projections: Box<RawValue>,
    relations: Box<RawValue>,
    #[serde(skip)]
    empty: bool,
}

impl Written {
    /// Whether the encoding named no list.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.empty
    }
}

std::thread_local! {
    static TABLE: RefCell<Option<Table>> = const { RefCell::new(None) };
}

/// Puts back the table that was current when it was made, as its scope
/// ends, by return or unwind.
struct Scope {
    /// The table to put back, while it is not back yet.
    previous: Option<Option<Table>>,
}

impl Scope {
    fn enter(table: Table) -> Self {
        Self {
            previous: Some(TABLE.with(|current| current.replace(Some(table)))),
        }
    }

    /// Put the previous table back and return this scope's.
    fn finish(mut self) -> Option<Table> {
        let previous = self.previous.take().flatten();
        TABLE.with(|current| current.replace(previous))
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            TABLE.with(|current| current.replace(previous));
        }
    }
}

/// Run `encode`, which serializes, with each relation's and projection's
/// cases written as their place in a table. Returns what it returned and
/// the lists, by place.
///
/// # Errors
///
/// When the lists can't be written.
pub fn write<T>(encode: impl FnOnce() -> T) -> serde_json::Result<(T, Written)> {
    let scope = Scope::enter(Table::Writing {
        relations: Box::new(Places::new()),
        projections: Box::new(Places::new()),
    });
    let encoded = encode();
    // The relations' lists are written while the table is still current:
    // their cases' projections take places in it.
    let relations = TABLE.with(|current| match &mut *current.borrow_mut() {
        Some(Table::Writing { relations, .. }) => std::mem::take(&mut relations.lists),
        _ => Vec::new(),
    });
    let written = serde_json::value::to_raw_value(&relations);
    let projections = match scope.finish() {
        Some(Table::Writing { projections, .. }) => projections.lists,
        _ => Vec::new(),
    };
    Ok((
        encoded,
        Written {
            empty: relations.is_empty() && projections.is_empty(),
            projections: serde_json::value::to_raw_value(&projections)?,
            relations: written?,
        },
    ))
}

/// Run `decode`, which deserializes an encoding that wrote each list
/// whole, with every equal list it reads sharing one allocation: a large
/// workspace's contract names a few hundred distinct lists some thousands
/// of times each.
pub fn shared<T>(decode: impl FnOnce() -> T) -> T {
    let scope = Scope::enter(Table::Sharing {
        relations: BTreeSet::new(),
        projections: BTreeSet::new(),
    });
    let decoded = decode();
    drop(scope);
    decoded
}

impl Lists {
    /// Run `decode`, which deserializes an encoding [`write`] made, with
    /// each list read as its place in these lists.
    pub fn read<T>(self, decode: impl FnOnce() -> T) -> T {
        self.read_back(decode).0
    }

    /// [`Self::read`], giving these lists back beside what `decode` gave.
    fn read_back<T>(self, decode: impl FnOnce() -> T) -> (T, Self) {
        let scope = Scope::enter(Table::Reading(self));
        let decoded = decode();
        match scope.finish() {
            Some(Table::Reading(lists)) => (decoded, lists),
            _ => (decoded, Self::default()),
        }
    }
}

impl<'de> Deserialize<'de> for Lists {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_struct("Written", &["projections", "relations"], Visitor)
    }
}

/// Reads [`Written`]: the projections' lists, then the relations', whose
/// cases name places among the projections'.
struct Visitor;

impl<'de> de::Visitor<'de> for Visitor {
    type Value = Lists;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("case lists")
    }

    fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Lists, A::Error> {
        let mut lists = Lists::default();
        while let Some(field) = map.next_key::<Box<str>>()? {
            match &*field {
                "projections" => lists.projections = map.next_value()?,
                "relations" => {
                    let (relations, back) = std::mem::take(&mut lists)
                        .read_back(|| map.next_value::<Box<[Arc<[Case]>]>>());
                    lists = back;
                    lists.relations = relations?;
                }
                _ => {
                    map.next_value::<de::IgnoredAny>()?;
                }
            }
        }
        Ok(lists)
    }
}

/// The `serde(serialize_with)` form of a relation's cases.
pub(super) fn serialize_relation<S: Serializer>(
    cases: &Arc<[Case]>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    // Placing a list never comes back to the table: no list is serialized
    // while it is placed.
    let place = TABLE.with(|current| match &mut *current.borrow_mut() {
        Some(Table::Writing { relations, .. }) => Some(relations.place(cases)),
        _ => None,
    });
    match place.transpose().map_err(S::Error::custom)? {
        Some(place) => serializer.serialize_u32(place),
        None => cases.serialize(serializer),
    }
}

/// The `serde(deserialize_with)` form of a relation's cases.
pub(super) fn deserialize_relation<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Arc<[Case]>, D::Error> {
    let reading = TABLE.with(|current| matches!(&*current.borrow(), Some(Table::Reading(_))));
    if !reading {
        // No borrow of the table is held while a list is read: its own
        // cases' lists are looked for in it meanwhile.
        let list = Arc::<[Case]>::deserialize(deserializer)?;
        return Ok(TABLE.with(|current| match &mut *current.borrow_mut() {
            Some(Table::Sharing { relations, .. }) => held(relations, list),
            _ => list,
        }));
    }
    let place = u32::deserialize(deserializer)?;
    TABLE
        .with(|current| match &*current.borrow() {
            Some(Table::Reading(lists)) => lists.relations.get(place as usize).cloned(),
            _ => None,
        })
        .ok_or_else(|| D::Error::custom(format!("no relation's cases have place {place}")))
}

/// The `serde(serialize_with)` form of a projection's cases.
pub(super) fn serialize_projection<S: Serializer>(
    cases: &Arc<[Pair]>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let place = TABLE.with(|current| match &mut *current.borrow_mut() {
        Some(Table::Writing { projections, .. }) => Some(projections.place(cases)),
        _ => None,
    });
    match place.transpose().map_err(S::Error::custom)? {
        Some(place) => serializer.serialize_u32(place),
        None => cases.serialize(serializer),
    }
}

/// The `serde(deserialize_with)` form of a projection's cases.
pub(super) fn deserialize_projection<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Arc<[Pair]>, D::Error> {
    let reading = TABLE.with(|current| matches!(&*current.borrow(), Some(Table::Reading(_))));
    if !reading {
        // No borrow of the table is held while a list is read: its own
        // cases' lists are looked for in it meanwhile.
        let list = Arc::<[Pair]>::deserialize(deserializer)?;
        return Ok(TABLE.with(|current| match &mut *current.borrow_mut() {
            Some(Table::Sharing { projections, .. }) => held(projections, list),
            _ => list,
        }));
    }
    let place = u32::deserialize(deserializer)?;
    TABLE
        .with(|current| match &*current.borrow() {
            Some(Table::Reading(lists)) => lists.projections.get(place as usize).cloned(),
            _ => None,
        })
        .ok_or_else(|| D::Error::custom(format!("no projection's cases have place {place}")))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::convert::Type;
    use super::super::signature::{Case, Projection, Relation, IMPL_PARAMETER};

    /// Each signature's own allocation of an equal list, as two
    /// classifications of one trait's impls give.
    fn relation(parameter: u32) -> Relation {
        let projection = Projection::new(
            Type::Parameter(IMPL_PARAMETER),
            Type::Parameter(IMPL_PARAMETER | 1),
            Arc::from([(Type::Unit, Type::Never)]),
        );
        Relation::new(
            parameter,
            Box::new([Type::Parameter(1)]),
            Arc::from([
                Case::new(Type::Unit, Box::new([Type::Never])),
                Case::new(Type::Never, Box::new([Type::Unit]))
                    .with_projections(Box::new([projection])),
            ]),
        )
    }

    /// Relations of equal cases, each its own allocation, write the cases
    /// and their projection's once and read back equal, sharing one
    /// allocation; outside a table each writes its cases whole.
    #[test]
    fn an_encoding_writes_each_case_list_once_and_reads_it_shared() {
        let relations = [relation(0), relation(2)];
        let (encoded, lists) = super::write(|| serde_json::to_string(&relations)).unwrap();
        let encoded = encoded.unwrap();
        let lists = serde_json::to_string(&lists).unwrap();
        assert!(!encoded.contains("Never"), "no case is written inline");
        assert_eq!(lists.matches("\"Never\"").count(), 3, "each list once");

        let lists: super::Lists = serde_json::from_str(&lists).unwrap();
        let read: Vec<Relation> = lists.read(|| serde_json::from_str(&encoded)).unwrap();
        assert_eq!(read, relations);
        assert!(std::ptr::eq(read[0].cases(), read[1].cases()));

        let whole = serde_json::to_string(&relations).unwrap();
        assert_eq!(whole.matches("\"Never\"").count(), 6);
        let read: Vec<Relation> = serde_json::from_str(&whole).unwrap();
        assert_eq!(read, relations);
    }

    /// Two items naming one list, each written whole as the canonical
    /// contract writes it, decode to one allocation inside `shared`, the
    /// cases' and their projection's, and to one each outside it.
    #[test]
    fn equal_lists_read_whole_share_one_allocation() {
        let relations = [relation(0), relation(2)];
        let whole = serde_json::to_string(&relations).unwrap();
        let read: Vec<Relation> = super::shared(|| serde_json::from_str(&whole)).unwrap();
        assert_eq!(read, relations);
        assert!(std::ptr::eq(read[0].cases(), read[1].cases()));
        let projection =
            |relation: &Relation| relation.cases()[1].projections()[0].cases().as_ptr();
        assert_eq!(projection(&read[0]), projection(&read[1]));
        assert_eq!(serde_json::to_string(&read).unwrap(), whole);
        let apart: Vec<Relation> = serde_json::from_str(&whole).unwrap();
        assert!(!std::ptr::eq(apart[0].cases(), apart[1].cases()));
    }
}
