//! A program's executable item values, whatever order resolution
//! allocates its items in (`resolve`).

use crate::resolve::{resolve_with, AllocationOrder, Namespace};
use rawr_runtime::{host, Engine};

#[test]
fn executable_item_values_ignore_reversed_dense_allocation() {
    let engine = Engine::new();
    let host = host::Registry::new();
    let namespace = Namespace::new("counter", &["model"]);
    let source = r#"
        pub fn free(value: i64) -> i64 { value }
        struct Counter { value: i64 }
        enum Message { Tick, Add(i64) }
        impl Counter {
            fn reset() {}
            fn value(&self) -> i64 { self.value }
        }
    "#;
    let source_order = resolve_with(
        engine.parse_unit(source).unwrap(),
        &host,
        &namespace,
        AllocationOrder::Source,
    )
    .unwrap();
    let reverse_order = resolve_with(
        engine.parse_unit(source).unwrap(),
        &host,
        &namespace,
        AllocationOrder::Reverse,
    )
    .unwrap();
    let Ok(source_order) = crate::program::Executable::from_package_resolved(
        &engine,
        source_order,
        None,
        engine.optimization_level(),
    ) else {
        panic!("the program lowers");
    };
    let Ok(reverse_order) = crate::program::Executable::from_package_resolved(
        &engine,
        reverse_order,
        None,
        engine.optimization_level(),
    ) else {
        panic!("the program lowers");
    };

    let source_values: Vec<_> = source_order.items().cloned().collect();
    let reverse_values: Vec<_> = reverse_order.items().cloned().collect();

    assert_eq!(source_values, reverse_values);
    assert!(source_values.iter().any(|value| {
        value.kind() == rawr_runtime::item::Kind::Function && value.key().name() == "free"
    }));
    assert!(source_values.iter().any(|value| {
        value.kind() == rawr_runtime::item::Kind::AssociatedFunction
            && value.key().name() == "reset"
    }));
    assert!(source_values.iter().any(|value| {
        value.kind() == rawr_runtime::item::Kind::Method && value.key().name() == "value"
    }));
    assert!(source_values.iter().any(|value| {
        value.kind() == rawr_runtime::item::Kind::VariantConstructor && value.key().name() == "Add"
    }));
}
