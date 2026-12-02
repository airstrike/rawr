// rawr
//! Space around content.

use super::Size;

/// Space around content, as iced_core's `Padding`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Padding {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Padding {
    pub const ZERO: Padding = Padding {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };

    pub fn new(amount: f32) -> Self {
        Padding {
            top: amount,
            right: amount,
            bottom: amount,
            left: amount,
        }
    }

    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }

    pub fn fit(self, inner: Size<f32>, outer: Size<f32>) -> Padding {
        let available = (outer - inner).max(Size::ZERO);
        let top = self.top.min(available.height);
        let left = self.left.min(available.width);
        Padding {
            top,
            bottom: self.bottom.min(available.height - top),
            left,
            right: self.right.min(available.width - left),
        }
    }
}
