//! The importer vocabulary rawr's runtime stores in its own types (D1170.4):
//! a definition's semantic digest, the closed selector of an imported
//! operation with its constructor grammar, a receiver's ownership, a trait
//! object's pointer and auto traits, how an output borrows, and the names of
//! the opaque types a facade declares. rawr-import builds these values and
//! rawr's runtime holds them, so both depend on this crate and on nothing of
//! each other's.

mod allocation;
mod definition;
mod form;
mod framed;
mod hex;
pub mod object;
pub mod opaque;
pub mod ownership;
mod role;
mod selector;
pub mod signature;

pub use allocation::Allocation;
pub use definition::Definition;
pub use form::{Field, Form};
pub use framed::Framed;
pub use role::Role;
pub use selector::Selector;
