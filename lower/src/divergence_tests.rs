//! Programs where rawr once answered differently from rustc. Each one
//! rawr runs prints what rustc's build of it prints, and each one it
//! refuses is refused with rustc's code and message.

use rawr_runtime::Engine;

fn crate_facade() -> rawr_runtime::host::facade::Definition {
    use rawr_identity::{Form, Selector};
    use rawr_runtime::host::{facade, type_def, type_ref};
    let mut builder = facade::Builder::new("crt", facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = rawr_runtime::host::TestImportAllocation::default();
    let field = |name: &str, ty: type_ref::Type| {
        type_def::Field::new(name.into(), ty, Selector::Unavailable)
    };
    let variant = |index: u32, name: &str, fields: Vec<type_def::Field>| {
        let form = if fields.is_empty() {
            Form::Unit
        } else {
            Form::Tuple { arity: 1 }
        };
        type_def::Variant::new(
            name.into(),
            fields.into_boxed_slice(),
            true,
            Selector::EnumVariant {
                index,
                name: name.into(),
                form,
            },
        )
    };
    let variants = vec![
        variant(
            0,
            "On",
            vec![field("0", type_ref::Type::builtin(type_ref::Builtin::Bool))],
        ),
        variant(
            1,
            "Level",
            vec![field("0", type_ref::Type::builtin(type_ref::Builtin::I64))],
        ),
        variant(2, "Off", Vec::new()),
    ];
    builder
        .imported_type(
            "Flag",
            type_def::import::Identity::new([0x61; 32]),
            &[rawr_runtime::capability::Kind::Clone],
            Box::default(),
            Box::default(),
            type_def::Shape::Enum {
                variants: variants.into_boxed_slice(),
                non_exhaustive: false,
            }
            .into(),
            &mut allocation,
        )
        .unwrap();
    builder
        .imported_type(
            "Slot",
            type_def::import::Identity::new([0x62; 32]),
            &[rawr_runtime::capability::Kind::Clone],
            Box::default(),
            Box::default(),
            type_def::Shape::Struct {
                form: type_def::Form::Record,
                constructor: Some(Selector::Unavailable),
                fields: Box::from([
                    field(
                        "a",
                        type_ref::Type::option(type_ref::Type::builtin(type_ref::Builtin::I64)),
                    ),
                    field("b", type_ref::Type::builtin(type_ref::Builtin::Bool)),
                ]),
                constructible: true,
                unsupported: None,
                layout: None,
                places: Default::default(),
            }
            .into(),
            &mut allocation,
        )
        .unwrap();
    builder.finish().unwrap()
}

fn crate_lowered(source: &str) -> String {
    use rawr_runtime::diagnostic::{render, Source};
    let mut engine = Engine::new();
    engine.register_host_facade(crate_facade()).unwrap();
    let program = rawr_resolve::resolve(
        engine.parse_unit(source).expect("the program parses"),
        engine.host_registry(),
    )
    .expect("the program's headers resolve");
    let host = engine.host_registry().share();
    let mut allocation = rawr_runtime::host::TestImportAllocation::default();
    let imported =
        super::Revealed::new(&engine, program, &host, &mut allocation, None).and_then(|revealed| {
            super::imported(&engine, &revealed, &mut allocation, None, &|_| false)
        });
    match imported {
        Ok(_) => String::new(),
        Err(failure) => {
            let error = failure.into_error();
            let evidence = Source::new("main.rs", source).expect("a test source has an identity");
            render(&error.report(evidence).expect("the error is in the source"))
        }
    }
}

#[cfg(feature = "rust-import")]
#[test]
fn a_crate_values_patterns_cover_it_by_the_patterns_below() {
    // A crate enum's variant is covered by the literals of its field's
    // patterns (#812), a crate struct by its fields' patterns together
    // (#1972), and what they miss is rustc's witnesses over every field
    // (#1308).
    assert_eq!(
        crate_lowered(
            "fn f(f: crt::Flag) -> i64 {\n    match f {\n        crt::Flag::On(true) => 1,\n        \
             crt::Flag::On(false) => 2,\n        crt::Flag::Level(0) => 3,\n        \
             crt::Flag::Level(i64::MIN..=-1) => 4,\n        crt::Flag::Level(1..) => 5,\n        \
             crt::Flag::Off => 6,\n    }\n}\n0\n"
        ),
        ""
    );
    assert_eq!(
        crate_lowered(
            "fn f(s: crt::Slot) -> i64 {\n    match s {\n        crt::Slot { a: Some(_), .. } => 1,\n        \
             crt::Slot { a: None, .. } => 2,\n    }\n}\n0\n"
        ),
        ""
    );
    assert_eq!(
        crate_lowered(r#"fn f(f: crt::Flag) -> i64 {
    match f {
        crt::Flag::On(true) => 1,
        crt::Flag::Level(_) => 3,
        crt::Flag::Off => 6,
    }
}
0
"#),
        concat!(
        "error[E0004]: non-exhaustive patterns: `Flag::On(false)` not covered\n",
        " --> main.rs:2:11\n",
        "  |\n",
        "2 |     match f {\n",
        "  |           ^ pattern `Flag::On(false)` not covered\n",
        "  |\n",
        "  = note: the matched value is of type `crt::Flag`\n",
        "help: ensure that all possible cases are being handled by adding a match arm with a wildcard pattern or an explicit pattern as shown\n",
        "  |\n",
        "5 ~         crt::Flag::Off => 6,\n",
        "6 ~         Flag::On(false) => todo!(),\n",
        "  |\n",
    )
    );
    assert_eq!(
        crate_lowered(r#"fn f(s: crt::Slot) -> i64 {
    match s {
        crt::Slot { a: Some(_), b: true } => 1,
        crt::Slot { a: None, .. } => 2,
    }
}
0
"#),
        concat!(
        "error[E0004]: non-exhaustive patterns: `Slot { a: Some(_), b: false }` not covered\n",
        " --> main.rs:2:11\n",
        "  |\n",
        "2 |     match s {\n",
        "  |           ^ pattern `Slot { a: Some(_), b: false }` not covered\n",
        "  |\n",
        "  = note: the matched value is of type `crt::Slot`\n",
        "help: ensure that all possible cases are being handled by adding a match arm with a wildcard pattern or an explicit pattern as shown\n",
        "  |\n",
        "4 ~         crt::Slot { a: None, .. } => 2,\n",
        "5 ~         Slot { a: Some(_), b: false } => todo!(),\n",
        "  |\n",
    )
    );
    assert_eq!(
        crate_lowered(r#"fn f(s: crt::Slot) -> i64 {
    let crt::Slot { a: Some(_) | None, b: true } = s;
    0
}
0
"#),
        concat!(
        "error[E0005]: refutable pattern in local binding\n",
        " --> main.rs:2:9\n",
        "  |\n",
        "2 |     let crt::Slot { a: Some(_) | None, b: true } = s;\n",
        "  |         ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ patterns `Slot { a: None, b: false }` and `Slot { a: Some(_), b: false }` not covered\n",
        "  |\n",
        "  = note: `let` bindings require an \"irrefutable pattern\", like a `struct` or an `enum` with only one variant\n",
        "  = note: for more information, visit https://doc.rust-lang.org/book/ch19-02-refutability.html\n",
        "  = note: the matched value is of type `crt::Slot`\n",
        "help: you might want to use `let...else` to handle the variants that aren't matched\n",
        "  |\n",
        "2 |     let crt::Slot { a: Some(_) | None, b: true } = s else { todo!() };\n",
        "  |                                                      ++++++++++++++++\n",
    )
    );
    assert_eq!(
        crate_lowered(r#"fn f(f: crt::Flag) -> i64 {
    let crt::Flag::Level(3) = f;
    0
}
0
"#),
        concat!(
        "error[E0005]: refutable pattern in local binding\n",
        " --> main.rs:2:9\n",
        "  |\n",
        "2 |     let crt::Flag::Level(3) = f;\n",
        "  |         ^^^^^^^^^^^^^^^^^^^ patterns `Flag::On(_)` and `Flag::Off` not covered\n",
        "  |\n",
        "  = note: `let` bindings require an \"irrefutable pattern\", like a `struct` or an `enum` with only one variant\n",
        "  = note: for more information, visit https://doc.rust-lang.org/book/ch19-02-refutability.html\n",
        "  = note: the matched value is of type `crt::Flag`\n",
        "help: you might want to use `let...else` to handle the variants that aren't matched\n",
        "  |\n",
        "2 |     let crt::Flag::Level(3) = f else { todo!() };\n",
        "  |                                 ++++++++++++++++\n",
    )
    );
    assert_eq!(
        crate_lowered(r#"fn f(s: crt::Slot) -> i64 {
    let (crt::Slot { a: Some(n), .. }, 1) = (s, 2);
    n
}
0
"#),
        concat!(
        "error[E0005]: refutable pattern in local binding\n",
        " --> main.rs:2:9\n",
        "  |\n",
        "2 |     let (crt::Slot { a: Some(n), .. }, 1) = (s, 2);\n",
        "  |         ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ pattern `(Slot { a: None, .. }, _)` not covered\n",
        "  |\n",
        "  = note: `let` bindings require an \"irrefutable pattern\", like a `struct` or an `enum` with only one variant\n",
        "  = note: for more information, visit https://doc.rust-lang.org/book/ch19-02-refutability.html\n",
        "  = note: the matched value is of type `(crt::Slot, i32)`\n",
        "help: you might want to use `let...else` to handle the variant that isn't matched\n",
        "  |\n",
        "2 |     let (crt::Slot { a: Some(n), .. }, 1) = (s, 2) else { todo!() };\n",
        "  |                                                    ++++++++++++++++\n",
    )
    );
}
