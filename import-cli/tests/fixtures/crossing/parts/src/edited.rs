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

    /// `text` written at its end, as iced_core's `Editor::perform` edits.
    fn push(&mut self, text: &str);

    /// Its line at `index`, if any, borrowed from it, as iced_core's
    /// `Editor::line`.
    fn line(&self, index: usize) -> Option<Line<'_>>;
}

/// A line of an editor, as iced_core's `text::editor::Line`.
pub struct Line<'a> {
    /// Its text.
    pub text: std::borrow::Cow<'a, str>,
}

/// What draws an input, as iced_core's `text::Renderer`.
pub trait Renderer {
    /// The editor an input of it holds.
    type Editor: Editor;
}

/// What a press makes of an editor, as iced_core's
/// `text::editor::Update<Message>`.
pub enum Keyed<Message> {
    /// How much the editor holds.
    Held(usize),
    /// A message of the program's.
    Custom(Message),
}

/// When a press was made, private as `editor::State`'s `Focus`.
struct Last(u8);

/// The presses of an input, as iced_core's `text::editor::State`: a
/// concrete type that keeps a private type of its module.
pub struct Pressed {
    last: Option<Last>,
}

impl Pressed {
    /// No press.
    pub fn new() -> Self {
        Self { last: None }
    }

    /// What the press of `key` makes of `editor`, as `editor::State::update`:
    /// what `binding` gives for it, else how much the editor holds.
    pub fn update<Message>(
        &mut self,
        editor: &impl Editor,
        key: u8,
        binding: impl Fn(u8) -> Option<Keyed<Message>>,
    ) -> Option<Keyed<Message>> {
        self.last = Some(Last(key));
        binding(key).or_else(|| Some(Keyed::Held(editor.count())))
    }

    /// The key pressed last.
    pub fn last(&self) -> u8 {
        self.last.as_ref().map_or(0, |last| last.0)
    }
}
