//! eval::site's tests, which compile the programs whose call sites they
//! follow across a save.

use rawr_runtime::{Engine, Scope};

/// A save that changes the function a kept body calls: the body's call
/// site resolved to the old function, and the next call, in the new
/// generation, runs the new one.
#[test]
fn a_save_changes_what_a_kept_call_resolves_to() {
    let engine = Engine::new();
    let first = crate::package::Compiler::new(&engine)
        .compile("fn helper() -> i64 { 1 } fn run() -> i64 { helper() }")
        .unwrap();
    for _ in 0..3 {
        let ran = engine.call_fn::<i64>(&mut Scope::new(), &first, "run", ());
        assert_eq!(ran.unwrap(), 1);
    }
    let saved = first.merge(
        &crate::package::Compiler::new(&engine)
            .compile("fn helper() -> i64 { 2 }")
            .unwrap(),
    );
    let ran = engine.call_fn::<i64>(&mut Scope::new(), &saved, "run", ());
    assert_eq!(ran.unwrap(), 2);
    let ran = engine.call_fn::<i64>(&mut Scope::new(), &first, "run", ());
    assert_eq!(ran.unwrap(), 1);
}

/// One method site whose receivers are of two types: the site settles
/// on the first, and a call with the other resolves its own method
/// each time, before and after the first's again.
#[test]
fn a_settled_method_site_resolves_another_receivers_method() {
    let engine = Engine::new();
    let ast = crate::package::Compiler::new(&engine)
        .compile(
            "struct A { n: i64 } struct B { n: i64 } \
             trait Area { fn area(&self) -> i64; } \
             impl Area for A { fn area(&self) -> i64 { self.n } } \
             impl Area for B { fn area(&self) -> i64 { self.n * 2 } } \
             fn of<T: Area>(t: &T) -> i64 { t.area() } \
             fn run() -> i64 { of(&A { n: 1 }) + of(&B { n: 10 }) + of(&A { n: 100 }) + of(&B { n: 1000 }) }",
        )
        .unwrap();
    for _ in 0..3 {
        let ran = engine.call_fn::<i64>(&mut Scope::new(), &ast, "run", ());
        assert_eq!(ran.unwrap(), 2121);
    }
}

/// A save that changes a struct's fields: the next construction and
/// method call check against the new schema, not one an earlier
/// generation's calls found.
#[test]
fn a_save_that_changes_a_structs_fields_is_checked_against_them() {
    let engine = Engine::new();
    let first = crate::package::Compiler::new(&engine)
        .compile(
            "struct Size { width: i64 } \
             impl Size { fn area(&self) -> i64 { self.width } } \
             fn run() -> i64 { Size { width: 3 }.area() }",
        )
        .unwrap();
    for _ in 0..3 {
        let ran = engine.call_fn::<i64>(&mut Scope::new(), &first, "run", ());
        assert_eq!(ran.unwrap(), 3);
    }
    let saved = first.merge(
        &crate::package::Compiler::new(&engine)
            .compile(
                "struct Size { width: i64, height: i64 } \
                 impl Size { fn area(&self) -> i64 { self.width * self.height } } \
                 fn run() -> i64 { Size { width: 3, height: 4 }.area() }",
            )
            .unwrap(),
    );
    for _ in 0..3 {
        let ran = engine.call_fn::<i64>(&mut Scope::new(), &saved, "run", ());
        assert_eq!(ran.unwrap(), 12);
    }
}
