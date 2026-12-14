//! A widget in the shape of iced's `ComboBox`, whose theme's catalog gives
//! its classes by provided functions with no receiver, as iced's
//! `combo_box::Catalog` gives `default_input` and `default_menu`. The
//! theme's impl leaves both to the trait, and the base never calls them:
//! a save's first call names them as `<Theme as Catalog>::default_class()`.

use crate::looks;
use crate::widgets::Widget;

/// The classes a theme gives the widget, as iced's `combo_box::Catalog`.
pub trait Catalog: looks::Catalog {
    /// The class the widget starts with, the looks' own default, as
    /// iced's `default_input` is `text_input::Catalog::default()`.
    fn default_class<'a>() -> <Self as looks::Catalog>::Class<'a> {
        <Self as looks::Catalog>::default()
    }

    /// The widget's width.
    fn make() -> u16 {
        41
    }
}

impl Catalog for crate::Theme {}

/// A widget of its options, its class and its width.
pub struct Defaulted<'a, T, Message, Theme = crate::Theme>
where
    Theme: Catalog,
{
    options: Vec<T>,
    width: u16,
    on_input: Option<Box<dyn Fn(String) -> Message + 'a>>,
    class: <Theme as looks::Catalog>::Class<'a>,
}

/// A widget of `options`, as iced's `ComboBox::new` takes its classes
/// from its theme's catalog.
pub fn defaulted<'a, T, Message, Theme>(options: Vec<T>) -> Defaulted<'a, T, Message, Theme>
where
    Theme: Catalog,
{
    Defaulted {
        options,
        width: <Theme as Catalog>::make(),
        on_input: None,
        class: <Theme as Catalog>::default_class(),
    }
}

impl<T, Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for Defaulted<'_, T, Message, Theme>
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
            "defaulted {} wide of {} shade {shade}",
            self.width,
            options.join("/")
        ));
    }

    fn press(&self, label: &str) -> Option<Message> {
        self.on_input
            .as_ref()
            .map(|on_input| on_input(label.to_owned()))
    }
}
