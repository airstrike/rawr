//! rawr-import end to end: a plain program with a Cargo dependency runs in
//! a runner with no iced, and that runner builds the project's own units; a
//! native `main` calls marked code that a save swaps; an async `main` runs on
//! the project's own tokio, and a save restarts it; a marked `main` in a
//! native loop takes a body edit at its next call into script code.

mod attach;
mod capped;
mod crate_shapes;
mod crossing;
mod erasure;
mod expand;
mod inspect;
mod islands;
mod objects;
mod panes;
mod plain;
mod resident;
mod rule_c;
mod rust_import;
mod scope;
mod shapes;
mod statics;
mod std_types;
mod support;
mod swap;
mod targets;
mod tokio;
#[cfg(unix)]
mod tui;
mod unit_graph;
mod wasm;
