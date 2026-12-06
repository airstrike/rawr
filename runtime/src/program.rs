//! Opaque data owned by a resolved Rawr program.

#[cfg(feature = "rust-import")]
mod bound;
pub mod construction;
mod error;
mod generation;
pub mod hosted;
pub mod model;
pub mod origin;
mod path;
pub mod schema;
pub mod source;
mod termination;

#[cfg(feature = "rust-import")]
pub use bound::Bound;
pub use error::{Aspect, Error};
pub use generation::GenerationId;
pub use origin::Origin;
pub(crate) use path::Path;
pub use source::Source;
pub use termination::Termination;
