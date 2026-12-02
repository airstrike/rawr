// rawr
//! A laid out widget's place, and iced_core's layout helpers.

use super::{Length, Limits, Tree};
use crate::renderer::{Padding, Point, Rectangle, Size, Vector};

/// A laid out widget's place, as iced_core's `Layout`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    position: Point,
    size: Size<f32>,
}

impl Layout {
    pub fn new(size: Size<f32>) -> Layout {
        Layout {
            position: Point::ORIGIN,
            size,
        }
    }

    pub fn bounds(&self) -> Rectangle {
        Rectangle::new(self.position, self.size)
    }

    pub fn child(&self, child: &Tree) -> Layout {
        Layout {
            position: self.position + child.translation,
            size: child.size,
        }
    }
}

/// Lays out one child inside `padding`, as iced_core's `layout::padded`.
pub fn padded(
    tree: &mut Tree,
    limits: &Limits,
    width: Length,
    height: Length,
    padding: Padding,
    layout: impl FnOnce(&mut Tree, &Limits) -> Size<f32>,
) {
    let limits = limits.width(width).height(height);
    let child = &mut tree.children[0];
    let content = layout(child, &limits.shrink(padding));
    let padding = padding.fit(content, limits.bounds());
    let container = limits.shrink(padding).resolve(width, height, content);
    tree.size = container.expand(padding);
    tree.children[0].translation = Vector::new(padding.left, padding.top);
}

/// Sizes a leaf by what `f` measures, as iced_core's `layout::sized`.
pub fn sized(
    limits: &Limits,
    width: Length,
    height: Length,
    f: impl FnOnce(&Limits) -> Size<f32>,
) -> Size<f32> {
    let limits = limits.width(width).height(height);
    let intrinsic = f(&limits);
    limits.resolve(width, height, intrinsic)
}
