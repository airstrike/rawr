//! A module run from source that re-exports a crate's type whose name
//! another of that crate's types shares, as iced's root re-exports
//! `iced_core::Code` while its generic code reaches
//! `iced_core::keyboard::key::Code`.

pub use parts::Code;

/// `messages` and the state's default, and the key that made them. The
/// message is made by `Default`, so this runs from source (D1137.3).
pub fn coded<M: Default>(mut messages: Vec<M>) -> (Vec<M>, parts::keyboard::Code) {
    messages.push(M::default());
    (messages, parts::keyboard::Code::KeyA)
}
