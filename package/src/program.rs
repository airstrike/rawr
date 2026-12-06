//! A compiled program's executable and the authority it runs under, which
//! only the compile that made them pairs.

mod authority;
pub mod compile;
mod executable;
pub(crate) mod signatures;

pub use authority::Authority;
pub use executable::{Executable, Positions};
