//! Cargo discovery and bridge generation for ordinary Rust libraries.

#![forbid(unsafe_code)]

// The unchanged, test-only pinned Punycode reference uses alloc paths.
#[cfg(test)]
extern crate alloc;

/// Whether this build runs the checks only test builds run (the `checks`
/// feature, which `test-fixtures` turns on). With them, a classification
/// that lacks a prepared item's path stops the run, where an installed
/// build demands the path and goes on.
pub const CHECKS: bool = cfg!(feature = "checks");

// The host's sides of the model's modules (`rawr_import_model`), whose
// values they cache, store and build from.
pub mod api;
pub mod bridge;
pub mod classify;
pub mod crate_demand;
mod error;
pub mod expand;
pub mod profile;
pub mod runner;
pub mod supervisor;
pub mod surface;
pub mod universe;
#[cfg_attr(not(test), allow(dead_code))]
mod xid;

// The host: files, locks, processes and terminals, which build a project's
// runner and keep its store. A runner built for wasm has none of them.
#[cfg(all(feature = "rustc-driver", not(target_arch = "wasm32")))]
pub mod applicability;
#[cfg(all(feature = "rustc-driver", not(target_arch = "wasm32")))]
pub mod bindings;
#[cfg(not(target_arch = "wasm32"))]
mod blocking;
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
#[cfg(not(target_arch = "wasm32"))]
pub mod cache;
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
#[cfg(not(target_arch = "wasm32"))]
pub mod cargo;
#[cfg(not(target_arch = "wasm32"))]
pub mod checked;
#[cfg(not(target_arch = "wasm32"))]
pub mod composition;
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
#[cfg(not(target_arch = "wasm32"))]
pub mod context;
#[cfg(not(target_arch = "wasm32"))]
pub mod deps;
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
#[cfg(not(target_arch = "wasm32"))]
pub mod extract;
#[cfg(not(target_arch = "wasm32"))]
mod file_digest;
#[cfg(not(target_arch = "wasm32"))]
pub mod host;
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
#[cfg(not(target_arch = "wasm32"))]
pub mod input;
#[cfg(not(target_arch = "wasm32"))]
pub mod location;
#[cfg(not(target_arch = "wasm32"))]
pub mod metrics;
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
#[cfg(not(target_arch = "wasm32"))]
pub mod node;
#[cfg(all(feature = "rustc-driver", not(target_arch = "wasm32")))]
pub mod prebuilt;
#[cfg(not(target_arch = "wasm32"))]
pub mod process;
#[cfg(not(target_arch = "wasm32"))]
pub mod progress;
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
#[cfg(not(target_arch = "wasm32"))]
pub mod store;

pub use error::{Bug, Error};

/// The result type returned by importer transformations.
pub type Result<T> = std::result::Result<T, Error>;
