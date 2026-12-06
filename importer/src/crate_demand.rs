//! The project's remembered crate demand, `cache/demand` in its Rawr
//! directory. The demanded path it holds is the model's
//! (`rawr_import_model::crate_demand`).

mod remembered;

pub use remembered::{load, load_file, load_in, store, store_file, store_in};
