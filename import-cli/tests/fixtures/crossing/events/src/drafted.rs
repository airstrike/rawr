//! A draft in the shape of iced_core's `text::Input<R>`: a generic struct
//! whose private fields only its own methods touch. A crate body holds a
//! draft at one renderer and calls some of its methods, as iced_widget's
//! text input holds `Input<Renderer>` and calls `new` and `layout`, so the
//! running build holds the draft there natively. No program code names
//! the draft's fields.

use std::fmt::Display;
use std::marker::PhantomData;

/// What draws a draft, as iced_core's `text::Renderer`.
pub trait Renderer {
    /// The mark the renderer draws before a note.
    fn mark() -> char;
}

/// A renderer, as iced_wgpu's.
pub struct Shaped;

impl Renderer for Shaped {
    fn mark() -> char {
        '#'
    }
}

/// Text with a note kept beside it, as iced_core's `Input` keeps a second
/// editor for secure text.
pub struct Draft<R: Renderer> {
    text: String,
    note: Option<String>,
    renderer: PhantomData<R>,
}

impl<R: Renderer> Draft<R> {
    /// A draft of `text` with the note `note`.
    pub fn new(text: &str, note: &str) -> Self {
        Self {
            text: text.to_owned(),
            note: Some(note.to_owned()),
            renderer: PhantomData,
        }
    }

    /// Its text.
    pub fn text(&self) -> String {
        self.text.clone()
    }

    /// `label`, the renderer's mark and its note, or its text where it
    /// keeps none, as iced_core's `Input::update` borrows
    /// `self.secure.as_ref().unwrap_or(&self.editor)`: a body generic over
    /// `T` runs from source and borrows a private field no body the build
    /// compiled touched.
    pub fn noted<T: Display>(&self, label: T) -> String {
        let note = self.note.as_ref().unwrap_or(&self.text);
        format!("{label} {}{note}", R::mark())
    }

    /// `label` and its note, or its text where it keeps none: a body
    /// generic over `T` that borrows a private field and nothing of `R`.
    pub fn kept<T: Display>(&self, label: T) -> String {
        let note = self.note.as_ref().unwrap_or(&self.text);
        format!("{label} {note}")
    }
}

/// A span of borrowed text with a link, as iced_core's `text::Span<'a,
/// Link = ()>`: a type with a lifetime parameter whose methods touch its
/// public fields, which the runner's adapters reach by name.
pub struct Linked<'a, Link = ()> {
    /// Its text.
    pub text: &'a str,
    /// Its link, if any.
    pub link: Option<Link>,
}

impl<'a, Link> Linked<'a, Link> {
    /// A span of `text` with no link.
    pub fn new(text: &'a str) -> Self {
        Self { text, link: None }
    }

    /// Its text, and whether it links.
    pub fn text(&self) -> String {
        format!(
            "{}{}",
            self.text,
            if self.link.is_some() { "@" } else { "" }
        )
    }
}

/// `label`, the text of a draft the crate holds at `Shaped` and of a span
/// at no link: a body generic over `T` that calls the draft's `new` and
/// `text` there, and the span's, so the running build holds both there.
pub fn shown<T: Display>(label: T) -> String {
    let draft = Draft::<Shaped>::new("draft", "kept");
    let span = Linked::<()>::new("span");
    format!("{label} {} {}", draft.text(), span.text())
}

/// `label` and the note of a draft at `Shaped`, as iced_widget's
/// `ComboBox` calls `Input::new` and then `Input::update`: a body generic
/// over `T` that makes the draft through the `new` the build holds and
/// calls `noted`, which no compiled body calls.
pub fn noted<T: Display>(label: T) -> String {
    Draft::<Shaped>::new("draft", "kept").noted(label)
}

/// The crate's renderer drafts too, marking notes with `%`.
impl Renderer for crate::widgets::Renderer {
    fn mark() -> char {
        '%'
    }
}

/// A widget that shows a draft at the renderer that draws it, as
/// iced_widget's `TextInput` holds `Input<Renderer>` and calls its `new`
/// and `layout` in its `Widget` impl: the program's adapters hold those
/// calls at each renderer the start holds a widget at (D1159.1), and so
/// the draft there.
pub struct Drafting;

impl<Message, Theme, R: Renderer> crate::widgets::Widget<Message, Theme, R> for Drafting {
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(Draft::<R>::new("drafting", "kept").text());
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

/// A widget that shows a draft's note at the renderer that draws it,
/// labelled by `T`, as iced_widget's `ComboBox<T, ..>` reaches
/// `Input::update` through its private state: a first use at the
/// program's types runs from source, and so does the helper it calls,
/// which makes a draft by the `new` the build holds and borrows a private
/// field no compiled body touched.
pub struct Noting<T>(pub T);

impl<T: Display, Message, Theme, R: Renderer> crate::widgets::Widget<Message, Theme, R>
    for Noting<T>
{
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(noted_at::<R>(self.0.to_string()));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

/// The note of a draft at `R`, labelled `label`.
fn noted_at<R: Renderer>(label: String) -> String {
    Draft::<R>::new("draft", "kept").kept(label)
}
