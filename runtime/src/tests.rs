//! Module containing unit tests.
#![cfg(test)]

/// This test is to make sure no code changes increase the sizes of critical data structures.
#[test]
fn check_struct_sizes() {
    use crate::*;
    use std::mem::size_of;

    const IS_32_BIT: bool = cfg!(target_pointer_width = "32");
    const WORD_SIZE: usize = size_of::<usize>();

    assert_eq!(size_of::<Dynamic>(), if IS_32_BIT { 12 } else { 16 });
    assert_eq!(
        size_of::<Option<Dynamic>>(),
        if IS_32_BIT { 12 } else { 16 }
    );
    assert_eq!(size_of::<Position>(), 8);
    assert_eq!(
        size_of::<tokenizer::Token>(),
        if IS_32_BIT {
            3 * WORD_SIZE
        } else {
            2 * WORD_SIZE
        }
    );

    #[cfg(feature = "internals")]
    assert_eq!(size_of::<RawrFunc>(), 3 * WORD_SIZE);

    // The following only on 64-bit platforms

    if !cfg!(target_pointer_width = "64") {
        return;
    }

    // A position's line and column are 32 bits each, as Rust sets no limit
    // on either, so an expression or a statement that holds one is 24
    // bytes.
    assert_eq!(size_of::<ast::Expr>(), 24);
    assert_eq!(size_of::<Option<ast::Expr>>(), 24);
    assert_eq!(size_of::<ast::Stmt>(), 24);
    assert_eq!(size_of::<Option<ast::Stmt>>(), 24);
    // Its values are a `Vec`, which a debugger can find each of without
    // borrowing the others (#540).
    assert_eq!(size_of::<Scope>(), 40);
    assert_eq!(size_of::<FnPtr>(), 48);
    assert_eq!(size_of::<LexError>(), 48);
    // The type and the position.
    assert_eq!(size_of::<ParseError>(), 16);
    // Results box it, so this is the size of an error's allocation.
    assert_eq!(size_of::<EvalAltResult>(), 104);
    assert_eq!(size_of::<NativeCallContext>(), 56);
}
