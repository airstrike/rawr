//! A module run from source that re-exports a type through a crate only
//! its own crate depends on, as iced's root re-exports `crate::core::Code`
//! through `use iced_winit::core`.

use relay::core;

pub use self::core::Code;

/// A shelf that asks for an input method, as `Shell` too.
pub use relay::preedit::Composer;

/// A roll of relay's and its theme, as iced re-exports iced_widget's
/// `Scrollable`.
pub use relay::rolled::{Plain, Rolled};

/// A shelf, as iced re-exports iced_core's `Shell`.
pub use relay::shelf::Shelf;

/// `messages` and the state's default, and the key that made them. The
/// message is made by `Default`, so this runs from source (D1137.3).
pub fn relayed<M: Default>(mut messages: Vec<M>) -> (Vec<M>, self::core::keyboard::Code) {
    messages.push(M::default());
    (messages, self::core::keyboard::Code::KeyB)
}
