//! The host's side of the runner supervisor: a runner's bootstrap, its
//! slot and a snapshot's attempts. The generation keys and snapshots are
//! the model's (`rawr_import_model::supervisor`).

pub mod bootstrap;
pub mod slot;
pub mod snapshot;
