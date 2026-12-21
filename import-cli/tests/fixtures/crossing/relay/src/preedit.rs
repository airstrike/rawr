//! What a widget asks an input method for while text is composed, as
//! iced_core's `Input::input_method` does: a value that borrows, `Shown<&str>`,
//! which its own method lends, goes into a literal that borrows it too.

/// A shelf of messages that asks for an input method, as iced_core's
/// `Shell`.
#[derive(Debug)]
pub struct Composer<M> {
    messages: Vec<M>,
    asked: Asked,
    drafted: Asked,
}

impl<M> Composer<M> {
    /// One that asked for none.
    pub fn new() -> Self {
        Self {
            messages: Vec::new(),
            asked: Asked::Off,
            drafted: Asked::Off,
        }
    }

    /// Asks for an input method that shows `content`: one a literal builds
    /// around what the text's owner lends, and one native code builds of a
    /// draft, as iced_core's `Input::input_method` builds one around its
    /// `Preedit::as_ref`.
    pub fn compose(&mut self, content: impl AsRef<str>) {
        let kept = Shown {
            content: content.as_ref().to_owned(),
            width: 1,
        };
        let lent = kept.lent();
        self.asked.merge(&Asked::On { shown: Some(lent) });
        let draft = Draft::new(content.as_ref());
        self.drafted.merge(&draft.asking());
    }

    /// The texts of the input methods it asked for, and how many messages
    /// it has.
    pub fn asked(&self) -> String {
        let shown = |asked: &Asked| match asked {
            Asked::On { shown: Some(shown) } => shown.content.clone(),
            _ => "-".to_owned(),
        };
        format!(
            "{} {} {}",
            shown(&self.asked),
            shown(&self.drafted),
            self.messages.len()
        )
    }
}

impl<M> Default for Composer<M> {
    fn default() -> Self {
        Self::new()
    }
}

/// What an input method shows, as iced_core's `input_method::Preedit`.
#[derive(Debug, Clone)]
pub struct Shown<T = String> {
    /// Its text.
    pub content: T,
    /// How wide it is.
    pub width: u32,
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
        }
    }
}

impl Shown {
    /// Its text lent, as `Preedit::as_ref`.
    pub fn lent(&self) -> Shown<&str> {
        Shown {
            content: &self.content,
            width: self.width,
        }
    }
}

/// Text under composition, as iced_core's `editor::State` keeps it.
#[derive(Debug)]
pub struct Draft {
    shown: Option<Shown>,
}

impl Draft {
    /// One of `text`.
    pub fn new(text: &str) -> Self {
        Self {
            shown: Some(Shown {
                content: format!("{text}!"),
                width: 1,
            }),
        }
    }

    /// The input method that shows it, as `editor::State::input_method`.
    pub fn asking(&self) -> Asked<&str> {
        Asked::On {
            shown: self.shown.as_ref().map(Shown::lent),
        }
    }
}

/// An input method a shelf asks for, as iced_core's `InputMethod`.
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
