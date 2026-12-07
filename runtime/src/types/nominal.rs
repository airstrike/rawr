//! Runtime values for resolved Rawr structs and enums.

pub mod census;
pub(crate) mod roots;
pub mod variant;

use crate::resolved;
use crate::types::dynamic::Union;
use crate::{program, type_def, Dynamic};
use std::fmt;

/// A script type as its values hold it: its identity, its schema and the
/// count of its live values, made once per definition and shared by every
/// value of it, so a value holds its type by one reference.
#[derive(Clone)]
pub struct Kind(crate::Shared<KindParts>);

struct KindParts {
    identity: type_def::Identity,
    schema: program::schema::Fingerprint,
    census: census::Entry,
}

impl Kind {
    pub fn new(
        identity: type_def::Identity,
        schema: program::schema::Fingerprint,
        census: census::Entry,
    ) -> Self {
        Self(crate::Shared::new(KindParts {
            identity,
            schema,
            census,
        }))
    }

    pub(crate) fn identity(&self) -> &type_def::Identity {
        &self.0.identity
    }

    pub(crate) fn schema(&self) -> &program::schema::Fingerprint {
        &self.0.schema
    }
}

/// A struct's fields or a variant's payload, held inline in the value's
/// shared body up to four members, so building a small value allocates
/// once: its body.
pub type Members = smallvec::SmallVec<[Dynamic; 4]>;

/// An ordered runtime value of a resolved Rawr struct type.
///
/// Its copies share its type and fields while none of them changes a field
/// (`fields_mut`), so a copy of a struct, as each pass of a `Copy` struct
/// by value makes, allocates nothing and copies no field. Each copy counts
/// in its type's census while it lives (#1746).
pub struct Struct(crate::Shared<StructBody>);

#[derive(Clone)]
struct StructBody {
    kind: Kind,
    fields: Members,
}

/// An ordered runtime value of a resolved Rawr enum variant, whose copies
/// share its type and payload as a struct's do.
pub struct Enum(crate::Shared<EnumBody>);

#[derive(Clone)]
struct EnumBody {
    kind: Kind,
    variant: variant::Id,
    payload: Members,
}

impl Clone for Struct {
    fn clone(&self) -> Self {
        self.0.kind.0.census.enter();
        Self(crate::Shared::clone(&self.0))
    }
}

impl Drop for Struct {
    fn drop(&mut self) {
        self.0.kind.0.census.leave();
    }
}

impl Clone for Enum {
    fn clone(&self) -> Self {
        self.0.kind.0.census.enter();
        Self(crate::Shared::clone(&self.0))
    }
}

impl Drop for Enum {
    fn drop(&mut self) {
        self.0.kind.0.census.leave();
    }
}

impl fmt::Display for Struct {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "<Rawr struct {}>", self.identity_name())
    }
}

impl fmt::Debug for Struct {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

/// A struct value made with no proof, as a test feeds a malformed value to
/// a whole-value check.
#[cfg(any(test, feature = "test-fixtures"))]
impl Struct {
    pub fn unchecked(kind: Kind, fields: Members) -> Self {
        Self(crate::Shared::new(StructBody { kind, fields }))
    }
}

impl Struct {
    /// Consume exact owned fields proven by this executable's runtime model.
    pub fn construct(
        model: &program::model::Model,
        identity: &type_def::Identity,
        schema: &program::schema::Fingerprint,
        proof: program::model::Construction,
    ) -> Result<Self, program::construction::Error> {
        let (kind, fields) = proof.into_struct(model, identity, schema)?;
        kind.0.census.enter();
        Ok(Self(crate::Shared::new(StructBody { kind, fields })))
    }

    pub fn identity(&self) -> &type_def::Identity {
        self.0.kind.identity()
    }

    pub fn schema(&self) -> &program::schema::Fingerprint {
        self.0.kind.schema()
    }

    pub fn fields(&self) -> &[Dynamic] {
        &self.0.fields
    }

    /// Its fields to change: its own, copied first where another copy of
    /// the value shares them.
    pub fn fields_mut(&mut self) -> &mut [Dynamic] {
        &mut crate::Shared::make_mut(&mut self.0).fields
    }

    /// Its fields, as a save that changed its type's fields takes them to
    /// make the new value from (#2026).
    pub fn into_fields(mut self) -> Members {
        match crate::Shared::get_mut(&mut self.0) {
            Some(own) => std::mem::take(&mut own.fields),
            None => self.0.fields.clone(),
        }
    }

    fn identity_name(&self) -> IdentityName<'_> {
        IdentityName(self.identity())
    }
}

impl fmt::Display for Enum {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "<Rawr enum {}::{}>",
            self.identity_name(),
            self.variant()
        )
    }
}

impl fmt::Debug for Enum {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

impl Enum {
    /// Consume an exact owned payload proven for one stable enum variant.
    pub fn construct(
        model: &program::model::Model,
        identity: &type_def::Identity,
        schema: &program::schema::Fingerprint,
        variant: &variant::Id,
        proof: program::model::Construction,
    ) -> Result<Self, program::construction::Error> {
        let (kind, variant, payload) = proof.into_enum(model, identity, schema, variant)?;
        kind.0.census.enter();
        Ok(Self(crate::Shared::new(EnumBody {
            kind,
            variant,
            payload,
        })))
    }

    pub fn identity(&self) -> &type_def::Identity {
        self.0.kind.identity()
    }

    pub fn schema(&self) -> &program::schema::Fingerprint {
        self.0.kind.schema()
    }

    pub fn variant(&self) -> &variant::Id {
        &self.0.variant
    }

    pub fn payload(&self) -> &[Dynamic] {
        &self.0.payload
    }

    /// Its payload to change: its own, copied first where another copy
    /// of the value shares it.
    pub fn payload_mut(&mut self) -> &mut [Dynamic] {
        &mut crate::Shared::make_mut(&mut self.0).payload
    }

    /// Its variant and payload, as a save that changed its type's variants
    /// takes them to make the new value from (#2026).
    pub(crate) fn into_variant(mut self) -> (variant::Id, Members) {
        match crate::Shared::get_mut(&mut self.0) {
            Some(own) => (own.variant.clone(), std::mem::take(&mut own.payload)),
            None => (self.0.variant.clone(), self.0.payload.clone()),
        }
    }

    fn identity_name(&self) -> IdentityName<'_> {
        IdentityName(self.identity())
    }
}

pub fn matches_type(value: &Dynamic, ty: &resolved::Type) -> bool {
    // Each element, pointer, wrapper and std type below is a builtin
    // path's, so any other path is its target's own.
    if let resolved::Type::Path(path) = ty
        && !matches!(path.target, resolved::Target::Builtin)
    {
        return matches_target(value, &path.target);
    }
    if let Some(element) = ty.option_element() {
        return match crate::option::read(value) {
            Some(Some(inner)) => matches_type(&inner, element),
            Some(None) => true,
            None => false,
        };
    }
    if let Some(element) = ty.sequence_element() {
        return value
            .as_array_ref()
            .is_ok_and(|array| array.iter().all(|value| matches_type(value, element)));
    }
    if let Some((element, length)) = ty.array_element() {
        return value.as_array_ref().is_ok_and(|array| {
            length.admits(array.len()) && array.iter().all(|value| matches_type(value, element))
        });
    }
    // An iterator crossing a function boundary is a runtime iterator, whose
    // items are made as it is stepped, or the array of its items.
    if let Some((item, _)) = ty.iterator_item() {
        return crate::std_value::lazy::is(value)
            || value
                .as_array_ref()
                .is_ok_and(|array| array.iter().all(|value| matches_type(value, item)));
    }
    // A map is its `[key, value]` pairs at runtime, a set its keys.
    if let Some((_, arguments)) = ty.keyed_arguments() {
        return value.as_array_ref().is_ok_and(|array| {
            array.iter().all(|entry| match &arguments[..] {
                [key, value] => entry.as_array_ref().is_ok_and(|pair| {
                    pair.len() == 2 && matches_type(&pair[0], key) && matches_type(&pair[1], value)
                }),
                [key] => matches_type(entry, key),
                _ => false,
            })
        });
    }
    if let Some(inner) = ty.reverse_element() {
        return value
            .read_lock::<std::cmp::Reverse<Dynamic>>()
            .is_some_and(|reverse| matches_type(&reverse.0, inner));
    }
    // A box is its value at runtime.
    if let Some(element) = ty.box_element() {
        return matches_type(value, element);
    }
    // An `Rc` or `Arc` points to a value of its type; a `Weak` may point
    // to none.
    if let Some(element) = ty.counted_element() {
        return crate::std_value::counted::value(value)
            .is_some_and(|inner| matches_type(&inner, element));
    }
    if ty.weak_element().is_some() {
        return crate::std_value::counted::is_weak(value);
    }
    // A `Cow` is its variant and payload, whose type was checked where it
    // was made.
    if ty.cow_element().is_some() {
        return value.is::<crate::std_value::cow::Value>();
    }

    // A trait object is any value of a type implementing the trait, which
    // was checked where it was made.
    if ty.dyn_trait().is_some() {
        return true;
    }
    // A function value: its signature was checked where it was made.
    if ty.fn_signature().is_some() {
        return value.is_fnptr();
    }
    if let Some((ok, err)) = ty.result_elements() {
        return match crate::result::read(value) {
            Some(Ok(inner)) => matches_type(&inner, ok),
            Some(Err(inner)) => matches_type(&inner, err),
            None => false,
        };
    }
    match ty {
        resolved::Type::Unit(_) => value.is_unit(),
        // A tuple is an array at runtime.
        resolved::Type::Tuple { members, .. } => value.as_array_ref().is_ok_and(|array| {
            array.len() == members.len()
                && array
                    .iter()
                    .zip(members.iter())
                    .all(|(value, member)| matches_type(value, member))
        }),
        // A shared reference is its referent's value at runtime.
        resolved::Type::Reference {
            mutable: false,
            target,
            ..
        } => matches_type(value, target),
        resolved::Type::Reference { .. } => false,
        resolved::Type::Path(path) => match &path.target {
            resolved::Target::Builtin => match crate::host::runtime_builtin(&path.name) {
                "bool" => value.is_bool(),
                "char" => value.is_char(),
                // `std::cmp::Ordering` is its discriminant at runtime.
                "i64" | "Ordering" => value.is_int(),
                // An `i128` or a `u128` past `i64` is boxed.
                "i128" => value.is_int() || value.is::<i128>() || value.is::<u128>(),
                // `std::time`'s types are Rust's at runtime.
                "Duration" => value.is::<std::time::Duration>(),
                "Instant" => value.is::<crate::Instant>(),
                // A `Box<str>`'s `str` is its text at runtime, as a
                // `String` is.
                "String" | crate::resolved::UNSIZED_STR => value.is_string(),
                // `ParseIntError` and its kin are their messages at runtime.
                "ParseIntError" | "ParseFloatError" | "ParseBoolError" | "ParseCharError"
                | "TryFromIntError" => value.is_string(),
                "f64" => value.is_float(),
                "RangeInclusive" => {
                    value.is::<std::ops::RangeInclusive<crate::INT>>()
                        || value.is::<std::ops::RangeInclusive<crate::FLOAT>>()
                        || value.is::<std::ops::RangeInclusive<i128>>()
                        || value.is::<std::ops::RangeInclusive<u128>>()
                        || value.is::<std::ops::RangeInclusive<crate::Dynamic>>()
                }
                // std's other ranges are std's at runtime, of their
                // bounds' values.
                "Range" => {
                    value.is::<std::ops::Range<crate::INT>>()
                        || value.is::<std::ops::Range<crate::FLOAT>>()
                        || value.is::<std::ops::Range<char>>()
                        || value.is::<std::ops::Range<i128>>()
                        || value.is::<std::ops::Range<u128>>()
                }
                "RangeFrom" => value.is::<std::ops::RangeFrom<crate::Dynamic>>(),
                "RangeTo" => value.is::<std::ops::RangeTo<crate::Dynamic>>(),
                "RangeToInclusive" => value.is::<std::ops::RangeToInclusive<crate::Dynamic>>(),
                "RangeFull" => value.is::<std::ops::RangeFull>(),
                // An iterator is the array of its items at runtime.
                crate::item::type_ref::ITER_TYPE | crate::item::type_ref::PEEKABLE_TYPE => true,
                _ => false,
            },
            target => matches_target(value, target),
        },
    }
}

/// Whether `value` is of a type that `target`, no builtin's, names.
fn matches_target(value: &Dynamic, target: &resolved::Target) -> bool {
    match target {
        resolved::Target::Builtin => unreachable!("a builtin path is matched by its name"),
        // An imported Rust value is a handle the generated runner names,
        // whose type its bridge checks where the value is used.
        resolved::Target::Host { definition, .. } => definition
            .native_identity()
            .map_or(definition.identity().imported().is_some(), |native| {
                native == value.type_id()
            }),
        // A generic parameter and its associated types are erased: any
        // value.
        resolved::Target::Parameter
        | resolved::Target::Opaque(_)
        | resolved::Target::Projection(..)
        | resolved::Target::Alias(_)
        | resolved::Target::Std(_) => true,
        resolved::Target::Script { identity, .. } => match &value.0 {
            Union::Struct(value, ..) => value.identity() == identity,
            Union::Enum(value, ..) => value.identity() == identity,
            _ => false,
        },
    }
}

struct IdentityName<'a>(&'a type_def::Identity);

impl fmt::Display for IdentityName<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            type_def::Identity::Host(id) => write!(formatter, "host::{id:?}"),
            type_def::Identity::Script(key) => fmt::Display::fmt(key, formatter),
        }
    }
}
