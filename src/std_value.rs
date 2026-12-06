//! std's types as values at runtime: what a lowered program's values of
//! them are, and how the runtime reads, compares and steps them.

pub(crate) mod cell;
pub(crate) mod compare;
pub(crate) mod counted;
pub(crate) mod cow;
pub(crate) mod int;
pub(crate) mod lazy;
pub(crate) mod narrow;
pub(crate) mod range;
pub(crate) mod slice;
pub(crate) mod thread;
pub(crate) mod wide;

use crate::{EvalAltResult, Position};

pub(crate) fn invariant(message: &str) -> Box<EvalAltResult> {
    EvalAltResult::ErrorRuntime(message.into(), Position::NONE).into()
}
