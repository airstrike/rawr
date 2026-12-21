//! A crate that only re-exports `parts`, as iced_winit re-exports
//! iced_core as `core`: only `events` depends on it.

pub use parts as core;

/// The editor and renderer of `parts`' input traits, as iced_graphics'
/// and iced_wgpu's.
pub mod edited;

/// A lamp over a wick, in a module file of its own, as iced_renderer's
/// `fallback` is.
pub mod lamp;

/// A menu, in a module file of its own, as iced_widget's `overlay::menu`.
pub mod listed;

/// What a widget asks an input method for, as iced_core's `input_method`.
pub mod preedit;

/// A roll, as iced_widget's `scrollable`.
pub mod rolled;

/// A shelf, as iced_core's `Shell`.
pub mod shelf;

/// A menu's styles, as iced_widget's `overlay::menu::Catalog`.
pub mod styled;

/// A torch, whose impl of parts's `Shaded` is at the crate's root.
pub struct Torch;

impl core::shade::Shaded for Torch {
    const SHADE: u8 = 7;
}
