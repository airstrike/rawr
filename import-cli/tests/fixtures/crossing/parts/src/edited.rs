//! The traits of a text input's editor and renderer, as iced_core
//! declares `text::Editor` and `text::Renderer`, which other crates
//! implement, as iced_graphics' `text::Editor` and iced_wgpu's renderer
//! do.

/// What an input edits, as iced_core's `text::Editor`.
pub trait Editor: Sized {
    /// An editor of `text`.
    fn with_text(text: &str) -> Self;

    /// The text it holds.
    fn text(&self) -> String;

    /// How many characters it holds.
    fn count(&self) -> usize;
}

/// What draws an input, as iced_core's `text::Renderer`.
pub trait Renderer {
    /// The editor an input of it holds.
    type Editor: Editor;
}
