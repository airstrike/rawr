//! Tests of the lowering whose programs the package tier compiles: they
//! run here, above the lowering, each in the module named for what it
//! tests (D1176.5).

mod argument_count;
mod block_items;
#[cfg(feature = "rust-import")]
mod collected;
mod comparison;
mod copies;
#[cfg(feature = "rust-import")]
mod crate_statics;
mod derive_shape;
mod divergence;
mod inference;
mod language;
mod lowering;
mod macro_rules;
mod placeholder;
mod privacy;
mod reborrow;
#[cfg(feature = "rust-import")]
mod reveal;
mod rust_meaning;
mod rustc_code;
#[cfg(feature = "rust-import")]
mod sequence;
mod std_impl;
mod std_method;
mod std_table;
mod trait_instance;
mod unsized_str;
