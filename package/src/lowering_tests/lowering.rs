//! Tests of the lowering's parent that compile their programs.

use crate::Compiler;
use rawr_lower::fixtures::RequiredValue;
#[cfg(feature = "rust-import")]
use rawr_lower::fixtures::{imported_facade, imported_program, symbolic_imported};
use rawr_lower::{inference_metrics, model_clones, reset_inference_metrics, reset_model_clones};
use rawr_runtime::host::{facade, item, signature, type_ref};
use rawr_runtime::{host, receiver, Dynamic, Engine, OptimizationLevel, Shared};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[cfg(feature = "rust-import")]
#[test]
fn imported_structure_stays_non_executable_before_generated_adapter_admission() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(imported_facade())
        .expect("symbolic imported facade installs");
    let error = Compiler::new(&engine)
        .compile(
            r#"
use imported::Pair;
pub fn run() {
    let pair = Pair { left: 1, flag: true };
    pair.left;
}
"#,
        )
        .expect_err("structure is rejected before generated artifact admission");
    assert!(
        matches!(
            error.kind(),
            rawr_resolve::compile::Kind::Resolution(rawr_resolve::Error::InvalidHostOperation {
                reason,
                ..
            }) if reason.contains("constructing it is not supported in Rawr yet")
        ),
        "unexpected pre-admission rejection: {error:?}"
    );
}

#[cfg(feature = "rust-import")]
#[test]
fn fully_qualified_nested_imported_type_owner_remains_symbolic() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(imported_facade())
        .expect("symbolic imported facade installs");
    let source = "imported::domain::State::new(20, true)";
    let uses =
        symbolic_imported(&engine, imported_program(&engine, source)).unwrap_or_else(|failure| {
            panic!(
                "fully qualified nested imported type stays exact: {}",
                failure.into_error()
            )
        });
    assert_eq!(
        uses.iter()
            .map(|used| used.path.as_str())
            .collect::<Vec<_>>(),
        ["imported::domain::State", "imported::domain::State::new"]
    );
    let (executable, collected) = crate::program::Executable::from_package_with_uses(
        &engine,
        (None, None, None),
        imported_program(&engine, source),
        &mut host::TestImportAllocation::default(),
        None,
        OptimizationLevel::None,
    )
    .unwrap_or_else(|failure| panic!("qualified owner executable: {}", failure.into_error()));
    assert_eq!(collected.uses, uses);
    assert!(collected.uses.iter().any(|used| {
        used.path == "imported::domain::State"
            && used.selector == rawr_identity::Selector::Declaration
    }));
    assert_eq!(executable.runtime_requirements().len(), 1);
}

/// A module re-exports a crate enum's variant by `pub use`, by name and
/// by a glob, and the root names it through the module (#1345).
#[cfg(feature = "rust-import")]
#[test]
fn a_module_re_exports_an_imported_enum_variant() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(imported_facade())
        .expect("symbolic imported facade installs");
    let text = r#"mod picks {
    pub use imported::Choice::Count;
    pub mod all {
        pub use imported::Choice::*;
    }
}
use picks::all::Empty;
fn picked(empty: bool) -> imported::Choice {
    if empty { Empty } else { picks::Count(2) }
}
fn counted() -> imported::Choice {
    picks::all::Count(3)
}
"#;
    let path = std::path::PathBuf::from("/main.rs");
    let snapshot = crate::snapshot::Snapshot::new(path.clone(), vec![(path, text.into())]).unwrap();
    let graph = crate::Graph::load_snapshot(
        &engine,
        &snapshot,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    let program = crate::resolution::resolve(graph, engine.host_registry())
        .unwrap_or_else(|failure| panic!("re-exported variants: {:?}", failure.error));
    let uses = symbolic_imported(&engine, program)
        .unwrap_or_else(|failure| panic!("symbolic imported source: {}", failure.into_error()));
    assert!(
        uses.iter()
            .all(|used| used.path.as_str() == "imported::Choice"),
        "{:?}",
        uses.iter()
            .map(|used| used.path.as_str())
            .collect::<Vec<_>>()
    );
    // Two outputs and three variants.
    assert_eq!(uses.len(), 5);
}

#[test]
fn gallery_shaped_compiler_work_scales_linearly() {
    let mut builder = facade::Builder::new("stress", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .type_::<stress::Element>("Element", &["Message"], &[])
        .unwrap();
    builder
        .type_::<stress::Container>("Container", &["Message"], &[])
        .unwrap();
    builder.type_::<stress::Text>("Text", &[], &[]).unwrap();
    builder.type_::<stress::Style>("Style", &[], &[]).unwrap();
    builder
        .project_with("Text", "Element", &[host::type_def::Argument::fresh()])
        .unwrap();
    builder
        .project("Container", "Element", &["Message"])
        .unwrap();

    for input in [
        type_ref::Type::reference(false, type_ref::Type::builtin(type_ref::Builtin::String)),
        type_ref::Type::builtin(type_ref::Builtin::I64),
        type_ref::Type::builtin(type_ref::Builtin::Bool),
    ] {
        let mut text = signature::Builder::new();
        text.parameter(input)
            .output(type_ref::Type::registered("Text").unwrap());
        builder
            .item(item::Definition::function("text", text.finish()).unwrap())
            .unwrap();
    }
    for input in [
        type_ref::Type::applied("Element", [type_ref::Type::parameter("Message").unwrap()])
            .unwrap(),
        type_ref::Type::builtin(type_ref::Builtin::I64),
        type_ref::Type::builtin(type_ref::Builtin::Bool),
    ] {
        let mut container = signature::Builder::new();
        container.type_parameter("Message", &[]).unwrap();
        container
            .parameter(input)
            .parameter(type_ref::Type::parameter("Message").unwrap())
            .output(
                type_ref::Type::applied(
                    "Container",
                    [type_ref::Type::parameter("Message").unwrap()],
                )
                .unwrap(),
            );
        builder
            .item(item::Definition::function("container", container.finish()).unwrap())
            .unwrap();
    }
    builder
        .item(
            item::Definition::value("rounded", type_ref::Type::registered("Style").unwrap())
                .unwrap(),
        )
        .unwrap();
    let mut apply_style = signature::Builder::new();
    apply_style.type_parameter("Message", &[]).unwrap();
    apply_style
        .parameter(type_ref::Type::registered("Style").unwrap())
        .output(
            type_ref::Type::applied("Container", [type_ref::Type::parameter("Message").unwrap()])
                .unwrap(),
        );
    builder
        .item(
            item::Definition::method(
                "Container::style",
                receiver::Mode::Owned,
                apply_style.finish(),
            )
            .unwrap(),
        )
        .unwrap();

    let mut engine = Engine::new();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    let mut observed = Vec::new();
    for rows in [64, 128] {
        let mut source = String::from(
                "use stress::{container, rounded, text};\nenum Message { Tick }\npub fn view() -> stress::Element<Message> {\n",
            );
        for index in 0..rows {
            writeln!(
                source,
                "let row_{index} = container(text(\"row {index}\"), Message::Tick).style(rounded);"
            )
            .unwrap();
        }
        writeln!(source, "row_{}\n}}", rows - 1).unwrap();

        reset_inference_metrics();
        reset_model_clones();
        Compiler::new(&engine).compile_executable(&source).unwrap();
        let (writes, peak) = inference_metrics();
        observed.push((writes, peak, model_clones()));
    }
    let [(small_writes, small_peak, small_model_clones), (large_writes, large_peak, large_model_clones)] =
        observed.as_slice()
    else {
        panic!("both structural workload sizes must be measured");
    };
    eprintln!(
            "journal writes/peak/model clones: 64 rows={small_writes}/{small_peak}/{small_model_clones}, 128 rows={large_writes}/{large_peak}/{large_model_clones}"
        );
    assert!(*small_writes > 64);
    assert!(*large_writes <= small_writes * 2 + 32);
    assert!(
        *small_peak <= 16,
        "small workload journal peaked at {small_peak}"
    );
    assert!(
        *large_peak <= 16,
        "large workload journal peaked at {large_peak}"
    );
    assert_eq!(small_model_clones, large_model_clones);
    assert!(
        *large_model_clones <= 2,
        "support closures retained {large_model_clones} owned model clones"
    );
}

#[test]
fn external_signature_outputs_retain_both_exact_facade_dependencies() {
    let mut base = facade::Builder::new("base", facade::Abi::new(1).unwrap()).unwrap();
    base.type_::<ExternalValue>("Value", &["Message"], &[])
        .unwrap();
    let base = base.finish().unwrap();
    let exported = base.export_type("Value").unwrap();

    let mut make = signature::Builder::new();
    make.type_parameter("Message", &[]).unwrap();
    make.output(
        type_ref::Type::external(exported, [type_ref::Type::parameter("Message").unwrap()])
            .unwrap(),
    );
    let mut extension = facade::Builder::new("extension", facade::Abi::new(1).unwrap()).unwrap();
    extension
        .item(item::Definition::function("make", make.finish()).unwrap())
        .unwrap();

    let mut engine = Engine::new();
    engine.register_host_facade(base).unwrap();
    engine
        .register_host_facade(extension.finish().unwrap())
        .unwrap();
    let executable = Compiler::new(&engine)
        .compile_executable(
            r#"
use base::Value;
use extension::make;
enum Message { Tick }
pub fn view() -> Value<Message> { make() }
"#,
        )
        .unwrap();
    let roots = executable
        .host_dependencies()
        .iter()
        .map(host::facade::Dependency::root)
        .collect::<Vec<_>>();

    assert_eq!(roots, ["base", "extension"]);
}

#[test]
fn user_cannot_spell_compiler_private_argument_temporaries() {
    let error = Compiler::new(&Engine::new())
        .compile("pub fn run() { let __rawr_nominal_op_0_arg_0 = 1; }")
        .unwrap_err();

    assert!(matches!(
        error.kind(),
        rawr_resolve::compile::Kind::Resolution(rawr_resolve::Error::UnsupportedNominalSyntax {
            construct,
            ..
        }) if construct.message() == "compiler-private nominal intrinsic is not supported"
    ));
}

#[test]
fn private_call_temporaries_and_inclusive_ranges_preserve_operand_order_once() {
    for level in [
        OptimizationLevel::None,
        OptimizationLevel::Simple,
        OptimizationLevel::Full,
    ] {
        let mut engine = Engine::new();
        engine.set_optimization_level(level);
        engine.register_host_facade(ordering_facade()).unwrap();
        let engine = Shared::new(engine);
        let authority = crate::program::compile::authority(
            &engine,
            r#"
use order::{make_receiver, mark, range_width};
enum Gate { Closed, Open }
pub fn skipped() -> i64 {
    match Gate::Closed {
        Gate::Open if mark(9) == 9 => 1,
        _ => 0,
    }
}
pub fn run() -> i64 {
    make_receiver().combine(mark(1), mark(2))
}
pub fn inclusive() -> i64 {
    range_width(mark(1) + mark(10) ..= mark(2) + mark(20))
}
"#,
        )
        .unwrap();

        let events = Arc::new(Mutex::new(Vec::new()));
        let mut runtime = host::runtime::Builder::new(ordering_facade());
        let observed = events.clone();
        runtime
            .bind("order::make_receiver", move |_| {
                observed.lock().unwrap().push(0);
                Ok(Dynamic::from(OrderedValue))
            })
            .unwrap();
        let observed = events.clone();
        runtime
            .bind("order::mark", move |args| {
                observed.lock().unwrap().push(args[0].as_int().unwrap());
                Ok(args[0].take())
            })
            .unwrap();
        let observed = events.clone();
        runtime
            .bind("order::Value::combine", move |_| {
                observed.lock().unwrap().push(3);
                Ok(Dynamic::from(42_i64))
            })
            .unwrap();
        runtime
            .bind("order::range_width", |args| {
                let range = args[0]
                    .read_lock::<std::ops::RangeInclusive<rawr_runtime::INT>>()
                    .unwrap();
                assert_eq!(*range, 11..=22);
                Ok(Dynamic::from(*range.end() - *range.start()))
            })
            .unwrap();
        let mut registry = host::runtime::Registry::new();
        registry.install(runtime.finish()).unwrap();
        let registry = Shared::new(registry);

        let skipped = authority
            .items()
            .find(|item| item.key().name() == "skipped")
            .unwrap()
            .clone();
        let run = authority
            .items()
            .find(|item| item.key().name() == "run")
            .unwrap()
            .clone();
        let inclusive = authority
            .items()
            .find(|item| item.key().name() == "inclusive")
            .unwrap()
            .clone();
        let skipped_output = authority
            .invoke_bound(&skipped, &mut [], registry.clone())
            .unwrap();
        assert_eq!(skipped_output.as_int().unwrap(), 0);
        assert!(events.lock().unwrap().is_empty(), "{level:?}");
        let output = authority
            .invoke_bound(&run, &mut [], registry.clone())
            .unwrap();

        assert_eq!(output.as_int().unwrap(), 42);
        assert_eq!(*events.lock().unwrap(), [0, 1, 2, 3], "{level:?}");

        events.lock().unwrap().clear();
        let output = authority
            .invoke_bound(&inclusive, &mut [], registry.clone())
            .unwrap();
        assert_eq!(output.as_int().unwrap(), 11);
        assert_eq!(*events.lock().unwrap(), [1, 10, 2, 20], "{level:?}");
    }
}

#[test]
fn usage_metadata_retains_required_work_and_erases_exact_inert_work() {
    let mut engine = Engine::new();
    engine.register_host_facade(execution_facade()).unwrap();
    let engine = Shared::new(engine);
    let authority = crate::program::compile::authority(
        &engine,
        r#"
use effect::{idle, identity, required};
pub fn run() -> i64 {
    required();
    idle();
    identity(42)
}
"#,
    )
    .unwrap();

    assert_eq!(authority.runtime_requirements().len(), 2);

    let required_calls = Arc::new(AtomicUsize::new(0));
    let idle_calls = Arc::new(AtomicUsize::new(0));
    let identity_calls = Arc::new(AtomicUsize::new(0));
    let mut runtime = host::runtime::Builder::new(execution_facade());
    let calls = required_calls.clone();
    runtime
        .bind("effect::required", move |_| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(Dynamic::from(RequiredValue))
        })
        .unwrap();
    let calls = idle_calls.clone();
    runtime
        .bind("effect::idle", move |_| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(Dynamic::from(GenericValue))
        })
        .unwrap();
    let calls = identity_calls.clone();
    runtime
        .bind("effect::identity", move |args| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(args[0].take())
        })
        .unwrap();
    let mut registry = host::runtime::Registry::new();
    registry.install(runtime.finish()).unwrap();

    let run = authority
        .items()
        .find(|item| item.key().name() == "run")
        .unwrap()
        .clone();
    let output = authority
        .invoke_bound(&run, &mut [], Shared::new(registry))
        .unwrap();

    assert_eq!(output.as_int().unwrap(), 42);
    assert_eq!(required_calls.load(Ordering::Relaxed), 1);
    assert_eq!(idle_calls.load(Ordering::Relaxed), 0);
    assert_eq!(identity_calls.load(Ordering::Relaxed), 1);
}

/// A function a save leaves as it was keeps its lowering when the save adds
/// a type and a function with a closure before it: its closures are named
/// by what they are, and a type's ops by the support it reaches, never by
/// their place or the program's other types (D1141.5).
#[test]
fn an_unchanged_function_keeps_its_lowering_when_a_save_adds_code_before_it() {
    let kept = r#"
#[derive(Default, Clone)]
struct Pad { size: i64 }
pub fn run() -> i64 {
    let add = |x: i64| x + Pad::default().size;
    let pads = vec![Pad::default()];
    pads.iter().map(|pad| pad.clone().size).sum::<i64>() + add(1)
}
"#;
    let added = r#"
#[derive(Default, Clone)]
struct Frame { width: i64 }
pub fn framed() -> i64 {
    let widen = |x: i64| x + Frame::default().width;
    widen(2)
}
"#;
    let lowered = |text: &str| {
        let ast = Compiler::new(&Engine::new()).compile(text).unwrap();
        let function = ast
            .shared_lib()
            .iter_script_fn()
            .map(|(.., function)| function.clone())
            .find(|function| function.name.ends_with("run"))
            .expect("the program's `run`");
        let closures = ast
            .shared_lib()
            .iter_script_fn()
            .map(|(.., function)| function.name.to_string())
            .filter(|name| rawr_runtime::parser::is_anonymous_fn(name))
            .collect::<std::collections::BTreeSet<_>>();
        (rawr_runtime::eval::machine::body_hash(&function), closures)
    };
    let (before, closures) = lowered(kept);
    let (after, more) = lowered(&format!("{added}{kept}"));
    assert_eq!(before, after);
    assert!(closures.is_subset(&more), "{closures:?} {more:?}");
}

/// A function that only calls a type's impl ops keeps its lowering when a
/// save adds a field to the type: `Default` and `Clone` are named by the
/// type's identity and the operation, never its schema (D1201.1), as a
/// from-source `run` calls `S::default()`.
#[test]
fn a_function_calling_a_types_impl_ops_keeps_its_lowering_as_its_fields_change() {
    let program = |fields: &str| {
        format!(
            "#[derive(Default, Clone, Debug, PartialEq)]\nstruct Pad {{ {fields} }}\n\
             pub fn run() -> bool {{\n    let pad = Pad::default();\n    \
             let copy = pad.clone();\n    format!(\"{{copy:?}}\").is_empty() && copy == pad\n}}\n"
        )
    };
    let lowered = |text: &str| {
        let ast = Compiler::new(&Engine::new()).compile(text).unwrap();
        let function = ast
            .shared_lib()
            .iter_script_fn()
            .map(|(.., function)| function.clone())
            .find(|function| function.name.ends_with("run"))
            .expect("the program's `run`");
        rawr_runtime::eval::machine::body_hash(&function)
    };
    assert_eq!(
        lowered(&program("size: i64")),
        lowered(&program("size: i64, width: i64"))
    );
}

#[derive(Clone)]
struct GenericValue;

#[derive(Clone)]
struct OrderedValue;

struct ExternalValue;

mod stress {
    pub(super) struct Element;
    pub(super) struct Container;
    pub(super) struct Text;
    pub(super) struct Style;
}

fn execution_facade() -> facade::Definition {
    let mut builder = facade::Builder::new("effect", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .required_type::<RequiredValue>("Value", &[], &[])
        .unwrap();
    builder
        .required_type::<GenericValue>("Slot", &["T"], &[])
        .unwrap();

    let mut required = signature::Builder::new();
    required.output(type_ref::Type::registered("Value").unwrap());
    builder
        .item(
            item::Definition::function("required", required.finish())
                .unwrap()
                .discardable(),
        )
        .unwrap();

    let mut idle = signature::Builder::new();
    idle.type_parameter("T", &[]).unwrap();
    idle.output(
        type_ref::Type::applied("Slot", [type_ref::Type::parameter("T").unwrap()]).unwrap(),
    );
    builder
        .item(
            item::Definition::function("idle", idle.finish())
                .unwrap()
                .discardable()
                .elidable(),
        )
        .unwrap();

    let mut identity = signature::Builder::new();
    identity.type_parameter("T", &[]).unwrap();
    identity.parameter(type_ref::Type::parameter("T").unwrap());
    identity.output(type_ref::Type::parameter("T").unwrap());
    builder
        .item(item::Definition::function("identity", identity.finish()).unwrap())
        .unwrap();

    builder.finish().unwrap()
}

fn ordering_facade() -> facade::Definition {
    let mut builder = facade::Builder::new("order", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .required_type::<OrderedValue>("Value", &[], &[])
        .unwrap();

    let mut make_receiver = signature::Builder::new();
    make_receiver.output(type_ref::Type::registered("Value").unwrap());
    builder
        .item(item::Definition::function("make_receiver", make_receiver.finish()).unwrap())
        .unwrap();

    let mut mark = signature::Builder::new();
    mark.parameter(type_ref::Type::builtin(type_ref::Builtin::I64));
    mark.output(type_ref::Type::builtin(type_ref::Builtin::I64));
    builder
        .item(item::Definition::function("mark", mark.finish()).unwrap())
        .unwrap();

    let mut range_width = signature::Builder::new();
    range_width.parameter(type_ref::Type::builtin(type_ref::Builtin::InclusiveRange));
    range_width.output(type_ref::Type::builtin(type_ref::Builtin::I64));
    builder
        .item(item::Definition::function("range_width", range_width.finish()).unwrap())
        .unwrap();

    let mut combine = signature::Builder::new();
    combine.parameter(type_ref::Type::builtin(type_ref::Builtin::I64));
    combine.parameter(type_ref::Type::builtin(type_ref::Builtin::I64));
    combine.output(type_ref::Type::builtin(type_ref::Builtin::I64));
    builder
        .item(
            item::Definition::method("Value::combine", receiver::Mode::Owned, combine.finish())
                .unwrap(),
        )
        .unwrap();

    builder.finish().unwrap()
}
