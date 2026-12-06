// rawr
//! A rectangle to fill and its border.

use super::{Color, Rectangle};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Border {
    pub color: Color,
    pub width: f32,
    pub radius: f32,
}

/// A rectangle to fill, as iced_core's `renderer::Quad`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Quad {
    pub bounds: Rectangle,
    pub border: Border,
}
