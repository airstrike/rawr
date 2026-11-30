//! Pinned boxed sources merged in a generic collection, as futures-util's
//! `SelectAll` merges `BoxStream`s. `events` doesn't re-export this
//! module, so only native code runs it, as futures-util's `stream` module.

use crate::tally::{PinnedSource, Source};

/// A pin of a pointer to a [`Source`] is one, as futures-core's `Stream`
/// is implemented for `Pin<P>`.
impl<P> Source for core::pin::Pin<P>
where
    P: core::ops::DerefMut + Unpin,
    P::Target: Source,
{
    type Item = <P::Target as Source>::Item;

    fn next_item(self: core::pin::Pin<&mut Self>) -> Option<Self::Item> {
        self.get_mut().as_mut().next_item()
    }
}

/// Items given in order.
struct Listed<T> {
    items: std::collections::VecDeque<T>,
}

// It never pins its items, as futures-util's `Iter` doesn't.
impl<T> Unpin for Listed<T> {}

impl<T> Source for Listed<T> {
    type Item = T;

    fn next_item(self: core::pin::Pin<&mut Self>) -> Option<T> {
        self.get_mut().items.pop_front()
    }
}

/// `items`, pinned, as iced's `Task::done` makes a stream of its value.
pub fn listed<T: Send + 'static>(items: Vec<T>) -> PinnedSource<'static, T> {
    Box::pin(Listed {
        items: items.into(),
    })
}

/// `source`, pinned, as iced_futures's `boxed_stream`.
pub fn boxed<T, S>(source: S) -> PinnedSource<'static, T>
where
    S: Source<Item = T> + Send + 'static,
{
    Box::pin(source)
}

/// Each item `source` gives, in order.
pub fn collected<T>(mut source: PinnedSource<'static, T>) -> Vec<T> {
    let mut items = Vec::new();
    while let Some(item) = source.as_mut().next_item() {
        items.push(item);
    }
    items
}

/// Sources taken in turn, one item from each, as futures-util's
/// `SelectAll` polls the streams it holds.
pub struct Merged<St> {
    sources: Vec<St>,
    next: usize,
}

impl<St: Source + Unpin> Merged<St> {
    /// None yet, as `SelectAll::new`.
    pub fn new() -> Self {
        Self {
            sources: Vec::new(),
            next: 0,
        }
    }

    /// Takes `source` in turn with the others.
    pub fn push(&mut self, source: St) {
        self.sources.push(source);
    }
}

impl<St: Source + Unpin> Source for Merged<St> {
    type Item = St::Item;

    fn next_item(self: core::pin::Pin<&mut Self>) -> Option<St::Item> {
        let this = self.get_mut();
        while !this.sources.is_empty() {
            let at = this.next % this.sources.len();
            match core::pin::Pin::new(&mut this.sources[at]).next_item() {
                Some(item) => {
                    this.next = at + 1;
                    return Some(item);
                }
                None => {
                    this.sources.remove(at);
                    this.next = at;
                }
            }
        }
        None
    }
}
