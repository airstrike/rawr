// rawr
//! The renderer the widgets draw with, a stand-in for iced's wgpu renderer:
//! geometry, colors, a paragraph that measures its text in O(1), and a
//! frame that records each quad and paragraph it is given.

mod alignment;
mod color;
mod frame;
mod padding;
mod paragraph;
mod point;
mod quad;
mod rectangle;
mod size;
mod vector;

pub use alignment::Alignment;
pub use color::Color;
pub use frame::Frame;
pub use padding::Padding;
pub use paragraph::Paragraph;
pub use point::Point;
pub use quad::{Border, Quad};
pub use rectangle::Rectangle;
pub use size::Size;
pub use vector::Vector;

/// What a renderer draws, as iced_core's `Renderer` and `text::Renderer`.
pub trait Renderer {
    fn text_size(&self) -> f32;

    fn line_height(&self) -> f32;

    fn fill_quad(&mut self, quad: Quad, background: Color);

    fn fill_paragraph(
        &mut self,
        paragraph: &Paragraph,
        position: Point,
        color: Color,
        clip: Rectangle,
    );
}
