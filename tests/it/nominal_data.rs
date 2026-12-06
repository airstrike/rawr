use rawr::package::Compiler;
use rawr::resolve::Category;
use rawr::resolve::compile;
use rawr_runtime::OptimizationLevel;
use rawr_runtime::{Dynamic, Engine, Scope};

#[test]
fn nominal_struct_default_fields_and_mutation_execute() {
    let engine = Engine::new();
    let ast = Compiler::new(&engine).compile(include_str!("../../examples/scripts/nominal_counter.rs")).unwrap();

    assert_eq!(engine.eval_ast::<i64>(&ast).unwrap(), 42);
}

#[test]
fn named_struct_construction_orders_fields_by_the_resolved_schema() {
    let engine = Engine::new();
    let ast = Compiler::new(&engine)
        .compile(
            r#"
                struct Pair { left: i64, right: bool }
                let pair = Pair { right: true, left: 7 };
                pair.left
            "#,
        )
        .unwrap();

    assert_eq!(engine.eval_ast::<i64>(&ast).unwrap(), 7);
}

#[test]
fn recursively_proven_default_constructs_nested_nominal_fields() {
    let engine = Engine::new();
    let ast = Compiler::new(&engine)
        .compile(
            r#"
                #[derive(Default)]
                struct Inner { value: i64 }
                #[derive(Default)]
                struct Outer { inner: Inner }

                Outer::default().inner.value
            "#,
        )
        .unwrap();

    assert_eq!(engine.eval_ast::<i64>(&ast).unwrap(), 0);
}

/// A hand-written `impl Default` runs wherever its type's `Default` is
/// asked for: `Default::default()`, a derived `Default`'s field and
/// `Type::default()` of the deriving type, as in Rust.
#[test]
fn a_derived_default_runs_a_field_hand_written_default() {
    let engine = Engine::new();
    let ast = Compiler::new(&engine)
        .compile(
            r#"
                struct Inner { value: i64 }
                impl Default for Inner {
                    fn default() -> Self { Inner { value: 5 } }
                }
                #[derive(Default)]
                struct Outer { inner: Inner, count: i64, pair: (Inner, i64), list: [Inner; 2] }

                let inner: Inner = Default::default();
                let outer = Outer::default();
                let other: Outer = Default::default();
                [inner.value, outer.inner.value, other.inner.value, outer.count,
                 outer.pair.0.value, outer.list[1].value]
            "#,
        )
        .unwrap();

    let values = engine
        .eval_ast::<rawr_runtime::Array>(&ast)
        .unwrap()
        .into_iter()
        .map(|value| value.as_int().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(values, [5, 5, 5, 0, 5, 5]);
}

#[test]
fn stale_nested_values_are_rejected_at_construction_and_field_boundaries() {
    let engine = Engine::new();
    let stale_inner = Compiler::new(&engine).eval::<Dynamic>("struct Inner { value: i64 } Inner { value: 42 }").unwrap();
    let stale_outer = Compiler::new(&engine)
        .eval::<Dynamic>(
            "struct Inner { value: i64 } struct Outer { inner: Inner } \
             Outer { inner: Inner { value: 42 } }",
        )
        .unwrap();
    let ast = Compiler::new(&engine)
        .compile(
            r#"
                struct Inner { value: bool }
                struct Outer { inner: Inner }

                pub fn wrap(inner: Inner) -> Outer { Outer { inner } }
                pub fn read(outer: Outer) -> bool { outer.inner.value }
            "#,
        )
        .unwrap();

    let construction = engine.call_fn::<Dynamic>(&mut Scope::new(), &ast, "wrap", (stale_inner,)).unwrap_err();
    let field = engine.call_fn::<bool>(&mut Scope::new(), &ast, "read", (stale_outer,)).unwrap_err();

    // A script-typed parameter is checked where the call enters, before
    // the value reaches a construction or a field read.
    let construction = construction.to_string();
    assert!(construction.contains("main::Inner has a stale schema"), "{construction}");
    let field = field.to_string();
    assert!(field.contains("main::Inner has a stale schema"), "{field}");
}

#[test]
fn data_limits_scan_nested_nominal_fields_and_payloads() {
    let mut engine = Engine::new();
    let value = Compiler::new(&engine)
        .eval::<Dynamic>(
            r#"
                struct Label { text: String }
                enum Envelope { Value(Label) }
                Envelope::Value(Label { text: "too long".to_string() })
            "#,
        )
        .unwrap();
    engine.set_max_string_size(4);

    let error = engine.ensure_data_size_within_limits(&value).unwrap_err();

    assert!(error.to_string().contains("Length of string"), "{error}");
}

#[test]
fn qualified_enum_constructors_support_bare_empty_and_payload_forms() {
    let engine = Engine::new();
    let equal = Compiler::new(&engine)
        .compile(
            r#"
                #[derive(Debug, Clone, Copy, PartialEq, Eq)]
                enum Message { Tick, Move(i64, bool) }

                let bare = Message::Tick;
                let empty = Message::Tick();
                bare == empty
            "#,
        )
        .unwrap();
    assert!(engine.eval_ast::<bool>(&equal).unwrap());

    let debug = Compiler::new(&engine)
        .compile(
            r#"
                #[derive(Debug, Clone, Copy, PartialEq, Eq)]
                enum Message { Tick, Move(i64, bool) }

                format!("{:?}", Message::Move(7, true))
            "#,
        )
        .unwrap();
    // Rust's derived Debug names the variant alone.
    assert_eq!(engine.eval_ast::<String>(&debug).unwrap(), "Move(7, true)");
}

/// A name of `_` and digits is an identifier, as rustc lexes it: type
/// parameters and variants named `_0` and `_1` (#2174).
#[test]
fn underscore_digit_names_are_identifiers() {
    let engine = Engine::new();
    let ast = Compiler::new(&engine)
        .compile(
            r#"
                #[derive(Debug)]
                enum Out<_0, _1> { _0(_0), _1(_1) }

                let first: Out<i64, bool> = Out::_0(3);
                let second: Out<i64, bool> = Out::_1(true);
                format!("{:?} {:?}", first, second)
            "#,
        )
        .unwrap();
    assert_eq!(engine.eval_ast::<String>(&ast).unwrap(), "_0(3) _1(true)");
}

/// A closure compares its parameters before its calls give them their
/// type, as todos' `filter_button` compares `filter == current_filter`:
/// each by its type's own `eq`, the derived one or one the program wrote.
#[test]
fn a_closure_compares_parameters_its_calls_infer() {
    let engine = Engine::new();
    let ast = Compiler::new(&engine)
        .compile(
            r#"
                #[derive(Debug, Clone, Copy, PartialEq, Eq)]
                enum Filter { All, Active }

                #[derive(Debug, Clone, Copy)]
                struct Loose(i64);

                impl PartialEq for Loose {
                    fn eq(&self, other: &Self) -> bool {
                        self.0 % 10 == other.0 % 10
                    }
                }

                let same = |filter, current| filter == current;
                let differ = |left, right| left != right;
                let loose = |left, right| left == right;
                format!(
                    "{} {} {} {}",
                    same(Filter::All, Filter::Active),
                    same(Filter::Active, Filter::Active),
                    differ(Filter::All, Filter::Active),
                    loose(Loose(3), Loose(13)),
                )
            "#,
        )
        .unwrap();
    assert_eq!(engine.eval_ast::<String>(&ast).unwrap(), "false true true true");
}

#[test]
fn valid_clone_copy_debug_and_equality_capabilities_execute() {
    let engine = Engine::new();
    let equality = Compiler::new(&engine)
        .compile(
            r#"
                #[derive(Debug, Clone, Copy, PartialEq, Eq)]
                struct Point { x: i64, y: bool }

                let point = Point { x: 4, y: true };
                let cloned = point.clone();
                let copied = cloned;
                copied == point
            "#,
        )
        .unwrap();
    assert!(engine.eval_ast::<bool>(&equality).unwrap());

    let debug = Compiler::new(&engine)
        .compile(
            r#"
                #[derive(Debug)]
                struct Point { x: i64, y: bool }
                format!("{:?}", Point { x: 4, y: true })
            "#,
        )
        .unwrap();
    assert_eq!(engine.eval_ast::<String>(&debug).unwrap(), "Point { x: 4, y: true }");
}

#[test]
fn structural_capabilities_are_proven_through_recursive_nominal_types() {
    let engine = Engine::new();
    let ast = Compiler::new(&engine)
        .compile(
            r#"
                #[derive(Debug, Clone, PartialEq, Eq)]
                enum List { Nil, Cons(i64, Box<List>) }

                let list = List::Cons(1, Box::new(List::Cons(2, Box::new(List::Nil))));
                let cloned = list.clone();
                cloned == list
            "#,
        )
        .unwrap();

    assert!(engine.eval_ast::<bool>(&ast).unwrap());
}

#[test]
fn construction_shape_and_types_are_compile_checked() {
    let cases = [
        ("struct Pair { left: i64, right: bool } Pair { left: 1 }", Category::InvalidConstruction, "missing field `right`"),
        ("struct Pair { left: i64 } Pair { left: 1, left: 2 }", Category::InvalidConstruction, "initialized more than once"),
        ("struct Pair { left: i64 } Pair { left: 1, missing: 2 }", Category::UnknownMember, "struct `Pair` has no field named `missing`"),
        ("struct Pair { left: i64 } Pair { left: true }", Category::TypeMismatch, "expected `i64`, found `bool`"),
        ("enum Message { Move(i64, bool) } Message::Move(1)", Category::ArgumentCount, "this enum variant takes 2 arguments but 1 argument was supplied"),
        ("enum Message { Move(i64) } Message::Move(true)", Category::TypeMismatch, "expected `i64`, found `bool`"),
        ("enum Message { Tick } Message::Missing", Category::UnknownMember, "Message::Missing"),
        ("enum Message { Tick } Message :: Missing", Category::UnknownMember, "Message::Missing"),
    ];

    for (source, category, message) in cases {
        assert_resolution(&Engine::new(), source, category, message);
    }
}

#[test]
fn field_names_types_and_binding_mutability_are_compile_checked() {
    assert_resolution(
        &Engine::new(),
        "struct Counter { value: i64 } let counter = Counter { value: 0 }; counter.value = 1;",
        Category::BorrowConflict,
        "cannot assign to `counter.value`, as `counter` is not declared as mutable",
    );
    assert_resolution(&Engine::new(), "struct Counter { value: i64 } let mut counter = Counter { value: 0 }; counter.value = true;", Category::TypeMismatch, "expected `i64`, found `bool`");
    assert_resolution(&Engine::new(), "struct Counter { value: i64 } let counter = Counter { value: 0 }; counter.missing", Category::UnknownMember, "Counter::missing");
}

#[test]
fn duplicate_fields_and_variants_report_the_previous_declaration() {
    for source in ["struct Pair { value: i64, value: bool }", "enum Message { Tick, Tick }"] {
        let error = resolution_error(&Engine::new(), source, Category::DuplicateMember, "Duplicate member");
        assert!(error.secondary_span().is_some());
        assert_ne!(error.primary_span(), error.secondary_span().unwrap());
    }
}

#[test]
fn invalid_derives_fail_at_compile_time() {
    let cases = [
        ("#[derive(Default)] enum Message { Tick }", "no default declared"),
        ("#[derive(Copy)] struct Value { inner: i64 }", "Copy requires Clone"),
        ("#[derive(Eq)] struct Value { inner: i64 }", "Eq requires PartialEq"),
        ("struct Inner { value: i64 } #[derive(Clone)] struct Outer { inner: Inner }", "field or variant payload"),
        ("#[derive(Clone, Clone)] struct Value { inner: i64 }", "derived more than once"),
        ("#[derive(Default)] struct Loop { next: Loop }", "field or variant payload"),
    ];

    for (source, message) in cases {
        assert_resolution(&Engine::new(), source, Category::InvalidDerive, message);
    }
    // A derive that names nothing is rustc's error.
    assert_resolution(&Engine::new(), "#[derive(Display)] struct Value { inner: i64 }", Category::Syntax, "cannot find derive macro `Display` in this scope");
}

#[test]
fn opaque_host_members_do_not_gain_implicit_derive_capabilities() {
    #[derive(Clone)]
    struct HostValue;

    let mut engine = Engine::new();
    engine.register_type_with_name::<HostValue>("HostValue");
    assert_resolution(&engine, "#[derive(Clone)] struct Wrapper { value: HostValue }", Category::InvalidDerive, "field or variant payload");
}

#[test]
fn capability_operations_require_the_corresponding_derive() {
    let cases = [
        ("struct Value { inner: i64 } Value::default()", "Default"),
        ("struct Value { inner: i64 } Value { inner: 1 }.clone()", "Clone"),
        ("struct Value { inner: i64 } format!(\"{:?}\", Value { inner: 1 })", "Debug"),
    ];

    for (source, capability) in cases {
        assert_resolution(&Engine::new(), source, Category::MissingCapability, capability);
    }

    // An operator is rustc's E0369, which notes the missing impl at the type.
    let error = resolution_error(&Engine::new(), "struct Value { inner: i64 } Value { inner: 1 } == Value { inner: 1 }", Category::BinaryOperation, "binary operation `==` cannot be applied to type `Value`");
    let shown = error.to_string();
    assert!(
        shown.starts_with(
            "error[E0369]: binary operation `==` cannot be applied to type `Value`
 --> <script>:1:48
  |
1 | struct Value { inner: i64 } Value { inner: 1 } == Value { inner: 1 }
  |                             ------------------ ^^ ------------------ Value
  |                             |
  |                             Value
  |
note: an implementation of `PartialEq` might be missing for `Value`
 --> <script>:1:1
  |
1 | struct Value { inner: i64 } Value { inner: 1 } == Value { inner: 1 }
  | ^^^^^^^^^^^^ must implement `PartialEq`
help: consider annotating `Value` with `#[derive(PartialEq)]`
  |
1 + #[derive(PartialEq)]
"
        ),
        "{shown}"
    );
}

#[test]
fn compiler_private_nominal_transport_cannot_be_called_from_source() {
    assert_resolution(&Engine::new(), "struct Value { inner: i64 } __rawr_nominal_op_0()", Category::UnsupportedNominalSyntax, "compiler-private nominal intrinsic");

    let attempted_private = "struct Value { inner: i64 } \0rawr.nominal.0()";
    assert!(Compiler::new(&Engine::new()).compile(attempted_private).is_err());
}

#[test]
fn ordinary_script_lowering_remains_available_next_to_nominal_declarations() {
    let engine = Engine::new();
    let ast = Compiler::new(&engine).compile("struct Counter { value: i64 } let answer = [40, 2]; answer[0] + answer[1]").unwrap();

    assert_eq!(engine.eval_ast::<i64>(&ast).unwrap(), 42);
}

#[test]
fn compiler_support_survives_public_ast_statement_transforms() {
    let engine = Engine::new();
    let ast = Compiler::new(&engine)
        .compile(
            r#"
                enum Message { Value(i64) }
                let message = Message::Value(42);
                match message { Message::Value(value) => value }
            "#,
        )
        .unwrap();

    assert!(!ast.has_functions());
    assert_eq!(ast.iter_functions().count(), 0);
    assert_eq!(engine.eval_ast::<i64>(&ast.clone_statements_only()).unwrap(), 42);

    let mut retained = ast.clone();
    retained.retain_functions(|_, _, _, _| false);
    assert_eq!(engine.eval_ast::<i64>(&retained).unwrap(), 42);

    let mut cleared = ast;
    cleared.clear_functions();
    assert_eq!(engine.eval_ast::<i64>(&cleared).unwrap(), 42);
}

#[test]
fn compiler_support_survives_ast_merge_across_schema_generations() {
    let engine = Engine::new();
    let first = Compiler::new(&engine).compile("struct Value { inner: i64 } Value { inner: 42 };").unwrap();
    let second = Compiler::new(&engine).compile("struct Value { inner: bool } Value { inner: true }.inner").unwrap();

    let merged = first.merge(&second);
    assert!(engine.eval_ast::<bool>(&merged).unwrap());

    let mut combined = first;
    combined.combine(second);
    assert!(engine.eval_ast::<bool>(&combined).unwrap());

    let nested_first = Compiler::new(&engine)
        .compile(
            "struct Inner { value: i64 } struct Outer { inner: Inner } \
             Outer { inner: Inner { value: 42 } }.inner.value;",
        )
        .unwrap();
    let nested_second = Compiler::new(&engine)
        .compile(
            "struct Inner { value: bool } struct Outer { inner: Inner } \
             Outer { inner: Inner { value: true } }.inner.value",
        )
        .unwrap();

    assert!(engine.eval_ast::<bool>(&nested_first.merge(&nested_second)).unwrap());
}

#[test]
fn reoptimization_preserves_nominal_support_and_proofs() {
    let engine = Engine::new();
    let ast = Compiler::new(&engine)
        .compile(
            r#"
                struct Counter { value: i64 }
                enum Message { Add(i64) }
                let mut counter = Counter { value: 0 };
                let message = Message::Add(42);
                let amount = match message { Message::Add(value) => value };
                counter.value = amount;
                counter.value
            "#,
        )
        .unwrap();

    for level in [OptimizationLevel::Simple, OptimizationLevel::Full] {
        let optimized = engine.optimize_ast(&Scope::new(), ast.clone(), level);
        let debug = format!("{optimized:#?}");

        assert!(!debug.contains("__rawr_nominal_"), "{debug}");
        assert!(!debug.contains("Marker("), "{debug}");
        assert_eq!(engine.eval_ast::<i64>(&optimized).unwrap(), 42);
    }
}

fn assert_resolution(engine: &Engine, source: &str, category: Category, message: &str) {
    let _ = resolution_error(engine, source, category, message);
}

fn resolution_error(engine: &Engine, source: &str, category: Category, message: &str) -> compile::Error {
    let error = Compiler::new(engine).compile(source).unwrap_err();
    let compile::Kind::Resolution(resolution) = error.kind() else {
        panic!("expected resolution error, got {error:?}");
    };

    assert_eq!(resolution.category(), category, "{error}");
    // The structured message: Display prints the rustc-style report.
    assert!(error.kind().to_string().contains(message), "diagnostic `{error}` did not contain `{message}`");
    assert!(!error.primary_span().is_none());
    error
}
