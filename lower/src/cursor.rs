//! A place in the tokens a parser reads. A copy of one looks ahead of the
//! parser, and shares the tokens instead of copying what is left of them.

use rawr_runtime::tokenizer::Token;
use rawr_runtime::{Position, Shared};

/// The tokens a parser has still to read, each with where it is.
#[derive(Clone)]
pub(super) struct Cursor {
    tokens: Shared<[(Token, Position)]>,
    /// How many of `tokens` were read: at most their number.
    read: usize,
}

impl Cursor {
    /// The next token, left where it is.
    pub(super) fn peek(&self) -> Option<&(Token, Position)> {
        self.ahead(0)
    }

    /// The token after the next `skipped` ones, left where it is.
    pub(super) fn ahead(&self, skipped: usize) -> Option<&(Token, Position)> {
        self.rest().get(skipped)
    }

    /// The tokens still to read.
    pub(super) fn rest(&self) -> &[(Token, Position)] {
        &self.tokens[self.read..]
    }
}

impl From<Vec<(Token, Position)>> for Cursor {
    fn from(tokens: Vec<(Token, Position)>) -> Self {
        Self {
            tokens: tokens.into(),
            read: 0,
        }
    }
}

impl Iterator for Cursor {
    type Item = (Token, Position);

    fn next(&mut self) -> Option<Self::Item> {
        self.nth(0)
    }

    // The tokens passed over are not copied.
    fn nth(&mut self, skipped: usize) -> Option<Self::Item> {
        let found = self.ahead(skipped).cloned();
        self.read = self
            .read
            .saturating_add(skipped)
            .saturating_add(1)
            .min(self.tokens.len());
        found
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = self.rest().len();
        (left, Some(left))
    }
}

impl ExactSizeIterator for Cursor {}
