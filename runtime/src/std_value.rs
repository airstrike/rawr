//! std's types as values at runtime: what a lowered program's values of
//! them are, and how the runtime reads, compares and steps them.

pub mod any;
pub mod cell;
pub mod compare;
pub mod counted;
pub mod cow;
pub mod int;
pub mod lazy;
pub(crate) mod marker;
pub mod narrow;
pub mod range;
pub mod slice;
pub mod thread;
pub mod type_id;
pub mod wide;

use crate::{EvalAltResult, Position};

pub fn invariant(message: &str) -> Box<EvalAltResult> {
    EvalAltResult::ErrorRuntime(message.into(), Position::NONE).into()
}
