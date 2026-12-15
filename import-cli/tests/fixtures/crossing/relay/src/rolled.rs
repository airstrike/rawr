//! A roll of content, as iced_widget's `scrollable`: a public generic
//! struct whose private fields hold a borrowed callback and a class of a
//! bounded theme. Its builder methods store its private fields.

/// The classes a theme gives a roll, as iced_widget's
/// `scrollable::Catalog`.
pub trait Rolls {
    /// A roll's class.
    type Class<'a>;
}

/// What a roll's content lays over it, as iced_widget's `Widget::overlay`:
/// a provided method that an impl may leave to the trait.
pub trait Overlays {
    /// The content's overlay, none unless its impl gives one.
    fn overlay(&self) -> Option<String> {
        None
    }
}

/// A number lays itself over its roll.
impl Overlays for u8 {
    fn overlay(&self) -> Option<String> {
        Some(format!("over {self}"))
    }
}

/// A theme, as iced's `Theme`, whose impl of the rolls' catalog is the
/// catalog's crate's, as iced_widget's `impl Catalog for Theme`.
pub struct Plain;

impl Rolls for Plain {
    type Class<'a> = Box<dyn Fn() -> char + 'a>;
}

/// A roll of `content`, as iced_widget's `Scrollable<'a, Message, W,
/// Theme>`.
pub struct Rolled<'a, Message, W, Theme>
where
    Theme: Rolls,
{
    content: W,
    height: u16,
    on_roll: Option<Box<dyn Fn(u16) -> Message + 'a>>,
    class: Option<Theme::Class<'a>>,
}

impl<'a, Message, W, Theme> Rolled<'a, Message, W, Theme>
where
    Theme: Rolls,
{
    /// A roll of `content` one high, as iced_widget's `Scrollable::new`,
    /// which writes no literal of its own.
    pub fn new(content: W) -> Self {
        Self::with_height(content, 1u16)
    }

    /// A roll of `content` at `height`, as `Scrollable::with_direction`.
    pub fn with_height(content: W, height: impl Into<u16>) -> Self {
        Rolled {
            content,
            height: height.into(),
            on_roll: None,
            class: None,
        }
    }

    /// The roll at `height`, as `Scrollable::height`.
    pub fn height(mut self, height: impl Into<u16>) -> Self {
        self.height = height.into();
        self
    }

    /// What it rolls.
    pub fn content(&self) -> &W {
        &self.content
    }

    /// Its height, and whether it is classed or calls back.
    pub fn shown(&self) -> String {
        let marked = if self.class.is_some() || self.on_roll.is_some() {
            "^"
        } else {
            ""
        };
        format!("rolled {}{marked}", self.height)
    }
}

impl<'a, Message, W, Theme> Rolled<'a, Message, W, Theme>
where
    W: Overlays,
    Theme: Rolls,
{
    /// Its content's overlay, as iced_widget's `Scrollable::overlay` calls
    /// `self.content.overlay(..)` at its `W`.
    pub fn overlaid(&self) -> String {
        self.content
            .overlay()
            .unwrap_or_else(|| format!("bare {}", self.height))
    }
}

impl<'a, Message, W, Theme> Rolled<'a, Message, W, Theme>
where
    W: crate::core::laid::Laid,
    Theme: Rolls,
{
    /// What its content lays over it, through a bound on a trait of
    /// another crate that no `use` of the module names, as iced_widget's
    /// `Scrollable::overlay` calls iced_core's `Widget::overlay`.
    pub fn laid(&mut self) -> String {
        let mut tree = Vec::new();
        match self.content.laid(&mut tree) {
            Some(laid) => laid.clone(),
            None => format!("unlaid {}", self.height),
        }
    }
}
