//! `std::borrow::Cow<'_, B>`, std's clone-on-write pointer: a borrowed `B`
//! or its owned form. Its impls (`Deref`, `Clone`, `PartialEq`, `Display`,
//! `From`) and `B`'s `ToOwned::Owned` come from std's table (D711); this
//! module is their execution mapping.
//!
//! At runtime a `Cow` is a [`Value`]: its variant and its payload. The
//! borrowed `B` and the owned value have one runtime form (a `&str` and a
//! `String` are one string, a `&[T]` and a `Vec<T>` one array), so `Deref`
//! and `into_owned` read the payload as it is, and `==`, ordering and
//! `Debug` of a `Cow` are its payload's, as std's impls are `B`'s.

use crate::Dynamic;

/// A `Cow` at runtime.
#[derive(Clone, Debug)]
pub(crate) enum Value {
    Borrowed(Dynamic),
    Owned(Dynamic),
}

impl Value {
    /// The borrowed or owned value.
    pub(crate) fn payload(&self) -> &Dynamic {
        match self {
            Self::Borrowed(value) | Self::Owned(value) => value,
        }
    }

    pub(crate) fn into_payload(self) -> Dynamic {
        match self {
            Self::Borrowed(value) | Self::Owned(value) => value,
        }
    }
}

/// The payload of a runtime `Cow`, which `==`, ordering and `Debug` read in
/// its place; `None` for another value.
pub(crate) fn payload(value: &Dynamic) -> Option<Dynamic> {
    value.read_lock::<Value>().map(|cow| cow.payload().clone())
}

/// A program's `Cow<str>` as a crate's `Cow<'_, str>` input takes it: its
/// text, which a generated binding takes as it takes a `String` (#1390).
/// Another value, as the `String` a crate struct's `Cow<str>` field is
/// given, is itself.
pub fn text(value: Dynamic) -> Dynamic {
    value
        .try_cast_result::<Value>()
        .map_or_else(|value| value, Value::into_payload)
}
