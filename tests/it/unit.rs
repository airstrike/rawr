use rawr::package::Compiler;
use rawr_runtime::Engine;

#[test]
fn test_unit() {
    let engine = Engine::new();
    Compiler::new(&engine).run("let x = (); x").unwrap();
}

#[test]
fn test_unit_eq() {
    let engine = Engine::new();
    assert!(Compiler::new(&engine).eval::<bool>("let x = (); let y = (); x == y").unwrap());
}
