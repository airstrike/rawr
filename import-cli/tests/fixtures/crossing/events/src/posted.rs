//! A bus of messages, as iced_core's `shell::Bus`: its generic `push`
//! makes a receipt by the receipt's private constructor and reads it by a
//! private method, which only its own module may call.

use std::rc::Rc;

/// The messages posted so far, each with its receipt, as iced's `Bus<T>`.
pub struct Bus<T> {
    messages: Vec<(T, Receipt)>,
}

impl<T> Bus<T> {
    /// An empty bus.
    pub fn new() -> Self {
        Self {
            messages: Vec::new(),
        }
    }

    /// Posts `message`: the number of messages and the receipt's holders.
    pub fn push(&mut self, message: T) -> (usize, usize) {
        let receipt = Receipt::new();
        let holders = receipt.holders();
        self.messages.push((message, receipt));
        (self.messages.len(), holders)
    }
}

impl<T> Default for Bus<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// A posted message's receipt, as iced's `shell::Receipt`.
pub struct Receipt(Rc<()>);

impl Receipt {
    fn new() -> Self {
        Self(Rc::new(()))
    }

    fn holders(&self) -> usize {
        Rc::strong_count(&self.0)
    }
}
