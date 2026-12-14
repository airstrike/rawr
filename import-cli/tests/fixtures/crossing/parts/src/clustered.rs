//! An extension trait of `str`, as unicode_segmentation declares
//! `UnicodeSegmentation`, which iced_core calls on a `String` through its
//! deref to `str`.

/// What splits a text into clusters, as unicode_segmentation's
/// `UnicodeSegmentation`.
pub trait Clusters {
    /// Its clusters, as `graphemes`: an extended cluster keeps each
    /// combining mark with the character before it.
    fn clusters(&self, extended: bool) -> Clustered;

    /// Its marks, borrowed from it, as `graphemes` gives `Graphemes<'_>`.
    fn marks(&self) -> Marks<'_>;

    /// How many lines it has, which a call on a `str` never reaches: `str`'s
    /// own `lines` comes first, as iced_core's `text::Editor` declares
    /// `lines` where its `text::input` calls `str::lines`.
    fn lines(&self) -> usize {
        0
    }
}

impl Clusters for str {
    fn clusters(&self, extended: bool) -> Clustered {
        Clustered {
            rest: self.chars().rev().collect(),
            extended,
        }
    }

    fn marks(&self) -> Marks<'_> {
        Marks { rest: self }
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

/// The marks of a text, as unicode_segmentation's `Graphemes<'a>`: each
/// character with the combining marks after it, borrowed from the text.
pub struct Marks<'a> {
    rest: &'a str,
}

impl<'a> Iterator for Marks<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let mut chars = self.rest.char_indices();
        chars.next()?;
        let end = chars
            .find(|&(_, c)| !is_mark(c))
            .map_or(self.rest.len(), |(at, _)| at);
        let (mark, rest) = self.rest.split_at(end);
        self.rest = rest;
        Some(mark)
    }
}

/// Whether `c` is a combining diacritical mark.
fn is_mark(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}
