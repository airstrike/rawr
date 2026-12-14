//! A crate that only re-exports `parts`, as iced_winit re-exports
//! iced_core as `core`: only `events` depends on it.

pub use parts as core;

/// A lamp over a wick, in a module file of its own, as iced_renderer's
/// `fallback` is.
pub mod lamp;
