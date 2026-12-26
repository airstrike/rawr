//! Relation and projection case lists a facade encoding writes once.
//!
//! A relation's cases are every impl of its trait, and each signature that
//! names the trait carries them all: nom's facade layer was 387 MB, 385 MB
//! of it its relations' cases, 25 distinct lists written 6,866 times.
//! Inside [`write`], a relation or a projection writes its list as its
//! place in a table the caller writes once beside the encoding; inside
//! [`Lists::read`], it reads that place, and every signature of one list
//! shares one allocation. Outside both, a list is written and read whole.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use serde::de::{self, Error as _};
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::value::RawValue;

use super::{Case, Type};

/// One projection case: a type the projected type may be, with the
/// associated type there.
pub(super) type Pair = (Type, Type);

/// The table of the encoding under way on this thread.
enum Table {
    /// Lists take places as an encoding first names them.
    Writing {
        relations: Box<Places<[Case]>>,
        projections: Box<Places<[Pair]>>,
    },
    /// The lists of the encoding being read, by place.
    Reading(Lists),
}

/// The places one kind of list took, as it is written. A list is found by
/// its allocation, and one written the same from another allocation takes
/// the same place.
struct Places<T: ?Sized> {
    by_allocation: HashMap<usize, u32>,
    by_text: HashMap<Box<str>, u32>,
    written: Vec<Box<RawValue>>,
    /// Each allocation `by_allocation` names, so none is freed and its
    /// address reused while the table lives.
    held: Vec<Arc<T>>,
}

impl<T: ?Sized> Places<T> {
    fn new() -> Self {
        Self {
            by_allocation: HashMap::new(),
            by_text: HashMap::new(),
            written: Vec::new(),
            held: Vec::new(),
        }
    }

    /// The place `list` took, when it has one.
    fn get(&self, list: &Arc<T>) -> Option<u32> {
        self.by_allocation
            .get(&Arc::as_ptr(list).cast::<()>().addr())
            .copied()
    }

    /// The place of `list`, whose text is `text`, taken at its first.
    fn place(&mut self, list: &Arc<T>, text: Box<RawValue>) -> Result<u32, &'static str> {
        let place = match self.by_text.get(text.get()) {
            Some(place) => *place,
            None => {
                let place = u32::try_from(self.written.len())
                    .map_err(|_| "an encoding names 2^32 case lists")?;
                self.by_text.insert(text.get().into(), place);
                self.written.push(text);
                place
            }
        };
        self.held.push(Arc::clone(list));
        self.by_allocation
            .insert(Arc::as_ptr(list).cast::<()>().addr(), place);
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
    projections: Box<[Box<RawValue>]>,
    relations: Box<[Box<RawValue>]>,
}

impl Written {
    /// Whether the encoding named no list.
    pub fn is_empty(&self) -> bool {
        self.projections.is_empty() && self.relations.is_empty()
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
pub fn write<T>(encode: impl FnOnce() -> T) -> (T, Written) {
    let scope = Scope::enter(Table::Writing {
        relations: Box::new(Places::new()),
        projections: Box::new(Places::new()),
    });
    let encoded = encode();
    let written = match scope.finish() {
        Some(Table::Writing {
            relations,
            projections,
        }) => Written {
            projections: projections.written.into_boxed_slice(),
            relations: relations.written.into_boxed_slice(),
        },
        _ => Written {
            projections: Box::default(),
            relations: Box::default(),
        },
    };
    (encoded, written)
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

/// A kind of list a table places: a relation's cases or a projection's.
trait List: Serialize + 'static {
    /// The places a table being written gave this kind of list.
    fn places(table: &mut Table) -> Option<&mut Places<Self>>;
    /// The lists of this kind a table being read holds.
    fn lists(table: &Table) -> Option<&[Arc<Self>]>;
}

impl List for [Case] {
    fn places(table: &mut Table) -> Option<&mut Places<Self>> {
        match table {
            Table::Writing { relations, .. } => Some(&mut **relations),
            Table::Reading(_) => None,
        }
    }
    fn lists(table: &Table) -> Option<&[Arc<Self>]> {
        match table {
            Table::Reading(lists) => Some(&lists.relations),
            Table::Writing { .. } => None,
        }
    }
}

impl List for [Pair] {
    fn places(table: &mut Table) -> Option<&mut Places<Self>> {
        match table {
            Table::Writing { projections, .. } => Some(&mut **projections),
            Table::Reading(_) => None,
        }
    }
    fn lists(table: &Table) -> Option<&[Arc<Self>]> {
        match table {
            Table::Reading(lists) => Some(&lists.projections),
            Table::Writing { .. } => None,
        }
    }
}

/// `list` as its place while a table is written, else whole.
fn serialize<L: List + ?Sized, S: Serializer>(
    list: &Arc<L>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    // `None` outside a table; `Some(None)` for a list the table has yet to
    // place.
    let placed = TABLE.with(|current| {
        current
            .borrow_mut()
            .as_mut()
            .and_then(L::places)
            .map(|places| places.get(list))
    });
    let place = match placed {
        None => return list.serialize(serializer),
        Some(Some(place)) => place,
        Some(None) => {
            // The list's text is written with no borrow of the table held:
            // a relation's cases place their projections' lists.
            let text = serde_json::value::to_raw_value(&**list).map_err(S::Error::custom)?;
            TABLE
                .with(|current| {
                    current
                        .borrow_mut()
                        .as_mut()
                        .and_then(L::places)
                        .map(|places| places.place(list, text))
                })
                .ok_or_else(|| S::Error::custom("a case list's table ended as it was written"))?
                .map_err(S::Error::custom)?
        }
    };
    serializer.serialize_u32(place)
}

/// A list [`serialize`] wrote: by its place while a table is read, else
/// whole.
fn deserialize<'de, L, D>(deserializer: D) -> Result<Arc<L>, D::Error>
where
    L: List + ?Sized,
    Arc<L>: Deserialize<'de>,
    D: Deserializer<'de>,
{
    let reading = TABLE.with(|current| current.borrow().as_ref().and_then(L::lists).is_some());
    if !reading {
        return Arc::<L>::deserialize(deserializer);
    }
    let place = u32::deserialize(deserializer)?;
    TABLE
        .with(|current| {
            current
                .borrow()
                .as_ref()
                .and_then(L::lists)
                .and_then(|lists| lists.get(place as usize).cloned())
        })
        .ok_or_else(|| D::Error::custom(format!("no case list has place {place}")))
}

/// The `serde(serialize_with)` form of a relation's cases.
pub(super) fn serialize_relation<S: Serializer>(
    cases: &Arc<[Case]>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serialize(cases, serializer)
}

/// The `serde(deserialize_with)` form of a relation's cases.
pub(super) fn deserialize_relation<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Arc<[Case]>, D::Error> {
    deserialize(deserializer)
}

/// The `serde(serialize_with)` form of a projection's cases.
pub(super) fn serialize_projection<S: Serializer>(
    cases: &Arc<[Pair]>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serialize(cases, serializer)
}

/// The `serde(deserialize_with)` form of a projection's cases.
pub(super) fn deserialize_projection<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Arc<[Pair]>, D::Error> {
    deserialize(deserializer)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::{Case, ImplProjection, Relation, Type};

    /// A relation on `parameter` whose cases are an allocation of its
    /// own, as two signatures of one trait's impls held them.
    fn relation(parameter: &str) -> Relation {
        let projection = ImplProjection {
            ty: Type::Variable(0),
            value: Type::Variable(1),
            cases: Arc::from([(Type::Unit, Type::Never)]),
            associated: None,
        };
        Relation {
            parameter: parameter.into(),
            arguments: Box::new([Type::Parameter("T".into())]),
            cases: Arc::from([
                Case {
                    this: Type::Unit,
                    arguments: Box::new([Type::Never]),
                    projections: Box::default(),
                },
                Case {
                    this: Type::Never,
                    arguments: Box::new([Type::Unit]),
                    projections: Box::new([projection]),
                },
            ]),
            trait_identity: None,
            associated: None,
            std_trait: None,
            exhaustive: false,
        }
    }

    /// Relations of equal cases, each its own allocation, write the cases
    /// and their projection's once and read back as written, sharing one
    /// allocation; outside a table each writes its cases whole.
    #[test]
    fn an_encoding_writes_each_case_list_once_and_reads_it_shared() {
        let relations = [relation("A"), relation("B")];
        let (encoded, lists) = super::write(|| serde_json::to_string(&relations));
        let encoded = encoded.unwrap();
        let lists = serde_json::to_string(&lists).unwrap();
        assert!(!encoded.contains("Never"), "no case is written inline");
        assert_eq!(lists.matches("\"Never\"").count(), 3, "each list once");

        let whole = serde_json::to_string(&relations).unwrap();
        assert_eq!(whole.matches("\"Never\"").count(), 6);
        let lists: super::Lists = serde_json::from_str(&lists).unwrap();
        let read: Vec<Relation> = lists.read(|| serde_json::from_str(&encoded)).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), whole);
        assert!(std::ptr::eq(read[0].cases(), read[1].cases()));
    }
}
