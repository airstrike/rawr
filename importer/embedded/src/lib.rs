//! The Rawr sources an installed binary carries, so it never reads a
//! development checkout: the library sources a generated harness builds
//! against, their digest, and the sources of `rawr-import-driver`.
//!
//! Only binaries link this crate, since its build reads every Rawr
//! package's sources and so reruns on each edit to them. A binary hands
//! the tables to `rawr_import::host::Embedded` first thing in its `main`;
//! `rawr-import` itself never names this crate, and an edit to Rawr's
//! sources leaves it compiled.

include!(concat!(env!("OUT_DIR"), "/sources.rs"));
