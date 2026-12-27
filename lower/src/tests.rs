use super::fixtures::RequiredValue;
#[cfg(feature = "rust-import")]
use super::fixtures::{imported_facade, imported_program, symbolic_imported};
use super::{default_value, matches_runtime_model, Inference, Models, Ty};
#[cfg(feature = "rust-import")]
use super::{host_ty_proof_allocations, reset_host_ty_proof_allocations, HostTyProof};
use rawr_runtime::host::{facade, item, signature, type_ref};
use rawr_runtime::{host, receiver, Engine, Shared};

#[test]
fn compiler_ir_layout_keeps_parser_types_compact() {
    #[cfg(not(feature = "rust-import"))]
    assert_eq!(std::mem::size_of::<Ty>(), 40);
    #[cfg(feature = "rust-import")]
    assert_eq!(std::mem::size_of::<Ty>(), 48);
    #[cfg(not(feature = "rust-import"))]
    assert!(
        std::mem::size_of::<super::Op>() < 600,
        "pending operation size: {}",
        std::mem::size_of::<super::Op>()
    );
    #[cfg(feature = "rust-import")]
    assert_eq!(std::mem::size_of::<super::Op>(), 200);
    #[cfg(not(feature = "rust-import"))]
    assert!(
        std::mem::size_of::<super::ExecutableOp>() < 1_112,
        "executable operation size: {}",
        std::mem::size_of::<super::ExecutableOp>()
    );
    // An intrinsic's proof holds where a call that gives a
    // `std::panic::Location` is made, boxed (#1560). A position's line and
    // column are 32 bits each, as Rust sets no limit on either.
    #[cfg(feature = "rust-import")]
    assert_eq!(std::mem::size_of::<super::ExecutableOp>(), 616);
}

#[cfg(feature = "rust-import")]
#[test]
fn host_type_clones_share_one_parser_proof_allocation() {
    let facade = imported_alias_facade(false);
    let definition = facade
        .types()
        .find(|definition| definition.path() == "aliases::First")
        .expect("the alias fixture retains First")
        .clone();
    let alias = facade
        .types()
        .find(|definition| definition.path() == "aliases::Second")
        .expect("the alias fixture retains Second")
        .clone();

    reset_host_ty_proof_allocations();
    let ty = Ty::Host {
        proof: HostTyProof::new(definition.clone(), Some(alias.clone()), None),
        arguments: Box::default(),
    };
    let clones = std::iter::repeat_with(|| ty.clone())
        .take(64)
        .collect::<Vec<_>>();
    assert_eq!(clones.len(), 64);
    assert_eq!(host_ty_proof_allocations(), 1);

    let _second_resolution = Ty::Host {
        proof: HostTyProof::new(definition, Some(alias), None),
        arguments: Box::default(),
    };
    assert_eq!(
            host_ty_proof_allocations(),
            2,
            "each independent resolution allocates exactly one proof, no more than the former canonical Definition Rc",
        );
}

#[cfg(feature = "rust-import")]
#[test]
fn two_functions_crate_opaque_outputs_are_two_types() {
    // rustc's opaque types of two functions differ whatever hidden type
    // each reveals, and one function's is one type (D1117).
    let facade = imported_alias_facade(false);
    let definition = facade
        .types()
        .find(|definition| definition.path() == "aliases::First")
        .expect("the alias fixture retains First")
        .clone();
    let engine = Engine::new_raw();
    let program =
        rawr_resolve::resolve(engine.parse_unit("").unwrap(), &host::Registry::new()).unwrap();
    let runtime = rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
    let models = Models::new(
        &program,
        &Default::default(),
        runtime,
        Shared::new(host::Registry::new()),
        &engine,
    );
    let mut parser = super::Parser::new_with_offset(&engine, "", models, 0, 0, None);
    let hidden = HostTyProof::new(definition, None, None);
    let of = |function: &str| Ty::Host {
        proof: hidden.tagged(super::ty::OpaqueTag {
            function: rawr_runtime::item::Key::new(
                "app".into(),
                Box::default(),
                function.into(),
                rawr_runtime::item::Kind::Function,
            ),
            bound: "aliases::Shown".into(),
            arguments: Box::default(),
        }),
        arguments: Box::default(),
    };
    let plain = Ty::Host {
        proof: hidden.clone(),
        arguments: Box::default(),
    };
    assert!(!parser.unify_type(&of("first"), &of("second")));
    assert!(parser.unify_type(&of("first"), &of("first")));
    assert!(parser.unify_type(&plain, &of("first")));
    assert_eq!(
        of("first").opaque_tag().map(|tag| tag.bound.as_str()),
        Some("aliases::Shown")
    );
}

/// `fn(()) -> iced::Theme`, the same type through
/// `__rawr_source_iced_widget`, and `fn(()) -> iced::Color`, with the
/// models that name them.
#[cfg(feature = "rust-import")]
fn spelled_two_ways(test: impl FnOnce(&Models, [Ty; 3])) {
    let theme = host::type_def::import::Identity::new([0x51; 32]);
    let color = host::type_def::import::Identity::new([0x52; 32]);
    let mut registry = host::Registry::new();
    for (root, types) in [
        ("iced", &[("Theme", theme), ("Color", color)][..]),
        ("__rawr_source_iced_widget", &[("Theme", theme)][..]),
    ] {
        let mut allocation = host::TestImportAllocation::default();
        let mut builder =
            facade::Builder::new_imported(root, facade::Abi::new(1).unwrap(), &mut allocation)
                .unwrap();
        for (path, identity) in types {
            builder
                .imported_type(
                    path,
                    *identity,
                    &[],
                    Box::default(),
                    Box::default(),
                    host::type_def::Shape::Opaque.into(),
                    &mut allocation,
                )
                .unwrap();
        }
        registry.install(builder.finish().unwrap()).unwrap();
    }
    let host = |path: &str| Ty::Host {
        proof: HostTyProof::new(
            registry.type_(path).unwrap().clone(),
            None,
            registry.type_owner(path).cloned(),
        ),
        arguments: Box::default(),
    };
    let view = |path: &str| Ty::Fn {
        inputs: Box::new([Ty::Unit]),
        output: Box::new(host(path)),
    };
    let (public, source, other) = (
        view("iced::Theme"),
        view("__rawr_source_iced_widget::Theme"),
        view("iced::Color"),
    );
    let engine = Engine::new_raw();
    let program = rawr_resolve::resolve(engine.parse_unit("").unwrap(), &registry).unwrap();
    let runtime = rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
    let models = Models::new(
        &program,
        &Default::default(),
        runtime,
        Shared::new(registry),
        &engine,
    );
    test(&models, [public, source, other]);
}

#[cfg(feature = "rust-import")]
#[test]
fn a_type_spelled_through_two_paths_is_written_alike_by_identity() {
    // `iced::Theme` and `__rawr_source_iced_widget::Theme` are one type,
    // which a save reaches through the second once iced_widget's modules
    // run from source. A held closure's signature writes it alike either
    // way, so the closure stays held, and a message shows it by the
    // program's own path (#2698). Another type is another.
    spelled_two_ways(|models, [public, source, other]| {
        let written = |ty: &Ty| ty.spelled(models, super::Spelling::Identity);
        // It is shown by the program's own path either way.
        assert_eq!(public.name(models), source.name(models));
        assert_eq!(&*public.name(models), "fn(()) -> iced::Theme");
        assert_eq!(written(&public), written(&source));
        assert_ne!(written(&public), written(&other));
    });
}

/// A generic item at one type spelled two ways is one instance, under one
/// name, as rustc compiles one instance per type (D1141.3): its key's
/// names and its name's digest are the type's identity, never its path.
/// Another type is another instance.
#[cfg(feature = "rust-import")]
#[test]
fn one_type_spelled_two_ways_is_one_instance_under_one_name() {
    spelled_two_ways(|models, [public, source, other]| {
        let names = |ty: &Ty| super::imported::instance_names(std::slice::from_ref(ty), models);
        let (public, source, other) = (names(&public), names(&source), names(&other));
        assert!(public.is_some());
        assert_eq!(public, source);
        assert_ne!(public, other);
        let suffix = |names: Option<Vec<rawr_runtime::ImmutableString>>| {
            super::imported::identity_suffix(&names.unwrap())
        };
        assert_eq!(suffix(public.clone()), suffix(source));
        assert_ne!(suffix(public), suffix(other));
    });
}

/// A crate type rawr reads from source is keyed by its definition's
/// identity where the floor holds it, as its native form is, so both forms
/// read one entry of the process's table of ids (D1191.1). One the floor
/// doesn't hold has no identity, and is keyed by its path.
#[cfg(feature = "rust-import")]
#[test]
fn a_type_read_from_source_is_keyed_as_its_native_form() {
    let theme = host::type_def::import::Identity::new([0x51; 32]);
    let mut registry = host::Registry::new();
    for root in ["iced", "__rawr_source_iced_widget"] {
        let mut allocation = host::TestImportAllocation::default();
        let mut builder =
            facade::Builder::new_imported(root, facade::Abi::new(1).unwrap(), &mut allocation)
                .unwrap();
        builder
            .imported_type(
                "Theme",
                theme,
                &[],
                Box::default(),
                Box::default(),
                host::type_def::Shape::Opaque.into(),
                &mut allocation,
            )
            .unwrap();
        registry.install(builder.finish().unwrap()).unwrap();
    }
    let engine = Engine::new_raw();
    let program = rawr_resolve::resolve(engine.parse_unit("").unwrap(), &registry).unwrap();
    let runtime = rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
    let models = Models::new(
        &program,
        &Default::default(),
        runtime,
        Shared::new(registry),
        &engine,
    );
    let parser = super::Parser::new_with_offset(&engine, "", models, 0, 0, None);
    let modules = [rawr_runtime::ImmutableString::from(
        "__rawr_source_iced_widget",
    )];
    assert_eq!(parser.floor_identity(&modules, "Theme"), Some(theme));
    assert_eq!(parser.floor_identity(&modules, "Color"), None);
}

#[test]
fn executable_ops_remain_send_and_sync() {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<super::ExecutableOp>();
}

/// The kept lowerings cross threads, as the generated runner serves each
/// save on its own: what a kept demand read holds, its trait instances'
/// cells among it, is shared across threads too (D1166.3).
#[cfg(feature = "rust-import")]
#[test]
fn kept_lowerings_cross_threads() {
    const fn assert_send<T: Send>() {}
    assert_send::<super::kept::Lowerings>();
}

#[cfg(feature = "rust-import")]
#[test]
fn imported_struct_fields_variants_and_methods_remain_symbolic() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(imported_facade())
        .expect("symbolic imported facade installs");
    let program = imported_program(
        &engine,
        r#"
use imported::{Choice, Pair};
let pair = Pair { left: 1, flag: true };
pair.left;
pair.shared();
Choice::Count(2)
"#,
    );
    let uses = symbolic_imported(&engine, program)
        .unwrap_or_else(|failure| panic!("symbolic imported source: {}", failure.into_error()));
    let paths = uses
        .iter()
        .map(|used| used.path.as_str())
        .collect::<Vec<_>>();

    assert_eq!(
        paths,
        [
            "imported::Choice",
            "imported::Pair",
            "imported::Pair",
            "imported::Pair::shared",
        ]
    );
    assert!(uses.iter().all(|used| !used.span.is_none()));
}

/// A program that names a field an imported struct's crate keeps private,
/// read or stored, or one whose type rawr holds no value of, gets rustc's
/// E0616 from the shape's visibility (D1193.1); its public field reads as
/// before.
#[cfg(feature = "rust-import")]
#[test]
fn a_program_naming_an_imported_structs_private_field_is_e0616() {
    let lowered = |statement: &str| {
        let mut engine = Engine::new();
        engine
            .register_host_facade(imported_facade())
            .expect("symbolic imported facade installs");
        let source = format!(
            "use imported::domain::Guarded;\nlet mut guarded = Guarded::new();\n{statement}\n"
        );
        let program = imported_program(&engine, &source);
        symbolic_imported(&engine, program).map_err(|failure| failure.into_error())
    };
    lowered("guarded.open").unwrap_or_else(|error| panic!("a public field reads: {error}"));
    for (statement, field) in [
        ("guarded.secret", "secret"),
        ("let copied = guarded.secret + 1; copied", "secret"),
        ("guarded.secret = 2;", "secret"),
        ("guarded.hidden", "hidden"),
    ] {
        let error = lowered(statement).expect_err(statement);
        let column = statement
            .find(field)
            .expect("the statement names its field");
        let rawr_resolve::compile::Kind::Resolution(rawr_resolve::Error::StdPath { code, .. }) =
            error.kind()
        else {
            panic!("{statement}: {error}");
        };
        let position = error.position();
        assert_eq!(
            (
                *code,
                error.kind().to_string(),
                position.line(),
                position.position()
            ),
            (
                "E0616",
                format!("field `{field}` of struct `Guarded` is private"),
                Some(3),
                Some(column + 1),
            ),
            "{statement}"
        );
    }
}

#[cfg(feature = "rust-import")]
#[test]
fn imported_struct_update_syntax_reads_the_remaining_fields_from_base() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(imported_facade())
        .expect("symbolic imported facade installs");
    let program = imported_program(
        &engine,
        r#"
use imported::Pair;
let base = Pair { left: 1, flag: true };
let pair = Pair { left: 2, ..base };
pair.left
"#,
    );
    symbolic_imported(&engine, program)
        .unwrap_or_else(|failure| panic!("symbolic imported source: {}", failure.into_error()));
    let program = imported_program(
        &engine,
        "use imported::Pair;\nlet pair = Pair { left: 2 };\npair.left\n",
    );
    assert!(symbolic_imported(&engine, program).is_err());
}

#[cfg(feature = "rust-import")]
#[test]
fn imported_aliases_preserve_origin_through_recursive_methods_in_both_install_orders() {
    for alias_first in [false, true] {
        for alias in ["First", "Second"] {
            let mut engine = Engine::new();
            engine
                .register_host_facade(imported_alias_facade(alias_first))
                .expect("same-definition aliases install");
            let source = format!(
                "use aliases::{alias}; let value = {alias} {{ value: 1 }}; value.recursive().value"
            );
            let program = imported_program(&engine, &source);
            let uses = symbolic_imported(&engine, program).unwrap_or_else(|failure| {
                panic!("alias origin stays exact: {}", failure.into_error())
            });
            let paths = uses
                .iter()
                .map(|used| used.path.as_str())
                .collect::<Vec<_>>();
            assert_eq!(
                paths,
                [
                    format!("aliases::{alias}"),
                    format!("aliases::{alias}"),
                    format!("aliases::{alias}::recursive"),
                ]
            );
        }
    }
}

#[cfg(feature = "rust-import")]
#[test]
fn semantic_imported_returns_defer_alias_selection_in_both_install_orders() {
    for alias_first in [false, true] {
        let mut engine = Engine::new();
        engine
            .register_host_facade(imported_alias_facade(alias_first))
            .expect("same-definition aliases install");

        let program = imported_program(&engine, "use aliases::make; let value = make();");
        let uses = symbolic_imported(&engine, program).unwrap_or_else(|failure| {
            panic!("pathless return stays valid: {}", failure.into_error())
        });
        assert_eq!(
            uses.iter()
                .map(|used| used.path.as_str())
                .collect::<Vec<_>>(),
            ["aliases::make"]
        );

        // A field reads the same through every alias of one type, as a
        // method does, so a pathless return's field resolves (D561).
        let program = imported_program(&engine, "use aliases::make; make().value");
        let uses = symbolic_imported(&engine, program).unwrap_or_else(|failure| {
            panic!(
                "a pathless return's field resolves: {}",
                failure.into_error()
            )
        });
        assert_eq!(
            uses.iter()
                .map(|used| used.path.as_str())
                .collect::<Vec<_>>(),
            ["aliases::First", "aliases::make"]
        );

        // A member no alias has still names every alias it could be.
        let program = imported_program(&engine, "use aliases::make; make().missing");
        let error = symbolic_imported(&engine, program)
            .expect_err("a member no alias has selects no exact alias")
            .into_error();
        let rawr_resolve::compile::Kind::Resolution(rawr_resolve::Error::InvalidHostOperation {
            item,
            reason,
            operation,
        }) = error.kind()
        else {
            panic!("alias ambiguity is a positioned host operation error: {error}");
        };
        assert_eq!(item, "aliases::First");
        assert!(reason.contains("aliases::First, aliases::Second"));
        assert!(!operation.is_none());
    }
}

#[cfg(feature = "rust-import")]
#[test]
fn local_enum_payload_patterns_bind_imported_values() {
    for pattern in ["pair", "_"] {
        let mut engine = Engine::new();
        engine
            .register_host_facade(imported_facade())
            .expect("symbolic imported facade installs");
        let source = format!(
            r#"
use imported::Pair;
enum Payload {{ Pair(Pair), Empty }}
let payload = Payload::Pair(Pair {{ left: 1, flag: true }});
match payload {{ Payload::Pair({pattern}) => 1, Payload::Empty => 0 }}
"#
        );
        let program = imported_program(&engine, &source);
        symbolic_imported(&engine, program)
            .unwrap_or_else(|failure| panic!("imported payload pattern: {}", failure.into_error()));
    }
}

/// A crate type exported under several paths, as iced's `Vector` is,
/// prints as the program imports it, else by its shortest path (#508).
#[cfg(feature = "rust-import")]
#[test]
fn a_type_of_several_paths_prints_by_one_of_them() {
    fn mismatch(source: &str) -> (String, String) {
        let mut engine = Engine::new();
        engine
            .register_host_facade(vector_alias_facade())
            .expect("a type under two paths installs");
        let program = imported_program(&engine, source);
        let error = symbolic_imported(&engine, program)
            .expect_err("an i64 can't hold a Vector")
            .into_error();
        // The `let`'s value against its written type.
        let rawr_resolve::compile::Kind::Resolution(rawr_resolve::Error::LetMismatch(mismatch)) =
            error.kind()
        else {
            panic!("a type mismatch: {error}");
        };
        (mismatch.expected.to_string(), mismatch.actual.to_string())
    }

    // No `use` names the type: its shortest path.
    assert_eq!(
        mismatch("use vectors::make; let value: i64 = make();"),
        ("i64".into(), "vectors::Vector<f32>".into())
    );
    // A `use` of the longer path: that path.
    assert_eq!(
        mismatch("use vectors::Deep::Vector; use vectors::make; let value: i64 = make();"),
        ("i64".into(), "vectors::Deep::Vector<f32>".into())
    );
}

/// `Ord`'s provided `min`, `max` and `clamp` of a crate type several
/// paths name, whose order its crate derives, are `Ord`'s whichever path
/// names it, as iced_core's `Shell::request_redraw_at` keeps
/// `self.redraw_request.min(..)` of `window::RedrawRequest`: no path holds
/// a member of the name, and none needs to.
#[cfg(feature = "rust-import")]
#[test]
fn ords_provided_methods_of_a_type_of_several_paths_are_ords() {
    let mut builder = facade::Builder::new("redraws", facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = host::TestImportAllocation::default();
    let identity = host::type_def::import::Identity::new([0x58; 32]);
    builder.imported_module("window", &mut allocation).unwrap();
    for path in ["Redraw", "window::Redraw"] {
        builder
            .imported_type(
                path,
                identity,
                &[
                    rawr_runtime::capability::Kind::Copy,
                    rawr_runtime::capability::Kind::Clone,
                    rawr_runtime::capability::Kind::PartialEq,
                    rawr_runtime::capability::Kind::Eq,
                    rawr_runtime::capability::Kind::PartialOrd,
                    rawr_runtime::capability::Kind::Ord,
                ],
                Box::default(),
                Box::default(),
                host::type_def::Shape::Opaque.into(),
                &mut allocation,
            )
            .unwrap();
    }
    let mut make = signature::Builder::new();
    make.output(type_ref::Type::imported(identity, []));
    builder
        .item(
            item::Definition::function("make", make.finish())
                .unwrap()
                .imported(rawr_identity::Selector::Unavailable),
        )
        .unwrap();
    let mut engine = Engine::new();
    engine
        .register_host_facade(builder.finish().unwrap())
        .expect("a type under two paths installs");
    for call in ["min(make())", "max(make())", "clamp(make(), make())"] {
        let source = format!("use redraws::make; let sooner = make().{call};");
        let program = imported_program(&engine, &source);
        symbolic_imported(&engine, program)
            .unwrap_or_else(|failure| panic!("{call}: {}", failure.into_error()));
    }
}

/// A crate type a macro's `$crate` reaches through its crate's hidden
/// segment prints by a public path when the dependency has one, else
/// from its own crate's root, as rustc does: no message names the
/// segment (#563).
#[cfg(feature = "rust-import")]
#[test]
fn a_type_behind_a_hidden_crate_segment_prints_by_a_public_path() {
    fn mismatch(paths: &[&str]) -> (String, String) {
        let mut builder = facade::Builder::new("vectors", facade::Abi::new(1).unwrap()).unwrap();
        let mut allocation = host::TestImportAllocation::default();
        let identity = host::type_def::import::Identity::new([0x57; 32]);
        for module in [HIDDEN, "deep", "deep::er"] {
            builder.imported_module(module, &mut allocation).unwrap();
        }
        for path in paths {
            builder
                .imported_type(
                    path,
                    identity,
                    &[],
                    Box::from(["T".into()]),
                    Box::from([None]),
                    host::type_def::Shape::Opaque.into(),
                    &mut allocation,
                )
                .unwrap();
        }
        let mut make = signature::Builder::new();
        make.output(type_ref::Type::imported(
            identity,
            [type_ref::Type::builtin(type_ref::Builtin::F32)],
        ));
        builder
            .item(
                item::Definition::function("make", make.finish())
                    .unwrap()
                    .imported(rawr_identity::Selector::Unavailable),
            )
            .unwrap();
        let mut engine = Engine::new();
        engine
            .register_host_facade(builder.finish().unwrap())
            .expect("the facade installs");
        let source = "use vectors::make; let value: i64 = make();";
        let program = imported_program(&engine, source);
        let error = symbolic_imported(&engine, program)
            .expect_err("an i64 can't hold a Vector")
            .into_error();
        assert!(!error.to_string().contains("__rawr"), "{error}");
        let rawr_resolve::compile::Kind::Resolution(rawr_resolve::Error::LetMismatch(mismatch)) =
            error.kind()
        else {
            panic!("a type mismatch: {error}");
        };
        let actual = &mismatch.actual;
        let report = error
            .report(rawr_runtime::diagnostic::Source::new("main.rs", source).unwrap())
            .expect("the error reports at its span");
        assert!(!report.message().contains("__rawr"), "{}", report.message());
        (error.to_string(), actual.to_string())
    }
    const HIDDEN: &str = "__rawr_crate_linear_00000000000000ab";

    // A public path, though the hidden one is shorter.
    let (_, actual) = mismatch(&[&format!("{HIDDEN}::Vector"), "deep::er::Vector"]);
    assert_eq!(actual, "vectors::deep::er::Vector<f32>");
    // Only the hidden path: the defining crate's own.
    let (message, actual) = mismatch(&[&format!("{HIDDEN}::Vector")]);
    assert_eq!(actual, "linear::Vector<f32>");
    assert!(message.contains("linear::Vector<f32>"), "{message}");
}

/// `Vector<T>` at `vectors::Deep::Vector` and `vectors::Vector`, and
/// `make() -> Vector<f32>`.
#[cfg(feature = "rust-import")]
fn vector_alias_facade() -> facade::Definition {
    let mut builder = facade::Builder::new("vectors", facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = host::TestImportAllocation::default();
    let identity = host::type_def::import::Identity::new([0x56; 32]);
    builder.imported_module("Deep", &mut allocation).unwrap();
    for path in ["Deep::Vector", "Vector"] {
        builder
            .imported_type(
                path,
                identity,
                &[],
                Box::from(["T".into()]),
                Box::from([None]),
                host::type_def::Shape::Opaque.into(),
                &mut allocation,
            )
            .unwrap();
    }
    let mut make = signature::Builder::new();
    make.output(type_ref::Type::imported(
        identity,
        [type_ref::Type::builtin(type_ref::Builtin::F32)],
    ));
    builder
        .item(
            item::Definition::function("make", make.finish())
                .unwrap()
                .imported(rawr_identity::Selector::Unavailable),
        )
        .unwrap();
    builder.finish().unwrap()
}

/// A crate type whose trait impl gives a method of a name an inherent item
/// of it has, read with no inherent item of the name: the call is a miss of
/// the inherent name, never the trait's method (D1127.2). Read with no
/// inherent item of the name either, the trait's method is the call's.
#[cfg(feature = "rust-import")]
#[test]
fn a_trait_method_is_never_an_unread_inherent_ones() {
    for (inherent, expected) in [(&["name"][..], Err("Pair::name")), (&[], Ok(()))] {
        let mut builder = facade::Builder::new("imported", facade::Abi::new(1).unwrap()).unwrap();
        let mut allocation = host::TestImportAllocation::default();
        let pair = host::type_def::import::Identity::new([0x31; 32]);
        builder
            .imported_type(
                "Pair",
                pair,
                &[],
                Box::default(),
                Box::default(),
                host::type_def::Shape::Struct {
                    form: host::type_def::Form::Record,
                    constructor: Some(rawr_identity::Selector::Unavailable),
                    fields: Box::from([host::type_def::Field::new(
                        "left".into(),
                        type_ref::Type::builtin(type_ref::Builtin::I64),
                        rawr_identity::Selector::Unavailable,
                    )]),
                    constructible: true,
                    unsupported: None,
                    layout: None,
                    places: Default::default(),
                }
                .into(),
                &mut allocation,
            )
            .unwrap()
            .inherent("Pair", inherent);
        let mut signature = signature::Builder::new();
        signature.output(type_ref::Type::builtin(type_ref::Builtin::I64));
        builder
            .item(
                item::Definition::method("Pair::name", receiver::Mode::Shared, signature.finish())
                    .unwrap()
                    .imported(rawr_identity::Selector::Unavailable)
                    .instancing(Some([0x77; 32]))
                    .implementing(Some([0x78; 32])),
            )
            .unwrap();
        let mut engine = Engine::new();
        engine
            .register_host_facade(builder.finish().unwrap())
            .expect("the facade installs");
        let program = imported_program(
            &engine,
            "use imported::Pair; let pair = Pair { left: 1 }; pair.name()",
        );
        let found = symbolic_imported(&engine, program)
            .map(|_| ())
            .map_err(|failure| failure.into_error().to_string());
        match expected {
            Ok(()) => assert_eq!(found, Ok(())),
            Err(member) => {
                let error = found.expect_err("an unread inherent name is a miss");
                assert!(error.contains(member), "{error}");
            }
        }
    }
}

/// A method a crate type misses is looked up as rustc does (D1190): a
/// name a trait in scope declares, or one a fact the lookup lacks may
/// give, is the miss the check demands; a name no trait in scope declares,
/// of a type that doesn't deref, is E0599, which demands nothing. The
/// probe asks for the type's `deref` only while it may implement `Deref`.
#[cfg(feature = "rust-import")]
#[test]
fn a_crate_types_missed_method_is_looked_up_as_rustc_does() {
    use host::type_def::implemented::{Deref, Implemented};
    /// The trait `imported::Named` the program imports, if any.
    enum Named<'a> {
        None,
        /// A module of the facade with no header, as a trait whose header
        /// wasn't read.
        Unheaded,
        /// A header, and its functions when they are read whole.
        Headed(Option<&'a [&'a str]>),
    }
    /// The lookup's outcome: `true` for E0599, `false` for the miss.
    fn absent(deref: Option<Deref>, named: Named<'_>) -> bool {
        let mut builder = facade::Builder::new("imported", facade::Abi::new(1).unwrap()).unwrap();
        let mut allocation = host::TestImportAllocation::default();
        let pair = host::type_def::import::Identity::new([0x31; 32]);
        builder
            .imported_type(
                "Pair",
                pair,
                &[],
                Box::default(),
                Box::default(),
                host::type_def::Shape::Struct {
                    form: host::type_def::Form::Record,
                    constructor: Some(rawr_identity::Selector::Unavailable),
                    fields: Box::from([host::type_def::Field::new(
                        "left".into(),
                        type_ref::Type::builtin(type_ref::Builtin::I64),
                        rawr_identity::Selector::Unavailable,
                    )]),
                    constructible: true,
                    unsupported: None,
                    layout: None,
                    places: Default::default(),
                }
                .into(),
                &mut allocation,
            )
            .unwrap();
        if let Some(deref) = deref {
            builder.implemented("Pair", Implemented::new(&[], deref));
        }
        if !matches!(named, Named::None) {
            builder.imported_module("Named", &mut allocation).unwrap();
        }
        if let Named::Headed(methods) = named {
            let methods = methods.map(|names| {
                names
                    .iter()
                    .map(|name| Box::<str>::from(*name))
                    .collect::<Vec<_>>()
            });
            builder
                .trait_header(
                    "Named",
                    [0x52; 32],
                    Box::default(),
                    Box::default(),
                    None,
                    None,
                    Box::default(),
                    Box::default(),
                )
                .unwrap()
                .trait_methods(methods.as_deref());
        }
        // Only an imported facade keeps its trait headers.
        let (facade, _) = builder
            .finish_imported(Box::default(), &mut allocation)
            .unwrap();
        let mut engine = Engine::new();
        engine
            .register_host_facade(facade)
            .expect("the facade installs");
        let used = if !matches!(named, Named::None) {
            "use imported::Named; "
        } else {
            ""
        };
        let program = imported_program(
            &engine,
            &format!("use imported::Pair; {used}let pair = Pair {{ left: 1 }}; pair.missing()"),
        );
        let rawr_resolve::ImportedFailure::Lowering(mut failure) =
            symbolic_imported(&engine, program)
                .map(|_| ())
                .expect_err("the facade holds no `missing`")
        else {
            panic!("a lowering failure");
        };
        // The probe asks for the type's `deref` only while it may have one.
        let deref_asked = failure.take_unknowns().iter().any(|unknown| {
            matches!(unknown, rawr_resolve::Error::UnknownMember { member, .. } if member == "deref")
        });
        assert_eq!(deref_asked, deref != Some(Deref::Absent));
        let error = failure.into_error();
        let rawr_resolve::compile::Kind::Resolution(resolution) = error.kind() else {
            panic!("the miss or E0599: {error}");
        };
        // The miss goes to a proof first, which reports it as it is.
        let resolution = match resolution {
            rawr_resolve::Error::ImportedApplicationRequired {
                miss: Some(miss), ..
            } => &**miss,
            resolution => resolution,
        };
        match resolution {
            rawr_resolve::Error::UnknownMember { owner, member, .. } => {
                assert_eq!((&**owner, &**member), ("imported::Pair", "missing"));
                false
            }
            rawr_resolve::Error::InvalidHostOperation { reason, .. }
                if reason.contains("E0599") =>
            {
                true
            }
            _ => panic!("the miss or E0599: {error}"),
        }
    }
    // No trait in scope, and a type that doesn't deref.
    assert!(absent(Some(Deref::Absent), Named::None));
    // A trait in scope whose functions don't name it.
    assert!(absent(Some(Deref::Absent), Named::Headed(Some(&["other"]))));
    // A trait in scope that declares it.
    assert!(!absent(
        Some(Deref::Absent),
        Named::Headed(Some(&["missing"]))
    ));
    // A trait in scope whose functions were never read whole.
    assert!(!absent(Some(Deref::Absent), Named::Headed(None)));
    // A trait in scope whose header was never read.
    assert!(!absent(Some(Deref::Absent), Named::Unheaded));
    // A type that derefs to a target the lookup can't read (#762).
    assert!(!absent(Some(Deref::Shared), Named::None));
    // A type whose own crate's impls weren't read whole.
    assert!(!absent(None, Named::None));
}

/// A trait in scope that declares the missed method gives it only when it
/// is implemented for the type (D1190). One with no type parameters may be
/// implemented only in the type's crate or its own, so when both lists are
/// read whole and lack the pair the name is E0599. One with type
/// parameters may be implemented in a third crate, which nothing reads
/// yet, so its miss is demanded (#2760).
#[cfg(feature = "rust-import")]
#[test]
fn a_trait_in_scope_that_no_crate_implements_for_the_type_gives_nothing() {
    use host::facade::Implementors;
    use host::type_def::implemented::{Deref, Implemented};
    const PAIR: [u8; 32] = [0x31; 32];
    const NAMED: [u8; 32] = [0x52; 32];
    /// The lookup's outcome: `true` for E0599, `false` for the miss.
    fn absent(own: Option<&[[u8; 32]]>, implementors: Option<Implementors>, generic: bool) -> bool {
        let mut builder = facade::Builder::new("imported", facade::Abi::new(1).unwrap()).unwrap();
        let mut allocation = host::TestImportAllocation::default();
        builder
            .imported_type(
                "Pair",
                host::type_def::import::Identity::new(PAIR),
                &[],
                Box::default(),
                Box::default(),
                host::type_def::Shape::Struct {
                    form: host::type_def::Form::Record,
                    constructor: Some(rawr_identity::Selector::Unavailable),
                    fields: Box::from([host::type_def::Field::new(
                        "left".into(),
                        type_ref::Type::builtin(type_ref::Builtin::I64),
                        rawr_identity::Selector::Unavailable,
                    )]),
                    constructible: true,
                    unsupported: None,
                    layout: None,
                    places: Default::default(),
                }
                .into(),
                &mut allocation,
            )
            .unwrap();
        if let Some(own) = own {
            builder.implemented("Pair", Implemented::new(own, Deref::Absent));
        }
        builder.imported_module("Named", &mut allocation).unwrap();
        let parameters = if generic {
            Box::from([crate::ImmutableString::from("M")])
        } else {
            Box::default()
        };
        let defaults = if generic {
            Box::from([None])
        } else {
            Box::default()
        };
        builder
            .trait_header(
                "Named",
                NAMED,
                parameters,
                defaults,
                None,
                None,
                Box::default(),
                Box::default(),
            )
            .unwrap()
            .trait_methods(Some(&[Box::from("missing")]))
            .trait_implementors(implementors);
        let (facade, _) = builder
            .finish_imported(Box::default(), &mut allocation)
            .unwrap();
        let mut engine = Engine::new();
        engine
            .register_host_facade(facade)
            .expect("the facade installs");
        let program = imported_program(
            &engine,
            "use imported::Pair; use imported::Named; let pair = Pair { left: 1 }; pair.missing()",
        );
        let error = symbolic_imported(&engine, program)
            .map(|_| ())
            .expect_err("the facade holds no `missing`")
            .into_error();
        let rawr_resolve::compile::Kind::Resolution(resolution) = error.kind() else {
            panic!("the miss or E0599: {error}");
        };
        let resolution = match resolution {
            rawr_resolve::Error::ImportedApplicationRequired {
                miss: Some(miss), ..
            } => &**miss,
            resolution => resolution,
        };
        match resolution {
            rawr_resolve::Error::UnknownMember { .. } => false,
            rawr_resolve::Error::InvalidHostOperation { reason, .. }
                if reason.contains("E0599") =>
            {
                true
            }
            _ => panic!("the miss or E0599: {error}"),
        }
    }
    let none = || Some(Implementors::new(&[], false));
    // Neither crate implements it, and no third crate can.
    assert!(absent(Some(&[]), none(), false));
    // The type's own crate implements it.
    assert!(!absent(Some(&[NAMED]), none(), false));
    // The trait's own crate implements it for the type.
    assert!(!absent(
        Some(&[]),
        Some(Implementors::new(&[PAIR], false)),
        false
    ));
    // The trait's crate implements it for a parameter, which may be the type.
    assert!(!absent(
        Some(&[]),
        Some(Implementors::new(&[], true)),
        false
    ));
    // The trait's crate's impls weren't read whole.
    assert!(!absent(Some(&[]), None, false));
    // The type's crate's impls weren't read whole.
    assert!(!absent(None, none(), false));
    // A third crate may implement a trait with type parameters (#2760).
    assert!(!absent(Some(&[]), none(), true));
}

/// A crate trait's associated type of a builtin type, written `<f64 as
/// Num>::Err`, is what the crate's impl header for `f64` gives (D1128.2).
/// With no impl header for `f64`, the declared output is the projection,
/// which the body's `i64` is not.
#[cfg(feature = "rust-import")]
#[test]
fn a_crate_traits_projection_of_a_builtin_type_is_its_impls_value() {
    for (implemented, expected) in [(true, true), (false, false)] {
        let mut builder = facade::Builder::new("imported", facade::Abi::new(1).unwrap()).unwrap();
        let identity = [0x41; 32];
        builder
            .trait_header(
                "Num",
                identity,
                Box::default(),
                Box::default(),
                None,
                None,
                Box::from(["Err".into()]),
                Box::default(),
            )
            .unwrap();
        if implemented {
            builder
                .impl_header(facade::ImplHeader::new(
                    Box::default(),
                    identity,
                    Box::default(),
                    type_ref::Type::builtin(type_ref::Builtin::F64),
                    Box::default(),
                    Box::default(),
                    Box::from([(
                        "Err".into(),
                        type_ref::Type::builtin(type_ref::Builtin::I64),
                    )]),
                    Box::default(),
                ))
                .unwrap();
        }
        let mut allocation = host::TestImportAllocation::default();
        let (facade, _) = builder
            .finish_imported(Box::default(), &mut allocation)
            .unwrap();
        let mut engine = Engine::new();
        engine
            .register_host_facade(facade)
            .expect("the facade installs");
        let program = imported_program(
            &engine,
            "fn parse() -> <f64 as imported::Num>::Err { 7 } parse()",
        );
        let found = symbolic_imported(&engine, program);
        assert_eq!(
            found.is_ok(),
            expected,
            "{:?}",
            found.err().map(|failure| failure.into_error().to_string())
        );
    }
}

/// A parameter's associated type through a crate trait's supertraits, as
/// rustc elaborates its bound: `S::Item` of `S: Core` with `trait Core:
/// Future + Sip` is `Sip`'s, and `<S as Future>::Output` is std's, as
/// sipper's `Core` gives them to iced's `Task::sip`.
#[cfg(feature = "rust-import")]
#[test]
fn a_crate_traits_supertrait_gives_a_parameters_associated_type() {
    let mut builder = facade::Builder::new("imported", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .trait_header(
            "Sip",
            [0x51; 32],
            Box::default(),
            Box::default(),
            None,
            None,
            Box::from(["Item".into()]),
            Box::default(),
        )
        .unwrap()
        .trait_header(
            "Core",
            [0x52; 32],
            Box::default(),
            Box::default(),
            None,
            None,
            Box::default(),
            Box::from(["core::future::Future".into(), "imported::Sip".into()]),
        )
        .unwrap();
    let mut allocation = host::TestImportAllocation::default();
    let (facade, _) = builder
        .finish_imported(Box::default(), &mut allocation)
        .unwrap();
    let mut engine = Engine::new();
    engine
        .register_host_facade(facade)
        .expect("the facade installs");
    for source in [
        "fn take<S: imported::Core>(sipper: S, f: impl Fn(S::Item)) -> i64 { 0 } 0",
        "fn take<S: imported::Core>(sipper: S, f: impl Fn(<S as std::future::Future>::Output)) \
         -> i64 { 0 } 0",
    ] {
        let program = imported_program(&engine, source);
        let found = symbolic_imported(&engine, program);
        assert!(
            found.is_ok(),
            "{source}: {:?}",
            found.err().map(|failure| failure.into_error().to_string())
        );
    }
}

/// iced's `Theme` implements a `Catalog` trait of each widget module,
/// each with a `fn default() -> Class` of its own, as text's in iced_core
/// and container's in iced_widget. `<Theme as Catalog>::default()` names
/// the member of the impl of the trait its path resolves to, at whichever
/// path of the type the impl's crate holds it, as rustc resolves the
/// path, never another trait's member of the name at the type the call
/// spells: the floor's binding of container's `default` called text's.
/// A trait no impl member is held for yet is asked for by the trait's
/// path (#2698).
#[cfg(feature = "rust-import")]
#[test]
fn a_qualified_trait_call_takes_the_written_traits_member() {
    let theme = host::type_def::import::Identity::new([0x61; 32]);
    let mut engine = Engine::new();
    for (root, owner, traits) in [
        (
            "shapes",
            "Theme",
            &[("text", [0x62; 32], Some((type_ref::Builtin::U32, 3_u8)))][..],
        ),
        (
            "widgets",
            "core::Theme",
            &[
                (
                    "container",
                    [0x63; 32],
                    Some((type_ref::Builtin::I64, 4_u8)),
                ),
                ("rule", [0x64; 32], None),
            ][..],
        ),
    ] {
        let mut builder = facade::Builder::new(root, facade::Abi::new(1).unwrap()).unwrap();
        if let Some((module, _)) = owner.rsplit_once("::") {
            builder.module(module).unwrap();
        }
        builder
            .imported_type(
                owner,
                theme,
                &[],
                Box::default(),
                Box::default(),
                Shared::new(host::type_def::Shape::Opaque),
                &mut host::TestImportAllocation::default(),
            )
            .unwrap();
        for (module, trait_identity, member) in traits {
            // A trait the program names is a module, as the facades
            // write it.
            builder.module(*module).unwrap();
            builder.module(format!("{module}::Catalog")).unwrap();
            builder
                .trait_header(
                    &format!("{module}::Catalog"),
                    *trait_identity,
                    Box::default(),
                    Box::default(),
                    None,
                    None,
                    Box::default(),
                    Box::default(),
                )
                .unwrap();
            let Some((output, id)) = member else {
                continue;
            };
            let mut default = signature::Builder::new();
            default.output(type_ref::Type::builtin(*output));
            builder
                .item(
                    item::Definition::associated_function(
                        format!("{owner}::default"),
                        default.finish(),
                    )
                    .unwrap()
                    .imported(rawr_identity::Selector::AssociatedFunction {
                        item: rawr_identity::Definition::authenticated([*id; 32]),
                    })
                    .implementing(Some(*trait_identity)),
                )
                .unwrap();
        }
        let (facade, _) = builder
            .finish_imported(Box::default(), &mut host::TestImportAllocation::default())
            .unwrap();
        engine
            .register_host_facade(facade)
            .expect("the facade installs");
    }
    let program = imported_program(
        &engine,
        "use widgets::container::Catalog; use shapes::Theme; \
         pub fn class() -> i64 { <Theme as Catalog>::default() }",
    );
    let uses = symbolic_imported(&engine, program)
        .unwrap_or_else(|failure| panic!("{}", failure.into_error()));
    let selectors = uses.iter().map(|used| &used.selector).collect::<Vec<_>>();
    assert!(
        selectors.contains(&&rawr_identity::Selector::AssociatedFunction {
            item: rawr_identity::Definition::authenticated([4; 32]),
        }),
        "{selectors:?}"
    );
    // Both impls in one crate give `default` at one path of the type with
    // the same inputs, which wait as a family: the written trait picks.
    let gallery = host::type_def::import::Identity::new([0x65; 32]);
    let mut builder = facade::Builder::new("gallery", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .imported_type(
            "Theme",
            gallery,
            &[],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Opaque),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    for (module, trait_identity, id) in [("text", [0x66; 32], 6_u8), ("container", [0x67; 32], 7)] {
        builder.module(module).unwrap();
        builder.module(format!("{module}::Catalog")).unwrap();
        builder
            .trait_header(
                &format!("{module}::Catalog"),
                trait_identity,
                Box::default(),
                Box::default(),
                None,
                None,
                Box::default(),
                Box::default(),
            )
            .unwrap();
        let mut default = signature::Builder::new();
        default.output(type_ref::Type::builtin(type_ref::Builtin::I64));
        builder
            .item(
                item::Definition::associated_function("Theme::default", default.finish())
                    .unwrap()
                    .imported(rawr_identity::Selector::AssociatedFunction {
                        item: rawr_identity::Definition::authenticated([id; 32]),
                    })
                    .implementing(Some(trait_identity)),
            )
            .unwrap();
    }
    let (facade, families) = builder
        .finish_imported(Box::default(), &mut host::TestImportAllocation::default())
        .unwrap();
    engine
        .register_host_facade(facade)
        .expect("the facade installs");
    engine
        .host_registry_mut()
        .link_imported([], families)
        .unwrap();
    let program = imported_program(
        &engine,
        "use gallery::container::Catalog; use gallery::Theme; \
         pub fn class() -> i64 { <Theme as Catalog>::default() }",
    );
    let uses = symbolic_imported(&engine, program)
        .unwrap_or_else(|failure| panic!("{}", failure.into_error()));
    let selectors = uses.iter().map(|used| &used.selector).collect::<Vec<_>>();
    let default = |id: u8| rawr_identity::Selector::AssociatedFunction {
        item: rawr_identity::Definition::authenticated([id; 32]),
    };
    assert!(selectors.contains(&&default(7)), "{selectors:?}");
    assert!(!selectors.contains(&&default(6)), "{selectors:?}");
    let program = imported_program(
        &engine,
        "use widgets::rule::Catalog; use shapes::Theme; \
         pub fn class() -> i64 { <Theme as Catalog>::default() }",
    );
    let error = symbolic_imported(&engine, program)
        .expect_err("no impl member of rule's Catalog is held")
        .into_error()
        .to_string();
    assert!(error.contains("widgets::rule::Catalog"), "{error}");
}

/// A crate trait's method called through a path that names the trait by
/// a module, `<Renderer<A, B> as core::Renderer>::fill_quad(renderer, ..)`,
/// as the floor's binding of iced's fallback renderer writes it where the
/// module's own `Renderer` is the struct: the impl's method on the first
/// argument, through the trait, where the call through the trait's last
/// segment was refused and the binding bound nothing (#2698).
#[cfg(feature = "rust-import")]
#[test]
fn a_crate_traits_method_through_a_module_path_is_called_on_its_receiver() {
    let painter = host::type_def::import::Identity::new([0x81; 32]);
    let paint = [0x82; 32];
    let mut builder = facade::Builder::new("widgets", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .imported_type(
            "Renderer",
            painter,
            &[],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Opaque),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    builder.module("core").unwrap();
    builder.module("core::Renderer").unwrap();
    builder
        .trait_header(
            "core::Renderer",
            paint,
            Box::default(),
            Box::default(),
            None,
            None,
            Box::default(),
            Box::default(),
        )
        .unwrap();
    let mut fill = signature::Builder::new();
    fill.parameter(type_ref::Type::builtin(type_ref::Builtin::I64));
    builder
        .item(
            item::Definition::method(
                "Renderer::fill_quad",
                receiver::Mode::Mutable,
                fill.finish(),
            )
            .unwrap()
            .imported(rawr_identity::Selector::Method {
                item: rawr_identity::Definition::authenticated([9; 32]),
                receiver: rawr_identity::ownership::Receiver::Mutable,
            })
            .implementing(Some(paint)),
        )
        .unwrap();
    let (facade, families) = builder
        .finish_imported(Box::default(), &mut host::TestImportAllocation::default())
        .unwrap();
    let mut engine = Engine::new();
    engine
        .register_host_facade(facade)
        .expect("the facade installs");
    engine
        .host_registry_mut()
        .link_imported([], families)
        .unwrap();
    let program = imported_program(
        &engine,
        "use widgets::core; use widgets::Renderer; \
         pub fn draw(renderer: &mut Renderer) { <Renderer as core::Renderer>::fill_quad(renderer, 3) }",
    );
    let uses = symbolic_imported(&engine, program)
        .unwrap_or_else(|failure| panic!("{}", failure.into_error()));
    assert!(
        uses.iter().any(|used| used.selector
            == rawr_identity::Selector::Method {
                item: rawr_identity::Definition::authenticated([9; 32]),
                receiver: rawr_identity::ownership::Receiver::Mutable,
            }),
        "{:?}",
        uses.iter().map(|used| &used.selector).collect::<Vec<_>>()
    );
}

/// A crate trait impl's member is taken at a type only where the impl's
/// where-clause holds, as rustc proves it before it selects the impl:
/// iced's fallback `impl<A: svg::Renderer> svg::Renderer for Renderer<A>`
/// gives `draw_svg` at a renderer whose `A` has an impl of `svg::Renderer`
/// and at none other, so the floor binds no `draw_svg` rustc refuses
/// where the configuration leaves svg out (D1159.1, #2698).
#[cfg(feature = "rust-import")]
#[test]
fn a_trait_member_is_taken_only_where_its_impls_where_clause_holds() {
    let renderer = host::type_def::import::Identity::new([0x91; 32]);
    let skia = host::type_def::import::Identity::new([0x92; 32]);
    let wgpu = host::type_def::import::Identity::new([0x93; 32]);
    let svg = [0x94; 32];
    let mut builder = facade::Builder::new("shell", facade::Abi::new(1).unwrap()).unwrap();
    for (path, identity, parameters) in [
        ("Renderer", renderer, Box::from(["A".into()])),
        ("Skia", skia, Box::default()),
        ("Wgpu", wgpu, Box::default()),
    ] {
        builder
            .imported_type(
                path,
                identity,
                &[],
                parameters,
                Box::default(),
                Shared::new(host::type_def::Shape::Opaque),
                &mut host::TestImportAllocation::default(),
            )
            .unwrap();
    }
    builder.module("svg").unwrap();
    builder.module("svg::Renderer").unwrap();
    builder
        .trait_header(
            "svg::Renderer",
            svg,
            Box::default(),
            Box::default(),
            None,
            None,
            Box::default(),
            Box::default(),
        )
        .unwrap();
    let a = type_ref::Type::parameter("A").unwrap();
    for (parameters, self_type, bounds) in [
        // `impl<A: svg::Renderer> svg::Renderer for Renderer<A>`.
        (
            Box::from(["A".into()]),
            type_ref::Type::imported(renderer, [a.clone()]),
            Box::from([facade::ImplBound::new(a.clone(), svg, Box::default())]),
        ),
        // `impl svg::Renderer for Skia`, and none for `Wgpu`.
        (
            Box::default(),
            type_ref::Type::imported(skia, []),
            Box::default(),
        ),
    ] {
        builder
            .impl_header(facade::ImplHeader::new(
                parameters,
                svg,
                Box::default(),
                self_type,
                bounds,
                Box::default(),
                Box::default(),
                Box::default(),
            ))
            .unwrap();
    }
    let mut draw = signature::Builder::new();
    draw.type_parameter("A", &[]).unwrap();
    builder
        .item(
            item::Definition::method("Renderer::draw_svg", receiver::Mode::Mutable, draw.finish())
                .unwrap()
                .imported(rawr_identity::Selector::Method {
                    item: rawr_identity::Definition::authenticated([10; 32]),
                    receiver: rawr_identity::ownership::Receiver::Mutable,
                })
                .implementing(Some(svg)),
        )
        .unwrap();
    let (facade, families) = builder
        .finish_imported(Box::default(), &mut host::TestImportAllocation::default())
        .unwrap();
    let mut engine = Engine::new();
    engine
        .register_host_facade(facade)
        .expect("the facade installs");
    engine
        .host_registry_mut()
        .link_imported([], families)
        .unwrap();
    let call = |backend: &str| {
        format!(
            "use shell::svg; use shell::{{Renderer, {backend}}}; \
             pub fn draw(renderer: &mut Renderer<{backend}>) {{ \
             <Renderer<{backend}> as svg::Renderer>::draw_svg(renderer) }}"
        )
    };
    let held = symbolic_imported(&engine, imported_program(&engine, &call("Skia")));
    assert!(
        held.is_ok(),
        "{:?}",
        held.err().map(|failure| failure.into_error().to_string())
    );
    let error = symbolic_imported(&engine, imported_program(&engine, &call("Wgpu")))
        .expect_err("no impl of svg::Renderer holds for Wgpu")
        .into_error()
        .to_string();
    assert!(error.contains("where-clause"), "{error}");
}

#[cfg(feature = "rust-import")]
#[test]
fn imported_structure_and_receiver_failures_keep_rawr_positions() {
    for (source, expected) in [
            (
                "use imported::Pair; let pair = Pair { left: 1, flag: true }; pair.missing",
                "Pair::missing",
            ),
            (
                "use imported::Pair; let pair = Pair { left: 1, flag: true }; pair.mutable()",
                "as mutable",
            ),
            (
                "use imported::Pair; let pair = Pair { left: 1, flag: true }; pair.owned(); pair.shared()",
                "moved value",
            ),
        ] {
            let mut engine = Engine::new();
            engine
                .register_host_facade(imported_facade())
                .expect("symbolic imported facade installs");
            let program = imported_program(&engine, source);
            let failure = symbolic_imported(&engine, program)
                .expect_err("invalid imported use is rejected");
            let error = failure.into_error();

            assert!(!error.position().is_none(), "{source}");
            assert!(error.to_string().contains(expected), "{error}");
        }
}

#[cfg(feature = "rust-import")]
#[test]
fn imported_ownership_consumes_exactly_non_copy_values() {
    for source in [
            "use imported::{Pair, take_pair}; let pair = Pair { left: 1, flag: true }; take_pair(pair); take_pair(pair)",
            "use imported::Pair; let first = Pair { left: 1, flag: true }; let second = Pair { left: 2, flag: false }; first.combine(second); first.combine(second)",
            "use imported::{Holder, Pair}; let pair = Pair { left: 1, flag: true }; let holder = Holder { pair }; pair.shared()",
            "use imported::{Holder, Pair}; let pair = Pair { left: 1, flag: true }; let holder = Holder { pair }; holder.pair; holder.pair",
            "use imported::Pair; let first = Pair { left: 1, flag: true }; let second = first; first.shared()",
            "use imported::Pair; let mut destination = Pair { left: 1, flag: true }; let source = Pair { left: 2, flag: false }; destination = source; source.shared()",
            "use imported::Pair; let pair = Pair { left: 1, flag: true }; let moved = if true { pair } else { Pair { left: 2, flag: false } }; pair.shared()",
        ] {
            let mut engine = Engine::new();
            engine
                .register_host_facade(imported_facade())
                .expect("symbolic imported facade installs");
            let program = imported_program(&engine, source);
            let failure = symbolic_imported(&engine, program)
                .expect_err("a non-Copy imported value cannot be consumed twice");
            let error = failure.into_error();
            assert!(!error.position().is_none(), "{source}");
            assert!(error.to_string().contains("moved value"), "{error}");
        }

    for source in [
            "use imported::Pair; let pair = Pair { left: 1, flag: true }; pair.left; pair.shared(); pair.shared()",
            "use imported::Pair; let mut pair = Pair { left: 1, flag: true }; pair.mutable(); pair.mutable()",
            "use imported::{CopyPair, take_copy}; let copy = CopyPair { value: 1 }; take_copy(copy); take_copy(copy); copy.owned_copy(); copy.owned_copy()",
            "use imported::Pair; let mut destination = Pair { left: 1, flag: true }; let source = Pair { left: 2, flag: false }; destination = source; destination.shared()",
            "use imported::CopyPair; let first = CopyPair { value: 1 }; let second = first; first.value + second.value",
        ] {
            let mut engine = Engine::new();
            engine
                .register_host_facade(imported_facade())
                .expect("symbolic imported facade installs");
            let program = imported_program(&engine, source);
            symbolic_imported(&engine, program)
                .unwrap_or_else(|failure| panic!("exact imported ownership: {}", failure.into_error()));
        }
}

#[cfg(feature = "rust-import")]
#[test]
fn derived_debug_takes_an_imported_field_whose_type_implements_debug() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(imported_facade())
        .expect("symbolic imported facade installs");
    let program = imported_program(
            &engine,
            "use imported::CopyPair; #[derive(Debug)] struct Panel { pair: CopyPair } let panel = Panel { pair: CopyPair { value: 1 } }; format!(\"{panel:?} {:?}\", panel.pair)",
        );
    symbolic_imported(&engine, program)
        .unwrap_or_else(|failure| panic!("imported Debug field: {}", failure.into_error()));

    let Err(error) = rawr_resolve::resolve(
        engine
            .parse_unit("use imported::Pair; #[derive(Debug)] struct Panel { pair: Pair } 0")
            .expect("imported fixture parses"),
        engine.host_registry(),
    ) else {
        panic!("an imported type without Debug");
    };
    assert!(
        matches!(&error, rawr_resolve::Error::InvalidDerive { capability, .. } if capability.as_str() == "Debug"),
        "{error:?}"
    );
}

#[cfg(feature = "rust-import")]
#[test]
fn an_imported_type_is_send_as_an_iced_message_needs() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(imported_facade())
        .expect("symbolic imported facade installs");
    for path in ["imported::Choice", "imported::Pair"] {
        let Some(host::Entry::Type(definition)) = engine.host_registry().entry(path) else {
            panic!("{path} is an imported type");
        };
        for capability in [
            rawr_runtime::capability::Kind::Send,
            rawr_runtime::capability::Kind::Static,
        ] {
            assert!(
                definition.capabilities().contains(capability),
                "{path} {capability:?}"
            );
        }
    }
}

#[cfg(feature = "rust-import")]
#[test]
fn derived_clone_takes_an_imported_field_whose_type_implements_clone() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(imported_facade())
        .expect("symbolic imported facade installs");
    rawr_resolve::resolve(
        engine
            .parse_unit(
                "use imported::Choice; #[derive(Clone)] enum Message { Picked(Choice) } \
                     fn again(message: &Message) -> Message { message.clone() } 0",
            )
            .expect("imported fixture parses"),
        engine.host_registry(),
    )
    .unwrap_or_else(|error| panic!("imported Clone field: {error:?}"));

    let Err(error) = rawr_resolve::resolve(
        engine
            .parse_unit("use imported::Pair; #[derive(Clone)] struct Panel { pair: Pair } 0")
            .expect("imported fixture parses"),
        engine.host_registry(),
    ) else {
        panic!("an imported type without Clone");
    };
    assert!(
        matches!(&error, rawr_resolve::Error::InvalidDerive { capability, .. } if capability.as_str() == "Clone"),
        "{error:?}"
    );
}

#[test]
fn inference_transactions_replay_winners_without_leaking_nested_changes() {
    let mut inference = Inference::default();
    let Ty::Infer(stable) = inference.fresh() else {
        panic!("fresh inference type must carry its binding id");
    };
    inference.bind(stable, Ty::Int(super::Int::I64));

    let candidate = inference.checkpoint();
    let fresh = inference.fresh();
    let Ty::Infer(fresh_id) = fresh else {
        panic!("fresh inference type must carry its binding id");
    };
    inference.bind(fresh_id, Ty::Bool);
    let patch = inference.patch(candidate);
    inference.rollback(candidate);

    assert_eq!(inference.next, 1);
    assert_eq!(
        inference.resolve(&Ty::Infer(stable)),
        Ty::Int(super::Int::I64)
    );
    assert_eq!(inference.resolve(&fresh), fresh);

    let statement = inference.checkpoint();
    inference.apply(patch);
    let nested = inference.checkpoint();
    inference.bind(stable, Ty::String);
    inference.commit(nested);
    assert_eq!(inference.resolve(&Ty::Infer(stable)), Ty::String);
    assert_eq!(inference.resolve(&fresh), Ty::Bool);
    inference.rollback(statement);

    assert_eq!(inference.next, 1);
    assert_eq!(
        inference.resolve(&Ty::Infer(stable)),
        Ty::Int(super::Int::I64)
    );
    assert_eq!(inference.resolve(&fresh), fresh);
    assert!(inference.journal.is_empty());
}

#[test]
fn usage_metadata_perturbs_exact_proofs_and_rejects_unsafe_elision() {
    let ordinary = usage_facade(false, false, false).unwrap();
    let required = usage_facade(true, false, false).unwrap();
    assert_ne!(ordinary.fingerprint(), required.fingerprint());

    let discardable = usage_facade(true, true, false).unwrap();
    assert_ne!(required.fingerprint(), discardable.fingerprint());

    let elidable = usage_facade(true, true, true).unwrap();
    assert_ne!(discardable.fingerprint(), elidable.fingerprint());

    assert!(matches!(
        usage_facade(true, false, true),
        Err(host::Error::InvalidElidableSignature { .. })
    ));

    let mut receiver = usage_builder(true);
    receiver
        .item(
            item::Definition::method(
                "Value::produce",
                receiver::Mode::Owned,
                value_signature().finish(),
            )
            .unwrap()
            .discardable()
            .elidable(),
        )
        .unwrap();
    assert!(matches!(
        receiver.finish(),
        Err(host::Error::InvalidElidableSignature { .. })
    ));

    let mut parameter = usage_builder(true);
    let mut definition = value_signature();
    definition.parameter(type_ref::Type::builtin(type_ref::Builtin::I64));
    parameter
        .item(
            item::Definition::function("produce", definition.finish())
                .unwrap()
                .discardable()
                .elidable(),
        )
        .unwrap();
    assert!(matches!(
        parameter.finish(),
        Err(host::Error::InvalidElidableSignature { .. })
    ));
}

#[test]
fn recursive_member_schema_changes_invalidate_retained_values() {
    let engine = Engine::new();
    let old = rawr_resolve::resolve(
            engine
                .parse_unit(
                    "#[derive(Default)] struct Inner { value: i64 } #[derive(Default)] struct Outer { inner: Inner }",
                )
                .unwrap(),
            &host::Registry::new(),
        )
        .unwrap();
    let new = rawr_resolve::resolve(
            engine
                .parse_unit(
                    "#[derive(Default)] struct Inner { value: bool } #[derive(Default)] struct Outer { inner: Inner }",
                )
                .unwrap(),
            &host::Registry::new(),
        )
        .unwrap();
    let old_generation = rawr_runtime::program::GenerationId::issue();
    let new_generation = rawr_runtime::program::GenerationId::issue();
    let old_runtime = rawr_resolve::model::new(old_generation, &old);
    let new_runtime = rawr_resolve::model::new(new_generation, &new);
    let old_models = Models::new(
        &old,
        &Default::default(),
        old_runtime,
        Shared::new(host::Registry::new()),
        &Engine::new_raw(),
    );
    let new_models = Models::new(
        &new,
        &Default::default(),
        new_runtime,
        Shared::new(host::Registry::new()),
        &Engine::new_raw(),
    );
    let old_outer = old_models.get("Outer").unwrap();
    let new_outer = new_models.get("Outer").unwrap();
    let retained = default_value(old_outer, &old_models, &mut Vec::new()).unwrap();

    assert_eq!(
        old_outer.definition().schema(),
        new_outer.definition().schema()
    );
    assert!(!matches_runtime_model(&retained, new_outer, &new_models));
}

fn usage_facade(
    required: bool,
    discardable: bool,
    elidable: bool,
) -> Result<facade::Definition, host::Error> {
    let mut builder = usage_builder(required);
    let mut definition = item::Definition::function("produce", value_signature().finish())?;
    if discardable {
        definition = definition.discardable();
    }
    if elidable {
        definition = definition.elidable();
    }
    builder.item(definition)?;
    builder.finish()
}

#[cfg(feature = "rust-import")]
fn imported_alias_facade(alias_first: bool) -> facade::Definition {
    let mut builder = facade::Builder::new("aliases", facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = host::TestImportAllocation::default();
    let identity = host::type_def::import::Identity::new([0x41; 32]);
    let shape: Shared<host::type_def::Shape> = host::type_def::Shape::Struct {
        form: host::type_def::Form::Record,
        constructor: Some(rawr_identity::Selector::Unavailable),
        fields: Box::from([host::type_def::Field::new(
            "value".into(),
            type_ref::Type::builtin(type_ref::Builtin::I64),
            rawr_identity::Selector::Unavailable,
        )]),
        constructible: true,
        unsupported: None,
        layout: None,
        places: Default::default(),
    }
    .into();
    let aliases = if alias_first {
        ["Second", "First"]
    } else {
        ["First", "Second"]
    };
    for alias in aliases {
        builder
            .imported_type(
                alias,
                identity,
                &[],
                Box::default(),
                Box::default(),
                shape.clone(),
                &mut allocation,
            )
            .unwrap();
        let mut signature = signature::Builder::new();
        signature.output(type_ref::Type::imported(identity, []));
        builder
            .item(
                item::Definition::method(
                    format!("{alias}::recursive"),
                    receiver::Mode::Shared,
                    signature.finish(),
                )
                .unwrap()
                .imported(rawr_identity::Selector::Unavailable),
            )
            .unwrap();
    }
    let mut make = signature::Builder::new();
    make.output(type_ref::Type::imported(identity, []));
    builder
        .item(
            item::Definition::function("make", make.finish())
                .unwrap()
                .imported(rawr_identity::Selector::Unavailable),
        )
        .unwrap();
    builder.finish().unwrap()
}

fn usage_builder(required: bool) -> facade::Builder {
    let mut builder = facade::Builder::new("usage", facade::Abi::new(1).unwrap()).unwrap();
    if required {
        builder
            .required_type::<RequiredValue>("Value", &[], &[])
            .unwrap();
    } else {
        builder.type_::<RequiredValue>("Value", &[], &[]).unwrap();
    }
    builder
}

fn value_signature() -> signature::Builder {
    let mut signature = signature::Builder::new();
    signature.output(type_ref::Type::registered("Value").unwrap());
    signature
}

/// A facade of three crate enums of `Pressed(i64)`: `Event` has that one
/// variant, `Sealed` too but is `#[non_exhaustive]`, and `Key` has a
/// `Released` beside it.
#[cfg(feature = "rust-import")]
fn variant_facade() -> facade::Definition {
    let mut builder = facade::Builder::new("keys", facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = host::TestImportAllocation::default();
    let variant = |index: u32, name: &str, fields: Box<[host::type_def::Field]>| {
        let form = if fields.is_empty() {
            rawr_identity::Form::Unit
        } else {
            rawr_identity::Form::Tuple { arity: 1 }
        };
        host::type_def::Variant::new(
            name.into(),
            fields,
            true,
            rawr_identity::Selector::EnumVariant {
                index,
                name: name.into(),
                form,
            },
        )
    };
    let pressed = || {
        variant(
            0,
            "Pressed",
            Box::from([host::type_def::Field::new(
                "0".into(),
                type_ref::Type::builtin(type_ref::Builtin::I64),
                rawr_identity::Selector::Unavailable,
            )]),
        )
    };
    for (name, identity, variants, non_exhaustive) in [
        ("Event", 0x51, vec![pressed()], false),
        ("Sealed", 0x52, vec![pressed()], true),
        (
            "Key",
            0x53,
            vec![pressed(), variant(1, "Released", Box::default())],
            false,
        ),
    ] {
        builder
            .imported_type(
                name,
                host::type_def::import::Identity::new([identity; 32]),
                &[rawr_runtime::capability::Kind::Clone],
                Box::default(),
                Box::default(),
                host::type_def::Shape::Enum {
                    variants: variants.into_boxed_slice(),
                    non_exhaustive,
                }
                .into(),
                &mut allocation,
            )
            .unwrap();
    }
    builder.finish().unwrap()
}

/// `let Event::Pressed(label) = event;` on a crate enum of that one
/// variant is irrefutable, as rustc has it (#1681). A pattern that misses
/// some of its field's values, a `#[non_exhaustive]` enum, and an enum
/// with another variant are E0005, with rustc's witnesses.
#[cfg(feature = "rust-import")]
#[test]
fn a_let_on_a_crate_enums_only_variant_is_irrefutable() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(variant_facade())
        .expect("variant facade installs");
    let lowered = |ty: &str, pattern: &str| {
        let source = format!(
            "fn take(value: keys::{ty}) -> i64 {{\n    \
             let keys::{ty}::{pattern} = value;\n    0\n}}\n0\n"
        );
        let program = imported_program(&engine, &source);
        symbolic_imported(&engine, program).map_err(|failure| failure.into_error())
    };
    for pattern in ["Pressed(label)", "Pressed(_)", "Pressed(..)"] {
        lowered("Event", pattern).unwrap_or_else(|error| panic!("{pattern}: {error}"));
    }
    for (ty, pattern, expected) in [
        (
            "Event",
            "Pressed(0)",
            &[
                "Event::Pressed(i64::MIN..=-1_i64)",
                "Event::Pressed(1_i64..=i64::MAX)",
            ][..],
        ),
        ("Sealed", "Pressed(label)", &["_"][..]),
        ("Key", "Pressed(label)", &["Key::Released"][..]),
    ] {
        let error = lowered(ty, pattern).expect_err("the pattern misses some values");
        let rawr_resolve::compile::Kind::Resolution(rawr_resolve::Error::Refutable {
            witnesses,
            ..
        }) = error.kind()
        else {
            panic!("{ty}::{pattern}: {error}");
        };
        let witnesses = witnesses.iter().map(|w| w.as_str()).collect::<Vec<_>>();
        assert_eq!(witnesses, expected, "{ty}::{pattern}");
    }
}

/// A `match` on a `#[non_exhaustive]` crate enum covers it only with an
/// arm that matches anything, as rustc has it outside the enum's crate:
/// E0004 with `_`, or `&_` through a reference.
#[cfg(feature = "rust-import")]
#[test]
fn a_match_on_a_non_exhaustive_crate_enum_needs_a_wildcard() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(variant_facade())
        .expect("variant facade installs");
    let lowered = |parameter: &str, arms: &str| {
        let source = format!(
            "fn take(value: {parameter}) -> i64 {{\n    match value {{\n        \
             {arms}\n    }}\n}}\n0\n"
        );
        let program = imported_program(&engine, &source);
        symbolic_imported(&engine, program).map_err(|failure| failure.into_error())
    };
    for (parameter, arms) in [
        (
            "keys::Sealed",
            "keys::Sealed::Pressed(label) => label,\n        _ => 0,",
        ),
        (
            "keys::Key",
            "keys::Key::Pressed(label) => label,\n        keys::Key::Released => 0,",
        ),
        ("keys::Event", "keys::Event::Pressed(label) => label,"),
    ] {
        lowered(parameter, arms).unwrap_or_else(|error| panic!("{parameter}: {error}"));
    }
    for (parameter, arms, expected) in [
        (
            "keys::Sealed",
            "keys::Sealed::Pressed(label) => label,",
            "_",
        ),
        (
            "&keys::Sealed",
            "keys::Sealed::Pressed(label) => *label,",
            "&_",
        ),
    ] {
        let error = lowered(parameter, arms).expect_err("no arm matches anything");
        let rawr_resolve::compile::Kind::Resolution(rawr_resolve::Error::NonExhaustive {
            witnesses,
            ..
        }) = error.kind()
        else {
            panic!("{parameter}: {error}");
        };
        let witnesses = witnesses.iter().map(|w| w.as_str()).collect::<Vec<_>>();
        assert_eq!(witnesses, [expected], "{parameter}");
    }
}

#[cfg(feature = "rust-import")]
#[test]
fn an_or_pattern_over_crate_variants_below_a_program_variant_binds_no_names() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(imported_facade())
        .expect("symbolic imported facade installs");
    let lowered = |alternatives: &str| {
        let source = format!(
            "use imported::Choice;\nenum Message {{ Picked(usize, Choice), Other }}\n\
             fn pick(message: Message) -> i64 {{\n    match message {{\n        \
             {alternatives} => 1,\n        _ => 0,\n    }}\n}}\n0\n"
        );
        let program = imported_program(&engine, &source);
        symbolic_imported(&engine, program).map_err(|failure| failure.into_error())
    };
    // Neither alternative binds a name, as elevato's
    // `Message::Floor(_, floor::Message::UpButtonPressed) | ...` binds none.
    for alternatives in [
        "Message::Picked(_, imported::Choice::Empty) \
         | Message::Picked(_, imported::Choice::Count(_))",
        "Message::Picked(n, imported::Choice::Empty) \
         | Message::Picked(n, imported::Choice::Count(_)) if n > 0",
    ] {
        lowered(alternatives).unwrap_or_else(|error| panic!("{alternatives}: {error}"));
    }
    // A name the crate part of one alternative binds and another's does not.
    let error = lowered(
        "Message::Picked(_, imported::Choice::Count(n)) \
         | Message::Picked(_, imported::Choice::Empty)",
    )
    .expect_err("one alternative binds `n`");
    assert!(
        matches!(
            error.kind(),
            rawr_resolve::compile::Kind::Resolution(rawr_resolve::Error::UnboundAlternative { name, .. })
                if name.as_str() == "n"
        ),
        "{error}"
    );
}

/// An or-pattern whose alternatives differ beside the crate values they
/// test, as iced_widget's combo_box matches `(named_key, shift)` with
/// `(key::Named::ArrowUp, _) | (key::Named::Tab, true)`, tests the whole
/// value at its site, each alternative's crate and program parts
/// together; one that binds a name is refused yet.
#[cfg(feature = "rust-import")]
#[test]
fn an_or_pattern_whose_alternatives_differ_beside_crate_values_tests_them_together() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(imported_facade())
        .expect("symbolic imported facade installs");
    let lowered = |alternatives: &str| {
        let source = format!(
            "use imported::Choice;\n\
             fn pick(choice: Choice, shifted: bool) -> i64 {{\n    \
             match (choice, shifted) {{\n        {alternatives} => 1,\n        \
             _ => 0,\n    }}\n}}\n0\n"
        );
        let program = imported_program(&engine, &source);
        symbolic_imported(&engine, program).map_err(|failure| failure.into_error())
    };
    lowered("(imported::Choice::Empty, _) | (imported::Choice::Count(_), true)")
        .unwrap_or_else(|error| panic!("{error}"));
    let error = lowered("(imported::Choice::Count(n), _) | (imported::Choice::Count(n), true)")
        .expect_err("a name the alternatives bind is refused yet");
    assert!(error.to_string().contains("binds names"), "{error}");
}

/// A crate's `&mut self` method on a place below a `&mut` binding not
/// declared `mut` reaches it through the reference, in a closure too, as
/// iced_widget's combo_box calls `internal.editor.input.overwrite("")` in
/// the closure it gives `Menu::new`, after `let internal =
/// tree.state.downcast_mut::<Internal<..>>()`.
#[cfg(feature = "rust-import")]
#[test]
fn a_crate_mut_method_below_a_mut_binding_in_a_closure_reaches_it_through_the_reference() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(imported_facade())
        .expect("symbolic imported facade installs");
    // `State::downcast_mut::<T>(&mut self) -> &mut T`, as iced_core's
    // `tree::State` has it.
    let mut builder = facade::Builder::new("tree", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .imported_type(
            "State",
            host::type_def::import::Identity::new([0x91; 32]),
            &[],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Opaque),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    let mut downcast = signature::Builder::new();
    downcast.type_parameter("T", &[]).unwrap();
    downcast.output(type_ref::Type::reference(
        true,
        type_ref::Type::parameter("T").unwrap(),
    ));
    builder
        .item(
            item::Definition::method(
                "State::downcast_mut",
                receiver::Mode::Mutable,
                downcast.finish(),
            )
            .unwrap()
            .imported(rawr_identity::Selector::Unavailable),
        )
        .unwrap();
    engine
        .register_host_facade(builder.finish().unwrap())
        .expect("tree facade installs");
    let source = "use imported::Pair;\nuse tree::State;\nstruct Holder { pair: Pair }\n\
                  fn bump(state: &mut State) {\n    \
                  let held = state.downcast_mut::<Holder>();\n    \
                  let mut touch = || {\n        held.pair.mutable();\n    };\n    \
                  touch();\n}\n0\n";
    let program = imported_program(&engine, source);
    symbolic_imported(&engine, program)
        .unwrap_or_else(|failure| panic!("{}", failure.into_error()));
}

/// A `&mut` into a program value that native storage holds, as iced_widget's
/// combo_box stores `&mut internal.hovered_option` in the `Menu` it gives
/// iced, and captures `internal` in the closure beside it, after `let
/// internal = tree.state.downcast_mut::<Internal<..>>()` whose guard lends
/// it: `internal` holds the reference rooted at the holder's handle, so the
/// stored borrow and the capture reach the value from it (D1199.4), where
/// rawr refused "storing a `&mut` borrow of this place in a value".
#[cfg(feature = "rust-import")]
#[test]
fn a_borrow_below_a_guard_of_a_program_value_is_stored_and_captured() {
    let mut engine = Engine::new();
    engine
        .register_host_facade(imported_facade())
        .expect("symbolic imported facade installs");
    // `State::downcast_mut::<T>(&mut self) -> &mut T`, the guard a lent
    // `&mut T` is, as iced_core's `tree::State` has it.
    let mut builder = facade::Builder::new("tree", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .imported_type(
            "State",
            host::type_def::import::Identity::new([0x92; 32]),
            &[],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Opaque),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    let mut downcast = signature::Builder::new();
    downcast.type_parameter("T", &[]).unwrap();
    downcast.output(type_ref::Type::parameter("T").unwrap());
    builder
        .item(
            item::Definition::method(
                "State::downcast_mut",
                receiver::Mode::Mutable,
                downcast.finish(),
            )
            .unwrap()
            .imported(rawr_identity::Selector::Unavailable)
            .guarded(Some(item::Guard::Mutable)),
        )
        .unwrap();
    engine
        .register_host_facade(builder.finish().unwrap())
        .expect("tree facade installs");
    let source = "use tree::State;\n\
                  struct Internal { hovered: Option<usize>, selected: Option<usize> }\n\
                  struct Menu<'a> {\n    hovered: &'a mut Option<usize>,\n    \
                  on_selected: Box<dyn FnMut(usize) + 'a>,\n}\n\
                  fn menu(state: &mut State) -> Menu<'_> {\n    \
                  let internal = state.downcast_mut::<Internal>();\n    \
                  Menu {\n        hovered: &mut internal.hovered,\n        \
                  on_selected: Box::new(|option| {\n            \
                  internal.selected = Some(option);\n        }),\n    }\n}\n0\n";
    let program = imported_program(&engine, source);
    symbolic_imported(&engine, program)
        .unwrap_or_else(|failure| panic!("{}", failure.into_error()));
}

/// A turbofish on a native method names its declared parameters and none
/// an argument's `impl Trait` declares, as iced_widget's
/// `state.tree.diff::<_, _, Renderer>(&mut list)` names three of iced_core's
/// `Tree::diff<Message, Theme, Renderer>(&mut self, new: &mut impl
/// Widget<..>)`, where rawr counted four.
#[cfg(feature = "rust-import")]
#[test]
fn a_turbofish_names_no_parameter_of_an_arguments_impl_trait() {
    use rawr_import_vocabulary::classify::representability::signature::argument_impl_name;
    let mut engine = Engine::new();
    let mut builder = facade::Builder::new("tree", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .imported_type(
            "State",
            host::type_def::import::Identity::new([0x93; 32]),
            &[],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Opaque),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    let impl_trait = argument_impl_name(0);
    let mut diff = signature::Builder::new();
    diff.type_parameter("Message", &[]).unwrap();
    diff.type_parameter(&*impl_trait, &[]).unwrap();
    diff.parameter(type_ref::Type::parameter(&*impl_trait).unwrap());
    builder
        .item(
            item::Definition::method("State::diff", receiver::Mode::Mutable, diff.finish())
                .unwrap()
                .imported(rawr_identity::Selector::Unavailable),
        )
        .unwrap();
    engine
        .register_host_facade(builder.finish().unwrap())
        .expect("tree facade installs");
    let source = "use tree::State;\n\
                  fn diffed(state: &mut State) {\n    state.diff::<u8>(3_i64);\n}\n0\n";
    let program = imported_program(&engine, source);
    symbolic_imported(&engine, program)
        .unwrap_or_else(|failure| panic!("{}", failure.into_error()));
}

/// A body's text keeps each of its characters at its line and column, its
/// lines before it newlines alone and nothing after its last line, so a
/// source's bodies' texts are as long as the bodies, not as the source
/// once each (#1850).
#[test]
fn a_span_s_text_is_the_span_at_its_places_and_no_more() {
    let source = "fn a() {\n    1\n}\n\nfn b() { 2 }\nfn c() {}\n";
    let start = rawr_runtime::Position::new(5, 8);
    let end = rawr_runtime::Position::new(5, 13);
    let text = super::source_span(source, rawr_runtime::Span::new(start, end));
    assert_eq!(text, "\n\n\n\n       { 2 }");
}

/// What `lent_memory` and `store_referent` do with a loan of a native
/// value on each side.
mod loans {
    use rawr_runtime::scope::{self, Fixed, Lent, Nonce, Owned, Writes};
    use rawr_runtime::{Dynamic, RawrResult, RawrResultOf};

    use crate::op::{lent_memory, store_referent};

    struct Number;

    impl Owned for Number {
        type Value = i64;
        type Proof = ();

        fn take(value: Dynamic) -> RawrResultOf<(i64, ())> {
            Ok((value.as_int().expect("a number"), ()))
        }

        fn give(value: i64, (): ()) -> RawrResult {
            Ok(Dynamic::from_int(value))
        }
    }

    static WRITES: Writes = Writes::of::<Number>();
    static MUTABLE: u8 = 0;

    fn loan(nonce: Nonce) -> Dynamic {
        Dynamic::from(Lent::new(nonce, "i64", Some(&MUTABLE), None).with_writes(&WRITES))
    }

    #[test]
    fn a_store_and_a_swap_reach_a_loan_on_either_side() {
        let (mut one, mut two) = (1, 2);
        let mut local = Dynamic::from_int(3);
        scope::lend::<Fixed<i64>, _>(&mut one, |first| {
            scope::lend::<Fixed<i64>, _>(&mut two, |second| {
                let (mut first, mut second) = (loan(first), loan(second));
                store_referent(&mut first, Dynamic::from_int(10), false).unwrap();
                // Both sides: 2 and 10.
                let both = lent_memory(&mut first, &mut second, true).unwrap();
                assert!(both.is_some_and(|both| both.is_unit()));
                // The second side: the local takes 10, the loan 3.
                let old = lent_memory(&mut local, &mut second, true).unwrap();
                assert!(old.is_some_and(|old| old.is_unit()));
                // The first side: the old value is the other's to take.
                let old = lent_memory(&mut first, &mut Dynamic::from_int(4), true).unwrap();
                assert_eq!(old.unwrap().as_int(), Ok(2));
                assert!(first.is::<Lent>() && second.is::<Lent>());
            });
        });
        assert_eq!((one, two, local.as_int()), (4, 3, Ok(10)));
    }

    /// A call gives back the `&mut` it took, as another loan of the value
    /// or of one that overlaps it, and nothing is read or written, as
    /// iced_core's `layout::positioned` gets its `child` back.
    #[test]
    fn a_loan_a_call_gives_back_stores_nothing() {
        let (mut one, mut two) = (1, 2);
        scope::lend::<Fixed<i64>, _>(&mut one, |first| {
            scope::lend::<Fixed<i64>, _>(&mut two, |second| {
                let mut held = loan(first);
                store_referent(&mut held, loan(second), true).unwrap();
                assert_eq!(scope::lent(&held).unwrap().nonce(), first);
            });
        });
        assert_eq!((one, two), (1, 2));
    }
}
