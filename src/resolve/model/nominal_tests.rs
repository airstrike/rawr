//! types::nominal's tests, whose models resolve::model builds from a
//! resolved program.

use crate::resolve;
use crate::resolve::item;
use rawr_runtime::types::dynamic::Union;
use rawr_runtime::types::nominal::{Enum, Struct};
use rawr_runtime::{host, type_def, Dynamic, Engine};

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
    let before = rawr_runtime::types::nominal::census::count(&identity);
    let wide = construct_struct(&model, &definition, (0..6_i64).map(Dynamic::from).collect());
    let mut copy = wide.clone();
    copy.fields_mut()[5] = Dynamic::from(60_i64);
    assert_eq!(wide.fields()[5].as_int().unwrap(), 5);
    assert_eq!(copy.fields()[5].as_int().unwrap(), 60);
    assert_eq!(
        rawr_runtime::types::nominal::census::count(&identity),
        before + 2
    );
    drop(copy);
    drop(wide);
    assert_eq!(
        rawr_runtime::types::nominal::census::count(&identity),
        before
    );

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

    let Union::Struct(value, ..) = struct_clone.union() else {
        panic!("expected nominal struct");
    };
    assert_eq!(
        value.identity(),
        &type_def::Identity::Script(struct_definition.key().clone())
    );
    assert_eq!(value.schema(), struct_definition.schema());
    assert_eq!(value.fields()[0].as_int().unwrap(), 3);

    let Union::Enum(value, ..) = enum_clone.union() else {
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

    let Union::Struct(value, ..) = generic_struct.union() else {
        panic!("generic construction demoted a nominal struct to a custom Rust value");
    };
    assert_eq!(
        value.identity(),
        &type_def::Identity::Script(struct_definition.key().clone())
    );
    assert_eq!(value.schema(), struct_definition.schema());

    let Union::Enum(value, ..) = generic_enum.union() else {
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
    let (enum_model, enum_definition, enum_item) = enum_model("enum Message { Tick }", "Message");
    let struct_identity = type_def::Identity::Script(struct_definition.key().clone());
    let enum_identity = type_def::Identity::Script(enum_definition.key().clone());
    let enum_variant =
        rawr_runtime::types::nominal::variant::Id::from_name(&enum_item.variants[0].name);

    assert!(matches!(
        enum_model.prove_struct(&enum_identity, enum_definition.schema(), Default::default()),
        Err(rawr_runtime::program::construction::Error::KindMismatch { .. })
    ));
    assert!(matches!(
        struct_model.prove_enum(
            &struct_identity,
            struct_definition.schema(),
            &enum_variant,
            Default::default(),
        ),
        Err(rawr_runtime::program::construction::Error::KindMismatch { .. })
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
    assert_eq!(rawr_runtime::types::nominal::census::count(&identity), 1);

    let mut copy = value.clone();
    assert_eq!(rawr_runtime::types::nominal::census::count(&identity), 2);
    assert!(std::ptr::eq(value.fields(), copy.fields()));

    copy.fields_mut()[0] = Dynamic::from(2_i64);
    assert!(!std::ptr::eq(value.fields(), copy.fields()));
    assert_eq!(value.fields()[0].as_int().unwrap(), 1);
    assert_eq!(copy.fields()[0].as_int().unwrap(), 2);
    assert_eq!(copy.schema(), value.schema());

    drop(copy);
    assert_eq!(rawr_runtime::types::nominal::census::count(&identity), 1);
    let fields = value.into_fields();
    assert_eq!(fields[0].as_int().unwrap(), 1);
    assert_eq!(rawr_runtime::types::nominal::census::count(&identity), 0);
}

/// A construction checks its fields' own identity and schema
/// (D1151.1), so it doesn't walk into the cycle. A whole-value check
/// does, and rejects it without recursing forever.
#[test]
fn recursive_shared_value_cycles_are_rejected_without_recursing_forever() {
    let (model, definition, _) = struct_model("struct Loop { next: Box<Loop> }", "Loop");
    let identity = type_def::Identity::Script(definition.key().clone());
    let census = rawr_runtime::types::nominal::census::Entry::of(&identity);
    census.enter();
    let malformed = Struct::unchecked(
        rawr_runtime::types::nominal::Kind::new(
            identity.clone(),
            definition.schema().clone(),
            census,
        ),
        vec![Dynamic::UNIT].into(),
    );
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
    rawr_runtime::program::model::Model,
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
    rawr_runtime::program::model::Model,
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
    rawr_runtime::program::model::Model,
    type_def::Definition,
    item::Kind,
) {
    let engine = Engine::new();
    let program =
        resolve::resolve(engine.parse_unit(source).unwrap(), &host::Registry::new()).unwrap();
    let model = crate::resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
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
    model: &rawr_runtime::program::model::Model,
    definition: &type_def::Definition,
    fields: rawr_runtime::types::nominal::Members,
) -> Struct {
    let identity = type_def::Identity::Script(definition.key().clone());
    let proof = model
        .prove_struct(&identity, definition.schema(), fields)
        .unwrap();
    Struct::construct(model, &identity, definition.schema(), proof).unwrap()
}

fn construct_enum(
    model: &rawr_runtime::program::model::Model,
    definition: &type_def::Definition,
    item: &item::Enum,
    variant: usize,
    payload: rawr_runtime::types::nominal::Members,
) -> Enum {
    let identity = type_def::Identity::Script(definition.key().clone());
    let variant =
        rawr_runtime::types::nominal::variant::Id::from_name(&item.variants[variant].name);
    let proof = model
        .prove_enum(&identity, definition.schema(), &variant, payload)
        .unwrap();
    Enum::construct(model, &identity, definition.schema(), &variant, proof).unwrap()
}

fn contains_cycle(error: &rawr_runtime::program::construction::Error) -> bool {
    match error {
        rawr_runtime::program::construction::Error::Cycle { .. } => true,
        rawr_runtime::program::construction::Error::Member { source, .. } => contains_cycle(source),
        _ => false,
    }
}
