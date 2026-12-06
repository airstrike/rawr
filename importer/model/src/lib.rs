//! The importer's model: what a runner and rawr-package read of an imported
//! crate. It holds the API graph, classification, the contract, the demand
//! and its facade plan, the profile proofs, the runner's protocol and
//! carrier, and the supervisor's keys and snapshots. It builds for every
//! target, wasm included, and names no store, Cargo, process, node or
//! context; the pipeline (`rawr-import`) builds on it.

#![forbid(unsafe_code)]

// On wasm the host's store, cache and generator are absent, and so are the
// parts of these modules only they reach.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod api;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod bridge;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod classify;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod contract;
pub mod crate_demand;
#[cfg(not(target_arch = "wasm32"))]
pub mod extract;
pub mod generator;
#[cfg(not(target_arch = "wasm32"))]
pub mod host;
#[cfg(not(target_arch = "wasm32"))]
pub mod input;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod parallel;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod profile;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod progress;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod protocol;
#[cfg(not(target_arch = "wasm32"))]
pub mod record;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod runner;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod supervisor;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod surface;
#[cfg(not(target_arch = "wasm32"))]
pub mod uses;

#[cfg(any(test, feature = "test-fixtures"))]
pub mod test_fixture;

pub use contract::{Classified, Contract};
pub use surface::{Demand, Sealed};
