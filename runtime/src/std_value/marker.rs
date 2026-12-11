//! The ids of keys with no real id (D1191.3): a program type without a
//! mirror, an instance over one, or a type the floor can't export takes
//! the next marker, `TypeId::of::<Marker<HIGH, LOW>>()` of a marker type
//! the runtime compiled. Marker types hold no values. A slot is never
//! reused, since native code may keep a copy of its id in a map.
//!
//! Desktop carries 65,536 markers and /play 4,096. The observation that
//! would need one more panics naming its type, and the save that made it
//! still reloads. Refilling desktop's pool from a background piece of
//! marker types below a low-water mark is not built yet.

use std::any::TypeId;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A marker type: slot `HIGH * 256 + LOW`'s.
struct Marker<const HIGH: u8, const LOW: u8>;

/// The 256 markers of row `HIGH`, by `LOW`'s high and low nibbles.
struct Row<const HIGH: u8>;

/// `[$m!($high, 0), .., $m!($high, 15)]`.
macro_rules! sixteen {
    ($m:ident, $high:literal) => {
        [
            $m!($high, 0),
            $m!($high, 1),
            $m!($high, 2),
            $m!($high, 3),
            $m!($high, 4),
            $m!($high, 5),
            $m!($high, 6),
            $m!($high, 7),
            $m!($high, 8),
            $m!($high, 9),
            $m!($high, 10),
            $m!($high, 11),
            $m!($high, 12),
            $m!($high, 13),
            $m!($high, 14),
            $m!($high, 15),
        ]
    };
}

/// The id of marker `LOW = $high * 16 + $low` of the row being made.
macro_rules! cell {
    ($high:literal, $low:literal) => {
        TypeId::of::<Marker<HIGH, { $high * 16 + $low }>>()
    };
}

/// The reader of row `$high * 16 + $low`.
macro_rules! row {
    ($high:literal, $low:literal) => {
        read::<{ $high * 16 + $low }>
    };
}

impl<const HIGH: u8> Row<HIGH> {
    const IDS: [[TypeId; 16]; 16] = [
        sixteen!(cell, 0),
        sixteen!(cell, 1),
        sixteen!(cell, 2),
        sixteen!(cell, 3),
        sixteen!(cell, 4),
        sixteen!(cell, 5),
        sixteen!(cell, 6),
        sixteen!(cell, 7),
        sixteen!(cell, 8),
        sixteen!(cell, 9),
        sixteen!(cell, 10),
        sixteen!(cell, 11),
        sixteen!(cell, 12),
        sixteen!(cell, 13),
        sixteen!(cell, 14),
        sixteen!(cell, 15),
    ];
}

/// The id of marker `low` of row `HIGH`.
fn read<const HIGH: u8>(low: u8) -> TypeId {
    Row::<HIGH>::IDS[usize::from(low >> 4)][usize::from(low & 15)]
}

/// A row's reader: the id of its marker at a `LOW`.
type Reader = fn(u8) -> TypeId;

/// Each row's reader, sixteen rows to a group.
#[cfg(not(target_arch = "wasm32"))]
static ROWS: [[Reader; 16]; 16] = [
    sixteen!(row, 0),
    sixteen!(row, 1),
    sixteen!(row, 2),
    sixteen!(row, 3),
    sixteen!(row, 4),
    sixteen!(row, 5),
    sixteen!(row, 6),
    sixteen!(row, 7),
    sixteen!(row, 8),
    sixteen!(row, 9),
    sixteen!(row, 10),
    sixteen!(row, 11),
    sixteen!(row, 12),
    sixteen!(row, 13),
    sixteen!(row, 14),
    sixteen!(row, 15),
];
#[cfg(target_arch = "wasm32")]
static ROWS: [[Reader; 16]; 1] = [sixteen!(row, 0)];

/// How many markers this target carries.
pub const CAPACITY: usize = ROWS.len() * 16 * 256;

/// The next slot to give.
static NEXT: AtomicUsize = AtomicUsize::new(0);

/// The next marker's id, `None` once every slot is given.
pub(crate) fn next() -> Option<TypeId> {
    let slot = NEXT.fetch_add(1, Ordering::Relaxed);
    let row = ROWS.get(slot >> 12)?.get((slot >> 8) & 15)?;
    Some(row(slot.to_le_bytes()[0]))
}
