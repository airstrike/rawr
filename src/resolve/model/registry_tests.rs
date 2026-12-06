//! host::runtime's test whose models resolve::model builds from resolved
//! programs.

use std::any::TypeId;

use crate::resolve;
use rawr_runtime::host::runtime::{type_ref, Registry};
use rawr_runtime::program::GenerationId;
use rawr_runtime::types::nominal;
use rawr_runtime::{host, type_def, Dynamic, Engine};

#[test]
fn nominal_validation_rejects_the_same_identity_with_a_stale_schema() {
    let old = resolved("struct State { value: i64 }");
    let old_model = crate::resolve::model::new(GenerationId::issue(), &old);
    let old_definition = definition(&old, "State");
    let identity = type_def::Identity::Script(old_definition.key().clone());
    let proof = old_model
        .prove_struct(
            &identity,
            old_definition.schema(),
            smallvec::smallvec![Dynamic::from(1_i64)],
        )
        .unwrap();
    let value: Dynamic =
        nominal::Struct::construct(&old_model, &identity, old_definition.schema(), proof)
            .unwrap()
            .into();

    let current = resolved("struct State { value: bool }");
    let current_model = crate::resolve::model::new(GenerationId::issue(), &current);
    let current_definition = definition(&current, "State");
    let expected = type_ref::Type::script(
        identity,
        current_definition.schema().clone(),
        current_definition.kind(),
        TypeId::of::<Dynamic>(),
        Box::default(),
    );
    let registry = Registry::new();
    let error = expected
        .validate(&value, &current_model, &registry)
        .unwrap_err();
    assert!(matches!(
        error,
        type_ref::Error::Nominal(rawr_runtime::program::construction::Error::SchemaMismatch { .. })
    ));
}

fn resolved(source: &str) -> resolve::Program {
    let engine = Engine::new();
    resolve::resolve(engine.parse_unit(source).unwrap(), &host::Registry::new()).unwrap()
}

fn definition<'a>(program: &'a resolve::Program, name: &str) -> &'a type_def::Definition {
    program
        .types()
        .iter()
        .find(|definition| definition.name() == name)
        .unwrap()
}
