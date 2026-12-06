use rawr::package::Compiler;
use rawr_runtime::Engine;

#[test]
fn test_bool_op1() {
    let engine = Engine::new();

    assert!(Compiler::new(&engine).eval::<bool>("true && (false || true)").unwrap());
    assert!(Compiler::new(&engine).eval::<bool>("true & (false | true)").unwrap());
}

#[test]
fn test_bool_op2() {
    let engine = Engine::new();

    assert!(!Compiler::new(&engine).eval::<bool>("false && (false || true)").unwrap());
    assert!(!Compiler::new(&engine).eval::<bool>("false & (false | true)").unwrap());
}

#[test]
fn test_bool_op3() {
    let engine = Engine::new();

    let _ = Compiler::new(&engine).eval::<bool>("true && (false || 123)").unwrap_err();
    assert!(Compiler::new(&engine).eval::<bool>("true && (true || { panic!() })").unwrap());
    let _ = Compiler::new(&engine).eval::<bool>("123 && (false || true)").unwrap_err();
    assert!(!Compiler::new(&engine).eval::<bool>("false && (true || { panic!() })").unwrap());
}

#[test]
fn test_bool_op_short_circuit() {
    let engine = Engine::new();

    assert!(
        Compiler::new(&engine)
            .eval::<bool>(
                "
                let x = true;
                x || { panic!() }
            "
            )
            .unwrap()
    );

    assert!(
        !Compiler::new(&engine)
            .eval::<bool>(
                "
                let x = false;
                x && { panic!() }
            "
            )
            .unwrap()
    );
}

#[test]
fn test_bool_op_no_short_circuit1() {
    let engine = Engine::new();

    let _ = Compiler::new(&engine)
        .eval::<bool>(
            "
                let x = true;
                x | { panic!() }
            ",
        )
        .unwrap_err();
}

#[test]
fn test_bool_op_no_short_circuit2() {
    let engine = Engine::new();

    let _ = Compiler::new(&engine)
        .eval::<bool>(
            "
                let x = false;
                x & { panic!() }
            ",
        )
        .unwrap_err();
}
