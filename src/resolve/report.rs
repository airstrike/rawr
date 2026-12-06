//! Reports for resolution errors, as rustc prints them.

mod arguments;
mod arm;
mod definition;
mod implemented;
mod project;
mod requirement;
mod resolution;

pub use project::from_project;
pub(crate) use resolution::{
    resolution_builder, resolution_report, resolution_report_at, resolution_report_with_sources,
};
