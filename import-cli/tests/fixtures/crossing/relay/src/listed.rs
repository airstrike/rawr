//! A menu of options, as iced_widget's `overlay::menu`: a module of a crate
//! the program reaches only through another, whose `Listed::new` a
//! from-source body of that other crate calls by its full path. Its text
//! types are `parts`' through the crate's re-export of it, as `overlay::menu`
//! writes `use crate::core::text;`.

use crate::core::widget::text;

/// A menu of an option, as iced_widget's `overlay::menu::Menu`: a crate's
/// public generic struct whose fields are private, among them a borrowed
/// closure, and whose `new` writes its literal. No body the running build
/// compiled makes one, so the build holds it nowhere.
pub struct Listed<'a, T> {
    option: &'a T,
    format: &'a dyn Fn(&T) -> String,
    width: usize,
    /// How it trims, as `Menu`'s `ellipsis: text::Ellipsis`.
    trimming: text::Trimming,
}

impl<'a, T> Listed<'a, T> {
    /// A menu of `option`, shown by `format`, as iced_widget's
    /// `Menu::new`.
    pub fn new(option: &'a T, format: &'a dyn Fn(&T) -> String) -> Self {
        Listed {
            option,
            format,
            width: 2,
            trimming: text::Trimming::default(),
        }
    }

    /// Its option, shown at its width, marked where it trims.
    pub fn shown(&self) -> String {
        let shown = format!("{:>1$}", (self.format)(self.option), self.width);
        if self.trimming == text::Trimming::Marked {
            format!("{shown}~")
        } else {
            shown
        }
    }
}
