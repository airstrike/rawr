//! Same-pass executable lowering and imported-use parity checks.

use super::{ImportedOutput, ImportedUse};
use crate::package::Compiler;
use crate::resolve;
use rawr_import::classify::representability::convert;
use rawr_import::surface::identity;
use rawr_runtime::host::{facade, item, signature, type_ref};
use rawr_runtime::{host, Dynamic, Engine, Shared};

const CALLS: &str = r#"
use native::{apply, identity, increment};
pub fn run() -> i64 { apply(identity(41), increment) }
"#;

fn selector(id: u8) -> rawr_identity::Selector {
    rawr_identity::Selector::Function {
        item: rawr_identity::Definition::authenticated([id; 32]),
    }
}

fn call_facade() -> facade::Definition {
    let mut builder = facade::Builder::new("native", facade::Abi::new(1).unwrap()).unwrap();
    let integer = type_ref::Type::builtin(type_ref::Builtin::I64);
    let mut increment = signature::Builder::new();
    increment.parameter(integer.clone()).output(integer.clone());
    builder
        .item(
            item::Definition::function("increment", increment.finish())
                .unwrap()
                .imported(selector(1)),
        )
        .unwrap();
    let mut identity = signature::Builder::new();
    identity.type_parameter("T", &[]).unwrap();
    identity
        .parameter(type_ref::Type::parameter("T").unwrap())
        .output(type_ref::Type::parameter("T").unwrap());
    builder
        .item(
            item::Definition::function("identity", identity.finish())
                .unwrap()
                .imported(selector(2)),
        )
        .unwrap();
    let mut apply = signature::Builder::new();
    apply
        .parameter(integer.clone())
        .parameter(type_ref::Type::imported_function_item(
            integer.clone(),
            integer.clone(),
        ))
        .output(integer);
    builder
        .item(
            item::Definition::function("apply", apply.finish())
                .unwrap()
                .imported(selector(3)),
        )
        .unwrap();
    let mut make = signature::Builder::new();
    make.type_parameter("T", &[]).unwrap();
    make.output(type_ref::Type::parameter("T").unwrap());
    builder
        .item(
            item::Definition::function("make", make.finish())
                .unwrap()
                .imported(selector(4)),
        )
        .unwrap();
    let mut made = signature::Builder::new();
    made.type_parameter("T", &[rawr_runtime::capability::Kind::Default])
        .unwrap();
    made.output(type_ref::Type::parameter("T").unwrap());
    builder
        .item(
            item::Definition::function("made", made.finish())
                .unwrap()
                .imported(selector(6)),
        )
        .unwrap();
    let mut idle = signature::Builder::new();
    idle.output(type_ref::Type::builtin(type_ref::Builtin::I64));
    builder
        .item(
            item::Definition::function("idle", idle.finish())
                .unwrap()
                .imported(selector(5))
                .discardable()
                .elidable(),
        )
        .unwrap();
    builder.finish().unwrap()
}

fn program(engine: &Engine, source: &str) -> resolve::Program {
    resolve::resolve(engine.parse_unit(source).unwrap(), engine.host_registry()).unwrap()
}

fn lower(
    engine: &Engine,
    program: resolve::Program,
    allocation: &mut impl host::ImportAllocation,
) -> Result<(crate::program::Executable, ImportedOutput), resolve::ImportedFailure> {
    crate::program::Executable::from_package_with_uses(
        engine,
        None,
        None,
        program,
        allocation,
        None,
        rawr_runtime::OptimizationLevel::None,
    )
}

fn parity(engine: &Engine, source: &str) -> (crate::program::Executable, ImportedOutput) {
    let program = program(engine, source);
    let mut symbolic_allocation = host::TestImportAllocation::default();
    let symbolic = super::imported(
        engine,
        &program,
        &engine.host_registry().share(),
        &mut symbolic_allocation,
        None,
        &|_| false,
    )
    .unwrap_or_else(|failure| panic!("symbolic fixture: {}", failure.into_error()));
    let mut actual_allocation = host::TestImportAllocation::default();
    let (executable, actual) = lower(engine, program, &mut actual_allocation)
        .unwrap_or_else(|failure| panic!("executable fixture: {}", failure.into_error()));
    assert_eq!(actual.uses, symbolic.uses);
    assert_eq!(actual_allocation.usage(), symbolic_allocation.usage());
    (executable, actual)
}

fn used<'a>(uses: &'a [ImportedUse], path: &str) -> &'a ImportedUse {
    uses.iter().find(|used| used.path == path).unwrap()
}

/// The instance key the generated runner binds `used`'s adapter under:
/// each crate function it passes is part of it (#2003).
fn instance(used: &ImportedUse) -> [u8; 32] {
    let items = used
        .functions
        .iter()
        .map(|function| (function.position, function.selector.fingerprint()))
        .collect::<Vec<_>>();
    rawr_import::surface::instance::key_with_items(
        &used.types,
        &used.constants,
        &used.slots,
        &items,
    )
}

#[test]
fn executable_use_collection_retains_concrete_types_and_static_operands() {
    let mut engine = Engine::new();
    engine.register_host_facade(call_facade()).unwrap();
    let engine = Shared::new(engine);
    let (executable, collected) = parity(&engine, CALLS);
    assert_eq!(collected.uses.len(), 2);
    assert_eq!(
        used(&collected.uses, "native::identity").types.as_ref(),
        [convert::Type::Builtin(convert::Builtin::I64)]
    );
    let apply = used(&collected.uses, "native::apply");
    assert_eq!(apply.selector, selector(3));
    assert_eq!(apply.functions.len(), 1);
    assert_eq!(apply.functions[0].position, 1);
    assert_eq!(apply.functions[0].path, "native::increment");
    assert_eq!(apply.functions[0].selector, selector(1));
    assert!(!apply.functions[0].span.is_none());
    assert!(collected.uses.iter().all(|used| !used.span.is_none()));

    let ordinary = Compiler::new(&engine).compile_executable(CALLS).unwrap();
    assert_eq!(
        executable.runtime_requirements(),
        ordinary.runtime_requirements()
    );
    assert_eq!(executable.host_dependencies(), ordinary.host_dependencies());
    let authority = crate::program::Authority::new(&engine, executable).unwrap();
    let run = authority
        .items()
        .find(|item| item.key().name() == "run")
        .unwrap()
        .clone();
    let mut runtime = host::runtime::Builder::new(call_facade());
    // A generic item's call reaches only its own instance's adapter.
    let identity = used(&collected.uses, "native::identity");
    runtime
        .bind_imported_instance(
            identity.selector.fingerprint(),
            instance(identity),
            &identity.path,
            |_, args| {
                assert_eq!(args.len(), 1);
                Ok(args[0].take())
            },
        )
        .unwrap();
    assert!(runtime.accepts_imported(&selector(3).fingerprint()));
    // A call that passes a crate function reaches the adapter of that
    // function's instance (#2003).
    runtime
        .bind_imported_instance(
            apply.selector.fingerprint(),
            instance(apply),
            &apply.path,
            |_, args| {
                assert_eq!(
                    args.len(),
                    1,
                    "static function operands never enter runtime dispatch"
                );
                Ok(Dynamic::from(args[0].as_int().unwrap() + 1))
            },
        )
        .unwrap();
    let mut registry = host::runtime::Registry::new();
    registry.install(runtime.finish()).unwrap();
    let result = authority
        .invoke_bound(&run, &mut [], Shared::new(registry))
        .unwrap();
    assert_eq!(result.as_int().unwrap(), 42);
}

#[test]
fn imported_function_called_by_name_and_full_path_runs() {
    let mut engine = Engine::new();
    engine.register_host_facade(call_facade()).unwrap();
    let engine = Shared::new(engine);
    let (executable, collected) = parity(
        &engine,
        "use native::{apply, identity, increment};\npub fn run() -> i64 { apply(native::identity(identity(41)), increment) }\n",
    );
    let authority = crate::program::Authority::new(&engine, executable).unwrap();
    let run = authority
        .items()
        .find(|item| item.key().name() == "run")
        .unwrap()
        .clone();
    let mut runtime = host::runtime::Builder::new(call_facade());
    // Both paths reach one instance of `identity`, so one adapter serves
    // both calls.
    let identities = collected
        .uses
        .iter()
        .filter(|used| used.path == "native::identity")
        .map(instance)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(identities.len(), 1);
    let identity = used(&collected.uses, "native::identity");
    runtime
        .bind_imported_instance(
            identity.selector.fingerprint(),
            instance(identity),
            &identity.path,
            |_, args| Ok(args[0].take()),
        )
        .unwrap();
    assert!(runtime.accepts_imported(&selector(3).fingerprint()));
    let apply = used(&collected.uses, "native::apply");
    runtime
        .bind_imported_instance(
            apply.selector.fingerprint(),
            instance(apply),
            &apply.path,
            |_, args| Ok(Dynamic::from(args[0].take().as_int().unwrap() + 1)),
        )
        .unwrap();
    let mut registry = host::runtime::Registry::new();
    registry.install(runtime.finish()).unwrap();
    let result = authority
        .invoke_bound(&run, &mut [], Shared::new(registry))
        .unwrap();
    assert_eq!(result.as_int().unwrap(), 42);
}

#[test]
fn executable_use_collection_covers_functions_methods_and_entry_script() {
    let mut engine = Engine::new();
    engine.register_host_facade(call_facade()).unwrap();
    let (executable, collected) = parity(
        &engine,
        r#"
use native::identity;
struct State {}
impl State { fn value(&self) -> i64 { identity(7) } }
pub fn value() -> bool { identity(true) }
identity(42)
"#,
    );
    assert_eq!(collected.uses.len(), 3);
    assert!(collected
        .uses
        .iter()
        .any(|used| used.types.as_ref() == [convert::Type::Builtin(convert::Builtin::Bool)]));
    assert!(executable.item_count() >= 2);
}

#[test]
fn executable_use_collection_preserves_original_cumulative_allocation() {
    let mut engine = Engine::new();
    engine.register_host_facade(call_facade()).unwrap();
    let mut measured = host::TestImportAllocation::default();
    lower(&engine, program(&engine, CALLS), &mut measured)
        .unwrap_or_else(|failure| panic!("measured fixture: {}", failure.into_error()));
    let (items, bytes) = measured.usage();
    // The lowering shares the engine's registry, so what it charges is
    // its program's, whatever else the engine registered (#1065).
    let mut wider = Engine::new();
    wider.register_host_facade(call_facade()).unwrap();
    wider
        .host_registry_mut()
        .register_type::<std::time::Duration>("Unused")
        .unwrap();
    let mut wider_measured = host::TestImportAllocation::default();
    lower(&wider, program(&wider, CALLS), &mut wider_measured)
        .unwrap_or_else(|failure| panic!("wider fixture: {}", failure.into_error()));
    assert_eq!(wider_measured.usage(), (items, bytes));
    for mut allocation in [
        host::TestImportAllocation::new(0, usize::MAX),
        host::TestImportAllocation::new(items - 1, usize::MAX),
        host::TestImportAllocation::new(usize::MAX, bytes - 1),
    ] {
        assert!(matches!(
            lower(&engine, program(&engine, CALLS), &mut allocation),
            Err(resolve::ImportedFailure::Surface(
                rawr_import::surface::Error::Allocation
            ))
        ));
    }
    let mut original = host::TestImportAllocation::new(items, bytes);
    host::ImportAllocation::retain_checked(&mut original, Some(1), Some(1)).unwrap();
    assert!(matches!(
        lower(&engine, program(&engine, CALLS), &mut original),
        Err(resolve::ImportedFailure::Surface(
            rawr_import::surface::Error::Allocation
        ))
    ));
    assert!(
        original.usage().0 > 1,
        "the supplied ledger retains the work already charged"
    );
}

#[test]
fn executable_use_collection_preserves_positioned_lowering_diagnostics() {
    let mut engine = Engine::new();
    engine.register_host_facade(call_facade()).unwrap();
    let source = "use native::identity;\npub fn run() -> i64 { identity(true) }";
    let resolved = program(&engine, source);
    let original_source = resolved.source().entry();
    let failure = match lower(
        &engine,
        resolved,
        &mut host::TestImportAllocation::default(),
    ) {
        Err(resolve::ImportedFailure::Lowering(failure)) => failure,
        _ => panic!("a type error must remain a lowering diagnostic"),
    };
    let (evidence, error) = failure.into_parts();
    assert!(
        matches!(evidence, resolve::LoweringEvidence::Original(source) if source == original_source)
    );
    assert!(!error.position().is_none());
    let ordinary = Compiler::new(&engine)
        .compile_executable(source)
        .unwrap_err();
    assert_eq!(error.to_string(), ordinary.to_string());
    assert_eq!(error.position(), ordinary.position());
}

#[test]
fn executable_use_collection_retains_profile_event_mapper_seals() {
    let mut builder = facade::Builder::new("events", facade::Abi::new(1).unwrap()).unwrap();
    let identity = host::type_def::import::Identity::new([9; 32]);
    builder
        .imported_type(
            "Signal",
            identity,
            &[],
            Box::from(["Message".into()]),
            Box::default(),
            Shared::new(host::type_def::Shape::Opaque),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    let mut on = signature::Builder::new();
    on.type_parameter("Message", &[]).unwrap();
    on.parameter(type_ref::Type::imported_function_item(
        type_ref::Type::builtin(type_ref::Builtin::Bool),
        type_ref::Type::parameter("Message").unwrap(),
    ))
    .output(type_ref::Type::imported(
        identity,
        [type_ref::Type::parameter("Message").unwrap()],
    ));
    builder
        .item(
            item::Definition::associated_function("Signal::on", on.finish())
                .unwrap()
                .imported(rawr_identity::Selector::AssociatedFunction {
                    item: rawr_identity::Definition::authenticated([10; 32]),
                }),
        )
        .unwrap();
    let mut engine = Engine::new();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    let (executable, collected) = parity(
        &engine,
        r#"
use events::Signal;
enum Message { Changed(bool) }
pub fn mapper(value: bool) -> Message { Message::Changed(value) }
pub fn run() { let signal = Signal::on(mapper); }
"#,
    );
    let on = used(&collected.uses, "events::Signal::on");
    let [mapper] = on.mappers.as_ref() else {
        panic!("one event mapper is retained");
    };
    assert_eq!(mapper.position, 0);
    assert_ne!(mapper.seal, [0; 16]);
    assert!(!mapper.span.is_none());
    assert!(
        matches!(on.types.as_ref(), [convert::Type::ProfileMessage { mapper: seal, payload }] if seal == &mapper.seal && payload.as_ref() == &convert::Type::Builtin(convert::Builtin::Bool))
    );
    assert_eq!(executable.runtime_requirements().len(), 1);
}

#[test]
fn executable_use_collection_requires_and_retains_exact_structural_adapters() {
    let constructor =
        rawr_identity::Selector::StructConstructor(rawr_identity::Form::Tuple { arity: 1 });
    let field: rawr_identity::Selector =
        serde_json::from_str(r#"{"StructField":{"index":0,"name":"0"}}"#).unwrap();
    let mut builder = facade::Builder::new("structure", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .imported_type(
            "Cell",
            host::type_def::import::Identity::new([11; 32]),
            &[],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Struct {
                form: host::type_def::Form::Tuple,
                constructor: Some(constructor.clone()),
                fields: Box::from([host::type_def::Field::new(
                    "0".into(),
                    type_ref::Type::builtin(type_ref::Builtin::I64),
                    field.clone(),
                )]),
                constructible: true,
                unsupported: None,
                layout: None,
            }),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    let mut engine = Engine::new();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    let source = "use structure::Cell; pub fn run() -> i64 { let cell = Cell(41); cell.0 }";
    let failure = match lower(
        &engine,
        program(&engine, source),
        &mut host::TestImportAllocation::default(),
    ) {
        Err(resolve::ImportedFailure::Lowering(failure)) => failure.into_error(),
        _ => panic!("collection cannot replace structural adapter admission"),
    };
    assert!(failure
        .to_string()
        .contains("constructing it is not supported in Rawr yet"));
    for (selector, kind) in [
        (&constructor, host::structural::Kind::Constructor),
        (&field, host::structural::Kind::Field { copy: true }),
    ] {
        let definition = host::structural::Definition::new(
            engine
                .host_registry()
                .type_owner("structure::Cell")
                .unwrap()
                .clone(),
            "structure::Cell".into(),
            selector.fingerprint(),
            [12; 32],
            [13; 32],
            1,
            [14; 32],
            kind,
        );
        engine
            .host_registry_mut()
            .admit_structural(definition, &mut host::TestImportAllocation::default())
            .unwrap();
    }
    let (executable, collected) = parity(&engine, source);
    assert!(collected
        .uses
        .iter()
        .any(|used| used.selector == constructor));
    assert!(collected.uses.iter().any(|used| used.selector == field));
    assert_eq!(executable.runtime_requirements().len(), 2);
}

/// A construction of a crate type the program names through another
/// crate's re-export, as swatch's `iced::Shadow { .. }` is iced_winit's
/// `core::Shadow`, is recorded at the path of the row the runner holds for
/// the type, below its own crate's root (`iced_core::Shadow`), where the
/// path the program spells it by holds none (D1157.2).
#[test]
fn a_construction_through_a_reexport_is_recorded_at_the_held_rows_path() {
    let constructor =
        rawr_identity::Selector::StructConstructor(rawr_identity::Form::Tuple { arity: 1 });
    let shadow = host::type_def::import::Identity::new([21; 32]);
    let mut engine = Engine::new();
    for (root, module) in [("shapes", None), ("shell", Some("core"))] {
        let mut builder = facade::Builder::new(root, facade::Abi::new(1).unwrap()).unwrap();
        let path = match module {
            Some(module) => {
                builder.module(module).unwrap();
                format!("{module}::Shadow")
            }
            None => "Shadow".to_owned(),
        };
        builder
            .imported_type(
                &path,
                shadow,
                &[],
                Box::default(),
                Box::default(),
                Shared::new(host::type_def::Shape::Struct {
                    form: host::type_def::Form::Tuple,
                    constructor: Some(constructor.clone()),
                    fields: Box::from([host::type_def::Field::new(
                        "0".into(),
                        type_ref::Type::builtin(type_ref::Builtin::I64),
                        serde_json::from_str(r#"{"StructField":{"index":0,"name":"0"}}"#).unwrap(),
                    )]),
                    constructible: true,
                    unsupported: None,
                    layout: None,
                }),
                &mut host::TestImportAllocation::default(),
            )
            .unwrap();
        engine
            .register_host_facade(builder.finish().unwrap())
            .unwrap();
    }
    let definition = host::structural::Definition::new(
        engine
            .host_registry()
            .type_owner("shapes::Shadow")
            .unwrap()
            .clone(),
        "shapes::Shadow".into(),
        constructor.fingerprint(),
        [22; 32],
        [23; 32],
        1,
        [24; 32],
        host::structural::Kind::Constructor,
    );
    engine
        .host_registry_mut()
        .admit_structural(definition, &mut host::TestImportAllocation::default())
        .unwrap();
    let (_, collected) = parity(
        &engine,
        "use shell::core::Shadow; pub fn run() { let _ = Shadow(4); }",
    );
    let paths = collected
        .uses
        .iter()
        .filter(|used| used.selector == constructor)
        .map(|used| used.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(paths, ["shapes::Shadow"]);
}

#[test]
fn a_missing_structural_row_names_its_operation() {
    use host::structural::Kind;
    let field: rawr_identity::Selector =
        serde_json::from_str(r#"{"StructField":{"index":0,"name":"children"}}"#).unwrap();
    let variant: rawr_identity::Selector =
        serde_json::from_str(r#"{"EnumVariant":{"index":0,"name":"Leaf","form":"Unit"}}"#).unwrap();
    for (kind, selector, said) in [
        (Kind::LendMut, &field, "lending this field mutably (`&mut`)"),
        (
            Kind::Borrow { field: 0 },
            &field,
            "borrowing this field (`&`)",
        ),
        (Kind::Store, &field, "assigning to this field"),
        (Kind::Match, &variant, "matching on this variant"),
        (Kind::Constructor, &field, "constructing it"),
    ] {
        assert_eq!(super::structural_use(kind, selector), said);
    }
}

#[test]
fn executable_use_collection_waits_for_return_and_outer_call_inference() {
    let mut engine = Engine::new();
    engine.register_host_facade(call_facade()).unwrap();
    for source in [
        "pub fn run() -> i64 { native::make() }",
        "pub fn run() -> i64 { native::increment(native::make()) }",
        "use native::{increment, make}; increment(make())",
    ] {
        let ordinary = Compiler::new(&engine).compile_executable(source).unwrap();
        let (executable, collected) = parity(&engine, source);
        assert_eq!(
            used(&collected.uses, "native::make").types.as_ref(),
            [convert::Type::Builtin(convert::Builtin::I64)]
        );
        assert_eq!(
            executable.runtime_requirements(),
            ordinary.runtime_requirements()
        );
    }
}

#[test]
fn executable_use_collection_rejects_imported_entry_errors_before_legacy_fallback() {
    let mut engine = Engine::new();
    engine.register_host_facade(call_facade()).unwrap();
    for (source, expected) in [
        (
            "use native::increment; increment(true)",
            resolve::Category::TypeMismatch,
        ),
        ("native::increment(true)", resolve::Category::TypeMismatch),
        (
            "use native::make; make()",
            resolve::Category::InvalidHostOperation,
        ),
    ] {
        let resolved = program(&engine, source);
        let original_source = resolved.source().entry();
        let failure = match lower(
            &engine,
            resolved,
            &mut host::TestImportAllocation::default(),
        ) {
            Err(resolve::ImportedFailure::Lowering(failure)) => failure,
            _ => {
                panic!("an invalid imported entry cannot become unchecked legacy output: {source}")
            }
        };
        let (evidence, error) = failure.into_parts();
        assert!(
            matches!(evidence, resolve::LoweringEvidence::Original(source) if source == original_source)
        );
        let crate::resolve::compile::Kind::Resolution(resolution) = error.kind() else {
            panic!("expected a typed imported diagnostic for {source}: {error:?}");
        };
        assert_eq!(resolution.category(), expected, "{source}: {error:?}");
        assert!(
            !error.position().is_none(),
            "imported diagnostic needs its source position: {source}: {error:?}"
        );
    }
}

#[test]
fn collector_capacity_failures_remain_surface_allocation_errors() {
    let engine = Engine::new();
    let program = program(&engine, "");
    for kind in 0..3 {
        let runtime =
            crate::resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
        let models = super::Models::new(&program, runtime, engine.host_registry().share(), &engine);
        let mut allocation = host::TestImportAllocation::default();
        let mut failure = None;
        let mut uses = Vec::new();
        let mut dependencies = std::collections::BTreeSet::new();
        let mut reads = Vec::new();
        let mut parser = super::Parser::new_with_offset(
            &engine,
            "",
            models,
            0,
            0,
            Some(super::ImportedContext {
                native: None,
                allocation: &mut allocation,
                failure: &mut failure,
                source: program.source().entry(),
                uses: &mut uses,
                dependencies: &mut dependencies,
                reads: &mut reads,
            }),
        );
        let result = match kind {
            0 => parser
                .imported_entries::<super::ImportedMapperUse>(usize::MAX)
                .map(|_| ()),
            1 => parser
                .imported_entries::<super::ImportedFunctionUse>(usize::MAX)
                .map(|_| ()),
            _ => parser
                .imported_entries::<convert::Type>(usize::MAX)
                .map(|_| ()),
        };
        drop(parser);
        assert!(matches!(
            super::imported_result(result, &mut failure, program.source().entry()),
            Err(resolve::ImportedFailure::Surface(
                rawr_import::surface::Error::Allocation
            ))
        ));
    }
}

fn with_import_context<T>(
    allocation: &mut impl host::ImportAllocation,
    action: impl FnOnce(&mut super::ImportedContext<'_>) -> T,
) -> (T, Option<rawr_import::surface::Error>) {
    let mut failure = None;
    let mut uses = Vec::new();
    let mut dependencies = std::collections::BTreeSet::new();
    let mut reads = Vec::new();
    let output = action(&mut super::ImportedContext {
        native: None,
        allocation,
        failure: &mut failure,
        source: rawr_runtime::program::source::Id::from_index(0),
        uses: &mut uses,
        dependencies: &mut dependencies,
        reads: &mut reads,
    });
    (output, failure)
}

#[test]
fn native_evidence_buffers_require_budget_before_reserving_selected_entries() {
    fn check<T>() {
        let bytes = std::mem::size_of::<T>();
        let mut empty = host::TestImportAllocation::new(0, 0);
        let (entries, failure) = with_import_context(&mut empty, |context| context.entries::<T>(0));
        assert_eq!(entries.unwrap().capacity(), 0);
        assert!(failure.is_none());
        assert_eq!(empty.usage(), (0, 0));

        for mut short in [
            host::TestImportAllocation::new(0, bytes),
            host::TestImportAllocation::new(1, bytes - 1),
        ] {
            let (entries, failure) =
                with_import_context(&mut short, |context| context.entries::<T>(1));
            assert!(
                entries.is_err(),
                "unaccepted evidence must not reserve a buffer"
            );
            assert!(matches!(
                failure,
                Some(rawr_import::surface::Error::Allocation)
            ));
            assert_eq!(short.usage(), (0, 0));
        }
        let mut exact = host::TestImportAllocation::new(1, bytes);
        let (entries, failure) = with_import_context(&mut exact, |context| context.entries::<T>(1));
        assert!(entries.is_ok());
        assert!(failure.is_none());
        assert_eq!(exact.usage(), (1, bytes));
    }
    check::<super::ImportedMapperUse>();
    check::<super::ImportedFunctionUse>();
    check::<convert::Type>();
}

/// The models of an empty program, which no script type of these tests
/// names.
fn empty_models() -> super::Models {
    let engine = Engine::new();
    let program = program(&engine, "");
    let runtime =
        crate::resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
    super::Models::new(&program, runtime, engine.host_registry().share(), &engine)
}

#[test]
fn profile_message_evidence_charges_its_box_before_payload_conversion() {
    let mut inference = super::Inference::default();
    let payload = inference.fresh();
    let super::Ty::Infer(id) = payload else {
        unreachable!()
    };
    inference.bind(id, super::Ty::Int(super::Int::I64));
    let message = super::Ty::ProfileMessage {
        payload: Box::new(payload),
        script: Box::new(super::Ty::Unknown),
        seal: [41; 16],
    };
    let bytes = std::mem::size_of::<convert::Type>();
    let mut exact = host::TestImportAllocation::new(2, 2 * bytes);
    let (converted, failure) = with_import_context(&mut exact, |context| {
        let mut types = context.entries(1)?;
        types.push(super::imported_surface_type(
            &inference,
            &empty_models(),
            &message,
            rawr_runtime::Span::NONE,
            context,
        )?);
        Ok::<_, super::Error>(types.into_boxed_slice())
    });
    assert!(failure.is_none());
    assert!(
        matches!(converted.unwrap().as_ref(), [convert::Type::ProfileMessage { mapper, payload }]
        if *mapper == [41; 16] && **payload == convert::Type::Builtin(convert::Builtin::I64))
    );
    assert_eq!(exact.usage(), (2, 2 * bytes));

    let mut short = host::TestImportAllocation::new(2, 2 * bytes - 1);
    let (converted, failure) = with_import_context(&mut short, |context| {
        let mut types = context.entries(1)?;
        types.push(super::imported_surface_type(
            &inference,
            &empty_models(),
            &message,
            rawr_runtime::Span::NONE,
            context,
        )?);
        Ok::<_, super::Error>(types)
    });
    assert!(converted.is_err());
    assert!(matches!(
        failure,
        Some(rawr_import::surface::Error::Allocation)
    ));
    assert_eq!(short.usage(), (1, bytes));

    // A deliberately invalid nested type reveals evaluation order: no budget
    // for its enclosing box must refuse before conversion even inspects it.
    let invalid = super::Ty::ProfileMessage {
        payload: Box::new(super::Ty::Unknown),
        script: Box::new(super::Ty::Unknown),
        seal: [41; 16],
    };
    let mut refused = host::TestImportAllocation::new(0, 0);
    let (converted, failure) = with_import_context(&mut refused, |context| {
        super::imported_surface_type(
            &inference,
            &empty_models(),
            &invalid,
            rawr_runtime::Span::NONE,
            context,
        )
    });
    assert!(matches!(
        converted,
        Err(super::Error::LoweringUnavailable { .. })
    ));
    assert!(matches!(
        failure,
        Some(rawr_import::surface::Error::Allocation)
    ));
    assert_eq!(refused.usage(), (0, 0));
    let mut allowed = host::TestImportAllocation::new(1, bytes);
    let (converted, failure) = with_import_context(&mut allowed, |context| {
        super::imported_surface_type(
            &inference,
            &empty_models(),
            &invalid,
            rawr_runtime::Span::NONE,
            context,
        )
    });
    assert!(matches!(
        converted,
        Err(super::Error::InvalidHostOperation { .. })
    ));
    assert!(failure.is_none());
}

/// A type a crate's generic item can't take yet is named as the program
/// wrote it, and an unknown one is rustc's E0282, never a placeholder for
/// rawr's own data (#523, D664).
#[test]
fn unsupported_type_arguments_name_the_program_type() {
    let inference = super::Inference::default();
    let cases = [
        (
            super::Ty::Int(super::Int::I128),
            "i128",
            "`i128` is not supported in Rawr yet as a crate's type argument",
        ),
        (
            super::Ty::Unknown,
            "_",
            "type annotations needed: a crate's type argument is unknown (E0282)",
        ),
    ];
    for (ty, item, reason) in cases {
        let mut allocation = host::TestImportAllocation::new(4, 4096);
        let (converted, failure) = with_import_context(&mut allocation, |context| {
            super::imported_surface_type(
                &inference,
                &empty_models(),
                &ty,
                rawr_runtime::Span::NONE,
                context,
            )
        });
        assert!(failure.is_none());
        match converted {
            Err(super::Error::InvalidHostOperation {
                item: actual_item,
                reason: actual_reason,
                ..
            }) => {
                assert_eq!(actual_item, item);
                assert_eq!(actual_reason, reason);
                assert!(!actual_reason.contains('<'), "{actual_reason}");
            }
            other => panic!("{ty:?} converted as {other:?}"),
        }
    }
}

/// A script future a crate's `T` holds, as iced's `window::run(id, f)` gives
/// back what a script `f` returns, crosses as rawr's holder for it, which a
/// later `Future` bound polls as the script future (#551).
#[test]
fn a_script_future_crosses_as_a_crate_type_argument_as_its_holder() {
    let engine = rawr_runtime::future::facade::engine();
    let definition = engine
        .host_registry()
        .type_(rawr_runtime::future::facade::FUTURE)
        .expect("the core future facade declares its future")
        .clone();
    let ty = super::Ty::Host {
        proof: super::HostTyProof::new(definition, None, None),
        arguments: Box::new([super::Ty::Unit]),
    };
    let holder = convert::Type::Nominal {
        definition: identity::value(),
        arguments: Box::default(),
    };
    let inference = super::Inference::default();
    let models = empty_models();
    let mut allocation = host::TestImportAllocation::new(4, 4096);
    let (converted, failure) = with_import_context(&mut allocation, |context| {
        super::imported_surface_type(&inference, &models, &ty, rawr_runtime::Span::NONE, context)
    });
    assert!(failure.is_none());
    assert_eq!(converted.ok(), Some(holder.clone()));
    assert_eq!(
        super::instance_surface_type(&inference, &models, &ty),
        Some(holder)
    );
}

#[test]
fn executable_use_collection_retains_elided_imported_selections() {
    let mut engine = Engine::new();
    engine.register_host_facade(call_facade()).unwrap();
    let (executable, collected) = parity(&engine, "use native::idle; pub fn run() { idle(); }");
    assert_eq!(collected.uses.len(), 1);
    assert_eq!(collected.uses[0].selector, selector(5));
    assert!(executable.runtime_requirements().is_empty());
}

#[test]
fn cloning_an_imported_value_leaves_it_available() {
    let identity = host::type_def::import::Identity::new([0x51; 32]);
    let mut builder = facade::Builder::new("native", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .imported_type(
            "Connection",
            identity,
            &[rawr_runtime::capability::Kind::Clone],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Opaque),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    let mut connect = signature::Builder::new();
    connect.output(type_ref::Type::imported(identity, []));
    builder
        .item(
            item::Definition::function("connect", connect.finish())
                .unwrap()
                .imported(selector(1)),
        )
        .unwrap();
    let mut engine = Engine::new();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    Compiler::new(&engine)
        .compile_executable(
            "use native::{connect, Connection};
             pub fn run() -> Connection { let c = connect(); let probe = c.clone(); let kept = probe; c }",
        )
        .unwrap();
    let error = Compiler::new(&engine)
        .compile_executable(
            "use native::{connect, Connection};
             pub fn run() -> Connection { let c = connect(); let moved = c; c }",
        )
        .unwrap_err();
    assert!(error.to_string().contains("moved value"), "{error}");
}

/// palette's `Hsl<S = Srgb, T = f32>`, which `make` returns as
/// `Hsl<Srgb, f32>`, and `Pair<A, B>` with no defaults.
fn defaulted_facade() -> facade::Definition {
    let srgb = host::type_def::import::Identity::new([0x61; 32]);
    let hsl = host::type_def::import::Identity::new([0x62; 32]);
    let pair = host::type_def::import::Identity::new([0x63; 32]);
    let mut builder = facade::Builder::new("palette", facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = host::TestImportAllocation::default();
    for (path, identity, parameters, defaults) in [
        ("Srgb", srgb, Box::default(), Box::default()),
        (
            "Hsl",
            hsl,
            Box::from(["S".into(), "T".into()]),
            Box::from([
                Some(type_ref::Type::imported(srgb, [])),
                Some(type_ref::Type::builtin(type_ref::Builtin::F32)),
            ]),
        ),
        (
            "Pair",
            pair,
            Box::from(["A".into(), "B".into()]),
            Box::default(),
        ),
    ] {
        builder
            .imported_type(
                path,
                identity,
                &[
                    rawr_runtime::capability::Kind::Copy,
                    rawr_runtime::capability::Kind::Clone,
                ],
                parameters,
                defaults,
                Shared::new(host::type_def::Shape::Opaque),
                &mut allocation,
            )
            .unwrap();
    }
    let mut make = signature::Builder::new();
    make.output(type_ref::Type::imported(
        hsl,
        [
            type_ref::Type::imported(srgb, []),
            type_ref::Type::builtin(type_ref::Builtin::F32),
        ],
    ));
    builder
        .item(
            item::Definition::function("make", make.finish())
                .unwrap()
                .imported(selector(2)),
        )
        .unwrap();
    builder.finish().unwrap()
}

#[test]
fn an_imported_type_written_without_its_defaulted_arguments_takes_them() {
    let mut engine = Engine::new();
    engine.register_host_facade(defaulted_facade()).unwrap();
    Compiler::new(&engine)
        .compile_executable(
            "use palette::{make, Hsl, Srgb};
             struct Picker { color: Hsl }
             struct Partial { color: Hsl<Srgb> }
             pub fn run() -> Hsl {
                 let color: Hsl = make();
                 let partial = Partial { color };
                 let picker = Picker { color: partial.color };
                 picker.color
             }",
        )
        .unwrap();
    let error = Compiler::new(&engine)
        .compile_executable(
            "use palette::{make, Hsl};
             pub fn run() -> Hsl<i64> { make() }",
        )
        .unwrap_err();
    assert!(error.to_string().contains("mismatch"), "{error}");
    let error = Compiler::new(&engine)
        .compile_executable("use palette::Pair; struct Holder { pair: Pair }")
        .unwrap_err();
    assert!(error.to_string().contains("expected 2, found 0"), "{error}");
}

#[test]
fn an_imported_type_compares_and_keys_a_map_by_the_traits_its_crate_implements() {
    use rawr_runtime::capability::Kind;
    let finger = host::type_def::import::Identity::new([0x71; 32]);
    let instant = host::type_def::import::Identity::new([0x72; 32]);
    let mut builder = facade::Builder::new("touch", facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = host::TestImportAllocation::default();
    for (path, identity, implemented) in [
        (
            "Finger",
            finger,
            &[Kind::Copy, Kind::PartialEq, Kind::Eq, Kind::Hash][..],
        ),
        ("Instant", instant, &[Kind::Clone][..]),
    ] {
        builder
            .imported_type(
                path,
                identity,
                implemented,
                Box::default(),
                Box::default(),
                Shared::new(host::type_def::Shape::Opaque),
                &mut allocation,
            )
            .unwrap();
    }
    for (name, identity, id) in [("finger", finger, 3), ("instant", instant, 4)] {
        let mut make = signature::Builder::new();
        make.output(type_ref::Type::imported(identity, []));
        builder
            .item(
                item::Definition::function(name, make.finish())
                    .unwrap()
                    .imported(selector(id)),
            )
            .unwrap();
    }
    let mut engine = Engine::new();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    Compiler::new(&engine)
        .compile_executable(
            "use std::collections::HashMap;
             use touch::{finger, Finger};
             pub fn run() -> bool {
                 let mut fingers: HashMap<Finger, i64> = HashMap::new();
                 fingers.insert(finger(), 1);
                 finger() != finger()
             }",
        )
        .unwrap();
    let error = Compiler::new(&engine)
        .compile_executable(
            "use touch::instant;
             pub fn run() -> bool { instant() == instant() }",
        )
        .unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("binary operation `==` cannot be applied to type `touch::Instant`"),
        "{error}"
    );
    let error = Compiler::new(&engine)
        .compile_executable(
            "use std::collections::HashMap;
             use touch::{instant, Instant};
             pub fn run() { let mut times: HashMap<Instant, i64> = HashMap::new(); times.insert(instant(), 1); }",
        )
        .unwrap_err();
    assert!(error.to_string().contains("Hash + Eq"), "{error}");
}

#[test]
fn an_imported_type_s_to_string_is_a_function_value_through_its_display() {
    let preset = host::type_def::import::Identity::new([0x73; 32]);
    let mut builder = facade::Builder::new("life", facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = host::TestImportAllocation::default();
    builder
        .imported_type(
            "Preset",
            preset,
            &[rawr_runtime::capability::Kind::Copy],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Opaque),
            &mut allocation,
        )
        .unwrap();
    let mut make = signature::Builder::new();
    make.output(type_ref::Type::imported(preset, []));
    builder
        .item(
            item::Definition::function("preset", make.finish())
                .unwrap()
                .imported(selector(5)),
        )
        .unwrap();
    let mut engine = Engine::new();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    // As game_of_life hands it to `pick_list`, and by its full path.
    Compiler::new(&engine)
        .compile_executable(
            "use life::{preset, Preset};
             fn names(f: impl Fn(&Preset) -> String) -> String { f(&preset()) }
             pub fn run() -> Vec<String> {
                 vec![names(Preset::to_string), names(life::Preset::to_string)]
             }",
        )
        .unwrap();
    // Any other member is still the type's own, which it lacks.
    let error = Compiler::new(&engine)
        .compile_executable(
            "use life::Preset;
             pub fn run() { let f = Preset::to_strin; }",
        )
        .unwrap_err();
    assert!(error.to_string().contains("to_strin"), "{error}");
}

/// A trait the program names becomes a module of the imported crate's
/// facade, unless a re-export already names that path: iced's
/// `widget::Component` stays the facade trait it re-exports.
#[test]
fn an_imported_trait_module_leaves_a_re_export_its_path() {
    let mut allocation = host::TestImportAllocation::default();
    let mut builder =
        facade::Builder::new_imported("ui", facade::Abi::new(1).unwrap(), &mut allocation).unwrap();
    builder
        .alias("widget::Component", "widget::component::Component")
        .unwrap();
    let Err(error) = builder.imported_module("widget::Component", &mut allocation) else {
        panic!("a re-export's path is taken");
    };
    assert!(error.to_string().contains("re-export"), "{error}");
    builder
        .imported_module("widget::Other", &mut allocation)
        .unwrap();
}

/// `native::identity<T>(T) -> T` and `native::measure<T>(&T) -> i64`, as
/// jiff's `strftime` takes `&'f F` of an unsized `F`.
fn instance_facade() -> facade::Definition {
    let mut builder = facade::Builder::new("native", facade::Abi::new(1).unwrap()).unwrap();
    let mut identity = signature::Builder::new();
    identity.type_parameter("T", &[]).unwrap();
    identity
        .parameter(type_ref::Type::parameter("T").unwrap())
        .output(type_ref::Type::parameter("T").unwrap());
    builder
        .item(
            item::Definition::function("identity", identity.finish())
                .unwrap()
                .imported(selector(2)),
        )
        .unwrap();
    let mut measure = signature::Builder::new();
    measure.type_parameter("T", &[]).unwrap();
    measure
        .parameter(type_ref::Type::reference(
            false,
            type_ref::Type::parameter("T").unwrap(),
        ))
        .output(type_ref::Type::builtin(type_ref::Builtin::I64));
    builder
        .item(
            item::Definition::function("measure", measure.finish())
                .unwrap()
                .imported(selector(6)),
        )
        .unwrap();
    // `total<I: IntoIterator<Item = T>, T>(items: I)`, as rand's
    // `WeightedIndex::new` reads `I::Item`: `T` is Rust's own type.
    let mut total = signature::Builder::new();
    total.type_parameter("I", &[]).unwrap();
    total.type_parameter("T", &[]).unwrap();
    total
        .parameter(type_ref::Type::parameter("I").unwrap())
        .output(type_ref::Type::builtin(type_ref::Builtin::I64))
        .relation(
            signature::Relation::new(
                "I",
                Box::new([signature::Pattern::Parameter("T".into())]),
                Box::default(),
            )
            .of_associated(Some(([12; 32], "Item".into()))),
        )
        .unwrap();
    builder
        .item(
            item::Definition::function("total", total.finish())
                .unwrap()
                .imported(selector(7)),
        )
        .unwrap();
    builder.finish().unwrap()
}

#[test]
fn every_instance_of_a_generic_crate_item_reaches_its_own_adapter() {
    const SOURCE: &str = r#"
use native::{identity, measure, total};
#[derive(Clone)]
struct Point { x: i64 }
fn double(value: i64) -> i64 { value * 2 }
pub fn run() -> i64 {
    let mut sum = identity(1);
    if identity(true) { sum += 1; }
    sum += identity("text").len() as i64;
    sum += identity(String::from("owned")).len() as i64;
    sum += identity((1, false)).0;
    sum += identity([1, 2, 3])[2];
    sum += identity(vec![4, 5]).len() as i64;
    sum += identity(Point { x: 6 }).x;
    sum += identity(Some(7)).unwrap();
    let _add = identity(|value: i64| value + 1);
    let _twice = identity(double);
    sum += measure("unsized");
    sum += measure(&[1u8, 2][..]);
    sum += measure(&Point { x: 0 });
    sum += total([Some(1), None]);
    sum += total(vec![(1, false)]);
    sum
}
"#;
    let mut engine = Engine::new();
    engine.register_host_facade(instance_facade()).unwrap();
    let engine = Shared::new(engine);
    let (executable, collected) = parity(&engine, SOURCE);
    let authority = crate::program::Authority::new(&engine, executable).unwrap();
    let run = authority
        .items()
        .find(|item| item.key().name() == "run")
        .unwrap()
        .clone();
    // Every instance has its own adapter and the items no shared binding,
    // so a call without its instance's key has nothing to reach.
    let reached = Shared::new(std::sync::Mutex::new(Vec::new()));
    let mut runtime = host::runtime::Builder::new(instance_facade());
    let mut keys = std::collections::BTreeSet::new();
    for used in &collected.uses {
        let key = rawr_import::surface::instance::key_with_constants(
            &used.types,
            &used.constants,
            &used.slots,
        );
        if !keys.insert((used.path.clone(), key)) {
            continue;
        }
        let reached = reached.clone();
        let measured = used.path != "native::identity";
        runtime
            .bind_imported_instance(
                used.selector.fingerprint(),
                key,
                &used.path,
                move |_, args| {
                    reached.lock().unwrap().push(key);
                    Ok(if measured {
                        Dynamic::from(0_i64)
                    } else {
                        args[0].take()
                    })
                },
            )
            .unwrap();
    }
    let mut registry = host::runtime::Registry::new();
    registry.install(runtime.finish()).unwrap();
    let result = authority
        .invoke_bound(&run, &mut [], Shared::new(registry))
        .unwrap();
    assert_eq!(result.as_int().unwrap(), 1 + 1 + 4 + 5 + 1 + 3 + 2 + 6 + 7);
    let reached = reached.lock().unwrap();
    assert_eq!(reached.len(), collected.uses.len());
    assert!(keys.iter().all(|(_, key)| reached.contains(key)));
}

/// A crate call's type argument nothing fixes is rustc's E0283 where the
/// item bounds it, as `made<T: Default>() -> T` does and a derived
/// `Default` impl bounds `Rgb<S, T>`'s `S` (#611): the bound's obligation
/// stays ambiguous, and rustc notes the bound. With no bound, as
/// `make<T>() -> T`, it is E0282.
#[test]
fn an_unfixed_crate_type_argument_is_ambiguous_by_its_bound() {
    let mut engine = Engine::new();
    engine.register_host_facade(call_facade()).unwrap();
    for (source, code, notes) in [
        (
            "pub fn run() { let made = native::made(); }",
            "E0283",
            &["the type must implement `Default`"][..],
        ),
        ("pub fn run() { let made = native::make(); }", "E0282", &[]),
    ] {
        let error = Compiler::new(&engine)
            .compile_executable(source)
            .map(|_| ())
            .expect_err(source);
        let file = rawr_runtime::diagnostic::Source::new("main.rs", source).unwrap();
        let report = error.report(file).unwrap();
        assert_eq!(report.code().as_str(), code, "{source}");
        assert_eq!(report.message(), "type annotations needed", "{source}");
        assert_eq!(report.notes().collect::<Vec<_>>(), notes, "{source}");
    }
}

/// An associated const a body names through its crate root's re-export
/// of the type and one named through the type's defining module are one
/// use at one path, the type's, which the floor's binding in the defining
/// module names too, so the runner's coverage holds both (#2698).
#[test]
fn an_associated_const_is_used_at_its_types_one_path() {
    let identity = host::type_def::import::Identity::new([0x61; 32]);
    let mut builder = facade::Builder::new("native", facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = host::TestImportAllocation::default();
    builder.module("size").unwrap();
    for path in ["size::Size", "Size"] {
        builder
            .imported_type(
                path,
                identity,
                &[],
                Box::default(),
                Box::default(),
                host::type_def::Shape::Opaque.into(),
                &mut allocation,
            )
            .unwrap();
    }
    let zero = rawr_identity::Selector::AssociatedConstant {
        item: rawr_identity::Definition::authenticated([0x62; 32]),
    };
    for path in ["size::Size::ZERO", "Size::ZERO"] {
        builder
            .item(
                item::Definition::associated_value(
                    path,
                    type_ref::Type::builtin(type_ref::Builtin::I64),
                )
                .unwrap()
                .imported(zero.clone()),
            )
            .unwrap();
    }
    let mut engine = Engine::new();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    let engine = Shared::new(engine);
    let (_, collected) = parity(
        &engine,
        "pub fn run() -> i64 { native::Size::ZERO + native::size::Size::ZERO }",
    );
    let paths = collected
        .uses
        .iter()
        .filter(|used| used.selector == zero)
        .map(|used| used.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(paths, ["native::Size::ZERO", "native::Size::ZERO"]);
}

/// The floor's consumer bindings of iced's `Layout::iter(self, &[Tree])`
/// and `Layout::iter_mut(self, &mut [Tree])`, whose opaque iterators keep
/// the slice they take lent (D558 tier 1), each call a statement of its
/// own as the binding writes it: each call and each `next` is a native
/// use, so the floor holds `iter_mut` for a from-source container's
/// `operate` (#2698).
#[test]
fn a_consumer_binding_of_a_lending_iterator_over_a_mut_slice_uses_it() {
    use rawr_identity::ownership::Receiver;
    use rawr_identity::signature::Scope;
    let layout = host::type_def::import::Identity::new([0x71; 32]);
    let tree = host::type_def::import::Identity::new([0x72; 32]);
    let mut builder = facade::Builder::new("shapes", facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = host::TestImportAllocation::default();
    let types = [
        ("Layout", layout),
        ("Tree", tree),
        (
            "__rawr_opaque_Layout__iter",
            host::type_def::import::Identity::new([0x73; 32]),
        ),
        (
            "__rawr_opaque_Layout__iter_mut",
            host::type_def::import::Identity::new([0x74; 32]),
        ),
    ];
    for (index, (path, identity)) in types.iter().enumerate() {
        let copied: &[rawr_runtime::capability::Kind] = if index == 0 {
            &[
                rawr_runtime::capability::Kind::Copy,
                rawr_runtime::capability::Kind::Clone,
            ]
        } else {
            &[]
        };
        builder
            .imported_type(
                path,
                *identity,
                copied,
                Box::default(),
                Box::default(),
                Shared::new(host::type_def::Shape::Opaque),
                &mut allocation,
            )
            .unwrap();
    }
    for (name, mutable, (opaque, identity), id) in [
        ("iter", false, types[2], 1),
        ("iter_mut", true, types[3], 3),
    ] {
        let mut call = signature::Builder::new();
        call.parameter(type_ref::Type::reference(
            mutable,
            type_ref::Type::slice(type_ref::Type::imported(tree, [])),
        ))
        .output(type_ref::Type::imported(identity, []));
        builder
            .item(
                item::Definition::method(
                    format!("Layout::{name}"),
                    rawr_runtime::receiver::Mode::Owned,
                    call.finish(),
                )
                .unwrap()
                .imported(rawr_identity::Selector::Method {
                    item: rawr_identity::Definition::authenticated([id; 32]),
                    receiver: Receiver::Owned,
                })
                .opening(Some(Scope::Lends))
                .lending(0b1),
            )
            .unwrap();
        let mut next = signature::Builder::new();
        next.output(type_ref::Type::option(
            type_ref::Type::tuple([
                type_ref::Type::imported(layout, []),
                type_ref::Type::reference(mutable, type_ref::Type::imported(tree, [])),
            ])
            .unwrap(),
        ));
        builder
            .item(
                item::Definition::method(
                    format!("{opaque}::next"),
                    rawr_runtime::receiver::Mode::Mutable,
                    next.finish(),
                )
                .unwrap()
                .imported(rawr_identity::Selector::Method {
                    item: rawr_identity::Definition::authenticated([id + 1; 32]),
                    receiver: Receiver::Mutable,
                }),
            )
            .unwrap();
    }
    let mut engine = Engine::new();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    let (_, collected) = parity(
        &engine,
        "use shapes::{Layout, Tree};
         pub fn walked(l: Layout, c: &[Tree]) { Layout::iter(l, c).next(); }
         pub fn lent(l: Layout, c: &mut [Tree]) { Layout::iter_mut(l, c).next(); }",
    );
    let paths = collected
        .uses
        .iter()
        .map(|used| used.path.as_str())
        .collect::<Vec<_>>();
    for path in [
        "shapes::Layout::iter",
        "shapes::Layout::iter_mut",
        "shapes::__rawr_opaque_Layout__iter::next",
        "shapes::__rawr_opaque_Layout__iter_mut::next",
    ] {
        assert!(paths.contains(&path), "{paths:?}");
    }
}
