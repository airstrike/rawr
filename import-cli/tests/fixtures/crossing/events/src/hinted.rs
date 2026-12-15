//! A widget in the shape of iced's `ComboBox`, whose placeholder is any
//! value its crate's trait turns into a fragment, as iced's `combo_box(..,
//! placeholder: &str, ..)` turns it by `text::IntoFragment`. The trait's
//! impls are for types no path names, a `&str` and a pair, and the base
//! never uses them: only the program's argument at a save fixes which one
//! runs.

use std::borrow::Cow;

use crate::looks;
use crate::picked::Catalog;
use crate::widgets::Widget;

/// A hint as a widget shows it, as iced's `text::Fragment`.
pub type Hint<'a> = Cow<'a, str>;

/// A value a hint is made of, as iced's `text::IntoFragment`.
pub trait IntoHint<'a> {
    /// The hint.
    fn into_hint(self) -> Hint<'a>;
}

// The impl names the enum's variant through the alias, as iced_core's
// `Fragment::Borrowed(self)`.
impl<'a> IntoHint<'a> for &'a str {
    fn into_hint(self) -> Hint<'a> {
        Hint::Borrowed(self)
    }
}

// The impl writes the alias's target, as an impl may.
impl<'a> IntoHint<'a> for (u8, u8) {
    fn into_hint(self) -> Cow<'a, str> {
        Cow::Owned(format!("{}x{}", self.0, self.1))
    }
}

/// A widget that shows its options and two hints, with what a typed hint
/// sends and its theme's class, as iced's `ComboBox<'a, T, Message,
/// Theme>` keeps its `on_input` and `input_class`.
pub struct Hinted<'a, T, Message, Theme = crate::Theme>
where
    Theme: Catalog,
{
    options: Vec<T>,
    hint: Hint<'a>,
    size: Hint<'a>,
    on_input: Option<Box<dyn Fn(String) -> Message + 'a>>,
    class: <Theme as looks::Catalog>::Class<'a>,
}

/// A widget of `options`, `hint` and `size`, as iced's `combo_box(..,
/// placeholder, ..)` takes its placeholder.
pub fn hinted<'a, T, Message, Theme>(
    options: Vec<T>,
    hint: impl IntoHint<'a>,
    size: impl IntoHint<'a>,
) -> Hinted<'a, T, Message, Theme>
where
    Theme: Catalog,
{
    Hinted {
        options,
        hint: hint.into_hint(),
        size: size.into_hint(),
        on_input: None,
        class: <Theme as looks::Catalog>::default(),
    }
}

impl<T, Message, Theme, Renderer> Widget<Message, Theme, Renderer> for Hinted<'_, T, Message, Theme>
where
    T: std::fmt::Display,
    Theme: Catalog,
{
    fn labels(&self, labels: &mut Vec<String>) {
        let mut options = Vec::new();
        for option in &self.options {
            options.push(format!("{option}"));
        }
        let shade = <Theme as looks::Catalog>::shade(&self.class);
        labels.push(format!(
            "hinted {} at {} of {} shade {shade}",
            self.hint,
            self.size,
            options.join("/")
        ));
    }

    fn press(&self, label: &str) -> Option<Message> {
        self.on_input
            .as_ref()
            .map(|on_input| on_input(label.to_owned()))
    }
}
