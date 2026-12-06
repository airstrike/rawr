//! The generator's integration tests, as one binary rather than one per
//! file: the tests that generate a runner from an extracted fixture, build
//! it, run it and reload it. They share the importer suite's `shared` and
//! `p4`.
//!
//! Tests run in parallel. The suite holds one native Cargo lane, so a test
//! holds [`shared::lane`] only around the calls it lends the lane to.
//! Everything a test builds goes to one shared Cargo build directory, and
//! each fixture a test only reads is extracted once per process:
//!
//! - `p3::generated`: the runner generated from the symbolic facade under
//!   two aliases (generate, manifest, monomorphic_execution);
//! - `p4::shared`: the generic fixture (builders, function_items);
//! - `p5`: the profile fixture (profile_contract, profile_generation).
//!
//! A test that changes what it built, or counts cache misses, keeps a project
//! of its own: the runner tests (artifact, cache, process, runner_invoke,
//! runner_snapshot, hot_reload) a fresh project cache, and runner_dag a fresh
//! Cargo home, Rawr home and build directory as well. A project's cache lives
//! in its `target/rawr`, which an inherited `CARGO_TARGET_DIR` would move and
//! share, so the suite runs with `--target-dir` instead:
//!
//! ```text
//! env -u CARGO_TARGET_DIR cargo test -p rawr-import-generate \
//!     --features rustc-driver,test-fixtures --target-dir <dir> --test it
//! ```

#[path = "../../../tests/it/shared.rs"]
mod shared;

// Shared fixtures, one instance each, so their counters and project
// directories stay unique across the whole binary.
#[cfg(feature = "rustc-driver")]
mod p3;
#[cfg(feature = "rustc-driver")]
#[path = "../../../tests/it/p4.rs"]
mod p4;
#[cfg(feature = "rustc-driver")]
mod p5;

#[cfg(feature = "rustc-driver")]
mod artifact;
#[cfg(feature = "rustc-driver")]
mod builders;
#[cfg(feature = "rustc-driver")]
mod cache;
#[cfg(feature = "rustc-driver")]
mod function_items;
#[cfg(feature = "rustc-driver")]
mod generate;
#[cfg(feature = "rustc-driver")]
mod hot_reload;
#[cfg(feature = "rustc-driver")]
mod manifest;
#[cfg(feature = "rustc-driver")]
mod monomorphic_execution;
#[cfg(feature = "rustc-driver")]
mod process;
#[cfg(feature = "rustc-driver")]
mod profile_contract;
#[cfg(feature = "rustc-driver")]
mod profile_generation;
#[cfg(all(feature = "rustc-driver", feature = "test-fixtures"))]
mod runner_dag;
#[cfg(feature = "rustc-driver")]
mod runner_invoke;
#[cfg(feature = "rustc-driver")]
mod runner_snapshot;
