//! The extraction protocol a runner and the host agree on. Extraction itself
//! is the pipeline's.

/// The extraction protocol, which names the format directory under rawr's
/// home that holds its stores (the pipeline's `bindings::format`). The driver's
/// `PROTOCOL_SCHEMA` (`driver/src/{main, compiler}.rs`) and
/// the pipeline's `cargo/toolchain.rs`'s `SUPPORTED_PROBE_PROTOCOL` are the same number.
pub const PROTOCOL: u32 = 123;
