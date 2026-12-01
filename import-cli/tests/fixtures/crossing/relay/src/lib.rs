//! A crate that only re-exports `parts`, as iced_winit re-exports
//! iced_core as `core`: only `events` depends on it.

pub use parts as core;
