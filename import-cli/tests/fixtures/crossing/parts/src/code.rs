//! A kind of code text, as iced_core's `Code`.

/// What a piece of code text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    Comment,
    Keyword,
}
