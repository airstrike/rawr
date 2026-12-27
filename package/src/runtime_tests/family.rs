//! host::family's tests that compile a program against a facade whose
//! imported items form a family.

use rawr_identity::ownership;
use rawr_runtime::{host, receiver};

fn method(id: u8, output: host::type_ref::Builtin) -> host::item::Definition {
    let mut signature = host::signature::Builder::new();
    signature.output(host::type_ref::Type::builtin(output));
    host::item::Definition::method("Marker::choose", receiver::Mode::Shared, signature.finish())
        .unwrap()
        .imported(rawr_identity::Selector::Method {
            item: rawr_identity::Definition::authenticated([id; 32]),
            receiver: ownership::Receiver::Shared,
        })
}

fn fixture() -> (host::facade::Definition, Vec<host::family::Pending>) {
    let mut allocation = host::TestImportAllocation::default();
    let mut builder = host::facade::Builder::new_imported(
        "fixture",
        host::facade::Abi::new(1).unwrap(),
        &mut allocation,
    )
    .unwrap();
    builder.type_::<()>("Marker", &[], &[]).unwrap();
    builder.alias("Alias", "Marker").unwrap();
    builder
        .imported_item(method(1, host::type_ref::Builtin::I64))
        .unwrap();
    builder
        .imported_item(method(2, host::type_ref::Builtin::Bool))
        .unwrap();
    builder
        .finish_imported(Box::default(), &mut allocation)
        .unwrap()
}

#[test]
fn used_family_is_explicitly_unsupported_without_selecting_by_output() {
    let (ordinary, families) = fixture();
    let mut engine = rawr_runtime::Engine::new();
    engine.register_host_facade(ordinary).unwrap();
    engine
        .host_registry_mut()
        .link_imported([], families)
        .unwrap();
    crate::Compiler::new(&engine)
        .compile_executable("fn unused(value: fixture::Marker) { 1; }")
        .unwrap();
    for output in ["i64", "bool"] {
        for receiver in ["Marker", "Alias"] {
            let source =
                format!("fn used(value: fixture::{receiver}) -> {output} {{ value.choose() }}");
            let error = match crate::Compiler::new(&engine).compile_executable(&source) {
                Ok(_) => panic!("a candidate family has no established applicability"),
                Err(error) => error,
            };
            assert!(
                error.to_string().contains("impls of the crate provide it"),
                "{error}"
            );
            assert!(!error.to_string().contains("return-only overloads"));
        }
    }
}

/// Two impls' `from` whose inputs are one type in Rawr, as two `From`
/// impls of types Rawr doesn't tell apart: the facade keeps them, and
/// only a call of `from` is reported, at the call.
#[test]
fn a_family_of_associated_functions_is_reported_only_where_it_is_called() {
    let from = |id: u8| {
        let mut signature = host::signature::Builder::new();
        signature.parameter(host::type_ref::Type::builtin(host::type_ref::Builtin::I64));
        signature.output(host::type_ref::Type::registered("Marker").unwrap());
        host::item::Definition::associated_function("Marker::from", signature.finish())
            .unwrap()
            .imported(rawr_identity::Selector::AssociatedFunction {
                item: rawr_identity::Definition::authenticated([id; 32]),
            })
    };
    let mut allocation = host::TestImportAllocation::default();
    let mut builder = host::facade::Builder::new_imported(
        "fixture",
        host::facade::Abi::new(1).unwrap(),
        &mut allocation,
    )
    .unwrap();
    builder.type_::<()>("Marker", &[], &[]).unwrap();
    builder.imported_item(from(1)).unwrap();
    builder.imported_item(from(2)).unwrap();
    let (ordinary, families) = builder
        .finish_imported(Box::default(), &mut allocation)
        .unwrap();
    assert_eq!(families.len(), 1);
    assert_eq!(families[0].len(), 2);
    let mut engine = rawr_runtime::Engine::new();
    engine.register_host_facade(ordinary).unwrap();
    engine
        .host_registry_mut()
        .link_imported([], families)
        .unwrap();
    crate::Compiler::new(&engine)
        .compile_executable("fn unused(value: fixture::Marker) { 1; }")
        .unwrap();
    for source in [
        "fn used() -> fixture::Marker { fixture::Marker::from(1) }",
        "use fixture::Marker;\nfn used() -> Marker { Marker::from(1) }",
    ] {
        let error = match crate::Compiler::new(&engine).compile_executable(source) {
            Ok(_) => panic!("Rawr can't pick one of the impls: {source}"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("impls of the crate provide it"), "{error}");
        assert!(!error.contains("return-only overloads"), "{error}");
    }
}
