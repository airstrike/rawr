//! program::model's tests, whose models resolve::model builds from a
//! resolved program.

use crate::resolve::{self, item};
use rawr_runtime::program::{construction, GenerationId};
use rawr_runtime::types::nominal::{self, variant};
use rawr_runtime::{host, type_def, Dynamic, Engine};

#[test]
fn proof_owns_the_exact_values_that_were_validated() {
    let program = resolve("enum Message { Add(i64) }");
    let model = crate::resolve::model::new(GenerationId::issue(), &program);
    let (definition, item) = enum_definition(&program, "Message");
    let identity = identity(definition);
    let variant = variant::Id::from_name(&item.variants[0].name);
    let mut loose = Dynamic::from(42_i64);
    let proof = model
        .prove_enum(
            &identity,
            definition.schema(),
            &variant,
            smallvec::smallvec![loose.clone()],
        )
        .unwrap();

    loose = Dynamic::from(7_i64);
    let value =
        nominal::Enum::construct(&model, &identity, definition.schema(), &variant, proof).unwrap();

    assert_eq!(loose.as_int().unwrap(), 7);
    assert_eq!(value.payload()[0].as_int().unwrap(), 42);
}

#[test]
fn proof_rejects_an_equivalent_but_distinct_generation() {
    let program = resolve("struct Counter { value: i64 }");
    let issued = crate::resolve::model::new(GenerationId::issue(), &program);
    let current = crate::resolve::model::new(GenerationId::issue(), &program);
    let definition = struct_definition(&program, "Counter").0;
    let identity = identity(definition);
    let proof = issued
        .prove_struct(
            &identity,
            definition.schema(),
            smallvec::smallvec![Dynamic::from(42_i64)],
        )
        .unwrap();

    assert!(matches!(
        nominal::Struct::construct(&current, &identity, definition.schema(), proof,),
        Err(construction::Error::CrossGeneration { .. })
    ));
}

#[test]
fn proof_rejects_target_kind_schema_and_variant_substitution() {
    let source = "struct A { value: i64 } struct B { value: i64 } enum Choice { A(i64), B(i64) }";
    let program = resolve(source);
    let generation = GenerationId::issue();
    let model = crate::resolve::model::new(generation, &program);
    let a = struct_definition(&program, "A").0;
    let b = struct_definition(&program, "B").0;
    let a_identity = identity(a);
    let b_identity = identity(b);
    let target_proof = model
        .prove_struct(
            &a_identity,
            a.schema(),
            smallvec::smallvec![Dynamic::from(1_i64)],
        )
        .unwrap();
    assert!(matches!(
        nominal::Struct::construct(&model, &b_identity, b.schema(), target_proof,),
        Err(construction::Error::TargetMismatch { .. })
    ));

    let (choice, choice_item) = enum_definition(&program, "Choice");
    let choice_identity = identity(choice);
    let first = variant::Id::from_name(&choice_item.variants[0].name);
    let second = variant::Id::from_name(&choice_item.variants[1].name);
    let kind_proof = model
        .prove_enum(
            &choice_identity,
            choice.schema(),
            &first,
            smallvec::smallvec![Dynamic::from(1_i64)],
        )
        .unwrap();
    assert!(matches!(
        nominal::Struct::construct(&model, &choice_identity, choice.schema(), kind_proof,),
        Err(construction::Error::KindMismatch { .. })
    ));

    let variant_proof = model
        .prove_enum(
            &choice_identity,
            choice.schema(),
            &first,
            smallvec::smallvec![Dynamic::from(1_i64)],
        )
        .unwrap();
    assert!(matches!(
        nominal::Enum::construct(
            &model,
            &choice_identity,
            choice.schema(),
            &second,
            variant_proof,
        ),
        Err(construction::Error::VariantMismatch { .. })
    ));

    let changed = resolve("struct A { value: bool }");
    let changed_model = crate::resolve::model::new(generation, &changed);
    let changed_a = struct_definition(&changed, "A").0;
    let schema_proof = model
        .prove_struct(
            &a_identity,
            a.schema(),
            smallvec::smallvec![Dynamic::from(1_i64)],
        )
        .unwrap();
    assert!(matches!(
        nominal::Struct::construct(
            &changed_model,
            &a_identity,
            changed_a.schema(),
            schema_proof,
        ),
        Err(construction::Error::SchemaMismatch { .. })
    ));
}

#[test]
fn validator_rejects_wrong_arity_and_stale_nested_schema() {
    let program = resolve(
        "struct Inner { value: i64 } struct Outer { inner: Inner } enum Event { Move(i64, bool) }",
    );
    let model = crate::resolve::model::new(GenerationId::issue(), &program);
    let (event, event_item) = enum_definition(&program, "Event");
    let event_identity = identity(event);
    let move_variant = variant::Id::from_name(&event_item.variants[0].name);
    assert!(matches!(
        model.prove_enum(
            &event_identity,
            event.schema(),
            &move_variant,
            smallvec::smallvec![Dynamic::from(1_i64)],
        ),
        Err(construction::Error::InvalidArity {
            expected: 2,
            actual: 1,
            ..
        })
    ));

    let old_inner = struct_definition(&program, "Inner").0;
    let old_identity = identity(old_inner);
    let inner_proof = model
        .prove_struct(
            &old_identity,
            old_inner.schema(),
            smallvec::smallvec![Dynamic::from(1_i64)],
        )
        .unwrap();
    let inner: Dynamic =
        nominal::Struct::construct(&model, &old_identity, old_inner.schema(), inner_proof)
            .unwrap()
            .into();

    let changed = resolve("struct Inner { value: bool } struct Outer { inner: Inner }");
    let changed_model = crate::resolve::model::new(GenerationId::issue(), &changed);
    let outer = struct_definition(&changed, "Outer").0;
    let outer_identity = identity(outer);
    assert!(matches!(
        changed_model.prove_struct(
            &outer_identity,
            outer.schema(),
            smallvec::smallvec![inner],
        ),
        Err(construction::Error::Member { source, .. })
            if matches!(*source, construction::Error::SchemaMismatch { .. })
    ));
}

/// D1151.1: a construction checks each field's own identity, schema and
/// arity, and does not walk a sequence field's elements, which were
/// checked where they were built. A whole-value check still does.
#[test]
fn construction_checks_each_field_s_own_schema_and_not_its_subtree() {
    let program = resolve("struct Inner { value: i64 } struct Outer { items: Vec<Inner> }");
    let model = crate::resolve::model::new(GenerationId::issue(), &program);
    let inner = struct_definition(&program, "Inner").0;
    let inner_identity = identity(inner);
    let proof = model
        .prove_struct(
            &inner_identity,
            inner.schema(),
            smallvec::smallvec![Dynamic::from(1_i64)],
        )
        .unwrap();
    let old: Dynamic = nominal::Struct::construct(&model, &inner_identity, inner.schema(), proof)
        .unwrap()
        .into();

    let changed = resolve("struct Inner { value: bool } struct Outer { items: Vec<Inner> }");
    let changed_model = crate::resolve::model::new(GenerationId::issue(), &changed);
    let outer = struct_definition(&changed, "Outer").0;
    let outer_identity = identity(outer);
    let items = Dynamic::from_array(vec![old]);
    let proof = changed_model
        .prove_struct(&outer_identity, outer.schema(), smallvec::smallvec![items])
        .unwrap();
    let value: Dynamic =
        nominal::Struct::construct(&changed_model, &outer_identity, outer.schema(), proof)
            .unwrap()
            .into();

    assert!(matches!(
        changed_model.validate_value(&value, &outer_identity, outer.schema()),
        Err(construction::Error::Member { .. })
    ));
}

/// A save that changes a struct's fields makes a new model, which
/// finds no definition by the old schema: a construction and a
/// method's entry check against the new one.
#[test]
fn a_saved_struct_is_checked_against_its_new_schema() {
    let program = resolve("struct State { value: i64 }");
    let model = crate::resolve::model::new(GenerationId::issue(), &program);
    let state = struct_definition(&program, "State").0;
    let state_identity = identity(state);
    let fields = || smallvec::smallvec![Dynamic::from(1_i64)];
    let proof = model
        .prove_struct(&state_identity, state.schema(), fields())
        .unwrap();
    let old: Dynamic = nominal::Struct::construct(&model, &state_identity, state.schema(), proof)
        .unwrap()
        .into();
    assert!(model
        .validate_entry(&old, &state_identity, state.schema())
        .is_ok());

    let saved = resolve("struct State { value: i64, ready: bool }");
    let saved_model = crate::resolve::model::new(GenerationId::issue(), &saved);
    let new_state = struct_definition(&saved, "State").0;
    assert!(matches!(
        saved_model.prove_struct(&state_identity, state.schema(), fields()),
        Err(construction::Error::SchemaMismatch { .. })
    ));
    assert!(matches!(
        saved_model.validate_entry(&old, &state_identity, new_state.schema()),
        Err(construction::Error::SchemaMismatch { .. })
    ));
    let proof = saved_model
        .prove_struct(
            &state_identity,
            new_state.schema(),
            smallvec::smallvec![Dynamic::from(1_i64), Dynamic::from(true)],
        )
        .unwrap();
    let new: Dynamic =
        nominal::Struct::construct(&saved_model, &state_identity, new_state.schema(), proof)
            .unwrap()
            .into();
    assert!(saved_model
        .validate_entry(&new, &state_identity, new_state.schema())
        .is_ok());
    assert!(matches!(
        model.validate_entry(&new, &state_identity, state.schema()),
        Err(construction::Error::SchemaMismatch { .. })
    ));

    // A save that keeps the fields keeps the old value valid (D553.6).
    let kept = resolve("#[derive(Clone)] struct State { value: i64 }");
    let kept_model = crate::resolve::model::new(GenerationId::issue(), &kept);
    let kept_state = struct_definition(&kept, "State").0;
    assert!(kept_model
        .validate_entry(&old, &state_identity, kept_state.schema())
        .is_ok());
}

/// A scalar field is checked by its value's kind: a number of the
/// other kind, or a `String` where a `bool` is, is refused.
#[test]
fn a_scalar_field_is_checked_by_its_values_kind() {
    let program = resolve("struct Sample { width: f32, count: u8, on: bool, name: String }");
    let model = crate::resolve::model::new(GenerationId::issue(), &program);
    let sample = struct_definition(&program, "Sample").0;
    let sample_identity = identity(sample);
    let prove =
        |fields: Vec<Dynamic>| model.prove_struct(&sample_identity, sample.schema(), fields.into());
    let text = || Dynamic::from(rawr_runtime::ImmutableString::from("a"));
    assert!(prove(vec![
        Dynamic::from_float(1.5),
        Dynamic::from(3_i64),
        Dynamic::from(true),
        text()
    ])
    .is_ok());
    for fields in [
        vec![
            Dynamic::from(1_i64),
            Dynamic::from(3_i64),
            Dynamic::from(true),
            text(),
        ],
        vec![
            Dynamic::from_float(1.5),
            Dynamic::from_float(3.0),
            Dynamic::from(true),
            text(),
        ],
        vec![
            Dynamic::from_float(1.5),
            Dynamic::from(3_i64),
            text(),
            text(),
        ],
        vec![
            Dynamic::from_float(1.5),
            Dynamic::from(3_i64),
            Dynamic::from(true),
            Dynamic::from(true),
        ],
    ] {
        assert!(matches!(
            prove(fields),
            Err(construction::Error::Member { .. })
        ));
    }
}

#[test]
fn default_materialization_uses_the_current_nominal_schema_recursively() {
    let program = resolve(
        "#[derive(Default)] struct Inner { enabled: bool } #[derive(Default)] struct Outer { count: i64, inner: Inner }",
    );
    let model = crate::resolve::model::new(GenerationId::issue(), &program);
    let outer = struct_definition(&program, "Outer").0;
    let value = model
        .materialize_default(&identity(outer), outer.schema())
        .unwrap();
    let outer_value = value.read_lock::<nominal::Struct>().unwrap();

    assert_eq!(outer_value.identity(), &identity(outer));
    assert_eq!(outer_value.schema(), outer.schema());
    assert_eq!(outer_value.fields()[0].as_int().unwrap(), 0);
    let inner_value = outer_value.fields()[1]
        .read_lock::<nominal::Struct>()
        .unwrap();
    assert!(!inner_value.fields()[0].as_bool().unwrap());
}

#[test]
fn default_materialization_rejects_types_without_the_capability() {
    let program = resolve("struct State { value: i64 }");
    let model = crate::resolve::model::new(GenerationId::issue(), &program);
    let state = struct_definition(&program, "State").0;

    assert!(matches!(
        model.materialize_default(&identity(state), state.schema()),
        Err(construction::Error::MissingDefault { .. })
    ));
}

fn resolve(source: &str) -> resolve::Program {
    let engine = Engine::new();
    resolve::resolve(engine.parse_unit(source).unwrap(), &host::Registry::new()).unwrap()
}

fn struct_definition<'a>(
    program: &'a resolve::Program,
    name: &str,
) -> (&'a type_def::Definition, &'a item::Struct) {
    let definition = definition(program, name);
    let shell = program
        .items()
        .iter()
        .find(|shell| shell.key.as_ref().is_some_and(|key| key.name() == name))
        .unwrap();
    let item::Kind::Struct(item) = &shell.kind else {
        panic!("expected struct");
    };
    (definition, item)
}

fn enum_definition<'a>(
    program: &'a resolve::Program,
    name: &str,
) -> (&'a type_def::Definition, &'a item::Enum) {
    let definition = definition(program, name);
    let shell = program
        .items()
        .iter()
        .find(|shell| shell.key.as_ref().is_some_and(|key| key.name() == name))
        .unwrap();
    let item::Kind::Enum(item) = &shell.kind else {
        panic!("expected enum");
    };
    (definition, item)
}

fn definition<'a>(program: &'a resolve::Program, name: &str) -> &'a type_def::Definition {
    program
        .types()
        .iter()
        .find(|definition| definition.name() == name)
        .unwrap()
}

fn identity(definition: &type_def::Definition) -> type_def::Identity {
    type_def::Identity::Script(definition.key().clone())
}
