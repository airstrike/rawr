//! The pipeline's half of a crate derive's or crate macro's expansion
//! (#593): the runs of rustc that produce it. The expansion's data, the
//! basis, the kept sources and the request the driver reads, is the
//! vocabulary's `expand`.

#[cfg(all(feature = "rustc-driver", not(target_arch = "wasm32")))]
pub mod launch;
