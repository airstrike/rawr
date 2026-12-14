//! A widget in the shape of iced's `ComboBox`, whose `Widget` impl builds
//! its private state as `ComboBox::state` builds the private `Internal`:
//! an `Editor` that holds the public generic `entry::Entry` at the
//! program's option type, as combo_box's `Editor` holds iced_core's
//! `text::Input<R>` at the program's renderer. No native code holds an
//! entry at any type.

use crate::widgets::Widget;
/// Text kept of its options, as iced_core's `text::Input<R>`.
pub mod entry {
    use std::fmt::Display;

    /// The text of each option typed so far.
    pub struct Entry<T: Display> {
        text: String,
        typed: Vec<T>,
    }

    impl<T: Display> Entry<T> {
        /// An empty entry.
        pub fn new() -> Self {
            Self {
                text: String::new(),
                typed: Vec::new(),
            }
        }

        /// `option` typed at its end.
        pub fn typed(&mut self, option: T) {
            let shown = option.to_string();
            self.text.push_str(&shown);
            self.typed.push(option);
        }

        /// The text typed so far, borrowed from its field.
        pub fn text(&self) -> &str {
            &self.text
        }
    }

    impl<T: Display> Default for Entry<T> {
        fn default() -> Self {
            Self::new()
        }
    }
}

/// A keeper of its options, as iced's `ComboBox<'a, T, Message>`.
pub struct Keeper<T, Message> {
    options: Vec<T>,
    on_pick: Box<dyn Fn(T) -> Message>,
}

/// A keeper of `options`, as iced's `combo_box(state, .., on_selected)`.
pub fn keeper<T, Message>(
    options: Vec<T>,
    on_pick: impl Fn(T) -> Message + 'static,
) -> Keeper<T, Message> {
    Keeper {
        options,
        on_pick: Box::new(on_pick),
    }
}

/// What a keeper keeps between events, as combo_box's `Internal`.
struct Internal<T: std::fmt::Display> {
    editor: Editor<T>,
    version: u64,
}

/// What a keeper edits, as combo_box's `Editor`.
struct Editor<T: std::fmt::Display> {
    input: entry::Entry<T>,
    selection: Option<String>,
}

impl<T, Message, Theme, Renderer> Widget<Message, Theme, Renderer> for Keeper<T, Message>
where
    T: Clone + std::fmt::Display,
{
    fn labels(&self, labels: &mut Vec<String>) {
        let mut internal = Internal::<T> {
            editor: Editor {
                input: entry::Entry::new(),
                selection: None,
            },
            version: 0,
        };
        for option in &self.options {
            internal.editor.input.typed(option.clone());
        }
        labels.push(format!(
            "kept {} at {} of {}",
            internal.editor.input.text(),
            internal.version,
            internal.editor.selection.unwrap_or_default().len()
        ));
    }

    fn press(&self, label: &str) -> Option<Message> {
        self.options
            .iter()
            .find(|option| option.to_string() == label)
            .map(|option| (self.on_pick)(option.clone()))
    }
}
