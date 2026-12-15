//! A gap in logical pixels, as iced_core's `Pixels`, of a private module
//! the crate's root re-exports.

/// A gap in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spacing(pub f32);

impl From<f32> for Spacing {
    fn from(amount: f32) -> Self {
        Spacing(amount)
    }
}

/// The orphan rule puts a std trait's impl for a primitive in the crate
/// of a type among the trait's arguments, as iced_core's `impl
/// From<Pixels> for f32`.
impl From<Spacing> for f32 {
    fn from(spacing: Spacing) -> Self {
        spacing.0
    }
}
