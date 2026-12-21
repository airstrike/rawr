//! A text input in the shape of iced_core's `text::Input`: a struct whose
//! private fields' types are the associated type its parameter's trait
//! gives, `R::Editor`, at an instance whose impl has a parameter of its
//! own, as iced's fallback renderer's `type Editor = A::Editor`.

use std::fmt::Display;

/// What an input edits, as iced_core's `text::Editor`.
pub trait Editor: Sized {
    /// An editor of `text`.
    fn with_text(text: &str) -> Self;

    /// The text it holds.
    fn text(&self) -> String;

    /// `text` written at its end.
    fn push(&mut self, text: &str);
}

/// What draws an input, as iced_core's `text::Renderer`.
pub trait Renderer {
    /// The editor an input of it holds.
    type Editor: Editor;
}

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

    fn push(&mut self, text: &str) {
        self.text.push_str(text);
    }
}

/// A renderer whose editor is `Plain`, as iced_wgpu's.
pub struct Shaped;

impl Renderer for Shaped {
    type Editor = Plain;
}

/// A renderer that draws with `A`'s editor, as iced's fallback renderer.
pub struct Fallback<A>(pub A);

impl<A: Renderer> Renderer for Fallback<A> {
    type Editor = A::Editor;
}

/// An input that keeps a second editor for secure text, as iced_core's
/// `text::Input`.
pub struct Input<R: Renderer> {
    editor: R::Editor,
    secure: Option<R::Editor>,
    focused: bool,
}

/// What takes focus, as iced_core's `operation::Focusable`.
pub trait Focusable {
    /// Whether it has focus.
    fn is_focused(&self) -> bool;

    /// Its focus taken away.
    fn unfocus(&mut self);
}

impl<R: Renderer> Focusable for Input<R> {
    fn is_focused(&self) -> bool {
        self.focused
    }

    fn unfocus(&mut self) {
        self.focused = false;
    }
}

/// `label` and whether `input` has focus before and after it is taken
/// away, as iced_widget's `ComboBox::update` asks its input at the
/// renderer it is generic over.
pub fn blurred<R: Renderer, T: Display>(mut input: Input<R>, label: T) -> String {
    let before = input.is_focused();
    input.unfocus();
    format!("{label} {before} {}", input.is_focused())
}

impl<R: Renderer> Input<R> {
    /// An input of `text` whose secure editor holds `secret`.
    pub fn new(text: &str, secret: &str) -> Self {
        Self {
            editor: R::Editor::with_text(text),
            secure: Some(R::Editor::with_text(secret)),
            focused: true,
        }
    }

    /// The text its plain editor holds, which the build compiles at the
    /// instance a launch's view reads.
    pub fn plain(&self) -> String {
        self.editor.text()
    }

    /// The text its secure editor holds, or its plain one's.
    pub fn secret(&self) -> String {
        self.secure.as_ref().unwrap_or(&self.editor).text()
    }

    /// `label` and the text its plain editor holds: a body generic over
    /// `T` runs from source at a type the build never held, and reads the
    /// private field of the input native code made.
    pub fn shown<T: Display>(&self, label: T) -> String {
        format!("{label} {}", self.editor.text())
    }

    /// `label` and the text its secure editor holds, or its plain one's,
    /// as iced_core's `Input::update` borrows the editor it edits: the
    /// payload of the private `Option` field, lent where it is.
    pub fn hidden<T: Display>(&self, label: T) -> String {
        let editor = self.secure.as_ref().unwrap_or(&self.editor);
        format!("{label} {}", editor.text())
    }

    /// `label`, how many editors it asked, and the text of its secure
    /// editor when that holds any, or its plain one's: the receiver chain
    /// runs a closure before the argument borrows a sibling field, so the
    /// chain runs first, as rustc evaluates it.
    pub fn asked<T: Display>(&self, label: T) -> String {
        let mut asked = 0;
        let editor = self
            .secure
            .as_ref()
            .filter(|secure| {
                asked += 1;
                !secure.text().is_empty()
            })
            .unwrap_or(&self.editor);
        format!("{label} {asked} {}", editor.text())
    }

    /// `label` written at the end of its secure editor's text, or its
    /// plain one's, through the payload of the private `Option` field
    /// lent mutably where it is.
    pub fn typed<T: Display>(&mut self, label: T) {
        let editor = self.secure.as_mut().unwrap_or(&mut self.editor);
        editor.push(&label.to_string());
    }
}

/// An input native code makes at the fallback renderer.
pub fn input() -> Input<Fallback<Shaped>> {
    Input::new("plain", "****")
}
