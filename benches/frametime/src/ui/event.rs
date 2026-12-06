// rawr
//! What happened.

use crate::renderer::Point;

/// What happened, as iced_core's `Event`, cut to the mouse and redraws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    CursorMoved(Point),
    ButtonPressed,
    ButtonReleased,
    RedrawRequested,
}
