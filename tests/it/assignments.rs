use rawr::package::Compiler;
use rawr::resolve::Error;
use rawr::resolve::compile;
use rawr_runtime::{Engine, INT};

#[test]
fn test_assignments() {
    let engine = Engine::new();

    assert_eq!(Compiler::new(&engine).eval::<INT>("let mut x = 42; x = 123; x").unwrap(), 123);
    assert_eq!(Compiler::new(&engine).eval::<INT>("let mut x = 42; x += 123; x").unwrap(), 165);

    assert_eq!(Compiler::new(&engine).eval::<INT>("let mut x = vec![42]; x[0] += 123; x[0]").unwrap(), 165);

    assert_eq!(Compiler::new(&engine).eval::<INT>("struct Point { a: i64 } let mut x = Point { a: 42 }; x.a += 123; x.a").unwrap(), 165);
}

#[test]
fn test_assignments_bad_lhs() {
    let engine = Engine::new();

    // rustc's E0070: the left side is a value, not a place.
    let bad_target = |script: &str| {
        let err = Compiler::new(&engine).compile(script).expect_err(script);
        matches!(err.kind(), compile::Kind::Resolution(Error::InvalidAssignee { compound: false, .. }))
    };

    assert!(bad_target("let x = 1; let y = 2; (x + y) = 42;"));
    assert!(bad_target("fn foo(x: i64) -> i64 { x } let x = 1; foo(x) = 42;"));
    assert!(bad_target("true = 42;"));
    assert!(bad_target("123 = 42;"));

    assert!(bad_target("struct S { y: i64 } impl S { fn foo(&self) -> i64 { self.y } } let x = S { y: 1 }; x.foo() = 42;"));

    // A compound assignment to one is rustc's E0067.
    assert!(matches!(Compiler::new(&engine).compile("let x = 1; let y = 2; (x + y) += 1;").unwrap_err().kind(), compile::Kind::Resolution(Error::InvalidAssignee { compound: true, .. })));

    // Assigning to a binding that isn't `mut` is an error too.
    assert!(matches!(
        Compiler::new(&engine).compile("let x = 1; x = 2;").unwrap_err().kind(),
        compile::Kind::Resolution(Error::ImmutableBinding { binding, .. }) if binding == "x"
    ));
}
