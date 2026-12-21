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
    asked: Asked,
}

impl<M> Shelf<M> {
    /// An empty shelf.
    pub fn new() -> Self {
        Self {
            messages: Vec::new(),
            clip: Clip::default(),
            spare: Clip::default(),
            asked: Asked::Off,
        }
    }

    /// `content` written to its clip, as `Shell::write_clipboard`.
    pub fn write(&mut self, content: impl Into<String>) {
        self.clip.write = Some(content.into());
    }

    /// Its clips written whole through borrows of them: a callee's `*self
    /// = ..` of each, two `replace`s and a `swap` of the two. Gives the
    /// replaced clip, both clips after, and the taken one.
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

    /// Asks for an input method that shows `content`, as iced_widget's text
    /// input asks through `Shell::request_input_method`.
    pub fn ask(&mut self, content: impl AsRef<str>) {
        self.asked.merge(&Asked::On {
            shown: Some(Shown {
                content: content.as_ref(),
                width: 1,
                selection: None,
            }),
        });
    }

    /// The text of the input method it asked for.
    pub fn asked(&self) -> &str {
        match &self.asked {
            Asked::On { shown: Some(shown) } => shown.content.as_str(),
            _ => "-",
        }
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

/// What an input method shows, as iced_core's `input_method::Preedit`: its
/// bare name is one of a `String`.
#[derive(Debug, Clone)]
pub struct Shown<T = String> {
    /// Its text.
    pub content: T,
    /// How wide it is, which the type at `&str` holds too.
    pub width: u32,
    /// What of it is selected, which isn't `Copy`.
    pub selection: Option<std::ops::Range<usize>>,
}

impl<T> Shown<T> {
    /// Its owned version, as `Preedit::to_owned`.
    pub fn to_owned(&self) -> Shown
    where
        T: AsRef<str>,
    {
        Shown {
            content: self.content.as_ref().to_owned(),
            width: self.width,
            selection: self.selection.clone(),
        }
    }
}

/// An input method a shelf asks for, as iced_core's `InputMethod`, one of
/// whose variants holds an optional [`Shown`].
#[derive(Debug, Clone)]
pub enum Asked<T = String> {
    /// None.
    Off,
    /// One that shows `shown`.
    On {
        /// What it shows, if anything.
        shown: Option<Shown<T>>,
    },
}

impl Asked {
    /// `other` when this is off, as `InputMethod::merge`.
    pub fn merge<T: AsRef<str>>(&mut self, other: &Asked<T>) {
        if let Asked::On { .. } = self {
            return;
        }
        *self = other.to_owned();
    }
}

impl<T> Asked<T> {
    /// Its owned version, as `InputMethod::to_owned`.
    pub fn to_owned(&self) -> Asked
    where
        T: AsRef<str>,
    {
        match self {
            Self::Off => Asked::Off,
            Self::On { shown } => Asked::On {
                shown: shown.as_ref().map(Shown::to_owned),
            },
        }
    }
}
