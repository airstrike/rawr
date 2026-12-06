//! Places, as iced_core's `widget::tree` diffs a widget's children: generic
//! code that `events`' generic code calls through `events`' re-export of
//! this module, as iced_widget's `crate::core::widget::tree`.

/// Each of `items` after its place, as `tree::diff_children` walks any
/// widget's slice.
pub fn tallied<T: std::fmt::Display>(items: &[T]) -> String {
    items
        .iter()
        .enumerate()
        .map(|(at, item)| format!("{at}:{item}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A pinned boxed iterator, as futures-core's `BoxStream` is a
/// `Pin<Box<dyn Stream + Send>>` that futures-util's `stream` re-exports.
/// rawr refuses it in a crate's signature.
pub type Pinned<'a, T> = core::pin::Pin<Box<dyn Iterator<Item = T> + Send + 'a>>;

/// [`Pinned`] without `Send`, as futures-core's `LocalBoxStream`.
pub type LocalPinned<'a, T> = core::pin::Pin<Box<dyn Iterator<Item = T> + 'a>>;

/// What gives its items one at a time through a pin, as futures-core's
/// `Stream` gives them through `poll_next(self: Pin<&mut Self>, ..)`.
pub trait Source {
    /// What it gives.
    type Item;

    /// Its next item, or `None` once it has none.
    fn next_item(self: core::pin::Pin<&mut Self>) -> Option<Self::Item>;
}

/// A pinned boxed [`Source`], as futures-core's `BoxStream<'a, T>` is
/// `Pin<Box<dyn Stream<Item = T> + Send + 'a>>`.
pub type PinnedSource<'a, T> = core::pin::Pin<Box<dyn Source<Item = T> + Send + 'a>>;

/// The numbers after its start up to its end.
struct Counting {
    next: i64,
    end: i64,
}

impl Source for Counting {
    type Item = i64;

    fn next_item(mut self: core::pin::Pin<&mut Self>) -> Option<i64> {
        (self.next < self.end).then(|| {
            self.next += 1;
            self.next
        })
    }
}

/// The numbers from 1 to `end`, pinned, as iced_futures's runtime hands a
/// subscription its `EventStream`.
pub fn counting(end: i64) -> PinnedSource<'static, i64> {
    Box::pin(Counting { next: 0, end })
}

/// The sum of what `source` gives, polled through its pin.
pub fn drained(mut source: PinnedSource<'static, i64>) -> i64 {
    let mut total = 0;
    while let Some(item) = source.as_mut().next_item() {
        total += item;
    }
    total
}
