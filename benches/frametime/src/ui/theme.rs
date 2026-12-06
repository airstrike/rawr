// rawr
//! The theme the widgets draw in.

use crate::renderer::Color;

/// iced's `Theme`, cut to a palette.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub background: Color,
    pub text: Color,
    pub primary: Color,
    pub primary_strong: Color,
    pub primary_text: Color,
}

impl Theme {
    pub fn light() -> Theme {
        Theme {
            background: Color::WHITE,
            text: Color::BLACK,
            primary: Color::from_rgb(0.37, 0.48, 1.0),
            primary_strong: Color::from_rgb(0.25, 0.35, 0.9),
            primary_text: Color::WHITE,
        }
    }
}
