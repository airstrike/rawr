//! A type's `TypeId` for the life of the process (D1191.1): one table,
//! process-wide and append-only, from a type's [`Key`] to its id. An entry
//! is fixed at its first read and never changes in that process, so a
//! `TypeId` native code copied into a map or a widget `Tree` stays true
//! across every save. A cold start is a new process and a new table, and
//! nothing stored holds a raw id (`stored::type_id`).
//!
//! An id is always Rust's own `TypeId::of` of a type some build compiled:
//! rawr never makes an id's bits (D1191.5). A key reads, in order, the
//! entry its first read fixed, the real id the floor exports for its type
//! (D1191.2), the real id of a type the runtime itself compiled
//! ([`Known`]), then the next marker (`marker`, D1191.3). An entry never
//! switches from a marker to a real id: native code may hold the marker's.

use std::any::TypeId;
use std::collections::HashMap;
use std::sync::{LazyLock, PoisonError, RwLock};

/// A type as `TypeId::of` observes it: its canonical identity with its
/// type and const arguments, lifetimes erased as rustc erases them
/// (D1143.5). The lowering writes it (`type_id.rs`), and two keys are one
/// type exactly when their text is the same.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key(Box<str>);

impl Key {
    /// The key whose canonical text is `text`.
    #[must_use]
    pub fn new(text: &str) -> Self {
        Self(text.into())
    }

    /// The key's canonical text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.0
    }
}

/// A key that has no id: the lowering couldn't key its type, as a
/// parameter of an erased body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unbound {
    /// The type as the program writes it.
    name: Box<str>,
}

impl std::fmt::Display for Unbound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "rawr has no `TypeId` for `{}` yet", self.name)
    }
}

impl std::error::Error for Unbound {}

/// Each key read so far, with the id its first read fixed.
static TABLE: LazyLock<RwLock<HashMap<Key, TypeId>>> = LazyLock::new(RwLock::default);

/// The id of the type `key`, which the program writes as `name`: the one
/// its first read fixed, else the one this read fixes, `real` where the
/// floor exported the type's real id (D1191.2), else a marker. A key with
/// no text is a type the lowering can't key, as a parameter of an erased
/// body, which has none.
///
/// # Errors
///
/// When the key has no text.
///
/// # Panics
///
/// When the type needs a marker and every slot is given (D1191.3).
pub fn of(key: &Key, name: &str, real: Option<TypeId>) -> Result<TypeId, Unbound> {
    if key.text().is_empty() {
        return Err(Unbound { name: name.into() });
    }
    if let Some(fixed) = TABLE
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(key)
    {
        return Ok(*fixed);
    }
    let mut table = TABLE.write().unwrap_or_else(PoisonError::into_inner);
    // Another thread may have fixed it since the read.
    if let Some(fixed) = table.get(key) {
        return Ok(*fixed);
    }
    let id = real
        .or_else(|| Known::of(key))
        .or_else(super::marker::next)
        .unwrap_or_else(|| {
            panic!(
                "rawr: `TypeId::of::<{name}>()` needs a marker, and all {} of this process's are given",
                super::marker::CAPACITY
            )
        });
    table.insert(key.clone(), id);
    Ok(id)
}

/// The types the runtime compiled itself, whose real ids it has: Rust's
/// primitives, `String`, `Duration`, std's errors of a parse and each std
/// type Rawr's std holds as its Rust value, by its facade path.
struct Known;

impl Known {
    /// The real id of `key`, when the runtime compiled its type.
    fn of(key: &Key) -> Option<TypeId> {
        let text = key.text();
        Self::primitive(text).or_else(|| {
            text.starts_with(crate::std_facade::ROOT)
                .then(|| Self::held(text))
                .flatten()
        })
    }

    /// The id of the primitive or std type rustc spells `text`.
    fn primitive(text: &str) -> Option<TypeId> {
        Some(match text {
            "()" => TypeId::of::<()>(),
            // `!`, which stable Rust names as std's `Infallible`.
            "!" => TypeId::of::<std::convert::Infallible>(),
            "bool" => TypeId::of::<bool>(),
            "char" => TypeId::of::<char>(),
            "i8" => TypeId::of::<i8>(),
            "i16" => TypeId::of::<i16>(),
            "i32" => TypeId::of::<i32>(),
            "i64" => TypeId::of::<i64>(),
            "i128" => TypeId::of::<i128>(),
            "isize" => TypeId::of::<isize>(),
            "u8" => TypeId::of::<u8>(),
            "u16" => TypeId::of::<u16>(),
            "u32" => TypeId::of::<u32>(),
            "u64" => TypeId::of::<u64>(),
            "u128" => TypeId::of::<u128>(),
            "usize" => TypeId::of::<usize>(),
            "f32" => TypeId::of::<f32>(),
            "f64" => TypeId::of::<f64>(),
            "str" => TypeId::of::<str>(),
            "&str" => TypeId::of::<&'static str>(),
            "alloc::string::String" => TypeId::of::<String>(),
            "core::time::Duration" => TypeId::of::<std::time::Duration>(),
            "core::num::error::ParseIntError" => TypeId::of::<std::num::ParseIntError>(),
            "core::num::float_parse::ParseFloatError" => TypeId::of::<std::num::ParseFloatError>(),
            "core::str::error::ParseBoolError" => TypeId::of::<std::str::ParseBoolError>(),
            "core::char::convert::ParseCharError" => TypeId::of::<std::char::ParseCharError>(),
            "alloc::string::FromUtf8Error" => TypeId::of::<std::string::FromUtf8Error>(),
            "core::num::error::TryFromIntError" => TypeId::of::<std::num::TryFromIntError>(),
            _ => return None,
        })
    }

    /// The id of the std type Rawr's std holds as its Rust value at the
    /// facade path `path`, as `rawr_std::path::PathBuf`.
    fn held(path: &str) -> Option<TypeId> {
        crate::std_facade::definition()
            .types()
            .find(|definition| definition.path().as_str() == path)?
            .native_identity()
    }
}
