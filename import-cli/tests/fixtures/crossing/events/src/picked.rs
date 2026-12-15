//! A widget in the shape of iced's `ComboBox`, whose mark is a type of a
//! private module the parent re-exports by name, as iced_core's root
//! holds `Size` through `pub use size::Size;` and `Background` through
//! `pub use background::Background;`. The running build holds `Mark` at
//! `picked::Mark` alone, and `Tick` nowhere but there either.

use crate::looks;
use crate::widgets::Widget;

mod mark;
mod tick;

pub use mark::Mark;
pub use tick::Tick;

/// A picker of one of its options, as iced's `ComboBox<'a, T, Message>`,
/// whose class the theme's catalog in another module gives.
pub struct Picker<'a, T, Message, Theme = crate::Theme>
where
    Theme: Catalog,
{
    options: Vec<T>,
    mark: Mark,
    on_pick: Box<dyn Fn(T) -> Message>,
    class: <Theme as looks::Catalog>::Class<'a>,
}

/// A picker of `options`, as iced's `combo_box(state, .., on_selected)`.
pub fn picker<'a, T, Message, Theme>(
    options: Vec<T>,
    on_pick: impl Fn(T) -> Message + 'static,
) -> Picker<'a, T, Message, Theme>
where
    Theme: Catalog,
{
    Picker {
        options,
        mark: Mark(7),
        on_pick: Box::new(on_pick),
        class: <Theme as looks::Catalog>::default(),
    }
}

impl<T, Message, Theme, Renderer> Widget<Message, Theme, Renderer> for Picker<'_, T, Message, Theme>
where
    T: Clone + std::fmt::Display,
    Theme: Catalog,
{
    fn labels(&self, labels: &mut Vec<String>) {
        let mut options = Vec::new();
        for option in &self.options {
            options.push(format!("{option}"));
        }
        let shade = <Theme as looks::Catalog>::shade(&self.class);
        labels.push(format!(
            "picker {} of {} shade {shade}",
            self.mark.0,
            options.join("/")
        ));
    }

    fn press(&self, label: &str) -> Option<Message> {
        self.options
            .iter()
            .find(|option| option.to_string() == label)
            .map(|option| (self.on_pick)(option.clone()))
    }
}

/// The options a picker shows, which the program keeps in its own state
/// between views, as iced's `combo_box::State<T>`.
pub struct State<T> {
    options: Vec<T>,
}

impl<T> State<T> {
    /// A state of `options`.
    pub fn new(options: Vec<T>) -> Self {
        Self { options }
    }
}

impl<T> Default for State<T> {
    fn default() -> Self {
        Self {
            options: Vec::new(),
        }
    }
}

/// A picker of the options `state` keeps, as iced's `combo_box(&state, ..,
/// on_selected)`.
pub fn picker_of<'a, T, Message, Theme>(
    state: &'a State<T>,
    on_pick: impl Fn(T) -> Message + 'static,
) -> Picker<'a, T, Message, Theme>
where
    T: Clone,
    Theme: Catalog,
{
    picker(state.options.clone(), on_pick)
}

/// The classes a theme gives a picker, through the looks' own catalog, as
/// iced's `combo_box::Catalog: text_input::Catalog + menu::Catalog`.
pub trait Catalog: looks::Catalog {
    /// The class a picker starts with, through the looks' catalog, as
    /// iced's `combo_box::Catalog::default_input` calls `<Self as
    /// text_input::Catalog>::default()`, a supertrait's function of the
    /// trait's own name.
    fn default_picked<'a>() -> <Self as looks::Catalog>::Class<'a> {
        <Self as looks::Catalog>::default()
    }
}

impl Catalog for crate::Theme {}
