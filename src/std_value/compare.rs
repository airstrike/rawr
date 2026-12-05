//! Rust's `==` of values at runtime.

use crate::types::dynamic::Union;
use crate::Dynamic;

pub(crate) fn equal_value(lhs: &Dynamic, rhs: &Dynamic) -> bool {
    if let (Some(lhs), Some(rhs)) = (
        crate::std_value::cell::value(lhs),
        crate::std_value::cell::value(rhs),
    ) {
        return equal_value(&lhs, &rhs);
    }
    if let (Some(lhs), Some(rhs)) = (
        crate::std_value::counted::value(lhs),
        crate::std_value::counted::value(rhs),
    ) {
        return equal_value(&lhs, &rhs);
    }
    if let (Some(lhs), Some(rhs)) = (
        lhs.read_lock::<std::time::Duration>(),
        rhs.read_lock::<std::time::Duration>(),
    ) {
        return *lhs == *rhs;
    }
    if let (Some(lhs), Some(rhs)) = (
        lhs.read_lock::<crate::Instant>(),
        rhs.read_lock::<crate::Instant>(),
    ) {
        return *lhs == *rhs;
    }
    if let (Some(lhs), Some(rhs)) = (
        lhs.read_lock::<std::cmp::Reverse<Dynamic>>(),
        rhs.read_lock::<std::cmp::Reverse<Dynamic>>(),
    ) {
        return equal_value(&lhs.0, &rhs.0);
    }
    // A `Cow` compares what it derefs to, `Borrowed` or `Owned`.
    if let (Some(lhs), Some(rhs)) = (
        crate::std_value::cow::payload(lhs),
        crate::std_value::cow::payload(rhs),
    ) {
        return equal_value(&lhs, &rhs);
    }
    // Two of std's ranges: one struct's, of equal bounds.
    if let (Some(lhs), Some(rhs)) = (
        crate::std_value::range::read(lhs),
        crate::std_value::range::read(rhs),
    ) {
        let bound = |lhs: &Option<Dynamic>, rhs: &Option<Dynamic>| match (lhs, rhs) {
            (Some(lhs), Some(rhs)) => equal_value(lhs, rhs),
            (lhs, rhs) => lhs.is_none() && rhs.is_none(),
        };
        return lhs.kind == rhs.kind && bound(&lhs.start, &rhs.start) && bound(&lhs.end, &rhs.end);
    }
    if let (Some(lhs), Some(rhs)) = (crate::option::read(lhs), crate::option::read(rhs)) {
        return match (lhs, rhs) {
            (Some(lhs), Some(rhs)) => equal_value(&lhs, &rhs),
            (lhs, rhs) => lhs.is_none() && rhs.is_none(),
        };
    }
    if let (Some(lhs), Some(rhs)) = (crate::result::read(lhs), crate::result::read(rhs)) {
        return match (lhs, rhs) {
            (Ok(lhs), Ok(rhs)) | (Err(lhs), Err(rhs)) => equal_value(&lhs, &rhs),
            _ => false,
        };
    }
    match (&lhs.0, &rhs.0) {
        (Union::Unit(..), Union::Unit(..)) => true,
        (Union::Bool(lhs, ..), Union::Bool(rhs, ..)) => lhs == rhs,
        (Union::Char(lhs, ..), Union::Char(rhs, ..)) => lhs == rhs,
        (Union::Int(lhs, ..), Union::Int(rhs, ..)) => lhs == rhs,
        (Union::Str(lhs, ..), Union::Str(rhs, ..)) => lhs == rhs,
        (Union::Float(lhs, ..), Union::Float(rhs, ..)) => lhs == rhs,
        (Union::Struct(lhs, ..), Union::Struct(rhs, ..)) => {
            lhs.identity() == rhs.identity()
                && lhs.schema() == rhs.schema()
                && lhs.fields().len() == rhs.fields().len()
                && lhs
                    .fields()
                    .iter()
                    .zip(rhs.fields())
                    .all(|(lhs, rhs)| equal_value(lhs, rhs))
        }
        (Union::Enum(lhs, ..), Union::Enum(rhs, ..)) => {
            lhs.identity() == rhs.identity()
                && lhs.schema() == rhs.schema()
                && lhs.variant() == rhs.variant()
                && lhs.payload().len() == rhs.payload().len()
                && lhs
                    .payload()
                    .iter()
                    .zip(rhs.payload())
                    .all(|(lhs, rhs)| equal_value(lhs, rhs))
        }
        // Vectors, arrays and tuples compare element by element.
        (Union::Array(lhs, ..), Union::Array(rhs, ..)) => {
            lhs.len() == rhs.len()
                && lhs
                    .iter()
                    .zip(rhs.iter())
                    .all(|(lhs, rhs)| equal_value(lhs, rhs))
        }
        // An `i128` or a `u128` past `i64`, boxed.
        (Union::Variant(..), Union::Variant(..) | Union::Int(..))
        | (Union::Int(..), Union::Variant(..))
            if let Some(ordering) = crate::std_value::wide::wide_order(lhs, rhs) =>
        {
            ordering == std::cmp::Ordering::Equal
        }
        (Union::Variant(..), Union::Variant(..)) => {
            crate::host::value::host_equal(lhs, rhs).unwrap_or(false)
        }
        _ => false,
    }
}
