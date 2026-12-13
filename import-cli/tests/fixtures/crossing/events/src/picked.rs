//! A widget in the shape of iced's `ComboBox`, whose mark is a type of a
//! private module the parent re-exports by name, as iced_core's root
//! holds `Size` through `pub use size::Size;` and `Background` through
//! `pub use background::Background;`. The running build holds `Mark` at
//! `picked::Mark` alone, and `Tick` nowhere but there either.

use crate::widgets::Widget;

mod mark;
mod tick;

pub use mark::Mark;
pub use tick::Tick;

/// A picker of one of its options, as iced's `ComboBox<'a, T, Message>`.
pub struct Picker<T, Message> {
    options: Vec<T>,
    mark: Mark,
    on_pick: Box<dyn Fn(T) -> Message>,
}

/// A picker of `options`, as iced's `combo_box(state, .., on_selected)`.
pub fn picker<T, Message>(
    options: Vec<T>,
    on_pick: impl Fn(T) -> Message + 'static,
) -> Picker<T, Message> {
    Picker {
        options,
        mark: Mark(7),
        on_pick: Box::new(on_pick),
    }
}

impl<T, Message, Theme, Renderer> Widget<Message, Theme, Renderer> for Picker<T, Message>
where
    T: Clone + std::fmt::Display,
{
    fn labels(&self, labels: &mut Vec<String>) {
        let mut options = Vec::new();
        for option in &self.options {
            options.push(format!("{option}"));
        }
        labels.push(format!("picker {} of {}", self.mark.0, options.join("/")));
    }

    fn press(&self, label: &str) -> Option<Message> {
        self.options
            .iter()
            .find(|option| option.to_string() == label)
            .map(|option| (self.on_pick)(option.clone()))
    }
}
