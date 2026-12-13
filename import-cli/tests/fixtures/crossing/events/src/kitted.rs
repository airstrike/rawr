//! Helpers the crate root globs, as iced_widget's `helpers`, which name
//! the root's re-export of another crate and a module through it, as
//! `helpers` writes `use crate::core;` and `use crate::core::theme;`
//! beside iced_widget's `pub use iced_renderer::core;`. The imports alone
//! are the point: the piece resolves only if both do.

#[allow(unused_imports)]
use crate::core;
#[allow(unused_imports)]
use crate::core::graphics;

/// `label` with how many keys it has.
pub fn labelled_key<T: std::fmt::Display>(label: T) -> String {
    format!("{label} keys 2")
}
