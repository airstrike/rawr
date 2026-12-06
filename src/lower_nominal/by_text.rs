//! What a reading of a text alone made, kept for the next pass over the
//! texts (D1152.2). Each round of a save builds the models again over the
//! program's texts, and a save changes few of them: a pass reads each text
//! the last pass read from what it made, and keeps what it made for the
//! texts it read, so a text a save drops is let go.

use std::collections::HashMap;

/// What the last pass made of each text it read, by the text.
pub(super) type Found<T> = HashMap<Box<str>, T>;

/// One pass over texts, which leaves `Found` holding what it made once it
/// ends.
pub(super) struct Pass<'a, T> {
    last: &'a mut Found<T>,
    made: Found<T>,
}

impl<'a, T: Clone> Pass<'a, T> {
    pub(super) fn new(last: &'a mut Found<T>) -> Self {
        let made = HashMap::with_capacity(last.len());
        Self { last, made }
    }

    /// What `read` makes of `text`, read once over this pass and the last.
    pub(super) fn read(&mut self, text: &str, read: impl FnOnce(&str) -> T) -> T {
        if let Some(found) = self.made.get(text) {
            return found.clone();
        }
        let (text, found) = match self.last.remove_entry(text) {
            Some(kept) => kept,
            None => (Box::from(text), read(text)),
        };
        self.made.insert(text, found.clone());
        found
    }
}

impl<T> Drop for Pass<'_, T> {
    fn drop(&mut self) {
        *self.last = std::mem::take(&mut self.made);
    }
}
