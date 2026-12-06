//! The pipeline's half of the universe runner: where a built runner is
//! taken. The flags a universe runner compiles programs under are the
//! vocabulary's `universe`.

#[cfg(not(target_arch = "wasm32"))]
pub mod delivery;
