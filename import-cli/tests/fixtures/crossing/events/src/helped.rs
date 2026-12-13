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
