//! Opaque data owned by a resolved Rawr program.

mod authority;
#[cfg(feature = "rust-import")]
mod bound;
pub mod compile;
pub mod construction;
mod error;
mod executable;
mod generation;
pub(crate) mod hosted;
pub(crate) mod model;
pub(crate) mod origin;
mod path;
pub mod schema;
pub(crate) mod signatures;
pub(crate) mod source;
mod termination;

pub use authority::Authority;
#[cfg(feature = "rust-import")]
pub use bound::Bound;
pub use error::{Aspect, Error};
pub use executable::{Executable, Positions};
pub use generation::GenerationId;
pub use origin::Origin;
pub(crate) use path::Path;
pub use source::Source;
pub use termination::Termination;
