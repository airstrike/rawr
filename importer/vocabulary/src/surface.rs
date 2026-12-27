//! The surface's shapes: identities, callables, instances, members,
//! opaque values, text, scalars, slices, objects and applications.

pub mod application;
pub mod callable;
pub mod identity;
pub mod instance;
pub mod member;
pub mod object;
pub mod opaque;
pub mod scalar;
pub mod slice;
pub mod text;

pub use rawr_identity::Role;
