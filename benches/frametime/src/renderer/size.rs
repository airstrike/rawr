// rawr
//! A width and a height.

use std::ops::Sub;

use super::{Alignment, Padding, Vector};

/// A width and a height, as iced_core's `Size<T>`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size<T> {
    pub width: T,
    pub height: T,
}

impl<T> Size<T> {
    pub fn new(width: T, height: T) -> Self {
        Size { width, height }
    }
}

impl Size<f32> {
    pub const ZERO: Size<f32> = Size {
        width: 0.0,
        height: 0.0,
    };

    pub fn expand(self, padding: Padding) -> Size<f32> {
        Size::new(
            self.width + padding.left + padding.right,
            self.height + padding.top + padding.bottom,
        )
    }

    pub fn max(self, other: Size<f32>) -> Size<f32> {
        Size::new(self.width.max(other.width), self.height.max(other.height))
    }

    pub fn align(self, container: Size<f32>, align_x: Alignment, align_y: Alignment) -> Vector {
        let x = match align_x {
            Alignment::Start => 0.0,
            Alignment::Center => (container.width - self.width) / 2.0,
            Alignment::End => container.width - self.width,
        };
        let y = match align_y {
            Alignment::Start => 0.0,
            Alignment::Center => (container.height - self.height) / 2.0,
            Alignment::End => container.height - self.height,
        };
        Vector { x, y }
    }
}

impl Sub for Size<f32> {
    type Output = Size<f32>;

    fn sub(self, other: Size<f32>) -> Size<f32> {
        Size::new(self.width - other.width, self.height - other.height)
    }
}
