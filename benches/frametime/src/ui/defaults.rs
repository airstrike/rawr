// rawr
//! What a parent gives its children to draw with.

use crate::renderer::Color;

/// The text color a parent gives its children, as iced_core's
/// `renderer::Style`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Defaults {
    pub text_color: Color,
}
