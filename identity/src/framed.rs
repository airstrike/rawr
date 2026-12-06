//! The length-framed SHA-256 every identity digest is written with.

use sha2::{Digest as _, Sha256};

use crate::ownership;
use crate::{Field, Form, Selector};

/// A SHA-256 digest under a domain, whose variable-length values are each
/// framed by their length, so no two sequences of values write the same
/// bytes. [`Selector::fingerprint`] and rawr-import's identity digests
/// write through it.
pub struct Framed(Sha256);

impl Framed {
    /// A digest under `domain`.
    #[must_use]
    pub fn new(domain: &[u8]) -> Self {
        let mut digest = Sha256::new();
        digest.update(domain);
        Self(digest)
    }

    /// The digest of what was written.
    #[must_use]
    pub fn finish(self) -> [u8; 32] {
        self.0.finalize().into()
    }

    /// One byte, as a framed value of length one.
    pub fn byte(&mut self, value: u8) {
        self.bytes(&[value]);
    }

    /// A count, as eight little-endian bytes.
    pub fn count(&mut self, value: usize) {
        self.0.update((value as u64).to_le_bytes());
    }

    /// A fixed-width value's bytes, unframed.
    pub fn fixed(&mut self, value: &[u8]) {
        self.0.update(value);
    }

    /// Bytes framed by their length.
    pub fn bytes(&mut self, value: &[u8]) {
        self.0.update((value.len() as u64).to_le_bytes());
        self.0.update(value);
    }

    /// Strings framed by their count, each framed by its length.
    pub fn strings<'a>(&mut self, values: impl ExactSizeIterator<Item = &'a str>) {
        self.count(values.len());
        for value in values {
            self.bytes(value.as_bytes());
        }
    }

    /// A constructor's field.
    pub fn field(&mut self, field: &Field) {
        self.fixed(&field.index().to_le_bytes());
        self.bytes(field.name().as_bytes());
    }

    /// A constructor's grammar.
    pub fn form(&mut self, form: &Form) {
        match form {
            Form::Unit => self.byte(0),
            Form::Tuple { arity } => {
                self.byte(1);
                self.fixed(&arity.to_le_bytes());
            }
            Form::Named { fields } => {
                self.byte(2);
                self.count(fields.len());
                for field in fields {
                    self.field(field);
                }
            }
        }
    }

    /// An operation's selector.
    pub fn selector(&mut self, selector: &Selector) {
        match selector {
            Selector::Declaration => self.byte(0),
            Selector::StructConstructor(form) => {
                self.byte(1);
                self.form(form);
            }
            Selector::StructField(field) => {
                self.byte(2);
                self.field(field);
            }
            Selector::EnumVariant { index, name, form } => {
                self.byte(3);
                self.fixed(&index.to_le_bytes());
                self.bytes(name.as_bytes());
                self.form(form);
            }
            Selector::Function { item } => {
                self.byte(4);
                self.bytes(item.as_bytes());
            }
            Selector::Constant { item } => {
                self.byte(5);
                self.bytes(item.as_bytes());
            }
            Selector::Method { item, receiver } => {
                self.byte(6);
                self.bytes(item.as_bytes());
                self.byte(match receiver {
                    ownership::Receiver::Owned => 0,
                    ownership::Receiver::Shared => 1,
                    ownership::Receiver::Mutable => 2,
                });
            }
            Selector::AssociatedFunction { item } => {
                self.byte(7);
                self.bytes(item.as_bytes());
            }
            Selector::AssociatedConstant { item } => {
                self.byte(8);
                self.bytes(item.as_bytes());
            }
            Selector::Unavailable => self.byte(9),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Framed;

    #[test]
    fn length_frames_are_unambiguous() {
        let mut left = Framed::new(b"domain");
        left.bytes(b"ab");
        left.bytes(b"c");
        let mut right = Framed::new(b"domain");
        right.bytes(b"a");
        right.bytes(b"bc");
        assert_ne!(left.finish(), right.finish());
    }
}
