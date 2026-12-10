//! std's `any::TypeId` for Rawr code: Rust's own value, held by value as
//! `Duration` is, with std's `Eq`, `Ord`, `Hash` and `Debug` (D1191.5). A
//! crate takes and gives it as itself, as iced_core's `Tag` holds one.
//! rawr never makes an id's bits: an id is Rust's own `TypeId::of` of a
//! type the floor or the runtime compiled (`std_value::type_id`).

use std::any::TypeId;

use super::held::{self, Held};
use crate::capability;

/// The types the module holds.
pub(super) const HELD: [Held; 1] = [Held::Value(held::Value {
    std: "std::any::TypeId",
    parameters: &[],
    lent: &[],
    also: &[],
    register: |builder, path, parameters, capabilities| {
        crate::host::value::register_ordering::<TypeId>();
        builder
            .value_type::<TypeId>(path, parameters, capabilities)
            .map(drop)
    },
    crosses: true,
    runs: &[
        capability::Kind::Debug,
        capability::Kind::Clone,
        capability::Kind::Copy,
        capability::Kind::PartialEq,
        capability::Kind::Eq,
        capability::Kind::PartialOrd,
        capability::Kind::Ord,
        capability::Kind::Hash,
        capability::Kind::Send,
        capability::Kind::Static,
    ],
})];

/// Register `Debug` for each type.
pub(crate) fn register_debug() {
    crate::host::debug::register::<TypeId>();
}
