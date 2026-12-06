//! # rawr
//!
//! rawr runs typed Rust as a scripting language. A Rust program embeds it
//! with `rawr_runtime`'s `Engine`, which this crate's [`package::Compiler`]
//! checks a script for as Rust before the engine runs it and calls its
//! functions.
//!
//! # A Quick Example
//!
//! ## Contents of `my_script.rs`
//!
//! ```rust,ignore
//! /// Brute force factorial function
//! fn factorial(x: i64) -> i64 {
//!     if x == 1 { return 1; }
//!     x * factorial(x - 1)
//! }
//!
//! // Calling an external function 'compute'
//! compute(factorial(10))
//! ```
//!
//! ## The Rust part
//!
//! ```no_run
//! use rawr::package::Compiler;
//! use rawr_runtime::Engine;
//!
//! fn main() -> Result<(), rawr::package::eval::Error>
//! {
//!     // Define external function
//!     fn compute_something(x: i64) -> bool {
//!         (x % 40) == 0
//!     }
//!
//!     // Create scripting engine
//!     let mut engine = Engine::new();
//!
//!     // Register external function as 'compute'
//!     engine.register_fn("compute", compute_something);
//!
//! #   #[cfg(not(target_family = "wasm"))]
//! #
//!     // Evaluate the script, expecting a 'bool' result
//!     let result: bool = Compiler::new(&engine).eval_file("my_script.rs".into())?;
//!
//!     assert_eq!(result, true);
//!
//!     Ok(())
//! }
//! ```
//!
//! # Features
//!
#![cfg_attr(feature = "document-features", doc = document_features::document_features!(
    feature_label = "<span id=\"feature-{feature}\">**`{feature}`**</span>"
))]
//!
//! # On-Line Documentation
//!
//! Project documentation lives in the
//! [Rawr repository](https://github.com/airstrike/rawr).

//
// Clippy lints.
//
#![deny(missing_docs)]
// #![warn(clippy::all)]
// #![warn(clippy::pedantic)]
// #![warn(clippy::nursery)]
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
#![allow(clippy::cognitive_complexity)] // Hey, this is a scripting engine with a compiler...
#![allow(clippy::too_many_lines)] // Same...
#![allow(clippy::too_many_arguments)] // Same...
#![allow(clippy::wildcard_imports)] // Wildcard imports are used to import the plugins prelude
#![allow(clippy::enum_glob_use)] // Sometimes useful to import all `Tokens` etc.
#![allow(clippy::no_effect_underscore_binding)] // Underscored variables may be used by code within feature guards
#![allow(clippy::semicolon_if_nothing_returned)] // One-liner `match` cases are sometimes formatted as multi-line blocks

// Code inside this crate names its own items as `rawr::` too.
extern crate self as rawr;

mod api;
/// A runner image's facades, which the runtime's registry holds.
mod host;
/// Reading a running program's values for a debugger.
#[cfg(feature = "debugging")]
pub mod inspect;
pub mod layer;
/// Resolved inherent method metadata.
pub mod method;
/// Static Rawr source and local-package graphs.
pub mod package;
/// `?play`'s runner: prepared once, each snippet in a fork of it.
#[cfg(unix)]
pub mod play;
/// A compiled program's executable and its authority.
pub mod program;
/// Canonical Rawr source and project discovery.
pub mod project;
/// Immutable candidates for script-native program replacement.
pub mod reload;
/// A REPL session: its entries run as the statements of one body.
pub mod repl;
/// Rawr item-name and header-type resolution.
pub mod resolve;
/// Code compiled into a program at one place and run on its own.
mod splice;
/// A crate's own interpreter: a marked file loaded against the generated
/// bindings the crate links, and reloaded in process (#1387).
#[cfg(feature = "rust-import")]
pub mod universe;

#[cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]
pub use api::files::{eval_file, run_file};
pub use api::script::{Func, Parameters, Script};
pub use package::compiler::{eval, run};
