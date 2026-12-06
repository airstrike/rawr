//! Item and type bodies a kept facade layer writes once.
//!
//! Each path to a crate's item carries its own contribution, and each
//! contribution's items and types carry their body whole: an item that
//! re-exports reach at many paths, as iced's widgets are, is one body
//! written at each of them. In a classified layer those copies were nearly
//! all of its bytes (iced_core's facade entry: 76 MB of ops, 1.4 MB of
//! them distinct). Inside [`Bodies::write`], an item or type writes its
//! path and its body's place in a table the caller writes once beside the
//! layer; inside [`Bodies::read`], it reads that place, and every path of one body shares
//! one allocation. Outside both, each is written and read whole, as a
//! plan's table writes them (`facade::table`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use serde::de::Error as _;
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::value::RawValue;

use super::{Item, ItemBody, TypeBody, TypeDefinition};

/// The bodies of the encoding under way on this thread.
enum Table {
    /// Bodies take places as an encoding first names them. A body is found
    /// by its allocation, and one written the same from another allocation
    /// takes the same place.
    Writing {
        items: Box<Places<ItemBody>>,
        types: Box<Places<TypeBody>>,
    },
    /// The bodies of the encoding being read, by place.
    Reading(Bodies),
}

/// The places one kind of body took, as it is written.
struct Places<B> {
    by_allocation: HashMap<*const B, u32>,
    by_text: HashMap<Box<str>, u32>,
    written: Vec<Box<RawValue>>,
    /// Each allocation `by_allocation` names, so none is freed and its
    /// address reused while the table lives.
    held: Vec<Arc<B>>,
}

impl<B: Serialize> Places<B> {
    fn new() -> Self {
        Self {
            by_allocation: HashMap::new(),
            by_text: HashMap::new(),
            written: Vec::new(),
            held: Vec::new(),
        }
    }

    /// The place of `body`, written at its first.
    fn place(&mut self, body: &Arc<B>) -> serde_json::Result<u32> {
        if let Some(place) = self.by_allocation.get(&Arc::as_ptr(body)) {
            return Ok(*place);
        }
        let text = serde_json::value::to_raw_value(&**body)?;
        let place = match self.by_text.get(text.get()) {
            Some(place) => *place,
            None => {
                let place = u32::try_from(self.written.len()).map_err(|_| {
                    <serde_json::Error as serde::ser::Error>::custom("a layer holds 2^32 bodies")
                })?;
                self.by_text.insert(text.get().into(), place);
                self.written.push(text);
                place
            }
        };
        self.held.push(Arc::clone(body));
        self.by_allocation.insert(Arc::as_ptr(body), place);
        Ok(place)
    }
}

/// Every body a layer's items and types name, each once, by place.
#[derive(Default, Deserialize)]
pub struct Bodies {
    items: Box<[Arc<ItemBody>]>,
    types: Box<[Arc<TypeBody>]>,
}

/// The bodies an encoding wrote, as [`Bodies::write`] gives them.
#[derive(Serialize)]
pub struct Written {
    items: Box<[Box<RawValue>]>,
    types: Box<[Box<RawValue>]>,
}

impl Written {
    /// Whether the encoding named no body.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.types.is_empty()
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

impl Bodies {
    /// Run `encode`, which serializes, with each item's and type's body
    /// written as its place in a table. Returns what it returned and the
    /// bodies, by place.
    pub fn write<T>(encode: impl FnOnce() -> T) -> (T, Written) {
        let scope = Scope::enter(Table::Writing {
            items: Box::new(Places::new()),
            types: Box::new(Places::new()),
        });
        let encoded = encode();
        let written = match scope.finish() {
            Some(Table::Writing { items, types }) => Written {
                items: items.written.into_boxed_slice(),
                types: types.written.into_boxed_slice(),
            },
            _ => Written {
                items: Box::default(),
                types: Box::default(),
            },
        };
        (encoded, written)
    }

    /// Run `decode`, which deserializes an encoding [`Self::write`] made,
    /// with each body read as its place in these bodies.
    pub fn read<T>(self, decode: impl FnOnce() -> T) -> T {
        let scope = Scope::enter(Table::Reading(self));
        let decoded = decode();
        drop(scope);
        decoded
    }
}

/// An item or a type as a table writes it: its path, and its body's place.
#[derive(Serialize, Deserialize)]
struct Placed<P> {
    path: P,
    body: u32,
}

/// An item or a type: a path, and a body a table places.
trait Entry: Serialize + for<'de> Deserialize<'de> {
    type Body: Serialize;
    fn path(&self) -> &str;
    fn body(&self) -> &Arc<Self::Body>;
    fn at(path: Box<str>, body: Arc<Self::Body>) -> Self;
    /// The places a table being written gave this kind of body.
    fn places(table: &mut Table) -> Option<&mut Places<Self::Body>>;
    /// The bodies of this kind a table being read holds.
    fn bodies(table: &Table) -> Option<&[Arc<Self::Body>]>;
}

impl Entry for Item {
    type Body = ItemBody;
    fn path(&self) -> &str {
        &self.path
    }
    fn body(&self) -> &Arc<ItemBody> {
        &self.body
    }
    fn at(path: Box<str>, body: Arc<ItemBody>) -> Self {
        Self { path, body }
    }
    fn places(table: &mut Table) -> Option<&mut Places<ItemBody>> {
        match table {
            Table::Writing { items, .. } => Some(&mut **items),
            Table::Reading(_) => None,
        }
    }
    fn bodies(table: &Table) -> Option<&[Arc<ItemBody>]> {
        match table {
            Table::Reading(bodies) => Some(&bodies.items),
            Table::Writing { .. } => None,
        }
    }
}

impl Entry for TypeDefinition {
    type Body = TypeBody;
    fn path(&self) -> &str {
        &self.path
    }
    fn body(&self) -> &Arc<TypeBody> {
        &self.body
    }
    fn at(path: Box<str>, body: Arc<TypeBody>) -> Self {
        Self { path, body }
    }
    fn places(table: &mut Table) -> Option<&mut Places<TypeBody>> {
        match table {
            Table::Writing { types, .. } => Some(&mut **types),
            Table::Reading(_) => None,
        }
    }
    fn bodies(table: &Table) -> Option<&[Arc<TypeBody>]> {
        match table {
            Table::Reading(bodies) => Some(&bodies.types),
            Table::Writing { .. } => None,
        }
    }
}

/// `entry` as its path and its body's place while a table is written,
/// else whole.
fn serialize<E: Entry, S: Serializer>(entry: &E, serializer: S) -> Result<S::Ok, S::Error> {
    // Placing a body never comes back to the table: a body holds no item
    // or type.
    let place = TABLE.with(|current| {
        current
            .borrow_mut()
            .as_mut()
            .and_then(E::places)
            .map(|places| places.place(entry.body()))
    });
    match place.transpose().map_err(S::Error::custom)? {
        Some(body) => Placed {
            path: entry.path(),
            body,
        }
        .serialize(serializer),
        None => entry.serialize(serializer),
    }
}

/// An entry [`serialize`] wrote: by its body's place while a table is
/// read, else whole.
fn deserialize<'de, E: Entry, D: Deserializer<'de>>(deserializer: D) -> Result<E, D::Error> {
    let reading = TABLE.with(|current| current.borrow().as_ref().and_then(E::bodies).is_some());
    if !reading {
        return E::deserialize(deserializer);
    }
    let placed = Placed::<Box<str>>::deserialize(deserializer)?;
    let body = TABLE
        .with(|current| {
            current
                .borrow()
                .as_ref()
                .and_then(E::bodies)
                .and_then(|bodies| bodies.get(placed.body as usize).cloned())
        })
        .ok_or_else(|| D::Error::custom(format!("no body has place {}", placed.body)))?;
    Ok(E::at(placed.path, body))
}

/// The `serde(serialize_with)` form of a contribution's item.
pub(super) fn serialize_item<S: Serializer>(item: &Item, serializer: S) -> Result<S::Ok, S::Error> {
    serialize(item, serializer)
}

/// The `serde(deserialize_with)` form of a contribution's item.
pub(super) fn deserialize_item<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Item, D::Error> {
    deserialize(deserializer)
}

/// The `serde(serialize_with)` form of a contribution's type.
pub(super) fn serialize_type<S: Serializer>(
    ty: &TypeDefinition,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serialize(ty, serializer)
}

/// The `serde(deserialize_with)` form of a contribution's type.
pub(super) fn deserialize_type<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<TypeDefinition, D::Error> {
    deserialize(deserializer)
}
