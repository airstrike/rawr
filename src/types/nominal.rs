//! Runtime values for resolved Rawr structs and enums.

pub(crate) mod census;
pub(crate) mod roots;
pub(crate) mod variant;

use crate::resolve::type_ref;
use crate::types::dynamic::Union;
use crate::{program, type_def, Dynamic};
use std::fmt;

/// A script type as its values hold it: its identity, its schema and the
/// count of its live values, made once per definition and shared by every
/// value of it, so a value holds its type by one reference.
#[derive(Clone)]
pub(crate) struct Kind(crate::Shared<KindParts>);

struct KindParts {
    identity: type_def::Identity,
    schema: program::schema::Fingerprint,
    census: census::Entry,
}

impl Kind {
    pub(crate) fn new(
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
pub(crate) type Members = smallvec::SmallVec<[Dynamic; 4]>;

/// An ordered runtime value of a resolved Rawr struct type.
///
/// Its copies share its type and fields while none of them changes a field
/// (`fields_mut`), so a copy of a struct, as each pass of a `Copy` struct
/// by value makes, allocates nothing and copies no field. Each copy counts
/// in its type's census while it lives (#1746).
pub(crate) struct Struct(crate::Shared<StructBody>);

#[derive(Clone)]
struct StructBody {
    kind: Kind,
    fields: Members,
}

/// An ordered runtime value of a resolved Rawr enum variant, whose copies
/// share its type and payload as a struct's do.
pub(crate) struct Enum(crate::Shared<EnumBody>);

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

impl Struct {
    /// Consume exact owned fields proven by this executable's runtime model.
    pub(crate) fn construct(
        model: &program::model::Model,
        identity: &type_def::Identity,
        schema: &program::schema::Fingerprint,
        proof: program::model::Construction,
    ) -> Result<Self, program::construction::Error> {
        let (kind, fields) = proof.into_struct(model, identity, schema)?;
        kind.0.census.enter();
        Ok(Self(crate::Shared::new(StructBody { kind, fields })))
    }

    pub(crate) fn identity(&self) -> &type_def::Identity {
        self.0.kind.identity()
    }

    pub(crate) fn schema(&self) -> &program::schema::Fingerprint {
        self.0.kind.schema()
    }

    pub(crate) fn fields(&self) -> &[Dynamic] {
        &self.0.fields
    }

    /// Its fields to change: its own, copied first where another copy of
    /// the value shares them.
    pub(crate) fn fields_mut(&mut self) -> &mut [Dynamic] {
        &mut crate::Shared::make_mut(&mut self.0).fields
    }

    /// Its fields, as a save that changed its type's fields takes them to
    /// make the new value from (#2026).
    pub(crate) fn into_fields(mut self) -> Members {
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
    pub(crate) fn construct(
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

    pub(crate) fn identity(&self) -> &type_def::Identity {
        self.0.kind.identity()
    }

    pub(crate) fn schema(&self) -> &program::schema::Fingerprint {
        self.0.kind.schema()
    }

    pub(crate) fn variant(&self) -> &variant::Id {
        &self.0.variant
    }

    pub(crate) fn payload(&self) -> &[Dynamic] {
        &self.0.payload
    }

    /// Its payload to change: its own, copied first where another copy
    /// of the value shares it.
    pub(crate) fn payload_mut(&mut self) -> &mut [Dynamic] {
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

pub(crate) fn matches_type(value: &Dynamic, ty: &type_ref::Type) -> bool {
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
        return crate::resolve::lower_nominal::lazy::is(value)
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
        return crate::resolve::lower_nominal::counted::value(value)
            .is_some_and(|inner| matches_type(&inner, element));
    }
    if ty.weak_element().is_some() {
        return crate::resolve::lower_nominal::counted::is_weak(value);
    }
    // A `Cow` is its variant and payload, whose type was checked where it
    // was made.
    if ty.cow_element().is_some() {
        return value.is::<crate::resolve::lower_nominal::cow::Value>();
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
        type_ref::Type::Unit(_) => value.is_unit(),
        // A tuple is an array at runtime.
        type_ref::Type::Tuple { members, .. } => value.as_array_ref().is_ok_and(|array| {
            array.len() == members.len()
                && array
                    .iter()
                    .zip(members.iter())
                    .all(|(value, member)| matches_type(value, member))
        }),
        // A shared reference is its referent's value at runtime.
        type_ref::Type::Reference {
            mutable: false,
            target,
            ..
        } => matches_type(value, target),
        type_ref::Type::Reference { .. } => false,
        type_ref::Type::Path(path) => match &path.target {
            type_ref::Target::Builtin => match crate::host::runtime_builtin(&path.name) {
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
                "String" | crate::resolve::type_ref::UNSIZED_STR => value.is_string(),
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
            // An imported Rust value is a handle the generated runner
            // names, whose type its bridge checks where the value is used.
            type_ref::Target::Host { definition, .. } => definition
                .native_identity()
                .map_or(definition.identity().imported().is_some(), |native| {
                    native == value.type_id()
                }),
            // A generic parameter and its associated types are erased:
            // any value.
            type_ref::Target::Parameter
            | type_ref::Target::Opaque(_)
            | type_ref::Target::Projection(..)
            | type_ref::Target::Alias(_)
            | type_ref::Target::Std(_) => true,
            type_ref::Target::Script { identity, .. } => match &value.0 {
                Union::Struct(value, ..) => value.identity() == identity,
                Union::Enum(value, ..) => value.identity() == identity,
                _ => false,
            },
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

#[cfg(test)]
mod tests {
    use super::{Enum, Struct};
    use crate::resolve::item;
    use crate::types::dynamic::Union;
    use crate::{host, resolve, type_def, Dynamic, Engine};

    #[test]
    fn struct_value_preserves_identity_schema_and_field_order() {
        let (model, definition, _) =
            struct_model("struct Counter { value: i64, label: String }", "Counter");
        let value = construct_struct(
            &model,
            &definition,
            smallvec::smallvec![Dynamic::from(42_i64), Dynamic::from("answer")],
        );

        assert_eq!(
            value.identity(),
            &type_def::Identity::Script(definition.key().clone())
        );
        assert_eq!(value.schema(), definition.schema());
        assert_eq!(value.fields()[0].as_int().unwrap(), 42);
        assert_eq!(value.fields()[1].clone().into_string().unwrap(), "answer");
    }

    #[test]
    fn a_changed_copy_leaves_the_original_with_few_or_many_fields() {
        let (model, definition, _) = struct_model(
            "struct Wide { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 }",
            "Wide",
        );
        let identity = type_def::Identity::Script(definition.key().clone());
        let before = super::census::count(&identity);
        let wide = construct_struct(&model, &definition, (0..6_i64).map(Dynamic::from).collect());
        let mut copy = wide.clone();
        copy.fields_mut()[5] = Dynamic::from(60_i64);
        assert_eq!(wide.fields()[5].as_int().unwrap(), 5);
        assert_eq!(copy.fields()[5].as_int().unwrap(), 60);
        assert_eq!(super::census::count(&identity), before + 2);
        drop(copy);
        drop(wide);
        assert_eq!(super::census::count(&identity), before);

        let (model, definition, _) = struct_model("struct Pair { a: i64, b: i64 }", "Pair");
        let pair = construct_struct(&model, &definition, (0..2_i64).map(Dynamic::from).collect());
        let mut copy = pair.clone();
        copy.fields_mut()[0] = Dynamic::from(10_i64);
        assert_eq!(pair.fields()[0].as_int().unwrap(), 0);
        assert_eq!(copy.into_fields()[0].as_int().unwrap(), 10);
    }

    #[test]
    fn enum_value_preserves_stable_variant_and_payload_order() {
        let (model, definition, item) = enum_model("enum Message { Move(i64, bool) }", "Message");
        let value = construct_enum(
            &model,
            &definition,
            &item,
            0,
            smallvec::smallvec![Dynamic::from(7_i64), Dynamic::from(true)],
        );

        assert_eq!(value.variant().name(), "Move");
        assert_eq!(value.payload()[0].as_int().unwrap(), 7);
        assert!(value.payload()[1].as_bool().unwrap());
    }

    #[test]
    fn dynamic_clone_preserves_nominal_proofs_and_owned_values() {
        let (struct_model, struct_definition, _) =
            struct_model("struct Counter { value: i64 }", "Counter");
        let (enum_model, enum_definition, enum_item) =
            enum_model("enum Message { Move(i64) }", "Message");
        let struct_value: Dynamic = construct_struct(
            &struct_model,
            &struct_definition,
            smallvec::smallvec![Dynamic::from(3_i64)],
        )
        .into();
        let enum_value: Dynamic = construct_enum(
            &enum_model,
            &enum_definition,
            &enum_item,
            0,
            smallvec::smallvec![Dynamic::from(5_i64)],
        )
        .into();

        let struct_clone = struct_value.clone();
        let enum_clone = enum_value.clone();

        let Union::Struct(value, ..) = struct_clone.0 else {
            panic!("expected nominal struct");
        };
        assert_eq!(
            value.identity(),
            &type_def::Identity::Script(struct_definition.key().clone())
        );
        assert_eq!(value.schema(), struct_definition.schema());
        assert_eq!(value.fields()[0].as_int().unwrap(), 3);

        let Union::Enum(value, ..) = enum_clone.0 else {
            panic!("expected nominal enum");
        };
        assert_eq!(
            value.identity(),
            &type_def::Identity::Script(enum_definition.key().clone())
        );
        assert_eq!(value.schema(), enum_definition.schema());
        assert_eq!(value.variant().name(), "Move");
        assert_eq!(value.payload()[0].as_int().unwrap(), 5);
    }

    #[test]
    fn generic_dynamic_construction_preserves_nominal_branches() {
        let (struct_model, struct_definition, _) =
            struct_model("struct Counter { value: i64 }", "Counter");
        let (enum_model, enum_definition, enum_item) =
            enum_model("enum Message { Move(i64) }", "Message");
        let struct_value = construct_struct(
            &struct_model,
            &struct_definition,
            smallvec::smallvec![Dynamic::from(3_i64)],
        );
        let enum_value = construct_enum(
            &enum_model,
            &enum_definition,
            &enum_item,
            0,
            smallvec::smallvec![Dynamic::from(5_i64)],
        );

        let generic_struct = Dynamic::from(struct_value);
        let generic_enum = Dynamic::from(enum_value);

        let Union::Struct(value, ..) = generic_struct.0 else {
            panic!("generic construction demoted a nominal struct to a custom Rust value");
        };
        assert_eq!(
            value.identity(),
            &type_def::Identity::Script(struct_definition.key().clone())
        );
        assert_eq!(value.schema(), struct_definition.schema());

        let Union::Enum(value, ..) = generic_enum.0 else {
            panic!("generic construction demoted a nominal enum to a custom Rust value");
        };
        assert_eq!(
            value.identity(),
            &type_def::Identity::Script(enum_definition.key().clone())
        );
        assert_eq!(value.schema(), enum_definition.schema());
        assert_eq!(value.variant().name(), "Move");
    }

    /// A type's derives aren't its representation: a new one keeps it, and
    /// a new field doesn't (D553.6, #1728).
    #[test]
    fn derives_leave_a_schema_s_representation() {
        let (_, plain, _) = struct_model("struct Corners { radius: f32 }", "Corners");
        let (_, derived, _) = struct_model(
            "#[derive(Debug, Clone, Copy, PartialEq)] struct Corners { radius: f32 }",
            "Corners",
        );
        let (_, wider, _) = struct_model(
            "#[derive(Debug, Clone, Copy, PartialEq)] struct Corners { radius: f32, depth: f32 }",
            "Corners",
        );
        assert_ne!(plain.schema(), derived.schema());
        assert!(plain.schema().same_representation(derived.schema()));
        assert!(!derived.schema().same_representation(wider.schema()));
    }

    #[test]
    fn identity_and_schema_mismatches_are_independent_checks() {
        let (counter_model, counter, _) = struct_model("struct Counter { value: i64 }", "Counter");
        let (_, changed_counter, _) = struct_model("struct Counter { value: bool }", "Counter");
        let (_, other, _) = struct_model("struct Other { value: i64 }", "Other");
        let value = construct_struct(
            &counter_model,
            &counter,
            smallvec::smallvec![Dynamic::from(0_i64)],
        );

        assert_eq!(counter.key(), changed_counter.key());
        assert_ne!(counter.schema(), changed_counter.schema());
        assert_ne!(counter.key(), other.key());
        assert_eq!(
            value.identity(),
            &type_def::Identity::Script(changed_counter.key().clone())
        );
        assert_ne!(value.schema(), changed_counter.schema());
        assert_ne!(
            value.identity(),
            &type_def::Identity::Script(other.key().clone())
        );
    }

    #[test]
    fn nominal_values_have_explicit_opaque_dynamic_semantics() {
        let (model, definition, _) = struct_model("struct Counter { value: i64 }", "Counter");
        let value: Dynamic = construct_struct(
            &model,
            &definition,
            smallvec::smallvec![Dynamic::from(1_i64)],
        )
        .into();

        assert_eq!(value.type_name(), "Rawr struct");
        assert_eq!(value.to_string(), "<Rawr struct main::Counter>");
        assert_eq!(format!("{value:?}"), "<Rawr struct main::Counter>");
        assert!(!value.is_variant());
        assert!(!value.is_hashable());
    }

    #[test]
    fn definition_kind_is_proven_before_runtime_value_construction() {
        let (struct_model, struct_definition, _) =
            struct_model("struct Counter { value: i64 }", "Counter");
        let (enum_model, enum_definition, enum_item) =
            enum_model("enum Message { Tick }", "Message");
        let struct_identity = type_def::Identity::Script(struct_definition.key().clone());
        let enum_identity = type_def::Identity::Script(enum_definition.key().clone());
        let enum_variant = super::variant::Id::from_name(&enum_item.variants[0].name);

        assert!(matches!(
            enum_model.prove_struct(&enum_identity, enum_definition.schema(), Default::default()),
            Err(crate::program::construction::Error::KindMismatch { .. })
        ));
        assert!(matches!(
            struct_model.prove_enum(
                &struct_identity,
                struct_definition.schema(),
                &enum_variant,
                Default::default(),
            ),
            Err(crate::program::construction::Error::KindMismatch { .. })
        ));
    }

    /// A copy of a struct value shares its type and fields until one copy
    /// changes a field, and each copy counts in its type's census while it
    /// lives (#1746).
    #[test]
    fn a_struct_copy_shares_its_fields_until_one_changes_and_counts_while_it_lives() {
        let (model, definition, _) = struct_model("struct Copied { value: i64 }", "Copied");
        let identity = type_def::Identity::Script(definition.key().clone());
        let value = construct_struct(
            &model,
            &definition,
            smallvec::smallvec![Dynamic::from(1_i64)],
        );
        assert_eq!(super::census::count(&identity), 1);

        let mut copy = value.clone();
        assert_eq!(super::census::count(&identity), 2);
        assert!(std::ptr::eq(value.fields(), copy.fields()));

        copy.fields_mut()[0] = Dynamic::from(2_i64);
        assert!(!std::ptr::eq(value.fields(), copy.fields()));
        assert_eq!(value.fields()[0].as_int().unwrap(), 1);
        assert_eq!(copy.fields()[0].as_int().unwrap(), 2);
        assert_eq!(copy.schema(), value.schema());

        drop(copy);
        assert_eq!(super::census::count(&identity), 1);
        let fields = value.into_fields();
        assert_eq!(fields[0].as_int().unwrap(), 1);
        assert_eq!(super::census::count(&identity), 0);
    }

    /// A construction checks its fields' own identity and schema
    /// (D1151.1), so it doesn't walk into the cycle. A whole-value check
    /// does, and rejects it without recursing forever.
    #[test]
    fn recursive_shared_value_cycles_are_rejected_without_recursing_forever() {
        let (model, definition, _) = struct_model("struct Loop { next: Box<Loop> }", "Loop");
        let identity = type_def::Identity::Script(definition.key().clone());
        let census = super::census::Entry::of(&identity);
        census.enter();
        let malformed = Struct(crate::Shared::new(super::StructBody {
            kind: super::Kind::new(identity.clone(), definition.schema().clone(), census),
            fields: vec![Dynamic::UNIT].into(),
        }));
        let mut shared = Dynamic::from(malformed).into_shared();
        let cycle = shared.clone();
        shared.write_lock::<Struct>().unwrap().fields_mut()[0] = cycle;

        let proof = model
            .prove_struct(&identity, definition.schema(), smallvec::smallvec![shared])
            .expect("a construction checks only its field's own schema");
        let value: Dynamic = Struct::construct(&model, &identity, definition.schema(), proof)
            .expect("the proof is this model's")
            .into();

        let error = model
            .validate_value(&value, &identity, definition.schema())
            .expect_err("a whole-value check walks into the cycle");
        assert!(contains_cycle(&error));
    }

    #[test]
    fn nominal_branches_leave_custom_rust_values_opaque() {
        #[derive(Clone, Debug, Eq, PartialEq)]
        struct HostValue(i64);

        let value = Dynamic::from(HostValue(42));
        let clone = value.clone();

        assert!(value.is::<HostValue>());
        assert!(value.is_variant());
        assert_eq!(clone.cast::<HostValue>(), HostValue(42));
    }

    fn struct_model(
        source: &str,
        name: &str,
    ) -> (
        crate::program::model::Model,
        type_def::Definition,
        item::Struct,
    ) {
        let (model, definition, kind) = model(source, name);
        let item::Kind::Struct(item) = kind else {
            panic!("expected struct model");
        };
        (model, definition, item)
    }

    fn enum_model(
        source: &str,
        name: &str,
    ) -> (
        crate::program::model::Model,
        type_def::Definition,
        item::Enum,
    ) {
        let (model, definition, kind) = model(source, name);
        let item::Kind::Enum(item) = kind else {
            panic!("expected enum model");
        };
        (model, definition, item)
    }

    fn model(
        source: &str,
        name: &str,
    ) -> (
        crate::program::model::Model,
        type_def::Definition,
        item::Kind,
    ) {
        let engine = Engine::new();
        let program =
            resolve::resolve(engine.parse_unit(source).unwrap(), &host::Registry::new()).unwrap();
        let model =
            crate::program::model::Model::new(crate::program::GenerationId::issue(), &program);
        let definition = program
            .types()
            .iter()
            .find(|definition| definition.name() == name)
            .unwrap()
            .clone();
        let kind = program
            .items()
            .iter()
            .find(|shell| shell.key.as_ref().is_some_and(|key| key.name() == name))
            .unwrap()
            .kind
            .clone();
        (model, definition, kind)
    }

    fn construct_struct(
        model: &crate::program::model::Model,
        definition: &type_def::Definition,
        fields: super::Members,
    ) -> Struct {
        let identity = type_def::Identity::Script(definition.key().clone());
        let proof = model
            .prove_struct(&identity, definition.schema(), fields)
            .unwrap();
        Struct::construct(model, &identity, definition.schema(), proof).unwrap()
    }

    fn construct_enum(
        model: &crate::program::model::Model,
        definition: &type_def::Definition,
        item: &item::Enum,
        variant: usize,
        payload: super::Members,
    ) -> Enum {
        let identity = type_def::Identity::Script(definition.key().clone());
        let variant = super::variant::Id::from_name(&item.variants[variant].name);
        let proof = model
            .prove_enum(&identity, definition.schema(), &variant, payload)
            .unwrap();
        Enum::construct(model, &identity, definition.schema(), &variant, proof).unwrap()
    }

    fn contains_cycle(error: &crate::program::construction::Error) -> bool {
        match error {
            crate::program::construction::Error::Cycle { .. } => true,
            crate::program::construction::Error::Member { source, .. } => contains_cycle(source),
            _ => false,
        }
    }
}
