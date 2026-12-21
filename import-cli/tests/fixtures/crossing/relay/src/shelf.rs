//! What a widget writes to, as iced_core's `Shell<'a, Message>`: a generic
//! struct whose private field is a struct that isn't `Copy`, whose
//! own field a generic method assigns, as `Shell::write_clipboard` assigns
//! `self.clipboard.write`.

/// What a shelf writes, as iced_core's `clipboard::Clipboard`.
#[derive(Debug, Default)]
pub struct Clip {
    /// What it writes, if anything.
    pub write: Option<String>,
}

/// A shelf of messages and a clip, as `Shell`.
#[derive(Debug)]
pub struct Shelf<M> {
    messages: Vec<M>,
    clip: Clip,
}

impl<M> Shelf<M> {
    /// An empty shelf.
    pub fn new() -> Self {
        Self {
            messages: Vec::new(),
            clip: Clip::default(),
        }
    }

    /// `content` written to its clip, as `Shell::write_clipboard`.
    pub fn write(&mut self, content: impl Into<String>) {
        self.clip.write = Some(content.into());
    }

    /// What its clip holds, and how many messages it has.
    pub fn written(&self) -> String {
        format!(
            "{} {}",
            self.clip.write.as_deref().unwrap_or("-"),
            self.messages.len()
        )
    }
}

impl<M> Default for Shelf<M> {
    fn default() -> Self {
        Self::new()
    }
}
