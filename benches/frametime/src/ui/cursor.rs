// rawr
//! Where the mouse is.

use crate::renderer::{Point, Rectangle};

/// Where the mouse is, as iced_core's `mouse::Cursor`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cursor {
    Available(Point),
    Unavailable,
}

impl Cursor {
    pub fn is_over(&self, bounds: Rectangle) -> bool {
        match self {
            Cursor::Available(position) => bounds.contains(*position),
            Cursor::Unavailable => false,
        }
    }
}
