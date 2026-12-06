//! Tests of resolve-tier modules whose programs the package tier loads or
//! compiles: they run here, above them, each in the module named for what
//! it tests (D1176.5).

mod allocation;
mod borrowck;
mod derive;
mod layer;
