//! A text input in the shape of iced_core's `text::Input`, over the
//! editor's and renderer's traits `parts` declares, as iced_core does,
//! which `relay` implements, as iced_graphics' `text::Editor` and
//! iced_wgpu's renderer do: a fallback renderer's editor is the one its
//! first renderer's impl gives, as iced_renderer's is iced_wgpu's.

use std::fmt::Display;

use parts::edited::{Editor, Renderer};
use relay::edited::Shaped;

/// An input, as iced_core's `text::Input`.
pub struct Input<R: Renderer> {
    editor: R::Editor,
}

impl<R: Renderer> Input<R> {
    /// An input of `text`.
    pub fn new(text: &str) -> Self {
        Self {
            editor: R::Editor::with_text(text),
        }
    }

    /// The text its editor holds, which the build compiles at the
    /// instance a launch's view reads.
    pub fn plain(&self) -> String {
        self.editor.text()
    }

    /// `label` and how many characters its editor holds: a body generic
    /// over `T` runs from source and calls a member of the editor's trait
    /// that no native code calls, at `R::Editor`, as iced_core's
    /// `Input::update` calls `Editor::cursor`.
    pub fn counted<T: Display>(&self, label: T) -> String {
        format!("{label} counted {}", self.editor.count())
    }
}

/// A renderer that draws with `A`'s editor, as iced's fallback renderer.
pub struct Fallback<A>(pub A);

impl<A: Renderer> Renderer for Fallback<A> {
    type Editor = A::Editor;
}

/// An input native code makes at the fallback renderer.
pub fn input() -> Input<Fallback<Shaped>> {
    Input::new("plain")
}
