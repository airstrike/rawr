//! Helpers the crate root globs, as iced_widget's `helpers`: a private
//! module whose function `picked` shares its name with the module
//! `picked` it reaches through `use crate::picked::{self, Mark};`, as
//! `helpers` writes `use crate::button::{self, Button};` beside `fn
//! button`.

use crate::picked::{self, Mark};

/// `option` with a mark.
pub fn picked<T: std::fmt::Display>(option: T) -> String {
    let mark: Mark = picked::Mark(1);
    format!("{option} {}", mark.0)
}

/// The shade of the looks' first class, a function of the name of the
/// module `looks` that `picked` reaches through `use crate::looks;`, as
/// iced_widget's helper `text_input` shares its name with the module
/// `combo_box` reaches through `use crate::text_input;`.
#[must_use]
pub fn looks() -> u16 {
    let class = <crate::Theme as crate::looks::Catalog>::default();
    <crate::Theme as crate::looks::Catalog>::shade(&class)
}
