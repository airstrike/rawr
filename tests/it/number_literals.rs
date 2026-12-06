use rawr::package::Compiler;
use rawr_runtime::{Engine, INT};

#[test]
fn test_number_literal() {
    let engine = Engine::new();

    assert_eq!(Compiler::new(&engine).eval::<INT>("42").unwrap(), 42);
}

#[test]
fn test_hex_literal() {
    let engine = Engine::new();

    assert_eq!(Compiler::new(&engine).eval::<INT>("let x = 0xf; x").unwrap(), 15);
    assert_eq!(Compiler::new(&engine).eval::<INT>("let x = 0xff; x").unwrap(), 255);

    assert_eq!(Compiler::new(&engine).eval::<INT>("let x: u64 = 0xffffffffffffffff; x as i64").unwrap(), -1);

    let _ = Compiler::new(&engine).compile("0xabcd.123").unwrap_err();
}

#[test]
fn test_octal_literal() {
    let engine = Engine::new();

    assert_eq!(Compiler::new(&engine).eval::<INT>("let x = 0o77; x").unwrap(), 63);
    assert_eq!(Compiler::new(&engine).eval::<INT>("let x = 0o1234; x").unwrap(), 668);

    let _ = Compiler::new(&engine).compile("0o77.123").unwrap_err();
}

#[test]
fn test_binary_literal() {
    let engine = Engine::new();

    assert_eq!(Compiler::new(&engine).eval::<INT>("let x = 0b1111; x").unwrap(), 15);
    assert_eq!(Compiler::new(&engine).eval::<INT>("let x = 0b0011_1100_1010_0101; x").unwrap(), 15525);

    assert_eq!(
        Compiler::new(&engine)
            .eval::<INT>("let x: u64 = 0b11111111_11111111_11111111_11111111_11111111_11111111_11111111_11111111; x as i64")
            .unwrap(),
        -1
    );

    let _ = Compiler::new(&engine).compile("0b101.101").unwrap_err();
}
