//! A secure input's mask, as iced_core's `text::input` masks its value
//! one character per grapheme.

use std::fmt::Display;

use parts::clustered::Clusters;

/// `label` and `text` masked one character per cluster: a body generic
/// over `T` runs from source and calls the method of an extension trait
/// that `parts` implements for `str` on a `String`, through its deref, as
/// iced_core's `Input::update` calls `graphemes` on its value. No native
/// code calls it.
pub fn masked<T: Display>(label: T, text: &str) -> String {
    let value = String::from(text);
    let masked: String = value.clusters(true).map(|_| '*').collect();
    format!("{label} masked {masked}")
}
