use rawr::package::Compiler;
use rawr_runtime::{Engine, INT};

#[test]
fn test_unary_minus() {
    let engine = Engine::new();

    assert_eq!(Compiler::new(&engine).eval::<INT>("let x = -5; x").unwrap(), -5);

    assert_eq!(Compiler::new(&engine).eval::<INT>("fn neg(x: i64) -> i64 { -x } neg(5)").unwrap(), -5);

    assert_eq!(Compiler::new(&engine).eval::<INT>("5 - - - - -5").unwrap(), 0);
}
