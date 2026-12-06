// rawr
//! How text and buttons look, as iced's `text::Style` and
//! `button::Style`.

use super::Theme;
use crate::renderer::{Border, Color};

/// How a text looks, as iced_core's `text::Style`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Text {
    pub color: Option<Color>,
}

/// What a button is doing, as iced_widget's `button::Status`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Status {
    Active,
    Hovered,
    Pressed,
    Disabled,
}

/// How a button looks, as iced_widget's `button::Style`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Button {
    pub background: Option<Color>,
    pub text_color: Color,
    pub border: Border,
}

/// iced's `button::primary`.
pub fn primary(theme: &Theme, status: Status) -> Button {
    let base = Button {
        background: Some(theme.primary),
        text_color: theme.primary_text,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 2.0,
        },
    };
    match status {
        Status::Active | Status::Pressed => base,
        Status::Hovered => Button {
            background: Some(theme.primary_strong),
            ..base
        },
        Status::Disabled => Button {
            background: base.background.map(|color| color.scale_alpha(0.5)),
            text_color: base.text_color.scale_alpha(0.5),
            ..base
        },
    }
}
