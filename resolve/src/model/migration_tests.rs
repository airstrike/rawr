//! program::model::migration's tests, whose models crate::model builds
//! from resolved programs.

use rawr_runtime::program::model::migration::rename;
use rawr_runtime::program::GenerationId;
use rawr_runtime::types::dynamic::Union;
use rawr_runtime::types::nominal;
use rawr_runtime::{host, type_def, Dynamic, Engine, ImmutableString};

fn resolved(source: &str) -> crate::Program {
    let engine = Engine::new();
    crate::resolve(engine.parse_unit(source).unwrap(), &host::Registry::new()).unwrap()
}

fn definition<'a>(program: &'a crate::Program, name: &str) -> &'a type_def::Definition {
    program
        .types()
        .iter()
        .find(|definition| definition.name() == name)
        .unwrap()
}

/// A live value of the struct `name` the program `old` declares,
/// whose fields are `fields`, rewritten to the one `new` declares, as
/// the report says it and with its fields after.
fn rewritten(old: &str, new: &str, name: &str, fields: Vec<Dynamic>) -> (String, Vec<Dynamic>) {
    let (old, new) = (resolved(old), resolved(new));
    let (running, next) = (
        crate::model::new(GenerationId::issue(), &old),
        crate::model::new(GenerationId::issue(), &new),
    );
    let definition = definition(&old, name);
    let identity = type_def::Identity::Script(definition.key().clone());
    let proof = running
        .prove_struct(&identity, definition.schema(), fields.into_iter().collect())
        .unwrap();
    let mut roots = [Dynamic::from(
        nominal::Struct::construct(&running, &identity, definition.schema(), proof).unwrap(),
    )];
    let migration = next.migration(&running, [(&identity, definition.schema())]);
    let survey = migration.survey(&mut roots, false, 0).unwrap();
    let defaults = migration.defaults(&survey, &|_| None).unwrap();
    let report = migration
        .rewrite(&mut roots, defaults)
        .unwrap()
        .report()
        .to_owned();
    let [value] = roots;
    let Union::Struct(value, ..) = value.union() else {
        panic!("a struct");
    };
    (report, value.fields().to_vec())
}

/// A field whose declaration changed only its name is the same field
/// and keeps its value (D1164); one whose type changed too is a new
/// field, with its `Default`, and the old one drops (D976.1).
#[test]
fn a_renamed_field_keeps_its_value_unless_its_type_changed_too() {
    let old = "struct Gauge2698 { level: i64, step: i64 }\nfn main() {}\n";
    let (report, fields) = rewritten(
        old,
        "struct Gauge2698 { level: i64, stride: i64 }\nfn main() {}\n",
        "Gauge2698",
        vec![Dynamic::from(4_i64), Dynamic::from(7_i64)],
    );
    assert_eq!(report, "`Gauge2698` renamed `step` to `stride`, state kept");
    assert_eq!(
        fields.iter().map(Dynamic::as_int).collect::<Vec<_>>(),
        [Ok(4), Ok(7)]
    );
    let (report, fields) = rewritten(
        old,
        "struct Gauge2698 { level: i64, stride: u8 }\nfn main() {}\n",
        "Gauge2698",
        vec![Dynamic::from(4_i64), Dynamic::from(7_i64)],
    );
    assert_eq!(
        report,
        "`Gauge2698` gained `stride` (default), dropped `step`, state kept"
    );
    assert_eq!(fields[0].as_int(), Ok(4));
    assert_eq!(fields[1].as_int(), Ok(0));
}

/// A live value the walk misses refuses the save, unless a call may
/// have it now: then the save waits for the next admission point
/// (D1164).
#[test]
fn a_missed_value_waits_while_a_call_has_one_and_refuses_otherwise() {
    let old = resolved("struct Held2698 { level: i64 }\nfn main() {}\n");
    let new = resolved("struct Held2698 { level: i64, step: i64 }\nfn main() {}\n");
    let (running, next) = (
        crate::model::new(GenerationId::issue(), &old),
        crate::model::new(GenerationId::issue(), &new),
    );
    let definition = definition(&old, "Held2698");
    let identity = type_def::Identity::Script(definition.key().clone());
    let proof = running
        .prove_struct(
            &identity,
            definition.schema(),
            [Dynamic::from(1_i64)].into_iter().collect(),
        )
        .unwrap();
    let _missed =
        nominal::Struct::construct(&running, &identity, definition.schema(), proof).unwrap();
    let migration = next.migration(&running, [(&identity, definition.schema())]);
    assert!(matches!(
        migration.survey(&mut [], false, 1),
        Err((
            rawr_runtime::program::model::migration::Refusal::Busy { .. },
            None
        ))
    ));
    assert!(matches!(
        migration.survey(&mut [], false, 0),
        Err((
            rawr_runtime::program::model::migration::Refusal::Unreached { .. },
            None
        ))
    ));
}

/// A new field is the renamed old one only at the old one's place,
/// with its type and attributes, and when no new field keeps the old
/// one's name.
#[test]
fn a_rename_needs_the_same_place_type_and_attributes() {
    let program = |fields: &str| {
        let program = resolved(&format!("struct Pane2698 {{ {fields} }}\nfn main() {{}}\n"));
        definition(&program, "Pane2698").schema().clone()
    };
    let plain = [ImmutableString::new(), ImmutableString::new()];
    let attributed = [ImmutableString::new(), ImmutableString::from("serde(skip)")];
    let renames = |old: &str, new: &str, attributes: [&[ImmutableString]; 2]| {
        let (old, new) = (program(old), program(new));
        let (before, after) = (old.members(), new.members());
        (0..after.len())
            .filter_map(|index| rename(&before, &after, index, attributes))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        renames("a: i64, b: i64", "a: i64, c: i64", [&plain, &plain]),
        [1]
    );
    assert_eq!(
        renames("a: i64, b: i64", "c: i64, d: i64", [&plain, &plain]),
        [0, 1]
    );
    assert!(renames("a: i64, b: i64", "a: i64, c: i64", [&plain, &attributed]).is_empty());
    // `b` moved to where `a` was: `c` is new, and `a` drops.
    assert!(renames("a: i64, b: i64", "b: i64, c: i64", [&plain, &plain]).is_empty());
    assert!(renames("a: i64, b: i64", "a: i64, b: i64, c: i64", [&plain, &plain]).is_empty());
}
