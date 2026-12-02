// rawr
//! Text measured at a size within bounds.

use super::Size;

/// Text laid out at a size within bounds, as a renderer's paragraph: it
/// measures again only when its text, size or bounds change.
#[derive(Debug, Clone, Default)]
pub struct Paragraph {
    content: String,
    size: f32,
    line_height: f32,
    bounds: Size<f32>,
    min_bounds: Size<f32>,
    measured: u32,
}

impl Paragraph {
    /// Lays the text out again if it changed, as `paragraph::Plain::update`.
    pub fn update(
        &mut self,
        content: &str,
        size: f32,
        line_height: f32,
        bounds: Size<f32>,
    ) -> bool {
        if self.content == content
            && self.size == size
            && self.line_height == line_height
            && self.bounds == bounds
        {
            return false;
        }
        if self.content != content {
            self.content = content.to_owned();
        }
        self.size = size;
        self.line_height = line_height;
        self.bounds = bounds;
        let width = (content.len() as f32 * size * 0.6).min(bounds.width);
        self.min_bounds = Size::new(width, (size * line_height).min(bounds.height));
        self.measured += 1;
        true
    }

    pub fn min_bounds(&self) -> Size<f32> {
        self.min_bounds
    }
}
