use rawr::package::Compiler;
use rawr_runtime::Engine;

#[test]
fn test_not() {
    let engine = Engine::new();

    assert!(!Compiler::new(&engine).eval::<bool>("let not_true = !true; not_true").unwrap());

    assert!(Compiler::new(&engine).eval::<bool>("fn not(x: bool) -> bool { !x } not(false)").unwrap());

    assert!(Compiler::new(&engine).eval::<bool>("!!!!true").unwrap());
}
