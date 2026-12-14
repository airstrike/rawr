//! The editor and renderer of `events`' input, as iced_graphics'
//! `text::Editor` and iced_wgpu's renderer implement iced_core's traits,
//! in a crate the program names by no dependency of its own.

use parts::edited::{Editor, Renderer};

/// An editor of plain text.
pub struct Plain {
    text: String,
}

impl Editor for Plain {
    fn with_text(text: &str) -> Self {
        Self {
            text: text.to_owned(),
        }
    }

    fn text(&self) -> String {
        self.text.clone()
    }

    fn count(&self) -> usize {
        self.text.chars().count()
    }
}

/// A renderer whose editor is `Plain`, as iced_wgpu's.
pub struct Shaped;

impl Renderer for Shaped {
    type Editor = Plain;
}
