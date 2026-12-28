//! A generation request and the runner it generates. The model holds what a
//! runner is found under (`rawr_import_model::bridge`); the request here
//! computes both and generates the runner.

mod facade;
mod generation;
pub use generation::RenderedAhead;
mod generator;
mod key;

pub(crate) mod profile;
pub mod request;

#[cfg(any(test, feature = "test-fixtures"))]
pub use generator::fixture_generator;
pub use generator::{Generator, Rendered, Rendering, Tabling};
pub(crate) use key::request_schema;
pub use key::{facade_item_path, semantic_digest, GenerationRequestKey};
#[cfg(feature = "test-fixtures")]
pub use key::{
    fixture_generation, fixture_generation_from_demand, fixture_lifecycle_generation,
    fixture_runner_harness,
};
