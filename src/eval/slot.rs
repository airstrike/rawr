//! The slot engine (D1148.1 step 5): a function's body lowered to a flat
//! list of instructions whose locals are slots fixed when it lowered, run
//! without a name search, with the tree-walker as the fallback. A function
//! runs wholly in one engine or the other.
//!
//! A body lowers at its first call, whole or not at all
//! ([`Choice`]); `RAWR_VERBOSE=1` says which engine runs each function, and
//! why the tree-walker does. `RAWR_TREE_WALK=1` runs every function in the
//! tree-walker.

mod choice;
mod code;
mod lower;
mod run;
#[cfg(feature = "debugging")]
mod step;

pub(crate) use choice::Choice;

#[cfg(test)]
mod tests;
