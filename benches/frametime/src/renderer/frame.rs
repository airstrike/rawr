// rawr
//! A renderer that records what a frame draws.

use super::{Color, Paragraph, Point, Quad, Rectangle, Renderer};

/// One thing a frame draws.
#[derive(Debug, Clone, Copy)]
pub enum Primitive {
    Quad {
        quad: Quad,
        background: Color,
    },
    Text {
        position: Point,
        color: Color,
        clip: Rectangle,
    },
}

/// A renderer that records each primitive of a frame.
#[derive(Debug, Default)]
pub struct Frame {
    pub primitives: Vec<Primitive>,
}

impl Frame {
    pub fn clear(&mut self) {
        self.primitives.clear();
    }
}

impl Renderer for Frame {
    fn text_size(&self) -> f32 {
        16.0
    }

    fn line_height(&self) -> f32 {
        1.3
    }

    fn fill_quad(&mut self, quad: Quad, background: Color) {
        self.primitives.push(Primitive::Quad { quad, background });
    }

    fn fill_paragraph(
        &mut self,
        _paragraph: &Paragraph,
        position: Point,
        color: Color,
        clip: Rectangle,
    ) {
        self.primitives.push(Primitive::Text {
            position,
            color,
            clip,
        });
    }
}
