//! A secure input's mask, as iced_core's `text::input` masks its value
//! one character per grapheme.

use std::fmt::Display;

use glyphs::Glyphs;
use parts::clustered::Clusters;

/// `label` and `text` masked one character per cluster, line by line: a
/// body generic over `T` runs from source and calls the method of an
/// extension trait that `parts` implements for `str` on a `String`,
/// through its deref, and on each of its lines, as iced_core's
/// `text::input` masks its value. The trait in scope declares `lines` too,
/// which `str`'s own comes before. No native code calls it.
pub fn masked<T: Display>(label: T, text: &str) -> String {
    let value = String::from(text);
    let masked: String = value.clusters(true).map(|_| '*').collect();
    let lined = value
        .lines()
        .map(|line| line.clusters(true).map(|_| '*').collect())
        .collect::<Vec<String>>()
        .join("/");
    format!("{label} masked {masked} {lined}")
}

/// `label` and the length of `text`'s first `count` marks: the method of
/// the extension trait gives a type with a lifetime parameter, borrowed
/// from the string, whose `Iterator` impl `take` steps, as iced_core's
/// `Input::update` sums `graphemes(true).take(grapheme).map(str::len)`.
/// No native code calls it.
pub fn marked<T: Display>(label: T, text: &str, count: usize) -> String {
    let value = String::from(text);
    let length: usize = value.marks().take(count).map(str::len).sum();
    format!("{label} marked {length}")
}

/// `label` and `text` with each glyph hidden: a body generic over `T` runs
/// from source and calls the method of an extension trait on a `String`
/// that `glyphs`, a crate only this one depends on, implements for `str`,
/// as iced_core calls unicode_segmentation's `graphemes`. No body of
/// `glyphs` runs from source, and no native code calls it.
pub fn hidden<T: Display>(label: T, text: &str) -> String {
    let value = String::from(text);
    let hidden: String = value.glyphs().map(|_| '#').collect();
    format!("{label} hidden {hidden}")
}
