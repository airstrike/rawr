//! The importer's vocabulary: what rawr's lowering and resolver read of an
//! imported crate. It holds the API model's data, representability, the
//! identities, instance and member shapes, the expansion's data, the lends
//! policy and the limits. The model and the pipeline build on it; it names
//! neither.

#![forbid(unsafe_code)]

pub mod api;
pub mod class;
pub mod classify;
mod error;
pub mod expand;
pub mod hex;
pub mod lends;
pub mod limits;
pub mod surface;
pub mod universe;
pub mod written;

pub use error::Error;
