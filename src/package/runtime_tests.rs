//! Tests of runtime modules whose programs the compiler compiles: they
//! run here, above the runtime, each in the module named for the runtime
//! module it tests.

mod future;
#[cfg(feature = "rust-import")]
mod island;
