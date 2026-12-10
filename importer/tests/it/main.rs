//! The importer's integration tests, as one binary rather than one per file,
//! each linking its own copy of Rawr and the importer. The tests that
//! generate a runner are the generator's (`importer/generate/tests/it`),
//! which shares `shared` and `p4` with this suite.
//!
//! Tests run in parallel. The suite holds one native Cargo lane, so a test
//! holds [`shared::lane`] only around the calls it lends the lane to.
//! Each fixture a test only reads is extracted once per process:
//!
//! - `p2::contract`: the symbolic facade under two aliases (classify,
//!   demand, fingerprints, symbolic_contract);
//! - `p4::shared`: the generic fixture (callable_*, surface_identity);
//! - the facade fixture's graph and `widget::Button`'s demand (support,
//!   on_demand).
//!
//! A project's cache lives in its `target/rawr`, which an inherited
//! `CARGO_TARGET_DIR` would move and share, so the suite runs with
//! `--target-dir` instead:
//!
//! ```text
//! env -u CARGO_TARGET_DIR cargo test -p rawr-import \
//!     --features rustc-driver,test-fixtures --target-dir <dir> --test it
//! ```

mod instances;
mod limits;
mod no_profile;
mod protocol;
mod resolution;
mod shared;

// Shared fixtures, one instance each, so their counters and project
// directories stay unique across the whole binary.
#[cfg(feature = "rustc-driver")]
mod p2;
#[cfg(feature = "rustc-driver")]
mod p4;

#[cfg(feature = "rustc-driver")]
mod applicability;
#[cfg(feature = "rustc-driver")]
mod build_script;
#[cfg(feature = "rustc-driver")]
mod callable_borrowed;
#[cfg(feature = "rustc-driver")]
mod callable_compile_fail;
#[cfg(feature = "rustc-driver")]
mod callable_once;
#[cfg(feature = "rustc-driver")]
mod callable_owned;
#[cfg(feature = "rustc-driver")]
mod classify;
#[cfg(feature = "rustc-driver")]
mod crate_reexport;
#[cfg(feature = "rustc-driver")]
mod demand;
#[cfg(feature = "rustc-driver")]
mod extraction;
#[cfg(feature = "rustc-driver")]
mod fingerprints;
#[cfg(feature = "rustc-driver")]
mod on_demand;
#[cfg(feature = "rustc-driver")]
mod places;
#[cfg(feature = "rustc-driver")]
mod reachability;
#[cfg(feature = "rustc-driver")]
mod support;
#[cfg(feature = "rustc-driver")]
mod surface_identity;
#[cfg(feature = "rustc-driver")]
mod symbolic_contract;
#[cfg(feature = "rustc-driver")]
mod tolerance;
