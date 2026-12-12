//! # rawr-package
//!
//! Static Rawr source and local-package graphs: packages, package
//! resolution, imports and their accounting, the compile pipeline and the
//! compile API, which checks a script as Rust before an engine runs it.

// The proof that a script is `Send` goes through the runtime's program types
// more than 128 levels deep, and since nightly-2026-11-26 a proof past the
// limit warns (rust-lang/rust#159228).
#![recursion_limit = "256"]
//
// Clippy lints.
//
// The crate line made crate-private, undocumented items public. Their docs
// are open work, and the lint stays off while it is open.
#![allow(missing_docs)]
#![warn(clippy::cargo)]
#![warn(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]
#![allow(clippy::used_underscore_binding)]
#![allow(clippy::inline_always)]
#![allow(clippy::module_name_repetitions)]
#![allow(clippy::box_collection)]
#![allow(clippy::upper_case_acronyms)]
#![allow(clippy::match_same_arms)]
#![allow(clippy::unnecessary_box_returns)]
// Rawr's public structured error enums intentionally remain unboxed in this
// release; boxing them would change the established API and error ABI.
#![allow(clippy::result_large_err)]
// The workspace's upstream macro stacks currently require both syn 2 and syn 3.
#![allow(clippy::multiple_crate_versions)]
// The lints below are turned off to reduce signal/noise ratio
#![allow(clippy::cognitive_complexity)]
#![allow(clippy::too_many_lines)]
#![allow(clippy::too_many_arguments)]
#![allow(clippy::wildcard_imports)]
#![allow(clippy::enum_glob_use)]
#![allow(clippy::no_effect_underscore_binding)]
#![allow(clippy::semicolon_if_nothing_returned)]

mod api;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub mod called;
mod cell;
pub mod compile;
pub(crate) mod compiler;
pub(crate) mod crate_source;
pub(crate) mod entry;
mod error;
pub mod eval;
pub(crate) mod graph;
/// A runner image's facades, which the runtime's registry holds.
mod host;
#[cfg(feature = "rust-import")]
pub mod import;
/// Where a compiled program's steps are, for a debugger.
#[cfg(feature = "debugging")]
pub mod inspect;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub mod instances;
pub(crate) mod island;
#[cfg(test)]
mod lowering_tests;
mod manifest;
/// A compiled program's executable and its authority.
pub mod program;
/// Immutable candidates for script-native program replacement.
pub mod reload;
/// The records of which crate instances the program runs from source,
/// kept per program item (D1140), as the runner's growth reads and
/// changes them (D1148.3).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub mod records {
    pub use crate::crate_source::{forget, recorded, setting_aside};
}
pub(crate) mod resolution;
#[cfg(test)]
mod resolve_tests;
#[cfg(test)]
mod runtime_tests;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub mod rust;
pub mod snapshot;
pub mod source;
pub mod test;

#[cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]
pub use api::files::{eval_file, run_file};
pub use api::script::{Func, Parameters, Script};
pub use cell::{Cells, Counts, Parses};
pub use compiler::{eval, run, Compiler};
pub use error::{Category, Error};
pub use graph::{Graph, RustModule};
pub use island::Shape;
pub use manifest::script::{script_check, ScriptCheck};
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub use rust::{compare_reads, Copies};
pub use test::Test;
