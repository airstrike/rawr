//! An extension trait of `str` in a crate only `events` depends on, as
//! unicode_segmentation's `UnicodeSegmentation` is to iced_core: no body
//! of this crate runs from source, and no program names it.

/// What splits a text into glyphs, as `UnicodeSegmentation`.
pub trait Glyphs {
    /// Its glyphs, as `graphemes`.
    fn glyphs(&self) -> Glyphed;
}

impl Glyphs for str {
    fn glyphs(&self) -> Glyphed {
        Glyphed {
            rest: self.chars().rev().collect(),
        }
    }
}

/// The glyphs of a text, as `Graphemes`, its characters held last first.
pub struct Glyphed {
    rest: Vec<char>,
}

impl Iterator for Glyphed {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        self.rest.pop()
    }
}
