//! A text input in the shape of iced_core's `text::Input`, over the
//! editor's and renderer's traits `parts` declares, as iced_core does,
//! which `relay` implements, as iced_graphics' `text::Editor` and
//! iced_wgpu's renderer do: a fallback renderer's editor is the one its
//! first renderer's impl gives, as iced_renderer's is iced_wgpu's.

use std::fmt::Display;

use parts::edited::{Editor, Keyed, Pressed, Renderer};
use relay::edited::Shaped;

/// An input, as iced_core's `text::Input`.
pub struct Input<R: Renderer> {
    editor: R::Editor,
    presses: Pressed,
}

impl<R: Renderer> Input<R> {
    /// An input of `text`.
    pub fn new(text: &str) -> Self {
        Self {
            editor: R::Editor::with_text(text),
            presses: Pressed::new(),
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

    /// `label`, the length of its editor's first line once a helper wrote
    /// at its end, and its text: helpers nested in a body generic over `T`
    /// call the editor's trait at a parameter of their own, as the `apply`
    /// and `translate` nested in iced_core's `Input::update` call
    /// `Editor::perform` and `Editor::line`.
    pub fn edited<T: Display>(&mut self, label: T) -> String {
        fn apply(editor: &mut impl Editor, text: &str) {
            editor.push(text);
        }

        fn measure(editor: &impl Editor, index: usize) -> usize {
            let Some(line) = editor.line(index) else {
                return 0;
            };
            line.text.len()
        }

        apply(&mut self.editor, "!");
        let length = measure(&self.editor, 0);
        format!("{label} edited {length} {}", self.editor.text())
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

impl<R: Renderer> Input<R> {
    /// What a press makes at `Message`, a body the build holds at the
    /// class: its caller's `Message` is all it needs to compile.
    pub fn pressed<Message>(&self) -> String {
        let update = Pressed::new().update(&self.editor, 2, |_| None::<Keyed<Message>>);
        shown(update)
    }

    /// What two presses make at `Message`, as iced_core's
    /// `Input::update<Message>` calls `editor::State::update` with its
    /// caller's key binding: one the binding answers with the width of
    /// `label`, which it captures, and one it leaves. Then the last key and
    /// the length of the name the presses lend beside the editor. `label` is
    /// of a type the build never held, so the body runs from source. Its
    /// presses change while its editor is borrowed, as `Input::update`'s
    /// state does.
    pub fn typed<Message>(&mut self, label: &impl Display) -> String {
        let editor = &self.editor;
        let width = label.to_string().len();
        let mut typed = String::new();
        for key in [1, 2] {
            let update = self.presses.update(editor, key, |key| {
                (key == 1).then_some(Keyed::<Message>::Held(40 + width))
            });
            typed.push_str(&shown(update));
            typed.push(' ');
        }
        let named = self.presses.named(editor).text.len();
        format!("{typed}{} {named}", self.presses.last())
    }
}

/// What an update shows.
fn shown<Message>(update: Option<Keyed<Message>>) -> String {
    match update {
        Some(Keyed::Held(held)) => held.to_string(),
        Some(Keyed::Custom(_)) => "custom".to_owned(),
        None => "none".to_owned(),
    }
}

/// A widget that shows what presses make of an input at the program's
/// message, labelled by `T`, as iced_widget's `ComboBox` reaches
/// `Input::update`: a first use runs from source.
pub struct Pressing<T>(pub T);

impl<T: Display, Message, Theme, Renderer> crate::widgets::Widget<Message, Theme, Renderer>
    for Pressing<T>
{
    fn labels(&self, labels: &mut Vec<String>) {
        let mut input = input();
        let pressed = input.pressed::<Message>();
        let typed = input.typed::<Message>(&self.0);
        labels.push(format!("{} pressed {pressed} typed {typed}", self.0));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}
