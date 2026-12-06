//! Rawr's envs (D1153). A project shares the global env in Rawr's home
//! unless it keeps a local one. An env holds an installed set: one locked
//! package for each name and compatible range, which seeds every
//! resolution that starts with no lock of its own, so projects on the same
//! crates resolve to the same versions and share what was built for them.

mod atomic;
pub mod check;
mod error;
mod generation;
pub mod guard;
mod home;
mod installed;
pub mod keyed;
mod keys;
mod locality;
mod profile;
mod retire;
mod rustflags;
mod store;
mod toolchain;
pub mod units;
mod update;
mod users;
mod wheel;

#[cfg(test)]
mod update_tests;

pub use error::Error;
pub use generation::{BuildDir, Generation};
#[cfg(feature = "test-fixtures")]
pub use home::isolate_for_tests;
pub use home::{cargo_home, home, home_in};
pub use installed::{Growth, Installed, Package};
pub use keys::{Keys, Kind};
pub use locality::{Env, Local};
pub use profile::Profile;
pub use retire::Retired;
pub use rustflags::rustflags;
pub use store::Entry;
pub use toolchain::RustVersion;
pub use update::Settled;
pub use users::{Registration, Registry};
pub use wheel::{Fields, Id, Wheel};
