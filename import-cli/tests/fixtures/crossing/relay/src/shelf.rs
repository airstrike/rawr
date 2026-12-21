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

impl Clip {
    /// The whole clip written over by one of `content`, through `&mut
    /// self`, as iced_core's `InputMethod::merge` writes `*self`.
    pub fn set(&mut self, content: impl Into<String>) {
        *self = Clip {
            write: Some(content.into()),
        };
    }

    /// The clip written over by one of `content`, if any, where a match's
    /// arm is the assignment.
    pub fn fill(&mut self, content: Option<impl Into<String>>) {
        match content {
            Some(content) => {
                *self = Clip {
                    write: Some(content.into()),
                }
            }
            None => *self = Clip { write: None },
        }
    }

    /// What it writes.
    pub fn text(&self) -> &str {
        self.write.as_deref().unwrap_or("-")
    }
}

/// A shelf of messages and a clip, as `Shell`.
#[derive(Debug)]
pub struct Shelf<M> {
    messages: Vec<M>,
    clip: Clip,
    spare: Clip,
}

impl<M> Shelf<M> {
    /// An empty shelf.
    pub fn new() -> Self {
        Self {
            messages: Vec::new(),
            clip: Clip::default(),
            spare: Clip::default(),
        }
    }

    /// `content` written to its clip, as `Shell::write_clipboard`.
    pub fn write(&mut self, content: impl Into<String>) {
        self.clip.write = Some(content.into());
    }

    /// Its clips written whole through borrows of them: a callee's `*self
    /// = ..` of each, two `replace`s and a `swap` of the two. Gives the replaced clip, both clips after, and the taken one.
    pub fn restock(&mut self, content: impl Into<String>) -> String {
        self.clip.set(content);
        let old = std::mem::replace(&mut self.spare, Clip { write: None });
        self.spare.fill(Some("spare"));
        std::mem::swap(&mut self.clip, &mut self.spare);
        let taken = std::mem::replace(&mut self.spare, Clip { write: None });
        let clip = self.clip.text().to_owned();
        let spare = self.spare.text().to_owned();
        format!("{} {clip} {spare} {}", old.text(), taken.text())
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
