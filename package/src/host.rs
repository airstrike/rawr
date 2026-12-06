//! The host metadata a runner's image holds, which the runtime's registry
//! reaches through `host::Source`.

#[cfg(feature = "rust-import")]
pub(crate) mod image;
