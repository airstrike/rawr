//! An extension trait of `str`, as unicode_segmentation declares
//! `UnicodeSegmentation`, which iced_core calls on a `String` through its
//! deref to `str`.

/// What splits a text into clusters, as unicode_segmentation's
/// `UnicodeSegmentation`.
pub trait Clusters {
    /// Its clusters, as `graphemes`: an extended cluster keeps each
    /// combining mark with the character before it.
    fn clusters(&self, extended: bool) -> Clustered;
}

impl Clusters for str {
    fn clusters(&self, extended: bool) -> Clustered {
        Clustered {
            rest: self.chars().rev().collect(),
            extended,
        }
    }
}

/// The clusters of a text, as unicode_segmentation's `Graphemes`, its
/// characters held last first.
pub struct Clustered {
    rest: Vec<char>,
    extended: bool,
}

impl Iterator for Clustered {
    type Item = String;

    fn next(&mut self) -> Option<String> {
        let mut cluster = String::from(self.rest.pop()?);
        while self.extended
            && let Some(&mark) = self.rest.last()
            && is_mark(mark)
        {
            cluster.push(mark);
            self.rest.pop();
        }
        Some(cluster)
    }
}

/// Whether `c` is a combining diacritical mark.
fn is_mark(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}
