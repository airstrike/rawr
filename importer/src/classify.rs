//! The host's side of classification: the cached classification node, the
//! kept classification, its records and its flags. The engine is the
//! model's (`rawr_import_model::classify`).

pub(crate) mod cached;
pub(crate) mod flags;
pub mod kept;
pub mod records;
