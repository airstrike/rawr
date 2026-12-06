//! Terminal lookup classification through the actual package compiler.

use super::tests::{compiler, native_snapshot};
use super::{Error, Output};
use crate::{package, resolve};
use rawr_runtime::{host, Engine, Shared};

fn failure(engine: &Engine, source: &str) -> Error {
    match Output::transform_plain(
        package::Compiler::new(engine),
        &native_snapshot(source),
        &mut host::TestImportAllocation::default(),
        None,
    ) {
        Ok(_) => panic!("fixture must fail at its selected lookup: {source}"),
        Err(error) => error,
    }
}

#[test]
fn terminal_declared_native_function_and_type_absence_request_preparation() {
    let engine = compiler();
    for source in [
        "use native::new_function; pub fn sample() -> i64 { new_function() }",
        "pub fn sample() -> i64 { native::new_function() }",
        "pub fn sample(value: native::NewType) {}",
        "struct Holder { value: native::NewType }",
    ] {
        let error = failure(&engine, source);
        let Error::NativeMiss(error) = error else {
            panic!("native lookup must request one preparation: {source}: {error}")
        };
        assert!(error
            .report()
            .unwrap()
            .sources()
            .iter()
            .any(|evidence| evidence.text() == source));
    }
}

#[test]
fn terminal_native_miss_preserves_the_original_resolution_diagnostic() {
    let engine = compiler();
    let source = "use native::new_function; pub fn sample() {}";
    // Ordinary resolution binds a dependency path the facades hold no item
    // at as a macro, which rustc resolves (#2149, #2155).
    let snapshot = native_snapshot(source);
    let graph = package::Graph::load_snapshot(
        &engine,
        &snapshot,
        &mut crate::project::cargo::Answers::new(),
    )
    .unwrap();
    assert!(resolve::package::resolve(graph, engine.host_registry()).is_ok());
    // Against the retained facades it is the import's own miss, which
    // preparation answers.
    let Error::NativeMiss(captured) = failure(&engine, source) else {
        panic!("actual absent native import must have provenance")
    };
    assert_eq!(
        captured.report().unwrap().message(),
        "unresolved import `native::new_function`"
    );
}

#[test]
fn rawr_typos_shadowed_aliases_wrong_kinds_and_type_errors_remain_source_errors() {
    let engine = compiler();
    for source in [
        "pub fn sample() -> i64 { misspelled() }",
        "pub fn sample(value: MissingType) {}",
        "struct native {} pub fn sample() { native::missing(); }",
        "pub fn native() {} pub fn sample(value: native::MissingType) {}",
        "pub fn native() {} pub fn sample() { native::missing(); }",
        "pub fn sample() { let native = 1; native::missing(); }",
        "pub fn sample(value: native::echo) {}",
        "pub fn sample(value: native::echo::MissingType) {}",
        "use native::echo::missing; pub fn sample() {}",
        "pub fn sample() { native::echo::missing(); }",
        "pub fn sample() -> i64 { native::echo(true) }",
        "pub fn first() -> i64 { native::echo(1) } pub fn second() -> i64 { misspelled() }",
    ] {
        let error = failure(&engine, source);
        let Error::Source(error) = error else {
            panic!("ordinary source failure changed classification: {source}: {error}");
        };
        assert_ne!(
            error.category(),
            package::error::Category::Parse,
            "fixture must reach resolution/lowering: {source}: {error}"
        );
    }
    assert!(matches!(
        failure(&engine, "pub fn sample( {"),
        Error::Source(_)
    ));
}

/// Register on `engine` the `structure` crate's facade: its tuple struct
/// `Cell(i64)` and its struct `Meter { count: i64 }`, which the program
/// can't construct, with no structural adapter. `Cell`'s constructor's
/// selector.
pub(crate) fn structure(engine: &mut Engine) -> rawr_identity::Selector {
    let constructor =
        rawr_identity::Selector::StructConstructor(rawr_identity::Form::Tuple { arity: 1 });
    let field = serde_json::from_str(r#"{"StructField":{"index":0,"name":"0"}}"#).unwrap();
    let count = serde_json::from_str(r#"{"StructField":{"index":0,"name":"count"}}"#).unwrap();
    let mut builder =
        host::facade::Builder::new("structure", host::facade::Abi::new(1).unwrap()).unwrap();
    builder
        .imported_type(
            "Cell",
            host::type_def::import::Identity::new([61; 32]),
            &[],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Struct {
                form: host::type_def::Form::Tuple,
                constructor: Some(constructor.clone()),
                fields: Box::from([host::type_def::Field::new(
                    "0".into(),
                    host::type_ref::Type::builtin(host::type_ref::Builtin::I64),
                    field,
                )]),
                constructible: true,
                unsupported: None,
                layout: None,
            }),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    builder
        .imported_type(
            "Meter",
            host::type_def::import::Identity::new([65; 32]),
            &[],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Struct {
                form: host::type_def::Form::Record,
                constructor: None,
                fields: Box::from([host::type_def::Field::new(
                    "count".into(),
                    host::type_ref::Type::builtin(host::type_ref::Builtin::I64),
                    count,
                )]),
                constructible: false,
                unsupported: None,
                layout: None,
            }),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    constructor
}

/// A member a crate type the running build holds natively lacks there, as
/// `Text`'s `Widget::overlay` that a from-source `Container` calls on its
/// content, is a resident miss whatever form names it: a save refuses it
/// at the use and never prepares (D1157.3). A program's own type's is the
/// program's error.
#[test]
fn terminal_member_absence_of_a_resident_type_is_a_resident_miss() {
    let mut engine = compiler();
    structure(&mut engine);
    for source in [
        "use structure::Cell; pub fn sample(value: Cell) { value.new_method(); }",
        "use structure::Cell; pub fn sample(value: Cell) -> i64 { value.new_field }",
        "use structure::Cell; pub fn sample() { Cell::new_associated(); }",
        "pub fn sample() { structure::Cell::new_associated(); }",
    ] {
        let error = failure(&engine, source);
        assert!(
            matches!(error, Error::ResidentMiss { .. }),
            "a resident type's member miss is refused, never prepared: {source}: {error}"
        );
    }
    let source = "struct Cell { value: i64 } pub fn sample(value: Cell) { value.new_method(); }";
    assert!(matches!(failure(&engine, source), Error::Source(_)));
}

/// A call of a method a crate type declares inherently, which the running
/// build holds no native code for, misses an instance of a type the build
/// holds natively: a save refuses it at the call and never prepares, as
/// a from-source `Container::diff` calls `Tree::diff_children` (D1157.3).
#[test]
fn an_unbound_inherent_method_of_a_resident_type_is_a_resident_miss() {
    let mut engine = compiler();
    let mut builder =
        host::facade::Builder::new("declared", host::facade::Abi::new(1).unwrap()).unwrap();
    builder
        .imported_type(
            "Tree",
            host::type_def::import::Identity::new([71; 32]),
            &[],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Opaque),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    builder.inherent("Tree", &["diff_children"]);
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    let source = "use declared::Tree; pub fn sample(tree: &mut Tree) { tree.diff_children(); }";
    let Error::ResidentMiss { what, .. } = failure(&engine, source) else {
        panic!("an unbound inherent method of a resident type is a resident miss");
    };
    assert_eq!(
        what,
        "calling the method `diff_children` of `declared::Tree`"
    );
}

/// A trait function of a crate type's impl the running build holds no
/// native code for, as the derived `Default::default` that
/// `Option::unwrap_or_default` calls on iced's `Rectangle`, misses a
/// member of a type the build holds natively: a save refuses it at the
/// call and never prepares (D1157.3).
#[test]
fn an_unheld_default_of_a_resident_type_is_a_resident_miss() {
    let mut engine = compiler();
    let mut builder =
        host::facade::Builder::new("declared", host::facade::Abi::new(1).unwrap()).unwrap();
    builder
        .imported_type(
            "Bounds",
            host::type_def::import::Identity::new([72; 32]),
            &[rawr_runtime::capability::Kind::Default],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Opaque),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    let source = "use declared::Bounds; \
                  pub fn sample(value: Option<Bounds>) -> Bounds { value.unwrap_or_default() }";
    let Error::ResidentMiss { what, .. } = failure(&engine, source) else {
        panic!("an unheld default of a resident type is a resident miss");
    };
    assert_eq!(what, "calling the function `default` of `declared::Bounds`");
}

/// A missing adapter is generated on demand. One of the wrong kind can
/// only come from a rawr bug, so it panics naming the invariant (D664).
#[test]
#[should_panic(expected = "the structural adapter found for an operation is of its kind")]
fn absent_structural_adapter_is_a_miss_but_wrong_adapter_kind_panics() {
    let mut engine = compiler();
    let constructor = structure(&mut engine);
    let source = "use structure::Cell; pub fn sample() -> i64 { let value = Cell(1); value.0 }";
    let error = failure(&engine, source);
    assert!(matches!(error, Error::ResidentMiss { .. }), "{error}");
    let definition = host::structural::Definition::new(
        engine
            .host_registry()
            .type_owner("structure::Cell")
            .unwrap()
            .clone(),
        "structure::Cell".into(),
        constructor.fingerprint(),
        [62; 32],
        [63; 32],
        1,
        [64; 32],
        host::structural::Kind::Field { copy: true },
    );
    engine
        .host_registry_mut()
        .admit_structural(definition, &mut host::TestImportAllocation::default())
        .unwrap();
    failure(&engine, source);
}

#[test]
fn capture_and_lowering_allocation_refusals_precede_native_miss_classification() {
    let engine = compiler();
    let snapshot = native_snapshot("pub fn sample() -> i64 { native::new_function() }");
    // What the whole path charges before it classifies the miss.
    let mut probe = host::TestImportAllocation::default();
    let missed =
        Output::transform_plain(package::Compiler::new(&engine), &snapshot, &mut probe, None);
    assert!(matches!(missed, Err(Error::NativeMiss(_))));
    let (items, bytes) = probe.usage();
    for mut allocation in [
        host::TestImportAllocation::new(0, 0),
        host::TestImportAllocation::new(items - 1, bytes),
        host::TestImportAllocation::new(items, bytes - 1),
    ] {
        let error = match Output::transform_plain(
            package::Compiler::new(&engine),
            &snapshot,
            &mut allocation,
            None,
        ) {
            Ok(_) => panic!("bounded metadata account must refuse this compilation"),
            Err(error) => error,
        };
        assert!(matches!(error, Error::Resource(_)), "{error}");
    }
    let mut enough = host::TestImportAllocation::new(items, bytes);
    let missed = Output::transform_plain(
        package::Compiler::new(&engine),
        &snapshot,
        &mut enough,
        None,
    );
    assert!(matches!(missed, Err(Error::NativeMiss(_))));
}

/// An unresolved `use` of a declared crate's path at which the retained
/// facades hold nothing is the runner's miss wherever it is reported, as a
/// crate macro's expansion reports `use iced::widget::container` at the
/// macro's call: preparation answers it. A path through a crate item stays
/// the program's error.
#[test]
fn an_unheld_crate_import_reported_anywhere_requests_preparation() {
    let engine = compiler();
    let snapshot = native_snapshot("use native::new_function; pub fn sample() {}");
    let graph = package::Graph::load_snapshot(
        &engine,
        &snapshot,
        &mut crate::project::cargo::Answers::new(),
    )
    .unwrap();
    let native =
        resolve::native::Capture::from_graph(&graph, &mut host::TestImportAllocation::default())
            .unwrap();
    let source = rawr_runtime::program::source::Id::from_index(0);
    let import = |path: &str| resolve::Error::UnknownImport {
        path: path.into(),
        reference: rawr_runtime::Span::new(
            rawr_runtime::Position::new(9, 3),
            rawr_runtime::Position::new(9, 9),
        ),
        missing: resolve::Unresolved::Path,
    };
    assert!(super::unheld_import(
        &native,
        engine.host_registry(),
        source,
        &import("native::new_function")
    ));
    // A module of the name is all the facades hold there.
    assert!(super::unheld_import(
        &native,
        engine.host_registry(),
        source,
        &import("native::panel")
    ));
    assert!(!super::unheld_import(
        &native,
        engine.host_registry(),
        source,
        &import("native::echo::missing")
    ));
    assert!(!super::unheld_import(
        &native,
        engine.host_registry(),
        source,
        &import("undeclared::new_function")
    ));
}
