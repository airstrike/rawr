//! Static Rawr source and local-package graphs.

#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub mod called;
mod cell;
pub(crate) mod compile;
pub(crate) mod compiler;
pub(crate) mod crate_source;
pub(crate) mod entry;
mod error;
pub mod eval;
pub(crate) mod graph;
#[cfg(feature = "rust-import")]
pub mod import;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub mod instances;
pub(crate) mod island;
#[cfg(test)]
mod lowering_tests;
mod manifest;
pub(crate) mod resolution;
#[cfg(test)]
mod resolve_tests;
#[cfg(test)]
mod runtime_tests;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
mod rust;
pub mod snapshot;
pub mod source;
pub mod test;

pub use cell::{Cells, Counts, Parses};
pub use compiler::Compiler;
pub use error::{Category, Error};
pub use graph::{Graph, RustModule};
pub use island::Shape;
pub use manifest::script::{script_check, ScriptCheck};
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[doc(hidden)]
pub use rust::{compare_reads, Copies};
pub use test::Test;
