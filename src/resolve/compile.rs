//! The compiler's own error: a program's parse error or its resolution
//! error, with the report rustc prints for it when the compiler kept the
//! source it failed on.

mod error;
mod message;

pub use error::{Error, Kind};
