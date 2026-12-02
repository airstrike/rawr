// rawr
//! Functions that build widgets, as iced_widget's `helpers`.

use super::{Button, Text};

/// A piece of text, as iced_widget's `text`.
pub fn text<'a>(fragment: impl ToString) -> Text<'a> {
    Text::new(fragment)
}

/// A button around `content`, as iced_widget's `button`.
pub fn button<'a, Message, W>(content: W) -> Button<'a, Message, W> {
    Button::new(content)
}
