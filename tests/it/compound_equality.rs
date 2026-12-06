use rawr::package::Compiler;
use rawr_runtime::{Engine, INT};

#[test]
fn test_or_equals() {
    let engine = Engine::new();

    assert_eq!(Compiler::new(&engine).eval::<INT>("let mut x = 16; x |= 74; x").unwrap(), 90);
    assert!(Compiler::new(&engine).eval::<bool>("let mut x = true; x |= false; x").unwrap());
    assert!(Compiler::new(&engine).eval::<bool>("let mut x = false; x |= true; x").unwrap());
}

#[test]
fn test_and_equals() {
    let engine = Engine::new();

    assert_eq!(Compiler::new(&engine).eval::<INT>("let mut x = 16; x &= 31; x").unwrap(), 16);
    assert!(!Compiler::new(&engine).eval::<bool>("let mut x = true; x &= false; x").unwrap());
    assert!(!Compiler::new(&engine).eval::<bool>("let mut x = false; x &= true; x").unwrap());
    assert!(Compiler::new(&engine).eval::<bool>("let mut x = true; x &= true; x").unwrap());
}

#[test]
fn test_xor_equals() {
    let engine = Engine::new();
    assert_eq!(Compiler::new(&engine).eval::<INT>("let mut x = 90; x ^= 12; x").unwrap(), 86);
}

#[test]
fn test_multiply_equals() {
    let engine = Engine::new();
    assert_eq!(Compiler::new(&engine).eval::<INT>("let mut x = 2; x *= 3; x").unwrap(), 6);
}

#[test]
fn test_divide_equals() {
    let engine = Engine::new();
    assert_eq!(Compiler::new(&engine).eval::<INT>("let mut x = 6; x /= 2; x").unwrap(), 3);
}

#[test]
fn test_right_shift_equals() {
    let engine = Engine::new();
    assert_eq!(Compiler::new(&engine).eval::<INT>("let mut x = 9; x >>=1; x").unwrap(), 4);
}

#[test]
fn test_left_shift_equals() {
    let engine = Engine::new();
    assert_eq!(Compiler::new(&engine).eval::<INT>("let mut x = 4; x <<= 2; x").unwrap(), 16);
}

#[test]
fn test_modulo_equals() {
    let engine = Engine::new();
    assert_eq!(Compiler::new(&engine).eval::<INT>("let mut x = 10; x %= 4; x").unwrap(), 2);
}
