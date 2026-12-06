//! The generated overlay: the node that keeps the runner files a generator
//! rendered for a request, and the evidence of it a runner's build
//! completes in its union.

mod evidence;
mod product;

pub(crate) use evidence::{prepare_union, Overlay};
pub(crate) use product::{evaluate, evaluate_retained, Product, SCHEMA};
