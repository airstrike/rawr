//! rustc's E0658 for the never type `!` written where only a function's
//! output may name it on stable Rust: a `let`'s type, a parameter's, a
//! field's or a type argument. The parser and the lowering both report it.

/// The error's code.
pub(crate) const CODE: &str = "E0658";

/// The error, as rustc words it.
pub(crate) const MESSAGE: &str = "the `!` type is experimental";

/// rustc's note under it.
pub(crate) const NOTE: &str =
    "see issue #35121 <https://github.com/rust-lang/rust/issues/35121> for more information";
